//! Code mini-map stories: unified diff, split two-bar diff, large file with tiny hunks,
//! read-only file, and async loading state.

use crate::ui::{DocumentMinimap, MinimapSourceKey, appearance::Shade};
use std::fmt::Write as _;
use std::sync::Arc;

use super::Story;
use super::StoryState;
use crate::diff::DiffLayout;
use crate::diff::parse_unified;
use crate::ui::kit::AnnotationKind;
use crate::ui::minimap::MinimapEvent;
use crate::ui::minimap::MinimapLoadState;
use crate::ui::minimap::MinimapMode;
use crate::ui::minimap::MinimapProps;
use crate::ui::minimap::MinimapTextureCache;
use crate::ui::minimap::MinimapViewport;
use crate::ui::viewer::AnnotationAnchor;
use crate::ui::viewer::BlockSpan;

const GROUP: &str = "Mini-map";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Code",
            tags: &["navigation", "diff", "layout"],
            group: GROUP,
            name: "Unified and Split transition",
            make: || Box::new(Transition::new()),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "diff"],
            group: GROUP,
            name: "Unified diff",
            make: || Box::new(Fixture::diff(DiffLayout::Unified, DiffSize::Medium)),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "diff", "layout"],
            group: GROUP,
            name: "Split diff (two bars)",
            make: || Box::new(Fixture::diff(DiffLayout::Split, DiffSize::Medium)),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "diff", "layout"],
            group: GROUP,
            name: "Large file with tiny hunks",
            make: || Box::new(Fixture::diff(DiffLayout::Unified, DiffSize::Large)),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "diff"],
            group: GROUP,
            name: "Read-only file",
            make: || Box::new(Fixture::file()),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "diff", "loading"],
            group: GROUP,
            name: "Loading",
            make: || Box::new(Fixture::loading()),
        },
    ]
}

#[derive(Clone, Copy)]
enum DiffSize {
    Medium,
    Large,
}

struct Fixture {
    mode: MinimapMode,
    source: Option<MinimapSourceKey>,
    map: DocumentMinimap,
    load_state: MinimapLoadState,
    cache: MinimapTextureCache,
    scroll_fraction: f32,
    active_hunk_line: u32,
    last_event: String,
}

impl Fixture {
    fn diff(layout: DiffLayout, size: DiffSize) -> Self {
        let diff_text = match size {
            DiffSize::Medium => medium_diff(),
            DiffSize::Large => large_diff(),
        };
        let parsed = Arc::new(parse_unified(&diff_text));
        let (old_src, new_src) = reconstructed_sides(&parsed);
        let after_highlights =
            crate::highlight::highlight_source("src/minimap_demo.rs", &new_src).map(Arc::new);
        let before_highlights =
            crate::highlight::highlight_source("src/minimap_demo.rs", &old_src).map(Arc::new);
        let source = MinimapSourceKey::Diff {
            parsed,
            layout,
            after_highlights,
            before_highlights,
            shade: Shade::Dark,
        };
        let mode = match layout {
            DiffLayout::Unified => MinimapMode::Single,
            DiffLayout::Split => MinimapMode::Split,
        };
        Self {
            mode,
            source: Some(source),
            map: DocumentMinimap::default(),
            load_state: MinimapLoadState::Idle,
            cache: MinimapTextureCache::default(),
            scroll_fraction: 0.15,
            active_hunk_line: 0,
            last_event: "Click a hunk or drag the rail.".to_owned(),
        }
    }

    fn file() -> Self {
        let mut src = String::new();
        for i in 0..160 {
            let _ = writeln!(
                src,
                "pub fn handler_{i}(value: usize) -> usize {{ value + {i} }}"
            );
        }
        let lines: Arc<[String]> = Arc::from(src.lines().map(str::to_owned).collect::<Vec<_>>());
        let colored = crate::highlight::highlight_source("src/handlers.rs", &src).map(Arc::new);
        let source = MinimapSourceKey::File {
            lines,
            colored,
            shade: Shade::Dark,
        };
        Self {
            mode: MinimapMode::Single,
            source: Some(source),
            map: DocumentMinimap::default(),
            load_state: MinimapLoadState::Idle,
            cache: MinimapTextureCache::default(),
            scroll_fraction: 0.25,
            active_hunk_line: 0,
            last_event: "Click or drag to scroll.".to_owned(),
        }
    }

