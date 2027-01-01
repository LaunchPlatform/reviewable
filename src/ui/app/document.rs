//! Highlight, scope and minimap workers for the current document.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use super::jobs::wake_ui;
use crate::ui::FileHighlights;
use crate::ui::HighlightDone;
use crate::ui::HighlightWait;
use crate::ui::ScopeDone;
use crate::ui::ScopeWait;
use crate::ui::SourceDocument;

struct DocumentJob {
    sources: Option<crate::diff::RevisionText>,
    generation: u64,
    root: std::path::PathBuf,
    path: String,
    before_oid: String,
    after_oid: String,
    old_path: String,
    file_lines: Option<Arc<[String]>>,
}

impl DocumentJob {
    fn from_session(session: &crate::ui::RepositorySession, generation: u64) -> Option<Self> {
        let (path, file_lines) = match &session.center {
            SourceDocument::None => return None,
            SourceDocument::Diff { path, .. } => (path, None),
            SourceDocument::File { path, lines, .. } => (path, Some(Arc::clone(lines))),
        };
        Some(Self {
            sources: match &session.center {
                SourceDocument::Diff { parsed, .. } => parsed.sources.clone(),
                _ => None,
            },
            generation,
            root: session.root.clone(),
            path: path.clone(),
            before_oid: session.before_oid().unwrap_or_default().to_owned(),
            after_oid: session.head_oid.clone(),
            old_path: session
                .source_path(crate::ui::inspection::InspectionSource::Before, path)
                .to_owned(),
            file_lines,
        })
    }
}

fn join_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

fn run_highlight(job: DocumentJob, cancel: &AtomicBool) -> Option<HighlightDone> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if let Some(lines) = job.file_lines {
        let text = join_lines(&lines);
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let after_highlights = crate::highlight::highlight_source(&job.path, &text).map(Arc::new);
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        return Some(HighlightDone {
            generation: job.generation,
            path: job.path,
            before_oid: job.before_oid,
            after_oid: job.after_oid,
            file_lines: Some(lines),
            after_highlights,
            before_highlights: None,
        });
    }
    let new_blob = job.sources.as_ref().map_or_else(
        || {
            crate::git::document::read_blob(
                &job.root,
                &job.after_oid,
                &job.path,
                crate::git::review::Retention::Persistent,
            )
        },
        |s| s.new.clone(),
    );
    let after_highlights = new_blob
        .filter(|_| !cancel.load(Ordering::Relaxed))
        .and_then(|blob| blob.colors(&job.path));
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_blob = job.sources.as_ref().map_or_else(
        || {
            crate::git::document::read_blob(
                &job.root,
                &job.before_oid,
                &job.old_path,
                crate::git::review::Retention::Persistent,
            )
        },
        |s| s.old.clone(),
    );
    let before_highlights = old_blob
        .filter(|_| !cancel.load(Ordering::Relaxed))
        .and_then(|blob| blob.colors(&job.old_path));
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(HighlightDone {
        generation: job.generation,
        path: job.path,
        before_oid: job.before_oid,
        after_oid: job.after_oid,
        file_lines: None,
        after_highlights,
        before_highlights,
    })
}

fn run_scopes(job: DocumentJob, cancel: &AtomicBool) -> Option<ScopeDone> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if let Some(lines) = job.file_lines {
        let text = join_lines(&lines);
        let file = crate::scope_headers::scan_file_with(&job.path, &text, cancel)?;
        return Some(ScopeDone {
            generation: job.generation,
            path: job.path,
            before_oid: job.before_oid,
            after_oid: job.after_oid,
            file_lines: Some(lines),
            scopes: crate::scope_headers::SideScopes {
                file,
                ..crate::scope_headers::SideScopes::default()
            },
        });
    }
    let new_blob = job.sources.as_ref().map_or_else(
        || {
            crate::git::document::read_blob(
                &job.root,
                &job.after_oid,
                &job.path,
                crate::git::review::Retention::Persistent,
            )
        },
        |s| s.new.clone(),
    );
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let new_scopes = match new_blob.as_deref() {
        Some(blob) => blob.scopes(cancel)?,
        None => Vec::new(),
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_blob = job.sources.as_ref().map_or_else(
        || {
            crate::git::document::read_blob(
                &job.root,
                &job.before_oid,
                &job.old_path,
                crate::git::review::Retention::Persistent,
            )
        },
        |s| s.old.clone(),
    );
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let old_scopes = match old_blob.as_deref() {
        Some(blob) => blob.scopes(cancel)?,
        None => Vec::new(),
    };
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    Some(ScopeDone {
        generation: job.generation,
        path: job.path,
        before_oid: job.before_oid,
        after_oid: job.after_oid,
        file_lines: None,
        scopes: crate::scope_headers::SideScopes {
            new: new_scopes,
            old: old_scopes,
            ..crate::scope_headers::SideScopes::default()
        },
    })
}

