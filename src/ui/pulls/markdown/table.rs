//! Compact columns for short fields, remaining space for prose.
use super::{Cell, Images, Source, layout, show_cell};
use egui::{Align, Layout, Ui, vec2};
use pulldown_cmark::Alignment;

const PAD: f32 = 10.;

fn widths(rows: &[Vec<Cell>], columns: usize, available: f32, em: f32) -> Vec<f32> {
    let mut weights = vec![6.; columns];
    for row in rows {
        for (cell, weight) in row.iter().zip(&mut weights) {
            // Bound the influence of a single URL or unusually long paragraph.
            let chars = cell
                .spans
                .iter()
                .flat_map(|s| s.text.chars())
                .take(52)
                .count();
            *weight = f32::max(*weight, crate::count_f32(chars));
        }
    }
    let total: f32 = weights.iter().sum();
    // Reserve each column's minimum before sharing the remainder. Clamping
    // after distribution would push the last column just outside the pane.
    let minimum = |weight: f32| (weight * 0.35).clamp(4., 9.) * em + PAD * 2.;
    let required: f32 = weights.iter().copied().map(minimum).sum();
    let spare = (available - required).max(0.);
    for width in &mut weights {
        *width = minimum(*width) + spare * *width / total;
    }
    weights
}

pub(super) fn show(
    ui: &mut Ui,
    columns: &[Alignment],
    rows: &[Vec<Cell>],
    images: Option<(&Images, &[Source])>,
    cache: Option<&mut layout::Table>,
    clicked: &mut super::Clicked,
) {
    let em = egui::TextStyle::Body.resolve(ui.style()).size;
    let measure = || widths(rows, columns.len(), ui.available_width(), em);
    let uncached;
    let (widths, mut sizes) = if let Some(table) = cache {
        if table.rows.is_empty() {
            table.widths = measure();
            table
                .rows
                .resize_with(rows.len(), layout::Measurement::default);
        }
        (&table.widths, Some(&mut table.rows))
    } else {
        uncached = measure();
        (&uncached, None)
    };
    let border = ui.visuals().widgets.noninteractive.bg_stroke;
    let header = ui.visuals().code_bg_color;
    let stripe = ui.visuals().faint_bg_color;
    egui::ScrollArea::horizontal()
        .id_salt(ui.next_auto_id())
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            for (i, row) in rows.iter().enumerate() {
                let size = sizes.as_mut().map(|sizes| &mut sizes[i]);
                layout::show(ui, size, row, |ui| {
                    let fill = match i {
                        0 => header,
                        n if n % 2 == 0 => stripe,
                        _ => egui::Color32::TRANSPARENT,
                    };
                    let frame = egui::Frame::NONE
                        .fill(fill)
                        .show(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                for ((cell, alignment), &width) in
                                    row.iter().zip(columns).zip(widths)
                                {
                                    let align = match alignment {
                                        Alignment::Right => Align::Max,
                                        Alignment::Center => Align::Center,
                                        _ => Align::Min,
                                    };
                                    ui.allocate_ui_with_layout(
                                        vec2(width, 0.),
                                        Layout::top_down(align),
                                        |ui| {
                                            ui.set_width(width);
                                            egui::Frame::NONE
                                                .inner_margin(egui::Margin::symmetric(10, 7))
                                                .show(ui, |ui| {
                                                    ui.set_width(width - 2. * PAD);
                                                    ui.set_min_height(em * 1.45);
                                                    show_cell(ui, cell, images, align, clicked);
                                                });
                                        },
                                    );
                                }
                            });
                        })
                        .response
                        .rect;
                    let painter = ui.painter();
                    if i == 0 {
                        painter.hline(frame.x_range(), frame.top(), border);
                    }
                    painter.hline(frame.x_range(), frame.bottom(), border);
                    let mut x = frame.left();
                    painter.vline(x, frame.y_range(), border);
                    for w in widths {
                        x += w;
                        painter.vline(x, frame.y_range(), border);
                    }
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::markdown::{Block, Markdown};

    #[test]
    fn narrow_table_keeps_the_count_visible_beside_wrapped_prose() {
        let doc = Markdown::parse(
            "| Check | What to verify | Passed |\n| --- | --- | ---: |\n| Build | Compile the library and the command-line tools on all platforms. | 12 |",
        );
        let [Block::Table(columns, rows)] = &doc.0[..] else {
            panic!("expected a table")
        };
        let sizes = widths(rows, columns.len(), 346., 16.);
        assert!(
            sizes.iter().sum::<f32>() < 347.,
            "unnecessary scrolling for {sizes:?}"
        );
    }
}
