//! The floating find bar widget. It paints from a [`FindModel`] and reports events.

use super::FindPlace;
use crate::ui::kit::phosphor_icon;

/// One match the bar can paint. The label borrows the line already loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindMatch<'a> {
    /// Preview text shown when hovering the match counter.
    pub label: &'a str,
}

/// What the user did in the bar this frame. [`super::FindState::on_event`] applies it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FindEvent {
    /// The search query text changed.
    Query(String),
    /// Case sensitivity was toggled to the new boolean value.
    Case(bool),
    /// Next match, or the previous one when `backward`. The state wraps.
    Step {
        /// Whether to step backward to the previous match.
        backward: bool,
    },
    /// The bar was dismissed.
    Close,
}

/// Where the bar painted, so the host can route the pointer and the keyboard around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindChrome {
    /// Bounding rectangle of the painted find bar.
    pub rect: egui::Rect,
    /// Cursor the bar wants while the pointer is over it.
    pub cursor: Option<egui::CursorIcon>,
    /// The query field.
    pub edit_id: egui::Id,
}

/// Everything [`show`] reports for one frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindReport {
    /// User events produced while painting this frame.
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
    /// Current query string displayed in the input box.
    pub query: &'a str,
    /// Pane that hosts the find bar.
    pub place: FindPlace,
    /// Zero-based index of the active match.
    pub active: usize,
    /// Matches found on this pane.
    pub matches: &'a [FindMatch<'a>],
    /// Pane the bar floats in, at its upper right. The host fills this from pane rects.
    pub anchor: egui::Rect,
    /// Whether ASCII case matching is enabled.
    pub case_sensitive: bool,
    /// Whether the query input should request focus on this frame.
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

#[derive(Clone, Copy)]
enum ButtonAvailability {
    Enabled,
    Disabled,
}

fn step_button(
    ui: &mut egui::Ui,
    icon: &str,
    fallback: &str,
    tip: &str,
    availability: ButtonAvailability,
) -> egui::Response {
    let enabled = matches!(availability, ButtonAvailability::Enabled);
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

#[derive(Default)]
struct BarInteraction {
    query: String,
    edit_id: Option<egui::Id>,
    query_edited: bool,
    case_toggled: bool,
    close: bool,
    stepped: Option<bool>,
    cursor: Option<egui::CursorIcon>,
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct Summary<'a> {
    pub(in crate::ui) count: usize,
    pub(in crate::ui) active_label: Option<&'a str>,
    pub(in crate::ui) pending: Option<std::time::Instant>,
}

fn paint_bar_contents(
    summary: Summary<'_>,
    ui: &mut egui::Ui,
    model: &FindModel<'_>,
    initial_edit_id: egui::Id,
    width: f32,
    state: &mut BarInteraction,
) {
    let mut refocus = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if let Some((glyph, font)) = phosphor_icon("magnifying-glass") {
            ui.label(egui::RichText::new(glyph.to_string()).font(font));
        } else {
            ui.label("Find");
        }
        if model.request_focus {
            ui.memory_mut(|mem| mem.request_focus(initial_edit_id));
        }
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.query)
                .id(initial_edit_id)
                .desired_width(width)
                .hint_text("Find in this file")
                .return_key(None),
        );
        let edit_id = response.id;
        state.edit_id = Some(edit_id);
        if response.changed() {
            state.query_edited = true;
        }
        if response.hovered() {
            state.cursor = Some(egui::CursorIcon::Text);
        }
        if model.request_focus {
            response.request_focus();
            if let Some(mut edit_state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
                edit_state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::select_all_str(&state.query)));
                edit_state.store(ui.ctx(), edit_id);
            }
        }
        let case = ui
            .selectable_label(model.case_sensitive, "Aa")
            .on_hover_text("Match case")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if case.hovered() {
            state.cursor = Some(egui::CursorIcon::PointingHand);
        }
        if case.clicked() {
            state.case_toggled = true;
            refocus = true;
        }
        let availability = if summary.count == 0 {
            ButtonAvailability::Disabled
        } else {
            ButtonAvailability::Enabled
        };
        let previous = step_button(ui, "caret-up", "↑", "Previous match", availability);
        if previous.hovered() {
            state.cursor = Some(egui::CursorIcon::PointingHand);
        }
        if previous.clicked() {
            state.stepped = Some(true);
            refocus = true;
        }
        let next = step_button(ui, "caret-down", "↓", "Next match", availability);
        if next.hovered() {
            state.cursor = Some(egui::CursorIcon::PointingHand);
        }
        if next.clicked() {
            state.stepped = Some(false);
            refocus = true;
        }
        if !model.query.is_empty() {
            let count = ui.label(
                egui::RichText::new(if let Some(started) = summary.pending {
                    if started.elapsed() >= crate::ui::app::PROGRESS_SHOW_DELAY {
                        "Searching…".to_owned()
                    } else {
                        String::new()
                    }
                } else {
                    match_label(model.active, summary.count)
                })
                .weak(),
            );
            if let Some(label) = summary.active_label
                && !label.is_empty()
            {
                count.on_hover_text(label);
            }
        }
        let dismiss = ui
            .small_button("×")
            .on_hover_text("Close find")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if dismiss.hovered() {
            state.cursor = Some(egui::CursorIcon::PointingHand);
        }
        if dismiss.clicked() {
            state.close = true;
        }
        if refocus {
            ui.memory_mut(|mem| mem.request_focus(edit_id));
        }
    });
}

