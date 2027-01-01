//! One immutable tree per active PR comparison. Replacing the index state drops its
//! worker receivers, so late results cannot be published into the next tab.
use super::{CommitSelection, SourceDocument, State, Worker, tree};
use crate::symbols::SymbolIndex;
use crate::ui::type_hover::Phase;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct PrSourceIndexState {
    key: Option<(u64, String)>,
    loader: Option<Worker<Result<tree::Tree, &'static str>>>,
    tree: Option<Arc<tree::Tree>>,
    indexing: Option<Worker<Arc<SymbolIndex>>>,
    pub analysis: super::analysis::Analysis,
    pub index: Option<Arc<SymbolIndex>>,
    pub error: Option<&'static str>,
    pub started: Option<std::time::Instant>,
    pub catalog: Arc<[crate::git::ChangedFile]>,
}

// Retain at most one trusted comparison while its tab is behind a source tab.
// The viewer, image permissions and review controls still close normally.
pub(super) struct Parked {
    tab: u64,
    author: crate::settings::PrAuthor,
    source_index: PrSourceIndexState,
}

#[derive(Default)]
pub(super) struct Browser {
    pub target: Option<crate::shell::PullFile>,
    pub center: Option<SourceDocument>,
    pub error: Option<&'static str>,
    worker: Option<Worker<Option<SourceDocument>>>,
}

impl State {
    pub(in crate::ui) fn browsed_path(&self) -> Option<&str> {
        self.browser
            .target
            .as_ref()
            .map(|t| t.path.as_str())
            .or_else(|| Some(&self.changes()?.files.get(self.file?)?.path))
    }

    pub(in crate::ui) fn snapshot_oid(&self) -> Option<&str> {
        let p = self.current()?;
        if self.preview.changes.is_some()
            || p.status == super::PullStatus::Unavailable
            || self.request_awaiting_trust.is_some()
            || !(p.trusted || self.one_time_access)
        {
            return None;
        }
        Some(match self.commit.as_ref().map(|c| &c.0) {
            Some(CommitSelection::One { oid }) => oid,
            Some(CommitSelection::Pair { head_oid, .. }) => head_oid,
            _ => &p.head_oid,
        })
    }

    pub(in crate::ui) fn snapshot_tree(&self) -> Option<&Arc<tree::Tree>> {
        let (n, id) = self.source_index.key.as_ref()?;
        if *n != self.number()? || id != self.snapshot_oid()? {
            return None;
        }
        self.source_index.tree.as_ref()
    }

    pub(in crate::ui) fn review_catalog(&self) -> Arc<[crate::git::ChangedFile]> {
        Arc::clone(&self.source_index.catalog)
    }

    pub(in crate::ui) fn change_index(&self, path: &str) -> Option<usize> {
        self.changes()?.files.iter().position(|f| f.path == path)
    }

    pub(in crate::ui) fn sync_parked(
        &mut self,
        tabs: &crate::shell::TabStrip,
        trust: crate::analysis::TrustChoice,
    ) {
        use crate::shell::InternalPage;
        if trust != crate::analysis::TrustChoice::Trusted {
            self.parked = None;
            return;
        }
        if !matches!(
            tabs.active().view.kind.workspace(),
            Some(InternalPage::PullRequest(_))
        ) && !self.writing
            && self.source_index.analysis.eligible
            && self.trusted_review(trust)
            && let Some(tab) = self.visit.tab
            && let Some(author) = self.current().and_then(|p| p.identity.clone())
        {
            self.parked = Some(Box::new(Parked {
                tab,
                author,
                source_index: std::mem::take(&mut self.source_index),
            }));
        }
        if let Some(saved) = &self.parked {
            let Some((number, _)) = saved.source_index.key.as_ref() else {
                self.parked = None;
                return;
            };
            if !tabs.tabs().iter().any(|t| {
                t.id == saved.tab
                    && t.view.kind.workspace() == Some(InternalPage::PullRequest(*number))
            }) || !self.list.iter().any(|p| {
                p.number == *number && p.trusted && p.identity.as_ref() == Some(&saved.author)
            }) {
                self.parked = None;
            }
        }
    }

