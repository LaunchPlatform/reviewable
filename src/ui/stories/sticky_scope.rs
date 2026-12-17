//! Sticky scope stories. The pins float over a code viewport and do not take layout space.

use super::Story;
use super::StoryState;
use crate::ui::sticky_scope::StickyEdge;
use crate::ui::sticky_scope::StickyScopeEvent;
use crate::ui::sticky_scope::StickyScopeLine;
use crate::ui::sticky_scope::StickyScopeProps;

const GROUP: &str = "Sticky scopes";

pub(super) fn stories() -> Vec<Story> {
    vec![Story {
        group: GROUP,
        name: "Three innermost scopes",
        make: || Box::new(Fixture { clicked: None }),
    }]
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
