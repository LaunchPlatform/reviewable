//! Private review marks. Hunk indices are meaningful only within an exact comparison.
use crate::git::ChangedFile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Comparison {
    pub root: PathBuf,
    pub pull: Option<u64>,
    pub base: String,
    pub head: String,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Rating {
    #[default]
    Clear,
    Good,
    Question,
    Bad,
}
impl Rating {
    pub(super) const MARKS: [Self; 3] = [Self::Good, Self::Question, Self::Bad];
    pub(super) fn symbol(self) -> &'static str {
        match self {
            Self::Clear => "",
            Self::Good => "✓",
            Self::Question => "?",
            Self::Bad => "×",
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear",
            Self::Good => "Good",
            Self::Question => "Question",
            Self::Bad => "Bad",
        }
    }
    pub(super) fn color(self, theme: egui::Theme) -> egui::Color32 {
        use egui::{Color32 as C, Theme::Dark};
        match (self, theme) {
            (Self::Question, Dark) => C::from_rgb(255, 201, 86),
            (Self::Question, _) => C::from_rgb(144, 84, 0),
            (Self::Bad, Dark) => C::from_rgb(255, 131, 140),
            (Self::Bad, _) => C::from_rgb(183, 33, 53),
            (_, Dark) => C::from_rgb(76, 219, 191),
            _ => C::from_rgb(0, 116, 97),
        }
    }
    pub(super) fn paint_marker(self, painter: &egui::Painter, center: egui::Pos2, radius: f32) {
        let color = self.color(painter.ctx().theme());
        painter.circle_filled(center, radius, color);
        let ink = if painter.ctx().global_style().visuals.dark_mode {
            egui::Color32::BLACK
        } else {
            egui::Color32::WHITE
        };
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            self.symbol(),
            egui::FontId::proportional(radius * 1.9),
            ink,
        );
    }
    pub(super) fn toggle(self, requested: Self) -> Self {
        if self == requested {
            Self::Clear
        } else {
            requested
        }
    }
}
pub(super) fn buttons(ui: &mut egui::Ui, current: Option<Rating>) -> Option<Rating> {
    let mut result = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        ui.spacing_mut().button_padding.x = 2.;
        let width = ((ui.available_width() - 8.) / 3.).min(108.);
        for (r, key) in Rating::MARKS.into_iter().zip(["Space", "Q", "X"]) {
            let active = current == Some(r);
            let color = r.color(ui.ctx().theme());
            let title = if width >= 75. {
                format!("{}  {}", r.symbol(), r.label())
            } else if width >= 59. {
                r.label().into()
            } else {
                r.symbol().into()
            };
            let mut b = egui::Button::new(egui::RichText::new(title).color(color))
                .min_size(egui::vec2(width, 23.))
                .truncate();
            if active {
                b = b
                    .fill(color.gamma_multiply(0.16))
                    .stroke(egui::Stroke::new(1., color));
            }
            let tip = if active {
                "Clear mark (Backspace)".to_owned()
            } else {
                format!("Mark {} locally · {key} also advances", r.label())
            };
            if ui
                .add_enabled(current.is_some(), b)
                .on_hover_text(tip)
                .clicked()
            {
                result = Some(r);
            }
        }
    });
    result
}

pub(super) fn take_shortcut(input: &mut egui::InputState) -> Option<Action> {
    use egui::{Key, Modifiers};
    // Some backends deliver Shift and the letter in the same frame.
    // Skip only Shift so a preceding composer shortcut still wins.
    let (key, m, repeat) = input.events.iter().find_map(|e| match e {
        egui::Event::Key {
            key: Key::ShiftLeft | Key::ShiftRight,
            ..
        } => None,
        egui::Event::Key {
            key,
            pressed: true,
            repeat,
            modifiers,
            ..
        } => Some((*key, *modifiers, *repeat)),
        _ => None,
    })?;
    if repeat {
        return None;
    }
    let action = match (key, m) {
        (Key::Space, Modifiers::NONE) => Action::Advance(Rating::Good),
        (Key::Q, Modifiers::NONE) => Action::Advance(Rating::Question),
        (Key::X, Modifiers::NONE) => Action::Advance(Rating::Bad),
        (Key::Backspace, Modifiers::NONE) => Action::Toggle(Rating::Clear),
        (Key::Q, Modifiers::SHIFT) => Action::Jump(Rating::Question),
        (Key::X, Modifiers::SHIFT) => Action::Jump(Rating::Bad),
        _ => return None,
    };
    input.consume_key(m, key).then_some(action)
}

