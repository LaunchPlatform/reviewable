//! PR analysis belongs to one review context. Its syntax index stays available
//! during analysis and is restored immediately on cancellation or loss of trust.
use super::{State, Worker, tree};
use crate::analysis::{
    AnalysisOutcome, AnalyzerKind, TrustChoice,
    providers::{PrSnapshot, Provider, SwiftBuildDescription, Workspace},
};
use crate::symbols::SymbolIndex;
use std::{
    io::{self, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

type ResultIndex = Result<Arc<SymbolIndex>, String>;

enum Update {
    Partial(Arc<SymbolIndex>),
    Stage(AnalyzerKind),
    Progress(crate::analysis::AnalysisProgress),
    Interactive(Arc<crate::analysis::hover::Client>),
}

#[derive(Default)]
pub(super) struct Analysis {
    pub(super) eligible: bool,
    worker: Option<Worker<ResultIndex>>,
    analyzer: Option<AnalyzerKind>,
    progress: (String, Option<f32>),
    stages: Option<std::sync::mpsc::Receiver<Update>>,
    pub(super) interactive: Option<Arc<crate::analysis::hover::Client>>,
    result: Option<ResultIndex>,
}

impl State {
    pub(super) fn trusted_review(&self, trust: TrustChoice) -> bool {
        trust == TrustChoice::Trusted
            && !self.one_time_access
            && self.current().is_some_and(|p| {
                p.trusted
                    && p.identity
                        .as_ref()
                        .is_some_and(|author| author.repository.eq_ignore_ascii_case(&self.repo))
            })
    }

    fn can_analyze(&self, trust: TrustChoice) -> bool {
        self.trusted_review(trust)
            && self.current().is_some_and(|p| {
                self.snapshot_oid().is_some_and(|oid| {
                    oid == p.head_oid || p.commits.iter().any(|(id, _)| id == oid)
                })
            })
    }

    pub(super) fn poll_review_analysis(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        trust: TrustChoice,
    ) {
        if !self.can_analyze(trust) {
            if self.source_index.analysis.eligible || self.source_index.analysis.result.is_some() {
                let viewer = self.viewer.get_mut();
                if matches!(self.source_index.analysis.result, Some(Ok(_))) {
                    viewer.discard_semantic_inspection();
                }
                viewer.restore_syntax();
            }
            self.source_index.analysis = Analysis::default();
            return;
        }
        if let Some(client) = &self.source_index.analysis.interactive {
            let file = self
                .browsed_path()
                .or_else(|| {
                    self.changes()?
                        .files
                        .get(self.file?)
                        .map(|f| f.path.as_str())
                })
                .unwrap_or_default();
            let mut viewer = self.viewer.borrow_mut();
            let target = viewer
                .inspection_mut()
                .primary_path
                .as_ref()
                .map_or("", |view| view.path.target.as_str());
            client.focus.update(file, target);
        }
        let analysis = &mut self.source_index.analysis;
        let had_partial = matches!(analysis.result, Some(Ok(_)));
        let mut changed = false;
        analysis.eligible = true;
        if let Some(stages) = &analysis.stages {
            for stage in stages.try_iter() {
                match stage {
                    Update::Stage(kind) => {
                        analysis.analyzer = Some(kind);
                        analysis.progress = (String::new(), None);
                    }
                    Update::Progress(value) => {
                        analysis.progress = crate::ui::app::format_analysis_progress(value);
                    }
                    Update::Partial(index) => {
                        analysis.result = Some(Ok(index));
                        changed = true;
                    }
                    Update::Interactive(client) => analysis.interactive = Some(client),
                }
            }
        }
        if let Some(done) = Worker::poll(&mut analysis.worker) {
            analysis.stages = None;
            analysis.interactive = None;
            changed = true;
            analysis.result = Some(done.unwrap_or_else(|_| Err("PR analysis stopped.".into())));
        }
        if changed {
            if let Some(Ok(index)) = &analysis.result {
                self.viewer
                    .get_mut()
                    .inspection_mut()
                    .refresh_async(ctx, index);
            } else {
                let viewer = self.viewer.get_mut();
                if had_partial {
                    viewer.discard_semantic_inspection();
                }
                viewer.restore_syntax();
            }
        }
        if analysis.worker.is_some() || analysis.result.is_some() {
            return;
        }
        let Some(index) = self.source_index.index.clone() else {
            return;
        };
        let Some(analyzer) = Provider::first(&index, SwiftBuildDescription::Present) else {
            analysis.result = Some(Err("No supported language server for this revision.".into()));
            return;
        };
        let Some(tree) = self.snapshot_tree().cloned() else {
            return;
        };
        let oid = self.snapshot_oid().unwrap_or_default().to_owned();
        let root = root.to_owned();
        let analysis = &mut self.source_index.analysis;
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = ctx.clone();
        match Worker::start("review-analysis", ctx.clone(), move |cancel| {
            analyze(index, &tree.sources, &root, &oid, cancel, |kind| {
                if tx.send(kind).is_ok() {
                    wake.request_repaint();
                }
            })
        }) {
            Ok(worker) => {
                analysis.worker = Some(worker);
                analysis.stages = Some(rx);
                analysis.analyzer = Some(analyzer);
                ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            }
            Err(err) => analysis.result = Some(Err(err.to_string())),
        }
    }

    pub(in crate::ui) fn take_recovery(&mut self) -> Option<crate::ui::Cmd> {
        let (client, download) = self.viewer.get_mut().recovery.take()?;
        Some(crate::ui::Cmd::RecoverDependencies(client, download))
    }

    pub(in crate::ui) fn recovery_index(&self, trust: TrustChoice) -> Option<&Arc<SymbolIndex>> {
        let analysis = &self.source_index.analysis;
        if !self.can_analyze(trust) || analysis.worker.is_some() {
            return None;
        }
        analysis.result.as_ref()?.as_ref().ok()
    }

    pub(in crate::ui) fn install_recovery(&mut self, ctx: &egui::Context, index: Arc<SymbolIndex>) {
        self.viewer
            .get_mut()
            .inspection_mut()
            .refresh_async(ctx, &index);
        self.source_index.analysis.result = Some(Ok(index));
    }

    pub(super) fn project_index(&self) -> Option<Arc<SymbolIndex>> {
        self.snapshot_tree()?;
        match &self.source_index.analysis.result {
            Some(Ok(index)) => Some(Arc::clone(index)),
            _ => self.source_index.index.clone(),
        }
    }

    pub(super) fn analysis_status(&self) -> (&'static str, &str) {
        match &self.source_index.analysis.result {
            Some(Ok(_)) if self.source_index.analysis.worker.is_some() => {
                ("Trusted", "Resolving names for this PR revision")
            }
            Some(Ok(_)) => ("Analyzed", "Language server results for this PR revision"),
            Some(Err(message)) => ("Syntax only", message),
            None if self.source_index.analysis.eligible && self.source_index.error.is_none() => {
                ("Trusted", "Resolving names for this PR revision")
            }
            None => (
                "Syntax only",
                "Analysis requires a trusted project, a trusted PR author and supported sources.",
            ),
        }
    }

    pub(in crate::ui) fn analysis_progress(
        &self,
        phase: crate::ui::type_hover::Phase,
    ) -> (&str, Option<f32>) {
        if matches!(phase, crate::ui::type_hover::Phase::Analyzing(_)) {
            let (detail, fraction) = &self.source_index.analysis.progress;
            (detail, *fraction)
        } else {
            ("", None)
        }
    }

    pub(super) fn active_analyzer(&self) -> Option<AnalyzerKind> {
        let analysis = &self.source_index.analysis;
        analysis.worker.as_ref()?;
        analysis.analyzer
    }

    pub(in crate::ui) fn cancel_review_analysis(&mut self) {
        let analysis = &mut self.source_index.analysis;
        if analysis.worker.take().is_some() {
            analysis.stages = None;
            analysis.interactive = None;
            let viewer = self.viewer.get_mut();
            if matches!(analysis.result, Some(Ok(_))) {
                viewer.discard_semantic_inspection();
            }
            viewer.restore_syntax();
            analysis.result = Some(Err("PR analysis cancelled.".into()));
        }
    }
}

fn analyze(
    mut index: Arc<SymbolIndex>,
    sources: &tree::Sources,
    root: &Path,
    oid: &str,
    cancel: &AtomicBool,
    stage: impl Fn(Update),
) -> ResultIndex {
    let mut failure = None;
    let mut resolved = false;
    let swift_build = if index.has_swift_sources()
        && crate::sourcekit::checkout_build(root, cancel) != crate::sourcekit::SwiftBuild::Absent
    {
        SwiftBuildDescription::Present
    } else {
        SwiftBuildDescription::Absent
    };
    for provider in Provider::available(&index, swift_build) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        stage(Update::Stage(provider.kind));
        let mut last_update = std::time::Instant::now();
        let (outcome, hover) = match provider.kind {
            AnalyzerKind::Rust => match rust_snapshot(sources, cancel) {
                Ok(dir) => provider.run_interactive(
                    Workspace::PullRequest(dir),
                    cancel,
                    |progress| {
                        if progress.completed == 0
                            || Some(progress.completed) == progress.total
                            || last_update.elapsed().as_millis() >= 100
                        {
                            stage(Update::Progress(progress));
                            last_update = std::time::Instant::now();
                        }
                    },
                    |client| stage(Update::Interactive(client)),
                    Some(crate::analysis::schedule::Sweep {
                        publish: &mut |links| {
                            let mut partial = Arc::clone(&index);
                            Arc::make_mut(&mut partial).replace_semantic_cancellable(
                                AnalyzerKind::Rust,
                                links,
                                cancel,
                            );
                            if !cancel.load(Ordering::Relaxed) {
                                stage(Update::Partial(partial));
                            }
                            Ok(())
                        },
                    }),
                ),
                Err(err) => (
                    AnalysisOutcome::Failed(format!("Could not prepare the PR sources. {err}")),
                    None,
                ),
            },
            // Swift package evaluation can run plugins. Use only the trusted local
            // project and retain the provider's revision and checkout checks.
            _ => provider.run(Workspace::Checkout(root, Some(oid)), cancel, |_| {}),
        };
        match outcome {
            AnalysisOutcome::Cancelled => break,
            AnalysisOutcome::Failed(message) => failure = Some(message),
            AnalysisOutcome::Ready(links) if !links.is_empty() || hover.is_some() => {
                let _apply = crate::timing::Stage::worker("pr-apply");
                Arc::make_mut(&mut index).set_hover(provider.kind, hover);
                Arc::make_mut(&mut index).replace_semantic_cancellable(
                    provider.kind,
                    links,
                    cancel,
                );
                resolved = true;
            }
            AnalysisOutcome::Ready(_) => {}
        }
    }
    if resolved {
        Ok(index)
    } else {
        Err(failure.unwrap_or_else(|| "No names resolved for this PR revision.".into()))
    }
}

// Only materialize regular Rust sources and Cargo manifests. Do not inherit
// PR toolchain overrides, Cargo configuration, symlinks or build products.
fn rust_snapshot(sources: &tree::Sources, cancel: &AtomicBool) -> io::Result<PrSnapshot> {
    let _snapshot = crate::timing::Stage::worker("pr-snapshot");
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = PrSnapshot::new(builder.prefix("reviewable-pr-").tempdir()?);
    for (path, text) in sources {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        if !Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
            && !matches!(name, "Cargo.toml" | "Cargo.lock")
        {
            continue;
        }
        if !crate::worktree::safe_rel(path)
            || path.contains(['\\', ':'])
            || path
                .split('/')
                .any(|part| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git"))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = dir.path().join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::File::create_new(file)?.write_all(text.as_bytes())?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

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
        s.list[0].head_oid = "a".repeat(40);
        s.sync_trust(&[author]);
        s
    }

    #[test]
    fn startup_failure_or_cancellation_preserves_syntax_navigation() {
        for cancel in [true, false] {
            let mut s = trusted();
            let (tx, rx) = std::sync::mpsc::channel();
            s.source_index.analysis.worker = Some(Worker::fixture(Arc::default(), rx));
            s.viewer.get_mut().inspection_mut().primary_path = Some(
                crate::ui::fixtures::call_path_view("target", &[&["caller"]]),
            );
            if cancel {
                s.cancel_review_analysis();
            } else {
                tx.send(Err("server unavailable".into())).ok().unwrap();
                s.poll_review_analysis(
                    &egui::Context::default(),
                    Path::new("."),
                    TrustChoice::Trusted,
                );
            }
            assert!(s.viewer.get_mut().inspection_mut().primary_path.is_some());
        }
    }

    #[test]
    fn revocation_clears_the_partially_enriched_inspection() {
        let mut s = trusted();
        s.source_index.analysis.result = Some(Ok(Arc::default()));
        s.viewer.get_mut().inspection_mut().primary_path = Some(
            crate::ui::fixtures::call_path_view("target", &[&["caller"]]),
        );
        s.poll_review_analysis(
            &egui::Context::default(),
            Path::new("."),
            TrustChoice::Syntax,
        );
        assert!(s.viewer.get_mut().inspection_mut().primary_path.is_none());
    }

    #[test]
    fn both_grants_and_a_known_revision_are_required() {
        let mut s = trusted();
        assert!(s.can_analyze(TrustChoice::Trusted));
        for choice in [TrustChoice::Ask, TrustChoice::Syntax] {
            assert!(!s.can_analyze(choice));
        }
        s.commit = Some((
            super::super::CommitSelection::One {
                oid: "unrelated".into(),
            },
            super::super::Changes::default(),
        ));
        assert!(!s.can_analyze(TrustChoice::Trusted));
        s.commit = Some((
            super::super::CommitSelection::One {
                oid: s.list[0].commits[0].0.clone(),
            },
            super::super::Changes::default(),
        ));
        assert!(s.can_analyze(TrustChoice::Trusted));
        s.commit = None;
        s.one_time_access = true;
        s.sync_trust(&[]);
        assert!(s.snapshot_oid().is_some());
        assert!(!s.can_analyze(TrustChoice::Trusted));
    }

    #[test]
    fn hover_tracks_cached_review_until_metadata_refresh_stops() {
        use crate::ui::type_hover::Phase;
        let mut s = trusted();
        s.preview.changes = Some(super::super::Changes::default());
        s.worker = Some(Worker::fixture(
            Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        s.started = Some(Instant::now());
        assert_eq!(
            s.hover_phase(TrustChoice::Syntax, Duration::ZERO),
            Some(Phase::SyntaxOnly)
        );
        assert_eq!(
            s.hover_phase(TrustChoice::Trusted, Duration::ZERO),
            Some(Phase::Preparing)
        );
        s.worker = None;
        assert_eq!(
            s.hover_phase(TrustChoice::Trusted, Duration::ZERO),
            Some(Phase::SyntaxOnly)
        );
    }

    fn dependency_tab() -> (
        crate::ui::ReviewApp,
        std::sync::Weak<crate::analysis::hover::Client>,
    ) {
        use crate::analysis::hover::{Source, Target, fixture};
        use crate::ui::{ReviewApp, fixtures};
        let mut app = ReviewApp::new(None);
        let mut session =
            fixtures::file_session(".".into(), SymbolIndex::default(), "local.rs", "");
        session.center = crate::ui::SourceDocument::None;
        session.trust = TrustChoice::Trusted;
        app.session = Some(session);
        let mut s = super::super::source_index::tests::ready();
        s.generation = 1;
        s.list[0].identity = Some(s.sample_identity());
        let (client, _reply) = fixture();
        let weak = Arc::downgrade(&client);
        let mut index = SymbolIndex::default();
        index.rust_hover = Some(client);
        s.source_index.analysis.result = Some(Ok(Arc::new(index)));
        s.source_index.analysis.eligible = true;
        s.select_file(0);
        s.remember(app.tabs.active().id);
        app.tabs.active_mut().view = s.snapshot().unwrap();
        app.pulls = s;
        let dependency = crate::shell::ViewSnapshot::dependency(&Target {
            name: "Context".into(),
            line: 1,
            external: Some(Arc::new(Source {
                label: "egui/src/context.rs".into(),
                lines: vec!["pub struct Context;".into()],
                syntax: None,
            })),
            ..Default::default()
        })
        .unwrap();
        app.pulls.viewer.get_mut().request_navigation(
            crate::ui::text_view::PatchNavigation::Dependency(Box::new(dependency)),
        );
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
        assert!(app.pulls.source_index.analysis.worker.is_none());
    }

    #[test]
    fn suspended_review_releases_the_analyzer_on_close_or_revocation() {
        for action in ["close", "project", "author", "identity"] {
            let (mut app, client) = dependency_tab();
            assert!(client.upgrade().is_some());
            match action {
                "close" => app.close_tab(0),
                "project" => app.session.as_mut().unwrap().trust = TrustChoice::Syntax,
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
        app.pulls.list[0].head_oid = "b".repeat(40);
        app.select_tab(0);
        app.poll_background(&egui::Context::default());
        assert!(client.upgrade().is_none());
        assert!(app.pulls.project_index().is_none());
    }

    #[test]
    fn mixed_review_stops_reporting_rust_when_swift_starts() {
        use crate::ui::type_hover::Phase;
        let mut s = trusted();
        let (_result, rx) = std::sync::mpsc::channel();
        let (tx, stages) = std::sync::mpsc::channel();
        s.source_index.started = Some(Instant::now());
        s.source_index.analysis.worker = Some(Worker::fixture(Arc::default(), rx));
        s.source_index.analysis.stages = Some(stages);
        s.source_index.analysis.analyzer = Some(AnalyzerKind::Rust);
        assert!(tx.send(Update::Stage(AnalyzerKind::Swift)).is_ok());
        s.poll_review_analysis(
            &egui::Context::default(),
            Path::new("."),
            TrustChoice::Trusted,
        );
        assert_eq!(
            s.project_phase(Duration::ZERO),
            Some(Phase::Analyzing(AnalyzerKind::Swift))
        );
        s.cancel_review_analysis();
        assert_eq!(s.project_phase(Duration::ZERO), Some(Phase::SyntaxOnly));
    }

    #[test]
    fn demoting_either_grant_or_cancelling_drops_even_a_queued_result() {
        use crate::ui::type_hover::Phase;
        for action in ["project", "author", "cancel"] {
            let mut s = trusted();
            let flag = Arc::new(AtomicBool::default());
            let (tx, rx) = std::sync::mpsc::channel();
            s.source_index.analysis.worker = Some(Worker::fixture(Arc::clone(&flag), rx));
            s.source_index.started = Some(Instant::now());
            s.source_index.analysis.analyzer = Some(AnalyzerKind::Rust);
            s.source_index.analysis.eligible = true;
            let (client, _reply) = crate::analysis::hover::fixture();
            let early = Arc::downgrade(&client);
            s.source_index.analysis.interactive = Some(client);
            assert_eq!(
                s.hover_phase(TrustChoice::Trusted, Duration::ZERO),
                Some(Phase::Analyzing(AnalyzerKind::Rust))
            );
            tx.send(Ok(Arc::new(SymbolIndex::default()))).ok().unwrap();
            match action {
                "project" => s.poll_review_analysis(
                    &egui::Context::default(),
                    Path::new("."),
                    TrustChoice::Syntax,
                ),
                "author" => s.sync_trust(&[]),
                _ => s.cancel_review_analysis(),
            }
            assert!(flag.load(Ordering::Relaxed));
            assert!(early.upgrade().is_none());
            assert_eq!(s.analysis_status().0, "Syntax only");
            assert_eq!(
                s.hover_phase(TrustChoice::Trusted, Duration::ZERO),
                Some(Phase::SyntaxOnly)
            );
        }
    }

    fn sources() -> tree::Sources {
        [
            (
                "Cargo.toml",
                "[package]\nname = \"review_example\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            (
                "src/lib.rs",
                "mod other;\npub fn caller() { other::make().helper(); }\n",
            ),
            ("src/other.rs", "pub struct Review;\nimpl Review { pub fn helper(&self) {} }\npub fn make() -> Review { Review }\n"),
            (".cargo/config.toml", "ignored"),
            ("rust-toolchain.toml", "ignored"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect()
    }

    // On process exit Rust can terminate a detached worker before it has
    // reaped its child and removed the private review directory.
    #[test]
    fn shutdown_allows_the_worker_to_remove_its_pr_sources() {
        let dir = rust_snapshot(&sources(), &AtomicBool::default()).unwrap();
        let path = dir.path().to_owned();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            drop(dir);
        });
        crate::wait_for_pr_cleanup();
        let removed = !path.exists();
        worker.join().unwrap();
        assert!(removed, "PR sources still present when the process exits");
    }

    #[test]
    fn rust_sources_are_temporary_and_exclude_tool_overrides() {
        let cancel = AtomicBool::default();
        let mut files = sources();
        let dir = rust_snapshot(&files, &cancel).unwrap();
        let root = dir.path().to_owned();
        assert_eq!(
            std::fs::read_to_string(root.join("src/lib.rs")).unwrap(),
            files["src/lib.rs"]
        );
        assert!(root.join("Cargo.toml").is_file());
        assert!(!root.join(".cargo").exists());
        assert!(!root.join("rust-toolchain.toml").exists());
        drop(dir);
        assert!(!root.exists());
        files.insert("../escape.rs".into(), String::new());
        assert!(rust_snapshot(&files, &cancel).is_err());
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            rust_snapshot(&files, &cancel).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    #[ignore = "requires a local rust-analyzer component"]
    fn rust_analyzer_resolves_the_pr_without_a_matching_checkout() {
        let mut files = sources();
        files.insert("src/lib.rs".into(), "mod other;\npub fn caller() { other::make().helper(); }\nfn local() { let number = 42u32; }\nfn make_review() { let item = other::make(); }\n".into());
        let cancel = AtomicBool::default();
        let oid = "a".repeat(40);
        let index = Arc::new(SymbolIndex::from_source_tree(
            &files,
            &oid,
            crate::git::review::Retention::Session,
            &cancel,
        ));
        assert!(index.semantic_queries().iter().any(|q| q.name == "helper"));
        let local = tempfile::tempdir().unwrap();
        let resolved = analyze(
            Arc::clone(&index),
            &files,
            local.path(),
            &oid,
            &cancel,
            |_| {},
        )
        .unwrap();
        assert!(resolved.has_semantic(AnalyzerKind::Rust));
        let (tx, rx) = std::sync::mpsc::channel();
        let ticket = resolved
            .rust_hover
            .as_ref()
            .unwrap()
            .request("src/lib.rs", 2, 17, move || {
                let _ = tx.send(());
            })
            .unwrap();
        rx.recv_timeout(Duration::from_secs(45)).unwrap();
        assert_eq!(ticket.text(), Some("let number: u32"));
        let (tx, rx) = std::sync::mpsc::channel();
        let ticket = resolved
            .rust_hover
            .as_ref()
            .unwrap()
            .request("src/lib.rs", 3, 23, move || {
                let _ = tx.send(());
            })
            .unwrap();
        rx.recv_timeout(Duration::from_secs(45)).unwrap();
        let target = &ticket.info().unwrap().targets[0];
        assert_eq!(target.name, "Review");
        assert_eq!(target.path, "src/other.rs");
        assert_eq!(target.line, 1);
        assert!(target.primary && target.external.is_none());
        let helper = resolved.symbol_at("src/other.rs", 2, "helper").unwrap();
        assert!(helper.address.contains(&oid));
        let path = resolved.call_path_for(&helper.address);
        assert!(
            path.chains
                .iter()
                .flatten()
                .any(|site| site.name == "caller" && site.path == "src/lib.rs")
        );
        assert!(!index.has_semantic(AnalyzerKind::Rust));
        assert!(local.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    #[ignore = "requires a local rust-analyzer component"]
    fn rust_hover_keeps_reload_inputs_until_the_last_client_closes() {
        let mut files = sources();
        files.remove("src/other.rs");
        files.insert(
            "src/lib.rs".into(),
            "fn demo() { let count = 42usize; }".into(),
        );
        let cancel = AtomicBool::default();
        let index = SymbolIndex::from_source_tree(
            &files,
            &"b".repeat(40),
            crate::git::review::Retention::Session,
            &cancel,
        );
        assert!(index.semantic_queries().is_empty());
        let provider = Provider::available(&index, SwiftBuildDescription::Absent)
            .pop()
            .unwrap();
        let dir = rust_snapshot(&files, &cancel).unwrap();
        let path = dir.path().to_owned();
        let (result, client) = provider.run(Workspace::PullRequest(dir), &cancel, |_| {});
        assert!(matches!(result, AnalysisOutcome::Ready(_)), "{result:?}");
        let client = client.unwrap();
        // A late rust-analyzer reload reads the manifest from disk, even
        // after the server has received every document via didOpen.
        let manifest = path.join("Cargo.toml");
        assert_eq!(
            std::fs::read_to_string(&manifest).unwrap(),
            files["Cargo.toml"]
        );
        let other = Arc::clone(&client);
        drop(client);
        let (tx, rx) = std::sync::mpsc::channel();
        let ticket = other
            .request("src/lib.rs", 0, 16, move || {
                let _ = tx.send(());
            })
            .unwrap();
        rx.recv_timeout(Duration::from_secs(45)).unwrap();
        assert_eq!(ticket.text(), Some("let count: usize"));
        assert!(manifest.is_file());
        drop(other);
        crate::wait_for_pr_cleanup();
        assert!(!path.exists());
    }

    #[test]
    #[ignore = "requires rust-analyzer, rust-src and cached egui dependencies"]
    fn rust_hover_infers_dependency_method_results() {
        let files = tree::Sources::from([
            ("Cargo.toml".into(), "[package]\nname = 'hover_sample'\nversion = '0.1.0'\nedition = '2024'\n[dependencies]\negui = '0.37'\n".into()),
            ("src/lib.rs".into(), "pub fn show(ui: &egui::Ui) {\n    let ctx = ui.ctx();\n    let pointer = ctx.input(|input| input.pointer.hover_pos());\n}\nfn open_documents(files: &[(String, String)]) {\n    for (file, text) in files { drop(file); }\n}".into()),
        ]);
        let cancel = AtomicBool::default();
        let oid = "a".repeat(40);
        let index = SymbolIndex::from_source_tree(
            &files,
            &oid,
            crate::git::review::Retention::Session,
            &cancel,
        );
        let local = tempfile::tempdir().unwrap();
        let resolved =
            analyze(Arc::new(index), &files, local.path(), &oid, &cancel, |_| {}).unwrap();
        let client = resolved.rust_hover.as_ref().unwrap();
        for (line, column, expected, name) in [
            (1, 8, "let ctx: &Context", "Context"),
            (2, 8, "let pointer: Option<Pos2>", "Pos2"),
            (5, 9, "let file: &String", "String"),
        ] {
            let (tx, rx) = std::sync::mpsc::channel();
            let ticket = client
                .request("src/lib.rs", line, column, move || {
                    let _ = tx.send(());
                })
                .unwrap();
            rx.recv_timeout(Duration::from_secs(45)).unwrap();
            assert_eq!(ticket.text(), Some(expected));
            let info = ticket.info().unwrap();
            assert!(
                info.targets
                    .iter()
                    .any(|t| t.external.is_some() && t.name == name)
            );
        }
    }

    // Without cached dependencies the analyzer says "ui: &{unknown}" even
    // though the parameter names its type. Both declaration and use should
    // retain the written type without inventing a type-definition target.
    #[test]
    #[ignore = "requires a local rust-analyzer component"]
    fn rust_hover_preserves_written_types_without_dependencies() {
        let mut files = sources();
        files.remove("src/other.rs");
        files.insert(
            "src/lib.rs".into(),
            "pub fn show(ui: &missing::Ui) {\n    let _ = ui;\n}".into(),
        );
        let cancel = AtomicBool::default();
        let oid = "a".repeat(40);
        let index = SymbolIndex::from_source_tree(
            &files,
            &oid,
            crate::git::review::Retention::Session,
            &cancel,
        );
        let local = tempfile::tempdir().unwrap();
        let resolved =
            analyze(Arc::new(index), &files, local.path(), &oid, &cancel, |_| {}).unwrap();
        let client = resolved.rust_hover.as_ref().unwrap();
        for (line, column) in [(0, 12), (1, 12)] {
            let (tx, rx) = std::sync::mpsc::channel();
            let ticket = client
                .request("src/lib.rs", line, column, move || {
                    let _ = tx.send(());
                })
                .unwrap();
            rx.recv_timeout(Duration::from_secs(45)).unwrap();
            assert_eq!(ticket.text(), Some("ui: &missing::Ui"));
            assert!(ticket.info().unwrap().targets.is_empty());
        }
    }
}
#[cfg(test)]
mod benchmark;
