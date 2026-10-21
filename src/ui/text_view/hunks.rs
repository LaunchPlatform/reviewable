//! The hunk bar above a diff: previous, the counter, and next.

use crate::diff::DiffLine;
use crate::ui::Cmd;

/// Previous, the current index, and Next. Not one button per hunk.
pub(in crate::ui) struct HunkToolbar {
    pub previous: bool,
    pub counter: String,
    pub next: bool,
}

impl HunkToolbar {
    /// The only widgets the bar draws, in order.
    pub(in crate::ui) fn widgets(&self) -> [&str; 3] {
        ["Previous hunk", self.counter.as_str(), "Next hunk"]
    }
}

/// `None` when the file has no hunks, so the bar does not show a fake `1 / 1`.
/// The counter is the 1-based index of `current`, or `0 / N` when none is selected.
pub(in crate::ui) fn hunk_toolbar(
    marks: &[crate::diff::HunkMark],
    current: u32,
) -> Option<HunkToolbar> {
    let count = marks.len();
    if count == 0 {
        return None;
    }
    let index = marks.iter().position(|mark| mark.line == current);
    let shown = index.map_or(0, |index| index + 1);
    Some(HunkToolbar {
        previous: crate::diff::prev_hunk(marks, current).is_some(),
        counter: format!("{shown} / {count}"),
        next: crate::diff::next_hunk(marks, current).is_some(),
    })
}

pub(in crate::ui) fn hunk_bar(
    ui: &mut egui::Ui,
    lines: &[DiffLine],
    current: u32,
    split: bool,
    cmds: &mut Vec<Cmd>,
) {
    let marks = crate::diff::hunk_marks(lines);
    let Some(bar) = hunk_toolbar(&marks, current) else {
        return;
    };
    let unified = if split {
        None
    } else {
        Some(crate::diff::unified_model(lines))
    };
    let reveal = |mark: &crate::diff::HunkMark| hunk_reveal(mark, split, unified.as_ref());
    let previous = crate::diff::prev_hunk(&marks, current);
    let next = crate::diff::next_hunk(&marks, current);
    let widgets = bar.widgets();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(bar.previous, egui::Button::new(widgets[0]))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && let Some(mark) = previous
        {
            cmds.push(reveal(mark));
        }
        ui.label(widgets[1]);
        if ui
            .add_enabled(bar.next, egui::Button::new(widgets[2]))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && let Some(mark) = next
        {
            cmds.push(reveal(mark));
        }
    });
}

/// Scroll target for one hunk. `row` is a 1-based viewport row. The source
/// line is only the button identity and, in split, the pulsed gutter number.
pub(super) fn hunk_reveal(
    mark: &crate::diff::HunkMark,
    split: bool,
    unified: Option<&crate::diff::UnifiedModel<'_>>,
) -> Cmd {
    let nav = if split {
        Some(mark.line)
    } else {
        unified
            .and_then(|model| model.rows.get(mark.unified_row))
            .and_then(|row| row.new_no)
    };
    Cmd::RevealHunk {
        line: mark.line,
        row: crate::diff::hunk_scroll_row(mark, split),
        nav,
    }
}
