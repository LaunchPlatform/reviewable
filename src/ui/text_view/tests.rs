use super::hover::bridge_rect;
use super::hover::hover_region;
use super::selection::range_text;
use crate::ui::TextLoc;

#[test]
fn hover_region_covers_gap_between_symbol_and_toolbar() {
    let symbol = egui::Rect::from_min_max(egui::pos2(40.0, 80.0), egui::pos2(90.0, 96.0));
    let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
    // Mid-gap, and under the wide toolbar but not above the narrow token.
    // Farther than HOVER_PAD from either rect, so a pad around one rect is not enough.
    let gap = egui::pos2(50.0, 72.0);
    let wide_gap = egui::pos2(180.0, 72.0);
    assert!(!symbol.contains(gap));
    assert!(!toolbar.contains(gap));
    assert!(!symbol.expand(super::HOVER_PAD).contains(gap));
    assert!(!toolbar.expand(super::HOVER_PAD).contains(gap));
    assert!(!symbol.expand(super::HOVER_PAD).contains(wide_gap));
    assert!(!toolbar.expand(super::HOVER_PAD).contains(wide_gap));
    assert!(bridge_rect(symbol, toolbar).contains(gap));
    assert!(bridge_rect(symbol, toolbar).contains(wide_gap));
    let region = hover_region(symbol, toolbar);
    assert!(region.contains(gap));
    assert!(region.contains(wide_gap));
    assert!(region.contains(symbol.center()));
    assert!(region.contains(toolbar.center()));
    assert!(!region.contains(egui::pos2(400.0, 72.0)));

    let below = egui::Rect::from_min_max(egui::pos2(40.0, 120.0), egui::pos2(220.0, 144.0));
    let gap_below = egui::pos2(60.0, 108.0);
    assert!(!symbol.contains(gap_below));
    assert!(!below.contains(gap_below));
    assert!(hover_region(symbol, below).contains(gap_below));
}
#[derive(Clone, Copy)]
enum Bar {
    Open,
    Closed,
}

fn value_hit(
    name: &str,
    file: &str,
    line: u32,
    end: usize,
    token: egui::Rect,
    bar: Bar,
) -> super::hover::HoverHit {
    let open = matches!(bar, Bar::Open);
    super::hover::HoverHit {
        name: name.to_owned(),
        file: file.to_owned(),
        line: Some(line),
        start: 0,
        end,
        side: 0,
        token,
        offer: crate::ui::hover_toolbar::ToolbarOffer {
            calls: open,
            ..Default::default()
        },
        column: None,
        role: crate::symbols::NameRole::Value,
        inspection_source: None,
    }
}

#[test]
fn pointer_path_across_the_gap_keeps_the_toolbar() {
    let symbol = egui::Rect::from_min_max(egui::pos2(40.0, 80.0), egui::pos2(90.0, 96.0));
    let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
    let gap = egui::pos2(50.0, 72.0);
    let wide_gap = egui::pos2(180.0, 72.0);
    let outside = egui::pos2(400.0, 72.0);
    assert!(!symbol.expand(super::HOVER_PAD).contains(gap));
    assert!(!toolbar.expand(super::HOVER_PAD).contains(gap));
    assert!(!symbol.expand(super::HOVER_PAD).contains(wide_gap));
    assert!(!toolbar.expand(super::HOVER_PAD).contains(wide_gap));
    assert!(!super::hover::hover_region(symbol, toolbar).contains(outside));
    let greet = value_hit("greet", "src/near.rs", 3, 5, symbol, Bar::Open);
    let under = value_hit(
        "message",
        "src/near.rs",
        2,
        7,
        egui::Rect::from_min_max(egui::pos2(40.0, 64.0), egui::pos2(100.0, 78.0)),
        Bar::Closed,
    );
    let mut other_fn = under.clone();
    other_fn.name = "other_fn".to_owned();
    other_fn.offer.calls = true;
    let mut hover = None;
    let path = [
        (symbol.center(), Some(greet)),
        (gap, None),
        (gap, Some(under.clone())),
        (wide_gap, Some(other_fn)),
        (toolbar.center(), Some(under)),
    ];
    for (pos, hit) in path {
        hover = step_hover(hover, pos, hit, toolbar);
        assert_eq!(
            hover.as_ref().map(|hover| hover.name.as_str()),
            Some("greet")
        );
        assert!(super::hover::hover_region(symbol, toolbar).contains(pos));
    }
    hover = step_hover(hover, outside, None, toolbar);
    assert!(hover.is_none());
    let far = egui::Rect::from_min_max(egui::pos2(390.0, 64.0), egui::pos2(450.0, 80.0));
    let far_bar = egui::Rect::from_min_max(egui::pos2(390.0, 20.0), egui::pos2(560.0, 44.0));
    assert!(!super::hover::hover_region(symbol, toolbar).contains(far.center()));
    let opened = Some(crate::ui::Hover {
        since: None,
        name: "greet".to_owned(),
        file: "src/near.rs".to_owned(),
        line: Some(3),
        start: 0,
        end: 5,
        side: 0,
        token: symbol,
        bar: Some(toolbar),
        offer: crate::ui::hover_toolbar::ToolbarOffer {
            calls: true,
            ..Default::default()
        },
        column: None,
        role: crate::symbols::NameRole::Value,
        inspection_source: None,
    });
    let switched = step_hover(
        opened,
        far.center(),
        Some(value_hit("other_fn", "src/far.rs", 9, 8, far, Bar::Open)),
        far_bar,
    );
    assert_eq!(
        switched.as_ref().map(|hover| hover.name.as_str()),
        Some("other_fn")
    );
    assert!(step_hover(switched, egui::pos2(20.0, 200.0), None, far_bar).is_none());
}
fn step_hover(
    hover: Option<crate::ui::Hover>,
    pos: egui::Pos2,
    hit: Option<super::hover::HoverHit>,
    toolbar: egui::Rect,
) -> Option<crate::ui::Hover> {
    let settled = super::hover::settle_hover(
        hover,
        Some(pos),
        hit,
        super::hover::DragState::Idle,
        super::hover::ScrollActivity::Steady,
    );
    super::hover::finish_hover(
        settled,
        Some(pos),
        Some(toolbar),
        super::hover::ScrollActivity::Steady,
    )
}
#[test]
fn a_scroll_frame_keeps_the_toolbar_until_the_pane_settles() {
    let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
    let moved = egui::Rect::from_min_max(egui::pos2(40.0, 140.0), egui::pos2(90.0, 156.0));
    let outside = egui::pos2(50.0, 200.0);
    assert!(!super::hover::hover_region(moved, toolbar).contains(outside));
    let open = Some(crate::ui::Hover {
        since: None,
        name: "greet".to_owned(),
        file: "src/near.rs".to_owned(),
        line: Some(3),
        start: 4,
        end: 9,
        side: 1,
        token: moved,
        bar: Some(toolbar),
        offer: crate::ui::hover_toolbar::ToolbarOffer {
            calls: true,
            ..Default::default()
        },
        column: None,
        role: crate::symbols::NameRole::Value,
        inspection_source: None,
    });
    let kept = super::hover::finish_hover(
        super::hover::settle_hover(
            open,
            Some(outside),
            None,
            super::hover::DragState::Idle,
            super::hover::ScrollActivity::Scrolled,
        ),
        Some(outside),
        Some(toolbar),
        super::hover::ScrollActivity::Scrolled,
    );
    let kept = kept.expect("scroll keeps the symbol");
    assert_eq!(kept.name, "greet");
    assert_eq!(kept.start, 4);
    assert_eq!(kept.side, 1);
    assert!(
        super::hover::finish_hover(
            super::hover::settle_hover(
                Some(kept),
                Some(outside),
                None,
                super::hover::DragState::Idle,
                super::hover::ScrollActivity::Steady,
            ),
            Some(outside),
            Some(toolbar),
            super::hover::ScrollActivity::Steady,
        )
        .is_none()
    );
}
#[test]
fn definition_name_byte_is_underlined_and_an_ambiguous_call_is_not() {
    let dir = crate::test_support::TempDir::new("ui-def");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let signature = "    fn ui(&mut self, ui: i32) {";
    let app = format!(
        "\
struct App;
impl App {{
{signature}
        let _ = ui;
    }}
}}
"
    );
    std::fs::write(dir.join("src/app.rs"), &app).unwrap();
    std::fs::write(
        dir.join("src/gallery.rs"),
        "fn ui(ui: i32) { let _ = ui; }\n",
    )
    .unwrap();
    let java = "\
class Box {
    void put(int x) {}
    void put(String x) {}
    void run() { put(1); }
}
";
    std::fs::write(dir.join("Box.java"), java).unwrap();
    let index = crate::symbols::index_repo(&dir);
    let name_col = u32::try_from(signature.find("ui").unwrap()).unwrap();
    let line_no = u32::try_from(
        app[..app.find(signature).unwrap()]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count(),
    )
    .unwrap()
        + 1;
    assert_eq!(
        underline_names(
            signature,
            &[],
            &index,
            "src/app.rs",
            line_no,
            Some("ui"),
            Some(name_col),
        ),
        vec!["ui".to_owned()]
    );
    let call = "    void run() { put(1); }";
    let call_line = u32::try_from(
        java[..java.find(call).unwrap()]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count(),
    )
    .unwrap()
        + 1;
    let call_col = u32::try_from(call.find("put").unwrap()).unwrap();
    assert_eq!(
        underline_names(
            call,
            &[],
            &index,
            "Box.java",
            call_line,
            Some("put"),
            Some(call_col),
        ),
        Vec::<String>::new()
    );
}

#[test]
fn rust_identifiers_named_like_foreign_keywords_keep_their_jump_targets() {
    let path = "lib.rs";
    let line = "    from + new + default + class";
    let source =
        format!("fn f(from: i32, new: i32, default: i32, class: i32) -> i32 {{\n{line}\n}}");
    let dir = crate::test_support::TempDir::with_files("keywords", &[(path, &source)]);
    let index = crate::symbols::index_repo(&dir);
    for name in ["from", "new", "default", "class"] {
        let start = line.find(name).unwrap();
        for byte in [None, Some(u32::try_from(start).unwrap())] {
            assert_eq!(
                underline_names(line, &[], &index, path, 2, Some(name), byte),
                [name],
            );
        }
        assert_eq!(
            crate::analysis::interaction::name_span(line, name),
            Some((start, start + name.len()))
        );
    }
}

#[test]
fn modifier_underline_is_only_the_hovered_symbol() {
    let dir = crate::test_support::TempDir::new("ui");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/far.rs"), "fn message() {}\n").unwrap();
    std::fs::write(
        dir.join("src/near.rs"),
        "\
fn greet() {
    let message = 1;
    let _ = message + greet();
}
",
    )
    .unwrap();
    let index = crate::symbols::index_repo(&dir);
    let line = "    let _ = message + greet();";
    let names =
        |hovered: Option<&str>| underline_names(line, &[], &index, "src/near.rs", 3, hovered, None);
    assert_eq!(names(Some("message")), vec!["message".to_owned()]);
    assert_eq!(names(Some("greet")), vec!["greet".to_owned()]);
    assert_eq!(names(None), Vec::<String>::new());
    assert_eq!(names(Some("let")), Vec::<String>::new());
    assert_eq!(names(Some("plain")), Vec::<String>::new());
}
#[test]
fn double_click_inside_show_cursor_selects_that_word_only() {
    let text = "self.show_cursor(";
    let inside = text.find("show_cursor").unwrap() + 2;
    let selection =
        super::selection::word_selection(text, inside, 0, crate::ui::CodePane::Single).unwrap();
    assert!(!selection.dragging);
    assert_eq!(
        super::selection::range_text(&[text], selection.anchor, selection.head),
        "show_cursor"
    );
    let self_word =
        super::selection::word_selection(text, 1, 0, crate::ui::CodePane::Single).unwrap();
    assert_eq!(
        super::selection::range_text(&[text], self_word.anchor, self_word.head),
        "self"
    );
    assert!(
        super::selection::word_selection(
            text,
            text.find('.').unwrap(),
            0,
            crate::ui::CodePane::Single
        )
        .is_none()
    );
    assert!(
        super::selection::word_selection(
            text,
            text.find('(').unwrap(),
            0,
            crate::ui::CodePane::Single
        )
        .is_none()
    );
    let unicode = "名前_2";
    let wide =
        super::selection::word_selection(unicode, 1, 0, crate::ui::CodePane::Single).unwrap();
    assert_eq!(
        super::selection::range_text(&[unicode], wide.anchor, wide.head),
        "名前_2"
    );
    assert!(!super::pointer::pointer_wants_jump(
        super::pointer::JumpModifier::Active,
        super::pointer::ClickKind::Double,
    ));
    assert!(super::pointer::pointer_wants_jump(
        super::pointer::JumpModifier::Active,
        super::pointer::ClickKind::Single,
    ));
    assert!(!super::pointer::pointer_wants_jump(
        super::pointer::JumpModifier::None,
        super::pointer::ClickKind::Double,
    ));
}
#[test]
fn a_scroll_moves_the_hover_with_the_text_or_hides_it() {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 600.0),
        )),
        ..Default::default()
    };
    let mut galley = None;
    let output = ctx.run_ui(input, |ui| {
        galley = Some(ui.painter().layout(
            "place_label(note)".to_owned(),
            egui::FontId::monospace(13.0),
            egui::Color32::WHITE,
            400.0,
        ));
    });
    output.drop_without_applying_deltas();
    let galley = galley.expect("galley");
    let end = "place_label".chars().count();
    let anchor = super::hover::HoverAnchor {
        line: 134,
        side: 0,
        start: 0,
        end,
    };
    let viewport = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(900.0, 500.0));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
    let origin = egui::pos2(90.0, 220.0);
    let delta = egui::vec2(0.0, -64.0);
    let before_row = hover_geom(origin, 134, 0, std::sync::Arc::clone(&galley));
    let after_row = hover_geom(origin + delta, 134, 0, std::sync::Arc::clone(&galley));
    let other_line = hover_geom(
        egui::pos2(90.0, 300.0),
        200,
        0,
        std::sync::Arc::clone(&galley),
    );
    let cached = super::hover::relocated_token(anchor, &[before_row], viewport).expect("on screen");
    let drawn = super::hover::relocated_token(anchor, &[other_line, after_row], viewport)
        .expect("still on screen");
    assert_ne!(drawn, cached);
    assert!((drawn.left() - cached.left() - delta.x).abs() < 0.5);
    assert!((drawn.top() - cached.top() - delta.y).abs() < 0.5);
    let under_before = super::hover::anchored_underline(cached);
    let under_after = super::hover::anchored_underline(drawn);
    assert!((under_after[0].x - under_before[0].x - delta.x).abs() < 0.5);
    assert!((under_after[0].y - under_before[0].y - delta.y).abs() < 0.5);
    let (bar_before, _) = crate::ui::hover_toolbar::toolbar_anchor(cached, screen, 30.);
    let (bar_after, _) = crate::ui::hover_toolbar::toolbar_anchor(drawn, screen, 30.);
    assert!((bar_after.x - bar_before.x - delta.x).abs() < 0.5);
    assert!((bar_after.y - bar_before.y - delta.y).abs() < 0.5);
    let above = hover_geom(
        egui::pos2(90.0, 8.0),
        134,
        0,
        std::sync::Arc::clone(&galley),
    );
    assert!(super::hover::relocated_token(anchor, &[above], viewport).is_none());
    let below = hover_geom(
        egui::pos2(90.0, 700.0),
        134,
        0,
        std::sync::Arc::clone(&galley),
    );
    assert!(super::hover::relocated_token(anchor, &[below], viewport).is_none());
    let other_side = hover_geom(origin, 134, 1, galley);
    assert!(super::hover::relocated_token(anchor, &[other_side], viewport).is_none());
}

fn hover_geom(
    origin: egui::Pos2,
    line: u32,
    side: u8,
    galley: std::sync::Arc<egui::Galley>,
) -> crate::ui::RowGeom {
    crate::ui::RowGeom {
        text_left: origin.x,
        id: egui::Id::NULL,
        row: 0,
        display_pane: crate::ui::CodePane::split(side),
        origin,
        rect: egui::Rect::from_min_size(
            egui::pos2(0.0, origin.y - 1.0),
            egui::vec2(900.0, super::ROW_H),
        ),
        galley,
        line_no: Some(line),
    }
}

#[test]
fn wheel_over_the_toolbar_keeps_the_bar_under_the_pointer() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
    let token = egui::Rect::from_min_max(egui::pos2(100.0, 200.0), egui::pos2(180.0, 218.0));
    let moved = token.translate(egui::vec2(0.0, -80.0));
    let bar = egui::Rect::from_min_max(egui::pos2(100.0, 160.0), egui::pos2(280.0, 188.0));
    let (pos, pivot) = crate::ui::hover_toolbar::toolbar_pose(
        moved,
        screen,
        Some(bar),
        Some(bar.center()),
        bar.height(),
        egui::Align2::LEFT_TOP,
    );
    assert_eq!(pos, bar.left_top());
    assert_eq!(pivot, egui::Align2::LEFT_TOP);
    let (follow, _) = crate::ui::hover_toolbar::toolbar_pose(
        moved,
        screen,
        Some(bar),
        Some(moved.center()),
        bar.height(),
        egui::Align2::LEFT_TOP,
    );
    let (anchored, _) = crate::ui::hover_toolbar::toolbar_anchor(moved, screen, 30.);
    assert_eq!(follow, anchored);
}

#[test]
fn toolbar_underline_stays_on_the_anchored_symbol() {
    let token = egui::Rect::from_min_max(egui::pos2(100.0, 80.0), egui::pos2(180.0, 98.0));
    let bar = egui::Rect::from_min_max(egui::pos2(100.0, 40.0), egui::pos2(280.0, 64.0));
    let gap = egui::pos2(140.0, 72.0);
    assert!(super::hover::hover_region(token, bar).contains(gap));
    assert!(super::hover::hover_region(token, bar).contains(bar.center()));
    assert_eq!(
        super::hover::toolbar_underline_name(Some("show_cursor"), super::hover::ToolbarState::Open)
            .as_deref(),
        Some("show_cursor")
    );
    assert!(
        super::hover::toolbar_underline_name(
            Some("show_cursor"),
            super::hover::ToolbarState::Closed,
        )
        .is_none()
    );
    let segment = super::hover::anchored_underline(token);
    assert!((segment[0].x - token.left()).abs() < 0.1);
    assert!((segment[1].x - token.right()).abs() < 0.1);
    assert!((segment[0].y - segment[1].y).abs() < 0.1);
    assert!(segment[0].y > token.center().y && segment[0].y <= token.bottom());
}
#[test]
fn divider_ratio_changes_when_dragged() {
    let next = super::dragged_before_pane_width_share(100.0, 400.0, 400.0);
    assert!((next - 0.75).abs() < 0.001);
    // Dragging past either edge leaves the same minimum space for each pane.
    let left = super::dragged_before_pane_width_share(100.0, 400.0, 0.0);
    let right = super::dragged_before_pane_width_share(100.0, 400.0, 10_000.0);
    assert!(left > 0.0 && right < 1.0 && right > next);
    assert!((left - (1.0 - right)).abs() < 0.001);
}
#[test]
fn copy_text_matches_the_source_range() {
    let lines = [
        "fn compare(left: &str, right: &str) {",
        "    reload_compare();",
        "}",
    ];
    let anchor = TextLoc { row: 1, col: 4 };
    let head = TextLoc { row: 1, col: 18 };
    assert_eq!(range_text(&lines, anchor, head), "reload_compare");
    assert_eq!(
        range_text(
            &lines,
            TextLoc { row: 0, col: 3 },
            TextLoc { row: 1, col: 4 }
        ),
        "compare(left: &str, right: &str) {\n    "
    );
    assert_eq!(range_text(&lines, anchor, anchor), "");
}
#[test]
fn drag_maps_to_source_range() {
    let lines = ["fn greet() {", "    hello()", "}"];
    let press = TextLoc { row: 0, col: 3 };
    let release = TextLoc { row: 1, col: 9 };
    assert_eq!(range_text(&lines, press, release), "greet() {\n    hello");
    assert_eq!(range_text(&lines, release, press), "greet() {\n    hello");
    assert_eq!(range_text(&lines, press, press), "");
    let one = ["let message = greet(\"ada\");"];
    assert_eq!(
        range_text(
            &one,
            TextLoc { row: 0, col: 14 },
            TextLoc { row: 0, col: 19 }
        ),
        "greet"
    );
}
#[test]
fn deletion_press_hits_the_mark_then_the_frame_then_outside() {
    let marks = [crate::ui::DeletionGeom {
        gutter_left: 42.0,
        id: egui::Id::NULL,
        index: 0,
        rect: egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(40.0, 38.0)),
    }];
    let popup = egui::Rect::from_min_max(egui::pos2(10.0, 40.0), egui::pos2(200.0, 120.0));
    assert_eq!(
        super::deletions::deletion_target(&marks, Some(popup), Some(0), egui::pos2(12.0, 22.0)),
        Some(crate::diff::DeletionClick::Mark(0))
    );
    assert_eq!(
        super::deletions::deletion_target(&marks, Some(popup), Some(0), egui::pos2(20.0, 50.0)),
        Some(crate::diff::DeletionClick::InsideFrame)
    );
    assert_eq!(
        super::deletions::deletion_target(&marks, Some(popup), Some(0), egui::pos2(300.0, 50.0)),
        Some(crate::diff::DeletionClick::Outside)
    );
    assert_eq!(
        super::deletions::deletion_target(&marks, Some(popup), None, egui::pos2(300.0, 50.0)),
        None
    );
    let mut open = Some(0);
    crate::diff::deletion_click(&mut open, crate::diff::DeletionClick::Outside);
    assert_eq!(open, None);
}

