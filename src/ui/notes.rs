//! Review notes.
//!
//! A range note is a block between code lines. The list is those notes in one place.

use super::viewer::COMPOSER_MIN_LINES;
use super::viewer::COMPOSER_PAD_Y;
use super::viewer::COMPOSER_TABS_H;
use super::viewer::DRAFT_KEY;
use super::viewer::LineAttachment;
use super::viewer::composer_field_height;
use super::viewer::note_text_rows;
use crate::shell::ComposerMode;
use crate::shell::Note;
use crate::shell::NoteDraft;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum NotesEvent {
    MarkSubmitted(usize),
    Close,
}

/// The notes window. The host keeps it open.
pub(in crate::ui) fn notes_window(ui: &egui::Ui, notes: &[Note]) -> Vec<NotesEvent> {
    let mut open = true;
    let mut events = Vec::new();
    egui::Window::new("Notes")
        .id(ui.make_persistent_id("notes-window"))
        .constrain_to(ui.clip_rect().intersect(ui.ctx().content_rect()))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(420.0)
        .show(ui.ctx(), |ui| {
            if notes.is_empty() {
                ui.label("No notes yet.");
                return;
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (index, note) in notes.iter().enumerate() {
                        ui.separator();
                        ui.label(place_label(note));
                        if note.mode.shows_caption() {
                            ui.label(note.mode.label());
                        }
                        if !note.body.is_empty() {
                            ui.label(&note.body);
                        }
                        ui.push_id(index, |ui| {
                            if note.submitted {
                                ui.label("Done");
                            } else if ui.button("Mark done").clicked() {
                                events.push(NotesEvent::MarkSubmitted(index));
                            }
                        });
                    }
                });
        });
    if !open {
        events.push(NotesEvent::Close);
    }
    events
}

pub(super) struct NoteUi<'a> {
    pub(super) notes: &'a mut Vec<Note>,
    pub(super) draft: &'a mut Option<NoteDraft>,
    pub(super) edit_id: &'a mut Option<egui::Id>,
    pub(super) draft_scroll: &'a mut bool,
    pub(super) draft_focus: &'a mut bool,
    pub(super) open_list: &'a mut bool,
}

pub(super) fn inline_attachments(
    path: &str,
    notes: &[Note],
    draft: Option<&NoteDraft>,
) -> Vec<LineAttachment> {
    let mut attachments = Vec::new();
    for (index, note) in notes.iter().enumerate() {
        if note.path != path {
            continue;
        }
        attachments.push(LineAttachment {
            side: note.side,
            end_line: note.end_line,
            file_level: note.file_level,
            lines: note.lines,
            order: u32::try_from(index).unwrap_or(u32::MAX - 1),
            key: u64::try_from(index).unwrap_or(0),
            editing: false,
            body_lines: note_text_rows(&note.body),
            question: note.mode.shows_caption(),
        });
    }
    if let Some(draft) = draft.filter(|draft| draft.path == path) {
        attachments.push(LineAttachment {
            side: draft.side,
            end_line: draft.end_line,
            file_level: draft.file_level,
            lines: draft.lines,
            order: u32::MAX,
            key: DRAFT_KEY,
            editing: true,
            body_lines: note_text_rows(&draft.body),
            question: false,
        });
    }
    attachments
}

pub(super) fn paint_inline_block(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    key: u64,
    state: &mut NoteUi<'_>,
) -> f32 {
    if rect.width() < 8.0 || rect.height() < 8.0 {
        return 0.0;
    }
    let mut used = 0.0;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        let (fill, stroke) = match crate::ui::appearance::Shade::current(ui) {
            crate::ui::appearance::Shade::Dark => (
                egui::Color32::from_rgb(22, 32, 48),
                egui::Color32::from_rgb(72, 120, 184),
            ),
            crate::ui::appearance::Shade::Light => (
                egui::Color32::from_rgb(236, 242, 252),
                egui::Color32::from_rgb(120, 156, 204),
            ),
        };
        let mut frame = egui::Frame::NONE;
        frame.inner_margin = egui::Margin::same(8);
        if key != DRAFT_KEY {
            frame.fill = fill;
            frame.stroke = egui::Stroke::new(1., stroke);
            frame.corner_radius = egui::CornerRadius::same(4);
        }
        let response = frame.show(ui, |ui| {
            ui.set_width((rect.width() - 16.0).max(1.0));
            ui.spacing_mut().item_spacing.y = 4.0;
            if key == DRAFT_KEY {
                paint_draft(ui, state);
            } else {
                paint_saved(ui, key, state);
            }
        });
        used = response.response.rect.height();
    });
    used
}

