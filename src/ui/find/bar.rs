//! The floating find bar widget. It paints from a [`FindModel`] and reports events.

use super::FindPlace;
use crate::ui::kit::phosphor_icon;

/// One match the bar can paint. The label borrows the line already loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindMatch<'a> {
    pub label: &'a str,
}

/// What the user did in the bar this frame. [`super::FindState::on_event`] applies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindEvent {
    Query(String),
    Case(bool),
    /// Next match, or the previous one when `backward`. The state wraps.
    Step {
        backward: bool,
    },
    Close,
}

/// Where the bar painted, so the host can route the pointer and the keyboard around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindChrome {
    pub rect: egui::Rect,
    /// Cursor the bar wants while the pointer is over it.
    pub cursor: Option<egui::CursorIcon>,
    /// The query field.
    pub edit_id: egui::Id,
}

/// Everything [`show`] reports for one frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindReport {
    pub events: Vec<FindEvent>,
    /// The query field took the focus the model asked for.
    pub took_focus: bool,
    /// `None` when the bar closed this frame.
    pub chrome: Option<FindChrome>,
}

/// Borrowed snapshot for one frame. The bar does not own the file.
/// [`super::FindState::model`] builds one for an open bar.
#[derive(Clone, Copy, Debug)]
pub struct FindModel<'a> {
    pub query: &'a str,
    pub place: FindPlace,
    pub active: usize,
    pub matches: &'a [FindMatch<'a>],
    /// Pane the bar floats in, at its upper right. The host fills this from pane rects.
    pub anchor: egui::Rect,
    pub case_sensitive: bool,
    pub request_focus: bool,
    pub keys_blocked: bool,
    /// Unified view and the right pane sit beside the code scrollbar.
    pub clear_scrollbar: bool,
}

fn query_field_width(pane_width: f32) -> f32 {
    // Leave a strip of the top line visible beside the icon, buttons, count, and close.
    const CHROME: f32 = 210.0;
    const KEEP_LINE: f32 = 64.0;
    let fitted = pane_width - CHROME - KEEP_LINE;
    if fitted >= 64.0 {
        fitted.min(160.0)
    } else {
        64.0
    }
}

fn match_label(active: usize, count: usize) -> String {
    if count == 0 {
        return "0 of 0".to_owned();
    }
    let shown = active.saturating_add(1).min(count);
    format!("{shown} of {count}")
}

fn take_enter(ui: &mut egui::Ui) -> Option<bool> {
    let mut shift = None;
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if modifiers.ctrl || modifiers.command || modifiers.mac_cmd || modifiers.alt {
                return true;
            }
            if shift.is_none() {
                shift = Some(modifiers.shift);
            }
            false
        });
    });
    shift
}