#[test]
fn hunk_reveal_scrolls_to_the_mapped_row() {
    let diff = "\
@@ -1,1 +1,1 @@
 alpha
@@ -40,1 +40,1 @@ later
 beta
@@ -80,1 +80,1 @@ end
 gamma
";
    let parsed = crate::diff::parse_unified(diff);
    let mut marks = crate::diff::hunk_marks(&parsed.lines);
    let oid = "0123456789abcdef0123456789abcdef01234567";
    for mark in &mut marks {
        mark.address = reviewable_model::line_address(Some(oid), "src/a.rs", mark.anchor_line);
    }
    let unified = crate::diff::unified_model(&parsed.lines);
    let rows = unified.rows.len();
    let mut current = 0;
    let mut landed = Vec::new();
    while landed.len() < marks.len() {
        let Some(mark) = crate::diff::next_hunk(&marks, current) else {
            break;
        };
        let address = reviewable_model::address::parse(&mark.address).unwrap();
        assert_eq!(address.line(), Some(mark.anchor_line));
        assert!(mark.address.starts_with("reviewable://commit/"));
        let cmd = crate::ui::app::events::hunk_reveal(
            &parsed,
            mark,
            None,
            crate::ui::nav::ZenDiffView::Unified,
            Some(&unified),
        );
        let crate::ui::Cmd::RevealHunk { line, row, nav, .. } = cmd else {
            panic!("hunk buttons reveal a viewport row");
        };
        assert_eq!(line, mark.anchor_line);
        assert_eq!(nav, unified.rows[mark.unified_row].new_no);
        let index = super::document::scrolled_row(row, rows).unwrap();
        assert_eq!(index, mark.unified_row);
        assert_eq!(
            row,
            crate::diff::hunk_scroll_row(mark, crate::diff::DiffLayout::Unified)
        );
        landed.push(index);
        current = mark.anchor_line;
    }
    assert_eq!(landed, vec![0, 2, 4]);
    let beta = marks.iter().find(|mark| mark.anchor_line == 40).unwrap();
    assert_ne!(
        super::document::scrolled_row(beta.anchor_line, rows),
        Some(beta.unified_row)
    );

    let split = crate::ui::app::events::hunk_reveal(
        &parsed,
        &marks[1],
        Some(1),
        crate::ui::nav::ZenDiffView::SplitAfter,
        None,
    );
    let crate::ui::Cmd::RevealHunk { row, nav, side, .. } = split else {
        panic!("split reveal");
    };
    assert_eq!(nav, Some(marks[1].anchor_line));
    assert_eq!(side, Some(1));
    assert_eq!(
        super::document::scrolled_row(row, parsed.rows.len()),
        Some(marks[1].split_row)
    );
    assert_ne!(marks[1].split_row, crate::idx(marks[1].anchor_line) - 1);
}

#[test]
fn next_on_a_full_file_diff_leaves_the_first_hunk() {
    let diff = "\
@@ -1,12 +1,16 @@
 kept comment
+// address, so two bindings that share a display name stay distinct.
 still a comment
 use std::collections::HashMap;
+use reviewable_model::Address;
+use reviewable_model::Focus;
 use std::path::Path;
 pub const MAX_SYMBOLS_PER_FILE: usize = 2_000;
+pub const MAX_BODY_CHECKS: usize = 100;
 pub const MAX_BODY: usize = 8_000;
";
    let parsed = crate::diff::parse_unified(diff);
    let marks = crate::diff::hunk_marks(&parsed.lines);
    assert_eq!(marks.len(), 3);
    let unified = crate::diff::unified_model(&parsed.lines);
    let rows = unified.rows.len();
    let mut current = 0;
    let mut landed = Vec::new();
    while landed.len() < marks.len() {
        let Some(mark) = crate::diff::next_hunk(&marks, current) else {
            break;
        };
        let cmd = crate::ui::app::events::hunk_reveal(
            &parsed,
            mark,
            None,
            crate::ui::nav::ZenDiffView::Unified,
            Some(&unified),
        );
        let crate::ui::Cmd::RevealHunk { line, row, .. } = cmd else {
            panic!("next hunk reveals a row");
        };
        assert_eq!(line, mark.anchor_line);
        let index = super::document::scrolled_row(row, rows).unwrap();
        assert_eq!(index, mark.unified_row);
        landed.push((line, index));
        current = line;
    }
    assert_eq!(landed.len(), 3);
    assert_ne!(landed[0].0, landed[1].0);
    assert_ne!(landed[1].1, landed[0].1);
    assert_ne!(landed[1].1, 0);
    assert_eq!(
        unified.rows[landed[1].1].text,
        "use reviewable_model::Address;"
    );
    assert_eq!(
        unified.rows[landed[2].1].text,
        "pub const MAX_BODY_CHECKS: usize = 100;"
    );
    let split = crate::ui::app::events::hunk_reveal(
        &parsed,
        &marks[1],
        Some(1),
        crate::ui::nav::ZenDiffView::SplitAfter,
        None,
    );
    let crate::ui::Cmd::RevealHunk { row, .. } = split else {
        panic!("split reveal");
    };
    assert_eq!(
        super::document::scrolled_row(row, parsed.rows.len()),
        Some(marks[1].split_row)
    );
    assert_ne!(marks[1].split_row, marks[0].split_row);
}

#[test]
fn next_and_previous_cycle_three_hunks() {
    let diff = "\
@@ -1,1 +1,1 @@
 alpha
@@ -40,1 +40,1 @@ later
 beta
@@ -80,1 +80,1 @@ end
 gamma
";
    let parsed = crate::diff::parse_unified(diff);
    let marks = crate::diff::hunk_marks(&parsed.lines);
    assert_eq!(marks.len(), 3);
    let from_last = crate::diff::next_hunk(&marks, marks[2].anchor_line).unwrap();
    assert_eq!(from_last.anchor_line, marks[0].anchor_line);
    assert_ne!(from_last.unified_row, marks[2].unified_row);
    let from_first = crate::diff::prev_hunk(&marks, marks[0].anchor_line).unwrap();
    assert_eq!(from_first.anchor_line, marks[2].anchor_line);
    assert_ne!(from_first.split_row, marks[0].split_row);

    let one =
        crate::diff::hunk_marks(&crate::diff::parse_unified("@@ -4,1 +4,1 @@\n only\n").lines);
    assert_eq!(one.len(), 1);
    assert_eq!(
        crate::diff::next_hunk(&one, one[0].anchor_line).map(|mark| mark.anchor_line),
        Some(one[0].anchor_line)
    );
    assert_eq!(
        crate::diff::prev_hunk(&one, one[0].anchor_line).map(|mark| mark.anchor_line),
        Some(one[0].anchor_line)
    );
}

fn code_claim() -> super::pointer::PointerClaim {
    super::pointer::PointerClaim {
        button: super::pointer::PrimaryButton {
            pressed: true,
            down: true,
            released: false,
        },
        ownership: super::pointer::PointerOwnership {
            press_in_code: true,
            code_owns_pointer: true,
            other_owns_pointer: false,
        },
        target: super::pointer::PointerTarget::None,
        activity: super::pointer::CodeActivity::Idle,
        click: super::pointer::ClickKind::Single,
        jump: false,
        alt: false,
        suppress: false,
    }
}

#[test]
fn code_drag_keeps_selecting_when_the_pointer_crosses_a_bar() {
    let mut claim = code_claim();
    claim.button.pressed = false;
    claim.activity = super::pointer::CodeActivity::Selecting;
    claim.target = super::pointer::PointerTarget::Text;
    assert_eq!(
        super::pointer::pointer_intent(claim),
        super::pointer::PointerIntent::DragText
    );

    claim.target = super::pointer::PointerTarget::None;
    claim.ownership.code_owns_pointer = false;
    claim.ownership.other_owns_pointer = true;
    claim.ownership.press_in_code = true;
    assert_eq!(
        super::pointer::pointer_intent(claim),
        super::pointer::PointerIntent::DragText
    );
}

#[test]
fn a_line_selection_spans_the_pane_not_the_gutter() {
    let pane = egui::Rect::from_min_size(egui::pos2(0.0, 80.0), egui::vec2(800.0, super::ROW_H));
    let text_x = super::GUTTER_W;
    let band = super::document::annotation_line_band(pane, text_x);
    assert!(
        (band.width() - pane.width()).abs() < 0.5,
        "highlight width {} stopped short of the pane {}",
        band.width(),
        pane.width()
    );
    assert!(band.right() > text_x + 100.0);
    assert!((band.left() - pane.left()).abs() < 0.5);
    assert!((band.height() - super::ROW_H).abs() < 0.5);
    // A split pane is the row that was passed in, not the other side.
    let right = egui::Rect::from_min_size(egui::pos2(420.0, 80.0), egui::vec2(300.0, super::ROW_H));
    let right_band = super::document::annotation_line_band(right, right.left() + super::GUTTER_W);
    assert!((right_band.width() - 300.0).abs() < 0.5);
    assert!((right_band.left() - 420.0).abs() < 0.5);
    assert!(right_band.width() > super::GUTTER_W + 40.0);
}

#[test]
fn a_three_line_selection_is_full_rows_without_a_gap() {
    let width = 640.0;
    let text_x = super::GUTTER_W + 12.0;
    let bands: Vec<_> = (0u16..3)
        .map(|index| {
            let row = egui::Rect::from_min_size(
                egui::pos2(16.0, 40.0 + f32::from(index) * super::ROW_H),
                egui::vec2(width, super::ROW_H),
            );
            super::document::annotation_line_band(row, text_x)
        })
        .collect();
    for band in &bands {
        assert!((band.width() - width).abs() < 0.5);
        assert!(band.right() > text_x + 100.0);
        assert!((band.height() - super::ROW_H).abs() < 0.5);
    }
    assert!((bands[0].bottom() - bands[1].top()).abs() < 0.5);
    assert!((bands[1].bottom() - bands[2].top()).abs() < 0.5);
    let covered = bands[2].bottom() - bands[0].top();
    assert!((covered - 3.0 * super::ROW_H).abs() < 0.5);
}

#[test]
fn open_ease_starts_fast_and_stops_at_the_end() {
    assert!(super::open_ease(0.0).abs() < 1e-4);
    assert!((super::open_ease(1.0) - 1.0).abs() < 1e-4);
    let early = super::open_ease(0.15);
    assert!(
        early > 0.4,
        "the pane should be well open by 15% of the time, got {early}"
    );
    let mut previous = 0.0_f32;
    let mut step = 0.0_f32;
    while step <= 1.0 {
        let value = super::open_ease(step);
        assert!(
            value + 1e-4 >= previous,
            "the open should keep moving toward the resting width"
        );
        assert!(
            value <= 1.0 + 1e-4,
            "the open must not pass the resting width, got {value}"
        );
        previous = value;
        step += 0.05;
    }
}

#[test]
fn after_text_stays_right_of_the_unified_gutter_while_split_opens() {
    let extra = 28.0;
    let unified = super::deletions::review_gutter_inset(extra, None);
    assert!(
        (unified - extra).abs() < 1e-4,
        "unified keeps the deletion gutter"
    );
    let closed = super::deletions::review_gutter_inset(extra, Some(0.0));
    assert!(
        (closed - extra).abs() < 1e-4,
        "the first split frame is still one column, so the gutter stays"
    );
    let resting = super::deletions::review_gutter_inset(extra, Some(1.0));
    assert!(
        resting.abs() < 1e-4,
        "a resting split lines the panes up, got {resting}"
    );
    let full = 800.0;
    let mut reveal = 0.0_f32;
    while reveal <= 1.0 {
        let columns = super::split_columns(full, 0.5, reveal);
        let inset = super::deletions::review_gutter_inset(extra, Some(reveal));
        let origin = columns.left + columns.gap + inset;
        assert!(
            origin + 1e-3 >= extra,
            "review text went left of the unified gutter at reveal {reveal}: {origin}"
        );
        reveal += 0.05;
    }
}

#[test]
fn split_columns_collapse_match_and_overshoot() {
    let full = 800.0;
    let ratio = 0.4;
    let rest = super::split_columns(full, ratio, 1.0);
    let inner = full - super::SPLIT_GAP;
    let left = super::split_left_width(inner, ratio);
    assert!((rest.left - left).abs() < 0.01);
    assert!((rest.gap - super::SPLIT_GAP).abs() < 0.01);
    assert!((rest.left + rest.gap + rest.right - full).abs() < 0.01);
    let closed = super::split_columns(full, ratio, 0.0);
    assert_eq!(closed.left, 0.0);
    assert_eq!(closed.gap, 0.0);
    assert!((closed.right - full).abs() < 0.01);
    let over = super::split_columns(full, ratio, 1.07);
    assert!(over.left > rest.left + 4.0);
    assert!(over.right > 20.0);
    assert!((over.left + over.gap + over.right - full).abs() < 0.5);
}

#[test]
fn close_ease_reaches_the_end_without_passing_it() {
    assert!(super::close_ease(0.0).abs() < 1e-4);
    assert!((super::close_ease(1.0) - 1.0).abs() < 1e-4);
    let mut previous = 0.0_f32;
    let mut step = 0.0_f32;
    while step <= 1.0 {
        let value = super::close_ease(step);
        assert!(value + 1e-4 >= previous, "the close should keep moving");
        assert!(value <= 1.0 + 1e-4, "the close must not pass the end");
        previous = value;
        step += 0.05;
    }
}

#[test]
fn split_reveal_close_keeps_the_gap_until_the_move_ends() {
    let mut reveal = super::SplitReveal::default();
    let opened = reveal.advance(1.0, 1.0);
    assert!((opened - 1.0).abs() < 1e-4);
    let started = reveal.advance(2.0, 0.0);
    assert!(
        (started - 1.0).abs() < 1e-4,
        "the close begins from the open width"
    );
    let half = 2.0 + f64::from(super::SPLIT_REVEAL_SECS) * 0.5;
    let mid = reveal.advance(half, 0.0);
    assert!(
        (0.08..0.5).contains(&mid),
        "halfway through the close the panes and the gap are still open, got {mid}"
    );
    let columns = super::split_columns(800.0, 0.4, mid);
    assert!(
        columns.gap > 0.4,
        "the gap should still be closing, got {}",
        columns.gap
    );
    assert!(
        columns.left > 8.0,
        "the left pane should still be on screen"
    );
    let end = 2.0 + f64::from(super::SPLIT_REVEAL_SECS);
    let shut = reveal.advance(end, 0.0);
    assert!(
        shut.abs() < 1e-3,
        "the close finishes at the end of the move, got {shut}"
    );
    let closed = super::split_columns(800.0, 0.4, shut);
    assert_eq!(closed.gap, 0.0);
    assert_eq!(closed.left, 0.0);
    assert!(!reveal.moving(end));
}

#[test]
fn split_reveal_snaps_then_retargets_from_the_current_width() {
    let mut reveal = super::SplitReveal::default();
    let opened = reveal.advance(1.0, 1.0);
    assert!((opened - 1.0).abs() < 1e-4, "the first sample snaps");
    assert!(!reveal.moving(1.2));
    let still = reveal.advance(2.0, 0.0);
    assert!(
        (still - 1.0).abs() < 1e-4,
        "a reverse starts at the width already open"
    );
    assert!(reveal.moving(2.0));
    let at = 2.0 + f64::from(super::SPLIT_REVEAL_SECS) * 0.2;
    let mid = reveal.advance(at, 0.0);
    assert!(mid < 0.6, "the close should be underway, got {mid}");
    assert!(mid > 0.05);
    let back = reveal.advance(at, 1.0);
    assert!(
        (back - mid).abs() < 1e-3,
        "reversing again continues from {mid}, got {back}"
    );
    let done = reveal.advance(4.0, 1.0);
    assert!((done - 1.0).abs() < 1e-3);
    assert!(!reveal.moving(4.0));
}

fn open_file_app() -> crate::ui::ReviewApp {
    let mut app = crate::ui::ReviewApp::new(None);
    let lines: Vec<String> = (0..48)
        .map(|index| format!("abcdefghijklmnopqrstuvwxyz 0123456789 line {index}"))
        .collect();
    app.session = Some(crate::ui::RepositorySession {
        root: std::path::PathBuf::from("/tmp/reviewable-gesture"),
        branches: vec!["main".to_owned()],
        remote_tips: Vec::new(),
        branch_stats: std::collections::HashMap::new(),
        checked_out_branch: Some("main".to_owned()),
        default_branch: "main".to_owned(),
        review_branch: "main".to_owned(),
        base_branch: "main".to_owned(),
        requested_head: "main".to_owned(),
        requested_base: "main".to_owned(),
        head_oid: String::new(),
        base_oid: String::new(),
        branch_head_oid: None,
        branch_merge_base_oid: None,
        three_dot: false,
        compare_note: String::new(),
        changes: std::sync::Arc::default(),
        catalog: std::sync::Arc::default(),
        history: crate::ui::CommitHistory::default(),
        tree: crate::worktree::TreeNode {
            name: String::new(),
            rel: String::new(),
            is_dir: true,
            children: Vec::new(),
        },
        tree_truncated: false,
        index: std::sync::Arc::default(),
        syntax_index: None,
        before_index: None,
        suspended_revision: None,
        index_ready: false,
        trust: crate::analysis::TrustChoice::Syntax,
        swift_package: crate::ui::trust::SwiftPackage::Absent,
        swift_build_description: crate::ui::trust::SwiftBuildDescription::Absent,
        center: crate::ui::SourceDocument::file(
            "src/demo.rs".to_owned(),
            lines,
            crate::ui::FileExtent::Full,
        ),
        inspections: crate::ui::inspection::InspectionPanes::default(),
        highlights: None,
        scope_cache: None,
        highlight_line: None,
        highlight_side: None,
        scroll_line: None,
        scroll_row: None,
        scroll_policy: crate::ui::ScrollPolicy::IfOffscreen,
        scroll_motion: crate::ui::ScrollMotion::Ease,
        scroll_name: String::new(),
        land_name: String::new(),
    });
    app
}

fn paint_open_file(app: &mut crate::ui::ReviewApp, ui: &mut egui::Ui) {
    paint_file_hit(app, ui);
}

fn paint_file_hit(app: &mut crate::ui::ReviewApp, ui: &mut egui::Ui) -> Option<super::IdentHit> {
    let mut mode = app.diff_mode;
    let mut cmds = Vec::new();

    let gutter_span = app.gutter.as_ref().map(|drag| {
        let (start, end) = crate::shell::ordered_lines(drag.anchor, drag.head);
        (drag.side, start, end)
    });
    let occurrence = app.occurrence.clone();
    let tab_id = app.tabs.active().id;
    let hunk_at = app.hunk_at;
    let hunk_index = app.hunk_index;
    let ratio = app.before_pane_width_share;
    let hit = super::paint_center(
        ui,
        &mut crate::ui::tab_bar::HistoryControls::default(),
        super::DocumentPaint {
            session: app.session.as_ref(),
            mode: &mut mode,
            scroll: None,
            pulse: 0.0,
            nav_line_pulse: None,
            nav_split_focus: None,
            zen_cursor: None,
            zen_level: None,
            code: &mut app.code,
            before_pane_width_share: ratio,
            cmds: &mut cmds,
            tab_id,
            occurrence: occurrence.as_deref(),
            mark_pane: None,
            symbol_marks: &[],
            pin_washes: &[],
            pins: &[],
            gutter_span,
            hunk_at,
            hunk_index,
            search: &mut app.search,
            find_active: None,
            open_deletion: &mut app.open_deletion,
            deletion_popup: &mut app.deletion_popup,
            annotations: crate::ui::inline_annotations::InlineAnnotationUi {
                threads: &mut crate::ui::inline_annotations::Threads::default(),
                mapped: None,
                avatar: &|_| None,
                comments: &app.comments,
                draft: &mut app.draft,
                edit_id: &mut app.inline_editor_id,
                draft_scroll: &mut app.inline_draft_flags.draft_scroll,
                draft_focus: &mut app.inline_draft_flags.draft_focus,
            },
            hover_bar: app.hover.as_ref().and_then(|hover| hover.bar),
            chrome: super::DocumentChrome::Full,
            line_wrap: app.line_wrap,
        },
    );
    app.diff_mode = mode;
    hit
}

/// One real frame: the same begin, paint, and finish the window uses.
fn run_code_frame(
    app: &mut crate::ui::ReviewApp,
    ctx: &egui::Context,
    time: f64,
    pos: Option<egui::Pos2>,
    press: Option<bool>,
) -> egui::Rect {
    let mut events = Vec::new();
    if let Some(pos) = pos {
        events.push(egui::Event::PointerMoved(pos));
        if let Some(pressed) = press {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 640.0),
        )),
        time: Some(time),
        events,
        ..Default::default()
    };
    let mut button_rect = None;
    let output = ctx.run_ui(input, |ui| {
        ui.ctx().set_visuals(egui::Visuals::dark());
        app.begin_frame_selection(ui.ctx());
        let comments = ui.button("Files");
        button_rect = Some(comments.rect);
        paint_open_file(app, ui);
        app.finish_frame_selection(ui.ctx());
    });
    output.drop_without_applying_deltas();
    button_rect.expect("comments button")
}

#[test]
fn dragging_a_code_row_selects_text() {
    let mut app = open_file_app();
    let ctx = egui::Context::default();
    run_code_frame(&mut app, &ctx, 0.1, None, None);
    let geom = app.code.geoms.first().expect("a code row is on screen");
    let start = egui::pos2(geom.origin.x + 6.0, geom.rect.center().y);
    let end = egui::pos2(geom.origin.x + 96.0, geom.rect.center().y);
    assert!(
        geom.rect.contains(start) && start.x >= geom.origin.x,
        "drag must start on the code text"
    );
    run_code_frame(&mut app, &ctx, 0.2, Some(start), None);
    run_code_frame(&mut app, &ctx, 0.3, Some(start), Some(true));
    run_code_frame(&mut app, &ctx, 0.4, Some(end), None);
    run_code_frame(&mut app, &ctx, 0.5, Some(end), Some(false));
    let selection = app
        .code
        .selection
        .expect("a drag that starts on a code row selects text");
    let text = super::selection::selected_text(
        app.session.as_ref().expect("file"),
        app.diff_mode,
        selection,
    );
    assert!(
        text.chars().count() >= 2,
        "drag produced {text:?} from {selection:?}"
    );
    assert!(app.draft.is_none(), "a text drag does not open a note");
}

#[test]
fn clicking_or_dragging_the_gutter_opens_a_note_draft() {
    use crate::shell::ComposerMode;
    for mode in [crate::ui::NavMode::Off, crate::ui::NavMode::Zen] {
        for last in [1, 3] {
            check_gutter_draft(
                mode,
                &egui::Context::default(),
                ComposerMode::ReviewComment,
                last,
            );
            let ctx = egui::Context::default();
            crate::ui::ai::select_fixture_model(&ctx);
            check_gutter_draft(mode, &ctx, ComposerMode::AskAi, last);
        }
    }
}

