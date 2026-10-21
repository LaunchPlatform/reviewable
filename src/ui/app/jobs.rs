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