    pub(in crate::ui) fn poll_source_index(
        &mut self,
        ctx: &egui::Context,
        root: &std::path::Path,
        trust: crate::analysis::TrustChoice,
    ) {
        if self
            .parked
            .as_ref()
            .is_some_and(|saved| Some(saved.tab) == self.visit.tab)
            && let Some(saved) = self.parked.take()
            && self.trusted_review(trust)
            && self.current().and_then(|p| p.identity.as_ref()) == Some(&saved.author)
        {
            // poll_tree checks the PR, revision and backing store before polling any worker.
            self.source_index = saved.source_index;
        }
        self.poll_tree(ctx, root, trust);
        self.viewer.get_mut().phase = self.hover_phase(trust, crate::ui::app::PROGRESS_SHOW_DELAY);
    }

    pub(super) fn hover_phase(
        &self,
        trust: crate::analysis::TrustChoice,
        delay: std::time::Duration,
    ) -> Option<Phase> {
        let eligible = if self.preview.changes.is_some() {
            self.trusted_review(trust)
        } else {
            self.source_index.analysis.eligible
        };
        if !eligible {
            return Some(Phase::SyntaxOnly);
        }
        self.project_phase(delay)
    }

    // Syntax indexing also runs when the review cannot start a language server.
    pub(in crate::ui) fn project_phase(&self, delay: std::time::Duration) -> Option<Phase> {
        if self.preview.changes.is_some() && self.worker.is_some() {
            return self
                .started
                .filter(|t| t.elapsed() >= delay)
                .map(|_| Phase::Preparing);
        }
        let state = &self.source_index;
        let phase = if state.loader.is_some() {
            Phase::Preparing
        } else if state.indexing.is_some() {
            Phase::Indexing
        } else if let Some(analyzer) = self.active_analyzer() {
            Phase::Analyzing(analyzer)
        } else {
            return Some(Phase::SyntaxOnly);
        };
        // Keep the indicator visible as the same revision moves between workers.
        state
            .started
            .filter(|t| t.elapsed() >= delay)
            .map(|_| phase)
    }

    fn poll_tree(
        &mut self,
        ctx: &egui::Context,
        root: &std::path::Path,
        trust: crate::analysis::TrustChoice,
    ) {
        let Some((n, id)) = self.number().zip(self.snapshot_oid()) else {
            self.source_index = PrSourceIndexState::default();
            return;
        };
        let Some(store) = self
            .changes()
            .filter(|c| c.revisions.after_oid == id)
            .and_then(|c| c.revisions.store.clone())
        else {
            self.source_index = PrSourceIndexState::default();
            return;
        };
        if !self
            .source_index
            .key
            .as_ref()
            .is_some_and(|(a, b)| *a == n && b == id)
        {
            let oid = id.to_owned();
            let dir = Arc::clone(&store);
            self.source_index = PrSourceIndexState {
                key: Some((n, oid.clone())),
                started: Some(std::time::Instant::now()),
                ..Default::default()
            };
            ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            match Worker::queued(
                crate::ui::worker::Priority::Project,
                ctx.clone(),
                move |cancel| tree::load(&oid, &dir.root, cancel),
            ) {
                Ok(w) => self.source_index.loader = Some(w),
                Err(_) => {
                    self.source_index.error = Some("Could not start the PR source tree worker.");
                }
            }
        }
        if let Some(changes) = self.changes()
            && self.source_index.catalog.len() != changes.files.len()
        {
            self.source_index.catalog = changes.files.clone().into();
        }
        if let Some(result) = Worker::poll(&mut self.source_index.loader) {
            match result.unwrap_or(Err("PR source tree worker stopped.")) {
                Err(error) => self.source_index.error = Some(error),
                Ok(tree) => {
                    let tree = Arc::new(tree);
                    self.source_index.tree = Some(Arc::clone(&tree));
                    let oid = self.snapshot_oid().unwrap_or_default().to_owned();
                    self.source_index.indexing = Worker::queued(
                        crate::ui::worker::Priority::Project,
                        ctx.clone(),
                        move |cancel| {
                            Arc::new(SymbolIndex::from_source_tree(
                                &tree.sources,
                                &oid,
                                store.retention(),
                                cancel,
                            ))
                        },
                    )
                    .ok();
                }
            }
        }
        if let Some(Ok(index)) = Worker::poll(&mut self.source_index.indexing) {
            self.viewer
                .get_mut()
                .inspection_mut()
                .refresh_async(ctx, &index);
            self.source_index.index = Some(index);
        }
        if let Some(index) = self.project_index() {
            self.viewer.get_mut().inspection_mut().poll_refresh(&index);
        }
        self.poll_review_analysis(ctx, root, trust);
        self.poll_browser(ctx);
    }