fn check_gutter_draft(
    mode: crate::ui::NavMode,
    ctx: &egui::Context,
    expected: crate::shell::ComposerMode,
    last: u32,
) {
    let mut app = open_file_app();
    app.nav_mode = mode;
    app.diff_mode = crate::ui::DiffMode::Split;
    run_code_frame(&mut app, ctx, 0.1, None, None);
    let geom = app.code.geoms.first().expect("a code row is on screen");
    let start = egui::pos2(geom.rect.left() + 12.0, geom.rect.center().y);
    let row = app
        .code
        .geoms
        .iter()
        .find(|row| row.line_no == Some(last))
        .unwrap();
    let end = egui::pos2(start.x, row.rect.center().y);
    assert!(
        geom.rect.contains(start) && start.x < geom.origin.x,
        "selection must start in the gutter"
    );
    run_code_frame(&mut app, ctx, 0.2, Some(start), None);
    run_code_frame(&mut app, ctx, 0.3, Some(start), Some(true));
    run_code_frame(&mut app, ctx, 0.4, Some(end), None);
    run_code_frame(&mut app, ctx, 0.5, Some(end), Some(false));
    let editor = app.draft.as_ref().expect("release opens a draft").editor;
    app.sync_zen_composer();
    run_code_frame(&mut app, ctx, 0.6, None, None);
    let draft = app
        .draft
        .as_ref()
        .expect("a gutter selection opens a note draft");
    assert_eq!(draft.source_side, crate::diff::SourceSide::After);
    assert_eq!(draft.editor, editor);
    assert_eq!(draft.path, "src/demo.rs");
    assert_eq!((draft.start_line, draft.end_line), (1, last));
    assert_eq!(draft.mode, expected);
    assert!(
        app.inline_editor_id.is_some(),
        "the review card was painted"
    );
    assert_eq!(draft.delivery, crate::shell::Delivery::Unavailable);
    if mode == crate::ui::NavMode::Zen {
        assert_eq!(app.nav.visual_line_range(), Some((1, last)));
        assert_eq!(app.nav.selection_action(), expected);
        assert_eq!(draft.source, crate::shell::DraftSource::Zen);
    }
    assert!(
        app.code.selection.is_none(),
        "a gutter selection does not select text"
    );
}

#[test]
fn scrollbar_and_nav_presses_do_not_select_text_or_open_a_note() {
    let mut app = open_file_app();
    let ctx = egui::Context::default();
    let comments = run_code_frame(&mut app, &ctx, 0.1, None, None);
    let viewport = app.code.viewport.expect("code viewport");
    assert!(
        comments.bottom() <= viewport.top() + 1.0,
        "the nav button must sit outside the code rows"
    );
    let button_at = comments.center();
    run_code_frame(&mut app, &ctx, 0.2, Some(button_at), None);
    run_code_frame(&mut app, &ctx, 0.3, Some(button_at), Some(true));
    let comments = run_code_frame(&mut app, &ctx, 0.4, Some(button_at), Some(false));
    assert!(
        comments.contains(button_at),
        "release missed the nav button at {button_at:?}"
    );
    assert!(
        app.code.selection.is_none(),
        "a nav button press selected text"
    );
    assert!(app.draft.is_none(), "a nav button press opened a note");

    let viewport = app.code.viewport.expect("code viewport");
    let on_bar = egui::pos2(viewport.right() - 4.0, viewport.top() + 40.0);
    let dragged = egui::pos2(on_bar.x, on_bar.y + 160.0);
    let before = app.code.scroll_offset;
    run_code_frame(&mut app, &ctx, 0.5, Some(on_bar), None);
    run_code_frame(&mut app, &ctx, 0.6, Some(on_bar), Some(true));
    run_code_frame(&mut app, &ctx, 0.7, Some(dragged), None);
    run_code_frame(&mut app, &ctx, 0.8, Some(dragged), Some(false));
    let offset = app.code.scroll_offset.expect("scroll offset");
    assert!(
        offset.y > 1.0 && before.is_none_or(|prev| (offset.y - prev.y).abs() > 1.0),
        "the press missed the scrollbar, offset {offset:?} was {before:?}"
    );
    assert!(
        app.code.selection.is_none(),
        "a scrollbar press selected the text under it"
    );
    assert!(app.draft.is_none(), "a scrollbar press opened a note");
}

#[test]
fn self_method_call_is_the_hover_target_and_an_unknown_show_is_not() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("reviewable-ui-self-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let source = "\
struct ReviewApp;
impl super::ReviewApp {
    fn poll_index(&mut self) {}
    fn poll_highlight(&mut self) {}
}
impl eframe::App for super::ReviewApp {
    fn logic(&mut self) {
        self.poll_index(ctx);
        self.poll_highlight(ctx);
    }
}
fn show() {}
fn foreign() {
    something.show();
}
";
    std::fs::write(dir.join("src/app.rs"), source).unwrap();
    let index = crate::symbols::index_repo(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let call = "        self.poll_index(ctx);";
    let call_line = u32::try_from(
        source[..source.find(call).unwrap()]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count(),
    )
    .unwrap()
        + 1;
    let call_col = u32::try_from(call.find("poll_index").unwrap()).unwrap();
    let method = index
        .symbols
        .iter()
        .find(|symbol| symbol.name == "poll_index" && symbol.path == "src/app.rs")
        .expect("poll_index");
    let resolved = index
        .resolve_at_byte("poll_index", "src/app.rs", call_line, call_col)
        .expect("self.poll_index( resolves");
    assert!(resolved.unique);
    assert_eq!(resolved.best.address, method.address);
    assert_eq!(
        underline_names(
            call,
            &[],
            &index,
            "src/app.rs",
            call_line,
            Some("poll_index"),
            Some(call_col),
        ),
        vec!["poll_index".to_owned()]
    );
    let show = "    something.show();";
    let show_line = u32::try_from(
        source[..source.find(show).unwrap()]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count(),
    )
    .unwrap()
        + 1;
    let show_col = u32::try_from(show.find("show").unwrap()).unwrap();
    assert_eq!(
        underline_names(
            show,
            &[],
            &index,
            "src/app.rs",
            show_line,
            Some("show"),
            Some(show_col),
        ),
        Vec::<String>::new()
    );
    assert!(
        index
            .resolve_at_byte("show", "src/app.rs", show_line, show_col)
            .is_none_or(|hit| !hit.unique)
    );
}

#[test]
fn wheel_over_the_toolbar_changes_code_scroll_and_a_scrollbar_does_not() {
    let offset = egui::vec2(8.0, 120.0);
    let delta = egui::vec2(0.0, -36.0);
    let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(240.0, 68.0));
    let scrollbar = egui::Rect::from_min_max(egui::pos2(880.0, 40.0), egui::pos2(896.0, 520.0));
    assert!(!toolbar.intersects(scrollbar));
    let moved = super::wheel::code_scroll_after_wheel(
        offset,
        delta,
        toolbar.center(),
        &[toolbar],
        &[scrollbar],
    );
    assert_ne!(moved, offset);
    assert_eq!(moved, offset - delta);
    let held = super::wheel::code_scroll_after_wheel(
        offset,
        delta,
        scrollbar.center(),
        &[toolbar],
        &[scrollbar],
    );
    assert_eq!(held, offset);
}

#[derive(Clone, Copy)]
enum WheelToolbar {
    Hidden,
    Visible,
}

#[derive(Clone, Copy)]
enum WheelPointer {
    OverToolbar,
    OverScrollbar,
}

#[test]
fn wheel_over_the_painted_toolbar_scrolls_and_the_scrollbar_stays_the_same() {
    let over_toolbar = wheel_delta(WheelToolbar::Visible, WheelPointer::OverToolbar);
    assert!(
        over_toolbar.abs() > 0.5,
        "a wheel whose pointer is inside the toolbar should move the code, got {over_toolbar}"
    );
    let bar = wheel_delta(WheelToolbar::Hidden, WheelPointer::OverScrollbar);
    let bar_with_toolbar = wheel_delta(WheelToolbar::Visible, WheelPointer::OverScrollbar);
    assert!(
        (bar - bar_with_toolbar).abs() < 0.5,
        "a wheel on the scrollbar changed from {bar} to {bar_with_toolbar} when the toolbar was open"
    );
}

fn wheel_delta(toolbar: WheelToolbar, pointer_target: WheelPointer) -> f32 {
    let mut app = open_file_app();
    let ctx = egui::Context::default();
    let _ = run_wheel_frame(&mut app, &ctx, 0.20, None, None, None);
    let viewport = app.code.viewport.expect("code viewport");
    let requested = egui::Rect::from_min_size(
        egui::pos2(viewport.left() + 96.0, viewport.top() + 40.0),
        egui::vec2(180.0, 28.0),
    );
    assert!(viewport.contains(requested.center()));
    let token = egui::Rect::from_min_size(
        egui::pos2(requested.left(), requested.bottom() + 8.0),
        egui::vec2(48.0, super::ROW_H),
    );
    let painted = if matches!(toolbar, WheelToolbar::Visible) {
        let props = crate::ui::hover_toolbar::HoverToolbarProps {
            token,
            previous: None,
            offer: crate::ui::hover_toolbar::ToolbarOffer {
                calls: true,
                ..Default::default()
            },
        };
        let painted =
            run_wheel_frame(&mut app, &ctx, 0.30, None, None, Some(props)).expect("toolbar");
        app.hover = Some(crate::ui::Hover {
            since: None,
            name: "line".to_owned(),
            file: "src/demo.rs".to_owned(),
            line: Some(2),
            start: 0,
            end: 4,
            side: 0,
            token,
            bar: Some(painted),
            offer: crate::ui::hover_toolbar::ToolbarOffer {
                calls: true,
                ..Default::default()
            },
            column: None,
            role: crate::symbols::NameRole::Value,
            inspection_source: None,
        });
        Some(painted)
    } else {
        None
    };
    let before = app.code.scroll_offset.unwrap_or(egui::Vec2::ZERO);
    let pointer = match pointer_target {
        WheelPointer::OverScrollbar => {
            let at = egui::pos2(viewport.right() - 4.0, viewport.center().y);
            assert!(
                painted.is_none_or(|bar| !bar.contains(at)),
                "the scrollbar probe must sit outside the toolbar"
            );
            at
        }
        WheelPointer::OverToolbar => painted.expect("toolbar wheel").center(),
    };
    let _ = run_wheel_frame(
        &mut app,
        &ctx,
        0.40,
        Some(pointer),
        Some(egui::vec2(0.0, -4.0)),
        painted.map(|bar| crate::ui::hover_toolbar::HoverToolbarProps {
            token,
            previous: Some(bar),
            offer: crate::ui::hover_toolbar::ToolbarOffer {
                calls: true,
                ..Default::default()
            },
        }),
    );
    let after = app.code.scroll_offset.expect("scroll offset");
    after.y - before.y
}

fn run_wheel_frame(
    app: &mut crate::ui::ReviewApp,
    ctx: &egui::Context,
    time: f64,
    pointer: Option<egui::Pos2>,
    wheel: Option<egui::Vec2>,
    toolbar: Option<crate::ui::hover_toolbar::HoverToolbarProps>,
) -> Option<egui::Rect> {
    let mut events = Vec::new();
    if let Some(pos) = pointer {
        events.push(egui::Event::PointerMoved(pos));
    }
    if let Some(delta) = wheel {
        events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
    }
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 640.0),
        )),
        time: Some(time),
        events,
        ..Default::default()
    };
    let mut painted = None;
    let output = ctx.run_ui(input, |ui| {
        ui.ctx().set_visuals(egui::Visuals::dark());
        app.begin_frame_selection(ui.ctx());
        paint_open_file(app, ui);
        if let Some(props) = toolbar {
            painted = Some(crate::ui::hover_toolbar::show(ui, &props, None).rect);
        }
        app.finish_frame_selection(ui.ctx());
    });
    output.drop_without_applying_deltas();
    painted
}

#[test]
fn a_closure_parameter_is_not_the_function_parameter() {
    let source = "\
fn show(ui: &mut Ui) {
    let fill = ui.visuals();
    Frame::new().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(title);
        });
    });
}

fn paint(view: &mut View, ui: &mut Ui) {
    view.show(ui, |ui: &mut Ui| {
        ui.label(title);
    });
}
";
    let dir = crate::test_support::TempDir::with_files("occ", &[("src/marks.rs", source)]);
    let index = crate::symbols::index_repo(&dir);
    let outer = spots(
        source,
        &index,
        "fn show(ui:",
        &["fn show(ui:", "let fill = ui.", "Frame::new().show(ui,"],
    );
    assert!(
        !outer.contains(&spot(source, "|ui| {")),
        "the closure parameter is a different binding, got {outer:?}"
    );
    assert!(
        !outer.contains(&spot(source, "ui.horizontal_wrapped")),
        "a use of the closure parameter stays out, got {outer:?}"
    );
    assert!(
        !outer.contains(&spot(source, "ui.label(title);")),
        "the inner closure stays out, got {outer:?}"
    );
    let wrapped = spots(
        source,
        &index,
        "wrapped(|ui|",
        &["wrapped(|ui|", "ui.label"],
    );
    assert!(
        !wrapped.contains(&spot(source, "fn show(ui:")),
        "the function parameter stays out, got {wrapped:?}"
    );
    assert!(
        !wrapped.contains(&spot(source, "Frame::new().show(ui,")),
        "the value passed into the closure stays out, got {wrapped:?}"
    );
    let typed = spots(
        source,
        &index,
        "fn paint(view: &mut View, ui:",
        &["fn paint(view: &mut View, ui:", "view.show(ui,"],
    );
    assert!(
        !typed.contains(&spot(source, "|ui: &mut Ui|")),
        "a typed closure parameter is its own binding, got {typed:?}"
    );
    assert!(
        !typed.contains(&spot(source, "        ui.label(title);")),
        "the typed closure body stays out, got {typed:?}"
    );
}

fn spot(source: &str, needle: &str) -> (u32, usize) {
    let byte = source
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle}"));
    let ui_at = byte + needle.find("ui").expect("ui");
    let line = u32::try_from(
        source[..ui_at]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count(),
    )
    .unwrap()
        + 1;
    let line_start = source[..ui_at].rfind('\n').map_or(0, |index| index + 1);
    let column = source[line_start..ui_at].chars().count();
    (line, column)
}

fn spots(
    source: &str,
    index: &crate::symbols::SymbolIndex,
    at: &str,
    expected: &[&str],
) -> Vec<(u32, usize)> {
    let (line, column) = spot(source, at);
    let marks = index.occurrence_marks("src/marks.rs", line, u32::try_from(column).unwrap(), "ui");
    let got: Vec<(u32, usize)> = marks.iter().map(|mark| (mark.line, mark.start)).collect();
    for needle in expected {
        let place = spot(source, needle);
        assert!(
            got.contains(&place),
            "{needle} should be this binding, got {got:?}"
        );
    }
    got
}

#[test]
fn hovering_a_binding_marks_that_binding_and_not_another_spelling() {
    let source = "\
fn keyword() -> bool {
    true
}

fn first(keyword: &str) -> bool {
    let flag = keyword.len() > 0;
    let _ = \"keyword\";
    // keyword in a comment
    flag
}

fn second(keyword: &str) -> bool {
    keyword.is_empty()
}

fn third() -> bool {
    keyword()
}
";
    let dir = crate::test_support::TempDir::with_files("occ", &[("src/marks.rs", source)]);
    let index = crate::symbols::index_repo(&dir);
    let param = "fn first(keyword: &str) -> bool {";
    let param_line = line_number(source, param);
    let param_col = u32::try_from(param.find("keyword").unwrap()).unwrap();
    let marks = index.occurrence_marks("src/marks.rs", param_line, param_col, "keyword");
    let got = marked_text(source, &marks);
    let use_line = line_number(source, "    let flag = keyword.len() > 0;");
    assert!(
        got.contains(&(param_line, "keyword".to_owned())),
        "the parameter is this binding, got {got:?}"
    );
    assert!(
        got.contains(&(use_line, "keyword".to_owned())),
        "the use in first is this binding, got {got:?}"
    );
    assert_eq!(got.len(), 2, "only that binding, got {got:?}");
    let absent = [
        line_number(source, "fn keyword() -> bool {"),
        line_number(source, "    let _ = \"keyword\";"),
        line_number(source, "    // keyword in a comment"),
        line_number(source, "fn second(keyword: &str) -> bool {"),
        line_number(source, "    keyword.is_empty()"),
        line_number(source, "    keyword()"),
    ];
    assert!(
        got.iter().all(|(line, _)| !absent.contains(line)),
        "a string, a comment, the function, and the other binding stay out, got {got:?}"
    );

    let fn_line = line_number(source, "fn keyword() -> bool {");
    let fn_col = u32::try_from("fn keyword()".find("keyword").unwrap()).unwrap();
    let fn_marks = index.occurrence_marks("src/marks.rs", fn_line, fn_col, "keyword");
    let fn_got = marked_text(source, &fn_marks);
    let call_line = line_number(source, "    keyword()");
    assert!(
        fn_got.contains(&(fn_line, "keyword".to_owned())),
        "the function definition, got {fn_got:?}"
    );
    assert!(
        fn_got.contains(&(call_line, "keyword".to_owned())),
        "the call that resolves to it, got {fn_got:?}"
    );
    assert_eq!(
        fn_got.len(),
        2,
        "the parameter that reuses the name is a different symbol, got {fn_got:?}"
    );

    let quiet_on_param = wash_fills(param, param_line, &marks, None);
    assert_eq!(quiet_on_param.len(), 1, "the parameter name is washed");
    let quiet = quiet_on_param[0].0;
    assert_ne!(quiet, super::selection::selection_fill());
    assert!(quiet.a() < super::selection::selection_fill().a());
    assert!(quiet.a() >= 90);
    assert_eq!(
        wash_frames(param, param_line, &marks),
        1,
        "each occurrence has a frame"
    );
    assert!(quiet_on_param[0].1 < super::ROW_H - 1.0);
    let comment = "    // keyword in a comment";
    assert!(
        wash_fills(comment, line_number(source, comment), &marks, None).is_empty(),
        "a comment is not painted from the binding"
    );
    let other = "    keyword.is_empty()";
    assert!(
        wash_fills(other, line_number(source, other), &marks, None).is_empty(),
        "the other function's parameter is not painted"
    );
    let string_line = "    let _ = \"keyword\";";
    assert!(
        wash_fills(string_line, line_number(source, string_line), &marks, None).is_empty(),
        "a string is not painted"
    );
    let split = wash_fills(param, 1, &marks, Some((param, param_line)));
    assert_eq!(
        split.len(),
        2,
        "both sides of a split row with the same text, got {split:?}"
    );
    assert!(split.iter().all(|(color, _)| *color == quiet));
}

#[test]
fn split_occurrence_ignores_a_unified_before_anchor_that_reuses_the_number() {
    let source = "\
pub enum DeferredNavLoad {
    Branch(String),
}

fn open(load: DeferredNavLoad) {
    let _ = load;
}
";
    let path = "src/shift.rs";
    let dir = crate::test_support::TempDir::with_files("shift", &[(path, source)]);
    let index = crate::symbols::index_repo(&dir);
    let enum_line_text = "pub enum DeferredNavLoad {";
    let enum_line = line_number(source, enum_line_text);
    let column = u32::try_from(enum_line_text.find("DeferredNavLoad").unwrap()).unwrap();
    let marks = index.occurrence_marks(path, enum_line, column, "DeferredNavLoad");
    let definition = marks
        .iter()
        .find(|mark| mark.line == enum_line)
        .expect("the enum name is a mark");
    let width = definition.end - definition.start;
    assert!(width > 0, "the name has a column range");
    let mut reused: Vec<char> = vec![' '; definition.end];
    let token: String = if width == "Option<String>,".chars().count() {
        "Option<String>,".to_owned()
    } else {
        "x".repeat(width)
    };
    for (offset, ch) in token.chars().enumerate() {
        reused[definition.start + offset] = ch;
    }
    let reused: String = reused.into_iter().collect();
    assert_ne!(
        index.line_text(path, enum_line),
        Some(reused.as_str()),
        "the reused number is a different line in the index"
    );

    let real = wash_fills_indexed(path, enum_line_text, enum_line, &marks, None, &index);
    assert_eq!(
        real.len(),
        1,
        "the working-tree line is washed, got {real:?}"
    );

    let collided = wash_fills_indexed(
        path,
        &reused,
        enum_line,
        &marks,
        Some((&reused, enum_line + 40)),
        &index,
    );
    assert!(
        collided.is_empty(),
        "columns {start}..{end} of a different line are not this symbol, got {collided:?}",
        start = definition.start,
        end = definition.end,
    );

    let checkout_on_the_left = wash_fills_indexed(
        path,
        enum_line_text,
        enum_line,
        &marks,
        Some((enum_line_text, enum_line + 40)),
        &index,
    );
    assert_eq!(
        checkout_on_the_left.len(),
        2,
        "a left pane that is the indexed line stays washed, and the other pane borrows it, got {checkout_on_the_left:?}"
    );

    let shifted_number = enum_line + 19;
    assert_ne!(
        index.line_text(path, shifted_number),
        Some(enum_line_text),
        "the Before pane's number is not the indexed line"
    );
    let both = wash_fills_indexed(
        path,
        enum_line_text,
        shifted_number,
        &marks,
        Some((enum_line_text, enum_line)),
        &index,
    );
    assert_eq!(
        both.len(),
        2,
        "both panes of the indexed line stay washed, got {both:?}"
    );
}

const DOC_COMMENT_TEST_SOURCE: &str = "\
/// Pane a diff click should fill. `split` is the side-by-side code view.
/// `side` 0 is the left pane. A context line updates the current commit only.
pub(super) fn inspection_source_for_span(split: bool, side: u8) -> u8 {
    if split {
        return side;
    }
    let _ = \"split\";
    let _ = r#\"split\"#;
    // split in a comment
    let kept = split;
    kept
}

/// split evenly, so neither pane collapses.
fn stacked_upper_height(total: f32, ratio: f32) -> f32 {
    total * ratio
}

/// `split` is the divider position.
fn stacked_rects(area: i32) -> i32 {
    let split = area;
    split
}

/// `split` is the pair.
struct Pair;

fn after_struct(split: bool) -> bool {
    split
}

/// `flag` is set.
#[allow(dead_code)]
fn flagged(flag: bool) -> bool {
    flag
}

fn inner_doc(split: bool) -> bool {
    //! `split` selects the pane.
    split
}

/// `split` is shadowed.
fn shadowed(split: bool) -> i32 {
    let split = 1;
    split
}
";

fn marks_at_source_line(
    index: &crate::symbols::SymbolIndex,
    source: &str,
    line: &str,
    name: &str,
) -> Vec<crate::symbols::SymbolMark> {
    let line_no = line_number(source, line);
    let text = source
        .lines()
        .nth(crate::idx(line_no).saturating_sub(1))
        .unwrap_or("");
    let col = u32::try_from(text.find(name).unwrap_or(0)).unwrap();
    index.occurrence_marks("src/pane.rs", line_no, col, name)
}

