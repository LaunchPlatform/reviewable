//! A grant and its results live only as long as the matching PR context.
use super::State;
use crate::analysis::TrustChoice;
use crate::settings::{TrustPolicy, UserSettings};
use crate::symbols::SymbolIndex;
use crate::ui::{AnalysisUpdate, logs::Logs, trust, worker::Worker};
use std::path::Path;
use std::sync::{Arc, OnceLock, mpsc};

enum Update {
    Stage(AnalyzerKind),
    Progress(crate::analysis::AnalysisProgress),
    Interactive(Arc<crate::analysis::hover::Client>),
}

#[derive(Default)]
pub(super) struct Analysis {
    choice: Option<TrustChoice>,
    syntax: Option<Arc<SymbolIndex>>,
    job: Option<Worker<String>>,
    started: Option<std::time::Instant>,
    updates: Option<mpsc::Receiver<AnalysisUpdate>>,
    note: String,
}

impl State {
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
        if number != *n || self.number() != Some(number) || self.reviewed_oid()? != oid {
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
                    AnalysisUpdate::Log(line) => {
                        logs.push(&line);
                        analysis.note = line;
                    }
                    AnalysisUpdate::Progress(progress) => {
                        analysis.note = crate::ui::app::format_analysis_progress(progress).0;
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
            if choice != TrustChoice::IsolatedRust
                && crate::git::commit_id(&root, "HEAD").as_deref() != Some(oid.as_str())
            {
                return "Host analysis requires the reviewed commit to be checked out. Using syntax only.".into();
            }
            crate::ui::app::run_selected_analysis(
                index,
                choice,
                &root,
                Some(&oid),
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