fn paint_draft(ui: &mut egui::Ui, state: &mut NoteUi<'_>) {
    let mut save = false;
    let mut cancel = false;
    ui.spacing_mut().item_spacing.y = 0.0;
    if let Some(draft) = state.draft.as_mut() {
        let width = ui.available_width();
        let field_h = composer_field_height(note_text_rows(&draft.body));
        let (input_rect, _) =
            ui.allocate_exact_size(egui::vec2(width, field_h), egui::Sense::hover());
        let (tab_rect, _) =
            ui.allocate_exact_size(egui::vec2(width, COMPOSER_TABS_H), egui::Sense::hover());
        paint_input_chrome(ui, input_rect);
        let hint = if draft.file_level {
            draft.mode.file_hint()
        } else {
            draft.mode.hint()
        };
        let edit_id = ui.make_persistent_id("composer-field");
        if *state.draft_focus {
            ui.memory_mut(|mem| mem.request_focus(edit_id));
            *state.draft_focus = false;
        }
        let focused = ui.memory(|mem| mem.has_focus(edit_id));
        let shift_tab = focused
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
        let tab = focused
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
        let submit = focused
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let escape = focused
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let text_rect = input_rect.shrink2(egui::vec2(10.0, COMPOSER_PAD_Y));
        let rows = note_text_rows(&draft.body).max(COMPOSER_MIN_LINES);
        let edit = ui.put(
            text_rect,
            egui::TextEdit::multiline(&mut draft.body)
                .id(edit_id)
                .desired_width(text_rect.width())
                .desired_rows(rows)
                .hint_text(hint)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .align(egui::Align2::LEFT_TOP)
                .event_filter(egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                }),
        );
        *state.edit_id = Some(edit.id);
        let had_focus = focused || edit.has_focus();
        let mode_before = draft.mode;
        let key = if shift_tab {
            ModeKey::Previous
        } else if tab {
            ModeKey::Next
        } else {
            ModeKey::None
        };
        let store = paint_composer_bar(ui, tab_rect, draft, key);
        if had_focus && draft.mode != mode_before {
            edit.request_focus();
        }
        save = (submit || store) && !draft.body.trim().is_empty();
        cancel = escape;
    }
    if save && let Some(draft) = state.draft.take() {
        crate::shell::store_range_note(state.notes, &draft);
        *state.open_list = true;
    } else if cancel {
        *state.draft = None;
        *state.draft_focus = false;
    }
}

const INPUT_FILL: egui::Color32 = egui::Color32::from_rgb(12, 16, 24);
const INPUT_STROKE: egui::Color32 = egui::Color32::from_rgb(120, 168, 220);
const TAB_INACTIVE_FILL: egui::Color32 = egui::Color32::from_rgb(36, 48, 68);
const TAB_INACTIVE_STROKE: egui::Color32 = egui::Color32::from_rgb(70, 90, 120);
const TAB_ACTIVE_TEXT: egui::Color32 = egui::Color32::from_rgb(244, 248, 255);
const TAB_INACTIVE_TEXT: egui::Color32 = egui::Color32::from_rgb(170, 184, 206);

const FIELD_RADIUS: u8 = 8;

fn field_colors(ui: &egui::Ui) -> (egui::Color32, egui::Color32, egui::Color32) {
    if ui.visuals().dark_mode {
        (INPUT_FILL, INPUT_STROKE, TAB_ACTIVE_TEXT)
    } else {
        (
            egui::Color32::from_rgb(247, 250, 255),
            ui.visuals().hyperlink_color,
            ui.visuals().strong_text_color(),
        )
    }
}