    pub(super) fn browse(&mut self, file: crate::shell::PullFile) {
        self.browser = Browser {
            target: Some(file),
            ..Default::default()
        };
        self.file = None;
        self.hunk = None;
        self.visit.pending = None;
        self.viewer.get_mut().switch_file();
        self.visit.changed = true;
        self.restore_file();
    }

    fn poll_browser(&mut self, ctx: &egui::Context) {
        let Some(target) = self.browser.target.clone() else {
            return;
        };
        if self.browser.center.is_some() || self.browser.error.is_some() {
            return;
        }
        if self.browser.worker.is_none() {
            let Some(tree) = self.snapshot_tree().cloned() else {
                return;
            };
            let path = target.path.clone();
            let retention = if self.one_time_access {
                crate::git::review::Retention::Session
            } else {
                crate::git::review::Retention::Persistent
            };
            self.browser.worker = Worker::queued(
                crate::ui::worker::Priority::Visible,
                ctx.clone(),
                move |cancel| {
                    let text = tree.sources.get(&path)?;
                    let diff = crate::git::full_file_diff(Some(text), Some(text)).ok()?;
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return None;
                    }
                    let blob = crate::highlight::Blob::new(&path, text.clone(), retention);
                    let mut parsed = crate::diff::parse_unified_cancellable(&diff, cancel);
                    parsed.sources = Some(crate::diff::RevisionText {
                        new: Some(Arc::clone(&blob)),
                        old: Some(blob),
                    });
                    Some(SourceDocument::prepare_diff(
                        path,
                        parsed,
                        super::DiffOrigin::GitHub,
                        cancel,
                    ))
                },
            )
            .ok();
            if self.browser.worker.is_none() {
                self.browser.error = Some("Could not start the file worker.");
            }
        }
        if let Some(result) = Worker::poll(&mut self.browser.worker) {
            self.browser.center = result.ok().flatten();
            if self.browser.center.is_none() {
                self.browser.error = Some("This file is binary or unavailable at this revision.");
            } else {
                self.viewer.get_mut().initial_line = Some((target.line, target.span));
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ui::pulls::{Event, NavKey};
    #[test]
    fn review_status_tracks_preparation_and_indexing_without_hover() {
        use std::time::{Duration, Instant};
        let mut app = crate::ui::ReviewApp::new(None);
        app.pulls = State::sample();
        app.tabs.active_mut().view = app.pulls.snapshot().unwrap();
        let ctx = egui::Context::default();
        let labels = |app: &crate::ui::ReviewApp| {
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.status_bar(ui, &mut Vec::new());
            });
            let text = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            output.drop_without_applying_deltas();
            text
        };
        app.pulls.source_index.started = Some(Instant::now());
        app.pulls.source_index.loader = Some(Worker::fixture(
            Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        app.progress_show_delay = Duration::MAX;
        assert!(!labels(&app).contains("Preparing project"));
        app.progress_show_delay = Duration::ZERO;
        assert!(labels(&app).contains("Preparing project"));
        app.pulls.source_index.loader = None;
        app.pulls.source_index.indexing = Some(Worker::fixture(
            Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        let text = labels(&app);
        assert!(text.contains("Indexing symbols"), "{text}");
        assert!(!text.contains("Cancel"));
        app.pulls.source_index.indexing = None;
        assert!(!labels(&app).contains("Indexing symbols"));
    }

    #[test]
    fn hover_tracks_tree_and_index_workers_without_restarting_the_delay() {
        use crate::analysis::TrustChoice::Trusted;
        use std::time::{Duration, Instant};
        let mut s = State::sample();
        s.source_index.started = Some(Instant::now());
        s.source_index.loader = Some(Worker::fixture(
            Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        assert_eq!(
            s.hover_phase(Trusted, Duration::ZERO),
            Some(Phase::SyntaxOnly)
        );
        s.source_index.analysis.eligible = true;
        assert_eq!(s.hover_phase(Trusted, Duration::MAX), None);
        assert_eq!(
            s.hover_phase(Trusted, Duration::ZERO),
            Some(Phase::Preparing)
        );
        s.source_index.loader = None;
        s.source_index.indexing = Some(Worker::fixture(
            Arc::default(),
            std::sync::mpsc::channel().1,
        ));
        assert_eq!(
            s.hover_phase(Trusted, Duration::ZERO),
            Some(Phase::Indexing)
        );
        s.source_index.indexing = None;
        assert_eq!(
            s.hover_phase(Trusted, Duration::ZERO),
            Some(Phase::SyntaxOnly)
        );
    }

    #[test]
    #[ignore = "requires rust-analyzer"]
    fn pr_hover_precedes_bulk_completion() {
        use std::time::{Duration, Instant};
        let mut state = ready();
        state.list[0].identity = Some(state.sample_identity());
        let oid = state.snapshot_oid().unwrap().to_owned();
        let tree = Arc::get_mut(state.source_index.tree.as_mut().unwrap()).unwrap();
        tree.sources.insert(
            "Cargo.toml".into(),
            "[package]\nname='sample'\nversion='0.1.0'\nedition='2024'".into(),
        );
        let mut source = "fn main() { let number = 42u32; }\n".to_owned();
        for n in 0..2000 {
            use std::fmt::Write as _;
            writeln!(source, "fn f{n}() {{ main(); }}").unwrap();
        }
        tree.sources.insert("src/main.rs".into(), source);
        state.source_index.index = Some(Arc::new(SymbolIndex::from_source_tree(
            &tree.sources,
            &oid,
            crate::git::review::Retention::Session,
            &std::sync::atomic::AtomicBool::default(),
        )));
        let start = Instant::now();
        let ctx = egui::Context::default();
        loop {
            state.poll_review_analysis(
                &ctx,
                std::path::Path::new("."),
                crate::analysis::TrustChoice::Trusted,
            );
            assert!(
                state.active_analyzer().is_some(),
                "finished without interactive hover"
            );
            if let Some(client) = state.source_index.analysis.interactive.as_ref() {
                let (tx, rx) = std::sync::mpsc::channel();
                let ticket = client
                    .request("src/main.rs", 0, 16, move || {
                        let _ = tx.send(());
                    })
                    .unwrap();
                rx.recv_timeout(Duration::from_secs(30)).unwrap();
                assert_eq!(ticket.text(), Some("let number: u32"));
                state.cancel_review_analysis();
                assert!(state.source_index.analysis.interactive.is_none());
                // The test process may exit immediately after this test.
                crate::wait_for_pr_cleanup();
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub(in crate::ui::pulls) fn ready() -> State {
        ready_with_main("mod helper;\nfn main(){ helper::remote_only(); }\n")
    }

    fn ready_with_main(main: &str) -> State {
        use crate::test_support::{TempDir, git};
        let root = TempDir::with_files(
            "reviewable-ai-state",
            &[
                ("src/helper.rs", "pub fn remote_only() {}\n"),
                ("src/main.rs", main),
            ],
        );
        git(&root, &["init"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "sources"]);
        let mut state = State::sample();
        state.list[0].head_oid = crate::git::commit_id(&root, "HEAD").unwrap();
        let rev = &mut Arc::make_mut(&mut state.details.as_mut().unwrap().changes).revisions;
        rev.after_oid.clone_from(&state.list[0].head_oid);
        rev.store = Some(Arc::new(
            crate::git::review::Store::open(&root, crate::git::review::Retention::Persistent)
                .unwrap(),
        ));
        state.repo = "org/main".into();
        let ctx = egui::Context::default();
        for _ in 0..400 {
            state.poll_source_index(
                &ctx,
                std::path::Path::new("."),
                crate::analysis::TrustChoice::Syntax,
            );
            if state.source_index.index.is_some() {
                return state;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("missing review sources: {:?}", state.source_index.error)
    }

    #[test]
    fn file_preview_picks_up_project_callers_on_refresh() {
        use crate::ui::inspection::{InspectionSource, place_call_path};
        use crate::ui::tool_dock::ToolDockState;
        use std::time::{Duration, Instant};
        let mut state = ready();
        let path = "src/helper.rs";
        let blob = crate::highlight::Blob::new(
            path,
            "pub fn remote_only() {}\n".into(),
            crate::git::review::Retention::Session,
        );
        let index = SymbolIndex::from_source_file(
            path,
            &blob,
            state.snapshot_oid().unwrap(),
            &std::sync::atomic::AtomicBool::default(),
        );
        let target = index.symbol_at(path, 1, "remote_only").unwrap();
        let view = crate::ui::call_path::CallPathView::retarget(&index, &target.address).unwrap();
        place_call_path(
            state.viewer.get_mut().inspection_mut(),
            InspectionSource::After,
            view,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        state.source_index.indexing = Some(Worker::fixture(Arc::default(), rx));
        state.source_index.started = Instant::now().checked_sub(Duration::from_secs(1));
        let project = state.source_index.index.take().unwrap();
        let ctx = egui::Context::default();
        let frame = |state: &State, events| {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500., 550.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| state.show_tool_dock(ui, &mut ToolDockState::default()),
            );
            let mut labels = String::new();
            let mut button = None;
            for shape in &output.shapes {
                if let egui::Shape::Text(t) = &shape.shape {
                    labels.push_str(t.galley.text());
                    if t.galley.text().contains("Refresh") {
                        button = Some(t.visual_bounding_rect().center());
                    }
                }
            }
            output.drop_without_applying_deltas();
            (labels, button)
        };
        // A fast inspection without a visible indexing phase must not flash.
        let indexing = state.source_index.indexing.take();
        state
            .viewer
            .get_mut()
            .inspection_mut()
            .refresh_async(&ctx, &project);
        let (labels, _) = frame(&state, vec![]);
        assert!(!labels.contains("Processing files"), "{labels}");
        state.source_index.indexing = indexing;
        let (labels, button) = frame(&state, vec![]);
        assert!(
            labels.contains("Processing files") && labels.contains("Preview"),
            "{labels}"
        );
        assert!(button.is_none());
        // The index can finish a frame before the map worker delivers its result.
        let indexing = state.source_index.indexing.take();
        state
            .viewer
            .get_mut()
            .inspection_mut()
            .refresh_async(&ctx, &project);
        let (labels, button) = frame(&state, vec![]);
        assert!(
            labels.contains("Processing files"),
            "Premature final result: {labels}"
        );
        assert!(button.is_none());
        state.source_index.indexing = indexing;
        tx.send(project).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            state.poll_source_index(
                &ctx,
                std::path::Path::new("."),
                crate::analysis::TrustChoice::Syntax,
            );
            if state.viewer.get_mut().inspection_mut().refresh.is_none() {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
        }
        let (labels, button) = frame(&state, vec![]);
        assert!(!labels.contains("Processing files"), "{labels}");
        let pos = button.unwrap_or_else(|| panic!("Missing Refresh: {labels}"));
        for pressed in [true, false] {
            frame(
                &state,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let view = state
            .viewer
            .get_mut()
            .inspection_mut()
            .current_path
            .as_ref()
            .unwrap();
        assert_eq!(view.path.chains[0][0].name, "main");
        assert_eq!(view.path.address, target.address);
    }

    #[test]
    fn reviewed_files_search_and_index_share_the_same_revision() {
        let mut state = ready();
        let tree = state.snapshot_tree().unwrap();
        assert_eq!(&*tree.paths, ["src/helper.rs", "src/main.rs"]);
        assert_eq!(tree.root.children[0].children.len(), 2);
        let query = crate::search::SearchQuery {
            text: "remote_only".into(),
            include: "**/main.rs".into(),
            ..Default::default()
        };
        let crate::search::SearchOutcome::Ready(results) = crate::search::search_review(
            &tree.sources,
            &query,
            &std::sync::atomic::AtomicBool::default(),
            |_| {},
        ) else {
            panic!()
        };
        assert_eq!(results.total_matches, 1);
        assert_eq!(results.files[0].path, "src/main.rs");
        assert_eq!(results.files[0].matches[0].line, 2);
        let symbol = state
            .source_index
            .index
            .as_ref()
            .unwrap()
            .symbol_at("src/helper.rs", 1, "remote_only")
            .unwrap();
        assert!(symbol.address.contains(&state.list[0].head_oid));
        state.commit = Some((
            CommitSelection::Pair {
                base_oid: "bbb".into(),
                head_oid: "ccc".into(),
                anchor_oid: "bbb".into(),
            },
            super::super::Changes::default(),
        ));
        assert_eq!(state.snapshot_oid(), Some("ccc"));
        assert!(state.snapshot_tree().is_none());
        state.poll_source_index(
            &egui::Context::default(),
            std::path::Path::new("."),
            crate::analysis::TrustChoice::Syntax,
        );
        assert!(state.source_index.index.is_none());
        assert!(state.source_index.tree.is_none());
        state.sync_trust(&[]);
        assert!(state.source_index.tree.is_none());
    }

    #[test]
    fn markdown_first_frame_opens_in_preview_from_review_tree() {
        use crate::ui::{Cmd, ReviewApp, SidebarTab, fixtures};
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        app.repaint_ctx.set(ctx.clone()).ok();
        app.session = Some(fixtures::file_session(
            ".".into(),
            SymbolIndex::default(),
            "local.rs",
            "checkout",
        ));
        app.pulls = ready();
        Arc::get_mut(app.pulls.source_index.tree.as_mut().unwrap())
            .unwrap()
            .sources
            .insert("docs/file-switch.md".into(), "# Timing files".into());
        app.apply(Cmd::PullRequest(Event::File(0)));
        app.apply(Cmd::SidebarTab(SidebarTab::Files));
        app.apply(Cmd::File {
            path: "docs/file-switch.md".into(),
            new_tab: false,
        });

        for _ in 0..400 {
            app.poll_background(&ctx);
            if let Some(center) = app.pulls.review_document() {
                assert!(
                    matches!(center, SourceDocument::Diff { path, .. } if path == "docs/file-switch.md")
                );
                assert!(app.pulls.viewer.borrow_mut().preview().active(center));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("review file did not load");
    }

    #[test]
    fn sidebar_file_opens_in_the_review_and_working_tree_exits() {
        use crate::ui::{Cmd, ReviewApp, SidebarTab, fixtures};
        let mut app = ReviewApp::new(None);
        app.repaint_ctx.set(egui::Context::default()).ok();
        app.session = Some(fixtures::file_session(
            ".".into(),
            SymbolIndex::default(),
            "local.rs",
            "checkout",
        ));
        app.pulls = ready();
        let head = app.pulls.list[0].head_oid.clone();
        app.apply(Cmd::PullRequest(Event::File(0)));
        app.apply(Cmd::SidebarTab(SidebarTab::Git));
        assert_eq!(app.pulls.snapshot_oid(), Some(head.as_str()));
        app.apply(Cmd::SidebarTab(SidebarTab::Files));
        app.apply(Cmd::File {
            path: "src/helper.rs".into(),
            new_tab: true,
        });
        let view = &app.tabs.active().view;
        assert!(view.address.contains("/pull/248/tree/"));
        assert_eq!(view.requested_head, head);
        app.apply(Cmd::PullRequest(Event::LeaveReview));
        assert!(app.tabs.active().view.pull.is_none());
        app.apply(Cmd::Back);
        assert_eq!(app.tabs.active().view.requested_head, head);
    }

    #[test]
    fn references_survive_a_jump_to_another_review_file() {
        check_inspection_jump(ready(), Inspection::References);
    }

    #[test]
    fn references_survive_a_jump_to_a_diff_and_back_to_the_definition() {
        check_inspection_jump(with_main_diff(), Inspection::References);
    }

    #[test]
    fn call_path_survives_a_call_site_jump_and_return_to_the_definition() {
        check_inspection_jump(ready(), Inspection::Paths);
        check_inspection_jump(with_main_diff(), Inspection::Paths);
    }

    #[test]
    fn call_path_survives_a_caller_with_no_displayable_diff() {
        check_inspection_jump(with_main_patch(""), Inspection::Paths);
    }

    fn with_main_diff() -> State {
        with_main_patch(
            "@@ -1 +1,3 @@\n mod helper;\n+fn main(){ helper::remote_only();\n+    helper::remote_only(); }",
        )
    }

    fn with_main_patch(patch: &str) -> State {
        let mut state = ready_with_main(
            "mod helper;\nfn main(){ helper::remote_only();\n    helper::remote_only(); }\n",
        );
        let changes = Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
        let mut file = changes.files[0].clone();
        file.path = "src/main.rs".into();
        changes.files.push(file);
        changes.add_patch(patch);
        state
    }

    #[derive(Clone, Copy)]
    enum Inspection {
        References,
        Paths,
    }

    fn place_inspection(
        state: &mut State,
        inspection: Inspection,
    ) -> (&'static str, &'static str, (usize, usize)) {
        use crate::ui::call_path::CallPathView;
        use crate::ui::inspection::{InspectionSource, place_indexed_path, place_references};
        let index = state.project_index().unwrap();
        let symbol = index.symbol_at("src/helper.rs", 1, "remote_only").unwrap();
        let panes = state.viewer.get_mut().inspection_mut();
        let list = index.references_for_address(&symbol.address).unwrap();
        place_references(panes, InspectionSource::After, list);
        match inspection {
            Inspection::References => ("helper::remote_only", "src/helper.rs:1", (19, 30)),
            Inspection::Paths => {
                // A path click should retain the graph even with references for the same symbol.
                let view = CallPathView::new(index.call_path_for(&symbol.address), &index);
                place_indexed_path(panes, InspectionSource::After, view, &index);
                // Call sites select the qualified call, references select just the name.
                ("→", "helper.rs\nremote_only", (11, 31))
            }
        }
    }

    fn check_inspection_jump(mut state: State, inspection: Inspection) {
        use crate::ui::tool_dock::ToolDockState;
        let ctx = egui::Context::default();
        state.remember(3);
        state.select_file(0);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::pulls::page(ui, &state);
        })
        .drop_without_applying_deltas();
        let (usage, definition, site) = place_inspection(&mut state, inspection);

        let frame = |state: &State, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 700.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| state.show_tool_dock(ui, &mut ToolDockState::default()),
            )
        };
        let click = |state: &State, pos| {
            for pressed in [true, false] {
                frame(
                    state,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                )
                .drop_without_applying_deltas();
            }
        };
        if matches!(inspection, Inspection::Paths) {
            // Pin the route without consuming its first call site.
            let output = frame(&state, vec![]);
            let at = output
                .shapes
                .iter()
                .find_map(|shape| {
                    if let egui::Shape::Path(line) = &shape.shape
                        && !line.closed
                        && line.points.len() >= 2
                    {
                        let i = line.points.len() / 2;
                        return Some(line.points[i - 1].lerp(line.points[i], 0.5));
                    }
                    None
                })
                .expect("call line");
            output.drop_without_applying_deltas();
            click(&state, at);
            assert!(state.take_navigation(3).is_none());
        }
        let row = |state: &State, label: &str| {
            let output = frame(state, vec![]);
            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text().contains(label) => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
            pos
        };
        let mut jumps = vec![
            (usage, "src/main.rs", 2, Some(site)),
            (definition, "src/helper.rs", 1, None),
        ];
        if matches!(inspection, Inspection::Paths) && state.change_index("src/main.rs").is_some() {
            // After returning to the definition, the arrow opens the second call.
            jumps.push((usage, "src/main.rs", 3, Some((4, 24))));
        }
        for (label, path, line, span) in jumps {
            let pos = row(&state, label).expect("Inspection link");
            let preview = matches!(inspection, Inspection::Paths) && label == usage;
            let index = state.project_index().unwrap();
            if preview {
                // Simulate a provider dropping the edge while it is still on screen.
                state.source_index.index = Some(Arc::default());
            }
            click(&state, pos);
            state.source_index.index = Some(Arc::clone(&index));
            let Some(crate::ui::text_view::PatchNavigation::File { file, .. }) =
                state.take_navigation(3)
            else {
                panic!("cross-file inspection jump")
            };
            let dest = state
                .jump_view(crate::ui::inspection::InspectionSource::After, file)
                .unwrap();
            if matches!(inspection, Inspection::Paths) {
                state
                    .viewer
                    .get_mut()
                    .inspection_mut()
                    .refresh_async(&ctx, &index);
            }
            assert_eq!((dest.path.as_str(), dest.line), (path, line));
            state.detach();
            state.restore(3, 248, &dest, &ctx, std::path::Path::new("."));
            if matches!(inspection, Inspection::Paths) {
                assert!(
                    state.viewer.get_mut().inspection_mut().refresh.is_some(),
                    "jump dropped the pending inspection"
                );
            }
            assert!(
                state.has_review_source(),
                "Inspection hidden while opening {path}"
            );
            assert!(
                row(&state, usage).is_some(),
                "Inspection result missing while opening {path}"
            );
            for _ in 0..200 {
                state.poll_browser(&ctx);
                if state.review_document().is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            state.review_document().expect("destination file");
            assert_eq!(state.viewer.get_mut().initial_line, Some((line, span)));
            for _ in 0..2 {
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    crate::ui::pulls::page(ui, &state);
                })
                .drop_without_applying_deltas();
            }
            assert!(state.viewer.get_mut().initial_line.is_none());
            assert!(
                row(&state, usage).is_some(),
                "Inspection result missing after opening {path}"
            );
        }
        state.select_file(0);
        assert_eq!(
            row(&state, usage).is_some(),
            matches!(inspection, Inspection::Paths),
            "only the call path should follow ordinary file selection"
        );
    }

    #[test]
    fn call_path_follows_only_current_tab_file_commands() {
        use crate::ui::{Cmd, ReviewApp, fixtures};
        let mut app = ReviewApp::new(None);
        app.repaint_ctx.set(egui::Context::default()).ok();
        app.session = Some(fixtures::file_session(
            ".".into(),
            SymbolIndex::default(),
            "local.rs",
            "checkout",
        ));
        app.pulls = with_main_diff();
        app.apply(Cmd::PullRequest(Event::File(0)));
        let file = crate::shell::PullFile {
            path: "src/helper.rs".into(),
            line: 1,
            span: None,
        };
        for (event, new_tab) in [
            (Event::File(1), false),
            (Event::Browse(file.clone(), false), false),
            (Event::FileTab(0), true),
            (Event::FileTab(0), true),
            (Event::Browse(file, true), true),
        ] {
            let tab = app.tabs.active().id;
            place_inspection(&mut app.pulls, Inspection::Paths);
            app.apply(Cmd::PullRequest(event.clone()));
            assert_eq!(app.tabs.active().id != tab, new_tab, "{event:?}");
            let panes = app.pulls.viewer.get_mut().inspection_mut();
            assert_eq!(panes.current_path.is_some(), !new_tab, "{event:?}");
        }
    }

    #[test]
    fn call_path_survives_definition_navigation_within_one_review_tab() {
        let mut state = with_main_diff();
        state.remember(3);
        state.select_file(1);
        place_inspection(&mut state, Inspection::Paths);
        let origin = state.snapshot().unwrap();
        let dest = state
            .jump_view(
                crate::ui::inspection::InspectionSource::After,
                crate::shell::PullFile {
                    path: "src/helper.rs".into(),
                    line: 1,
                    span: None,
                },
            )
            .unwrap();
        let ctx = egui::Context::default();
        for view in [&dest, &origin] {
            state.detach();
            state.restore(3, 248, view, &ctx, std::path::Path::new("."));
            let panes = state.viewer.get_mut().inspection_mut();
            let path = &panes.current_path.as_ref().expect("lost call path").path;
            assert_eq!(path.chains[0][0].name, "main");
            assert_eq!(path.chains[0].last().unwrap().name, "remote_only");
            assert!(panes.current_refs.is_none());
        }
        state.detach();
        state.restore(4, 248, &dest, &ctx, std::path::Path::new("."));
        assert!(
            state
                .viewer
                .get_mut()
                .inspection_mut()
                .current_path
                .is_none()
        );
    }

    #[test]
    fn review_file_visit_keeps_path_line_and_context_through_history() {
        let mut state = ready();
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        state.remember(3);
        state.browse(crate::shell::PullFile {
            path: "src/main.rs".into(),
            line: 2,
            span: Some((19, 30)),
        });
        let visit = state.snapshot().unwrap();
        assert!(
            visit
                .address
                .ends_with(&format!("/tree/{}/src/main.rs#L2", state.list[0].head_oid))
        );
        assert_eq!(state.zen(NavKey::H), Some(Event::Back));
        assert_eq!(state.zen(NavKey::J), None);
        state.select_file(0);
        state.detach();
        state.restore(3, 248, &visit, &ctx, root);
        for _ in 0..200 {
            state.poll_source_index(&ctx, root, crate::analysis::TrustChoice::Syntax);
            if state.review_document().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            matches!(state.review_document(),Some(SourceDocument::Diff{parsed,..}) if parsed.lines.iter().any(|l|l.text.contains("remote_only")))
        );
        assert_eq!(
            state.viewer.get_mut().initial_line,
            Some((2, Some((19, 30))))
        );
        assert!(state.snapshot().unwrap().same_place(&visit));
    }
}
