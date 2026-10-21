//! Which widget owns the pointer this frame, and what a press in the code means.

use crate::ui::DeletionGeom;
use crate::ui::RowGeom;

#[derive(Clone, Copy)]
pub(super) struct PointerFrame {
    pub(super) pos: Option<egui::Pos2>,
    /// Where the primary press began. Cleared on release, so a same-frame click
    /// falls back to `pos`.
    pub(super) press_origin: Option<egui::Pos2>,
    pub(super) pressed: bool,
    pub(super) released: bool,
    pub(super) down: bool,
    pub(super) shift: bool,
    pub(super) jump: bool,
    pub(super) double: bool,
    pub(super) alt: bool,
    /// `Context::egui_is_using_pointer`: some widget has this press or drag.
    pub(super) pointer_in_use: bool,
}

/// What the code surface should do with one pointer snapshot.
///
/// egui 0.37 does not consume `pointer.primary_pressed`. A scrollbar or a nav
/// button claims the pointer through `Sense` (`egui_is_using_pointer` /
/// `dragged_id`), and the raw position still lies on the row underneath.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PointerIntent {
    None,
    SelectText,
    /// A drag that already started in the code viewport.
    DragText,
    StartNote,
    OpenNote,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PointerClaim {
    pub pressed: bool,
    pub down: bool,
    pub released: bool,
    /// Press began inside the code viewport, not on a nav button or the explain pane.
    pub press_in_code: bool,
    /// The code row under the pointer is the widget egui gave this press to.
    pub code_owns_pointer: bool,
    /// A scrollbar, nav button, or other widget already has this pointer.
    pub other_owns_pointer: bool,
    pub over_text: bool,
    pub over_gutter: bool,
    pub selecting: bool,
    pub noting: bool,
    pub jump: bool,
    pub alt: bool,
    pub double_click: bool,
    pub suppress: bool,
}

/// The code surface may start a press. A drag already in progress is separate.
pub(super) fn pointer_reaches_code(claim: &PointerClaim) -> bool {
    !claim.suppress && !claim.other_owns_pointer && claim.code_owns_pointer && claim.press_in_code
}

pub(super) fn pointer_intent(claim: PointerClaim) -> PointerIntent {
    // Crossing a scrollbar or a nav button must not steal a drag that started
    // on the code, and must not cancel the note that drag will open.
    if claim.selecting && (claim.down || claim.released) {
        return PointerIntent::DragText;
    }
    if claim.noting && !claim.down {
        return PointerIntent::OpenNote;
    }
    if !pointer_reaches_code(&claim)
        || claim.jump
        || claim.alt
        || claim.double_click
        || !claim.pressed
    {
        return PointerIntent::None;
    }
    if claim.over_gutter {
        return PointerIntent::StartNote;
    }
    if claim.over_text {
        return PointerIntent::SelectText;
    }
    PointerIntent::None
}

pub(super) fn press_started_in_code(
    origin: Option<egui::Pos2>,
    pos: Option<egui::Pos2>,
    use_pos_if_origin_gone: bool,
    viewport: Option<egui::Rect>,
) -> bool {
    let Some(rect) = viewport else {
        return false;
    };
    let point = match origin {
        Some(origin) => Some(origin),
        None if use_pos_if_origin_gone => pos,
        None => None,
    };
    point.is_some_and(|point| rect.contains(point))
}

pub(super) fn response_owns_pointer(response: &egui::Response) -> bool {
    response.is_pointer_button_down_on() || response.clicked() || response.dragged()
}

/// The row's own `Response` for a press that began on that row.
///
/// `begin_pass` has already given the press to the widget under the pointer.
/// A flag saved during the previous paint is still false on that press.
pub(super) fn code_row_owns_pointer(
    ctx: &egui::Context,
    geoms: &[RowGeom],
    pos: Option<egui::Pos2>,
) -> bool {
    let Some(pos) = pos else {
        return false;
    };
    geoms.iter().any(|geom| {
        geom.rect.contains(pos)
            && ctx
                .read_response(geom.id)
                .is_some_and(|response| response_owns_pointer(&response))
    })
}

pub(super) fn deletion_mark_owns_pointer(
    ctx: &egui::Context,
    marks: &[DeletionGeom],
    pos: Option<egui::Pos2>,
) -> bool {
    let Some(pos) = pos else {
        return false;
    };
    marks.iter().any(|mark| {
        mark.rect.contains(pos)
            && ctx
                .read_response(mark.id)
                .is_some_and(|response| response_owns_pointer(&response))
    })
}

/// True when some widget other than the code row or a deletion mark has the pointer.
pub(super) fn other_widget_owns(ctx: &egui::Context, code_owns: bool, mark_owns: bool) -> bool {
    if code_owns || mark_owns {
        return false;
    }
    ctx.egui_is_using_pointer() || ctx.dragged_id().is_some()
}

pub(in crate::ui) fn jump_modifiers(mods: egui::Modifiers) -> bool {
    mods.ctrl || mods.command || mods.mac_cmd
}

pub(super) fn pointer_frame(ctx: &egui::Context) -> PointerFrame {
    let pointer_in_use = ctx.egui_is_using_pointer();
    ctx.input(|input| {
        let pos = input.pointer.interact_pos().or(input.pointer.hover_pos());
        let pressed = input.pointer.primary_pressed();
        let double = input
            .pointer
            .button_double_clicked(egui::PointerButton::Primary);
        PointerFrame {
            pos,
            press_origin: input.pointer.press_origin(),
            pressed,
            released: input.pointer.primary_released(),
            down: input.pointer.primary_down(),
            shift: input.modifiers.shift,
            jump: jump_modifiers(input.modifiers),
            double,
            alt: input.modifiers.alt,
            pointer_in_use,
        }
    })
}

pub(in crate::ui) fn ctrl_or_cmd(ui: &egui::Ui) -> bool {
    ui.input(|input| jump_modifiers(input.modifiers))
}

/// Ctrl/Cmd click jumps. A double-click selects the word and does not jump.
pub(in crate::ui) fn pointer_wants_jump(modified: bool, double: bool) -> bool {
    modified && !double
}

/// Line numbers that open a note use a pointing hand. The code itself stays a text cursor.
pub(super) fn hover_code_cursor(
    ui: &egui::Ui,
    pos: egui::Pos2,
    span_rect: egui::Rect,
    text_x: f32,
    line_no: Option<u32>,
) {
    if !span_rect.contains(pos) {
        return;
    }
    if pos.x < text_x {
        if line_no.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        return;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
}
