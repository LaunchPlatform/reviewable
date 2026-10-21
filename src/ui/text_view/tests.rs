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
    let greet = super::hover::HoverHit {
        name: "greet".to_owned(),
        file: "src/near.rs".to_owned(),
        line: Some(3),
        start: 0,
        end: 5,
        side: 0,
        token: symbol,
        toolbar_ok: true,
        explain: None,
    };
    let under = super::hover::HoverHit {
        name: "message".to_owned(),
        file: "src/near.rs".to_owned(),
        line: Some(2),
        start: 0,
        end: 7,
        side: 0,
        token: egui::Rect::from_min_max(egui::pos2(40.0, 64.0), egui::pos2(100.0, 78.0)),
        toolbar_ok: false,
        explain: None,
    };
    let mut other_fn = under.clone();
    other_fn.name = "other_fn".to_owned();
    other_fn.toolbar_ok = true;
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
        name: "greet".to_owned(),
        file: "src/near.rs".to_owned(),
        line: Some(3),
        start: 0,
        end: 5,
        side: 0,
        token: symbol,
        bar: Some(toolbar),
        explain: None,
    });
    let switched = step_hover(
        opened,
        far.center(),
        Some(super::hover::HoverHit {
            name: "other_fn".to_owned(),
            file: "src/far.rs".to_owned(),
            line: Some(9),
            start: 0,
            end: 8,
            side: 0,
            token: far,
            toolbar_ok: true,
            explain: None,
        }),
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
    let settled = super::hover::settle_hover(hover, Some(pos), hit, false, false);
    super::hover::finish_hover(settled, Some(pos), Some(toolbar), false)
}
#[test]
fn a_scroll_frame_keeps_the_toolbar_until_the_pane_settles() {
    let toolbar = egui::Rect::from_min_max(egui::pos2(40.0, 40.0), egui::pos2(220.0, 64.0));
    let moved = egui::Rect::from_min_max(egui::pos2(40.0, 140.0), egui::pos2(90.0, 156.0));
    let outside = egui::pos2(50.0, 200.0);
    assert!(!super::hover::hover_region(moved, toolbar).contains(outside));
    let open = Some(crate::ui::Hover {
        name: "greet".to_owned(),
        file: "src/near.rs".to_owned(),
        line: Some(3),
        start: 4,
        end: 9,
        side: 1,
        token: moved,
        bar: Some(toolbar),
        explain: None,
    });
    let kept = super::hover::finish_hover(
        super::hover::settle_hover(open.clone(), Some(outside), None, false, true),
        Some(outside),
        Some(toolbar),
        true,
    );
    let kept = kept.expect("scroll keeps the symbol");
    assert_eq!(kept.name, "greet");
    assert_eq!(kept.start, 4);
    assert_eq!(kept.side, 1);
    assert!(
        super::hover::finish_hover(
            super::hover::settle_hover(Some(kept), Some(outside), None, false, false),
            Some(outside),
            Some(toolbar),
            false,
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
        super::row::hovered_underline_names(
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
    assert!(
        super::row::hovered_underline_names(
            call,
            &[],
            &index,
            "Box.java",
            call_line,
            Some("put"),
            Some(call_col),
        )
        .is_empty()
    );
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
    let names = |hovered: Option<&str>| {
        super::row::hovered_underline_names(line, &[], &index, "src/near.rs", 3, hovered, None)
    };
    assert_eq!(names(Some("message")), vec!["message".to_owned()]);
    assert_eq!(names(Some("greet")), vec!["greet".to_owned()]);
    assert!(names(None).is_empty());
    assert!(names(Some("let")).is_empty());
    assert!(names(Some("plain")).is_empty());
}
#[test]
fn double_click_inside_show_cursor_selects_that_word_only() {
    let text = "self.show_cursor(";
    let inside = text.find("show_cursor").unwrap() + 2;
    let selection = super::selection::word_selection(text, inside, 0, 0).unwrap();
    assert!(!selection.dragging);
    assert_eq!(
        super::selection::range_text(&[text], selection.anchor, selection.head),
        "show_cursor"
    );
    let self_word = super::selection::word_selection(text, 1, 0, 0).unwrap();
    assert_eq!(
        super::selection::range_text(&[text], self_word.anchor, self_word.head),
        "self"
    );
    assert!(super::selection::word_selection(text, text.find('.').unwrap(), 0, 0).is_none());
    assert!(super::selection::word_selection(text, text.find('(').unwrap(), 0, 0).is_none());
    let unicode = "名前_2";
    let wide = super::selection::word_selection(unicode, 1, 0, 0).unwrap();
    assert_eq!(
        super::selection::range_text(&[unicode], wide.anchor, wide.head),
        "名前_2"
    );
    assert!(!super::pointer::pointer_wants_jump(true, true));
    assert!(super::pointer::pointer_wants_jump(true, false));
    assert!(!super::pointer::pointer_wants_jump(false, true));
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
    let before_row = hover_geom(origin, 134, 0, galley.clone());
    let after_row = hover_geom(origin + delta, 134, 0, galley.clone());
    let other_line = hover_geom(egui::pos2(90.0, 300.0), 200, 0, galley.clone());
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
    let (bar_before, _) = super::hover::toolbar_anchor(cached, screen);
    let (bar_after, _) = super::hover::toolbar_anchor(drawn, screen);
    assert!((bar_after.x - bar_before.x - delta.x).abs() < 0.5);
    assert!((bar_after.y - bar_before.y - delta.y).abs() < 0.5);
    let above = hover_geom(egui::pos2(90.0, 8.0), 134, 0, galley.clone());
    assert!(super::hover::relocated_token(anchor, &[above], viewport).is_none());
    let below = hover_geom(egui::pos2(90.0, 700.0), 134, 0, galley.clone());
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
        row: 0,
        side,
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
fn toolbar_underline_stays_on_the_anchored_symbol() {
    let token = egui::Rect::from_min_max(egui::pos2(100.0, 80.0), egui::pos2(180.0, 98.0));
    let bar = egui::Rect::from_min_max(egui::pos2(100.0, 40.0), egui::pos2(280.0, 64.0));
    let gap = egui::pos2(140.0, 72.0);
    assert!(super::hover::hover_region(token, bar).contains(gap));
    assert!(super::hover::hover_region(token, bar).contains(bar.center()));
    assert_eq!(
        super::hover::toolbar_underline_name(Some("show_cursor"), true).as_deref(),
        Some("show_cursor")
    );
    assert!(super::hover::toolbar_underline_name(Some("show_cursor"), false).is_none());
    let segment = super::hover::anchored_underline(token);
    assert!((segment[0].x - token.left()).abs() < 0.1);
    assert!((segment[1].x - token.right()).abs() < 0.1);
    assert!((segment[0].y - (token.bottom() - 1.0)).abs() < 0.1);
    assert!(segment[0].y > gap.y);
}
#[test]
fn divider_ratio_changes_when_dragged() {
    let start = 0.5;
    let next = super::dragged_split_ratio(100.0, 400.0, 400.0);
    assert!((next - 0.75).abs() < 0.001);
    assert!(next != start);
    assert!((super::dragged_split_ratio(100.0, 400.0, 0.0) - 0.15).abs() < 0.001);
    assert!((super::dragged_split_ratio(100.0, 400.0, 10_000.0) - 0.85).abs() < 0.001);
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
        mark.address = reviewable_model::line_address(Some(oid), "src/a.rs", mark.line);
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
        assert_eq!(address.line(), Some(mark.line));
        assert!(mark.address.starts_with("reviewable://commit/"));
        let cmd = super::hunks::hunk_reveal(mark, false, Some(&unified));
        let crate::ui::Cmd::RevealHunk { line, row, nav } = cmd else {
            panic!("hunk buttons reveal a viewport row");
        };
        assert_eq!(line, mark.line);
        assert_eq!(nav, unified.rows[mark.unified_row].new_no);
        let index = super::document::scrolled_row(row, rows).unwrap();
        assert_eq!(index, mark.unified_row);
        assert_eq!(row, crate::diff::hunk_scroll_row(mark, false));
        landed.push(index);
        current = mark.line;
    }
    assert_eq!(landed, vec![0, 2, 4]);
    let beta = marks.iter().find(|mark| mark.line == 40).unwrap();
    assert_ne!(
        super::document::scrolled_row(beta.line, rows),
        Some(beta.unified_row)
    );

    let split = super::hunks::hunk_reveal(&marks[1], true, None);
    let crate::ui::Cmd::RevealHunk { row, nav, .. } = split else {
        panic!("split reveal");
    };
    assert_eq!(nav, Some(marks[1].line));
    assert_eq!(
        super::document::scrolled_row(row, parsed.rows.len()),
        Some(marks[1].split_row)
    );
    assert_ne!(marks[1].split_row, (marks[1].line as usize) - 1);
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
        let cmd = super::hunks::hunk_reveal(mark, false, Some(&unified));
        let crate::ui::Cmd::RevealHunk { line, row, .. } = cmd else {
            panic!("next hunk reveals a row");
        };
        assert_eq!(line, mark.line);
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
    let split = super::hunks::hunk_reveal(&marks[1], true, None);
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
fn hunk_toolbar_is_previous_counter_and_next() {
    assert!(super::hunks::hunk_toolbar(&[], 0).is_none());
    let mut diff = String::from("@@ -1,24 +1,36 @@\n");
    for region in 1..=12 {
        diff.push_str(" kept\n");
        diff.push_str(&format!("+region {region}\n"));
    }
    let parsed = crate::diff::parse_unified(&diff);
    let marks = crate::diff::hunk_marks(&parsed.lines);
    assert_eq!(marks.len(), 12);
    let fourth = super::hunks::hunk_toolbar(&marks, marks[3].line).unwrap();
    assert_eq!(fourth.widgets(), ["Previous hunk", "4 / 12", "Next hunk"]);
    assert_ne!(fourth.widgets().len(), marks.len());
    assert!(fourth.previous);
    assert!(fourth.next);
    let later = crate::diff::next_hunk(&marks, marks[3].line).unwrap();
    assert_eq!(later.line, marks[4].line);
    assert_ne!(later.unified_row, marks[0].unified_row);
    assert_eq!(
        super::hunks::hunk_toolbar(&marks, later.line)
            .unwrap()
            .counter,
        "5 / 12"
    );
    assert_eq!(
        super::hunks::hunk_toolbar(&marks, marks[11].line)
            .unwrap()
            .counter,
        "12 / 12"
    );
    let wrapped = crate::diff::next_hunk(&marks, marks[11].line).unwrap();
    assert_eq!(wrapped.line, marks[0].line);
    assert_eq!(
        super::hunks::hunk_toolbar(&marks, wrapped.line)
            .unwrap()
            .counter,
        "1 / 12"
    );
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
    let from_last = crate::diff::next_hunk(&marks, marks[2].line).unwrap();
    assert_eq!(from_last.line, marks[0].line);
    assert_ne!(from_last.unified_row, marks[2].unified_row);
    assert_eq!(
        super::hunks::hunk_toolbar(&marks, from_last.line)
            .unwrap()
            .counter,
        "1 / 3"
    );
    let from_first = crate::diff::prev_hunk(&marks, marks[0].line).unwrap();
    assert_eq!(from_first.line, marks[2].line);
    assert_ne!(from_first.split_row, marks[0].split_row);
    assert_eq!(
        super::hunks::hunk_toolbar(&marks, from_first.line)
            .unwrap()
            .counter,
        "3 / 3"
    );
    assert_eq!(
        super::hunks::hunk_toolbar(&marks, marks[1].line)
            .unwrap()
            .counter,
        "2 / 3"
    );

    let one =
        crate::diff::hunk_marks(&crate::diff::parse_unified("@@ -4,1 +4,1 @@\n only\n").lines);
    assert_eq!(one.len(), 1);
    assert_eq!(
        crate::diff::next_hunk(&one, one[0].line).map(|mark| mark.line),
        Some(one[0].line)
    );
    assert_eq!(
        crate::diff::prev_hunk(&one, one[0].line).map(|mark| mark.line),
        Some(one[0].line)
    );
    assert_eq!(
        super::hunks::hunk_toolbar(&one, one[0].line)
            .unwrap()
            .counter,
        "1 / 1"
    );
    assert!(super::hunks::hunk_toolbar(&[], 0).is_none());
}

fn code_claim() -> super::pointer::PointerClaim {
    super::pointer::PointerClaim {
        pressed: true,
        down: true,
        released: false,
        press_in_code: true,
        code_owns_pointer: true,
        other_owns_pointer: false,
        over_text: false,
        over_gutter: false,
        selecting: false,
        noting: false,
        jump: false,
        alt: false,
        double_click: false,
        suppress: false,
    }
}

#[test]
fn scrollbar_press_does_not_select_the_text_under_it() {
    let mut claim = code_claim();
    claim.over_text = true;
    claim.code_owns_pointer = false;
    claim.other_owns_pointer = true;
    assert_eq!(
        super::pointer::pointer_intent(claim),
        super::pointer::PointerIntent::None
    );
}

#[test]
fn nav_button_click_does_not_open_the_note_dialogue() {
    let mut claim = code_claim();
    claim.over_gutter = true;
    claim.press_in_code = false;
    claim.code_owns_pointer = false;
    claim.other_owns_pointer = true;
    assert_eq!(
        super::pointer::pointer_intent(claim),
        super::pointer::PointerIntent::None
    );
    claim.pressed = false;
    claim.down = false;
    claim.released = true;
    assert_eq!(
        super::pointer::pointer_intent(claim),
        super::pointer::PointerIntent::None
    );
}

#[test]
fn press_in_the_code_viewport_selects_text_and_can_open_a_note() {
    let mut text = code_claim();
    text.over_text = true;
    assert_eq!(
        super::pointer::pointer_intent(text),
        super::pointer::PointerIntent::SelectText
    );

    let mut gutter = code_claim();
    gutter.over_gutter = true;
    assert_eq!(
        super::pointer::pointer_intent(gutter),
        super::pointer::PointerIntent::StartNote
    );

    gutter.pressed = false;
    gutter.down = false;
    gutter.released = true;
    gutter.noting = true;
    gutter.code_owns_pointer = false;
    gutter.press_in_code = false;
    assert_eq!(
        super::pointer::pointer_intent(gutter),
        super::pointer::PointerIntent::OpenNote
    );
}

#[test]
fn code_drag_keeps_selecting_when_the_pointer_crosses_a_bar() {
    let mut claim = code_claim();
    claim.pressed = false;
    claim.selecting = true;
    claim.over_text = true;
    assert_eq!(
        super::pointer::pointer_intent(claim),
        super::pointer::PointerIntent::DragText
    );

    claim.over_text = false;
    claim.code_owns_pointer = false;
    claim.other_owns_pointer = true;
    claim.press_in_code = true;
    assert_eq!(
        super::pointer::pointer_intent(claim),
        super::pointer::PointerIntent::DragText
    );
}

#[test]
fn a_line_selection_spans_the_pane_not_the_gutter() {
    let pane = egui::Rect::from_min_size(egui::pos2(0.0, 80.0), egui::vec2(800.0, super::ROW_H));
    let text_x = super::GUTTER_W;
    let band = super::document::note_line_band(pane, text_x);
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
    let right_band = super::document::note_line_band(right, right.left() + super::GUTTER_W);
    assert!((right_band.width() - 300.0).abs() < 0.5);
    assert!((right_band.left() - 420.0).abs() < 0.5);
    assert!(right_band.width() > super::GUTTER_W + 40.0);
}

#[test]
fn a_three_line_selection_is_full_rows_without_a_gap() {
    let width = 640.0;
    let text_x = super::GUTTER_W + 12.0;
    let bands: Vec<_> = (0..3)
        .map(|index| {
            let row = egui::Rect::from_min_size(
                egui::pos2(16.0, 40.0 + index as f32 * super::ROW_H),
                egui::vec2(width, super::ROW_H),
            );
            super::document::note_line_band(row, text_x)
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
fn split_block_column_does_not_cross_the_divider() {
    let full = 500.0;
    let (left_x, left_w) = super::document::block_column(full, 0.35, 0);
    let (right_x, right_w) = super::document::block_column(full, 0.35, 1);
    assert!(left_w > 40.0);
    assert!(right_w > 40.0);
    assert!(left_x + left_w <= right_x + 0.01);
    assert!((left_x + left_w + super::SPLIT_GAP - right_x).abs() < 0.01);
    assert!((right_x + right_w - full).abs() < 0.01);
}
