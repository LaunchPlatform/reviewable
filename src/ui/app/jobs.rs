//! Background symbol index and syntax highlight threads.

use std::sync::mpsc;
use std::time::Duration;

use crate::ui::Center;
use crate::ui::FileHighlights;
use crate::ui::HighlightDone;
use crate::ui::HighlightJob;
use crate::ui::HighlightWait;

pub(super) fn join_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

pub(super) fn content_hash(text: &str) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hash;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn run_highlight(job: HighlightJob) -> HighlightDone {
    if let Some(text) = &job.file_text {
        let file_hash = content_hash(text);
        let new_side = crate::highlight::highlight_source(&job.path, text);
        return HighlightDone {
            generation: job.generation,
            path: job.path,
            base: job.base,
            review: job.review,
            file_hash: Some(file_hash),
            new_side,
            old_side: None,
        };
    }
    let new_side = crate::git::show_blob(&job.root, &job.review, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    let old_rev = if job.three_dot {
        crate::git::merge_base_commit(&job.root, &job.base, &job.review)
            .unwrap_or_else(|| job.base.clone())
    } else {
        job.base.clone()
    };
    let old_side = crate::git::show_blob(&job.root, &old_rev, &job.path)
        .and_then(|text| crate::highlight::highlight_source(&job.path, &text));
    HighlightDone {
        generation: job.generation,
        path: job.path,
        base: job.base,
        review: job.review,
        file_hash: None,
        new_side,
        old_side,
    }
}

impl crate::ui::ReviewApp {
    pub(super) fn poll_index(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.index_wait else {
                return;
            };
            (wait.generation, wait.rx.try_recv())
        };
        match received {
            (generation, Ok((ticket, index))) => {
                self.index_wait = None;
                if ticket == generation
                    && let Some(session) = &mut self.session
                {
                    session.index = index;
                    session.index_ready = true;
                }
            }
            (_, Err(mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(Duration::from_millis(120));
            }
            (_, Err(mpsc::TryRecvError::Disconnected)) => {
                self.index_wait = None;
            }
        }
    }

    pub(super) fn poll_highlight(&mut self, ctx: &egui::Context) {
        let received = {
            let Some(wait) = &self.highlight_wait else {
                return;
            };
            wait.rx.try_recv()
        };
        match received {
            Ok(done) => {
                self.highlight_wait = None;
                self.store_highlight(done);
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.highlight_wait = None;
            }
        }
    }

    pub(super) fn store_highlight(&mut self, done: HighlightDone) {
        if done.generation != self.highlight_generation {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let path_matches = match &session.center {
            Center::Diff { path, .. } | Center::File { path, .. } => path == &done.path,
            Center::None => false,
        };
        if !path_matches || session.base_branch != done.base || session.review_branch != done.review
        {
            return;
        }
        if let Some(expected) = done.file_hash
            && let Center::File { lines, .. } = &session.center
            && content_hash(&join_lines(lines)) != expected
        {
            return;
        }
        if let Some(session) = &mut self.session {
            session.highlights = Some(FileHighlights {
                path: done.path,
                new_side: done.new_side,
                old_side: done.old_side,
            });
        }
    }

    pub(super) fn start_highlight(&mut self) {
        let prepared = self.prepare_highlight();
        let Some(mut job) = prepared else {
            if let Some(session) = &mut self.session {
                session.highlights = None;
            }
            self.highlight_wait = None;
            return;
        };
        if let Some(session) = &mut self.session {
            session.highlights = None;
        }
        self.highlight_generation = self.highlight_generation.saturating_add(1);
        job.generation = self.highlight_generation;
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new()
            .name("reviewable-highlight".to_owned())
            .spawn(move || {
                let _ = tx.send(run_highlight(job));
            }) {
            Ok(_) => {
                self.highlight_wait = Some(HighlightWait { rx });
            }
            Err(err) => {
                self.highlight_wait = None;
                self.error = Some(format!("Could not start highlighting: {err}"));
            }
        }
    }

    pub(super) fn prepare_highlight(&self) -> Option<HighlightJob> {
        let session = self.session.as_ref()?;
        match &session.center {
            Center::None => None,
            Center::Diff { path, .. } if crate::highlight::can_highlight(path) => {
                Some(HighlightJob {
                    generation: 0,
                    root: session.root.clone(),
                    path: path.clone(),
                    base: session.base_branch.clone(),
                    review: session.review_branch.clone(),
                    three_dot: session.three_dot,
                    file_text: None,
                })
            }
            Center::File {
                path,
                lines,
                truncated,
            } if !truncated && crate::highlight::can_highlight(path) => Some(HighlightJob {
                generation: 0,
                root: session.root.clone(),
                path: path.clone(),
                base: session.base_branch.clone(),
                review: session.review_branch.clone(),
                three_dot: session.three_dot,
                file_text: Some(join_lines(lines)),
            }),
            Center::Diff { .. } | Center::File { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::test_support::TempDir;
    use crate::test_support::git;
    use crate::ui::HighlightJob;

    use super::run_highlight;

    const BASE: &str = "fn shared() {}\n";
    const MAIN_TIP: &str = "fn shared() {}\nfn main_only() {}\nfn more() {}\n";
    const FEATURE: &str = "fn shared() {}\nfn feature() {}\n";

    fn job(root: &Path, three_dot: bool, file_text: Option<String>) -> HighlightJob {
        HighlightJob {
            generation: 7,
            root: root.to_path_buf(),
            path: "lib.rs".to_owned(),
            base: "main".to_owned(),
            review: "feature".to_owned(),
            three_dot,
            file_text,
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
    fn a_three_dot_diff_colors_the_old_side_from_the_merge_base() {
        let temp = diverged();
        let highlight = |text| crate::highlight::highlight_source("lib.rs", text);
        let done = run_highlight(job(&temp, true, None));
        assert_eq!(done.generation, 7);
        assert_eq!(done.file_hash, None);
        assert_eq!(done.new_side, highlight(FEATURE));
        assert_eq!(done.old_side, highlight(BASE));
        let two_dot = run_highlight(job(&temp, false, None));
        assert_eq!(two_dot.old_side, highlight(MAIN_TIP));
    }

    #[test]
    fn a_plain_file_is_colored_from_the_loaded_text_alone() {
        let temp = diverged();
        let text = "fn unsaved() {}\n".to_owned();
        let done = run_highlight(job(&temp, true, Some(text.clone())));
        assert_eq!(done.old_side, None);
        assert_eq!(done.file_hash, Some(super::content_hash(&text)));
        assert_eq!(
            done.new_side,
            crate::highlight::highlight_source("lib.rs", &text)
        );
    }

    #[test]
    fn joined_lines_have_no_trailing_newline() {
        let lines = ["a".to_owned(), String::new(), "c".to_owned()];
        assert_eq!(super::join_lines(&lines), "a\n\nc");
        assert_eq!(super::join_lines(&[]), "");
    }
}
