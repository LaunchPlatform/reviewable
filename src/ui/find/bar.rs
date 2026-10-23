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

/// Enter and Escape belong to the bar while its field has focus, or while the
/// pointer is over the bar and no other widget has focus. An open popup keeps them.
///
/// Focus is judged as it stood when the frame began: egui drops focus on Escape
/// before any widget runs, and a single-line field gives it up on Enter.
/// `focus_before` is the focus the bar saw at the end of its previous frame.
fn owns_keys(
    ui: &egui::Ui,
    bar: &egui::Response,
    edit_id: egui::Id,
    focus_before: Option<egui::Id>,
) -> bool {
    if ui.ctx().any_popup_open() {
        return false;
    }
    let (focus_now, field_had_focus) =
        ui.memory(|mem| (mem.focused(), mem.had_focus_last_frame(edit_id)));
    let ours_or_none = |focus: Option<egui::Id>| focus.is_none_or(|id| id == edit_id);
    if focus_now == Some(edit_id) || (field_had_focus && focus_now.is_none()) {
        return true;
    }
    let pointer_over = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pos| bar.rect.contains(pos));
    pointer_over && ours_or_none(focus_now) && ours_or_none(focus_before)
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
    let focus_memo = bar_id.with("focus-before");
    let focus_before: Option<egui::Id> = ui.data(|data| data.get_temp(focus_memo)).flatten();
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
    let owns = owns_keys(ui, &shown.response, edit_id, focus_before);
    let focus_after = ui.memory(egui::Memory::focused);
    ui.data_mut(|data| data.insert_temp(focus_memo, focus_after));
    if owns {
        if stepped.is_none() {
            stepped = take_enter(ui);
        }
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            close = true;
        }
    }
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

    const SCREEN: egui::Rect = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(800.0, 400.0));
    const MATCHES: [super::FindMatch<'static>; 2] = [
        super::FindMatch { label: "alpha one" },
        super::FindMatch { label: "alpha two" },
    ];

    struct Frame {
        report: FindReport,
        enter_left: bool,
        escape_left: bool,
    }

    /// One frame: an optional "other" text field first, then the bar.
    fn frame(
        ctx: &egui::Context,
        find: &FindState,
        time: f64,
        events: Vec<egui::Event>,
        other_focused: bool,
    ) -> Frame {
        let input = egui::RawInput {
            screen_rect: Some(SCREEN),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let output = ctx.run_ui(input, |ui| {
            if other_focused {
                let other = ui.make_persistent_id("other-field");
                ui.memory_mut(|mem| mem.request_focus(other));
                let mut text = String::new();
                ui.add(egui::TextEdit::singleline(&mut text).id(other));
            }
            let model = find.model(&MATCHES, SCREEN).expect("open bar");
            let report = ui.push_id(model.place, |ui| super::show(ui, &model)).inner;
            let (enter_left, escape_left) = ui.input(|input| {
                let left = |key| {
                    input.events.iter().any(|event| {
                        matches!(event, egui::Event::Key { key: pressed, .. } if *pressed == key)
                    })
                };
                (left(egui::Key::Enter), left(egui::Key::Escape))
            });
            out = Some(Frame {
                report,
                enter_left,
                escape_left,
            });
        });
        output.drop_without_applying_deltas();
        out.expect("frame ran")
    }

    fn key(key: egui::Key, shift: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                shift,
                ..Default::default()
            },
        }
    }

    fn opened(focus: bool) -> FindState {
        let mut find = FindState::default();
        find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: None,
        });
        find.on_event(&super::FindEvent::Query("alpha".to_owned()), 0);
        if !focus {
            find.on_report(
                &FindReport {
                    took_focus: true,
                    ..Default::default()
                },
                0,
            );
        }
        find
    }

    fn step(backward: bool) -> super::FindEvent {
        super::FindEvent::Step { backward }
    }

    #[test]
    fn enter_in_the_focused_field_steps_and_is_consumed() {
        let ctx = egui::Context::default();
        let mut find = opened(true);
        let first = frame(&ctx, &find, 0.0, Vec::new(), false);
        assert!(first.report.took_focus);
        find.on_report(&first.report, MATCHES.len());

        let enter = frame(&ctx, &find, 0.1, vec![key(egui::Key::Enter, false)], false);
        assert_eq!(enter.report.events, vec![step(false)]);
        assert!(!enter.enter_left);
        let back = frame(&ctx, &find, 0.2, vec![key(egui::Key::Enter, true)], false);
        assert_eq!(back.report.events, vec![step(true)]);
    }

    #[test]
    fn enter_and_escape_elsewhere_are_left_for_other_widgets() {
        let ctx = egui::Context::default();
        let find = opened(false);
        let bar = frame(&ctx, &find, 0.0, Vec::new(), false)
            .report
            .chrome
            .expect("bar painted")
            .rect;
        let away = egui::pos2(20.0, SCREEN.bottom() - 20.0);
        assert!(!bar.contains(away));

        let keys = || {
            vec![
                egui::Event::PointerMoved(away),
                key(egui::Key::Enter, false),
                key(egui::Key::Escape, false),
            ]
        };
        let unfocused = frame(&ctx, &find, 0.1, keys(), false);
        assert!(unfocused.report.events.is_empty());
        assert!(unfocused.enter_left);
        assert!(unfocused.escape_left);

        let over_bar = || {
            vec![
                egui::Event::PointerMoved(bar.center()),
                key(egui::Key::Enter, false),
            ]
        };
        frame(&ctx, &find, 0.2, Vec::new(), true);
        let typing = frame(&ctx, &find, 0.3, over_bar(), true);
        assert!(typing.report.events.is_empty());
        assert!(typing.enter_left);
    }

    #[test]
    fn enter_over_the_bar_steps_when_nothing_else_has_focus() {
        let ctx = egui::Context::default();
        let find = opened(false);
        let bar = frame(&ctx, &find, 0.0, Vec::new(), false)
            .report
            .chrome
            .expect("bar painted")
            .rect;
        let hovered = frame(
            &ctx,
            &find,
            0.1,
            vec![
                egui::Event::PointerMoved(bar.center()),
                key(egui::Key::Enter, false),
            ],
            false,
        );
        assert_eq!(hovered.report.events, vec![step(false)]);
        assert!(!hovered.enter_left);
    }

    #[test]
    fn escape_in_the_focused_field_closes_the_bar() {
        let ctx = egui::Context::default();
        let mut find = opened(true);
        let first = frame(&ctx, &find, 0.0, Vec::new(), false);
        find.on_report(&first.report, MATCHES.len());
        let escape = frame(&ctx, &find, 0.1, vec![key(egui::Key::Escape, false)], false);
        assert_eq!(escape.report.events, vec![super::FindEvent::Close]);
        assert!(escape.report.chrome.is_none());
        assert!(!escape.escape_left);
    }
}
