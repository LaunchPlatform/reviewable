//! Per-document attempts and font cache, with a raster budget shared by one PR load.
use super::{diagrams, flowchart, sequence};
use egui::epaint::text::Fonts;
use std::cell::RefCell;
use std::sync::{Arc, LazyLock};

pub(crate) const LABEL_SIZE: f32 = 13.;

#[derive(Debug)]
pub(crate) struct Diagram {
    pub(crate) source: String,
    pub(crate) drawing: Drawing,
}

#[derive(Debug)]
pub(crate) enum Drawing {
    Flowchart(egui_mermaid::layout::Flow),
    Sequence(sequence::layout::Scene),
    Chart(diagrams::Chart),
}

impl PartialEq for Diagram {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

pub(super) struct Charts<'a> {
    attempts: usize,
    budget: &'a mut diagrams::Budget,
    fonts: RefCell<Option<Fonts>>,
}

impl<'a> Charts<'a> {
    pub(super) fn new(budget: &'a mut diagrams::Budget) -> Self {
        budget.begin_document();
        Self {
            attempts: 0,
            budget,
            fonts: RefCell::default(),
        }
    }

    pub(super) fn has_capacity(&self) -> bool {
        self.attempts < 8
    }

    pub(super) fn parse(
        &mut self,
        source: String,
        cancelled: &impl Fn() -> bool,
    ) -> Option<Diagram> {
        self.attempts += 1;
        if source.len() > 32 * 1024 || cancelled() {
            return None;
        }
        let shape = |label: &str, width: f32| {
            let mut fonts = self.fonts.borrow_mut();
            fonts
                .get_or_insert_with(worker_fonts)
                .with_pixels_per_point(1.)
                .layout(
                    label.to_owned(),
                    egui::FontId::proportional(LABEL_SIZE),
                    egui::Color32::WHITE,
                    width,
                )
        };
        let measure = |label: &str| {
            let size = shape(label, f32::INFINITY).size();
            (size.x, size.y)
        };
        let drawing = if let Some(flow) = flowchart::parse(&source, &measure) {
            Drawing::Flowchart(flow)
        } else if let Some(scene) = sequence::prepare(&source, &shape, cancelled) {
            Drawing::Sequence(scene)
        } else {
            Drawing::Chart(self.budget.prepare(&source, cancelled)?)
        };
        Some(Diagram { source, drawing })
    }
}

// Match eframe's native fallback for scripts absent from the bundled
// faces. SystemFontProvider enumerates fonts once on a dedicated thread.
pub(super) static SYSTEM: LazyLock<Arc<egui_system_font_provider::SystemFontProvider>> =
    LazyLock::new(|| Arc::new(egui_system_font_provider::SystemFontProvider::new()));

fn worker_fonts() -> Fonts {
    Fonts::new(
        egui::epaint::text::TextOptions::default(),
        egui::FontDefinitions::default(),
    )
    .with_font_providers(vec![SYSTEM.clone()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::markdown::{Block, Markdown, Style, sequence::layout::Primitive};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn corpus_preserves_every_message_and_original_fence() {
        // Count the arrows in each reference render, independent of the parser.
        for (source, messages) in [
            (include_str!("../../../docs/sequences/login.mmd"), 3),
            (include_str!("../../../docs/sequences/cache.mmd"), 6),
            (include_str!("../../../docs/sequences/replication.mmd"), 9),
            (include_str!("../../../docs/sequences/boundaries.mmd"), 9),
            (include_str!("../../../docs/sequences/arrows.mmd"), 12),
            (include_str!("../../../docs/sequences/connections.mmd"), 19),
            (include_str!("../../../docs/sequences/lifecycle.mmd"), 6),
            (include_str!("../../../docs/sequences/symbols.mmd"), 5),
            (include_str!("../../../docs/sequences/worker.mmd"), 4),
        ] {
            let doc = Markdown::parse(&format!("```mermaid\n{source}```"));
            let [Block::Diagram(chart)] = doc.0.as_slice() else {
                panic!("lost diagram: {source}");
            };
            let Drawing::Sequence(scene) = &chart.drawing else {
                panic!("wrong diagram: {source}");
            };
            assert_eq!(chart.source, source);
            assert_eq!(
                scene
                    .items
                    .iter()
                    .filter(|item| matches!(item, Primitive::Message { .. }))
                    .count(),
                messages,
                "{source}"
            );
        }
    }

    #[test]
    fn exhausted_shared_budget_leaves_the_next_sequence_as_code() {
        let pair = "```mermaid\nflowchart LR\nX --> Y\n```\n\n```mermaid\nsequenceDiagram\nA->B: request\n```\n\n";
        let source = "sequenceDiagram\nB-->>A: response\n";
        let doc = Markdown::parse(&format!(
            "{}```mermaid\n{source}```\n\n```rust\nlet x = 1;\n```",
            pair.repeat(4)
        ));
        let [charts @ .., Block::Line(last), Block::Line(rust)] = &doc.0[..] else {
            panic!("lost source")
        };
        assert_eq!(charts.len(), 8);
        assert!(charts.iter().all(|b| matches!(b, Block::Diagram(_))));
        assert!(last.spans.iter().all(|s| s.style == Style::Code));
        assert_eq!(
            last.spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>(),
            source
        );
        assert_eq!(rust.spans[0].text, "let x = 1;\n");
    }

    #[test]
    fn cancelled_comments_skip_images_and_diagrams() {
        let doc = Markdown::with_images(
            "![img](https://example.org)\n\n```mermaid\nsequenceDiagram\nA->>B: query\n```",
            |_| panic!("queued cancelled image"),
            &AtomicBool::new(true),
            &mut diagrams::Budget::default(),
        );
        assert_eq!(doc, Markdown::default());
    }
}