/// Paints the floating bar. Widget state stays in egui memory, salted from `ui`.
pub fn show(ui: &mut egui::Ui, model: &FindModel<'_>) -> FindReport {
    show_summary(
        ui,
        model,
        Summary {
            count: model.matches.len(),
            active_label: model.matches.get(model.active).map(|m| m.label),
            pending: None,
        },
    )
}

pub(in crate::ui) fn show_summary(
    ui: &mut egui::Ui,
    model: &FindModel<'_>,
    summary: Summary<'_>,
) -> FindReport {
    let anchor = model.anchor;
    let bar_id = ui.make_persistent_id("find-bar");
    let initial_edit_id = ui.make_persistent_id("find-query");
    let width = query_field_width(anchor.width());
    let inset_x = if model.clear_scrollbar { 14.0 } else { 8.0 };
    let origin = anchor.right_top() + egui::vec2(-inset_x, 4.0);
    let mut state = BarInteraction {
        query: model.query.to_owned(),
        ..Default::default()
    };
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
                paint_bar_contents(summary, ui, model, initial_edit_id, width, &mut state);
            });
        });
    let edit_id = state.edit_id.unwrap_or(initial_edit_id);
    let owns = owns_keys(ui, &shown.response, edit_id, focus_before);
    let focus_after = ui.memory(egui::Memory::focused);
    ui.data_mut(|data| data.insert_temp(focus_memo, focus_after));
    if owns {
        if state.stepped.is_none() {
            state.stepped = take_enter(ui);
        }
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            state.close = true;
        }
    }
    let mut report = FindReport::default();
    if state.query_edited {
        report.events.push(FindEvent::Query(state.query));
    }
    if state.case_toggled {
        report.events.push(FindEvent::Case(!model.case_sensitive));
    }
    let edited = state.query_edited || state.case_toggled;
    if !edited
        && (summary.count > 0 || summary.pending.is_some())
        && let Some(backward) = state.stepped
    {
        report.events.push(FindEvent::Step { backward });
    }
    if state.close {
        report.events.push(FindEvent::Close);
        return report;
    }
    report.took_focus = model.request_focus;
    if state.cursor.is_none() && shown.response.hovered() {
        state.cursor = Some(egui::CursorIcon::Default);
    }
    report.chrome = Some(FindChrome {
        rect: shown.response.rect,
        cursor: state.cursor,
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

    #[derive(Clone, Copy)]
    enum OtherFocus {
        None,
        Focused,
    }

    #[derive(Clone, Copy)]
    enum ShiftMod {
        None,
        Held,
    }

    #[derive(Clone, Copy)]
    enum InitialFocus {
        Keep,
        Clear,
    }

    #[derive(Clone, Copy)]
    enum StepDir {
        Forward,
        Backward,
    }

    /// One frame: an optional "other" text field first, then the bar.
    fn frame(
        ctx: &egui::Context,
        find: &FindState,
        time: f64,
        events: Vec<egui::Event>,
        other_focus: OtherFocus,
    ) -> Frame {
        let input = egui::RawInput {
            screen_rect: Some(SCREEN),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let output = ctx.run_ui(input, |ui| {
            if matches!(other_focus, OtherFocus::Focused) {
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

    fn key(key: egui::Key, shift: ShiftMod) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                shift: matches!(shift, ShiftMod::Held),
                ..Default::default()
            },
        }
    }

    fn opened(focus: InitialFocus) -> FindState {
        let mut find = FindState::default();
        find.on_action(&FindAction::Open {
            place: FindPlace::Single,
            selection: None,
        });
        find.on_event(&super::FindEvent::Query("alpha".to_owned()), 0);
        if matches!(focus, InitialFocus::Clear) {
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

    fn step(direction: StepDir) -> super::FindEvent {
        super::FindEvent::Step {
            backward: matches!(direction, StepDir::Backward),
        }
    }

    #[test]
    fn enter_in_the_focused_field_steps_and_is_consumed() {
        let ctx = egui::Context::default();
        let mut find = opened(InitialFocus::Keep);
        let first = frame(&ctx, &find, 0.0, Vec::new(), OtherFocus::None);
        assert!(first.report.took_focus);
        find.on_report(&first.report, MATCHES.len());

        let enter = frame(
            &ctx,
            &find,
            0.1,
            vec![key(egui::Key::Enter, ShiftMod::None)],
            OtherFocus::None,
        );
        assert_eq!(enter.report.events, vec![step(StepDir::Forward)]);
        assert!(!enter.enter_left);
        let back = frame(
            &ctx,
            &find,
            0.2,
            vec![key(egui::Key::Enter, ShiftMod::Held)],
            OtherFocus::None,
        );
        assert_eq!(back.report.events, vec![step(StepDir::Backward)]);
    }

    #[test]
    fn enter_and_escape_elsewhere_are_left_for_other_widgets() {
        let ctx = egui::Context::default();
        let find = opened(InitialFocus::Clear);
        let bar = frame(&ctx, &find, 0.0, Vec::new(), OtherFocus::None)
            .report
            .chrome
            .expect("bar painted")
            .rect;
        let away = egui::pos2(20.0, SCREEN.bottom() - 20.0);
        assert!(!bar.contains(away));

        let keys = || {
            vec![
                egui::Event::PointerMoved(away),
                key(egui::Key::Enter, ShiftMod::None),
                key(egui::Key::Escape, ShiftMod::None),
            ]
        };
        let unfocused = frame(&ctx, &find, 0.1, keys(), OtherFocus::None);
        assert_eq!(unfocused.report.events, Vec::new());
        assert!(unfocused.enter_left);
        assert!(unfocused.escape_left);

        let over_bar = || {
            vec![
                egui::Event::PointerMoved(bar.center()),
                key(egui::Key::Enter, ShiftMod::None),
            ]
        };
        frame(&ctx, &find, 0.2, Vec::new(), OtherFocus::Focused);
        let typing = frame(&ctx, &find, 0.3, over_bar(), OtherFocus::Focused);
        assert_eq!(typing.report.events, Vec::new());
        assert!(typing.enter_left);
    }

    #[test]
    fn enter_over_the_bar_steps_when_nothing_else_has_focus() {
        let ctx = egui::Context::default();
        let find = opened(InitialFocus::Clear);
        let bar = frame(&ctx, &find, 0.0, Vec::new(), OtherFocus::None)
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
                key(egui::Key::Enter, ShiftMod::None),
            ],
            OtherFocus::None,
        );
        assert_eq!(hovered.report.events, vec![step(StepDir::Forward)]);
        assert!(!hovered.enter_left);
    }

    #[test]
    fn escape_in_the_focused_field_closes_the_bar() {
        let ctx = egui::Context::default();
        let mut find = opened(InitialFocus::Keep);
        let first = frame(&ctx, &find, 0.0, Vec::new(), OtherFocus::None);
        find.on_report(&first.report, MATCHES.len());
        let escape = frame(
            &ctx,
            &find,
            0.1,
            vec![key(egui::Key::Escape, ShiftMod::None)],
            OtherFocus::None,
        );
        assert_eq!(escape.report.events, vec![super::FindEvent::Close]);
        assert!(escape.report.chrome.is_none());
        assert!(!escape.escape_left);
    }
}
