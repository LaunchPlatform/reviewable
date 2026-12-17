//! Wheel routing for the code scroll: a wheel over the hover toolbar still scrolls the code.

/// Next code scroll offset after one wheel delta.
///
/// `delta` is egui's `smooth_scroll_delta`. Positive Y moves the content down
/// and decreases the offset. The code `ScrollArea` ignores that delta when the
/// pointer is over the hover toolbar, because the toolbar is a foreground
/// area. The delta still belongs to the code. A scrollbar already receives the
/// wheel, so this leaves `offset` alone.
pub(super) fn code_scroll_after_wheel(
    offset: egui::Vec2,
    delta: egui::Vec2,
    pointer: egui::Pos2,
    overlays: &[egui::Rect],
    scrollbars: &[egui::Rect],
) -> egui::Vec2 {
    if scrollbars.iter().any(|bar| bar.contains(pointer)) {
        return offset;
    }
    if overlays.iter().any(|overlay| overlay.contains(pointer)) {
        return offset - delta;
    }
    offset
}

fn scrollbar_rects(viewport: Option<egui::Rect>, width: f32) -> Vec<egui::Rect> {
    let Some(viewport) = viewport else {
        return Vec::new();
    };
    let width = width.max(1.0);
    vec![
        egui::Rect::from_min_max(
            egui::pos2(viewport.right() - width, viewport.top()),
            viewport.right_bottom(),
        ),
        egui::Rect::from_min_max(
            egui::pos2(viewport.left(), viewport.bottom() - width),
            viewport.right_bottom(),
        ),
    ]
}

pub(super) fn toolbar_scroll_offset(
    ui: &egui::Ui,
    scroll_id: egui::Id,
    overlays: &[egui::Rect],
    prior_viewport: Option<egui::Rect>,
) -> Option<egui::Vec2> {
    if overlays.is_empty() {
        return None;
    }
    let pointer = ui.input(|input| input.pointer.hover_pos())?;
    let delta = ui.input(|input| input.smooth_scroll_delta);
    if delta == egui::Vec2::ZERO {
        return None;
    }
    let offset = egui::scroll_area::State::load(ui.ctx(), scroll_id)
        .map_or(egui::Vec2::ZERO, |state| state.unclamped_offset());
    let bars = scrollbar_rects(prior_viewport, ui.spacing().scroll.bar_width);
    let next = code_scroll_after_wheel(offset, delta, pointer, overlays, &bars);
    (next != offset).then_some(next)
}

/// Previous-frame toolbar and code viewport.
///
/// A wheel over the toolbar still belongs to this scroll. The viewport locates
/// the scrollbars, which already receive the wheel.
#[derive(Clone, Copy)]
pub(super) struct CodeWheel {
    pub(super) hover_bar: Option<egui::Rect>,
    /// Pinned scope stacks from the previous frame. A wheel over either still scrolls.
    pub(super) sticky: [Option<egui::Rect>; 2],
    pub(super) prior_viewport: Option<egui::Rect>,
}
