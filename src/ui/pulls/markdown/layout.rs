//! Measurements live as long as one immutable file preview. Keep the first
//! pass exact so scrolling never depends on estimates of paragraph height.
mod paragraph;
use super::{Block, Cell, Document, Style};
use crate::ui::worker::{Priority, Worker};
use egui::{FontId, Rect, Ui, Vec2};
use paragraph::Paragraph;
use std::sync::{Arc, atomic::Ordering};

#[derive(PartialEq)]
struct Metrics {
    options: egui::epaint::TextOptions,
    default_font: FontId,
    scale: f32,
    body: FontId,
    mono: FontId,
    spacing: Vec2,
}

#[derive(Default)]
pub(in crate::ui::pulls) struct Layout {
    width: f32,
    generation: u64,
    definitions: Option<egui::FontDefinitions>,
    preparation: Preparation,
    metrics: Option<Metrics>,
    pub(super) blocks: Vec<Measurement>,
    pub(super) tables: std::collections::HashMap<usize, Table>,
}

impl Layout {
    /// Both merged and original tables stack measured rows without gaps.
    pub(in crate::ui::pulls) fn table_target(
        &self,
        block: usize,
        mut top: egui::Pos2,
        row: usize,
    ) -> Option<Rect> {
        for (i, size) in self.tables.get(&block)?.rows.iter().enumerate() {
            let Measurement::Fixed(extent) = size else {
                return None;
            };
            if i == row {
                return Some(Rect::from_min_size(top, *extent));
            }
            top.y += extent.y;
        }
        None
    }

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

    pub(in crate::ui::pulls) fn skip(&self, ui: &mut Ui, index: usize) -> bool {
        if let Measurement::Fixed(size) = self.blocks[index] {
            let rect = Rect::from_min_size(ui.next_widget_position(), size);
            if !ui.is_rect_visible(rect.expand(3.)) {
                ui.advance_cursor_after_rect(rect);
                return true;
            }
        }
        false
    }
    pub(in crate::ui::pulls) fn record(&mut self, index: usize, size: Vec2) {
        self.blocks[index] = Measurement::Fixed(size);
    }

