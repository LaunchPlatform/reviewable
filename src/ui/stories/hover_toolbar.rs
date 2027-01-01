//! Hover toolbar stories. The toolbar floats over a painted name, as it does in the code view.

use super::Story;
use super::StoryState;
use crate::ui::hover_toolbar::Header;
use crate::ui::hover_toolbar::HoverToolbarEvent;
use crate::ui::hover_toolbar::HoverToolbarProps;
use crate::ui::hover_toolbar::ToolbarOffer;
use crate::ui::type_hover::Phase;

const GROUP: &str = "Hover toolbar";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: GROUP,
            name: "Above the name",
            make: || Box::new(Fixture::new(Placement::Inline)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: GROUP,
            name: "Below the name at the top edge",
            make: || Box::new(Fixture::new(Placement::TopEdge)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: GROUP,
            name: "Zen keyboard navigation",
            make: || Box::new(Fixture::new(Placement::Zen)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: GROUP,
            name: "References only",
            make: || Box::new(Fixture::references()),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: GROUP,
            name: "References and Explain",
            make: || Box::new(Fixture::references_and_explain()),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover", "empty"],
            group: "Type hover",
            name: "Type unavailable",
            make: || Box::new(Fixture::new(Placement::Unavailable)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover", "loading"],
            group: "Type hover",
            name: "Preparing project",
            make: || Box::new(Fixture::new(Placement::Project(Phase::Preparing))),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover", "loading"],
            group: "Type hover",
            name: "Indexing symbols",
            make: || Box::new(Fixture::new(Placement::Project(Phase::Indexing))),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover", "loading"],
            group: "Type hover",
            name: "Analyzing Rust types",
            make: || {
                Box::new(Fixture::new(Placement::Project(Phase::Analyzing(
                    crate::analysis::AnalyzerKind::Rust,
                ))))
            },
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: "Type hover",
            name: "Syntax only",
            make: || Box::new(Fixture::new(Placement::Project(Phase::SyntaxOnly))),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover", "loading"],
            group: "Type hover",
            name: "Inferring type",
            make: || Box::new(Fixture::new(Placement::Loading)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: "Type hover",
            name: "Rust type on hover",
            make: || Box::new(Fixture::new(Placement::Typed)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: "Type hover",
            name: "Rust self receiver",
            make: || Box::new(RustPatch::receiver()),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: "Type hover",
            name: "Rust match bindings",
            make: || Box::new(RustPatch::bindings()),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: "Type hover",
            name: "TypeScript signature",
            make: || Box::new(Fixture::new(Placement::Script)),
        },
        Story {
            folder: "Components/Code",
            tags: &["inspection", "hover"],
            group: "Type hover",
            name: "Signature updates",
            make: || Box::new(Fixture::new(Placement::Updates(0))),
        },
    ]
}

#[derive(Clone, Copy)]
enum Placement {
    Unavailable,
    Project(Phase),
    Loading,
    Inline,
    Zen,
    Typed,
    Script,
    Updates(u8),
    /// Paint the name at the very top of the window, so the bar flips below it.
    TopEdge,
}

struct Fixture {
    placement: Placement,
    offer: ToolbarOffer,
    previous: Option<egui::Rect>,
    replay: Option<f64>,
    clicks: usize,
    reference_clicks: usize,
    definition_clicks: usize,
    explanations: usize,
}

impl Fixture {
    fn new(placement: Placement) -> Self {
        Self {
            placement,
            offer: ToolbarOffer {
                calls: true,
                references: true,
                definition: true,
                explain: Some(crate::ui::hover_toolbar::ExplainTarget {
                    kind: "function",
                    definition: None,
                }),
            },
            previous: None,
            replay: None,
            clicks: 0,
            reference_clicks: 0,
            definition_clicks: 0,
            explanations: 0,
        }
    }

    fn signature(&self) -> crate::analysis::hover::Info {
        let mut signature = crate::analysis::hover::Info {
            text: "fn render(frame: &mut Frame, viewport: Rect, text_inset: f32, avoid: Option<Rect>, headers: &[StickyHeader])".into(),
            module: Some("app::view".into()),
            ..Default::default()
        };
        if matches!(self.placement, Placement::Script) {
            signature.text = "function render(frame: Frame): number".into();
            signature.module = None;
        }
        if matches!(self.placement, Placement::Updates(3)) {
            signature.targets.push(crate::analysis::hover::Target {
                name: "Frame".into(),
                primary: true,
                ..Default::default()
            });
        }
        signature
    }

    fn update_controls(&mut self, ui: &mut egui::Ui) {
        if let Placement::Updates(stage) = &mut self.placement {
            let now = ui.input(|i| i.time);
            ui.horizontal(|ui| {
                for (index, label) in [
                    (0, "Actions only"),
                    (1, "Loading"),
                    (2, "Signature"),
                    (3, "Type definition"),
                ] {
                    if ui.selectable_value(stage, index, label).clicked() {
                        self.replay = None;
                    }
                }
                if ui.button("Replay").clicked() {
                    self.replay = Some(now);
                }
                ui.weak(format!("UI pass {}", ui.ctx().current_pass_index() + 1));
            });
            if let Some(start) = self.replay {
                *stage = if now - start < 0.2 {
                    0
                } else if now - start < 0.6 {
                    1
                } else if now - start < 1. {
                    2
                } else {
                    self.replay = None;
                    3
                };
                ui.ctx().request_repaint();
            }
            ui.add_space(200.);
        } else {
            ui.add_space(64.);
        }
    }

    fn references_and_explain() -> Self {
        Self {
            offer: ToolbarOffer {
                references: true,
                explain: Some(crate::ui::hover_toolbar::ExplainTarget::SYMBOL),
                ..Default::default()
            },
            ..Self::new(Placement::Inline)
        }
    }

    fn references() -> Self {
        Self {
            offer: ToolbarOffer {
                references: true,
                ..Default::default()
            },
            ..Self::new(Placement::Inline)
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!(
            "Call path clicks: {}. Reference clicks: {}. Definition clicks: {}. Explanation requests: {}.",
            self.clicks, self.reference_clicks, self.definition_clicks, self.explanations
        ));
        if matches!(self.placement, Placement::Zen) {
            ui.label("Press J or K to hide the toolbar. Move the pointer to bring it back.");
            if ui.input(|i| i.key_pressed(egui::Key::J) || i.key_pressed(egui::Key::K)) {
                crate::ui::app::nav::pause_symbol_hover(ui.ctx());
            }
        }
        self.update_controls(ui);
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
        if matches!(self.placement, Placement::Zen)
            && crate::ui::app::nav::symbol_hover_paused(ui.ctx())
        {
            self.previous = None;
            return;
        }
        ui.painter().line_segment(
            crate::ui::text_view::anchored_underline(token),
            egui::Stroke::new(1.0, ui.visuals().hyperlink_color),
        );
        let props = HoverToolbarProps {
            token,
            previous: self.previous,
            offer: self.offer,
        };
        let info =
            matches!(self.placement, Placement::Typed).then(|| crate::analysis::hover::Info {
                text: "let result: Result<User, Error>".into(),
                module: Some("app::model".into()),
                targets: ["Result", "User", "Error"]
                    .map(|name| crate::analysis::hover::Target {
                        name: name.into(),
                        primary: name == "Result",
                        ..Default::default()
                    })
                    .into(),
                ..Default::default()
            });
        let signature = self.signature();
        let status = match self.placement {
            Placement::Script | Placement::Updates(2 | 3) => Some(Header::Ready(&signature)),
            Placement::Project(phase) => Some(Header::Project(phase)),
            Placement::Unavailable => Some(Header::Unavailable),
            Placement::Loading | Placement::Updates(1) => Some(Header::Loading),
            _ => info.as_ref().map(Header::Ready),
        };
        let report = crate::ui::hover_toolbar::show(ui, &props, status);
        if report.event == Some(HoverToolbarEvent::Retry) {
            self.placement = Placement::Typed;
        }
        if report.event == Some(HoverToolbarEvent::CallPath) {
            self.clicks += 1;
        }
        if report.event == Some(HoverToolbarEvent::References) {
            self.reference_clicks += 1;
        }
        if report.event == Some(HoverToolbarEvent::Definition) {
            self.definition_clicks += 1;
        }
        if matches!(report.event, Some(HoverToolbarEvent::Explain(_))) {
            self.explanations += 1;
        }
        self.previous = Some(report.rect);
    }
}

struct RustPatch {
    hint: &'static str,
    viewer: crate::ui::text_view::PatchState,
    document: crate::ui::SourceDocument,
    client: std::sync::Arc<crate::analysis::hover::Client>,
    poll: Box<dyn Fn()>,
}

impl RustPatch {
    fn receiver() -> Self {
        let patch = "@@ -0,0 +1,10 @@
+struct ViewSnapshot;
+impl ViewSnapshot {
+    fn pull_span(&self) {}
+    fn same_place(&self) {
+        self.pull_span();
+    }
+    fn new() -> Self { Self }
+}
+
+fn snapshot() -> ViewSnapshot { ViewSnapshot::new() }";
        Self::new(
            "Hover over self for its type or new for navigation. Choose Definition at the call to jump to fn new.",
            "src/shell/history.rs",
            patch,
            |line, utf16_column| {
                matches!((line, utf16_column), (2, 18) | (3, 19) | (4, 8))
                    .then_some("self: &ViewSnapshot")
            },
        )
    }

    fn bindings() -> Self {
        Self::new(
            "Hover over file and from in the match arm to compare their types.",
            "src/ui/tabs.rs",
            "@@ -0,0 +1,6 @@
+enum PatchNavigation { File { file: String, from: Option<u32> } }
+fn navigate(request: PatchNavigation) {
+    match request {
+        PatchNavigation::File { file, from } => drop((file, from)),
+    }
+}",
            |line, utf16_column| match (line, utf16_column) {
                (3, 32 | 54) => Some("let file: String"),
                (3, 38 | 60) => Some("let from: Option<u32>"),
                _ => None,
            },
        )
    }

    fn new(
        hint: &'static str,
        path: &str,
        diff: &str,
        signature: fn(u32, u32) -> Option<&'static str>,
    ) -> Self {
        let (client, poll) = crate::analysis::hover::story_client(signature);
        Self {
            hint,
            viewer: crate::ui::text_view::PatchState::default(),
            document: crate::ui::SourceDocument::diff(
                path.into(),
                crate::diff::parse_unified(diff),
                crate::ui::DiffOrigin::GitHub,
            ),
            client,
            poll: Box::new(poll),
        }
    }
}

impl StoryState for RustPatch {
    fn logic(&mut self, ctx: &egui::Context) {
        self.viewer.poll(ctx);
        (self.poll)();
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(self.hint);
        self.viewer.interactive = std::sync::Arc::downgrade(&self.client);
        self.viewer
            .show(ui, &self.document, None, None, ("before", "after"), &|_| {
                None
            });
    }
}
