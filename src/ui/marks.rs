//! Private review marks. Hunk indices are meaningful only within an exact comparison.
use crate::git::ChangedFile;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Comparison {
    pub root: PathBuf,
    pub pull: Option<u64>,
    pub base: String,
    pub head: String,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Files(HashMap<String, Arc<BTreeSet<usize>>>);

impl Files {
    pub(super) fn hunks(&self, path: &str) -> Option<Arc<BTreeSet<usize>>> {
        self.0.get(path).map(Arc::clone)
    }
    pub(super) fn contains(&self, path: &str, index: usize) -> bool {
        self.0.get(path).is_some_and(|set| set.contains(&index))
    }

    pub(super) fn count(&self, path: &str) -> usize {
        self.0.get(path).map_or(0, |set| set.len())
    }

    pub(super) fn mark(&mut self, path: &str, index: usize) {
        Arc::make_mut(self.0.entry(path.to_owned()).or_default()).insert(index);
    }

    pub(super) fn unmark(&mut self, path: &str, index: usize) {
        if let Some(set) = self.0.get_mut(path) {
            Arc::make_mut(set).remove(&index);
            if set.is_empty() {
                self.0.remove(path);
            }
        }
    }

    /// Visit the tail of this file, subsequent files, then wrap through the prefix.
    pub(super) fn next(
        &self,
        changes: &[ChangedFile],
        current: (usize, usize),
        loaded: usize,
    ) -> Option<(usize, usize)> {
        let (file, hunk) = current;
        let first = changes.get(file)?;
        let remaining = |i| !self.contains(&first.path, i);
        (hunk + 1..loaded)
            .find(|&i| remaining(i))
            .map(|i| (file, i))
            .or_else(|| {
                (file + 1..changes.len()).chain(0..file).find_map(|f| {
                    let change = &changes[f];
                    (0..change.hunk_count)
                        .find(|&i| !self.contains(&change.path, i))
                        .map(|i| (f, i))
                })
            })
            .or_else(|| (0..hunk).find(|&i| remaining(i)).map(|i| (file, i)))
    }
}

type History = Vec<(Comparison, Files)>;

pub(super) struct Update {
    pub key: Comparison,
    pub path: String,
    pub index: usize,
    pub good: bool,
}

impl Update {
    fn apply(&self, history: &mut History) {
        let position = history.iter().position(|(key, _)| key == &self.key);
        let mut files = position.map(|i| history.remove(i).1).unwrap_or_default();
        if self.good {
            files.mark(&self.path, self.index);
        } else {
            files.unmark(&self.path, self.index);
        }
        if !files.0.is_empty() {
            history.push((self.key.clone(), files));
        }
    }
}

fn read(path: &Path) -> std::io::Result<History> {
    match std::fs::File::open(path) {
        Ok(f) => Ok(serde_json::from_reader(std::io::BufReader::new(f))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn save(path: &Path, updates: impl Iterator<Item = Update>) -> std::io::Result<()> {
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    // Merge just the edits under a lock so two windows cannot overwrite each other.
    let lock = std::fs::File::options()
        .create(true)
        .append(true)
        .read(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut history = read(path)?;
    for edit in updates {
        edit.apply(&mut history);
    }
    let tmp = tempfile::NamedTempFile::new_in(dir)?;
    std::fs::write(tmp.path(), serde_json::to_vec(&history)?)?;
    tmp.persist(path)?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Marks {
    pub notice: Option<(f64, String)>,
    pub advanced_at: Option<f64>,
    history: History,
    worker: Option<Worker>,
    loading: bool,
}

struct Worker {
    edits: Option<mpsc::Sender<Update>>,
    replies: mpsc::Receiver<std::io::Result<History>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.edits.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Marks {
    pub(super) fn show_notice(&mut self, ui: &egui::Ui, area: egui::Rect, now: f64) {
        let Some((at, text)) = &self.notice else {
            return;
        };
        let remaining = 2.0 - (now - at);
        if remaining <= 0. {
            self.notice = None;
            return;
        }
        let mut painter = ui.painter_at(area);
        if remaining < 0.25 {
            painter.set_opacity(super::kit::narrow_f32(remaining * 4.));
            ui.ctx().request_repaint();
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(remaining - 0.24));
        }
        let galley = painter.layout(
            text.clone(),
            egui::TextStyle::Button.resolve(ui.style()),
            egui::Color32::WHITE,
            (area.width() - 40.).max(1.),
        );
        let rect = egui::Rect::from_center_size(
            area.center_bottom() - egui::vec2(0., 24. + galley.size().y * 0.5),
            galley.size() + egui::vec2(28., 14.),
        );
        painter.rect_filled(rect, 8., egui::Color32::from_rgb(7, 88, 80));
        painter.galley(
            rect.center() - galley.size() * 0.5,
            galley,
            egui::Color32::WHITE,
        );
    }

    pub(super) fn start(&mut self, ctx: egui::Context, path: PathBuf) {
        let (edits, rx) = mpsc::channel();
        let (tx, replies) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let loaded = read(&path);
            let ok = loaded.is_ok();
            let _ = tx.send(loaded);
            ctx.request_repaint();
            if ok {
                while let Ok(edit) = rx.recv() {
                    if let Err(e) = save(&path, std::iter::once(edit).chain(rx.try_iter())) {
                        let _ = tx.send(Err(e));
                        ctx.request_repaint();
                    }
                }
            }
        });
        self.loading = true;
        self.worker = Some(Worker {
            edits: Some(edits),
            replies,
            thread: Some(thread),
        });
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            return true;
        };
        for result in worker.replies.try_iter() {
            self.loading = false;
            match result {
                Ok(history) => self.history = history,
                Err(_) => return false,
            }
        }
        true
    }

    pub(super) fn files(&self, key: &Comparison) -> Option<&Files> {
        static EMPTY: std::sync::LazyLock<Files> = std::sync::LazyLock::new(Files::default);
        if self.loading {
            return None;
        }
        Some(
            self.history
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map_or(&*EMPTY, |(_, files)| files),
        )
    }

    pub(super) fn set(&mut self, edit: Update) {
        edit.apply(&mut self.history);
        if let Some(tx) = self.worker.as_ref().and_then(|w| w.edits.as_ref()) {
            let _ = tx.send(edit);
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct View<'a> {
    pub files: Option<&'a Files>,
    pub current: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Toggle,
    Advance,
}

pub(super) struct Diff<'a> {
    pub key: Comparison,
    pub changes: &'a [ChangedFile],
    pub current: Option<(usize, usize)>,
    pub loaded: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_completed_files_and_wraps_to_earlier_gaps() {
        let mut changes = crate::ui::fixtures::changes();
        changes.truncate(3);
        changes[0].hunk_count = 3;
        changes[2].hunk_count = 2;
        let mut files = Files::default();
        for (file, index) in [(0, 1), (0, 2), (1, 0), (2, 0)] {
            files.mark(&changes[file].path, index);
        }
        assert_eq!(files.next(&changes, (0, 1), 3), Some((2, 1)));
        files.mark(&changes[2].path, 1);
        assert_eq!(files.next(&changes, (2, 1), 2), Some((0, 0)));
        files.mark(&changes[0].path, 0);
        assert_eq!(files.next(&changes, (0, 0), 3), None);
    }

    #[test]
    fn restart_preserves_last_edit_and_isolates_revisions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("marks.json");
        let key = Comparison {
            root: dir.path().into(),
            base: "a".into(),
            head: "b".into(),
            pull: Some(4),
        };
        let open = || {
            let mut marks = Marks::default();
            marks.start(egui::Context::default(), path.clone());
            let start = std::time::Instant::now();
            while marks.loading {
                assert!(marks.poll());
                assert!(start.elapsed().as_secs() < 5);
                std::thread::yield_now();
            }
            marks
        };
        let mut marks = open();
        for (index, good) in [(1, true), (2, true), (1, false)] {
            marks.set(Update {
                key: key.clone(),
                path: "file".into(),
                index,
                good,
            });
        }
        drop(marks);
        let restored = open();
        let files = restored.files(&key).unwrap();
        assert!(files.contains("file", 2));
        assert!(!files.contains("file", 1));
        assert_eq!(
            restored
                .files(&Comparison {
                    head: "c".into(),
                    ..key
                })
                .unwrap()
                .count("file"),
            0
        );
    }
}
