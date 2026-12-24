//! Exercise the real Markdown preview and its real offscreen cache. This
//! fixture contains one plain label per block, with an identical text style.
#[path = "src/prose.rs"]
mod prose;

use super::{Images, Layout, Markdown, layout::Measurement, menu};
use egui::{Context, Galley, Pos2, RawInput, Rect, ScrollArea, Shape, vec2};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn cached_layouts(fonts: &egui::epaint::FontsView<'_>) -> usize {
    fonts.num_galleys_in_cache()
}

struct Paint {
    height: f32,
    visible: Vec<(Pos2, Arc<Galley>)>,
    elapsed: Duration,
}

fn paint(
    doc: &Markdown,
    ctx: &Context,
    width: f32,
    offset: f32,
    prepared: &[prose::Prepared],
) -> Paint {
    let mut height = 0.;
    let mut cache = Layout::default();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 440.))),
        ..Default::default()
    };
    let start = Instant::now();
    let mut out = ctx.run_ui(input, |ui| {
        height = ScrollArea::vertical()
            .vertical_scroll_offset(offset)
            .show(ui, |ui| {
                if !prepared.is_empty() {
                    // Match show_preview's 14-point body. An unchanged monospace
                    // style must survive that call for the injected sizes to stick.
                    ui.style_mut()
                        .text_styles
                        .get_mut(&egui::TextStyle::Body)
                        .unwrap()
                        .size = 14.;
                    ui.style_mut()
                        .text_styles
                        .get_mut(&egui::TextStyle::Monospace)
                        .unwrap()
                        .size = 14.;
                    cache.prepare(ui, prepared.len());
                    let mut ends = Vec::new();
                    for (block, paragraph) in cache.blocks.iter_mut().zip(prepared) {
                        paragraph.breaks(ui.available_width(), &mut ends);
                        // 14 * 1.45 rounded to a whole pixel at 1x.
                        *block = Measurement::Fixed(vec2(
                            ui.available_width(),
                            crate::count_f32(ends.len()) * 20.,
                        ));
                    }
                }
                doc.show_preview(
                    ui,
                    &Images::default(),
                    14.,
                    &menu::Selection::default(),
                    &mut cache,
                );
            })
            .content_size
            .y;
    });
    let elapsed = start.elapsed();
    if !prepared.is_empty() {
        assert!(
            ctx.fonts(cached_layouts) < prepared.len(),
            "offscreen blocks were laid out again"
        );
    }
    out.textures_delta.clear();
    let visible = out
        .shapes
        .into_iter()
        .filter_map(|shape| match shape.shape {
            Shape::Text(t) => Some((t.pos, t.galley)),
            _ => None,
        })
        .collect();
    Paint {
        height,
        visible,
        elapsed,
    }
}

#[test]
#[ignore = "manual comparison of the production Markdown widget at changing widths"]
fn compare_preview_resize() {
    use std::fmt::Write as _;
    let mut text = String::new();
    for i in 0..128 {
        writeln!(text, "Review item {i}. Check the current generation before storing a result. A late reply can otherwise replace the current file when navigating between commits.\n").unwrap();
    }
    let doc = Markdown::parse(&text);
    let baseline = Context::default();
    let candidate = Context::default();
    let first = paint(&doc, &baseline, 400., 0., &[]);
    let template = &first.visible[0].1.job;
    assert_eq!(template.sections.len(), 1);
    let mut fonts = egui::epaint::Fonts::new(
        egui::epaint::TextOptions::default(),
        egui::FontDefinitions::default(),
    );
    let prepared: Vec<_> = text
        .split("\n\n")
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut job = egui::text::LayoutJob::default();
            job.append(p, 0., template.sections[0].format.clone());
            job.wrap.max_width = f32::INFINITY;
            job.round_output_to_gui = false;
            prose::Prepared::new(&fonts.layout_uncached(1., Arc::new(job)), template)
        })
        .collect();
    let bytes: usize = prepared.iter().map(prose::Prepared::bytes).sum();
    paint(&doc, &candidate, 400., 0., &prepared);
    let mut old = Vec::new();
    let mut new = Vec::new();
    for i in 1..=21_u16 {
        let width = 400. + f32::from(i) * 5.;
        let offset = f32::from(i) * 205.;
        let a = paint(&doc, &baseline, width, offset, &[]);
        let b = paint(&doc, &candidate, width, offset, &prepared);
        assert!((a.height - b.height).abs() < 0.01);
        assert_eq!(a.visible.len(), b.visible.len());
        assert_ne!(a.visible.len(), 0);
        for ((p, left), (q, right)) in a.visible.iter().zip(&b.visible) {
            assert_eq!(p, q);
            assert_eq!(left.text(), right.text());
            assert_eq!(left.rows.len(), right.rows.len());
        }
        old.push(a.elapsed);
        new.push(b.elapsed);
    }
    old.sort_unstable();
    new.sort_unstable();
    eprintln!(
        "128 paragraphs, {bytes} bytes. Median {:?} -> {:?}",
        old[10], new[10]
    );
}