#[test]
fn doc_comment_mention_marks_that_parameter_and_not_another_split() {
    let source = DOC_COMMENT_TEST_SOURCE;
    let dir = crate::test_support::TempDir::with_files("occ-doc", &[("src/pane.rs", source)]);
    let index = crate::symbols::index_repo(&dir);
    let at = |line: &str, name: &str| marks_at_source_line(&index, source, line, name);
    let doc = "/// Pane a diff click should fill. `split` is the side-by-side code view.";
    let signature = "pub(super) fn inspection_source_for_span(split: bool, side: u8) -> u8 {";
    let use_split = "    if split {";
    let kept = "    let kept = split;";
    let string_line = "    let _ = \"split\";";
    let raw_line = "    let _ = r#\"split\"#;";
    let comment = "    // split in a comment";
    let evenly = "/// split evenly, so neither pane collapses.";
    let other_let = "    let split = area;";
    let other_use = "    split";
    let struct_doc = "/// `split` is the pair.";
    let inner = "    //! `split` selects the pane.";
    let shadow_doc = "/// `split` is shadowed.";

    let from_doc = at(doc, "split");
    let got = marked_text(source, &from_doc);
    let param_line = line_number(source, signature);
    let use_line = line_number(source, use_split);
    let kept_line = line_number(source, kept);
    assert!(got.contains(&(param_line, "split".to_owned())));
    assert!(got.contains(&(use_line, "split".to_owned())));
    assert!(got.contains(&(kept_line, "split".to_owned())));
    assert_eq!(got.len(), 3, "only that binding, got {got:?}");
    assert_eq!(from_doc, at(signature, "split"));
    assert_eq!(from_doc, at(use_split, "split"));
    assert_eq!(from_doc, at(kept, "split"));

    let absent = [
        line_number(source, string_line),
        line_number(source, raw_line),
        line_number(source, comment),
        line_number(source, evenly),
        line_number(source, other_let),
        line_number(source, other_use),
        line_number(source, struct_doc),
        line_number(source, "fn after_struct(split: bool) -> bool {"),
        line_number(source, shadow_doc),
        line_number(source, inner),
    ];
    assert!(got.iter().all(|(line, _)| !absent.contains(line)));
    for skipped in [
        string_line,
        raw_line,
        comment,
        evenly,
        struct_doc,
        shadow_doc,
    ] {
        assert!(at(skipped, "split").is_empty(), "{skipped}");
    }
    assert_secondary_doc_comment_bindings(&index, source, param_line, use_line, kept_line);
    assert_doc_comment_washes(source, use_split, use_line, &from_doc);
}

fn assert_secondary_doc_comment_bindings(
    index: &crate::symbols::SymbolIndex,
    source: &str,
    param_line: u32,
    use_line: u32,
    kept_line: u32,
) {
    let at = |line: &str, name: &str| marks_at_source_line(index, source, line, name);
    let side_doc = "/// `side` 0 is the left pane. A context line updates the current commit only.";
    let other_doc = "/// `split` is the divider position.";
    let other_let = "    let split = area;";
    let other_use = "    split";
    let flag_doc = "/// `flag` is set.";
    let inner = "    //! `split` selects the pane.";

    let side = marked_text(source, &at(side_doc, "side"));
    assert!(side.contains(&(param_line, "side".to_owned())));
    assert!(side.contains(&(
        line_number(source, "        return side;"),
        "side".to_owned(),
    )));
    assert!(side.iter().all(|(_, text)| text == "side"));
    assert!(
        side.iter()
            .all(|(line, _)| *line != use_line && *line != kept_line)
    );

    let other = marked_text(source, &at(other_let, "split"));
    assert_eq!(at(other_doc, "split"), at(other_let, "split"));
    assert!(other.contains(&(line_number(source, other_let), "split".to_owned())));
    assert!(other.contains(&(line_number(source, other_use), "split".to_owned())));
    assert_eq!(other.len(), 2);
    assert!(
        other
            .iter()
            .all(|(line, _)| *line != param_line && *line != use_line)
    );

    assert_eq!(marked_text(source, &at(flag_doc, "flag")).len(), 2);
    let inner_marks = marked_text(source, &at(inner, "split"));
    assert_eq!(inner_marks.len(), 2);
    assert!(
        inner_marks
            .iter()
            .all(|(line, _)| *line != param_line && *line != use_line)
    );
}

fn assert_doc_comment_washes(
    source: &str,
    use_split: &str,
    use_line: u32,
    from_doc: &[crate::symbols::SymbolMark],
) {
    let string_line = "    let _ = \"split\";";
    let comment = "    // split in a comment";
    let other_let = "    let split = area;";
    let quiet = wash_fills(use_split, use_line, from_doc, None);
    assert_eq!(quiet.len(), 1, "the use is washed");
    assert!(quiet[0].0.a() >= 90 && quiet[0].0.a() < super::selection::selection_fill().a());
    for skipped in [string_line, comment, other_let] {
        assert!(
            wash_fills(skipped, line_number(source, skipped), from_doc, None).is_empty(),
            "{skipped}"
        );
    }
}

fn line_number(source: &str, line: &str) -> u32 {
    let at = source
        .find(line)
        .unwrap_or_else(|| panic!("missing {line}"));
    u32::try_from(source[..at].bytes().filter(|byte| *byte == b'\n').count()).unwrap() + 1
}

fn marked_text(source: &str, marks: &[crate::symbols::SymbolMark]) -> Vec<(u32, String)> {
    marks
        .iter()
        .map(|mark| {
            let line = source
                .lines()
                .nth(crate::idx(mark.line).saturating_sub(1))
                .unwrap_or("");
            let slice: String = line
                .chars()
                .skip(mark.start)
                .take(mark.end.saturating_sub(mark.start))
                .collect();
            (mark.line, slice)
        })
        .collect()
}

fn wash_frames(text: &str, line: u32, marks: &[crate::symbols::SymbolMark]) -> usize {
    let ctx = egui::Context::default();
    let mut frames = 0;
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 200.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui.ctx().set_visuals(egui::Visuals::dark());
            let spans = [super::Span {
                kind: None,
                no: Some(line),
                text,
                nav_line: Some(line),
                tokens: &[],
            }];
            paint_marked_row(ui, "src/marks.rs", &spans, marks, None);
        },
    );
    for clipped in &output.shapes {
        frames += frame_strokes(&clipped.shape);
    }
    output.drop_without_applying_deltas();
    frames
}

fn frame_strokes(shape: &egui::Shape) -> usize {
    match shape {
        egui::Shape::Rect(rect) if rect.stroke.width >= 1.0 => 1,
        egui::Shape::Vec(list) => list.iter().map(frame_strokes).sum(),
        _ => 0,
    }
}

/// `(fill, height)` of token washes `paint_row` drew for this line.
/// `twin` is the other side of a split row: `(text, line)`.
fn wash_fills(
    text: &str,
    line: u32,
    marks: &[crate::symbols::SymbolMark],
    twin: Option<(&str, u32)>,
) -> Vec<(egui::Color32, f32)> {
    let ctx = egui::Context::default();
    let mut fills = Vec::new();
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 200.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui.ctx().set_visuals(egui::Visuals::dark());
            let spans = if let Some((other, other_line)) = twin {
                vec![
                    super::Span {
                        kind: Some(crate::diff::LineKind::Context),
                        no: Some(line),
                        text,
                        nav_line: Some(line),
                        tokens: &[],
                    },
                    super::Span {
                        kind: Some(crate::diff::LineKind::Context),
                        no: Some(other_line),
                        text: other,
                        nav_line: Some(other_line),
                        tokens: &[],
                    },
                ]
            } else {
                vec![super::Span {
                    kind: None,
                    no: Some(line),
                    text,
                    nav_line: Some(line),
                    tokens: &[],
                }]
            };
            paint_marked_row(ui, "src/marks.rs", &spans, marks, None);
        },
    );
    for clipped in &output.shapes {
        push_fills(&clipped.shape, &mut fills);
    }
    output.drop_without_applying_deltas();
    fills
}

/// Same as [`wash_fills`], matching marks against `index` line text.
fn wash_fills_indexed(
    file: &str,
    text: &str,
    line: u32,
    marks: &[crate::symbols::SymbolMark],
    twin: Option<(&str, u32)>,
    index: &crate::symbols::SymbolIndex,
) -> Vec<(egui::Color32, f32)> {
    let ctx = egui::Context::default();
    let mut fills = Vec::new();
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 200.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui.ctx().set_visuals(egui::Visuals::dark());
            let spans = if let Some((other, other_line)) = twin {
                vec![
                    super::Span {
                        kind: Some(crate::diff::LineKind::Context),
                        no: Some(line),
                        text,
                        nav_line: Some(line),
                        tokens: &[],
                    },
                    super::Span {
                        kind: Some(crate::diff::LineKind::Context),
                        no: Some(other_line),
                        text: other,
                        nav_line: Some(other_line),
                        tokens: &[],
                    },
                ]
            } else {
                vec![super::Span {
                    kind: None,
                    no: Some(line),
                    text,
                    nav_line: Some(line),
                    tokens: &[],
                }]
            };
            paint_marked_row(ui, file, &spans, marks, Some(index));
        },
    );
    for clipped in &output.shapes {
        push_fills(&clipped.shape, &mut fills);
    }
    output.drop_without_applying_deltas();
    fills
}

fn paint_marked_row(
    ui: &mut egui::Ui,
    file: &str,
    spans: &[super::Span<'_>],
    marks: &[crate::symbols::SymbolMark],
    index: Option<&crate::symbols::SymbolIndex>,
) {
    let mut code = crate::ui::CodeState::default();
    let mut draft = None;
    let mut edit_id = None;
    let mut draft_scroll = false;
    let mut draft_focus = false;
    let mut find_frame = None;
    let mut open_deletion = None;
    let mut deletion_popup = None;
    let mut env = super::PaintEnv {
        edits: None,
        code: &mut code,
        pointer: super::pointer::pointer_frame(ui.ctx()),
        line: None,
        line_side: None,
        index,
        before_index: None,
        before_path: None,
        tab_id: 1,
        occurrence: None,
        mark_pane: None,
        symbol_marks: marks,
        pin_washes: &[],
        pins: &[],
        gutter_span: None,
        pulse: 0.0,
        nav_line_pulse: None,
        nav_split_focus: None,
        zen_cursor: None,
        nav_hunk: None,
        scroll: None,
        before_pane_width_share: 0.5,
        split_reveal: 1.0,
        find_hits: &[],
        find_active: None,
        find_frame: &mut find_frame,
        gutter_extra: 0.0,
        open_deletion: &mut open_deletion,
        deletion_popup: &mut deletion_popup,
        annotations: crate::ui::inline_annotations::InlineAnnotationUi {
            threads: &mut crate::ui::inline_annotations::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[],
            draft: &mut draft,
            edit_id: &mut edit_id,
            draft_scroll: &mut draft_scroll,
            draft_focus: &mut draft_focus,
        },
        hover_bar: None,
        find_bar: None,
        prior_viewport: None,
        active_hunk_line: 0,
        hunk_flash: 0.0,
        line_wrap: super::LineWrap::Scroll,
        wrap: super::wrap::WrapPlan::scroll(),
        metrics: crate::ui::appearance::CodeMetrics::default(),
    };
    super::row::paint_row(ui, file, 0, spans, super::ROW_H, &mut env);
}

#[test]
fn keep_highlight_colors_share_one_row_and_the_clear_icon_is_last() {
    let ctx = egui::Context::default();
    let mut boxes = Vec::new();
    let mut clear_x = None;
    let mut heading_y = None;
    let mut menu_width = 0.0;
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 200.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui.ctx().set_visuals(egui::Visuals::dark());
            // A fresh menu measures itself inside the default 600px area. Justified buttons
            // then keep whatever width that pass reports, so the color row must not claim it.
            ui.scope_builder(
                egui::UiBuilder::new()
                    .sizing_pass()
                    .max_rect(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600.0, 400.0),
                    ))
                    .layout(egui::Layout::top_down_justified(egui::Align::Min)),
                |ui| {
                    let _ = ui.button("Call path to here");
                    ui.separator();
                    let _ = super::row::paint_pin_row(ui, Some(crate::ui::PinColor::Amber));
                    menu_width = ui.min_rect().width();
                },
            );
        },
    );
    let clear = super::super::kit::phosphor_icon("x")
        .map_or_else(|| "×".to_owned(), |(glyph, _)| glyph.to_string());
    for clipped in &output.shapes {
        collect_pin_row(
            &clipped.shape,
            &clear,
            &mut boxes,
            &mut clear_x,
            &mut heading_y,
        );
    }
    output.drop_without_applying_deltas();
    assert_eq!(
        boxes.len(),
        crate::ui::PinColor::ALL.len(),
        "every color is on the row"
    );
    for rect in &boxes {
        assert!(
            (rect.width() - rect.height()).abs() < 1.0 && rect.width() < 24.0,
            "a color is a box, got {rect:?}"
        );
    }
    let min_y = boxes
        .iter()
        .map(|rect| rect.center().y)
        .fold(f32::MAX, f32::min);
    let max_y = boxes
        .iter()
        .map(|rect| rect.center().y)
        .fold(f32::MIN, f32::max);
    assert!(
        max_y - min_y < 2.0,
        "the colors sit on one horizontal row, got {boxes:?}"
    );
    let heading_y = heading_y.expect("Keep highlight is above the boxes");
    assert!(
        heading_y < min_y - 4.0,
        "the heading is on the line above the boxes, got {heading_y} vs {min_y}"
    );
    let mut xs: Vec<f32> = boxes.iter().map(|rect| rect.center().x).collect();
    xs.sort_by(|left, right| left.partial_cmp(right).unwrap());
    for pair in xs.windows(2) {
        assert!(
            pair[1] > pair[0] + 8.0,
            "each color is to the right of the previous, got {xs:?}"
        );
    }
    let clear_x = clear_x.expect("the row ends with a clear icon");
    let last_right = boxes.iter().map(egui::Rect::right).fold(0.0, f32::max);
    assert!(
        clear_x > xs[xs.len() - 1],
        "the clear icon is to the right of every color, got {clear_x} vs {xs:?}"
    );
    assert!(
        clear_x - last_right < 28.0,
        "the clear icon sits beside the boxes, got a gap of {}",
        clear_x - last_right
    );
    assert!(
        last_right < 400.0,
        "the color row stays within the menu, got {last_right}"
    );
    assert!(
        menu_width < 320.0,
        "the menu hugs the color row instead of the default 600px area, got {menu_width}"
    );
}

fn collect_pin_row(
    shape: &egui::Shape,
    clear: &str,
    boxes: &mut Vec<egui::Rect>,
    clear_x: &mut Option<f32>,
    heading_y: &mut Option<f32>,
) {
    match shape {
        egui::Shape::Rect(rect)
            if crate::ui::PinColor::ALL
                .iter()
                .any(|color| color.solid() == rect.fill) =>
        {
            boxes.push(rect.rect);
        }
        egui::Shape::Text(text) if text.galley.text() == "Keep highlight" => {
            let y = text.pos.y;
            *heading_y = Some(heading_y.map_or(y, |prior| prior.min(y)));
        }
        egui::Shape::Text(text) if text.galley.text() == clear => {
            let x = text.pos.x;
            *clear_x = Some(clear_x.map_or(x, |prior| prior.max(x)));
        }
        egui::Shape::Vec(list) => {
            for shape in list {
                collect_pin_row(shape, clear, boxes, clear_x, heading_y);
            }
        }
        _ => {}
    }
}

fn push_fills(shape: &egui::Shape, out: &mut Vec<(egui::Color32, f32)>) {
    match shape {
        egui::Shape::Rect(rect) if rect.fill.a() > 0 => {
            out.push((rect.fill, rect.rect.height()));
        }
        egui::Shape::Vec(list) => {
            for shape in list {
                push_fills(shape, out);
            }
        }
        _ => {}
    }
}

#[test]
fn split_left_context_lines_use_before_side_after_line_shift() {
    let old = "\
use std::path::Path;

/// Read a file.
pub fn read_file(path: &Path) -> bool {
    let old_val = 1;
    old_val > 0
}
";
    let new = "\
use std::path::Path;
use std::sync::Arc;

/// Read a file.
pub fn read_file(path: &Path) -> bool {
    let new_val = 2;
    new_val > 0
}
";
    let diff = "\
@@ -1,7 +1,8 @@
 use std::path::Path;
+use std::sync::Arc;
 
 /// Read a file.
 pub fn read_file(path: &Path) -> bool {
-    let old_val = 1;
-    old_val > 0
+    let new_val = 2;
+    new_val > 0
 }
";
    let old_hl = crate::highlight::highlight_source("src/lib.rs", old).expect("old rust highlight");
    let new_hl = crate::highlight::highlight_source("src/lib.rs", new).expect("new rust highlight");
    let parsed = crate::diff::parse_unified(diff);

    // Line 4 on the left (`pub fn read_file(...)`) sits at line 5 on the right.
    // Line 4 on the right is `/// Read a file.`, so indexing `after_highlights` with
    // `left_no = 4` would color the function signature as a comment.
    let fn_row = parsed
        .rows
        .iter()
        .find(|row| {
            row.left_text
                .as_deref()
                .is_some_and(|text| text.starts_with("pub fn read_file"))
        })
        .expect("context row for read_file");
    assert_eq!(fn_row.left_no, Some(4));
    assert_eq!(fn_row.right_no, Some(5));

    let [left, right] = super::split_spans(fn_row, Some(&new_hl), Some(&old_hl));
    assert_eq!(left.tokens, super::line_tokens(Some(&old_hl), Some(4)));
    assert_eq!(right.tokens, super::line_tokens(Some(&new_hl), Some(5)));
    assert_eq!(left.nav_line, Some(4));
    assert_eq!(right.nav_line, Some(5));
    assert_eq!(left.tokens, right.tokens);
    assert!(
        left.tokens
            .iter()
            .any(|span| span.kind == crate::highlight::TokenKind::Function),
        "left context row should highlight `read_file` as a function, got {:?}",
        left.tokens
    );

    // When before_highlights is unavailable (for example, a renamed file), a left context
    // row still falls back to after_highlights at right_no rather than left_no.
    let [left_fallback, right_fallback] = super::split_spans(fn_row, Some(&new_hl), None);
    assert_eq!(left_fallback.tokens, right_fallback.tokens);

    // Removed and added lines keep their respective sides.
    let changed_row = parsed
        .rows
        .iter()
        .find(|row| row.left_kind == Some(crate::diff::LineKind::Removed))
        .expect("removed/added row");
    let [removed, added] = super::split_spans(changed_row, Some(&new_hl), Some(&old_hl));
    assert_eq!(
        removed.tokens,
        super::line_tokens(Some(&old_hl), changed_row.left_no)
    );
    assert_eq!(
        added.tokens,
        super::line_tokens(Some(&new_hl), changed_row.right_no)
    );
}

#[test]
fn diff_cache_matches_fresh_models_and_viewer_layout_reuses_cache_across_frames() {
    let diff = "\
@@ -1,5 +1,4 @@ fn demo()
 keep_one
-removed_one
-removed_two
+added_one
 keep_two
";
    let parsed = crate::diff::parse_unified(diff);
    let center = crate::ui::SourceDocument::diff(
        "src/demo.rs".to_owned(),
        parsed.clone(),
        crate::ui::DiffOrigin::Gitoxide,
    );
    let crate::ui::SourceDocument::Diff { cache, .. } = &center else {
        panic!("expected SourceDocument::Diff");
    };
    assert_eq!(cache.hunk_marks, crate::diff::hunk_marks(&parsed.lines));
    let fresh_unified = crate::diff::unified_model(&parsed.lines);
    assert_eq!(cache.unified, fresh_unified);
    assert_eq!(cache.unified.max_row_marks, 1);
    assert_eq!(cache.unified.max_deleted_run, 2);
    assert_eq!(
        cache.mapped_unified,
        crate::ui::viewer::map_unified_model(&fresh_unified)
    );
    assert_eq!(
        cache.mapped_split,
        crate::ui::viewer::map_split(&parsed.rows)
    );

    let mut app = open_file_app();
    app.session.as_mut().expect("session").center = center;
    app.diff_mode = crate::ui::DiffMode::Unified;

    let ctx = egui::Context::default();
    let paint = |app: &mut crate::ui::ReviewApp| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_open_file(app, ui);
        });
        output.textures_delta.clear();
    };

    paint(&mut app);
    let first = std::sync::Arc::clone(&app.code.viewer_layout.as_ref().expect("cached").layout);

    // Steady frame reuses the exact cached Arc<ViewerLayout>.
    paint(&mut app);
    let second = std::sync::Arc::clone(&app.code.viewer_layout.as_ref().expect("cached").layout);
    assert!(std::sync::Arc::ptr_eq(&first, &second));

    // Switching diff mode invalidates the layout cache.
    app.diff_mode = crate::ui::DiffMode::Split;
    paint(&mut app);
    let split = std::sync::Arc::clone(&app.code.viewer_layout.as_ref().expect("cached").layout);
    assert!(!std::sync::Arc::ptr_eq(&second, &split));

    // Steady split frame hits the cache again.
    paint(&mut app);
    let split_again =
        std::sync::Arc::clone(&app.code.viewer_layout.as_ref().expect("cached").layout);
    assert!(std::sync::Arc::ptr_eq(&split, &split_again));

    // Adding a note on the file invalidates the layout cache.
    app.comments
        .push(crate::ui::fixtures::note("src/demo.rs", 1, 1, "check this"));
    paint(&mut app);
    let with_note = std::sync::Arc::clone(&app.code.viewer_layout.as_ref().expect("cached").layout);
    assert!(!std::sync::Arc::ptr_eq(&split_again, &with_note));

    // Loading a new center invalidates the layout cache even for the same path.
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::file(
        "src/demo.rs".to_owned(),
        vec!["line one".to_owned(), "line two".to_owned()],
        crate::ui::FileExtent::Full,
    );
    paint(&mut app);
    let file_layout =
        std::sync::Arc::clone(&app.code.viewer_layout.as_ref().expect("cached").layout);
    assert!(!std::sync::Arc::ptr_eq(&with_note, &file_layout));
}