    fn loading() -> Self {
        Self {
            mode: MinimapMode::Split,
            source: None,
            map: DocumentMinimap::default(),
            load_state: MinimapLoadState::Loading,
            cache: MinimapTextureCache::default(),
            scroll_fraction: 0.0,
            active_hunk_line: 0,
            last_event: "Generating mini-map in background…".to_owned(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        // Use the viewport's cancellable raster worker, including on theme changes.
        if let Some(source) = &mut self.source {
            match source {
                MinimapSourceKey::Diff { shade, .. } | MinimapSourceKey::File { shade, .. } => {
                    *shade = Shade::current(ui);
                }
            }
            self.map.sync(Some(source.clone()), ui.ctx());
            self.map.poll_minimap(ui.ctx());
            self.load_state = self.map.minimap_load_state();
        }
        let total_rows = self
            .map
            .data
            .as_ref()
            .map_or(100, |data| data.total_rows.max(1));
        let visible_frac = (24.0 / crate::count_f32(total_rows)).clamp(0.05, 1.0);
        let top_frac = (self.scroll_fraction * (1.0 - visible_frac)).clamp(0.0, 1.0);
        let bottom_frac = (top_frac + visible_frac).clamp(top_frac, 1.0);

        ui.horizontal(|ui| {
            let frame_rect = egui::Rect::from_min_size(
                ui.cursor().min,
                egui::vec2(crate::ui::minimap::widget_width(self.mode), 460.0),
            );
            let mut rail_ui = ui.new_child(egui::UiBuilder::new().max_rect(frame_rect));
            let anchor = |key, row: usize, side| AnnotationAnchor {
                strip_index: 0,
                key,
                rows_before: row + 1,
                span: match self.mode {
                    MinimapMode::Single => BlockSpan::Full,
                    MinimapMode::Split => BlockSpan::Pane(side),
                },
            };
            let props = MinimapProps {
                annotations: &[anchor(0, 14, 1), anchor(crate::ui::ai::FIRST, 60, 0)],
                alternate: None,
                unified_to_split: None,
                reveal: self.mode.resting_reveal(),
                data: self.map.data.as_ref(),
                load_state: self.load_state,
                viewport: Some(MinimapViewport {
                    annotation_extent: [top_frac, bottom_frac].map(|f| f * 2.),
                    top_frac,
                    bottom_frac,
                }),
                active_hunk_line: self.active_hunk_line,
                hunk_flash: 0.0,
            };
            if let Some(event) = crate::ui::minimap::show(&mut rail_ui, &props, &mut self.cache) {
                match event {
                    MinimapEvent::JumpToHunk { line, row, .. } => {
                        self.active_hunk_line = line;
                        self.scroll_fraction = (crate::count_f32(crate::idx(row))
                            / crate::count_f32(total_rows))
                        .clamp(0.0, 1.0);
                        self.last_event = format!("Jumped to hunk at line {line} (row {row})");
                    }
                    MinimapEvent::JumpToAnnotation { row, key } => {
                        self.scroll_fraction =
                            crate::count_f32(crate::idx(row)) / crate::count_f32(total_rows);
                        let kind = if crate::ui::ai::is_note(key) {
                            "AI annotation"
                        } else {
                            "review comment"
                        };
                        self.last_event = format!("Jumped to {kind} below row {row}");
                    }
                    MinimapEvent::ScrollToRow(row) => {
                        self.scroll_fraction = (crate::count_f32(crate::idx(row))
                            / crate::count_f32(total_rows))
                        .clamp(0.0, 1.0);
                        self.last_event = format!("Scrolled to row {row}");
                    }
                    MinimapEvent::ScrubFraction(frac) => {
                        self.scroll_fraction = frac;
                        self.last_event = format!("Scrubbed to {:.0}%", frac * 100.0);
                    }
                    MinimapEvent::Cancel => {
                        self.map.cancel_by_user();
                        self.load_state = MinimapLoadState::Idle;
                        "Cancelled mini-map generation.".clone_into(&mut self.last_event);
                    }
                }
            }
            ui.advance_cursor_after_rect(frame_rect);
            ui.add_space(16.0);
            ui.vertical(|ui| {
                if self.source.is_some() {
                    for kind in [AnnotationKind::Review, AnnotationKind::Ai] {
                        kind.heading(ui, kind.label());
                    }
                    ui.add_space(8.);
                }
                ui.label(&self.last_event);
                ui.label(format!("active hunk line: {}", self.active_hunk_line));
            });
        });
    }
}

fn medium_diff() -> String {
    let mut diff = String::from("@@ -1,90 +1,106 @@\n");
    for i in 0..12 {
        let _ = writeln!(diff, " fn init_{i}() {{ let base = {i}; }}");
    }
    for i in 0..10 {
        let _ = writeln!(
            diff,
            "+pub fn added_feature_{i}(x: u32) -> u32 {{ x + {i} }}"
        );
    }
    for i in 12..34 {
        let _ = writeln!(diff, " fn keep_{i}() {{ let mid = \"ok\"; }}");
    }
    for i in 0..8 {
        let _ = writeln!(diff, "-fn legacy_code_{i}() {{ panic!(\"old {i}\"); }}");
    }
    for i in 34..60 {
        let _ = writeln!(diff, " fn steady_{i}(flag: u8) -> u8 {{ flag }}");
    }
    for i in 0..5 {
        let _ = writeln!(diff, "-let old_value_{i} = {i} * 2;");
    }
    for i in 0..19 {
        let _ = writeln!(diff, "+let new_value_{i} = compute_fast({i});");
    }
    for i in 60..85 {
        let _ = writeln!(diff, " fn tail_{i}() {{}}");
    }
    diff
}

fn large_diff() -> String {
    let mut diff = String::from("@@ -1,1800 +1,1825 @@\n");
    for i in 0..350 {
        let _ = writeln!(diff, " fn line_{i}() {{ let x = {i}; }}");
    }
    diff.push_str("+let single_line_add = true;\n");
    for i in 350..900 {
        let _ = writeln!(diff, " fn line_{i}() {{ let x = {i}; }}");
    }
    diff.push_str("-let single_line_del = false;\n");
    for i in 900..1350 {
        let _ = writeln!(diff, " fn line_{i}() {{ let x = {i}; }}");
    }
    for j in 0..25 {
        let _ = writeln!(diff, "+pub fn expanded_block_{j}() -> usize {{ {j} }}");
    }
    for i in 1350..1800 {
        let _ = writeln!(diff, " fn line_{i}() {{ let x = {i}; }}");
    }
    diff
}

fn reconstructed_sides(parsed: &crate::diff::ParsedDiff) -> (String, String) {
    let mut old = String::new();
    let mut new = String::new();
    for line in &parsed.lines {
        match line.kind {
            crate::diff::LineKind::Context => {
                old.push_str(&line.text);
                old.push('\n');
                new.push_str(&line.text);
                new.push('\n');
            }
            crate::diff::LineKind::Removed => {
                old.push_str(&line.text);
                old.push('\n');
            }
            crate::diff::LineKind::Added => {
                new.push_str(&line.text);
                new.push('\n');
            }
            crate::diff::LineKind::HunkHeader => {}
        }
    }
    (old, new)
}

/// Exercise the full viewport, including the async bitmap pair. The long
/// deletion changes both the natural rail height and the review gutter.
struct Transition {
    viewer: crate::ui::text_view::PatchState,
    center: crate::ui::SourceDocument,
    repeat: bool,
    next: f64,
    hunk: usize,
}

impl Transition {
    fn new() -> Self {
        let mut patch = String::from("@@ -1,92 +1,62 @@\n");
        for i in 0..62 {
            if i == 8 {
                for j in 0..30 {
                    let _ = writeln!(patch, "-let obsolete_{j} = old_value();");
                }
            }
            if i == 4 {
                patch.push_str("-let value = old_value();\n+let value = new_value();\n");
            } else {
                let _ = writeln!(patch, " let item_{i} = load({i});");
            }
        }
        Self {
            viewer: crate::ui::text_view::PatchState::default(),
            center: crate::ui::SourceDocument::diff(
                "src/items.rs".into(),
                parse_unified(&patch),
                crate::ui::DiffOrigin::GitHub,
            ),
            repeat: true,
            next: 0.,
            hunk: 0,
        }
    }
}

impl StoryState for Transition {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.repeat, "Repeat layout changes");
        if self.repeat {
            let now = ui.input(|i| i.time);
            if now >= self.next {
                if self.next > 0. {
                    self.viewer.split = !self.viewer.split;
                }
                self.next = now + 1.3;
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(self.next - now));
        }
        self.viewer.poll(ui.ctx());
        if let Some(index) = self.viewer.show(
            ui,
            &self.center,
            Some(self.hunk),
            None,
            ("base", "head"),
            &|_| None,
        ) {
            self.hunk = index;
        }
    }
}
