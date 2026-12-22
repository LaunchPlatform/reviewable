//! A grant and its results live only as long as the matching PR context.
use super::State;
use crate::analysis::TrustChoice;
use crate::settings::{TrustPolicy, UserSettings};
use crate::symbols::SymbolIndex;
use crate::ui::{AnalysisUpdate, logs::Logs, trust, worker::Worker};
use std::path::Path;
use std::sync::{Arc, OnceLock, mpsc};

#[cfg(test)]
mod benchmark;

#[derive(Default)]
pub(super) struct Analysis {
    pub(super) interactive: Option<Arc<crate::analysis::hover::Client>>,
    pub(super) choice: Option<TrustChoice>,
    syntax: Option<Arc<SymbolIndex>>,
    job: Option<Worker<String>>,
    started: Option<std::time::Instant>,
    updates: Option<mpsc::Receiver<AnalysisUpdate>>,
    note: String,
    fraction: Option<f32>,
}

impl State {
    pub(super) fn trusted_review_author(&self) -> bool {
        !self.approved_once
            && self.current().is_some_and(|pull| {
                pull.trusted
                    && pull
                        .identity
                        .as_ref()
                        .is_some_and(|author| author.repository.eq_ignore_ascii_case(&self.repo))
            })
    }

    pub(in crate::ui) fn analysis_progress(
        &self,
        phase: crate::ui::type_hover::Phase,
    ) -> (&str, Option<f32>) {
        if matches!(phase, crate::ui::type_hover::Phase::Analyzing(_)) {
            let analysis = &self.context.analysis;
            (&analysis.note, analysis.fraction)
        } else {
            ("", None)
        }
    }

    pub(super) fn active_analyzer(&self) -> Option<crate::analysis::AnalyzerKind> {
        self.context.analysis.job.as_ref()?;
        self.context.analysis.choice?.provider()
    }

    pub(super) fn project_index(&self) -> Option<Arc<SymbolIndex>> {
        self.reviewed_tree()?;
        self.context.index.clone()
    }

    pub(in crate::ui) fn analysis_visible(&self, delay: std::time::Duration) -> bool {
        let analysis = &self.context.analysis;
        analysis.job.is_some() && analysis.started.is_some_and(|t| t.elapsed() >= delay)
    }

    pub(in crate::ui) fn cancel_review_analysis(&mut self) {
        if self.context.analysis.job.is_some() {
            if let Some(index) = self.context.analysis.syntax.take() {
                self.context.index = Some(index);
            }
            self.context.analysis = Analysis {
                choice: Some(TrustChoice::Syntax),
                note: "PR analysis cancelled.".into(),
                ..Default::default()
            };
        }
    }

    pub(in crate::ui) fn analysis_choice(&self, number: u64) -> Option<TrustChoice> {
        let (n, oid) = self.context.key.as_ref()?;
        let pull = self.current()?;
        if number != *n
            || self.number() != Some(number)
            || self.reviewed_oid()? != oid
            || oid.is_empty()
            || !(oid == &pull.head || pull.commits.iter().any(|(id, _)| id == oid))
        {
            return None;
        }
        Some(self.context.analysis.choice.unwrap_or(TrustChoice::Ask))
    }

    pub(in crate::ui) fn choose_analysis(&mut self, n: u64, oid: &str, choice: TrustChoice) {
        if self.analysis_choice(n).is_none()
            || self.reviewed_oid() != Some(oid)
            || choice.provider().is_some()
        {
            return;
        }
        if let Some(index) = self.context.analysis.syntax.take() {
            self.context.index = Some(index);
        }
        // Dropping Worker cancels any in-flight work and discards its result channel.
        self.context.analysis = Analysis {
            choice: Some(choice),
            ..Default::default()
        };
    }

    pub(in crate::ui) fn analysis_status(
        &self,
        ui: &mut egui::Ui,
        n: u64,
    ) -> Option<crate::ui::Cmd> {
        let choice = self.analysis_choice(n)?;
        let next = match choice {
            TrustChoice::Syntax if ui.small_button(trust::TRUST_PROJECT).clicked() => {
                Some(TrustChoice::Ask)
            }
            TrustChoice::Ask | TrustChoice::Syntax => None,
            _ => ui
                .small_button(trust::USE_SYNTAX_ONLY)
                .clicked()
                .then_some(TrustChoice::Syntax),
        };
        trust::show_status(ui, choice);
        if !self.context.analysis.note.is_empty() {
            ui.label(&self.context.analysis.note);
        }
        Some(crate::ui::Cmd::PullAnalysis(
            n,
            self.reviewed_oid()?.to_owned(),
            next?,
        ))
    }