#[test]
fn a_left_scope_flash_stays_on_the_base_gutter_line() {
    // The function's Before line is 4 and its After line is 5. The comment
    // above it is After line 4. A left click must light the function.
    let function = [
        context_span(4, 5, "pub fn read_file() {"),
        context_span(5, 5, "pub fn read_file() {"),
    ];
    let left_flash = pulse_strokes(&function, Some((Some(0), 4, 1.0)), None, None);
    assert!(
        left_flash.iter().any(|rect| rect.center().x < 400.0),
        "the left pane flashes Before line 4, got {left_flash:?}"
    );
    assert!(
        left_flash.iter().all(|rect| rect.center().x < 400.0),
        "the right pane does not flash the base line, got {left_flash:?}"
    );

    let comment = [
        context_span(3, 4, "/// Read a file."),
        context_span(4, 4, "/// Read a file."),
    ];
    let comment_flash = pulse_strokes(&comment, Some((Some(0), 4, 1.0)), None, None);
    assert_eq!(
        comment_flash,
        Vec::<egui::Rect>::new(),
        "the After line 4 is not the left definition"
    );

    let outline = pulse_strokes(&function, None, Some(4), Some(0));
    assert!(
        outline.iter().any(|rect| rect.center().x < 400.0),
        "the lasting outline stays on the left definition, got {outline:?}"
    );
    assert!(
        outline.iter().all(|rect| rect.center().x < 400.0),
        "the lasting outline does not sit on the right pane, got {outline:?}"
    );

    let right_flash = pulse_strokes(&function, Some((Some(1), 5, 1.0)), None, None);
    assert!(
        right_flash.iter().any(|rect| rect.center().x > 400.0),
        "the right pane flashes After line 5, got {right_flash:?}"
    );
    assert!(
        right_flash.iter().all(|rect| rect.center().x > 400.0),
        "the left pane does not flash the After line, got {right_flash:?}"
    );
}

fn context_span(gutter: u32, review: u32, text: &str) -> super::Span<'_> {
    super::Span {
        kind: Some(crate::diff::LineKind::Context),
        no: Some(gutter),
        text,
        nav_line: Some(review),
        tokens: &[],
    }
}

fn pulse_strokes(
    spans: &[super::Span<'_>],
    nav_line_pulse: Option<(Option<u8>, u32, f32)>,
    line: Option<u32>,
    line_side: Option<u8>,
) -> Vec<egui::Rect> {
    let ctx = egui::Context::default();
    let mut strokes = Vec::new();
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 80.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui.ctx().set_visuals(egui::Visuals::dark());
            paint_with_pulse(ui, spans, nav_line_pulse, line, line_side);
        },
    );
    for clipped in &output.shapes {
        push_strokes(&clipped.shape, &mut strokes);
    }
    output.drop_without_applying_deltas();
    strokes
}

fn push_strokes(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
    match shape {
        egui::Shape::Rect(rect) if rect.stroke.width >= 1.5 => out.push(rect.rect),
        egui::Shape::Vec(list) => {
            for shape in list {
                push_strokes(shape, out);
            }
        }
        _ => {}
    }
}

fn paint_with_pulse(
    ui: &mut egui::Ui,
    spans: &[super::Span<'_>],
    nav_line_pulse: Option<(Option<u8>, u32, f32)>,
    line: Option<u32>,
    line_side: Option<u8>,
) {
    with_paint_env(ui, |ui, env| {
        env.line = line;
        env.line_side = line_side;
        env.nav_line_pulse = nav_line_pulse;
        super::row::paint_row(ui, "src/lib.rs", 0, spans, super::ROW_H, env);
    });
}

fn with_paint_env(ui: &mut egui::Ui, paint: impl FnOnce(&mut egui::Ui, &mut super::PaintEnv<'_>)) {
    let mut code = crate::ui::CodeState::default();
    let mut draft = None;
    let mut edit_id = None;
    let mut draft_scroll = false;
    let mut draft_focus = false;
    let mut find_frame = None;
    let mut open_deletion = None;
    let mut deletion_popup = None;
    let mut env = super::PaintEnv {
        edits: None,
        code: &mut code,
        pointer: super::pointer::pointer_frame(ui.ctx()),
        line: None,
        line_side: None,
        index: None,
        before_index: None,
        before_path: None,
        tab_id: 1,
        occurrence: None,
        mark_pane: None,
        symbol_marks: &[],
        pin_washes: &[],
        pins: &[],
        gutter_span: None,
        pulse: 0.0,
        nav_line_pulse: None,
        nav_split_focus: None,
        zen_cursor: None,
        nav_hunk: None,
        scroll: None,
        before_pane_width_share: 0.5,
        split_reveal: 1.0,
        find_hits: &[],
        find_active: None,
        find_frame: &mut find_frame,
        gutter_extra: 0.0,
        open_deletion: &mut open_deletion,
        deletion_popup: &mut deletion_popup,
        annotations: crate::ui::inline_annotations::InlineAnnotationUi {
            threads: &mut crate::ui::inline_annotations::Threads::default(),
            mapped: None,
            avatar: &|_| None,
            comments: &[],
            draft: &mut draft,
            edit_id: &mut edit_id,
            draft_scroll: &mut draft_scroll,
            draft_focus: &mut draft_focus,
        },
        hover_bar: None,
        find_bar: None,
        prior_viewport: None,
        active_hunk_line: 0,
        hunk_flash: 0.0,
        line_wrap: super::LineWrap::Scroll,
        wrap: super::wrap::WrapPlan::scroll(),
        metrics: crate::ui::appearance::CodeMetrics::default(),
    };
    paint(ui, &mut env);
}

#[test]
fn split_highlight_matches_only_active_pane_and_unified_matches_single_pane() {
    use super::row::line_highlight_matches;
    use crate::diff::DiffLayout;

    // Right pane active (Some(1)): highlights right line 8 only, never left line 8.
    assert!(
        line_highlight_matches(DiffLayout::Split, 1, Some(8), Some(1), Some(8)),
        "right pane should highlight matching line when right side is active"
    );
    assert!(
        !line_highlight_matches(DiffLayout::Split, 0, Some(8), Some(1), Some(8)),
        "left pane must not highlight line 8 when right side is active"
    );

    // Left pane active (Some(0)): highlights left line 5 only, never right line 5.
    assert!(
        line_highlight_matches(DiffLayout::Split, 0, Some(5), Some(0), Some(5)),
        "left pane should highlight matching line when left side is active"
    );
    assert!(
        !line_highlight_matches(DiffLayout::Split, 1, Some(5), Some(0), Some(5)),
        "right pane must not highlight line 5 when left side is active"
    );

    // Unspecified side defaults to the right (review) pane in split mode.
    assert!(
        line_highlight_matches(DiffLayout::Split, 1, Some(4), None, Some(4)),
        "unspecified side in split mode defaults to After pane"
    );
    assert!(
        !line_highlight_matches(DiffLayout::Split, 0, Some(4), None, Some(4)),
        "unspecified side in split mode must not highlight Before pane"
    );

    // Unified / single-pane views ignore split side targeting.
    assert!(
        line_highlight_matches(DiffLayout::Unified, 0, Some(8), Some(1), Some(8)),
        "unified view highlights matching line regardless of side hint"
    );
    assert!(
        line_highlight_matches(DiffLayout::Unified, 0, Some(8), None, Some(8)),
        "unified view highlights matching line with no side hint"
    );
}

#[test]
fn explicit_reference_side_wins_even_when_both_lines_contain_the_name() {
    let parsed = crate::diff::parse_unified("@@ -1 +1 @@\n-é call()\n+    call()\n");
    let unified = crate::diff::unified_model(&parsed.lines);
    let row = parsed
        .rows
        .iter()
        .position(|row| row.left_no == Some(1))
        .unwrap();
    assert_eq!(parsed.rows[row].right_no, Some(1));
    for (side, start) in [(0, 2), (1, 4)] {
        let selected = super::selection::jump_caret(
            &parsed,
            &unified,
            crate::ui::DiffMode::Split,
            row,
            "call",
            Some((start, start + 4)),
            Some(side),
        );
        assert_eq!(selected.display_pane.index(), side);
        assert_eq!(selected.anchor.col, start);
        assert_eq!(selected.head.col, start + 4);
    }
    assert!(
        super::diff_row_for_side_line(&parsed, &unified, 1, crate::ui::DiffMode::Unified, Some(0),)
            .is_none(),
        "a deleted line cannot select its replacement"
    );
}

#[test]
fn diff_row_for_side_line_is_strict_per_split_pane() {
    let diff = "\
@@ -1,2 +1,5 @@
 keep
+add 2
+add 3
+add 4
 tail
";
    let parsed = crate::diff::parse_unified(diff);
    let unified = crate::diff::unified_model(&parsed.lines);
    // Line 5 exists only on the right side (left ends at line 2).
    assert_eq!(
        super::diff_row_for_side_line(&parsed, &unified, 5, crate::ui::DiffMode::Split, Some(1)),
        Some(5)
    );
    assert_eq!(
        super::diff_row_for_side_line(&parsed, &unified, 5, crate::ui::DiffMode::Split, Some(0)),
        None
    );
    // Unspecified preferred_side retains fallback behavior.
    assert_eq!(
        super::diff_row_for_side_line(&parsed, &unified, 5, crate::ui::DiffMode::Split, None),
        Some(5)
    );
}

fn wait_for_minimap(app: &mut crate::ui::ReviewApp, ctx: &egui::Context) {
    app.sync_minimap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while app.code.minimap.wait.is_some() && std::time::Instant::now() < deadline {
        app.poll_minimap(ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn paint_center_cmds(
    app: &mut crate::ui::ReviewApp,
    ctx: &egui::Context,
    screen: egui::Rect,
    events: Vec<egui::Event>,
    time: f64,
) -> Vec<crate::ui::Cmd> {
    let mut cmds = Vec::new();
    let out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen),
            time: Some(time),
            events,
            ..Default::default()
        },
        |ui| {
            let mut mode = app.diff_mode;

            let tab_id = app.tabs.active().id;
            let hunk_at = app.hunk_at;
            let ratio = app.before_pane_width_share;
            super::paint_center(
                ui,
                &mut crate::ui::tab_bar::HistoryControls::default(),
                super::DocumentPaint {
                    session: app.session.as_ref(),
                    mode: &mut mode,
                    scroll: None,
                    pulse: 0.0,
                    nav_line_pulse: None,
                    nav_split_focus: None,
                    zen_cursor: None,
                    zen_level: None,
                    code: &mut app.code,
                    before_pane_width_share: ratio,
                    cmds: &mut cmds,
                    tab_id,
                    occurrence: None,
                    mark_pane: None,
                    symbol_marks: &[],
                    pin_washes: &[],
                    pins: &[],
                    gutter_span: None,
                    hunk_at,
                    hunk_index: app.hunk_index,
                    search: &mut app.search,
                    find_active: None,
                    open_deletion: &mut app.open_deletion,
                    deletion_popup: &mut app.deletion_popup,
                    annotations: crate::ui::inline_annotations::InlineAnnotationUi {
                        threads: &mut crate::ui::inline_annotations::Threads::default(),
                        mapped: None,
                        avatar: &|_| None,
                        comments: &app.comments,
                        draft: &mut app.draft,
                        edit_id: &mut app.inline_editor_id,
                        draft_scroll: &mut app.inline_draft_flags.draft_scroll,
                        draft_focus: &mut app.inline_draft_flags.draft_focus,
                    },
                    hover_bar: None,
                    chrome: super::DocumentChrome::Full,
                    line_wrap: app.line_wrap,
                },
            );
        },
    );
    out.drop_without_applying_deltas();
    cmds
}

#[test]
fn minimap_renders_next_to_scrollbar_and_clicking_hunk_jumps_in_unified_and_split() {
    use std::fmt::Write as _;
    let mut diff = String::from("@@ -1,60 +1,60 @@\n");
    for i in 0..10 {
        let _ = writeln!(diff, " head {i}");
    }
    diff.push_str("-removed_alpha\n-removed_beta\n");
    for i in 0..30 {
        let _ = writeln!(diff, " middle {i}");
    }
    diff.push_str("+added_alpha\n+added_beta\n");
    for i in 0..18 {
        let _ = writeln!(diff, " tail {i}");
    }

    let mut app = crate::ui::ReviewApp::new(None);
    let mut session = crate::ui::fixtures::file_session(
        std::path::PathBuf::from("/tmp/reviewable-minimap-e2e"),
        crate::symbols::SymbolIndex::default(),
        "src/lib.rs",
        "fn main() {}\n",
    );
    session.center = crate::ui::SourceDocument::diff(
        "src/lib.rs".to_owned(),
        crate::diff::parse_unified(&diff),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.session = Some(session);

    let ctx = egui::Context::default();
    ctx.set_visuals(egui::Visuals::dark());
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 500.0));

    // 1. Unified mode: wait for async mini-map generation, check placement right of viewport.
    app.diff_mode = crate::ui::DiffMode::Unified;
    wait_for_minimap(&mut app, &ctx);
    let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), 0.1);
    let unified_vp = app.code.viewport.expect("unified code viewport");
    let single_w = crate::ui::minimap::widget_width(crate::ui::minimap::MinimapMode::Single);
    assert!(
        screen.right() - unified_vp.right() >= single_w - 1.0,
        "minimap must sit to the right of the code viewport/scrollbar"
    );

    // 2. Sample the opening and then the resting pair before clicking.
    app.diff_mode = crate::ui::DiffMode::Split;
    wait_for_minimap(&mut app, &ctx);
    let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), 0.2);
    let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), 0.7);
    let split_vp = app.code.viewport.expect("split code viewport");
    let split_w = crate::ui::minimap::widget_width(crate::ui::minimap::MinimapMode::Split);
    assert!(
        screen.right() - split_vp.right() >= split_w - 1.0,
        "split minimap must reserve room for two bars on the right"
    );
    assert!(split_vp.right() < unified_vp.right());

    // Click the left (delete) bar near the top hunk (rows ~10..12 out of 62).
    let rail_left = screen.right() - split_w;
    let content_h = (62.0_f32 * 3.0).min((split_vp.height() - 4.0).max(1.0));
    let left_hunk_pos = egui::pos2(
        rail_left + 18.0,
        split_vp.top() + 2.0 + content_h * (11.0 / 62.0),
    );
    let cmds = paint_center_cmds(
        &mut app,
        &ctx,
        screen,
        vec![
            egui::Event::PointerMoved(left_hunk_pos),
            egui::Event::PointerButton {
                pos: left_hunk_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: left_hunk_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        0.8,
    );
    assert!(
        cmds.iter()
            .any(|cmd| matches!(cmd, crate::ui::Cmd::RevealHunk { .. })),
        "clicking a hunk on the split mini-map must emit RevealHunk, got {} commands",
        cmds.len()
    );
    for cmd in cmds {
        app.apply(cmd);
    }
    assert!(app.hunk_at > 0);
    assert!(app.session.as_ref().and_then(|s| s.scroll_row).is_some());
}

#[test]
fn minimap_last_hunk_is_clickable_above_document_modes() {
    use crate::ui::{Cmd, DiffMode};
    let diff = format!(
        "@@ -1,190 +1,200 @@\n{}{}",
        " context\n".repeat(190),
        "+added\n".repeat(10)
    );
    let mut app = crate::ui::ReviewApp::new(None);
    let mut session = crate::ui::fixtures::file_session(
        "/tmp/reviewable-minimap-end".into(),
        crate::symbols::SymbolIndex::default(),
        "src/lib.rs",
        "fn main() {}\n",
    );
    session.center = crate::ui::SourceDocument::diff(
        "src/lib.rs".to_owned(),
        crate::diff::parse_unified(&diff),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.session = Some(session);
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 500.));
    for (mode, time) in [(DiffMode::Unified, 0.), (DiffMode::Split, 1.)] {
        app.diff_mode = mode;
        wait_for_minimap(&mut app, &ctx);
        let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), time);
        let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), time + 0.6);
        let pos = screen.right_bottom() - egui::vec2(24., crate::ui::document_modes::HEIGHT + 12.);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let cmds = paint_center_cmds(
            &mut app,
            &ctx,
            screen,
            vec![egui::Event::PointerMoved(pos), button(true), button(false)],
            time + 0.7,
        );
        assert!(
            cmds.iter().any(|cmd| matches!(cmd, Cmd::RevealHunk { .. })),
            "{mode:?}"
        );
    }
}

#[test]
fn minimap_comment_click_tracks_live_threads_on_each_side_of_a_replacement() {
    use crate::ui::Cmd;
    use crate::ui::fixtures::note;

    let path = "src/lib.rs";
    let mut app = crate::ui::ReviewApp::new(None);
    let mut session = crate::ui::fixtures::file_session(
        std::path::PathBuf::from("/tmp/reviewable-minimap-comment"),
        crate::symbols::SymbolIndex::default(),
        path,
        "fn main() {}\n",
    );
    session.center = crate::ui::SourceDocument::diff(
        path.to_owned(),
        crate::diff::parse_unified("@@ -1,6 +1,6 @@\n a\n b\n-old\n-old2\n+new\n+new2\n e\n f\n"),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.session = Some(session);
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 500.));
    app.diff_mode = crate::ui::DiffMode::Unified;
    wait_for_minimap(&mut app, &ctx);
    let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), 0.1);

    // The changed row occupies points 6..9. Its thread gets a separate 9..19 slot.
    let click = |app: &mut crate::ui::ReviewApp, inset: f32, y: f32, time| {
        let pos = egui::pos2(
            screen.right() - inset,
            app.code.viewport.unwrap().top() + 2. + y,
        );
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        paint_center_cmds(
            app,
            &ctx,
            screen,
            vec![egui::Event::PointerMoved(pos), button(true), button(false)],
            time,
        )
    };
    let is_comment = |cmd: &Cmd| matches!(cmd, Cmd::ScrollToAnnotation { row: 3, key: 0 });
    let is_hunk = |cmd: &Cmd| matches!(cmd, Cmd::RevealHunk { .. });
    app.comments.push(note(path, 2, 3, "Check this"));
    assert!(click(&mut app, 20., 14., 0.2).iter().any(is_comment));
    assert!(click(&mut app, 24., 7.5, 0.3).iter().any(is_hunk));
    assert!(click(&mut app, 24., 20.5, 0.4).iter().any(is_hunk));

    app.diff_mode = crate::ui::DiffMode::Split;
    wait_for_minimap(&mut app, &ctx);
    let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), 0.5);
    let _ = paint_center_cmds(&mut app, &ctx, screen, Vec::new(), 1.);
    assert!(click(&mut app, 20., 14., 1.1).iter().any(is_comment));
    assert!(click(&mut app, 58., 7.5, 1.2).iter().any(is_hunk));
    assert!(click(&mut app, 58., 20.5, 1.25).iter().any(is_hunk));
    assert!(
        !click(&mut app, 58., 14., 1.26)
            .iter()
            .any(|cmd| is_hunk(cmd) || is_comment(cmd))
    );
    app.comments[0].source_side = crate::diff::SourceSide::Before;
    assert!(click(&mut app, 58., 14., 1.3).iter().any(is_comment));
    assert!(click(&mut app, 20., 7.5, 1.4).iter().any(is_hunk));
    app.comments.clear();
    assert!(click(&mut app, 58., 7.5, 1.5).iter().any(is_hunk));
}

#[test]
fn minimap_click_centers_the_second_thread_on_the_same_line() {
    let mut app = crate::ui::ReviewApp::new(None);
    let path = "src/lib.rs";
    app.session = Some(crate::ui::fixtures::file_session(
        "/tmp/reviewable-minimap-threads".into(),
        crate::symbols::SymbolIndex::default(),
        path,
        &"let n = 1;\n".repeat(100),
    ));
    for body in ["first", "second"] {
        app.comments
            .push(crate::ui::fixtures::note(path, 50, 50, body));
    }
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 500.));
    wait_for_minimap(&mut app, &ctx);
    let _ = paint_center_cmds(&mut app, &ctx, screen, vec![], 0.1);
    let top = app.code.viewport.unwrap().top();
    let pos = egui::pos2(screen.right() - 29., top + 2. + 50. * 3. + 15.);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    let events = vec![egui::Event::PointerMoved(pos), button(true), button(false)];
    for cmd in paint_center_cmds(&mut app, &ctx, screen, events, 0.2) {
        app.apply(cmd);
    }
    assert_eq!(
        app.code.pending_minimap_scroll,
        Some(crate::ui::PendingMinimapScroll::Comment(1))
    );
    for time in [0.3, 0.5, 0.7, 1.] {
        let _ = paint_center_cmds(&mut app, &ctx, screen, vec![], time);
    }
    let layout = &app.code.viewer_layout.as_ref().unwrap().layout;
    let card = layout.strip_for_key(1).unwrap();
    let center = app.code.scroll_offset.unwrap().y + app.code.viewport.unwrap().height() * 0.5;
    assert!(
        (center - card.y - card.height * 0.5).abs() < 2.,
        "center={center}, card={card:?}"
    );
    assert!((layout.annotation_extent(center) - 1.5).abs() < 0.02);
}

#[test]
fn inline_comments_keep_minimap_viewport_and_scrub_aligned_with_code_rows() {
    let total_rows = 100usize;
    let mapped = crate::ui::viewer::map_file(total_rows);
    let attachments = vec![crate::ui::viewer::LineAttachment {
        end_line: 10,
        source_side: crate::diff::SourceSide::After,
        order: 0,
        key: 1,
        editing: false,
        collapsed: false,
        measured_height_bits: None,
        body_lines: 40,
    }];
    let layout = crate::ui::viewer::layout_document(
        &mapped,
        &attachments,
        super::ROW_H,
        crate::ui::viewer::annotation_block_height,
    );
    // Find row 50's actual pixel Y, which is shifted down by the large note block after line 10.
    let row50 = layout
        .strips
        .iter()
        .find(|strip| matches!(strip.strip, crate::ui::viewer::Strip::Code { row: 50, .. }))
        .expect("row 50 strip");
    assert!(row50.y > 50.0 * super::ROW_H + 100.0);

    let frac = super::document::code_row_fraction_at_y(&layout, total_rows, row50.y);
    assert!(
        (frac - 0.5).abs() < 0.005,
        "row 50 must map to 0.50 on mini-map despite inline note above it, got {frac}"
    );
    let back_y = super::document::document_y_for_fraction(&layout, total_rows, 0.5);
    assert!(
        (back_y - row50.y).abs() < 0.5,
        "scrubbing to 0.50 must land on row 50's pixel Y ({}), got {back_y}",
        row50.y
    );
}

#[test]
fn minimap_scroll_to_row_preserves_selection_and_does_not_flash_highlight() {
    let mut app = crate::ui::ReviewApp::new(None);
    let mut session = crate::ui::fixtures::file_session(
        std::path::PathBuf::from("/tmp/reviewable-minimap-scroll"),
        crate::symbols::SymbolIndex::default(),
        "src/lib.rs",
        "fn a() {}\nfn b() {}\nfn c() {}\n",
    );
    session.highlight_line = Some(1);
    app.session = Some(session);
    let selection = crate::ui::CodeSelection {
        anchor: crate::ui::TextLoc { row: 0, col: 0 },
        head: crate::ui::TextLoc { row: 0, col: 4 },
        display_pane: crate::ui::CodePane::Single,
        dragging: false,
    };
    app.code.selection = Some(selection);
    app.code.focused = true;

    app.apply(crate::ui::Cmd::ScrollToRow(3));

    assert_eq!(
        app.code.pending_minimap_scroll,
        Some(crate::ui::PendingMinimapScroll::Row(3))
    );
    assert!(
        app.session.as_ref().and_then(|s| s.scroll_row).is_none(),
        "ScrollToRow must not route through session.scroll_row / JumpMotion"
    );
    assert!(
        app.nav_line_pulse.is_none(),
        "ScrollToRow must not flash a line"
    );
    assert_eq!(
        app.code.selection,
        Some(selection),
        "ScrollToRow must preserve existing code selection"
    );
    assert!(app.code.focused);
}