fn inactive_colors(ui: &egui::Ui) -> (egui::Color32, egui::Color32, egui::Color32) {
    if ui.visuals().dark_mode {
        (TAB_INACTIVE_FILL, TAB_INACTIVE_STROKE, TAB_INACTIVE_TEXT)
    } else {
        (
            egui::Color32::from_rgb(231, 238, 248),
            egui::Color32::from_rgb(162, 181, 207),
            ui.visuals().text_color(),
        )
    }
}

fn paint_input_chrome(ui: &egui::Ui, rect: egui::Rect) {
    let painter = ui.painter();
    let (fill, stroke, _) = field_colors(ui);
    // The leftmost tab is always flush with this edge, so that corner lives on the tab.
    let radius = egui::CornerRadius {
        nw: FIELD_RADIUS,
        ne: FIELD_RADIUS,
        sw: 0,
        se: FIELD_RADIUS,
    };
    painter.rect(
        rect,
        radius,
        fill,
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
}

#[derive(Clone, Copy)]
enum ModeKey {
    Previous,
    Next,
    None,
}

/// Tabs share the field's bottom edge. A send icon sits at the right of that row.
fn paint_composer_bar(
    ui: &mut egui::Ui,
    row: egui::Rect,
    draft: &mut crate::shell::NoteDraft,
    key: ModeKey,
) -> bool {
    let submit = egui::Rect::from_center_size(
        egui::pos2(row.right() - SUBMIT_ICON * 0.5, row.center().y),
        egui::vec2(SUBMIT_ICON, SUBMIT_ICON),
    );
    let tabs = egui::Rect::from_min_max(
        row.min,
        egui::pos2((submit.left() - 8.0).max(row.left()), row.bottom()),
    );
    if let Some(mode) = paint_mode_tabs(ui, tabs, draft.mode) {
        draft.set_mode(mode);
    } else {
        match key {
            ModeKey::Previous => draft.set_mode(draft.mode.prev()),
            ModeKey::Next => draft.set_mode(draft.mode.next()),
            ModeKey::None => {}
        }
    }
    paint_submit(ui, submit, &draft.body)
}

const SUBMIT_ICON: f32 = 22.0;

/// Upside-down tabs along the bottom of the field. Every tab meets that edge.
fn paint_mode_tabs(
    ui: &mut egui::Ui,
    row: egui::Rect,
    current: ComposerMode,
) -> Option<ComposerMode> {
    let font = egui::FontId::proportional(13.0);
    let mut widths = Vec::new();
    for mode in ComposerMode::ALL {
        let galley = ui.ctx().fonts_mut(|fonts| {
            fonts.layout_no_wrap(mode.label().to_owned(), font.clone(), TAB_ACTIVE_TEXT)
        });
        widths.push(galley.size().x + 22.0);
    }
    let gap = 4.0;
    let gaps = u8::try_from(ComposerMode::ALL.len().saturating_sub(1)).unwrap_or(0);
    let natural: f32 = widths.iter().sum::<f32>() + gap * f32::from(gaps);
    let scale = if natural > row.width() && natural > 0.0 {
        row.width() / natural
    } else {
        1.0
    };
    let mut clicked = None;
    let mut x = row.left();
    for (mode, width) in ComposerMode::ALL.into_iter().zip(widths) {
        let width = width * scale;
        let active = mode == current;
        // Overlap the field's bottom stroke so the tab and the box share one edge.
        let rect = egui::Rect::from_min_size(
            egui::pos2(x, row.top() - 1.0),
            egui::vec2(width, row.height() + 1.0),
        );
        let response = ui
            .interact(
                rect,
                ui.make_persistent_id(mode.label()),
                egui::Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            clicked = Some(mode);
            ui.memory_mut(|mem| mem.surrender_focus(response.id));
        }
        let (fill, stroke, text) = if active {
            field_colors(ui)
        } else {
            inactive_colors(ui)
        };
        let radius = egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: FIELD_RADIUS,
            se: FIELD_RADIUS,
        };
        ui.painter().rect(
            rect,
            radius,
            fill,
            egui::Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
        if active {
            // Cover the field's bottom stroke so the open tab reads as part of the field.
            // The left stroke stays, and on the first tab it continues the field.
            let seam_left = rect.left() + 1.0;
            let seam = egui::Rect::from_min_size(
                egui::pos2(seam_left, row.top() - 1.0),
                egui::vec2((rect.right() - 1.0 - seam_left).max(1.0), 2.0),
            );
            ui.painter()
                .rect_filled(seam, egui::CornerRadius::ZERO, fill);
        }
        let galley = ui
            .ctx()
            .fonts_mut(|fonts| fonts.layout_no_wrap(mode.label().to_owned(), font.clone(), text));
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter_at(rect).galley(text_pos, galley, text);
        x += width + gap * scale;
    }
    clicked
}

fn paint_submit(ui: &mut egui::Ui, rect: egui::Rect, body: &str) -> bool {
    let ready = !body.trim().is_empty();
    let fill = if ready {
        egui::Color32::from_rgb(46, 102, 176)
    } else {
        inactive_colors(ui).0
    };
    let color = if ready {
        TAB_ACTIVE_TEXT
    } else {
        inactive_colors(ui).2
    };
    let response = ui.interact(
        rect,
        ui.make_persistent_id("composer-submit"),
        egui::Sense::click(),
    );
    let response = if ready {
        response
            .on_hover_text("Submit")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    ui.painter()
        .circle_filled(rect.center(), rect.width() * 0.5, fill);
    let (glyph, mut font) = super::kit::phosphor_icon("paper-plane-tilt")
        .unwrap_or(('↑', egui::FontId::proportional(14.0)));
    font.size = 14.0;
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph.to_string(),
        font,
        color,
    );
    response.clicked() && ready
}

fn paint_saved(ui: &mut egui::Ui, key: u64, state: &mut NoteUi<'_>) {
    let Some(index) = usize::try_from(key).ok() else {
        return;
    };
    let mut mark = false;
    if let Some(note) = state.notes.get(index) {
        ui.label(place_label(note));
        if note.mode.shows_caption() {
            ui.label(note.mode.label());
        }
        if !note.body.is_empty() {
            ui.label(&note.body);
        }
        if note.submitted {
            ui.label("Done");
        } else if ui.button("Mark done").clicked() {
            mark = true;
        }
    }
    if mark && let Some(note) = state.notes.get_mut(index) {
        crate::shell::mark_submitted_on_this_machine(note);
    }
}

fn place_label(note: &Note) -> String {
    if note.file_level {
        format!("{} · whole file", note.path)
    } else if note.start_line == note.end_line {
        format!("{} · line {}", note.path, note.start_line)
    } else {
        format!(
            "{} · lines {}-{}",
            note.path, note.start_line, note.end_line
        )
    }
}

#[cfg(test)]
#[test]
fn light_theme_composer_has_a_light_writing_surface() {
    let ctx = egui::Context::default();
    ctx.set_theme(egui::ThemePreference::Light);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        paint_input_chrome(
            ui,
            egui::Rect::from_min_size(egui::pos2(10., 10.), egui::vec2(400., 60.)),
        );
    });
    out.textures_delta.clear();
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.fill.r()>220 && r.fill.a()==255))
    );
}
#[cfg(test)]
mod tests {
    use super::NoteUi;
    use super::inline_attachments;
    use super::paint_inline_block;
    use crate::shell::Note;
    use crate::shell::NoteDraft;
    use crate::ui::viewer::DRAFT_KEY;
    use crate::ui::viewer::review_block_height;