    pub(in crate::ui) fn poll_review_analysis(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        settings: &UserSettings,
        logs: &mut Logs,
    ) {
        let Some(n) = self.number() else {
            return;
        };
        let Some(choice) = self.analysis_choice(n) else {
            return;
        };
        if choice == TrustChoice::Ask
            && self.context.analysis.choice.is_none()
            && settings.lsp_trust == TrustPolicy::Always
            && self.trusted_review_author()
        {
            self.context.analysis.choice = Some(TrustChoice::Pending);
        }
        if let Some(error) = self.context.error {
            if self.context.analysis.note != error {
                self.context.analysis.fail(error, logs);
            }
            return;
        }
        let Some((_, oid)) = &self.context.key else {
            return;
        };
        if self.context.analysis.choice == Some(TrustChoice::Pending)
            && let Some(index) = self.context.index.clone()
        {
            let swift = if self.context.tree.as_ref().is_some_and(|tree| {
                ["Package.swift", "buildServer.json", "compile_commands.json"]
                    .iter()
                    .any(|name| tree.sources.contains_key(*name))
            }) {
                trust::SwiftBuildDescription::Present
            } else {
                trust::SwiftBuildDescription::Absent
            };
            if let Some(provider) = trust::provider_for(settings.lsp_mode, &index, swift) {
                logs.push(&format!(
                    "PR #{n} · {} · {provider:?}",
                    crate::git::short_oid(oid)
                ));
                if let Err(error) =
                    self.context
                        .analysis
                        .start(ctx, root, oid.clone(), index, provider)
                {
                    self.context.analysis.fail(&error.to_string(), logs);
                }
            } else {
                self.context.analysis.fail(trust::UNSUPPORTED, logs);
            }
        }
        let analysis = &mut self.context.analysis;
        let done = Worker::poll(&mut analysis.job);
        if let Some(rx) = &analysis.updates {
            for update in rx.try_iter() {
                match update {
                    AnalysisUpdate::Interactive(client) => analysis.interactive = Some(client),
                    AnalysisUpdate::Log(line) => {
                        logs.push(&line);
                        analysis.note = line;
                    }
                    AnalysisUpdate::Progress(progress) => {
                        (analysis.note, analysis.fraction) =
                            crate::ui::app::format_analysis_progress(progress);
                    }
                    AnalysisUpdate::Provider {
                        root: source,
                        oid: Some(id),
                        index,
                    } if source == root && &id == oid => {
                        analysis.syntax = self.context.index.replace(index);
                    }
                    _ => {}
                }
            }
        }
        if let Some(result) = done {
            analysis.interactive = None;
            analysis.updates = None;
            let note = result.unwrap_or_else(|_| "PR analysis stopped unexpectedly.".into());
            if note.is_empty() {
                analysis.note.clear();
                logs.push("PR analysis complete.");
            } else {
                analysis.fail(&note, logs);
            }
        }
    }
}

