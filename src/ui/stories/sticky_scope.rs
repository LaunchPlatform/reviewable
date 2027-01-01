//! Sticky scope stories. The pins float over a code viewport and do not take layout space.

use super::Story;
use super::StoryState;
use crate::ui::sticky_scope::StickyEdge;
use crate::ui::sticky_scope::StickyScopeEvent;
use crate::ui::sticky_scope::StickyScopeLine;
use crate::ui::sticky_scope::StickyScopeProps;

const GROUP: &str = "Sticky scopes";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Code",
            tags: &["navigation"],
            group: GROUP,
            name: "Three innermost scopes",
            make: || Box::new(Fixture { clicked: None }),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation", "layout"],
            group: GROUP,
            name: "Split focus with review comment",
            make: || Box::new(SplitFocus(1)),
        },
        Story {
            folder: "Components/Code",
            tags: &["navigation"],
            group: GROUP,
            name: "Method under a pinned impl",
            make: || Box::new(NestedMethod::new()),
        },
    ]
}

struct Fixture {
    clicked: Option<usize>,
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let clicked = self
            .clicked
            .map_or_else(|| "none".to_owned(), |index| index.to_string());
        ui.label(format!("Clicked pin: {clicked}"));
        let viewport = egui::Rect::from_min_size(
            ui.cursor().left_top(),
            egui::vec2(ui.available_width().max(320.0), 120.0),
        );
        ui.allocate_rect(viewport, egui::Sense::hover());
        let lines = [
            StickyScopeLine {
                label: "namespace company",
                tokens: &[],
            },
            StickyScopeLine {
                label: "    class Widget",
                tokens: &[],
            },
            StickyScopeLine {
                label: "        void Widget::draw()",
                tokens: &[],
            },
        ];
        let report = crate::ui::sticky_scope::show(
            ui,
            &StickyScopeProps {
                viewport,
                lines: &lines,
                text_inset: 68.0,
                row_height: 18.0,
                avoid: None,
                edge: StickyEdge::Scrollbar,
                column_left: viewport.left(),
            },
        );
        if let Some(StickyScopeEvent::Activate { index }) = report.event {
            self.clicked = Some(index);
        }
    }
}

struct SplitFocus(u8);

impl StoryState for SplitFocus {
    fn ui(&mut self, ui: &mut egui::Ui) {
        use crate::ui::text_view::{paint_split_focus, split_pane_rect};

        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.0, 0, "Focus left");
            ui.selectable_value(&mut self.0, 1, "Focus right");
        });
        let (viewport, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 158.), egui::Sense::hover());
        let pane = |side| split_pane_rect(viewport, 0.5, side);
        let focused = pane(self.0);
        let pin = crate::ui::sticky_scope::show(
            ui,
            &StickyScopeProps {
                viewport: focused,
                lines: &[StickyScopeLine {
                    label: "pub(super) struct State {",
                    tokens: &[],
                }],
                text_inset: 16.,
                row_height: 18.,
                avoid: None,
                edge: StickyEdge::Pane,
                column_left: focused.left(),
            },
        );
        let card = viewport.shrink2(egui::vec2(0., 56.));
        ui.painter()
            .rect_filled(card, 4., ui.visuals().faint_bg_color);
        ui.painter().text(
            card.left_center() + egui::vec2(10., 0.),
            egui::Align2::LEFT_CENTER,
            "Review   Why does this field need pub(super)?",
            egui::FontId::proportional(14.),
            ui.visuals().text_color(),
        );
        for side in [0, 1] {
            let painter = ui.painter().with_clip_rect(pane(side));
            for (y, text) in [
                (
                    26.,
                    if side == 0 {
                        "    revision: u64,"
                    } else {
                        "    pub(super) revision: u64,"
                    },
                ),
                (110., "    filter: String,"),
                (130., "}"),
            ] {
                painter.text(
                    pane(side).left_top() + egui::vec2(16., y),
                    egui::Align2::LEFT_TOP,
                    text,
                    egui::FontId::monospace(13.),
                    ui.visuals().text_color(),
                );
            }
        }
        let segments = [
            egui::Rect::from_x_y_ranges(viewport.x_range(), viewport.top()..=card.top()),
            egui::Rect::from_x_y_ranges(viewport.x_range(), card.bottom()..=viewport.bottom()),
        ];
        paint_split_focus(ui, viewport, focused, pane(1 - self.0), pin.rect, &segments);
    }
}

struct NestedMethod {
    viewer: crate::ui::text_view::PatchState,
    center: crate::ui::SourceDocument,
}

impl NestedMethod {
    fn new() -> Self {
        let patch = "@@ -1,16 +1,16 @@
 impl crate::ui::ReviewApp {
     // Install the new session.
     pub(super) fn install_prepared(&mut self) {
         self.cancel_index();
         self.cancel_analysis();
         self.cancel_document_jobs();
         self.cancel_project_search();
         self.cancel_view_load();
-        self.pulls.clear_project(session.repository(), session.base_branch(), session.target_branch(), session.head_oid(), session.pull_request(), session.settings());
+        self.pulls.reset_project(session.repository(), session.base_branch(), session.review_branch(), session.head_oid(), session.pull_request(), session.settings());
         self.hover = None;
         self.edge_cursor = None;
         self.before_edge = None;
         self.gutter = None;
         self.occurrence = None;
     }
 }";
        Self {
            viewer: crate::ui::text_view::PatchState::default(),
            center: crate::ui::SourceDocument::diff(
                "src/session.rs".into(),
                crate::diff::parse_unified(patch),
                crate::ui::DiffOrigin::GitHub,
            ),
        }
    }
}

impl StoryState for NestedMethod {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label("Scroll until the impl covers the method, then click the method pin. Click −1 on line 9 and scroll either row sideways. Both lines should move together and fade beside the fixed numbers.");
        self.viewer.poll(ui.ctx());
        ui.allocate_ui(egui::vec2(ui.available_width(), 180.0), |ui| {
            self.viewer
                .show(ui, &self.center, None, None, ("base", "head"), &|_| None);
        });
    }
}