    fn saved(body: &str) -> Note {
        crate::ui::fixtures::note("src/ui/notes.rs", 29, 31, body)
    }

    fn measure_once(slot: f32, draw: impl FnOnce(&mut egui::Ui, egui::Rect) -> f32) -> f32 {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..Default::default()
        };
        let mut height = 0.0;
        let mut draw = Some(draw);
        let output = ctx.run_ui(input, |ui| {
            let rect = egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(720.0, slot));
            if let Some(draw) = draw.take() {
                height = draw(ui, rect);
            }
        });
        output.drop_without_applying_deltas();
        height
    }

    #[test]
    fn a_one_line_note_reserves_about_what_it_paints() {
        let note = saved("");
        let attachment = inline_attachments("src/ui/notes.rs", std::slice::from_ref(&note), None);
        let reserved = review_block_height(&attachment[0]);
        let mut notes = vec![note];
        let mut draft = None;
        let mut edit_id = None;
        let mut draft_scroll = false;
        let mut draft_focus = false;
        let mut open_list = false;
        // The slot is much taller than a note. Filling it would be the old hole.
        let painted = measure_once(400.0, |ui, rect| {
            let mut state = NoteUi {
                notes: &mut notes,
                draft: &mut draft,
                edit_id: &mut edit_id,
                draft_scroll: &mut draft_scroll,
                draft_focus: &mut draft_focus,
                open_list: &mut open_list,
            };
            paint_inline_block(ui, rect, 0, &mut state)
        });
        let slot = reserved - 4.0;
        assert!(
            slot + 1.0 >= painted,
            "the slot {slot} clips widgets that need {painted}"
        );
        assert!(
            slot - painted < 8.0,
            "the slot {slot} is taller than the widgets {painted}"
        );
        assert!(
            reserved < 120.0,
            "a note with a header and a button reserved {reserved}"
        );
    }

    #[test]
    fn an_empty_draft_does_not_reserve_a_window() {
        let draft = NoteDraft::from_lines(
            "src/ui/notes.rs",
            38,
            38,
            0,
            crate::shell::LineOrigin::Review,
        );
        let attachment = inline_attachments("src/ui/notes.rs", &[], Some(&draft));
        let reserved = review_block_height(&attachment[0]);
        let mut notes = Vec::new();
        let mut draft_slot = Some(draft);
        let mut edit_id = None;
        let mut draft_scroll = false;
        let mut draft_focus = false;
        let mut open_list = false;
        let painted = measure_once(400.0, |ui, rect| {
            let mut state = NoteUi {
                notes: &mut notes,
                draft: &mut draft_slot,
                edit_id: &mut edit_id,
                draft_scroll: &mut draft_scroll,
                draft_focus: &mut draft_focus,
                open_list: &mut open_list,
            };
            paint_inline_block(ui, rect, DRAFT_KEY, &mut state)
        });
        let slot = reserved - 4.0;
        assert!(
            slot + 1.0 >= painted,
            "the slot {slot} clips the draft that needs {painted}"
        );
        assert!(
            slot - painted < 8.0,
            "the slot {slot} is taller than the draft widgets {painted}"
        );
        assert!(
            reserved < 200.0,
            "an empty draft reserved {reserved}, which is a hole under the buttons"
        );
    }

    #[test]
    fn a_draft_grows_past_the_two_line_field() {
        let empty = NoteDraft::from_lines(
            "src/ui/notes.rs",
            38,
            38,
            0,
            crate::shell::LineOrigin::Review,
        );
        let mut tall = empty.clone();
        tall.body = "one\ntwo\nthree\nfour".to_owned();
        let empty_h =
            review_block_height(&inline_attachments("src/ui/notes.rs", &[], Some(&empty))[0]);
        let tall_h =
            review_block_height(&inline_attachments("src/ui/notes.rs", &[], Some(&tall))[0]);
        let extra = tall_h - empty_h;
        assert!(
            (30.0..50.0).contains(&extra),
            "two lines past the minimum changed the field by {extra}"
        );
    }

    #[test]
    fn a_longer_body_grows_the_block_by_about_those_lines() {
        let short = saved("rewrite this");
        let long = saved("one\ntwo\nthree\nfour\nfive\nsix");
        let short_h =
            review_block_height(&inline_attachments("src/ui/notes.rs", &[short], None)[0]);
        let long_h = review_block_height(&inline_attachments("src/ui/notes.rs", &[long], None)[0]);
        let extra = long_h - short_h;
        assert!(
            (70.0..140.0).contains(&extra),
            "five extra lines changed the block by {extra}, short {short_h} long {long_h}"
        );
    }
}
