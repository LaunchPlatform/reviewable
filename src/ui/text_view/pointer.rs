//! Which widget owns the pointer this frame, and what a press in the code means.

use crate::ui::DeletionGeom;
use crate::ui::RowGeom;

#[derive(Clone, Copy, Debug)]
pub(super) struct PrimaryButton {
    pub(super) pressed: bool,
    pub(super) released: bool,
    pub(super) down: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum ClickKind {
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum JumpModifier {
    None,
    Active,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct InputModifiers {
    pub(super) shift: bool,
    pub(super) jump: bool,
    pub(super) alt: bool,
}

#[derive(Clone, Copy)]
pub(super) struct PointerFrame {
    pub(super) pos: Option<egui::Pos2>,
    /// Where the primary press began, including a drag completed in one frame.
    pub(super) press_origin: Option<egui::Pos2>,
    pub(super) button: PrimaryButton,
    pub(super) click: ClickKind,
    pub(super) modifiers: InputModifiers,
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
    StartReview,
    OpenReview,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PointerOwnership {
    /// Press began inside the code viewport, not on a nav button or the inspection pane.
    pub press_in_code: bool,
    /// The code row under the pointer is the widget egui gave this press to.
    pub code_owns_pointer: bool,
    /// A scrollbar, nav button, or other widget already has this pointer.
    pub other_owns_pointer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PointerTarget {
    None,
    Text,
    Gutter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CodeActivity {
    Idle,
    Selecting,
    Noting,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PointerClaim {
    pub button: PrimaryButton,
    pub ownership: PointerOwnership,
    pub target: PointerTarget,
    pub activity: CodeActivity,
    pub click: ClickKind,
    pub jump: bool,
    pub alt: bool,
    pub suppress: bool,
}

/// The code surface may start a press. A drag already in progress is separate.
pub(super) fn pointer_reaches_code(claim: &PointerClaim) -> bool {
    !claim.suppress
        && !claim.ownership.other_owns_pointer
        && claim.ownership.code_owns_pointer
        && claim.ownership.press_in_code
}

pub(super) fn pointer_intent(claim: PointerClaim) -> PointerIntent {
    // Crossing a scrollbar or a nav button must not steal a drag that started
    // on the code, and must not cancel the note that drag will open.
    if claim.activity == CodeActivity::Selecting && (claim.button.down || claim.button.released) {
        return PointerIntent::DragText;
    }
    if claim.activity == CodeActivity::Noting && !claim.button.down {
        return PointerIntent::OpenReview;
    }
    if !pointer_reaches_code(&claim)
        || claim.jump
        || claim.alt
        || claim.click == ClickKind::Double
        || !claim.button.pressed
    {
        return PointerIntent::None;
    }
    match claim.target {
        PointerTarget::Gutter => PointerIntent::StartReview,
        PointerTarget::Text => PointerIntent::SelectText,
        PointerTarget::None => PointerIntent::None,
    }
}

#[derive(Clone, Copy)]
pub(super) enum OriginFallback {
    Strict,
    UsePos,
}

pub(super) fn press_started_in_code(
    origin: Option<egui::Pos2>,
    pos: Option<egui::Pos2>,
    fallback: OriginFallback,
    viewport: Option<egui::Rect>,
) -> bool {
    let Some(rect) = viewport else {
        return false;
    };
    let point = match origin {
        Some(origin) => Some(origin),
        None if matches!(fallback, OriginFallback::UsePos) => pos,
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

#[derive(Clone, Copy)]
pub(super) enum CodePointerOwner {
    None,
    CodeRow,
    DeletionMark,
}

/// True when some widget other than the code row or a deletion mark has the pointer.
pub(super) fn other_widget_owns(ctx: &egui::Context, owner: CodePointerOwner) -> bool {
    if !matches!(owner, CodePointerOwner::None) {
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
            // egui clears the origin on release. A fast drag can fit in a single frame.
            press_origin: input.pointer.press_origin().or_else(|| {
                if !pressed {
                    return None;
                }
                input.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                })
            }),
            button: PrimaryButton {
                pressed,
                released: input.pointer.primary_released(),
                down: input.pointer.primary_down(),
            },
            click: if double {
                ClickKind::Double
            } else {
                ClickKind::Single
            },
            modifiers: InputModifiers {
                shift: input.modifiers.shift,
                jump: jump_modifiers(input.modifiers),
                alt: input.modifiers.alt,
            },
            pointer_in_use,
        }
    })
}

pub(in crate::ui) fn ctrl_or_cmd(ui: &egui::Ui) -> bool {
    ui.input(|input| jump_modifiers(input.modifiers))
}

/// Ctrl/Cmd click jumps. A double-click selects the word and does not jump.
pub(in crate::ui) fn pointer_wants_jump(modifier: JumpModifier, click: ClickKind) -> bool {
    modifier == JumpModifier::Active && click == ClickKind::Single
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