#[test]
fn palette_toggles_line_wrap() {
    let mut app = crate::ui::ReviewApp::new(None);
    app.apply(crate::ui::Cmd::Palette(
        crate::ui::command_panel::CommandId::WrapLines,
    ));
    assert_eq!(app.line_wrap, super::LineWrap::Wrap);
    app.apply(crate::ui::Cmd::Palette(
        crate::ui::command_panel::CommandId::ScrollLines,
    ));
    assert_eq!(app.line_wrap, super::LineWrap::Scroll);
}

#[test]
fn wrapped_galley_row_count_matches_the_column_count() {
    let ctx = egui::Context::default();
    let text = "a".repeat(80);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 200.0),
        )),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        ui.ctx().set_visuals(egui::Visuals::dark());
        let font = egui::FontId::monospace(super::CODE_SIZE);
        let glyph = ui.ctx().fonts_mut(|fonts| fonts.glyph_width(&font, 'a'));
        let columns = 20u32;
        let width = super::wrap::wrap_limit(columns, glyph);
        let job = super::code_job(
            &text,
            &[],
            egui::Color32::WHITE,
            super::wrap::CodeWrap::Pane {
                width,
                pitch: super::ROW_H,
            },
            &egui::FontId::monospace(super::CODE_SIZE),
            crate::ui::appearance::Shade::Dark,
        );
        let galley = ui.painter().layout_job(job);
        let expect = super::wrap::visual_rows(&text, columns);
        assert_eq!(
            u32::try_from(galley.rows.len()).unwrap_or(0),
            expect,
            "galley rows {}, width {}, glyph {glyph}",
            galley.rows.len(),
            galley.rect.width()
        );
        assert!(
            galley.rect.height()
                <= super::ROW_H * crate::ui::kit::narrow_f32(f64::from(expect)) + 1.0,
            "galley height {}",
            galley.rect.height()
        );
        let rects = super::wrap::visual_char_rects(&galley, 18, 22);
        assert_eq!(rects.len(), 2, "a span across the break is two fragments");
        assert_eq!(rects[0].right(), galley.rows[0].rect().right());
        assert!(
            (rects[1].width() - 2.0 * glyph).abs() < 1.0,
            "only two glyphs continue"
        );
        assert!(
            rects[1].left() < glyph,
            "the continuation starts at the left, at {}",
            rects[1].left()
        );
    });
    output.drop_without_applying_deltas();
}

#[test]
fn wrapped_galley_counts_tabs_and_stays_inside_a_scaled_row() {
    let ctx = egui::Context::default();
    ctx.set_zoom_factor(1.25);
    let tabs = "\t".repeat(6);
    let wide = "字".repeat(5);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 200.0),
        )),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        let font = egui::FontId::monospace(super::CODE_SIZE);
        let glyph = ui.ctx().fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
        let pitch = ui.ctx().pixels_per_point().max(1.0);
        let pitch = (super::ROW_H * pitch).round() / pitch;
        let emoji = "😀".repeat(4);
        for (text, columns) in [(&tabs, 8u32), (&wide, 4u32), (&emoji, 8u32)] {
            let width = super::wrap::wrap_limit(columns, glyph);
            let job = super::code_job(
                text,
                &[],
                egui::Color32::WHITE,
                super::wrap::CodeWrap::Pane { width, pitch },
                &egui::FontId::monospace(super::CODE_SIZE),
                crate::ui::appearance::Shade::Dark,
            );
            let galley = ui.painter().layout_job(job);
            let expect = super::wrap::visual_rows(text, columns);
            assert!(
                u32::try_from(galley.rows.len()).unwrap_or(0) <= expect,
                "{text:?} galley rows {} estimate {expect}",
                galley.rows.len()
            );
            let strip = pitch * crate::ui::kit::narrow_f32(f64::from(expect));
            assert!(
                galley.rect.height() <= strip + 0.5,
                "{text:?} galley {} strip {strip}",
                galley.rect.height()
            );
        }
    });
    output.drop_without_applying_deltas();
}

#[test]
fn wrapped_strip_leaves_room_under_the_ink() {
    for zoom in [1.0, 1.25, 1.5, 2.0] {
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(zoom);
        let text = "gjpqy,;".repeat(40);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 400.0),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            let plan = super::wrap::measure(
                ui,
                super::LineWrap::Wrap,
                700.0,
                super::wrap::PaneKind::Single { gutter_extra: 0.0 },
            );
            let lines = [text.clone()];
            let strip = plan.row_height(super::wrap::WrapLines::File(&lines), 0);
            let job = super::code_job(
                &text,
                &[],
                egui::Color32::WHITE,
                plan.span_wrap(super::wrap::WrapSpan::Full),
                &egui::FontId::monospace(super::CODE_SIZE),
                crate::ui::appearance::Shade::Dark,
            );
            let galley = ui.painter().layout_job(job);
            assert!(
                galley.rect.height() + 1.0 <= strip,
                "zoom {zoom} galley {} strip {strip}",
                galley.rect.height()
            );
            assert!(
                galley.mesh_bounds.bottom() + 1.0 <= strip,
                "zoom {zoom} ink {} strip {strip}",
                galley.mesh_bounds.bottom()
            );
        });
        output.drop_without_applying_deltas();
    }
}

#[test]
fn wrap_mode_folds_a_line_wider_than_the_pane() {
    let ctx = egui::Context::default();
    let mut app = crate::ui::ReviewApp::new(None);
    let source = format!("{}\nshort\n", "a".repeat(400));
    app.session = Some(crate::ui::fixtures::file_session(
        std::path::PathBuf::from("/tmp/reviewable-wrap"),
        crate::symbols::SymbolIndex::default(),
        "src/lib.rs",
        &source,
    ));
    app.line_wrap = super::LineWrap::Wrap;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(900.0, 640.0),
        )),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        ui.ctx().set_visuals(egui::Visuals::dark());
        paint_open_file(&mut app, ui);
    });
    output.drop_without_applying_deltas();
    let geom = app.code.geoms.first().expect("wrapped row");
    assert!(
        geom.rect.height() > super::ROW_H + 1.0,
        "wrapped row height {}",
        geom.rect.height()
    );
    assert!(
        geom.galley.rows.len() > 1,
        "galley rows {}",
        geom.galley.rows.len()
    );
    assert!(
        geom.galley.rect.height() + 1.0 <= geom.rect.height(),
        "galley height {} is clipped by the row {}",
        geom.galley.rect.height(),
        geom.rect.height()
    );
    assert!(
        geom.galley.rect.max.x <= geom.rect.width(),
        "galley width {} exceeds the row {}",
        geom.galley.rect.max.x,
        geom.rect.width()
    );
    let short = app
        .code
        .geoms
        .iter()
        .find(|geom| geom.row == 1)
        .expect("short row");
    assert_eq!(short.galley.rows.len(), 1, "a short line stays on one row");
    assert!(
        short.rect.height() < geom.rect.height(),
        "the long line must be taller than the short one"
    );
}

#[test]
fn split_focus_skips_pinned_code_and_annotation_blocks() {
    use crate::ui::viewer::{PlacedStrip, Strip, ViewerLayout};

    let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 300.));
    let layout = ViewerLayout {
        strips: vec![PlacedStrip {
            strip: Strip::Block {
                rows_before: 5,
                key: 1,
            },
            y: 140.,
            height: 60.,
        }],
        height: 400.,
        annotation_anchors: vec![],
        slots: std::collections::BTreeMap::new(),
    };
    for (side, reveal) in [(0, 1.), (1, 1.), (1, 0.04)] {
        let output = egui::Context::default().run_ui(
            egui::RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            },
            |ui| {
                with_paint_env(ui, |ui, env| {
                    env.nav_split_focus = Some(side);
                    env.split_reveal = reveal;
                    let mut pin = super::split_pane_rect(viewport, 0.5, side);
                    pin.max.y = 18.;
                    env.code.sticky_rects[usize::from(side)] = Some(pin);
                    super::update_diff_viewport(
                        ui,
                        &layout,
                        Some(-40.),
                        Some(viewport),
                        crate::diff::DiffLayout::Split,
                        env,
                    );
                    if reveal < 1. {
                        assert!(
                            env.code.split_dividers.is_empty(),
                            "hidden divider cannot drag"
                        );
                    }
                });
            },
        );
        let mut bands = Vec::new();
        for clipped in &output.shapes {
            let mut strokes = Vec::new();
            collect_focus_strokes(&clipped.shape, &mut strokes);
            for (rect, _, kind) in strokes {
                if kind == egui::StrokeKind::Outside {
                    assert!(
                        rect.top() < 18. && rect.bottom() > 160.,
                        "one continuous frame"
                    );
                    bands.push((clipped.clip_rect.top(), clipped.clip_rect.bottom()));
                }
            }
        }
        output.drop_without_applying_deltas();
        // Both strokes should resume below the pin and again below the scrolled comment.
        assert_eq!(
            bands,
            [(18., 100.), (18., 100.), (160., 300.), (160., 300.)]
        );
    }
}

#[test]
fn split_focus_frame_stays_off_the_gutter_marks() {
    let viewport = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let left = super::split_pane_rect(viewport, 0.5, 0);
    let right = super::split_pane_rect(viewport, 0.5, 1);
    let left_frame = super::focus_frame_rect(left, viewport);
    let right_frame = super::focus_frame_rect(right, viewport);

    // The gap side has room, so the glow stays outside the pane and inside the gap.
    assert!(
        (right_frame.left() - right.left()).abs() < 0.01,
        "right frame left {}",
        right_frame.left()
    );
    let right_glow_left = right_frame.left() - super::FOCUS_GLOW;
    assert!(
        right_glow_left + 0.01 >= left.right(),
        "right glow {right_glow_left} enters the left pane ending at {}",
        left.right()
    );

    // The flush left edge keeps the glow in the padding before the mark.
    assert!(
        left_frame.left() <= left.left() + super::GUTTER_MARK_X - super::FOCUS_LINE + 0.01,
        "left frame left {}",
        left_frame.left()
    );
    assert!(
        left_frame.left() + 0.01 >= left.left(),
        "flush frame left {} left the pane",
        left_frame.left()
    );

    // Flush right, top, and bottom fall back by the glow width, same coverage as before.
    assert!((right_frame.right() - (right.right() - super::FOCUS_GLOW)).abs() < 0.01);
    assert!((left_frame.top() - (left.top() + super::FOCUS_GLOW)).abs() < 0.01);
    assert!((left_frame.bottom() - (left.bottom() - super::FOCUS_GLOW)).abs() < 0.01);

    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(viewport),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        for (pane, frame) in [(left, left_frame), (right, right_frame)] {
            let origin_x = pane.left() + super::GUTTER_MARK_X;
            for kind in [crate::diff::LineKind::Added, crate::diff::LineKind::Removed] {
                let label = super::row::gutter_label(Some(kind), Some(60));
                let galley = ui.painter().layout_no_wrap(
                    label.clone(),
                    egui::FontId::monospace(super::CODE_SIZE),
                    egui::Color32::from_gray(145),
                );
                let ink_left = origin_x + galley.mesh_bounds.min.x;
                assert!(
                    frame.left() <= ink_left + 0.01,
                    "{label:?} ink starts at {ink_left}, stroke ends at {}",
                    frame.left()
                );
                let cell = galley.pos_from_cursor(egui::text::CCursor::new(0));
                let cell_left = origin_x + cell.left();
                assert!(
                    frame.left() <= cell_left + 0.01,
                    "{label:?} cell starts at {cell_left}, stroke ends at {}",
                    frame.left()
                );
            }
        }
    });
    output.drop_without_applying_deltas();
}

#[test]
fn split_focus_stroke_stays_outside_and_inside_the_gap() {
    let viewport = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
    let right = super::split_pane_rect(viewport, 0.5, 1);
    let right_frame = super::focus_frame_rect(right, viewport);

    let narrow = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(6.0, 6.0));
    let kept = super::focus_frame_rect(narrow, narrow);
    assert!(kept.width() > 0.0 && kept.height() > 0.0);
    assert!(kept.left() > narrow.left());
    assert!(kept.left() < narrow.left() + super::GUTTER_MARK_X);
    assert!(kept.left() - super::FOCUS_LINE <= narrow.left() + 0.01);

    // While the split is opening, the gap is narrower than the glow. The clip
    // stops at the other pane, so the stroke cannot reach that pane's marks.
    let columns = super::split_columns(viewport.width(), 0.5, 0.04);
    let opening = super::PaneFrame::split_gap(viewport, columns.left, columns.gap);
    let opening_left = opening.pane(0);
    let opening_right = opening.pane(1);
    let right_clip = super::focus_clip_rect(viewport, opening_right, opening_left);
    assert!(
        right_clip.left() + 0.01 >= opening_left.right(),
        "opening clip {} enters the left pane",
        right_clip.left()
    );
    let left_clip = super::focus_clip_rect(viewport, opening_left, opening_right);
    assert!(
        left_clip.right() <= opening_right.left() + 0.01,
        "opening clip {} enters the right pane",
        left_clip.right()
    );
    let opening_frame = super::focus_frame_rect(opening_right, viewport);
    assert!(
        opening_frame.left() - super::FOCUS_GLOW < opening_left.right(),
        "this reveal should be the case where the unclipped glow crosses the gap"
    );

    let ctx = egui::Context::default();
    let painted = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(viewport),
            ..Default::default()
        },
        |ui| {
            super::paint_focus_strokes(ui.painter(), right_frame);
        },
    );
    let mut strokes = Vec::new();
    for clipped in &painted.shapes {
        collect_focus_strokes(&clipped.shape, &mut strokes);
    }
    painted.drop_without_applying_deltas();
    assert_eq!(strokes.len(), 2, "glow and bright line");
    for (rect, width, kind) in strokes {
        assert_eq!(kind, egui::StrokeKind::Outside);
        assert!(
            (rect.left() - right_frame.left()).abs() < 0.01,
            "stroke rect left {}",
            rect.left()
        );
        let mark = right.left() + super::GUTTER_MARK_X;
        assert!(
            rect.left() <= mark + 0.01,
            "outside stroke of width {width} ends at {}, mark at {mark}",
            rect.left()
        );
    }
}

fn collect_focus_strokes(shape: &egui::Shape, out: &mut Vec<(egui::Rect, f32, egui::StrokeKind)>) {
    match shape {
        egui::Shape::Rect(rect) if rect.stroke.width > 0.0 => {
            out.push((rect.rect, rect.stroke.width, rect.stroke_kind));
        }
        egui::Shape::Vec(list) => {
            for item in list {
                collect_focus_strokes(item, out);
            }
        }
        _ => {}
    }
}

fn wrap_key(app: &crate::ui::ReviewApp) -> (u32, u32, u32) {
    let key = &app.code.viewer_layout.as_ref().expect("wrap layout").key;
    (key.wrap_full, key.wrap_left, key.wrap_right)
}

fn long_line_height(app: &crate::ui::ReviewApp) -> f32 {
    app.code
        .geoms
        .iter()
        .find(|geom| geom.row == 1)
        .map(|geom| geom.rect.height())
        .expect("long wrapped row")
}

fn painted_split_width(app: &crate::ui::ReviewApp) -> f32 {
    let left = app
        .code
        .geoms
        .iter()
        .find(|geom| geom.row == 1 && geom.display_pane.index() == 0)
        .expect("left pane");
    let right = app
        .code
        .geoms
        .iter()
        .find(|geom| geom.row == 1 && geom.display_pane.index() == 1)
        .expect("right pane");
    right.rect.right() - left.rect.left()
}

fn review_text_shift(app: &crate::ui::ReviewApp) -> f32 {
    let right = app
        .code
        .geoms
        .iter()
        .find(|geom| geom.row == 1 && geom.display_pane.index() == 1)
        .expect("right pane");
    right.origin.x - right.rect.left() - super::GUTTER_W
}

fn paint_wrap_diff(app: &mut crate::ui::ReviewApp, ctx: &egui::Context, time: f64) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1100.0, 720.0),
        )),
        time: Some(time),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.paint_ui(ui));
    output.textures_delta.clear();
}

#[test]
fn wrap_holds_still_while_split_and_unified_panes_move() {
    let long = "abcdefghijklmnopqrstuvwxyz".repeat(12);
    let diff = format!("@@ -1,3 +1,3 @@\n keep\n-{long}\n+{long}x\n tail\n");
    let mut app = crate::ui::ReviewApp::new(None);
    let mut session = crate::ui::fixtures::file_session(
        std::path::PathBuf::from("/tmp/reviewable-wrap-split"),
        crate::symbols::SymbolIndex::default(),
        "src/lib.rs",
        "fn main() {}\n",
    );
    session.center = crate::ui::SourceDocument::diff(
        "src/lib.rs".to_owned(),
        crate::diff::parse_unified(&diff),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.session = Some(session);
    app.line_wrap = super::LineWrap::Wrap;
    app.diff_mode = crate::ui::DiffMode::Unified;

    let ctx = egui::Context::default();
    ctx.set_visuals(egui::Visuals::dark());
    paint_wrap_diff(&mut app, &ctx, 0.2);
    let unified = wrap_key(&app);
    assert!(
        unified.0 > 8,
        "unified wrap uses the full pane, got {unified:?}"
    );

    app.diff_mode = crate::ui::DiffMode::Split;
    let secs = f64::from(super::SPLIT_REVEAL_SECS);
    paint_wrap_diff(&mut app, &ctx, 1.0);
    let opening = wrap_key(&app);
    let opening_height = long_line_height(&app);
    let opening_width = painted_split_width(&app);
    assert_ne!(
        opening, unified,
        "split rows wrap to the resting panes as soon as they appear"
    );
    assert!(
        opening.1 > 8 && opening.2 > 8,
        "resting split wrap stays above the column floor, got {opening:?}"
    );

    paint_wrap_diff(&mut app, &ctx, 1.0 + secs * 0.45);
    assert_eq!(
        wrap_key(&app),
        opening,
        "wrap columns stay put while the left pane opens"
    );
    assert!(
        (long_line_height(&app) - opening_height).abs() < 0.5,
        "row height stays put while the left pane opens"
    );
    assert!(
        review_text_shift(&app).abs() < 0.5,
        "wrap does not slide the review glyphs with the deletion gutter"
    );

    paint_wrap_diff(&mut app, &ctx, 1.0 + secs + 0.05);
    let split = wrap_key(&app);
    assert_eq!(split, opening, "the resting split keeps the same wrap");
    let split_height = long_line_height(&app);
    let split_width = painted_split_width(&app);
    assert!(
        opening_width > split_width + 8.0,
        "rows follow the live pane while wrap stays put, start {opening_width} rest {split_width}"
    );

    app.diff_mode = crate::ui::DiffMode::Unified;
    paint_wrap_diff(&mut app, &ctx, 2.0);
    assert_eq!(
        wrap_key(&app),
        split,
        "wrap stays on the split columns while the left pane closes"
    );
    assert!(
        (long_line_height(&app) - split_height).abs() < 0.5,
        "row height stays put while the left pane closes"
    );

    paint_wrap_diff(&mut app, &ctx, 2.0 + secs * 0.5);
    assert_eq!(
        wrap_key(&app),
        split,
        "mid-close wrap still matches the resting split"
    );
    assert!(
        review_text_shift(&app).abs() < 0.5,
        "closing wrap keeps the review glyphs on the resting inset"
    );
    assert!(
        painted_split_width(&app) > split_width + 8.0,
        "closing rows follow the widening live pane"
    );

    paint_wrap_diff(&mut app, &ctx, 2.0 + secs + 0.05);
    let closed = wrap_key(&app);
    assert_eq!(
        closed, unified,
        "unified wrap returns after the close finishes, got {closed:?}"
    );
}

#[test]
fn deletion_frame_aligns_with_added_row_and_colors_old_source() {
    let mut app = open_file_app();
    let session = app.session.as_mut().expect("session");
    let old = "    let (center, session, highlights) = source;";
    let new = "    let (center, scopes, highlights) = source;";
    let diff = format!("@@ -332 +333 @@\n-{old}\n+{new}\n");
    session.center = crate::ui::SourceDocument::diff(
        "lib.rs".to_owned(),
        crate::diff::parse_unified(&diff),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.diff_mode = crate::ui::DiffMode::Unified;
    let ctx = egui::Context::default();
    let paint = |app: &mut crate::ui::ReviewApp| {
        ctx.run_ui(egui::RawInput::default(), |ui| paint_open_file(app, ui))
    };
    paint(&mut app).drop_without_applying_deltas();
    app.open_deletion = Some(0);
    paint(&mut app).drop_without_applying_deltas();
    for colored in [false, true] {
        if colored {
            let source = format!("{}{old}\n", "\n".repeat(331));
            app.session.as_mut().expect("session").highlights = Some(crate::ui::FileHighlights {
                path: "lib.rs".to_owned(),
                before_highlights: crate::highlight::highlight_source("lib.rs", &source)
                    .map(std::sync::Arc::new),
                after_highlights: None,
            });
        }
        let mut output = paint(&mut app);
        output.textures_delta.clear();
        let text = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing painted text {label:?}"))
        };
        assert!((text("- 332").pos.x - text("+ 333").pos.x).abs() < 0.5);
        let removed = text(old);
        let pane = app.code.viewport.expect("code viewport");
        let popup = app.deletion_popup.expect("popup");
        assert!((popup.left() - pane.left()).abs() < 1.0);
        assert!((popup.right() - pane.right()).abs() < 1.0);
        assert!((removed.pos.x - text(new).pos.x).abs() < 0.5);
        let sections = &removed.galley.job.sections;
        assert_eq!(
            sections
                .iter()
                .any(|s| s.format.color != sections[0].format.color),
            colored
        );
        output.drop_without_applying_deltas();
    }
}

#[test]
fn deletion_frame_keeps_a_narrow_gutter_aligned_and_skips_offscreen_lines() {
    let ctx = egui::Context::default();
    let anchor = crate::ui::DeletionGeom {
        id: egui::Id::NULL,
        index: 0,
        rect: egui::Rect::from_min_size(egui::pos2(240.0, 10.0), egui::vec2(36.0, 18.0)),
        gutter_left: 280.0,
    };
    let mark = crate::diff::DeletionMark {
        row: 0,
        anchor: Some(1),
        lines: (1..=40)
            .map(|number| crate::diff::DeletedLine {
                old_no: Some(number),
                text: format!("let value = {number};"),
            })
            .collect(),
    };
    let paint = || {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| {
                super::show_deletion_frame(
                    ui,
                    &anchor,
                    &mark,
                    0,
                    "lib.rs",
                    super::deletions::DeletedHighlights::default(),
                    &mut super::CodeState::default(),
                );
            },
        )
    };
    paint().drop_without_applying_deltas();
    let output = paint();
    let painted_x = |label: &str| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.x),
            _ => None,
        })
    };
    assert_eq!(painted_x("let value = 40;"), None);
    assert_eq!(
        painted_x("-   1"),
        Some(anchor.gutter_left + super::GUTTER_MARK_X)
    );
    output.drop_without_applying_deltas();
}