impl crate::ui::ReviewApp {
    pub(super) fn poll_highlight(&mut self, ctx: &egui::Context) {
        if let Some(Ok(Some(done))) = HighlightWait::poll(&mut self.highlight_wait) {
            self.store_highlight(done);
            ctx.request_repaint();
        }
    }

    pub(in crate::ui) fn cancel_document_jobs(&mut self) {
        self.cancel_highlight();
        self.stop_scope_scan();
        self.cancel_minimap();
    }

    fn cancel_highlight(&mut self) {
        self.highlight_wait = None;
        self.highlight_generation = self.highlight_generation.saturating_add(1);
    }

    fn store_highlight(&mut self, done: HighlightDone) {
        if done.generation != self.highlight_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let target_matches = match (&done.file_lines, &session.center) {
            (Some(expected_lines), SourceDocument::File { path, lines, .. }) => {
                path == &done.path && Arc::ptr_eq(lines, expected_lines)
            }
            (None, SourceDocument::Diff { path, .. }) => {
                path == &done.path
                    && session.before_oid().unwrap_or_default() == done.before_oid
                    && session.head_oid == done.after_oid
            }
            _ => false,
        };
        if !target_matches {
            return;
        }
        if let Some(session) = &mut self.session {
            session.highlights = Some(FileHighlights {
                path: done.path,
                after_highlights: done.after_highlights,
                before_highlights: done.before_highlights,
            });
        }
        self.sync_minimap();
    }

    fn cancel_minimap(&mut self) {
        self.code.minimap.cancel_minimap();
    }

    pub(super) fn cancel_minimap_by_user(&mut self) {
        self.code.minimap.source = self.current_minimap_source();
        self.code.minimap.cancel_by_user();
    }

    fn current_minimap_source(&self) -> Option<crate::ui::MinimapSourceKey> {
        self.session.as_ref().and_then(|session| {
            crate::ui::MinimapSourceKey::for_document(
                &session.center,
                session.highlights.as_ref(),
                self.painted_diff_mode(),
                self.column_shade,
            )
        })
    }

    pub(in crate::ui) fn sync_minimap(&mut self) {
        let next = self.current_minimap_source();
        self.code
            .minimap
            .sync(next, &self.repaint_ctx.get().cloned().unwrap_or_default());
    }

    pub(in crate::ui) fn poll_minimap(&mut self, ctx: &egui::Context) {
        self.code.minimap.poll_minimap(ctx);
    }

    pub(super) fn poll_scopes(&mut self, ctx: &egui::Context) {
        if let Some(Ok(Some(done))) = ScopeWait::poll(&mut self.scope_wait) {
            self.store_scopes(done);
            ctx.request_repaint();
        }
    }

    fn stop_scope_scan(&mut self) {
        self.scope_wait = None;
        self.scope_generation = self.scope_generation.saturating_add(1);
        if let Some(session) = &mut self.session {
            session.scope_cache = None;
        }
    }

    fn store_scopes(&mut self, done: ScopeDone) {
        if done.generation != self.scope_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let target_matches = match (&done.file_lines, &session.center) {
            (Some(expected_lines), SourceDocument::File { path, lines, .. }) => {
                path == &done.path && Arc::ptr_eq(lines, expected_lines)
            }
            (None, SourceDocument::Diff { path, .. }) => {
                path == &done.path
                    && session.before_oid().unwrap_or_default() == done.before_oid
                    && session.head_oid == done.after_oid
            }
            _ => false,
        };
        if !target_matches {
            return;
        }
        if let Some(session) = &mut self.session {
            session.scope_cache = Some(crate::ui::ScopeCache {
                path: done.path,
                scopes: done.scopes,
            });
        }
    }

    fn start_scopes(&mut self) {
        self.stop_scope_scan();
        let Some(job) = self.prepare_scopes() else {
            return;
        };
        let notify = Arc::clone(&self.repaint_ctx);
        match ScopeWait::spawn(
            "reviewable-scopes",
            move || wake_ui(&notify),
            move |cancel| run_scopes(job, cancel),
        ) {
            Ok(wait) => self.scope_wait = Some(wait),
            Err(err) => {
                self.scope_wait = None;
                self.error = Some(format!("Could not start scope scan: {err}"));
            }
        }
    }

