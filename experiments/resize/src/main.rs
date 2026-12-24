//! Offline experiments only. Nothing here runs in Reviewable's event loop.
#![forbid(unsafe_code)]
mod fixtures;
mod preview;
mod prose;
mod source;

use egui::{Context, RawInput, Rect, text::LayoutJob, vec2};
use preview::{Mode, Preview};
use std::time::Instant;

#[derive(Debug, PartialEq)]
struct Frame {
    height: f32,
    labels: Vec<(String, egui::Pos2, Vec<usize>, Vec<usize>)>,
}

fn frame(ctx: &Context, preview: &mut Preview<'_>, width: f32, offset: f32) -> (Frame, f64) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 540.))),
        ..Default::default()
    };
    let mut height = 0.;
    let start = Instant::now();
    let mut output = ctx.run_ui(input, |ui| {
        let area = egui::ScrollArea::vertical()
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .vertical_scroll_offset(offset)
            .animated(false)
            .show(ui, |ui| preview.show(ui));
        height = area.content_size.y;
    });
    let layout_ms = start.elapsed().as_secs_f64() * 1e3;
    // Compare the final text, position, breaks and cursor hit tests outside the timer.
    let labels = output
        .shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Text(t) = &s.shape else {
                return None;
            };
            let galley = &t.galley;
            let rows = galley.rows.iter().map(|r| r.glyphs.len()).collect();
            let hits = galley
                .rows
                .iter()
                .flat_map(|r| {
                    [0., 47., width / 2., width]
                        .map(|x| galley.cursor_from_pos(vec2(x, r.rect().center().y)).index.0)
                })
                .collect();
            Some((galley.text().to_owned(), t.pos, rows, hits))
        })
        .collect();
    output.textures_delta.clear();
    (Frame { height, labels }, layout_ms)
}

fn compare(jobs: &[LayoutJob], widths: &[f32], offset: f32) {
    println!("Preview, {} paragraphs", jobs.len());
    let start = Instant::now();
    let prepared = preview::prepare(jobs, 1.);
    let prep_ms = start.elapsed().as_secs_f64() * 1e3;
    let bytes: usize = prepared.iter().map(prose::Prepared::bytes).sum();
    println!("  prepare {prep_ms:.2} ms, {bytes} bytes of measurements");
    // Separate font caches, rotating who runs first on each frame.
    let modes = [Mode::Current, Mode::Prepared, Mode::Reuse];
    let mut trials = modes.map(|mode| {
        let ctx = Context::default();
        let mut preview = Preview::new(jobs, &prepared, mode);
        let (_, cold) = frame(&ctx, &mut preview, widths[0], offset);
        (ctx, preview, cold, Vec::new())
    });
    for (i, &width) in widths.iter().enumerate() {
        let mut results = [None, None, None];
        for j in 0..3 {
            let id = (i + j) % 3;
            let (ctx, preview, _, times) = &mut trials[id];
            let (rendered, elapsed) = frame(ctx, preview, width, offset);
            results[id] = Some(rendered);
            if i > 0 {
                times.push(elapsed);
            }
        }
        assert!(!results[0].as_ref().unwrap().labels.is_empty());
        for j in 1..3 {
            assert_eq!(
                results[0], results[j],
                "{:?} frame {i}, width {width}",
                modes[j]
            );
        }
    }
    for (mode, (ctx, mut preview, cold, mut times)) in modes.into_iter().zip(trials) {
        let mut fixed = Vec::new();
        for _ in 0..20 {
            fixed.push(frame(&ctx, &mut preview, *widths.last().unwrap(), offset).1);
        }
        times.sort_by(f64::total_cmp);
        fixed.sort_by(f64::total_cmp);
        let median = times[times.len() / 2];
        let p95 = times[(times.len() * 95).div_ceil(100) - 1];
        println!(
            "  {mode:?} first {cold:.3} ms, resize median {median:.3} ms, p95 {p95:.3} ms, steady {:.3} ms",
            fixed[10]
        );
    }
}