    pub(in crate::ui::pulls) fn prepare(&mut self, ui: &Ui, blocks: usize) {
        let metrics = Metrics {
            options: ui.fonts(|fonts| *fonts.options()),
            default_font: egui::FontSelection::Default.resolve(ui.style()),
            scale: ui.pixels_per_point(),
            body: egui::TextStyle::Body.resolve(ui.style()),
            mono: egui::TextStyle::Monospace.resolve(ui.style()),
            spacing: ui.spacing().item_spacing,
        };
        // Compare font identities, never the bytes of a system font on the UI thread.
        let same_fonts = ui.fonts(|fonts| {
            let Some(saved) = &self.definitions else {
                return false;
            };
            let current = fonts.definitions();
            current.families == saved.families
                && current.font_data.len() == saved.font_data.len()
                && current.font_data.iter().all(|(name, data)| {
                    saved
                        .font_data
                        .get(name)
                        .is_some_and(|old| Arc::ptr_eq(old, data))
                })
        });
        let changed = !same_fonts || self.metrics.as_ref() != Some(&metrics);
        if changed {
            self.generation = self.generation.wrapping_add(1);
            self.definitions = Some(ui.fonts(|fonts| fonts.definitions().clone()));
            self.preparation = Preparation::default();
        }
        if changed || self.width.to_bits() != ui.available_width().to_bits() {
            self.width = ui.available_width();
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
    Prepared {
        extent: Vec2,
        width: f32,
        key: f32,
    },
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
    if let Measurement::Fixed(extent) | Measurement::Prepared { extent, .. } = size {
        let rect = Rect::from_min_size(ui.next_widget_position(), *extent);
        if !ui.is_rect_visible(rect) {
            // Like scope, advance by one auto ID so later widgets retain focus and selection.
            ui.advance_cursor_after_rect(rect);
            return;
        }
    }
    let response = ui.scope(draw).response;
    if matches!(size, Measurement::Unknown | Measurement::Fixed(_)) {
        *size = Measurement::Fixed(response.rect.size());
    }
}

// Each Layout belongs to one immutable preview. A font change replaces the
// receiver and cancels the old worker. Width changes keep the same generation.
#[derive(Default)]
struct Preparation {
    generation: u64,
    pending: Option<Worker<(u64, Vec<Option<Paragraph>>)>>,
    paragraphs: Vec<Option<Paragraph>>,
}

impl Layout {
    pub(in crate::ui::pulls) fn poll(&mut self) {
        let prep = &mut self.preparation;
        if let Some(Ok((generation, paragraphs))) = Worker::poll(&mut prep.pending)
            && generation == prep.generation
        {
            prep.paragraphs = paragraphs;
        }
    }

    pub(super) fn start(&mut self, ui: &Ui, doc: &Arc<Document>) {
        // Tiny previews cost less to lay out directly than to create a font store.
        if doc.0.len() < 16 || self.preparation.generation == self.generation {
            return;
        }
        let generation = self.generation;
        let style = Arc::clone(ui.style());
        let document = Arc::clone(doc);
        let scale = ui.pixels_per_point();
        let (options, definitions) =
            ui.fonts(|fonts| (*fonts.options(), fonts.definitions().clone()));
        let pending = Worker::queued(Priority::Prefetch, ui.ctx().clone(), move |cancel| {
            let mut fonts = egui::epaint::Fonts::new(options, definitions);
            // At most one glyph per byte, under 5 MiB of retained bounds
            // and masks. Limit each uncancellable shape operation as well.
            let mut remaining = 512 * 1024;
            let mut paragraphs = Vec::with_capacity(document.0.len());
            for block in &document.0 {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                paragraphs.push(prepare_block(
                    block,
                    &style,
                    &mut fonts,
                    scale,
                    &mut remaining,
                ));
            }
            (generation, paragraphs)
        })
        .ok();
        self.preparation = Preparation {
            generation,
            pending,
            paragraphs: Vec::new(),
        };
    }

    pub(super) fn line(&mut self, index: usize, ui: &Ui) -> (&mut Measurement, Option<f32>) {
        let size = &mut self.blocks[index];
        let Some(Some(paragraph)) = self.preparation.paragraphs.get(index) else {
            return (size, None);
        };
        let width = ui.available_width();
        if let Measurement::Prepared {
            width: saved, key, ..
        } = *size
            && saved.to_bits() == width.to_bits()
        {
            return (size, Some(key));
        }
        let (extent, key) = paragraph.reflow(width);
        *size = Measurement::Prepared { extent, width, key };
        (size, Some(key))
    }
}

fn prepare_block(
    block: &Block,
    style: &egui::Style,
    fonts: &mut egui::epaint::Fonts,
    scale: f32,
    remaining: &mut usize,
) -> Option<Paragraph> {
    let Block::Line(cell) = block else {
        return None;
    };
    if cell.code_block
        || cell.indent != 0
        || cell.quote.is_some()
        || cell.spans.is_empty()
        || cell.spans.iter().any(|s| {
            s.link.is_some() || !matches!(s.style, Style::Text { heading: None, .. } | Style::Code)
        })
    {
        return None;
    }
    let bytes: usize = cell.spans.iter().map(|s| s.text.len()).sum();
    if bytes > 8192 || bytes > *remaining {
        return None;
    }
    *remaining -= bytes;
    let job = super::text_job(style, super::Markup::Clean, &cell.spans, || {
        unreachable!("headings are measured in the UI")
    });
    // System fallback fonts may only be available to the native renderer.
    if job.sections.iter().any(|s| {
        !fonts.has_glyphs(
            &s.format.font_id,
            &job.text[s.byte_range.start.0..s.byte_range.end.0],
        )
    }) {
        return None;
    }
    Paragraph::prepare(fonts, scale, job)
}

#[cfg(test)]
mod tests {
    use super::super::{Images, Markdown, menu};
    use super::*;
    use egui::{Context, Pos2, RawInput, ScrollArea, Shape, vec2};
    use std::time::{Duration, Instant};

    fn paint(
        ctx: &Context,
        doc: &Markdown,
        layout: &mut Layout,
        width: f32,
        offset: f32,
        size: f32,
    ) -> (f32, Vec<(Pos2, String, usize)>) {
        let mut height = 0.;
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 340.))),
                ..Default::default()
            },
            |ui| {
                height = ScrollArea::vertical()
                    .vertical_scroll_offset(offset)
                    .show(ui, |ui| {
                        doc.show_preview(
                            ui,
                            &Images::default(),
                            size,
                            &menu::Selection::default(),
                            layout,
                        );
                    })
                    .content_size
                    .y;
            },
        );
        out.textures_delta.clear();
        let visible = out
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                Shape::Text(t) => Some((t.pos, t.galley.text().to_owned(), t.galley.rows.len())),
                _ => None,
            })
            .collect();
        (height, visible)
    }

    fn finish(layout: &mut Layout) {
        let start = Instant::now();
        while layout.preparation.pending.is_some() {
            layout.poll();
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        }
        assert!(layout.preparation.paragraphs.iter().any(Option::is_some));
    }

    #[test]
    fn scrolled_text_and_height_match_native_after_width_and_font_changes() {
        let doc = Markdown::parse(&"Try **resizing** this paragraph at different widths. It should wrap exactly like a native label.\n\n# A heading\n\n> Quote with [link](https://example.org)\n\n".repeat(16));
        let native = Context::default();
        let prepared = Context::default();
        let mut reference = Layout::default();
        let mut layout = Layout::default();
        for (scale, size) in [(1., 16.), (1.25, 16.), (1.25, 19.)] {
            native.set_pixels_per_point(scale);
            prepared.set_pixels_per_point(scale);
            paint(&prepared, &doc, &mut layout, 500., 0., size);
            paint(&native, &doc, &mut reference, 500., 0., size);
            finish(&mut layout);
            for (width, offset) in [(232.5, 450.), (410., 800.), (310., 2000.)] {
                // Leave the reference worker unpolled, forcing native measurement.
                let expected = paint(&native, &doc, &mut reference, width, offset, size);
                assert_ne!(expected.1, []);
                assert_eq!(
                    paint(&prepared, &doc, &mut layout, width, offset, size),
                    expected
                );
            }
        }
    }

    #[test]
    fn native_copy_survives_rewrapping_a_selected_paragraph() {
        use egui::{Event, OutputCommand, PointerButton};
        let expected = "Select all of this paragraph across multiple lines. Keep the complete selection when changing the width.";
        let doc = Markdown::parse(&format!(
            "{}{expected}\n\n{}",
            "Short.\n\n".repeat(20),
            "End.\n\n".repeat(20)
        ));
        let ctx = Context::default();
        let mut layout = Layout::default();
        paint(&ctx, &doc, &mut layout, 450., 0., 16.);
        finish(&mut layout);
        let mut frame = |width, events| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 360.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ScrollArea::vertical()
                        .vertical_scroll_offset(460.)
                        .show(ui, |ui| {
                            doc.show_preview(
                                ui,
                                &Images::default(),
                                16.,
                                &menu::Selection::default(),
                                &mut layout,
                            );
                        });
                },
            );
            out.textures_delta.clear();
            out
        };
        frame(320., vec![]);
        let visible = frame(320., vec![]);
        let text = visible
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(t) if t.galley.text() == expected => Some(t),
                _ => None,
            })
            .unwrap();
        let rows = &text.galley.rows;
        assert!(rows.len() > 1);
        let start = text.pos + rows[0].rect().left_center().to_vec2() + vec2(1., 0.);
        let end = text.pos + rows.last().unwrap().rect().right_center().to_vec2() - vec2(1., 0.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(320., vec![Event::PointerMoved(start), button(start, true)]);
        frame(320., vec![Event::PointerMoved(end)]);
        frame(320., vec![button(end, false)]);
        frame(620., vec![]);
        let out = frame(620., vec![Event::Copy]);
        assert!(
            out.platform_output.commands.iter().any(
                |command| matches!(command, OutputCommand::CopyText(text) if text == expected)
            ),
            "{:?}",
            out.platform_output.commands
        );
    }

    #[test]
    fn overflowing_offscreen_row_keeps_the_following_wrap_width() {
        let doc = Markdown::parse(&format!(
            "i {}W\n\n{}",
            "x".repeat(22),
            format!("{}\n\n", "a".repeat(24)).repeat(20)
        ));
        let ctx = Context::default();
        let mut layout = Layout::default();
        paint(&ctx, &doc, &mut layout, 320., 0., 16.);
        finish(&mut layout);
        let expected = paint(&ctx, &doc, &mut Layout::default(), 190., 110., 16.);
        assert_eq!(paint(&ctx, &doc, &mut layout, 190., 110., 16.), expected);
    }

    #[test]
    #[ignore = "manual timing of the production preview with and without worker results"]
    fn time_prepared_preview() {
        use std::fmt::Write as _;
        let mut source = String::new();
        for i in 0..128 {
            writeln!(source, "Review item {i}. Check the current generation before storing a result. A late reply can otherwise replace the current file when navigating between commits.\n").unwrap();
        }
        let doc = Markdown::parse(&source);
        let contexts = [Context::default(), Context::default()];
        let mut layouts = [Layout::default(), Layout::default()];
        for (ctx, layout) in contexts.iter().zip(&mut layouts) {
            paint(ctx, &doc, layout, 400., 0., 14.);
        }
        finish(&mut layouts[1]);
        let mut times = [vec![], vec![]];
        for step in 0..21 {
            let mut prior = None;
            for index in [step % 2, 1 - step % 2] {
                let start = Instant::now();
                let output = paint(
                    &contexts[index],
                    &doc,
                    &mut layouts[index],
                    410. + crate::count_f32(step) * 5.,
                    crate::count_f32(step) * 180.,
                    14.,
                );
                times[index].push(start.elapsed());
                if let Some(expected) = prior.replace(output.clone()) {
                    assert_eq!(output, expected);
                }
            }
        }
        for (name, mut values) in ["native", "prepared"].into_iter().zip(times) {
            values.sort();
            eprintln!("{name} median {:?}, p95 {:?}", values[10], values[19]);
        }
    }
}