    fn prepare_scopes(&self) -> Option<DocumentJob> {
        let session = self.session.as_ref()?;
        if matches!(&session.center, SourceDocument::File { lines, .. } if lines.is_empty()) {
            return None;
        }
        DocumentJob::from_session(session, self.scope_generation)
    }

    pub(super) fn start_highlight(&mut self) {
        self.cancel_highlight();
        self.start_scopes();
        if let Some(session) = &mut self.session {
            session.highlights = None;
        }
        let Some(job) = self.prepare_highlight() else {
            return;
        };
        let notify = Arc::clone(&self.repaint_ctx);
        match HighlightWait::spawn(
            "reviewable-highlight",
            move || wake_ui(&notify),
            move |cancel| run_highlight(job, cancel),
        ) {
            Ok(wait) => self.highlight_wait = Some(wait),
            Err(err) => {
                self.highlight_wait = None;
                self.error = Some(format!("Could not start highlighting: {err}"));
            }
        }
    }

    fn prepare_highlight(&self) -> Option<DocumentJob> {
        let session = self.session.as_ref()?;
        if matches!(
            session.center,
            SourceDocument::File {
                truncated: true,
                ..
            }
        ) {
            return None;
        }
        DocumentJob::from_session(session, self.highlight_generation).filter(|job| {
            crate::highlight::can_highlight(&job.path)
                || (job.file_lines.is_none() && crate::highlight::can_highlight(&job.old_path))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::git::DiffRange;
    use crate::test_support::TempDir;
    use crate::test_support::git;

    use super::DocumentJob;
    use super::run_highlight;

    const BASE: &str = "fn shared() {}\n";
    const MAIN_TIP: &str = "fn shared() {}\nfn main_only() {}\nfn more() {}\n";
    const FEATURE: &str = "fn shared() {}\nfn feature() {}\n";

    fn job(root: &Path, range: DiffRange, file_lines: Option<Arc<[String]>>) -> DocumentJob {
        DocumentJob {
            sources: None,
            generation: 7,
            root: root.to_path_buf(),
            path: "lib.rs".to_owned(),
            before_oid: match range {
                DiffRange::ThreeDot => {
                    crate::git::merge_base_commit(root, "main", "feature").unwrap()
                }
                DiffRange::TwoDot => crate::git::commit_id(root, "main").unwrap(),
            },
            after_oid: crate::git::commit_id(root, "feature").unwrap(),
            old_path: "lib.rs".to_owned(),
            file_lines,
        }
    }

    /// `main` moved on after `feature` branched, so the merge base and the tip of `main` differ.
    fn diverged() -> TempDir {
        let temp = TempDir::with_files("jobs", &[("lib.rs", BASE)]);
        git(&temp, &["init", "-q", "-b", "main"]);
        git(&temp, &["config", "user.email", "test@example.com"]);
        git(&temp, &["config", "user.name", "Test"]);
        git(&temp, &["add", "."]);
        git(&temp, &["commit", "-qm", "base"]);
        git(&temp, &["switch", "-qc", "feature"]);
        temp.write("lib.rs", FEATURE);
        git(&temp, &["commit", "-qam", "feature"]);
        git(&temp, &["switch", "-q", "main"]);
        temp.write("lib.rs", MAIN_TIP);
        git(&temp, &["commit", "-qam", "main"]);
        temp
    }

    #[test]
    fn a_three_dot_diff_colors_the_before_side_from_the_merge_base() {
        let temp = diverged();
        let cancel = AtomicBool::new(false);
        let highlight = |text| crate::highlight::highlight_source("lib.rs", text);
        let done = run_highlight(job(&temp, DiffRange::ThreeDot, None), &cancel)
            .expect("un-cancelled highlight completes");
        assert_eq!(done.generation, 7);
        assert!(done.file_lines.is_none());
        assert_eq!(
            done.after_highlights.as_deref(),
            highlight(FEATURE).as_ref()
        );
        assert_eq!(done.before_highlights.as_deref(), highlight(BASE).as_ref());
        let two_dot = run_highlight(job(&temp, DiffRange::TwoDot, None), &cancel)
            .expect("un-cancelled highlight completes");
        assert_eq!(
            two_dot.before_highlights.as_deref(),
            highlight(MAIN_TIP).as_ref()
        );
    }

    #[test]
    fn renamed_document_workers_follow_pinned_blobs_after_branch_moves() {
        let temp = diverged();
        git(&temp, &["switch", "-q", "feature"]);
        git(&temp, &["mv", "lib.rs", "moved.rs"]);
        git(&temp, &["commit", "-qm", "rename"]);
        let prepare = || {
            let mut job = job(&temp, DiffRange::ThreeDot, None);
            job.path = "moved.rs".to_owned();
            job
        };
        let highlight = prepare();
        let scopes = prepare();
        temp.write("moved.rs", "fn unrelated() {}\n");
        git(&temp, &["commit", "-qam", "advance feature"]);
        let cancel = AtomicBool::new(false);
        let colors = run_highlight(highlight, &cancel).unwrap();
        assert_eq!(
            colors.before_highlights.as_deref(),
            crate::highlight::highlight_source("lib.rs", BASE).as_ref()
        );
        assert_eq!(
            colors.after_highlights.as_deref(),
            crate::highlight::highlight_source("moved.rs", FEATURE).as_ref()
        );
        let result = super::run_scopes(scopes, &cancel).unwrap();
        assert!(
            result
                .scopes
                .old
                .iter()
                .any(|scope| scope.label.contains("fn shared"))
        );
        assert!(
            result
                .scopes
                .new
                .iter()
                .any(|scope| scope.label.contains("fn feature"))
        );
    }

    #[test]
    fn a_plain_file_is_colored_from_the_loaded_lines_alone() {
        let temp = diverged();
        let cancel = AtomicBool::new(false);
        let lines: Arc<[String]> = Arc::from(["fn unsaved() {}".to_owned()]);
        let done = run_highlight(
            job(&temp, DiffRange::ThreeDot, Some(Arc::clone(&lines))),
            &cancel,
        )
        .expect("un-cancelled highlight completes");
        assert!(done.before_highlights.is_none());
        assert!(
            done.file_lines
                .as_ref()
                .is_some_and(|returned| Arc::ptr_eq(returned, &lines))
        );
        assert_eq!(
            done.after_highlights.as_deref(),
            crate::highlight::highlight_source("lib.rs", "fn unsaved() {}").as_ref()
        );
    }

    #[test]
    fn a_scope_scan_is_not_gated_on_highlighting() {
        use crate::symbols::SymbolIndex;
        use crate::ui::ReviewApp;
        use crate::ui::SourceDocument;

        let temp = diverged();
        let cancel = AtomicBool::new(false);
        let done = super::run_scopes(job(&temp, DiffRange::ThreeDot, None), &cancel)
            .expect("un-cancelled scope scan completes");
        assert!(
            done.scopes
                .new
                .iter()
                .any(|scope| scope.label.contains("fn feature"))
        );
        assert!(
            done.scopes
                .old
                .iter()
                .any(|scope| scope.label.contains("fn shared"))
        );
        assert!(
            done.scopes
                .old
                .iter()
                .all(|scope| !scope.label.contains("fn feature"))
        );

        let lines: Arc<[String]> = Arc::from([
            "namespace company {".to_owned(),
            "void draw() {".to_owned(),
            "  int n = 1;".to_owned(),
            "}".to_owned(),
            "}".to_owned(),
        ]);
        let mut cpp = job(&temp, DiffRange::ThreeDot, Some(Arc::clone(&lines)));
        cpp.path = "widget.cpp".to_owned();
        let scanned = super::run_scopes(cpp, &cancel).expect("cpp scopes");
        assert!(
            scanned
                .scopes
                .file
                .iter()
                .any(|scope| scope.label.contains("void draw")),
            "a language without a highlight query still gets pins, got {:?}",
            scanned.scopes.file
        );

        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            temp.to_path_buf(),
            SymbolIndex::default(),
            "widget.cpp",
            "void draw() {}\n",
        ));
        let session = app.session.as_mut().expect("session");
        session.center = SourceDocument::file(
            "widget.cpp".to_owned(),
            lines,
            crate::ui::FileExtent::Truncated,
        );
        assert!(
            app.prepare_highlight().is_none(),
            "truncated C++ is not highlighted"
        );
        let queued = app
            .prepare_scopes()
            .expect("truncated text still queues a scan");
        assert!(queued.file_lines.is_some());
        assert_eq!(queued.path, "widget.cpp");
    }

    #[test]
    fn truncated_rust_keeps_scopes_but_skips_highlighting() {
        let mut app = crate::ui::ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            std::path::PathBuf::from("repo"),
            crate::symbols::SymbolIndex::default(),
            "lib.rs",
            "fn example() {}",
        ));
        assert!(app.prepare_highlight().is_some());
        let crate::ui::SourceDocument::File { truncated, .. } =
            &mut app.session.as_mut().expect("session").center
        else {
            panic!("expected a file");
        };
        *truncated = true;
        assert!(app.prepare_highlight().is_none());
        assert!(app.prepare_scopes().is_some());
    }

    #[test]
    fn cancelled_highlight_returns_none() {
        let temp = diverged();
        let cancel = AtomicBool::new(true);
        let lines: Arc<[String]> = Arc::from(["fn unsaved() {}".to_owned()]);
        assert!(run_highlight(job(&temp, DiffRange::ThreeDot, Some(lines)), &cancel).is_none());
        assert!(run_highlight(job(&temp, DiffRange::ThreeDot, None), &cancel).is_none());
    }

    #[test]
    fn joined_lines_have_no_trailing_newline() {
        let lines = ["a".to_owned(), String::new(), "c".to_owned()];
        assert_eq!(super::join_lines(&lines), "a\n\nc");
        assert_eq!(super::join_lines(&[]), "");
    }

    #[test]
    fn store_highlight_matches_arc_identity_and_drops_stale_generations() {
        use crate::symbols::SymbolIndex;
        use crate::ui::HighlightDone;
        use crate::ui::ReviewApp;
        use crate::ui::SourceDocument;

        let dir = TempDir::with_files("hl-match", &[("src/lib.rs", "fn a() {}\n")]);
        let mut app = ReviewApp::new(None);
        app.session = Some(crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\n",
        ));
        let lines_v1 = match &app.session.as_ref().expect("session").center {
            SourceDocument::File { lines, .. } => Arc::clone(lines),
            _ => panic!("expected file center"),
        };
        app.highlight_generation = 4;
        let highlighted =
            crate::highlight::highlight_source("src/lib.rs", "fn a() {}").map(Arc::new);

        // Stale generation is dropped even if path and lines match.
        app.store_highlight(HighlightDone {
            generation: 3,
            path: "src/lib.rs".to_owned(),
            before_oid: String::new(),
            after_oid: String::new(),
            file_lines: Some(Arc::clone(&lines_v1)),
            after_highlights: highlighted.as_ref().map(Arc::clone),
            before_highlights: None,
        });
        assert!(
            app.session.as_ref().expect("session").highlights.is_none(),
            "stale highlight generation must be dropped"
        );

        // Matching generation and Arc identity stores the highlight without re-hashing.
        app.store_highlight(HighlightDone {
            generation: 4,
            path: "src/lib.rs".to_owned(),
            before_oid: String::new(),
            after_oid: String::new(),
            file_lines: Some(Arc::clone(&lines_v1)),
            after_highlights: highlighted.as_ref().map(Arc::clone),
            before_highlights: None,
        });
        assert!(
            app.session.as_ref().expect("session").highlights.is_some(),
            "matching highlight generation and Arc<[String]> must be stored"
        );

        // Replacing SourceDocument::File with a fresh Arc (same path/content) rejects the old Arc.
        let session = app.session.as_mut().expect("session");
        session.highlights = None;
        session.center = SourceDocument::file(
            "src/lib.rs".to_owned(),
            Arc::from(["fn a() {}".to_owned()]),
            crate::ui::FileExtent::Full,
        );
        app.store_highlight(HighlightDone {
            generation: 4,
            path: "src/lib.rs".to_owned(),
            before_oid: String::new(),
            after_oid: String::new(),
            file_lines: Some(lines_v1),
            after_highlights: highlighted,
            before_highlights: None,
        });
        assert!(
            app.session.as_ref().expect("session").highlights.is_none(),
            "mismatched Arc<[String]> identity must be dropped"
        );
    }

    #[test]
    fn poll_minimap_delivers_async_result_drops_stale_and_switches_single_to_split() {
        use std::sync::mpsc;
        use std::time::Duration;
        use std::time::Instant;

        use crate::symbols::SymbolIndex;
        use crate::ui::DiffMode;
        use crate::ui::MinimapUpdate;
        use crate::ui::MinimapWait;
        use crate::ui::ReviewApp;
        use crate::ui::SourceDocument;
        use crate::ui::minimap::MinimapMode;

        let dir = TempDir::with_files("mm-async", &[("src/lib.rs", "fn a() {}\n")]);
        let ctx = egui::Context::default();
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\n",
        );
        let diff = "@@ -1,3 +1,3 @@\n fn keep() {}\n-let old = 1;\n+let new = 2;\n";
        session.center = SourceDocument::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(diff),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.session = Some(session);

        // Unified mode spawns an async worker and delivers a 1-bar mini-map.
        app.diff_mode = DiffMode::Unified;
        app.sync_minimap();
        assert!(app.code.minimap.wait.is_some());
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.code.minimap.wait.is_some() && Instant::now() < deadline {
            app.poll_minimap(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let unified_mm = app
            .code
            .minimap
            .data
            .as_ref()
            .expect("unified minimap completed");
        assert_eq!(unified_mm.mode, MinimapMode::Single);
        assert_eq!(unified_mm.bars.len(), 1);
        let unified_rev = unified_mm.revision;

        // Stale generation is ignored.
        app.code.minimap.generation = unified_rev + 10;
        let (tx, rx) = mpsc::channel();
        app.code.minimap.wait = Some(MinimapWait {
            generation: unified_rev + 9,
            progress_visible: false,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        });
        tx.send(MinimapUpdate::Done(unified_mm.clone(), None))
            .unwrap();
        app.poll_minimap(&ctx);
        assert!(app.code.minimap.wait.is_none());
        assert_eq!(
            app.code.minimap.data.as_ref().map(|m| m.revision),
            Some(unified_rev),
            "stale minimap generation must be dropped"
        );

        // Layout changes reuse the matching map from the same generation.
        app.diff_mode = DiffMode::Split;
        app.sync_minimap();
        assert!(app.code.minimap.wait.is_none());
        assert_eq!(
            app.code.minimap.data.as_ref().unwrap().revision,
            unified_rev
        );
        let split_mm = app
            .code
            .minimap
            .data
            .as_ref()
            .expect("split minimap completed");
        assert_eq!(split_mm.mode, MinimapMode::Split);
        assert_eq!(split_mm.bars.len(), 2);
    }

    #[test]
    fn manual_minimap_cancel_survives_late_highlights_until_layout_changes() {
        use std::sync::atomic::Ordering;
        use std::sync::mpsc;

        use crate::symbols::SymbolIndex;
        use crate::ui::DiffMode;
        use crate::ui::MinimapWait;
        use crate::ui::ReviewApp;
        use crate::ui::SourceDocument;

        let dir = TempDir::with_files("mm-cancel", &[("src/lib.rs", "fn a() {}\n")]);
        let mut app = ReviewApp::new(None);
        let mut session = crate::ui::fixtures::file_session(
            dir.to_path_buf(),
            SymbolIndex::default(),
            "src/lib.rs",
            "fn a() {}\n",
        );
        let diff = "@@ -1,3 +1,3 @@\n fn keep() {}\n-let old = 1;\n+let new = 2;\n";
        session.center = SourceDocument::diff(
            "src/lib.rs".to_owned(),
            crate::diff::parse_unified(diff),
            crate::ui::DiffOrigin::Gitoxide,
        );
        app.session = Some(session);
        app.diff_mode = DiffMode::Split;

        let (_tx, rx) = mpsc::channel();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        app.code.minimap.wait = Some(MinimapWait {
            generation: app.code.minimap.generation,
            progress_visible: false,
            cancel: Arc::clone(&cancel_flag),
            rx,
        });
        app.cancel_minimap_by_user();
        assert!(cancel_flag.load(Ordering::Relaxed));
        assert!(app.code.minimap.wait.is_none());
        app.sync_minimap();
        assert!(
            app.code.minimap.wait.is_none(),
            "manual cancel must not immediately respawn for the same unchanged source"
        );

        // Late-arriving syntax highlighting for the same document must not override a manual cancel.
        let hl = crate::highlight::highlight_source("src/lib.rs", "fn keep() {}\nlet new = 2;\n")
            .map(Arc::new);
        if let Some(session) = &mut app.session {
            session.highlights = Some(crate::ui::FileHighlights {
                path: "src/lib.rs".to_owned(),
                after_highlights: hl,
                before_highlights: None,
            });
        }
        app.sync_minimap();
        assert!(
            app.code.minimap.wait.is_none(),
            "late syntax highlighting must not respawn a user-cancelled mini-map on the same document"
        );

        // Switching layout clears the manual cancel marker and builds the new layout's mini-map.
        app.diff_mode = DiffMode::Unified;
        app.sync_minimap();
        assert!(
            app.code.minimap.wait.is_some(),
            "switching diff layout must clear manual cancel and spawn a fresh mini-map"
        );
    }
}