fn main() {
    let widths: Vec<_> = (0..=41).map(|i| 380. + i as f32 * 3.).collect();
    for n in [12, 128, 1000] {
        compare(
            &fixtures::jobs(n),
            &widths,
            if n == 12 { 0. } else { 2048. },
        );
    }
    // A single huge label intersects the viewport at every width. This
    // isolates the limit of paragraph-level virtualization.
    let mut long = fixtures::jobs(2).pop().unwrap();
    let text = long.text.repeat(100);
    let format = long.sections[0].format.clone();
    long = LayoutJob::default();
    long.append(&text, 0., format);
    compare(&[long], &widths, 2048.);
    source::run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_break_matches_egui_at_fractional_scales() {
        let mut jobs = fixtures::edge_cases();
        jobs.extend(fixtures::jobs(10));
        let mut fonts =
            egui::epaint::Fonts::new(Default::default(), egui::FontDefinitions::default());
        for scale in [1., 1.25, 1.5, 2.] {
            let prepared = preview::prepare(&jobs, scale);
            for (job, p) in jobs.iter().zip(prepared) {
                for width in (1..=800).step_by(7).map(|x| x as f32 + 0.5) {
                    let mut input = job.clone();
                    input.wrap.max_width = width;
                    let galley = fonts.with_pixels_per_point(scale).layout_job(input);
                    let mut ends = Vec::new();
                    p.breaks(width, &mut ends);
                    let mut total = 0;
                    let expected: Vec<_> = galley
                        .rows
                        .iter()
                        .map(|row| {
                            total += row.glyphs.len();
                            total
                        })
                        .collect();
                    assert_eq!(ends, expected, "scale {scale} width {width} {:?}", job.text);
                }
            }
        }
    }

    #[test]
    fn resize_and_scroll_keep_label_positions_breaks_and_hit_tests() {
        let jobs = fixtures::jobs(100);
        for scale in [1., 1.25, 1.5, 2.] {
            let prepared = preview::prepare(&jobs, scale);
            let mut views = [Mode::Current, Mode::Prepared, Mode::Reuse].map(|mode| {
                let ctx = Context::default();
                ctx.set_pixels_per_point(scale);
                (ctx, Preview::new(&jobs, &prepared, mode))
            });
            for (width, offset) in [
                (570., 0.),
                (322.5, 421.),
                (322.5, 2048.),
                (219., 1800.),
                (402., 110.),
                (602., 0.),
                (217., 1500.),
            ] {
                let mut frames = views
                    .iter_mut()
                    .map(|(ctx, view)| frame(ctx, view, width, offset).0);
                let expected = frames.next().unwrap();
                assert!(!expected.labels.is_empty());
                for f in frames {
                    assert_eq!(expected, f, "scale {scale}, width {width}");
                }
            }
        }
    }
}

#[test]
fn select_and_copy_a_visible_label_after_resizing_with_hidden_predecessors() {
    use egui::{Event, OutputCommand, PointerButton, Pos2, Shape};
    let jobs = fixtures::jobs(100);
    let prepared = preview::prepare(&jobs, 1.);
    for mode in [Mode::Current, Mode::Prepared, Mode::Reuse] {
        let ctx = Context::default();
        let mut view = Preview::new(&jobs, &prepared, mode);
        let mut paint = |width, events| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 420.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::ScrollArea::vertical()
                        .vertical_scroll_offset(1000.)
                        .show(ui, |ui| view.show(ui));
                },
            );
            out.textures_delta.clear();
            out
        };
        paint(640., vec![]);
        paint(412., vec![]);
        let visible = paint(412., vec![]);
        let (rect, expected) = visible
            .shapes
            .iter()
            .find_map(|s| {
                if let Shape::Text(t) = &s.shape
                    && t.galley.text().starts_with("Why does")
                {
                    let rect = t.galley.rect.translate(t.pos.to_vec2());
                    if s.clip_rect.contains_rect(rect) {
                        return Some((rect, t.galley.text().to_owned()));
                    }
                }
                None
            })
            .expect("visible question");
        let start = rect.left_center() + vec2(1., 0.);
        let end = rect.right_center() - vec2(1., 0.);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        paint(412., vec![Event::PointerMoved(start), button(start, true)]);
        paint(412., vec![Event::PointerMoved(end)]);
        paint(412., vec![button(end, false)]);
        paint(397., vec![]);
        let out = paint(397., vec![Event::Copy]);
        assert!(
            out.platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, OutputCommand::CopyText(t) if *t==expected)),
            "{mode:?} expected {expected} got {:?}",
            out.platform_output.commands
        );
    }
}