pub(super) fn gutter_actions(
    ui: &mut egui::Ui,
    rail: egui::Rect,
    anchors: &[(usize, egui::Pos2)],
    salt: &str,
    mut emit: impl FnMut(Action),
) -> Option<egui::Rect> {
    let id = ui.make_persistent_id((salt, "mark-tools"));
    let old = ui.data(|d| d.get_temp::<usize>(id));
    let pointer = ui.ctx().pointer_hover_pos()?;
    let inside = ui
        .data(|d| d.get_temp::<egui::Rect>(id))
        .is_some_and(|rect| rect.contains(pointer));
    let selected = anchors
        .iter()
        .find(|&&(i, p)| {
            let hit = egui::Rect::from_center_size(p, egui::vec2(rail.width(), 18.));
            rail.contains(p)
                && (hit.contains(pointer)
                    || (old == Some(i)
                        && (inside
                            || hit
                                .expand2(egui::vec2(0., 4.))
                                .union(egui::Rect::from_center_size(
                                    p + egui::vec2(29., 0.),
                                    egui::vec2(78., 26.),
                                ))
                                .contains(pointer))))
        })
        .map(|a| a.0);
    if let Some(i) = selected {
        ui.data_mut(|d| d.insert_temp(id, i));
    }
    let opacity = ui.ctx().animate_bool(id.with("open"), selected.is_some());
    if opacity <= 0. {
        ui.data_mut(|d| d.remove::<usize>(id));
        return None;
    }
    let &(_, pos) = anchors.iter().find(|a| Some(a.0) == selected.or(old))?;
    let shared = anchors.iter().filter(|a| a.1 == pos).count() > 1;
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .movable(false)
        .fixed_pos(egui::pos2(rail.left(), (pos.y - 12.).max(rail.top())))
        .show(ui.ctx(), |ui| {
            ui.multiply_opacity(opacity);
            if selected.is_none() {
                ui.disable();
            }
            egui::Frame::NONE
                .fill(ui.visuals().panel_fill)
                .corner_radius(4)
                .show(ui, |ui| {
                    for &(h, _) in anchors.iter().filter(|a| a.1 == pos) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 1.;
                            if shared {
                                ui.label(format!("Hunk {}  ", h + 1));
                            }
                            for r in Rating::MARKS {
                                if ui
                                    .add_sized(
                                        [24., 24.],
                                        egui::Button::new(
                                            egui::RichText::new(r.symbol())
                                                .color(r.color(ui.ctx().theme()))
                                                .size(16.),
                                        ),
                                    )
                                    .on_hover_text(r.label())
                                    .clicked()
                                {
                                    emit(Action::Hunk(h, r));
                                }
                            }
                        });
                    }
                });
        });
    ui.data_mut(|d| d.insert_temp(id, area.response.rect));
    selected.map(|_| area.response.rect)
}

type Entries = std::collections::BTreeMap<usize, Rating>;

