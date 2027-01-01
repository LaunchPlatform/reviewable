use super::*;
use crate::ui::{DiffOrigin, ReviewApp};
use std::time::{Duration, Instant};

#[test]
fn github_layout_frames() {
    exercise(DiffOrigin::GitHub);
}

#[test]
fn git_layout_frames() {
    exercise(DiffOrigin::Gitoxide);
}

#[derive(Debug, Clone, Copy)]
struct Rail {
    rect: egui::Rect,
    texture: egui::TextureId,
    lens: egui::Rect,
    alpha: u8,
}

fn change_bitmap(output: &egui::FullOutput, vp: egui::Rect) -> Option<Rail> {
    // The viewport is the topmost translucent band over the minimap.
    let lens = output.shapes.iter().rev().find_map(|s| {
        let egui::Shape::Rect(r) = &s.shape else {
            return None;
        };
        (r.rect.left() >= vp.right() && (1..255).contains(&r.fill.a())).then_some(r.rect)
    })?;
    // Pick the dominant bitmap of the change bar, ignoring the font atlas.
    output
        .shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Mesh(mesh) = &s.shape else {
                return None;
            };
            let rect = mesh.calc_bounds();
            (mesh.texture_id != egui::TextureId::default()
                && rect.left() >= vp.right()
                && rect.height() > 80.
                && mesh.vertices.first()?.color.a() > 128)
                .then_some(Rail {
                    rect,
                    texture: mesh.texture_id,
                    lens,
                    alpha: mesh.vertices.first()?.color.a(),
                })
        })
        .max_by(|a, b| a.rect.right().total_cmp(&b.rect.right()))
}

fn deletion_fixture(origin: DiffOrigin) -> SourceDocument {
    let patch = format!(
        "@@ -1,60 +1,40 @@\n{}{}{}",
        " line\n".repeat(10),
        "-removed text\n".repeat(20),
        " more text\n".repeat(30)
    );
    SourceDocument::diff(
        "sample.txt".into(),
        crate::diff::parse_unified(&patch),
        origin,
    )
}

fn exercise(origin: DiffOrigin) {
    let github = matches!(origin, DiffOrigin::GitHub);
    let ctx = egui::Context::default();
    let center = deletion_fixture(origin);
    let mut app = ReviewApp::new(None);
    let mut viewer = PatchState::default();
    let mut session = crate::ui::fixtures::file_session(
        std::path::PathBuf::new(),
        SymbolIndex::default(),
        "sample.txt",
        "",
    );
    session.center = center;
    app.session = Some(session);
    let mut frame = |time: f64, split: bool| {
        viewer.split = split;
        app.diff_mode = if split {
            DiffMode::Split
        } else {
            DiffMode::Unified
        };
        viewer.poll(&ctx);
        app.poll_minimap(&ctx);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 640.),
                )),
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                if github {
                    viewer.show(
                        ui,
                        &app.session.as_ref().unwrap().center,
                        Some(0),
                        None,
                        ("abc", "def"),
                        &|_| None,
                    );
                } else {
                    app.paint_ui(ui);
                }
            },
        );
        output.textures_delta.clear();
        let code = if github { &viewer.code } else { &app.code };
        let vp = code.viewport.unwrap();
        let bitmap = change_bitmap(&output, vp);
        (vp, bitmap, code.minimap.wait.is_some())
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    let (closed, single) = loop {
        if let (vp, Some(image), false) = frame(0., false) {
            break (vp, image);
        }
        assert!(Instant::now() < deadline, "no unified texture");
        std::thread::sleep(Duration::from_millis(2));
    };
    let span = f64::from(super::super::SPLIT_REVEAL_SECS);
    let _ = frame(1., true);
    let (mid, image, _) = frame(1. + span * 0.2, true);
    let image = image.unwrap();
    assert!((129..255).contains(&image.alpha));
    assert!((single.rect.height()..180.).contains(&image.rect.height()));
    assert!(
        (1.0..19.9).contains(&(closed.right() - mid.right())),
        "expected intermediate rail width, {closed:?} -> {mid:?}"
    );
    let open = frame(2., true).0;
    assert!((closed.right() - open.right() - 20.).abs() < 0.1);
    let _ = frame(3., false);
    let reverse = frame(3.1, false).0;
    assert_eq!(frame(3.1, true).0, reverse);
    let _ = frame(3.15, true);
    let _ = frame(3.15, false);
    for fraction in [0.96, 1., 1.1] {
        let (vp, image, waiting) = frame(3.15 + span * fraction, false);
        assert!((closed.right() - vp.right()).abs() < 0.1);
        assert!(
            (single.rect.height() - image.unwrap().rect.height()).abs() < 0.1,
            "late bitmap jump at {fraction}: {image:?} vs {single:?}"
        );
        let image = image.unwrap();
        assert_eq!(single.texture, image.texture);
        assert!((single.lens.bottom() - image.lens.bottom()).abs() < 0.1);
        assert!((single.rect.left() - image.rect.left()).abs() < 0.1);
        assert!(!waiting, "closing must not schedule a replacement bitmap");
    }
}

#[test]
fn header_switch_keeps_the_scrolled_review_row_across_a_deletion() {
    let patch = format!(
        "@@ -1,180 +1,160 @@\n{}{}{}",
        " before\n".repeat(20),
        "-removed\n".repeat(20),
        " after\n".repeat(140)
    );
    let center = SourceDocument::diff(
        "sample.txt".into(),
        crate::diff::parse_unified(&patch),
        crate::ui::DiffOrigin::GitHub,
    );
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut viewer = PatchState::default();
    let frame = |viewer: &mut PatchState, time, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900., 480.),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                viewer.show(ui, &center, Some(0), None, ("abc", "def"), &|_| None);
            },
        );
        output.textures_delta.clear();
        let icon_center = |name| {
            let (glyph, _) = crate::ui::kit::phosphor_icon(name).unwrap();
            let icon = glyph.to_string();
            output
                .shapes
                .iter()
                .find_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape
                        && t.galley.job.text == icon
                    {
                        return Some(t.pos + t.galley.rect.center().to_vec2());
                    }
                    None
                })
                .unwrap()
        };
        (icon_center("rectangle"), icon_center("columns"))
    };
    let click = |pos| {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(pos), button(true), button(false)]
    };
    let first = |viewer: &PatchState| {
        let right = u8::from(viewer.painted_mode() == DiffMode::Split);
        viewer
            .code
            .geoms
            .iter()
            .find(|g| {
                g.display_pane.index() == right
                    && g.rect.bottom() > viewer.code.viewport.unwrap().top()
            })
            .unwrap()
            .line_no
    };
    frame(&mut viewer, 0., vec![]);
    viewer.code.pending_minimap_scroll = Some(crate::ui::PendingMinimapScroll::Fraction(0.6));
    frame(&mut viewer, 0.2, vec![]);
    let (unified, split) = frame(&mut viewer, 0.4, vec![]);
    let anchor = first(&viewer);
    assert!(anchor.is_some_and(|line| line > 40));
    frame(&mut viewer, 0.5, click(split));
    assert!(viewer.split && !viewer.reveal);
    for t in [0.51, 0.65, 1.] {
        frame(&mut viewer, t, vec![]);
        assert_eq!(first(&viewer), anchor);
    }
    frame(&mut viewer, 1.1, click(unified));
    assert!(!viewer.split && !viewer.reveal);
    for t in [1.11, 1.3, 1.5, 1.7] {
        frame(&mut viewer, t, vec![]);
        assert_eq!(first(&viewer), anchor);
    }
}