impl Analysis {
    fn fail(&mut self, message: &str, logs: &mut Logs) {
        self.choice = Some(TrustChoice::Syntax);
        message.clone_into(&mut self.note);
        logs.push(message);
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        oid: String,
        index: Arc<SymbolIndex>,
        choice: TrustChoice,
    ) -> std::io::Result<()> {
        let root = root.to_owned();
        let (tx, rx) = mpsc::channel();
        let notify = OnceLock::from(ctx.clone());
        self.choice = Some(choice);
        self.note = "Starting PR analysis…".into();
        let job = Worker::start("review-analysis", ctx.clone(), move |cancel| {
            if !choice.isolated()
                && crate::git::commit_id(&root, "HEAD").as_deref() != Some(oid.as_str())
            {
                return "Host analysis requires the reviewed commit to be checked out. Using syntax only.".into();
            }
            crate::ui::app::run_selected_analysis(
                index,
                choice,
                crate::analysis::providers::Workspace::PullRequest(&root, &oid),
                cancel,
                &tx,
                &notify,
            )
        })?;
        self.started = Some(std::time::Instant::now());
        ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
        self.job = Some(job);
        self.updates = Some(rx);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn dependency_tab() -> (
        crate::ui::ReviewApp,
        std::sync::Weak<crate::analysis::hover::Client>,
    ) {
        use crate::analysis::hover::{Source, Target, fixture};
        use crate::ui::{ReviewApp, fixtures};
        let mut app = ReviewApp::new(None);
        let mut session =
            fixtures::file_session(".".into(), SymbolIndex::default(), "local.rs", "");
        session.center = crate::ui::Center::None;
        session.trust = TrustChoice::Syntax;
        app.session = Some(session);
        let mut s = super::super::context::tests::ready();
        s.generation = 1;
        s.list[0].identity = Some(s.sample_identity());
        let (client, _reply) = fixture();
        let weak = Arc::downgrade(&client);
        let mut index = SymbolIndex::default();
        index.rust_hover = Some(client);
        s.context.index = Some(Arc::new(index));
        s.context.analysis.choice = Some(TrustChoice::HostRust);
        s.select_file(0);
        s.remember(app.tabs.active().id);
        app.tabs.active_mut().view = s.snapshot().unwrap();
        app.pulls = s;
        app.pulls.viewer.get_mut().dependency_tab =
            crate::shell::ViewSnapshot::dependency(&Target {
                name: "Context".into(),
                line: 1,
                external: Some(Arc::new(Source {
                    label: "egui/src/context.rs".into(),
                    lines: vec!["pub struct Context;".into()],
                    syntax: None,
                })),
                ..Default::default()
            })
            .map(Box::new);
        app.poll_background(&egui::Context::default());
        assert_eq!(app.tabs.active_index(), 1);
        app.poll_background(&egui::Context::default());
        assert!(!app.pulls.visible());
        (app, weak)
    }

    #[test]
    fn returning_from_dependency_tab_reuses_the_analyzed_review() {
        let (mut app, client) = dependency_tab();
        app.select_tab(0);
        app.poll_background(&egui::Context::default());
        let index = app
            .pulls
            .project_index()
            .expect("return should not rebuild the PR index");
        assert!(Arc::ptr_eq(
            index.rust_hover.as_ref().unwrap(),
            &client.upgrade().unwrap()
        ));
        assert!(app.pulls.context.analysis.job.is_none());
    }

    #[test]
    fn suspended_review_releases_the_analyzer_on_close_or_revocation() {
        for action in ["close", "author", "identity"] {
            let (mut app, client) = dependency_tab();
            assert!(client.upgrade().is_some());
            match action {
                "close" => app.close_tab(0),
                "author" => app.pulls.sync_trust(&[]),
                _ => app.pulls.list[0]
                    .identity
                    .as_mut()
                    .unwrap()
                    .account_id
                    .push('2'),
            }
            app.poll_background(&egui::Context::default());
            assert!(client.upgrade().is_none(), "{action}");
        }
    }

    #[test]
    fn returning_to_a_changed_revision_discards_the_old_analyzer() {
        let (mut app, client) = dependency_tab();
        app.pulls.list[0].head = "b".repeat(40);
        app.select_tab(0);
        app.poll_background(&egui::Context::default());
        assert!(client.upgrade().is_none());
        assert!(app.pulls.project_index().is_none());
    }

    fn trusted() -> State {
        let mut s = State::sample();
        let author = crate::settings::PrAuthor {
            platform: "github.com".into(),
            repository: s.repo.clone(),
            repository_id: "R1".into(),
            account_id: "U1".into(),
            handle: "maya".into(),
        };
        s.list[0].identity = Some(author.clone());
        s.list[0].head = "a".repeat(40);
        s.sync_trust(&[author]);
        s.context.key = Some((248, s.list[0].head.clone()));
        s
    }

    #[test]
    fn automatic_analysis_requires_a_trusted_author_and_a_known_revision() {
        let settings = UserSettings {
            lsp_trust: TrustPolicy::Always,
            ..UserSettings::default()
        };
        let poll = |s: &mut State| {
            s.poll_review_analysis(
                &egui::Context::default(),
                Path::new("."),
                &settings,
                &mut Logs::default(),
            );
        };
        let mut s = trusted();
        poll(&mut s);
        assert_eq!(s.analysis_choice(248), Some(TrustChoice::Pending));
        let mut s = trusted();
        s.approved_once = true;
        s.sync_trust(&[]);
        poll(&mut s);
        assert_eq!(s.analysis_choice(248), Some(TrustChoice::Ask));
        let mut s = trusted();
        s.commit = Some((
            super::super::CommitSelection::One {
                oid: "unrelated".into(),
            },
            super::super::Changes::default(),
        ));
        s.context.key = Some((248, "unrelated".into()));
        poll(&mut s);
        assert_eq!(s.analysis_choice(248), None);
    }

    #[test]
    fn revoking_or_cancelling_drops_queued_results() {
        for action in ["project", "author", "cancel"] {
            let mut s = trusted();
            let flag = Arc::new(AtomicBool::default());
            let (tx, rx) = mpsc::channel();
            s.context.analysis.job = Some(Worker::fixture(Arc::clone(&flag), rx));
            tx.send(String::new()).unwrap();
            match action {
                "project" => s.choose_analysis(248, &"a".repeat(40), TrustChoice::Syntax),
                "author" => s.sync_trust(&[]),
                _ => s.cancel_review_analysis(),
            }
            assert!(flag.load(Ordering::Relaxed));
            assert!(s.context.analysis.job.is_none());
        }
    }
}