fn paint_deletion_input(
    ctx: &egui::Context,
    app: &mut crate::ui::ReviewApp,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 600.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            app.begin_frame_selection(ui.ctx());
            paint_open_file(app, ui);
            app.finish_frame_selection(ui.ctx());
            app.copy_selection(ui.ctx());
        },
    )
}

#[test]
fn single_line_deletion_has_no_resize_cursor_on_either_edge() {
    let mut app = open_file_app();
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::diff(
        "lib.rs".to_owned(),
        crate::diff::parse_unified(
            "@@ -1 +1 @@\n-let total = queries.len();\n+let focus = inbox.focus();\n",
        ),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.diff_mode = crate::ui::DiffMode::Unified;
    let ctx = egui::Context::default();
    paint_deletion_input(&ctx, &mut app, vec![]).drop_without_applying_deltas();
    app.open_deletion = Some(0);
    for _ in 0..3 {
        paint_deletion_input(&ctx, &mut app, vec![]).drop_without_applying_deltas();
    }
    let popup = app.deletion_popup.expect("single deleted line");
    let inset = egui::vec2(0.0, 3.0);
    for pos in [popup.center_top() + inset, popup.center_bottom() - inset] {
        let output = paint_deletion_input(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
        assert_ne!(
            output.platform_output.cursor_icon,
            egui::CursorIcon::ResizeVertical
        );
        output.drop_without_applying_deltas();
    }
}

#[test]
fn deletion_popup_resizes_from_either_edge_and_reopens_at_the_saved_height() {
    use egui::Event;
    let mut app = open_file_app();
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::diff(
        "lib.rs".to_owned(),
        crate::diff::parse_unified(&format!("@@ -1,30 +1 @@\n{}+new\n", "-old\n".repeat(30))),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.diff_mode = crate::ui::DiffMode::Unified;
    let ctx = egui::Context::default();
    let settings =
        crate::settings::parse_settings(r#"{"deleted_lines_popup_height":8}"#).expect("settings");
    crate::ui::appearance::apply_style(&ctx, &settings, &[]);
    let paint = |app: &mut crate::ui::ReviewApp, events| {
        paint_deletion_input(&ctx, app, events).drop_without_applying_deltas();
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    let drag = |app: &mut crate::ui::ReviewApp, pos, delta| {
        let end = pos + egui::vec2(45.0, delta);
        paint(app, vec![Event::PointerMoved(pos)]);
        paint(app, vec![button(pos, true)]);
        paint(app, vec![Event::PointerMoved(end)]);
        paint(app, vec![button(end, false)]);
        for _ in 0..12 {
            paint(app, vec![]);
        }
        app.deletion_popup.expect("resized popup")
    };
    paint(&mut app, vec![]);
    app.open_deletion = Some(0);
    for _ in 0..3 {
        paint(&mut app, vec![]);
    }
    let original = app.deletion_popup.expect("popup");
    let row = crate::ui::appearance::code_metrics(&ctx).row_h;
    let shorter = drag(
        &mut app,
        original.center_bottom() - egui::vec2(0.0, 3.0),
        -3.0 * row,
    );
    assert!((original.height() - shorter.height() - 3.0 * row).abs() < 0.6);
    assert!((original.top() - shorter.top()).abs() < 0.6);
    assert_eq!(original.x_range(), shorter.x_range());
    let tied = drag(
        &mut app,
        shorter.center_top() + egui::vec2(0.0, 3.0),
        1.5 * row,
    );
    assert!((shorter.bottom() - tied.bottom()).abs() < 0.6);
    let tiny = drag(&mut app, tied.center_top() + egui::vec2(0.0, 3.0), 800.0);
    assert!((shorter.bottom() - tiny.bottom()).abs() < 0.6);
    assert!((original.height() - tiny.height() - 7.0 * row).abs() < 0.6);
    let taller = drag(
        &mut app,
        tiny.center_bottom() - egui::vec2(0.0, 3.0),
        4.0 * row,
    );
    assert!((taller.height() - tiny.height() - 4.0 * row).abs() < 0.6);
    assert!(app.code.deletion_selection.is_none());
    assert!(app.code.selection.is_none());
    app.open_deletion = None;
    paint(&mut app, vec![]);
    app.open_deletion = Some(0);
    paint(&mut app, vec![]);
    paint(&mut app, vec![]);
    assert_eq!(app.deletion_popup, Some(original));
}

#[test]
fn deletion_handle_snaps_vertically_and_resets_on_dismissal() {
    use egui::Event;
    let mut app = open_file_app();
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::diff(
        "lib.rs".to_owned(),
        crate::diff::parse_unified("@@ -1,5 +1 @@\n-a\n-b\n-c\n-d\n-e\n+replacement();\n"),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.diff_mode = crate::ui::DiffMode::Unified;
    let ctx = egui::Context::default();
    let paint = |app: &mut crate::ui::ReviewApp, events| {
        paint_deletion_input(&ctx, app, events).drop_without_applying_deltas();
    };
    let settle = |app: &mut crate::ui::ReviewApp| {
        for _ in 0..12 {
            paint(app, vec![]);
        }
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    let click = |app: &mut crate::ui::ReviewApp, pos| {
        paint(app, vec![Event::PointerMoved(pos)]);
        paint(app, vec![button(pos, true)]);
        paint(app, vec![button(pos, false)]);
        paint(app, vec![]);
    };
    paint(&mut app, vec![]);
    let chip = app.code.deletion_marks[0].rect.center();
    click(&mut app, chip);
    let original = app.deletion_popup.expect("opened five removed lines");
    let row = crate::ui::appearance::code_metrics(&ctx).row_h;
    let start = original.left_center() + egui::vec2(10.0, 0.0);
    paint(&mut app, vec![Event::PointerMoved(start)]);
    let pressed = paint_deletion_input(&ctx, &mut app, vec![button(start, true)]);
    assert_eq!(
        pressed.platform_output.cursor_icon,
        egui::CursorIcon::Grabbing
    );
    pressed.drop_without_applying_deltas();
    let small = start + egui::vec2(150.0, 0.4 * row);
    paint(&mut app, vec![Event::PointerMoved(small)]);
    let dragging = app.deletion_popup.expect("follows sub-row movement");
    assert!((dragging.top() - original.top() - 0.4 * row).abs() < 0.6);
    let end = start + egui::vec2(150.0, 2.7 * row);
    paint(&mut app, vec![Event::PointerMoved(end)]);
    let held = app.deletion_popup.expect("follows the pointer");
    assert!((held.top() - original.top() - 2.7 * row).abs() < 0.6);
    paint(&mut app, vec![button(end, false)]);
    assert_eq!(app.deletion_popup, Some(held));
    paint(&mut app, vec![]);
    let easing = app.deletion_popup.expect("animating");
    assert!(held.top() < easing.top() && easing.top() < original.top() + 3.0 * row);
    let regrab = easing.left_center() + egui::vec2(10.0, 0.0);
    paint(&mut app, vec![button(regrab, true)]);
    assert_eq!(app.deletion_popup, Some(easing));
    paint(&mut app, vec![button(regrab, false)]);
    settle(&mut app);
    let moved = app.deletion_popup.expect("still open");
    assert!((moved.top() - original.top() - 3.0 * row).abs() < 0.5);
    assert_eq!(moved.x_range(), original.x_range());

    // A quick second drag can arrive entirely within one input frame.
    let grip = moved.left_center() + egui::vec2(10.0, 0.0);
    let up = grip - egui::vec2(0.0, 1.8 * row);
    paint(&mut app, vec![Event::PointerMoved(grip)]);
    paint(
        &mut app,
        vec![
            button(grip, true),
            Event::PointerMoved(up),
            button(up, false),
        ],
    );
    settle(&mut app);
    let returned = app.deletion_popup.expect("still open after moving up");
    assert!((returned.top() - original.top() - row).abs() < 0.5);
    assert!(app.code.deletion_selection.is_none());
    assert!(app.code.selection.is_none());
    click(&mut app, chip);
    assert!(app.deletion_popup.is_none());
    click(&mut app, chip);
    assert_eq!(app.deletion_popup, Some(original));

    // Overshooting the screen must leave the popup reachable and on the grid.
    let beyond = start + egui::vec2(0.0, 800.0);
    paint(&mut app, vec![Event::PointerMoved(start)]);
    paint(&mut app, vec![button(start, true)]);
    paint(&mut app, vec![Event::PointerMoved(beyond)]);
    paint(&mut app, vec![button(beyond, false)]);
    settle(&mut app);
    let bounded = app.deletion_popup.expect("still open at screen edge");
    let available = 600.0 - original.bottom();
    assert!((bounded.bottom() - original.bottom() - (available / row).floor() * row).abs() < 0.5);
    click(&mut app, egui::pos2(300.0, 300.0));
    assert!(app.deletion_popup.is_none());
    click(&mut app, chip);
    assert_eq!(app.deletion_popup, Some(original));
}

#[test]
fn deletion_frame_copies_only_dragged_source_across_rows() {
    use egui::{Event, PointerButton};
    let mut app = open_file_app();
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::diff(
        "lib.rs".to_owned(),
        crate::diff::parse_unified(
            "@@ -1,3 +1 @@\n-alpha βeta\n-\n-    final();\n+replacement();\n",
        ),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.diff_mode = crate::ui::DiffMode::Unified;
    let ctx = egui::Context::default();
    let paint = |app: &mut crate::ui::ReviewApp, events| paint_deletion_input(&ctx, app, events);
    paint(&mut app, vec![]).drop_without_applying_deltas();
    app.open_deletion = Some(0);
    paint(&mut app, vec![]).drop_without_applying_deltas();
    let output = paint(&mut app, vec![]);
    let at = |label: &str, col| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(
                    t.pos
                        + t.galley
                            .pos_from_cursor(egui::text::CCursor::new(col))
                            .center()
                            .to_vec2(),
                ),
                _ => None,
            })
            .expect("painted deletion")
    };
    let start = at("alpha βeta", 6);
    let end = at("    final();", 9);
    output.drop_without_applying_deltas();
    let button = |pos, button, pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![Event::PointerMoved(start)],
        vec![button(start, PointerButton::Primary, true)],
        vec![Event::PointerMoved(end)],
        vec![button(end, PointerButton::Primary, false)],
    ] {
        paint(&mut app, events).drop_without_applying_deltas();
    }
    assert_deleted_copy(paint(&mut app, vec![Event::Copy]));
    for pressed in [true, false] {
        paint(
            &mut app,
            vec![button(end, PointerButton::Secondary, pressed)],
        )
        .drop_without_applying_deltas();
    }
    let mut menu = paint(&mut app, vec![]);
    menu.textures_delta.clear();
    let copy = menu
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t)
                if t.galley.text() == crate::ui::kit::menu_text("copy", "Copy") =>
            {
                Some(t.pos + t.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Copy menu item");
    paint(&mut app, vec![Event::PointerMoved(copy)]).drop_without_applying_deltas();
    paint(&mut app, vec![button(copy, PointerButton::Primary, true)])
        .drop_without_applying_deltas();
    assert_deleted_copy(paint(
        &mut app,
        vec![button(copy, PointerButton::Primary, false)],
    ));
}

fn assert_deleted_copy(output: egui::FullOutput) {
    let copies: Vec<_> = output
        .platform_output
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(copies, ["βeta\n\n    final"]);
    output.drop_without_applying_deltas();
}

#[test]
fn narrow_diff_never_drops_a_rail_mid_move() {
    for width in [228., 238.] {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 500.));
        for reveal in [0., 0.25, 0.5, 0.75, 1.] {
            let (_, pane, rail) = super::diff_rail(rect, reveal);
            assert_eq!(rail.is_some(), width >= 238.);
            assert!(pane.width() >= crate::ui::minimap::MIN_CODE_WIDTH);
        }
    }
}

#[test]
fn long_review_threads_expand_in_the_document_and_reflow_on_resize() {
    check_long_thread(1);
}

#[test]
fn long_file_discussion_scrolls_and_reflows_before_code() {
    check_long_thread(0);
}

fn check_long_thread(line: u32) {
    let mut app = crate::ui::ReviewApp::new(None);
    let path = "src/lib.rs";
    app.session = Some(crate::ui::fixtures::file_session(
        "/tmp/reviewable-long-review".into(),
        crate::symbols::SymbolIndex::default(),
        path,
        "first\nsecond\n",
    ));
    let body = "A long After line that wraps several times in a narrow pane. ".repeat(3);
    app.comments.push(crate::ui::fixtures::note(
        path,
        line,
        line,
        &body.repeat(15),
    ));
    let code = format!("```rust\n{}```", "another line\n".repeat(32));
    let mut reply = crate::ui::fixtures::note(path, line, line, &code);
    reply.root_comment_index = Some(0);
    app.comments.push(reply);
    for comment in &mut app.comments {
        comment.markdown = Some(std::sync::Arc::new(
            crate::shell::markdown::Markdown::parse(&comment.body),
        ));
    }
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut height = |width, time| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 450.));
        let _ = paint_center_cmds(&mut app, &ctx, screen, vec![], time);
        let layout = &app.code.viewer_layout.as_ref().unwrap().layout;
        let card = layout.strip_for_key(0).unwrap();
        let next = super::document::find_code_strip(layout, crate::idx(line)).unwrap();
        assert!((next.y - card.y - card.height).abs() < 1.);
        card.height
    };
    let wide = height(1100., 0.);
    assert!(wide > 32. * 16., "reply lines were clipped at {wide}");
    let narrow = height(480., 0.1);
    assert!(
        narrow > wide + 100.,
        "wrapped root needs more space: {narrow} vs {wide}"
    );
    assert!((height(1100., 0.2) - wide).abs() < 1.);

    // A wheel event over the body should move the document itself.
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100., 450.));
    let events = vec![
        egui::Event::PointerMoved(egui::pos2(150., 200.)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., -120.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let _ = paint_center_cmds(&mut app, &ctx, screen, events, 0.3);
    let _ = paint_center_cmds(&mut app, &ctx, screen, vec![], 0.4);
    assert!(
        app.code.scroll_offset.unwrap().y > 0.,
        "wheel was trapped inside the thread"
    );
}

#[test]
fn pending_base_does_not_borrow_a_head_block_comment() {
    use crate::git::review::Retention::Session;
    use crate::highlight::Blob;
    let mut parsed = crate::diff::parse_unified("@@ -1 +1,3 @@\n+/*\n fn f() {}\n+*/\n");
    let path = "f.rs";
    let head = "/*\nfn f() {}\n*/\n";
    parsed.sources = Some(crate::diff::RevisionText {
        old: Some(Blob::new(path, "fn f() {}\n".into(), Session)),
        new: Some(Blob::new(path, head.into(), Session)),
    });
    let colors = crate::ui::FileHighlights {
        path: path.into(),
        before_highlights: None,
        after_highlights: Some(std::sync::Arc::new(
            crate::highlight::highlight_source(path, head).unwrap(),
        )),
    };
    let hl = super::diff_highlights(Some(&colors), path, &parsed);
    let context = parsed
        .rows
        .iter()
        .find(|row| row.left_no == Some(1))
        .unwrap();
    let [left, right] = super::split_spans(context, hl.after_highlights, hl.before_highlights);
    assert_ne!(right.tokens, []);
    assert!(
        left.tokens.is_empty(),
        "base context inherited a head comment"
    );
}

#[test]
fn diff_button_accessible_names_exclude_decorative_glyphs() {
    use super::DiffMode;

    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        for (mode, name) in [(DiffMode::Unified, "Unified"), (DiffMode::Split, "Split")] {
            assert_eq!(mode.button_label(ui).text().as_deref(), Some(name));
        }
    });
    output.textures_delta.clear();
}

#[test]
fn opening_a_reply_near_the_bottom_reveals_the_posting_controls() {
    let mut app = crate::ui::ReviewApp::new(None);
    let path = "src/lib.rs";
    app.session = Some(crate::ui::fixtures::file_session(
        "/tmp/reviewable-reply".into(),
        crate::symbols::SymbolIndex::default(),
        path,
        &"line\n".repeat(80),
    ));
    app.comments
        .push(crate::ui::fixtures::note(path, 14, 14, "Question"));
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 420.));
    let fully_visible = |app: &crate::ui::ReviewApp| {
        let layout = &app.code.viewer_layout.as_ref().unwrap().layout;
        let card = layout.strip_for_key(0).unwrap();
        let top = app.code.scroll_offset.unwrap().y;
        card.y >= top && card.y + card.height <= top + app.code.viewport.unwrap().height() + 1.
    };
    let _ = paint_center_cmds(&mut app, &ctx, screen, vec![], 0.);
    assert!(fully_visible(&app), "compact thread should fit");
    let mut draft = crate::shell::InlineDraft::reply(0, &app.comments[0]);
    draft.delivery = crate::shell::Delivery::Ready;
    app.draft = Some(draft);
    app.inline_draft_flags.draft_focus = true;
    app.inline_draft_flags.draft_scroll = true;
    let animate = |app: &mut crate::ui::ReviewApp, start: f64| {
        let before = ctx.cumulative_pass_nr();
        for frame in 1..=30 {
            let time = start + f64::from(frame) / 60.;
            let _ = paint_center_cmds(app, &ctx, screen, vec![], time);
        }
        let passes = ctx.cumulative_pass_nr() - before;
        assert!(
            passes <= 31,
            "reply transition took {passes} passes for 30 frames"
        );
    };
    animate(&mut app, 0.);
    assert!(
        fully_visible(&app),
        "expanded reply extends outside the viewport"
    );
    app.draft = None;
    animate(&mut app, 0.5);
}

#[test]
fn diff_filename_is_centered_with_mode_controls() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let center = crate::ui::SourceDocument::diff(
        "src/cache.rs".to_owned(),
        crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+new\n"),
        crate::ui::DiffOrigin::Gitoxide,
    );
    for mut mode in [super::DiffMode::Unified, super::DiffMode::Split] {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(780.);
            super::paint_center_header(
                ui,
                &mut crate::ui::tab_bar::HistoryControls::default(),
                &center,
                &mut mode,
                super::DocumentChrome::Full,
                None,
                None,
            );
        });
        out.textures_delta.clear();
        let center_y = |label: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().ends_with(label) => {
                        Some(t.pos.y + t.galley.size().y * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        let path = center_y("src/cache.rs");
        for label in ["Unified", "Split"] {
            let control = center_y(label);
            assert!(
                (path - control).abs() <= 1.,
                "filename center {path}, {label} center {control}"
            );
        }
    }
}

#[test]
fn viewer_title_switches_counts_and_non_text_markers_with_the_file() {
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let files = crate::ui::fixtures::changes();
    for (file, expected) in files.iter().zip([
        "M+84−31",
        "A+212−0",
        "D+0−147",
        "Rrenamed",
        "Ccopied",
        "Mbinary",
    ]) {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(760.);
            let props = crate::ui::ai::widgets::Title {
                path: &file.path,
                change: Some(file),
                notice: "",
            };
            crate::ui::ai::widgets::toolbar(ui, &props, Some(&mut super::DiffMode::Unified));
        });
        output.textures_delta.clear();
        assert!(output.shapes.iter().any(|item|matches!(&item.shape,egui::Shape::Text(text) if text.galley.text()==expected && text.galley.rect.translate(text.pos.to_vec2()).right()<=760.)),"missing or clipped {expected}");
    }
}

#[test]
fn narrow_diff_toolbar_keeps_the_filename_and_actions_on_one_row() {
    use crate::ui::ai::widgets;
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let mut file = crate::ui::fixtures::changes().remove(0);
    file.path = "a/very/long/folder/path/to/cache.rs".into();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        ui.set_width(365.);
        widgets::style(ui);
        let before = ui.cursor().top();
        widgets::toolbar(
            ui,
            &widgets::Title {
                path: &file.path,
                change: Some(&file),
                notice: "Read only",
            },
            Some(&mut super::DiffMode::Unified),
        );
        assert!(ui.cursor().top() - before < 45.);
    });
    output.textures_delta.clear();
    for label in ["cache.rs", "M", "Unified", "Split"] {
        assert!(output.shapes.iter().any(|item| matches!(&item.shape, egui::Shape::Text(t) if t.galley.text() == label && t.pos.x + t.galley.size().x <= 365.)), "missing or clipped {label}");
    }
}

#[test]
fn intraline_fills_stand_out_without_obscuring_syntax() {
    use crate::diff::LineKind;
    use crate::highlight::{TokenKind, TokenSpan};
    use crate::ui::appearance::Shade;

    fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
        let luminance = |color| {
            let c = egui::Rgba::from(color);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b() + 0.05
        };
        let (a, b) = (luminance(a), luminance(b));
        a.max(b) / a.min(b)
    }

    for shade in [Shade::Dark, Shade::Light] {
        for kind in [LineKind::Added, LineKind::Removed] {
            let (row, fallback) = super::row::line_colors(Some(kind), shade);
            let fill = super::row::edit_color(kind, shade);
            let separation = contrast(row, fill);
            assert!(
                separation >= 1.5,
                "{shade:?} {kind:?} span blends into row at {separation:.2}:1"
            );
            assert!(contrast(fallback, fill) >= 4.5);
            for token in [
                TokenKind::Keyword,
                TokenKind::Function,
                TokenKind::Type,
                TokenKind::String,
                TokenKind::Number,
                TokenKind::Constant,
                TokenKind::Comment,
                TokenKind::Property,
                TokenKind::Punct,
                TokenKind::Variable,
            ] {
                let job = super::row::line_job(
                    Some(kind),
                    "x",
                    &[TokenSpan {
                        start: 0,
                        end: 1,
                        kind: token,
                    }],
                    fallback,
                    super::wrap::CodeWrap::Scroll,
                    &egui::FontId::monospace(14.),
                    shade,
                );
                let ratio = contrast(job.sections[0].format.color, fill);
                assert!(
                    ratio >= 4.5,
                    "{shade:?} {kind:?} {token:?} contrast {ratio:.2}:1"
                );
            }
        }
    }
}

