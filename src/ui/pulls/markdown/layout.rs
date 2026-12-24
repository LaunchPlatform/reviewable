//! Measurements live as long as one immutable file preview. Keep the first
//! pass exact so scrolling never depends on estimates of paragraph height.
use super::{Cell, Style};
use egui::{FontId, Rect, Ui, Vec2};

#[derive(PartialEq)]
struct Metrics {
    width: f32,
    scale: f32,
    body: FontId,
    mono: FontId,
    spacing: Vec2,
}

#[derive(Default)]
pub(in crate::ui::pulls) struct Layout {
    metrics: Option<Metrics>,
    pub(super) blocks: Vec<Measurement>,
    pub(super) tables: std::collections::HashMap<usize, Table>,
}

impl Layout {
    /// Immutable, image-free rows can use the same offscreen fast path as prose.
    pub(in crate::ui::pulls) fn static_row(
        &mut self,
        ui: &mut Ui,
        count: usize,
        index: usize,
        draw: impl FnOnce(&mut Ui),
    ) {
        self.prepare(ui, count);
        show(ui, Some(&mut self.blocks[index]), &[], draw);
    }

    pub(super) fn prepare(&mut self, ui: &Ui, blocks: usize) {
        let metrics = Metrics {
            width: ui.available_width(),
            scale: ui.pixels_per_point(),
            body: egui::TextStyle::Body.resolve(ui.style()),
            mono: egui::TextStyle::Monospace.resolve(ui.style()),
            spacing: ui.spacing().item_spacing,
        };
        if self.metrics.as_ref() != Some(&metrics) {
            self.metrics = Some(metrics);
            self.blocks.clear();
            self.blocks.resize_with(blocks, Measurement::default);
            self.tables.clear();
        }
    }
}

#[derive(Default)]
pub(super) struct Table {
    pub(super) widths: Vec<f32>,
    pub(super) rows: Vec<Measurement>,
}

#[derive(Default)]
pub(super) enum Measurement {
    #[default]
    Unknown,
    Dynamic,
    Fixed(Vec2),
}

pub(super) fn show(
    ui: &mut Ui,
    measurement: Option<&mut Measurement>,
    cells: &[Cell],
    draw: impl FnOnce(&mut Ui),
) {
    let Some(size) = measurement else {
        draw(ui);
        return;
    };
    if matches!(size, Measurement::Unknown)
        && cells
            .iter()
            .flat_map(|cell| &cell.spans)
            .any(|span| matches!(span.style, Style::Image { .. }))
    {
        // Loading or revoking an image can change its row even offscreen.
        *size = Measurement::Dynamic;
    }
    if let Measurement::Fixed(extent) = size {
        let rect = Rect::from_min_size(ui.next_widget_position(), *extent);
        if !ui.is_rect_visible(rect) {
            // Like scope, advance by one auto ID so later widgets retain focus and selection.
            ui.advance_cursor_after_rect(rect);
            return;
        }
    }
    let response = ui.scope(draw).response;
    if !matches!(size, Measurement::Dynamic) {
        *size = Measurement::Fixed(response.rect.size());
    }
}
