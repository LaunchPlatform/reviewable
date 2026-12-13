//! The hunk bar above a diff: previous, the counter, and next.

use crate::diff::HunkMark;

/// Previous, the current index, and Next. Not one button per hunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct HunkBarProps {
    pub previous: bool,
    pub counter: String,
    pub next: bool,
}

impl HunkBarProps {
    /// `None` when the file has no hunks, so the bar does not show a fake `1 / 1`.
    /// The counter is the 1-based index of `current`, or `0 / N` when none is selected.
    #[cfg(test)]
    pub(in crate::ui) fn new(marks: &[HunkMark], current: u32) -> Option<Self> {
        Self::new_at(marks, None, current)
    }

    /// Index-aware constructor preferring `current_index` over `current` when duplicate
    /// `mark.line` values exist.
    pub(in crate::ui) fn new_at(
        marks: &[HunkMark],
        current_index: Option<usize>,
        current: u32,
    ) -> Option<Self> {
        let count = marks.len();
        if count == 0 {
            return None;
        }
        let index = current_index
            .filter(|index| *index < count)
            .or_else(|| marks.iter().position(|mark| mark.line == current));
        let shown = index.map_or(0, |index| index + 1);
        Some(Self {
            previous: crate::diff::prev_hunk_at(marks, index, current).is_some(),
            counter: format!("{shown} / {count}"),
            next: crate::diff::next_hunk_at(marks, index, current).is_some(),
        })
    }

    /// The only widgets the bar draws, in order.
    pub(in crate::ui) fn widgets(&self) -> [&str; 3] {
        ["Previous hunk", self.counter.as_str(), "Next hunk"]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum HunkBarEvent {
    Previous,
    Next,
}

impl HunkBarEvent {
    /// The hunk this event moves to, preferring `current_index` over `current`. Both directions wrap.
    pub(in crate::ui) fn target_at(
        self,
        marks: &[HunkMark],
        current_index: Option<usize>,
        current: u32,
    ) -> Option<(usize, &HunkMark)> {
        match self {
            Self::Previous => crate::diff::prev_hunk_at(marks, current_index, current),
            Self::Next => crate::diff::next_hunk_at(marks, current_index, current),
        }
    }
}

pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &HunkBarProps) -> Option<HunkBarEvent> {
    let widgets = props.widgets();
    let mut event = None;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(props.previous, egui::Button::new(widgets[0]))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            event = Some(HunkBarEvent::Previous);
        }
        ui.label(widgets[1]);
        if ui
            .add_enabled(props.next, egui::Button::new(widgets[2]))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            event = Some(HunkBarEvent::Next);
        }
    });
    event
}