fn step_button(
    ui: &mut egui::Ui,
    icon: &str,
    fallback: &str,
    tip: &str,
    enabled: bool,
) -> egui::Response {
    let response = if let Some((glyph, font)) = phosphor_icon(icon) {
        ui.add_enabled(
            enabled,
            egui::Button::new(egui::RichText::new(glyph.to_string()).font(font)).small(),
        )
    } else {
        ui.add_enabled(enabled, egui::Button::new(fallback).small())
    };
    response
        .on_hover_text(tip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Paints the floating bar. Widget state stays in egui memory, salted from `ui`.
pub fn show(ui: &mut egui::Ui, model: &FindModel<'_>) -> FindReport {
    let anchor = model.anchor;
    let bar_id = ui.make_persistent_id("find-bar");
    let mut edit_id = ui.make_persistent_id("find-query");
    let width = query_field_width(anchor.width());
    let inset_x = if model.clear_scrollbar { 14.0 } else { 8.0 };
    let origin = anchor.right_top() + egui::vec2(-inset_x, 4.0);
    let mut query = model.query.to_owned();
    let mut query_edited = false;
    let mut case_toggled = false;
    let mut close = false;
    let mut stepped = None;
    let mut cursor = None;
    let mut refocus = false;
    let shown = egui::Area::new(bar_id)
        .order(egui::Order::Foreground)
        .fixed_pos(origin)
        .pivot(egui::Align2::RIGHT_TOP)
        .movable(false)
        .interactable(true)
        .constrain_to(anchor)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if let Some((glyph, font)) = phosphor_icon("magnifying-glass") {
                        ui.label(egui::RichText::new(glyph.to_string()).font(font));
                    } else {
                        ui.label("Find");
                    }
                    if model.request_focus {
                        ui.memory_mut(|mem| mem.request_focus(edit_id));
                    }
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut query)
                            .id(edit_id)
                            .desired_width(width)
                            .hint_text("Find in this file")
                            .return_key(None),
                    );
                    edit_id = response.id;
                    if response.changed() {
                        query_edited = true;
                    }
                    if response.hovered() {
                        cursor = Some(egui::CursorIcon::Text);
                    }
                    if model.request_focus {
                        response.request_focus();
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
                            state.cursor.set_char_range(Some(
                                egui::text::CCursorRange::select_all_str(&query),
                            ));
                            state.store(ui.ctx(), response.id);
                        }
                    }
                    let case = ui
                        .selectable_label(model.case_sensitive, "Aa")
                        .on_hover_text("Match case")
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if case.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if case.clicked() {
                        case_toggled = true;
                        refocus = true;
                    }
                    let has_hits = !model.matches.is_empty();
                    let previous = step_button(ui, "caret-up", "↑", "Previous match", has_hits);
                    if previous.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if previous.clicked() {
                        stepped = Some(true);
                        refocus = true;
                    }
                    let next = step_button(ui, "caret-down", "↓", "Next match", has_hits);
                    if next.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if next.clicked() {
                        stepped = Some(false);
                        refocus = true;
                    }
                    if !model.keys_blocked {
                        if stepped.is_none() {
                            stepped = take_enter(ui);
                        }
                        if ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                        }) {
                            close = true;
                        }
                    }
                    if !model.query.is_empty() {
                        let count = ui.label(
                            egui::RichText::new(match_label(model.active, model.matches.len()))
                                .weak(),
                        );
                        if let Some(hit) = model.matches.get(model.active)
                            && !hit.label.is_empty()
                        {
                            count.on_hover_text(hit.label);
                        }
                    }
                    let dismiss = ui
                        .small_button("×")
                        .on_hover_text("Close find")
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if dismiss.hovered() {
                        cursor = Some(egui::CursorIcon::PointingHand);
                    }
                    if dismiss.clicked() {
                        close = true;
                    }
                    if refocus {
                        ui.memory_mut(|mem| mem.request_focus(edit_id));
                    }
                });
            });
        });
    let mut report = FindReport::default();
    if query_edited {
        report.events.push(FindEvent::Query(query));
    }
    if case_toggled {
        report.events.push(FindEvent::Case(!model.case_sensitive));
    }
    let edited = query_edited || case_toggled;
    if !edited
        && !model.matches.is_empty()
        && let Some(backward) = stepped
    {
        report.events.push(FindEvent::Step { backward });
    }
    if close {
        report.events.push(FindEvent::Close);
        return report;
    }
    report.took_focus = model.request_focus;
    if cursor.is_none() && shown.response.hovered() {
        cursor = Some(egui::CursorIcon::Default);
    }
    report.chrome = Some(FindChrome {
        rect: shown.response.rect,
        cursor,
        edit_id,
    });
    report
}

#[cfg(test)]
mod tests {
    use super::FindReport;
    use crate::ui::find::FindAction;
    use crate::ui::find::FindPlace;
    use crate::ui::find::FindState;

    #[test]
    fn opening_find_focuses_once() {
        let mut find = FindState::default();
        find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: None,
        });
        find.on_event(&super::FindEvent::Query("kept".to_owned()), 0);
        assert!(find.wants_focus());

        let ctx = egui::Context::default();
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 400.0));
        let input = egui::RawInput {
            screen_rect: Some(anchor),
            ..Default::default()
        };
        let mut focused_id = None;
        let output = ctx.run_ui(input, |ui| {
            let report = show_open(ui, &find, anchor);
            assert!(report.took_focus);
            focused_id = report.chrome.map(|chrome| chrome.edit_id);
            let edit_id = focused_id.expect("query field");
            assert!(ui.ctx().memory(|mem| mem.has_focus(edit_id)));
            let text = egui::TextEdit::load_state(ui.ctx(), edit_id).expect("query state");
            let range = text.cursor.char_range().expect("selection");
            let ends = [range.primary.index.0, range.secondary.index.0];
            assert!(ends.contains(&0));
            assert!(ends.contains(&find.query_on(FindPlace::Single).chars().count()));
            find.on_report(&report, 0);
        });
        output.drop_without_applying_deltas();
        assert!(!find.wants_focus());

        let input = egui::RawInput {
            screen_rect: Some(anchor),
            time: Some(1.0),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            let report = show_open(ui, &find, anchor);
            assert!(!report.took_focus);
            let edit_id = focused_id.expect("query field");
            assert!(ui.ctx().memory(|mem| mem.has_focus(edit_id)));
            find.on_report(&report, 0);
        });
        output.drop_without_applying_deltas();
        assert!(!find.wants_focus());
    }

    fn show_open(ui: &mut egui::Ui, state: &FindState, anchor: egui::Rect) -> FindReport {
        let model = state.model(&[], anchor).expect("open bar");
        ui.push_id(model.place, |ui| super::show(ui, &model)).inner
    }
}
