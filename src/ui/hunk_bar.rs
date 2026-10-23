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
    pub(in crate::ui) fn new(marks: &[HunkMark], current: u32) -> Option<Self> {
        let count = marks.len();
        if count == 0 {
            return None;
        }
        let index = marks.iter().position(|mark| mark.line == current);
        let shown = index.map_or(0, |index| index + 1);
        Some(Self {
            previous: crate::diff::prev_hunk(marks, current).is_some(),
            counter: format!("{shown} / {count}"),
            next: crate::diff::next_hunk(marks, current).is_some(),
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
    /// The hunk this event moves to. Both directions wrap.
    pub(in crate::ui) fn target(self, marks: &[HunkMark], current: u32) -> Option<&HunkMark> {
        match self {
            Self::Previous => crate::diff::prev_hunk(marks, current),
            Self::Next => crate::diff::next_hunk(marks, current),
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
