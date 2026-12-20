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
    pub index: Option<Arc<SymbolIndex>>,
    pub error: Option<&'static str>,
    pub started: Option<std::time::Instant>,
    pub catalog: Arc<[crate::git::ChangedFile]>,
}

#[derive(Default)]
pub(super) struct Browser {
    pub target: Option<crate::shell::PullFile>,
    pub center: Option<Center>,
    pub error: Option<&'static str>,
    worker: Option<Worker<Option<Center>>>,
}

impl State {
    pub(in crate::ui) fn status_label(&self, n: u64) -> String {
        match self.reviewed_oid() {
            Some(oid) if !oid.is_empty() && self.number() == Some(n) => {
                format!("PR #{n} · {} · Syntax only", crate::git::short_oid(oid))
            }
            _ => format!("PR #{n}"),
        }
    }

    pub(in crate::ui) fn take_destination(&mut self) -> Option<crate::shell::PullFile> {
        self.viewer.get_mut().destination.take()
    }

    pub(in crate::ui) fn browsed_path(&self) -> Option<&str> {
        self.browser
            .target
            .as_ref()
            .map(|t| t.path.as_str())
            .or_else(|| Some(&self.changes()?.files.get(self.file?)?.path))
    }

    pub(in crate::ui) fn reviewed_oid(&self) -> Option<&str> {
        let p = self.current()?;
        if p.status == super::PullStatus::Unavailable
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

    pub(in crate::ui) fn poll_context(&mut self, ctx: &egui::Context, root: &std::path::Path) {
        let Some((n, id)) = self.number().zip(self.reviewed_oid()) else {
            self.context = Context::default();
            return;
        };
        if !self
            .context
            .key
            .as_ref()
            .is_some_and(|(a, b)| *a == n && b == id)
        {
            let Some(api) = self.repositories.clone() else {
                return;
            };
            let oid = id.to_owned();
            let repo = self.repo.clone();
            let dir = root.to_owned();
            self.context = Context {
                key: Some((n, oid.clone())),
                started: Some(std::time::Instant::now()),
                ..Default::default()
            };
            ctx.request_repaint_after(crate::ui::app::PROGRESS_SHOW_DELAY);
            match Worker::start("review-tree", ctx.clone(), move |cancel| {
                tree::load(&api, &repo, &oid, &dir, cancel)
            }) {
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
                    self.context.indexing =
                        Worker::start("review-index", ctx.clone(), move |cancel| {
                            Arc::new(SymbolIndex::reviewed_tree(&tree.sources, &oid, cancel))
                        })
                        .ok();
                }
            }
        }
        if let Some(Ok(index)) = Worker::poll(&mut self.context.indexing) {
            self.context.index = Some(index);
        }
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
            self.browser.worker = Worker::start("review-file", ctx.clone(), move |cancel| {
                let text = tree.sources.get(&path)?;
                let diff = crate::git::full_file_diff(Some(text), Some(text)).ok()?;
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return None;
                }
                Some(Center::diff(
                    path,
                    crate::diff::parse_unified(&diff),
                    super::DiffOrigin::GitHub,
                ))
            })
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
    use serde_json::json;
    const HEAD: &str = "1111111111111111111111111111111111111111";
    struct Review;
    impl ureq::middleware::Middleware for Review {
        fn handle(
            &self,
            req: ureq::http::Request<ureq::SendBody<'_>>,
            _: ureq::middleware::MiddlewareNext<'_>,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            let reply = reply(req);
            Ok(ureq::http::Response::builder()
                .body(ureq::Body::builder().data(reply.to_string()))
                .unwrap())
        }
    }

    fn reply(req: ureq::http::Request<ureq::SendBody<'_>>) -> serde_json::Value {
        if req.uri().path() == "/graphql" {
            let payload: serde_json::Value =
                serde_json::from_reader(req.into_body().into_reader()).unwrap();
            assert!(
                payload["query"]
                    .as_str()
                    .unwrap()
                    .contains("b1:object(oid:")
            );
            json!({"data":{"repository":{
                "b0":{"isTruncated":false,"text":"pub fn remote_only() {}\n"},
                "b1":{"isTruncated":false,"text":"mod helper;\nfn main(){ helper::remote_only(); }\n"}
            }}})
        } else {
            assert_eq!(
                req.uri().path(),
                format!("/repos/org/main/git/trees/{HEAD}")
            );
            assert_eq!(req.uri().query(), Some("recursive=1"));
            json!({"truncated":false,"tree":[
                {"mode":"100644","path":"src/helper.rs","sha":"2".repeat(40),"size":24},
                {"mode":"100755","path":"src/main.rs","sha":"3".repeat(40),"size":45},
                {"mode":"120000","path":"link","sha":"4".repeat(40),"size":3}
            ]})
        }
    }
    fn ready() -> State {
        let mut state = State::sample();
        state.list[0].head = HEAD.into();
        state.repo = "org/main".into();
        state.repositories = Some(Arc::new(crate::github::Repositories::fixture(Review)));
        let ctx = egui::Context::default();
        for _ in 0..400 {
            state.poll_context(&ctx, std::path::Path::new("."));
            if state.context.index.is_some() {
                return state;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("missing review sources: {:?}", state.context.error)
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
        assert!(symbol.address.contains(HEAD));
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
        app.apply(Cmd::PullRequest(Event::File(0)));
        app.apply(Cmd::SideTab(SideTab::Git));
        assert_eq!(app.pulls.reviewed_oid(), Some(HEAD));
        app.apply(Cmd::SideTab(SideTab::Files));
        app.apply(Cmd::File {
            path: "src/helper.rs".into(),
            new_tab: true,
        });
        let view = &app.tabs.active().view;
        assert!(view.address.contains("/pull/248/tree/"));
        assert_eq!(view.review, HEAD);
        app.apply(Cmd::PullRequest(Event::LeaveReview));
        assert!(app.tabs.active().view.pull.is_none());
        app.apply(Cmd::Back);
        assert_eq!(app.tabs.active().view.review, HEAD);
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
                .ends_with(&format!("/tree/{HEAD}/src/main.rs#L2"))
        );
        assert_eq!(state.zen(NavKey::H), Some(Event::Back));
        assert_eq!(state.zen(NavKey::J), None);
        state.select_file(0);
        state.detach();
        state.restore(3, 248, &visit, &ctx, root);
        for _ in 0..200 {
            state.poll_context(&ctx, root);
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