/// Maintain counts at edit time so painting file rows never scans every marked hunk.
#[derive(Clone, Default, Serialize)]
#[serde(transparent)]
pub(super) struct Hunks {
    entries: Entries,
    #[serde(skip)]
    pub(super) counts: [usize; 3],
}
impl Hunks {
    pub(super) fn get(&self, index: usize) -> Option<&Rating> {
        self.entries.get(&index)
    }
    fn set(&mut self, index: usize, r: Rating) {
        let previous = if r == Rating::Clear {
            self.entries.remove(&index)
        } else {
            self.entries.insert(index, r)
        };
        for (count, kind) in self.counts.iter_mut().zip(Rating::MARKS) {
            if previous == Some(kind) {
                *count -= 1;
            }
            if r == kind {
                *count += 1;
            }
        }
    }
}
impl FromIterator<(usize, Rating)> for Hunks {
    fn from_iter<T: IntoIterator<Item = (usize, Rating)>>(items: T) -> Self {
        let mut hunks = Self::default();
        for (i, r) in items {
            hunks.set(i, r);
        }
        hunks
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Files {
    #[serde(deserialize_with = "read_files")]
    rated: HashMap<String, Arc<Hunks>>,
    // A capped local patch can have fewer reachable hunks than the comparison.
    // Keep the full file count for progress and forget display limits on restart.
    #[serde(skip)]
    limits: HashMap<String, usize>,
}

// The original good-only history stored an array of indices per file.
// String keys also work with serde's buffered untagged representation.
fn read_files<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<HashMap<String, Arc<Hunks>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Legacy(Vec<usize>),
        Rated(HashMap<String, Rating>),
    }
    HashMap::<String, Saved>::deserialize(de)?
        .into_iter()
        .map(|(path, value)| {
            let hunks = match value {
                Saved::Legacy(indices) => indices.into_iter().map(|i| (i, Rating::Good)).collect(),
                Saved::Rated(entries) => entries
                    .into_iter()
                    .map(|(i, r)| i.parse().map(|i| (i, r)).map_err(serde::de::Error::custom))
                    .collect::<Result<Hunks, D::Error>>()?,
            };
            Ok((path, Arc::new(hunks)))
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum Target {
    Hunk(usize),
    File(usize),
}

impl Files {
    pub(super) fn totals(&self) -> [usize; 3] {
        let mut sums = [0; 3];
        for hunks in self.rated.values() {
            for (sum, n) in sums.iter_mut().zip(hunks.counts) {
                *sum += n;
            }
        }
        sums
    }
    #[cfg(feature = "storybook")]
    pub(super) fn preview(
        &mut self,
        changes: &[ChangedFile],
        current: Option<(usize, usize)>,
        action: Action,
    ) {
        if let Action::File(i, r) = action {
            self.edit(&changes[i].path, Target::File(changes[i].hunk_count), r);
        } else if let Some((f, h)) = current {
            let path = &changes[f].path;
            let (i, r) = match action {
                Action::Toggle(r) => (h, r),
                Action::Hunk(i, r) => (i, r),
                _ => return,
            };
            self.edit(path, Target::Hunk(i), self.rating(path, i).toggle(r));
        }
    }

    pub(super) fn hunks(&self, path: &str) -> Option<Arc<Hunks>> {
        self.rated.get(path).map(Arc::clone)
    }
    pub(super) fn rating(&self, path: &str, i: usize) -> Rating {
        self.rated
            .get(path)
            .and_then(|m| m.get(i))
            .copied()
            .unwrap_or_default()
    }
    #[cfg(test)]
    pub(super) fn contains(&self, path: &str, i: usize) -> bool {
        self.rating(path, i) == Rating::Good
    }
    pub(super) fn count(&self, path: &str) -> usize {
        self.rated.get(path).map_or(0, |m| m.entries.len())
    }
    #[cfg(any(test, feature = "storybook"))]
    pub(super) fn mark(&mut self, path: &str, i: usize) {
        self.edit(path, Target::Hunk(i), Rating::Good);
    }
    pub(super) fn edit(&mut self, path: &str, target: Target, rating: Rating) {
        match target {
            Target::File(n) => {
                self.rated.remove(path);
                if rating != Rating::Clear && n > 0 {
                    self.rated
                        .insert(path.into(), Arc::new((0..n).map(|i| (i, rating)).collect()));
                }
            }
            Target::Hunk(i) => {
                let m = Arc::make_mut(self.rated.entry(path.into()).or_default());
                m.set(i, rating);
                if m.entries.is_empty() {
                    self.rated.remove(path);
                }
            }
        }
    }

    pub(super) fn limited(&self) -> bool {
        !self.limits.is_empty()
    }

    pub(super) fn next(
        &self,
        changes: &[ChangedFile],
        current: (usize, usize),
        loaded: usize,
    ) -> Option<(usize, usize)> {
        [Rating::Clear, Rating::Bad, Rating::Question]
            .into_iter()
            .find_map(|r| self.find(changes, current, loaded, r))
    }
    pub(super) fn find(
        &self,
        changes: &[ChangedFile],
        (f, h): (usize, usize),
        loaded: usize,
        rating: Rating,
    ) -> Option<(usize, usize)> {
        let search = |i: usize, mut range: std::ops::Range<usize>| {
            if range.is_empty() {
                return None;
            }
            let m = self.rated.get(&changes[i].path);
            if rating != Rating::Clear {
                return m?
                    .entries
                    .range(range)
                    .find(|(_, r)| **r == rating)
                    .map(|(&j, _)| (i, j));
            }
            range
                .find(|j| m.is_none_or(|m| !m.entries.contains_key(j)))
                .map(|j| (i, j))
        };
        search(f, h + 1..loaded)
            .or_else(|| {
                (f + 1..changes.len()).chain(0..f).find_map(|i| {
                    let file = &changes[i];
                    let end = self
                        .limits
                        .get(&file.path)
                        .copied()
                        .unwrap_or(file.hunk_count);
                    search(i, 0..end)
                })
            })
            .or_else(|| search(f, 0..h))
    }
}

type History = Vec<(Comparison, Files)>;
pub(super) struct Update {
    pub key: Comparison,
    pub path: String,
    pub target: Target,
    pub rating: Rating,
}

impl Update {
    fn apply(&self, history: &mut History) {
        let position = history.iter().position(|(key, _)| key == &self.key);
        let mut files = position.map(|i| history.remove(i).1).unwrap_or_default();
        files.edit(&self.path, self.target, self.rating);
        if !files.rated.is_empty() || !files.limits.is_empty() {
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

pub(super) const NOTICE_FILL: egui::Color32 = egui::Color32::from_rgb(55, 64, 80);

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
        painter.rect_filled(rect, 8., NOTICE_FILL);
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

    pub(super) fn remember_limit(&mut self, key: Comparison, path: String, loaded: usize) {
        let i = if let Some(i) = self.history.iter().position(|(k, _)| k == &key) {
            i
        } else {
            self.history.push((key, Files::default()));
            self.history.len() - 1
        };
        self.history[i].1.limits.insert(path, loaded);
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
    pub current: Option<Rating>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Toggle(Rating),
    Advance(Rating),
    Jump(Rating),
    File(usize, Rating),
    Hunk(usize, Rating),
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
    fn bulk_edits_replace_old_marks_and_preserve_other_files_across_versions() {
        let mut files: Files = serde_json::from_str(r#"{"a":[0,2],"b":[1]}"#).unwrap();
        assert_eq!(files.rating("a", 2), Rating::Good);
        files.edit("a", Target::File(3), Rating::Bad);
        files.edit("a", Target::Hunk(1), Rating::Question);
        let mut restored: Files =
            serde_json::from_slice(&serde_json::to_vec(&files).unwrap()).unwrap();
        assert_eq!(restored.rating("a", 2), Rating::Bad);
        assert_eq!(restored.rating("a", 1), Rating::Question);
        assert_eq!(restored.totals(), [1, 1, 2]);
        restored.edit("a", Target::File(3), Rating::Clear);
        assert!(restored.hunks("a").is_none());
        assert_eq!(restored.rating("b", 1), Rating::Good);
    }

    #[test]
    fn skips_unavailable_hunks_only_during_this_session() {
        let mut changes = crate::ui::fixtures::changes();
        changes.truncate(3);
        changes[1].hunk_count = 2;
        changes[2].hunk_count = 1;
        let mut files = Files::default();
        files.mark(&changes[1].path, 0);
        files.limits.insert(changes[1].path.clone(), 1);
        assert_eq!(files.next(&changes, (0, 0), 1), Some((2, 0)));
        let restored: Files = serde_json::from_slice(&serde_json::to_vec(&files).unwrap()).unwrap();
        assert_eq!(restored.next(&changes, (0, 0), 1), Some((1, 1)));
    }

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
                target: Target::Hunk(index),
                rating: if good { Rating::Good } else { Rating::Clear },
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
