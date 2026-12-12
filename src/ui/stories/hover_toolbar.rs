//! Hover toolbar stories. The toolbar floats over a painted name, as it does in the code view.

use super::Story;
use super::StoryState;
use crate::ui::hover_toolbar::HoverToolbarActions;
use crate::ui::hover_toolbar::HoverToolbarEvent;
use crate::ui::hover_toolbar::HoverToolbarProps;

const GROUP: &str = "Hover toolbar";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Above the name",
            make: || {
                Box::new(Fixture::new(
                    Placement::Inline,
                    HoverToolbarActions::CallPathAndReferences,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Below the name at the top edge",
            make: || {
                Box::new(Fixture::new(
                    Placement::TopEdge,
                    HoverToolbarActions::CallPathAndReferences,
                ))
            },
        },
        Story {
            group: GROUP,
            name: "Variable (references only)",
            make: || {
                Box::new(Fixture::new(
                    Placement::Inline,
                    HoverToolbarActions::References,
                ))
            },
        },
    ]
}

#[derive(Clone, Copy)]
enum Placement {
    Inline,
    /// Paint the name at the very top of the window, so the bar flips below it.
    TopEdge,
}

struct Fixture {
    placement: Placement,
    actions: HoverToolbarActions,
    previous: Option<egui::Rect>,
    call_path_clicks: usize,
    references_clicks: usize,
}

impl Fixture {
    fn new(placement: Placement, actions: HoverToolbarActions) -> Self {
        Self {
            placement,
            actions,
            previous: None,
            call_path_clicks: 0,
            references_clicks: 0,
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!(
            "Call path clicks: {}, References clicks: {}",
            self.call_path_clicks, self.references_clicks
        ));
        ui.add_space(64.0);
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let color = ui.visuals().text_color();
        let token = if matches!(self.placement, Placement::TopEdge) {
            let origin = egui::pos2(ui.max_rect().right() - 260.0, 12.0);
            let galley = ui
                .painter()
                .layout_no_wrap("render".to_owned(), font, color);
            let rect = egui::Rect::from_min_size(origin, galley.size());
            ui.ctx()
                .layer_painter(egui::LayerId::background())
                .galley(origin, galley, color);
            rect
        } else {
            let response = ui.label(egui::RichText::new("let total = render(frame);").monospace());
            let prefix = ui
                .painter()
                .layout_no_wrap("let total = ".to_owned(), font.clone(), color)
                .size()
                .x;
            let name = ui
                .painter()
                .layout_no_wrap("render".to_owned(), font, color)
                .size();
            egui::Rect::from_min_size(response.rect.left_top() + egui::vec2(prefix, 0.0), name)
        };
        ui.painter().line_segment(
            crate::ui::text_view::anchored_underline(token),
            egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
        );
        let props = HoverToolbarProps {
            token,
            previous: self.previous,
            actions: self.actions,
        };
        let report = crate::ui::hover_toolbar::show(ui, &props);
        match report.event {
            Some(HoverToolbarEvent::CallPath) => self.call_path_clicks += 1,
            Some(HoverToolbarEvent::References) => self.references_clicks += 1,
            None => {}
        }
        self.previous = Some(report.rect);
    }
}
