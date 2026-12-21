//! One immutable tree per active PR comparison. Replacing a context drops its
//! worker receivers, so late results cannot be published into the next tab.
use super::{Center, CommitSelection, State, Worker, tree};
use crate::symbols::SymbolIndex;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Context {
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

#[derive(Default)]
pub(super) struct Browser {
    pub target: Option<crate::shell::PullFile>,
    pub center: Option<Center>,
    pub comparison: Option<(String, Option<String>)>,
    pub error: Option<&'static str>,
    worker: Option<Worker<Option<Center>>>,
}

impl State {
    pub(in crate::ui) fn browsed_path(&self) -> Option<&str> {
        self.browser
            .target
            .as_ref()
            .map(|t| t.path.as_str())
            .or_else(|| Some(&self.changes()?.files.get(self.file?)?.path))
    }

    pub(in crate::ui) fn reviewed_oid(&self) -> Option<&str> {
        let p = self.current()?;
        if self.preview.changes.is_some()
            || p.status == super::PullStatus::Unavailable
            || self.pending_review.is_some()
            || !(p.trusted || self.approved_once)
        {
            return None;
        }
        Some(match self.commit.as_ref().map(|c| &c.0) {
            Some(CommitSelection::One { oid }) => oid,
            Some(CommitSelection::Pair { review_oid, .. }) => review_oid,
            _ => &p.head,
        })
    }

    pub(in crate::ui) fn reviewed_tree(&self) -> Option<&Arc<tree::Tree>> {
        let (n, id) = self.context.key.as_ref()?;
        if *n != self.number()? || id != self.reviewed_oid()? {
            return None;
        }
        self.context.tree.as_ref()
    }

    pub(in crate::ui) fn review_catalog(&self) -> Arc<[crate::git::ChangedFile]> {
        Arc::clone(&self.context.catalog)
    }

    pub(in crate::ui) fn change_index(&self, path: &str) -> Option<usize> {
        self.changes()?.files.iter().position(|f| f.path == path)
    }

    pub(in crate::ui) fn poll_context(
        &mut self,
        ctx: &egui::Context,
        root: &std::path::Path,
        trust: crate::analysis::TrustChoice,
    ) {
        let Some((n, id)) = self.number().zip(self.reviewed_oid()) else {
            self.context = Context::default();
            return;
        };
        let Some(store) = self
            .changes()
            .filter(|c| c.revisions.head == id)
            .and_then(|c| c.revisions.store.clone())
        else {
            self.context = Context::default();
            return;
        };
        if !self
            .context
            .key
            .as_ref()
            .is_some_and(|(a, b)| *a == n && b == id)
        {
            let oid = id.to_owned();
            let dir = Arc::clone(&store);
            self.context = Context {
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
                Ok(w) => self.context.loader = Some(w),
                Err(_) => self.context.error = Some("Could not start the review tree worker."),
            }
        }
        if let Some(changes) = self.changes()
            && self.context.catalog.len() != changes.files.len()
        {
            self.context.catalog = changes.files.clone().into();
        }
        if let Some(result) = Worker::poll(&mut self.context.loader) {
            match result.unwrap_or(Err("Review tree worker stopped.")) {
                Err(error) => self.context.error = Some(error),
                Ok(tree) => {
                    let tree = Arc::new(tree);
                    self.context.tree = Some(Arc::clone(&tree));
                    let oid = self.reviewed_oid().unwrap_or_default().to_owned();
                    self.context.indexing = Worker::queued(
                        crate::ui::worker::Priority::Project,
                        ctx.clone(),
                        move |cancel| {
                            Arc::new(SymbolIndex::reviewed_tree(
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
        if let Some(Ok(index)) = Worker::poll(&mut self.context.indexing) {
            self.context.index = Some(index);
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
        self.viewer.get_mut().clear_document();
        self.visit.changed = true;
    }

    fn poll_browser(&mut self, ctx: &egui::Context) {
        let Some(target) = self.browser.target.clone() else {
            return;
        };
        if self.browser.center.is_some() || self.browser.error.is_some() {
            return;
        }
        if self.browser.worker.is_none() {
            let Some(tree) = self.reviewed_tree().cloned() else {
                return;
            };
            let path = target.path.clone();
            let comparison = self.change_index(&path).and_then(|i| {
                let changes = self.changes()?;
                Some((
                    changes.revisions.clone(),
                    changes.files[i].clone(),
                    changes.patches.get(i).cloned(),
                ))
            });
            self.browser.comparison = comparison
                .as_ref()
                .map(|(rev, file, _)| (rev.base.clone(), file.old_path.clone()));
            let retention = if self.approved_once {
                crate::git::review::Retention::Session
            } else {
                crate::git::review::Retention::Persistent
            };
            self.browser.worker = Worker::queued(
                crate::ui::worker::Priority::Visible,
                ctx.clone(),
                move |cancel| {
                    let text = tree.sources.get(&path)?;
                    // Unified rows already project the comparison onto the head.
                    // Reuse them for file gutters without inserting deleted lines.
                    if let Some((revisions, file, cached)) = comparison {
                        let document =
                            cached
                                .filter(|c| matches!(c, Center::Diff { .. }))
                                .or_else(|| {
                                    super::document::document(revisions, &file, cancel)
                                        .ok()
                                        .map(|d| d.0)
                                });
                        if let Some(Center::Diff { parsed, .. }) = &document
                            && parsed
                                .sources
                                .as_ref()
                                .and_then(|s| s.new.as_ref())
                                .is_some_and(|b| &b.text == text)
                            && !parsed.lines.is_empty()
                        {
                            return document;
                        }
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            return None;
                        }
                    }
                    let diff = crate::git::full_file_diff(Some(text), Some(text)).ok()?;
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return None;
                    }
                    let blob = crate::highlight::Blob::new(&path, text.clone(), retention);
                    let mut parsed = crate::diff::parse_unified(&diff);
                    parsed.sources = Some(crate::diff::RevisionText {
                        new: Some(Arc::clone(&blob)),
                        old: Some(blob),
                    });
                    Some(Center::diff(path, parsed, super::DiffOrigin::GitHub))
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
mod tests {
    use super::*;
    use crate::ui::pulls::{Event, NavKey};
    fn ready() -> State {
        fixture().0
    }

    fn fixture() -> (State, crate::test_support::TempDir) {
        use crate::test_support::{TempDir, git};
        let root = TempDir::with_files(
            "review-context",
            &[
                (
                    "src/helper.rs",
                    "pub fn remote_only() {}\nfn obsolete() {}\n",
                ),
                (
                    "src/main.rs",
                    "mod helper;\nfn main(){ helper::remote_only(); }\n",
                ),
            ],
        );
        git(&root, &["init"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "sources"]);
        let base = crate::git::commit_id(&root, "HEAD").unwrap();
        std::fs::write(
            root.join("src/helper.rs"),
            "pub fn remote_only() {}\nfn predict_row() {}\n",
        )
        .unwrap();
        git(&root, &["commit", "-am", "add prediction"]);
        let mut state = State::sample();
        state.list[0].head = crate::git::commit_id(&root, "HEAD").unwrap();
        let rev = &mut Arc::make_mut(&mut state.details.as_mut().unwrap().changes).revisions;
        rev.base = base;
        rev.head.clone_from(&state.list[0].head);
        rev.store = Some(Arc::new(
            crate::git::review::Store::open(&root, crate::git::review::Retention::Persistent)
                .unwrap(),
        ));
        state.repo = "org/main".into();
        let ctx = egui::Context::default();
        for _ in 0..400 {
            state.poll_context(
                &ctx,
                std::path::Path::new("."),
                crate::analysis::TrustChoice::Syntax,
            );
            if state.context.index.is_some() {
                return (state, root);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("missing review sources: {:?}", state.context.error)
    }

    #[test]
    fn pr_context_browsing_keeps_new_lines_marked() {
        let (mut state, _root) = fixture();
        let changes = Arc::make_mut(&mut state.details.as_mut().unwrap().changes);
        changes.files[0].path = "src/helper.rs".into();
        changes.patches[0] = Center::None;
        state.browse(crate::shell::PullFile {
            path: "src/helper.rs".into(),
            line: 2,
            span: None,
        });
        let ctx = egui::Context::default();
        for _ in 0..400 {
            state.poll_browser(&ctx);
            if state.review_document().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let Some(Center::Diff { cache, .. }) = state.review_document() else {
            panic!("missing file")
        };
        assert_eq!(cache.unified.rows[1].text, "fn predict_row() {}");
        assert_eq!(cache.unified.rows[1].kind, crate::diff::LineKind::Added);
        assert_eq!(cache.unified.rows[0].kind, crate::diff::LineKind::Context);
        assert_eq!(cache.unified.marks.len(), 1);
        assert_eq!(cache.unified.rows.len(), 2);
        assert_eq!(
            crate::shell::tab_label(&state.snapshot().unwrap()),
            "#248 · helper.rs"
        );
        crate::ui::kit::install_fonts(&ctx);
        state.viewer.get_mut().split = true;
        let frame = |events| {
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    super::super::view::page(ui, &state);
                },
            )
        };
        let out = frame(vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains("Open diff") => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("open diff action");
        out.drop_without_applying_deltas();
        let click = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![
            egui::Event::PointerMoved(pos),
            click(true),
            click(false),
        ])
        .drop_without_applying_deltas();
        let dest = state.take_destination().expect("diff destination");
        assert!(dest.address.ends_with("/files/src/helper.rs"));
        assert_eq!(dest.line, 2);
        assert!(dest.split);
        assert!(dest.pull.unwrap().file.is_none());
    }

    #[test]
    fn reviewed_files_search_and_index_share_the_same_revision() {
        let mut state = ready();
        let tree = state.reviewed_tree().unwrap();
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
            .context
            .index
            .as_ref()
            .unwrap()
            .symbol_at("src/helper.rs", 1, "remote_only")
            .unwrap();
        assert!(symbol.address.contains(&state.list[0].head));
        state.commit = Some((
            CommitSelection::Pair {
                base_oid: "bbb".into(),
                review_oid: "ccc".into(),
                anchor_oid: "bbb".into(),
            },
            super::super::Changes::default(),
        ));
        assert_eq!(state.reviewed_oid(), Some("ccc"));
        assert!(state.reviewed_tree().is_none());
        state.poll_context(
            &egui::Context::default(),
            std::path::Path::new("."),
            crate::analysis::TrustChoice::Syntax,
        );
        assert!(state.context.index.is_none());
        assert!(state.context.tree.is_none());
        state.sync_trust(&[]);
        assert!(state.context.tree.is_none());
    }

    #[test]
    fn sidebar_file_opens_in_the_review_and_working_tree_exits() {
        use crate::ui::{Cmd, ReviewApp, SideTab, fixtures};
        let mut app = ReviewApp::new(None);
        app.repaint_ctx.set(egui::Context::default()).ok();
        app.session = Some(fixtures::file_session(
            ".".into(),
            SymbolIndex::default(),
            "local.rs",
            "checkout",
        ));
        app.pulls = ready();
        let head = app.pulls.list[0].head.clone();
        app.apply(Cmd::PullRequest(Event::File(0)));
        app.apply(Cmd::SideTab(SideTab::Git));
        assert_eq!(app.pulls.reviewed_oid(), Some(head.as_str()));
        app.apply(Cmd::SideTab(SideTab::Files));
        app.apply(Cmd::File {
            path: "src/helper.rs".into(),
            new_tab: true,
        });
        let view = &app.tabs.active().view;
        assert!(view.address.contains("/pull/248/tree/"));
        assert_eq!(view.review, head);
        app.apply(Cmd::PullRequest(Event::LeaveReview));
        assert!(app.tabs.active().view.pull.is_none());
        app.apply(Cmd::Back);
        assert_eq!(app.tabs.active().view.review, head);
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
                .ends_with(&format!("/tree/{}/src/main.rs#L2", state.list[0].head))
        );
        assert_eq!(state.zen(NavKey::H), Some(Event::Back));
        assert_eq!(state.zen(NavKey::J), None);
        state.select_file(0);
        state.detach();
        state.restore(3, 248, &visit, &ctx, root);
        for _ in 0..200 {
            state.poll_context(&ctx, root, crate::analysis::TrustChoice::Syntax);
            if state.review_document().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            matches!(state.review_document(),Some(Center::Diff{parsed,..}) if parsed.lines.iter().any(|l|l.text.contains("remote_only")))
        );
        assert_eq!(
            state.viewer.get_mut().initial_line,
            Some((2, Some((19, 30))))
        );
        assert!(state.snapshot().unwrap().same_place(&visit));
    }
}