#[test]
fn renamed_diff_title_shows_both_paths_even_when_the_filename_is_unchanged() {
    use crate::ui::ai::widgets;
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let file = crate::git::ChangedFile {
        path: "reviewable-ai/src/bedrock.rs".into(),
        old_path: Some("src/ui/context/bedrock.rs".into()),
        status: "R100".into(),
        hunk_count: 0,
        stat: crate::git::FileStat::Renamed,
    };
    for (width, expected) in [
        (
            960.,
            "src/ui/context/bedrock.rs -> reviewable-ai/src/bedrock.rs",
        ),
        (270., "{context -> src}/bedrock.rs"),
    ] {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                widgets::title(
                    ui,
                    &widgets::Title {
                        path: &file.path,
                        change: Some(&file),
                        notice: "",
                    },
                );
            });
        });
        output.textures_delta.clear();
        assert!(
            output.shapes.iter().any(|item| matches!(&item.shape,
                egui::Shape::Text(t) if t.galley.text() == expected && !t.galley.elided
            )),
            "missing visible move {expected} at width {width}"
        );
    }
}

#[test]
fn trailing_marker_is_a_scroll_target_but_not_copied_source() {
    use crate::ui::{CodeState, DiffMode, DiffOrigin, SourceDocument};
    for (patch, expected) in [
        ("@@ -1,3 +1 @@\n kept\n-one\n-two\n", "kept"),
        ("@@ -1,3 +1,2 @@\n kept\n \n-gone\n", "kept\n"),
    ] {
        let center = SourceDocument::diff(
            "demo".into(),
            crate::diff::parse_unified(patch),
            DiffOrigin::Gitoxide,
        );
        let SourceDocument::Diff { cache, .. } = &center else {
            unreachable!()
        };
        let mut code = CodeState::default();
        code.select_all(&center, DiffMode::Unified, 0);
        let all = code.selection.unwrap();
        let lines = super::selection::center_lines(&center, DiffMode::Unified, 0);
        let refs: Vec<_> = lines.iter().map(String::as_str).collect();
        assert_eq!(range_text(&refs, all.anchor, all.head), expected);
        let marker = TextLoc {
            row: cache.unified.rows.len() - 1,
            col: 0,
        };
        assert_eq!(range_text(&refs, all.anchor, marker), expected);
        assert_eq!(all.head.row + 1, marker.row);
        assert_eq!(cache.unified_to_split.len(), cache.unified.rows.len());
        assert_eq!(cache.unified_to_split[marker.row], marker.row);
    }
}

#[test]
fn trailing_marker_skips_unpaired_deletions_from_a_replacement() {
    let parsed = crate::diff::parse_unified("@@ -1,3 +1 @@\n-a\n-b\n+x\n-c\n");
    let cache =
        crate::ui::DiffCache::new(&parsed, &std::sync::atomic::AtomicBool::new(false), || {})
            .unwrap();
    assert_eq!(cache.unified_to_split, [0, 2]);
}

#[test]
fn wrapped_resize_does_not_rescan_offscreen_text() {
    let ctx = egui::Context::default();
    let mut app = crate::ui::ReviewApp::new(None);
    let source = format!("\t{}\n", "ab字".repeat(50)).repeat(512);
    app.session = Some(crate::ui::fixtures::file_session(
        std::path::PathBuf::new(),
        crate::symbols::SymbolIndex::default(),
        "src/lib.rs",
        &source,
    ));
    app.line_wrap = super::LineWrap::Wrap;
    let mut heights = Vec::new();
    for width in [960., 450.] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 240.),
            )),
            ..Default::default()
        };
        super::wrap::SCANS.set(0);
        ctx.run_ui(input, |ui| paint_open_file(&mut app, ui))
            .drop_without_applying_deltas();
        let layout = &app.code.viewer_layout.as_ref().expect("file layout").layout;
        heights.push(layout.strips[500].height);
    }
    assert!(heights[1] > heights[0], "offscreen row must reflow");
    assert_eq!(super::wrap::SCANS.get(), 0, "resize scanned source lines");
}

#[test]
fn cancelled_document_builds_no_renderable_center() {
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let parsed = crate::diff::parse_unified("@@ -1 +1 @@\n-before\n+after\n");
    assert!(matches!(
        crate::ui::SourceDocument::prepare_diff(
            "test.rs".into(),
            parsed,
            crate::ui::DiffOrigin::Gitoxide,
            &cancel
        ),
        crate::ui::SourceDocument::None
    ));
    assert!(matches!(
        crate::ui::SourceDocument::prepare_file(
            "test.rs".into(),
            vec!["text".to_owned()].into(),
            crate::ui::FileExtent::Full,
            &cancel
        ),
        crate::ui::SourceDocument::None
    ));
}

#[test]
fn navigation_during_hunk_scan_stops_before_building_the_unified_model() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let cancel = AtomicBool::new(false);
    let parsed = crate::diff::parse_unified(&format!(
        "@@ -1,1024 +1,1024 @@\n{}",
        " unchanged\n".repeat(1024)
    ));
    let mut ticks = 0;
    let result = crate::ui::DiffCache::new(&parsed, &cancel, || {
        ticks += 1;
        cancel.store(true, Ordering::Relaxed);
    });
    assert!(result.is_none());
    assert_eq!(ticks, 1);
}

#[test]
fn modifier_underline_distinguishes_template_text_from_a_local_use() {
    let path = "template.js";
    let source = "function f(item) {\n    return `item ${item}`;\n}";
    let dir = crate::test_support::TempDir::with_files("template", &[(path, source)]);
    let index = crate::symbols::index_repo(&dir);
    let line = source.lines().nth(1).unwrap();
    let highlight = crate::highlight::highlight_source(path, source).unwrap();
    let names = |at| {
        underline_names(
            line,
            &highlight.lines[1],
            &index,
            path,
            2,
            Some("item"),
            Some(at),
        )
    };
    assert_eq!(names(12), Vec::<String>::new());
    assert_eq!(names(19), vec!["item".to_owned()]);
}

#[test]
fn horizontal_scroll_keeps_line_numbers_and_gutter_hits_in_place() {
    let mut app = open_file_app();
    let long = "value + ".repeat(80);
    let patch = format!("@@ -1,2 +1,2 @@\n short\n-old\n+{long}\n");
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::diff(
        "lib.rs".to_owned(),
        crate::diff::parse_unified(&patch),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.diff_mode = crate::ui::DiffMode::Unified;
    app.line_wrap = super::LineWrap::Scroll;
    let ctx = egui::Context::default();
    let paint = |app: &mut crate::ui::ReviewApp, events| {
        let output = paint_deletion_input(&ctx, app, events);
        let position = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some((t.pos, shape.clip_rect))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing painted text {label:?}"))
        };
        let code = position(&long);
        let faded = output.shapes.iter().any(|shape| {
            let egui::Shape::Mesh(mesh) = &shape.shape else {
                return false;
            };
            let bounds = mesh.calc_bounds();
            (bounds.left() - code.1.left()).abs() < 0.5
                && bounds.contains(code.1.left_center())
                && mesh
                    .vertices
                    .iter()
                    .any(|v| (v.pos.x - bounds.left()).abs() < 0.5 && v.color.a() > 0)
                && mesh
                    .vertices
                    .iter()
                    .any(|v| (v.pos.x - bounds.right()).abs() < 0.5 && v.color.a() == 0)
        });
        let result = (position("    1").0, position("+   2").0, code, faded);
        output.drop_without_applying_deltas();
        result
    };
    paint(&mut app, vec![]);
    let (short, added, (origin, _), faded) = paint(&mut app, vec![]);
    assert!(!faded, "the start of the line should be fully legible");
    let pointer = app.code.viewport.expect("viewport").center();
    paint(
        &mut app,
        vec![
            egui::Event::PointerMoved(pointer),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(-1800., 0.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let (first, second, (scrolled, clip), faded) = paint(&mut app, vec![]);
    assert!(
        scrolled.x < origin.x - 100.,
        "code should scroll past the gutter"
    );
    assert_eq!((first, second), (short, added));
    assert!(faded, "clipped code should fade at the gutter");
    assert!(
        clip.left() >= origin.x,
        "code must be clipped at the gutter"
    );
    for (pos, line) in [(short, 1), (added, 2)] {
        let gutter_pos = pos + egui::vec2(8., 5.);
        assert_eq!(
            super::selection::gutter_line_at(&app.code.geoms, gutter_pos),
            Some((0, line))
        );
        assert!(super::selection::loc_at(&app.code.geoms, gutter_pos).is_none());
    }
}

#[test]
fn horizontal_scroll_keeps_file_hover_and_trackpad_bounce_out_of_the_gutter() {
    let mut app = open_file_app();
    app.line_wrap = super::LineWrap::Scroll;
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::file(
        "lib.rs".to_owned(),
        vec!["long_identifier".repeat(30)],
        crate::ui::FileExtent::Full,
    );
    let ctx = egui::Context::default();
    let frame = |app: &mut crate::ui::ReviewApp, events| {
        let mut hit = None;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800., 400.),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            app.begin_frame_selection(ui.ctx());
            hit = paint_file_hit(app, ui);
            app.finish_frame_selection(ui.ctx());
        })
        .drop_without_applying_deltas();
        hit
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let row = &app.code.geoms[0];
    let left = row.text_left;
    let pos = egui::pos2(left + 15., row.rect.center().y);
    let pan = |delta| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(delta, 0.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Trackpad,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    frame(&mut app, pan(-80.));
    let hit = frame(&mut app, vec![]).expect("visible part of identifier");
    assert!(app.code.geoms[0].origin.x < left);
    assert_eq!(hit.token.left(), left, "underline must stop at the gutter");
    frame(&mut app, pan(240.));
    frame(&mut app, vec![]);
    assert!(app.code.geoms[0].origin.x > left, "exercise rubber banding");
    assert_eq!(app.code.geoms[0].text_left, left);
}

#[test]
fn deleted_lines_share_horizontal_scroll_with_the_diff() {
    let mut app = open_file_app();
    let old = format!("old_{}", "abcdefghij".repeat(45));
    let new = format!("new_{}", "abcdefghij".repeat(20));
    let patch = format!("@@ -1 +1 @@\n-{old}\n+{new}\n");
    app.session.as_mut().expect("session").center = crate::ui::SourceDocument::diff(
        "lib.rs".to_owned(),
        crate::diff::parse_unified(&patch),
        crate::ui::DiffOrigin::Gitoxide,
    );
    app.diff_mode = crate::ui::DiffMode::Unified;
    app.line_wrap = super::LineWrap::Scroll;
    let ctx = egui::Context::default();
    let paint = |app: &mut crate::ui::ReviewApp, events| {
        let output = paint_deletion_input(&ctx, app, events);
        let x = |label: &str| {
            output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.x),
                _ => None,
            })
        };
        let result = (x(&new), x(&old), x("+   1"), x("-   1"));
        output.drop_without_applying_deltas();
        result
    };
    let wheel = |pos, dx| {
        // Start each gesture explicitly so egui doesn't smooth successive
        // wheel events together when the direction changes.
        let event = |phase, x| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(x, 0.),
            phase,
            source: egui::MouseWheelSource::Trackpad,
            modifiers: egui::Modifiers::NONE,
        };
        vec![
            egui::Event::PointerMoved(pos),
            event(egui::TouchPhase::Start, 0.),
            event(egui::TouchPhase::Move, dx),
        ]
    };
    paint(&mut app, vec![]);
    let (start, _, gutter, _) = paint(&mut app, vec![]);
    let pane = app.code.viewport.expect("diff").center();
    paint(&mut app, wheel(pane, -180.));
    app.open_deletion = Some(0);
    paint(&mut app, vec![]);
    let aligned = |app: &mut crate::ui::ReviewApp| {
        let (added, deleted, plus, minus) = paint(app, vec![]);
        assert_eq!((plus, minus), (gutter, gutter));
        assert_eq!(added, deleted, "old and new columns must line up");
        added.expect("added line")
    };
    let opened = aligned(&mut app);
    assert!(opened < start.expect("initial line") - 10.);
    let popup = app.deletion_popup.expect("popup").center();
    paint(&mut app, wheel(popup, -240.));
    let moved = aligned(&mut app);
    assert!(moved < opened - 10., "the popup should scroll the diff");
    paint(&mut app, wheel(pane, 120.));
    assert!(
        aligned(&mut app) > moved + 10.,
        "the diff should scroll the popup"
    );
    let before = aligned(&mut app);
    for _ in 0..8 {
        paint(&mut app, wheel(popup, -0.25));
        aligned(&mut app);
    }
    assert!(
        aligned(&mut app) < before - 1.,
        "small trackpad movements should accumulate"
    );
    // Reverse a trackpad gesture before the left-edge bounce settles.
    paint(&mut app, wheel(pane, 450.));
    let (bounced, old_x, _, _) = paint(&mut app, wheel(pane, -240.));
    assert_eq!(bounced, old_x);
    assert!(bounced.expect("bounced row") > start.expect("initial line"));
    assert!(
        aligned(&mut app) < start.expect("initial line"),
        "the popup must not undo a reversal in the diff"
    );
    // The deletion extends far beyond the right edge of the replacement.
    for _ in 0..8 {
        paint(&mut app, wheel(popup, -300.));
        aligned(&mut app);
    }
    assert!(
        aligned(&mut app) < -800.,
        "the shorter replacement must not cap scrolling"
    );
}
#[test]
fn hunk_hover_targets_only_changed_lines_and_yields_to_drag() {
    use crate::shell::ComposerMode;
    use crate::ui::{DiffMode, DiffOrigin, NavMode, SourceDocument};
    for (action, expected) in [
        (Some(ComposerMode::AskAi), (2, 5)),
        (Some(ComposerMode::ReviewComment), (2, 5)),
        (None, (3, 4)),
    ] {
        let mut app = open_file_app();
        app.nav_mode = NavMode::Zen;
        app.diff_mode = DiffMode::Unified;
        app.session.as_mut().unwrap().center = SourceDocument::diff(
            "src/demo.rs".into(),
            crate::diff::parse_unified(
                "@@ -1,2 +1,6 @@\n before\n+one\n+two\n+three\n+four\n after",
            ),
            DiffOrigin::Gitoxide,
        );
        let ctx = egui::Context::default();
        run_code_frame(&mut app, &ctx, 0.1, None, None);
        let point = |line| {
            let row = app
                .code
                .geoms
                .iter()
                .find(|r| r.line_no == Some(line))
                .unwrap();
            egui::pos2(row.rect.left() + 12., row.rect.center().y)
        };
        let (context, start, end) = (point(1), point(3), point(4));
        run_code_frame(&mut app, &ctx, 0.2, Some(context), None);
        assert!(app.code.hunk_preview.is_none());
        run_code_frame(&mut app, &ctx, 0.3, Some(start), None);
        run_code_frame(&mut app, &ctx, 0.4, Some(start), None);
        let bar = app.code.hunk_preview.unwrap().bar;
        assert!(app.draft.is_none());
        if let Some(mode) = action {
            let button = bar.left_center()
                + egui::vec2(
                    if mode == ComposerMode::AskAi {
                        32.
                    } else {
                        120.
                    },
                    0.,
                );
            run_code_frame(&mut app, &ctx, 0.5, Some(button), None);
            run_code_frame(&mut app, &ctx, 0.6, Some(button), Some(true));
            run_code_frame(&mut app, &ctx, 0.7, Some(button), Some(false));
        } else {
            run_code_frame(&mut app, &ctx, 0.5, Some(start), Some(true));
            run_code_frame(&mut app, &ctx, 0.6, Some(end), None);
            assert!(app.code.hunk_preview.is_none());
            run_code_frame(&mut app, &ctx, 0.7, Some(end), Some(false));
            run_code_frame(&mut app, &ctx, 0.8, None, None);
            assert!(
                app.code.hunk_preview.is_none(),
                "a release must leave the selection unobstructed"
            );
        }
        let draft = app.draft.as_ref().expect("opened a draft");
        assert_eq!(draft.mode, action.unwrap_or(ComposerMode::ReviewComment));
        assert_eq!((draft.start_line, draft.end_line), expected);
        assert_eq!(app.nav.visual_line_range(), Some(expected));
        assert!(app.code.selection.is_none());
    }
}

#[test]
fn hunk_hover_leaves_deletion_chips_available() {
    check_hunk_hover(crate::ui::DiffMode::Unified, 0.5);
}

#[test]
fn hunk_hover_keeps_the_opposite_gutter_draggable() {
    // Match the pane widths of a narrow window in the fixed 900-point test host.
    for ratio in [0.2, 0.09] {
        check_hunk_hover(crate::ui::DiffMode::Split, ratio);
    }
}

fn check_hunk_hover(mode: crate::ui::DiffMode, ratio: f32) {
    use crate::ui::{DiffMode, DiffOrigin, SourceDocument};
    let mut app = open_file_app();
    app.session.as_mut().unwrap().center = SourceDocument::diff(
        "src/demo.rs".into(),
        crate::diff::parse_unified("@@ -1 +1 @@\n-old\n+new"),
        DiffOrigin::Gitoxide,
    );
    app.diff_mode = mode;
    app.before_pane_width_share = ratio;
    let ctx = egui::Context::default();
    run_code_frame(&mut app, &ctx, 0.1, None, None);
    run_code_frame(&mut app, &ctx, 0.5, None, None);
    if mode == DiffMode::Unified {
        let chip = app.code.deletion_marks[0].rect.center();
        run_code_frame(&mut app, &ctx, 0.6, Some(chip), None);
        assert!(
            app.code.hunk_preview.is_none(),
            "the chip belongs to the deletion popup"
        );
    } else {
        let gutter = |side| {
            let row = app
                .code
                .geoms
                .iter()
                .find(|r| r.display_pane.index() == side && r.line_no == Some(1))
                .unwrap();
            egui::Rect::from_x_y_ranges(row.rect.left()..=row.text_left, row.rect.y_range())
        };
        let left = gutter(0).center();
        let right =
            egui::Rect::from_x_y_ranges(gutter(1).x_range(), app.code.viewport.unwrap().y_range());
        run_code_frame(&mut app, &ctx, 0.6, Some(left), None);
        assert!(
            !app.code.hunk_preview.unwrap().bar.intersects(right),
            "the opposite gutter must remain draggable"
        );
    }
}

#[test]
fn hunk_toolbar_stays_above_the_first_line_and_accepts_diagonal_approach() {
    use crate::ui::{DiffMode, DiffOrigin, SourceDocument};
    let mut app = open_file_app();
    app.diff_mode = DiffMode::Unified;
    app.session.as_mut().unwrap().center = SourceDocument::diff(
        "src/demo.rs".into(),
        crate::diff::parse_unified(
            "@@ -1,4 +1,8 @@\n first\n second\n third\n fourth\n+one\n+two\n+three\n+four",
        ),
        DiffOrigin::Gitoxide,
    );
    let ctx = egui::Context::default();
    run_code_frame(&mut app, &ctx, 0.1, None, None);
    let gutter = |line| {
        let row = app
            .code
            .geoms
            .iter()
            .find(|r| r.line_no == Some(line))
            .unwrap();
        egui::Rect::from_x_y_ranges(row.rect.left()..=row.text_left, row.rect.y_range())
    };
    let (first, last) = (gutter(5), gutter(8));
    run_code_frame(&mut app, &ctx, 0.2, Some(first.center()), None);
    let bar = app.code.hunk_preview.unwrap().bar;
    assert!(bar.bottom() <= first.top());
    let button = bar.left_center() + egui::vec2(32., 0.);
    for step in 0..=10_u8 {
        let pos = last.center().lerp(button, f32::from(step) / 10.);
        run_code_frame(
            &mut app,
            &ctx,
            0.3 + f64::from(step) * 0.05,
            Some(pos),
            None,
        );
        assert_eq!(app.code.hunk_preview.unwrap().bar, bar);
    }
    run_code_frame(&mut app, &ctx, 0.9, Some(button), Some(true));
    run_code_frame(&mut app, &ctx, 1., Some(button), Some(false));
    let draft = app.draft.unwrap();
    assert_eq!((draft.start_line, draft.end_line), (5, 8));
    assert_eq!(draft.mode, crate::shell::ComposerMode::AskAi);
}

#[test]
fn hunk_toolbar_never_blocks_a_drag_from_a_collapsed_pane() {
    use crate::ui::{DiffMode, DiffOrigin, SourceDocument};
    let mut app = open_file_app();
    app.diff_mode = DiffMode::Split;
    app.before_pane_width_share = 0.09;
    app.session.as_mut().unwrap().center = SourceDocument::diff(
        "src/demo.rs".into(),
        crate::diff::parse_unified("@@ -1,5 +1 @@\n-one\n-two\n-three\n-four\n-five\n+new"),
        DiffOrigin::Gitoxide,
    );
    let ctx = egui::Context::default();
    run_code_frame(&mut app, &ctx, 0.1, None, None);
    run_code_frame(&mut app, &ctx, 0.5, None, None);
    let point = |line| {
        let row = app
            .code
            .geoms
            .iter()
            .find(|r| r.display_pane.index() == 0 && r.line_no == Some(line))
            .unwrap();
        egui::pos2(row.rect.left() + 50., row.rect.center().y)
    };
    let (start, end, last) = (point(3), point(4), point(5));
    run_code_frame(&mut app, &ctx, 0.6, Some(start), None);
    let bar = app.code.hunk_preview.unwrap().bar;
    assert!(!bar.contains(start));
    run_code_frame(&mut app, &ctx, 0.62, Some(last), None);
    assert_eq!(app.code.hunk_preview.unwrap().bar, bar);
    run_code_frame(&mut app, &ctx, 0.65, Some(start), None);
    run_code_frame(&mut app, &ctx, 0.7, Some(start), Some(true));
    run_code_frame(&mut app, &ctx, 0.8, Some(end), None);
    run_code_frame(&mut app, &ctx, 0.9, Some(end), Some(false));
    let draft = app.draft.unwrap();
    assert_eq!((draft.start_line, draft.end_line), (3, 4));
}

fn underline_names(
    text: &str,
    tokens: &[crate::highlight::TokenSpan],
    index: &crate::symbols::SymbolIndex,
    file: &str,
    line: u32,
    hovered: Option<&str>,
    at_byte: Option<u32>,
) -> Vec<String> {
    let Some(name) = hovered else {
        return Vec::new();
    };
    let Some(byte) = at_byte.map(crate::idx).or_else(|| text.find(name)) else {
        return Vec::new();
    };
    let source = crate::analysis::interaction::SourceLine {
        text,
        tokens,
        file,
        diff_kind: None,
        number: Some(line),
        index: Some(index),
    };
    source
        .target(text[..byte].chars().count())
        .filter(|t| t.name == name && t.actions.definition)
        .map(|t| t.name.to_owned())
        .into_iter()
        .collect()
}
