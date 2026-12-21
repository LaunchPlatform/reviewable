//! Native sequence diagrams. Unsupported statements invalidate the entire scene.
pub(crate) mod layout;
pub(crate) mod parser;

use parser::{Event, Label};
use std::sync::Arc;

type ShapeText<'a> = &'a dyn Fn(&str, f32) -> Arc<egui::Galley>;

pub(super) fn prepare(
    source: &str,
    shape: ShapeText<'_>,
    cancelled: &impl Fn() -> bool,
) -> Option<layout::Scene> {
    let mut model = parser::parse(source, cancelled)?;
    // Wrap very long labels by default. Mermaid's explicit wrap requests use
    // narrower columns, while nowrap retains only author-specified breaks.
    let wrap = |label: &mut Label, normal: f32, narrow: f32| {
        if cancelled() {
            return None;
        }
        let width = match label.wrap {
            Some(false) => return Some(()),
            Some(true) => narrow,
            None if model.wrap => narrow,
            None => normal,
        };
        soft_breaks(&mut label.text, width, shape)
    };
    for participant in &mut model.participants {
        wrap(&mut participant.label, 250., 155.)?;
    }
    for group in &mut model.groups {
        wrap(&mut group.label, 250., 155.)?;
    }
    for event in &mut model.events {
        match event {
            Event::Note { label, .. } => wrap(label, 250., 155.)?,
            Event::Message { label, .. }
            | Event::Start { label, .. }
            | Event::Branch { label, .. } => wrap(label, 400., 220.)?,
            _ => {}
        }
    }
    soft_breaks(&mut model.title, 400., shape)?;
    let measure = |label: &str| {
        let size = shape(label, f32::INFINITY).size();
        (size.x, size.y)
    };
    layout::prepare(model, &measure, cancelled)
}

// Shape once for the requested width, then freeze soft breaks before final
// measurements so changing display scale cannot reflow the diagram. Copy the
// original characters, never glyph substitutions from a fallback font.
fn soft_breaks(text: &mut String, width: f32, shape: ShapeText<'_>) -> Option<()> {
    if text.is_empty() || shape(text, f32::INFINITY).size().x <= width {
        return Some(());
    }
    let galley = shape(text, width);
    if galley.rows.len() <= 1 {
        return Some(());
    }
    let mut chars = text.chars();
    let mut wrapped = String::with_capacity(text.len() + galley.rows.len());
    for (index, row) in galley.rows.iter().enumerate() {
        if index > 0 {
            wrapped.push('\n');
        }
        wrapped.extend(chars.by_ref().take(row.char_count_excluding_newline().0));
        if row.ends_with_newline && chars.next() != Some('\n') {
            return None;
        }
    }
    if chars.next().is_some() {
        return None;
    }
    *text = wrapped;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, FontId, epaint::text::Fonts};
    use std::cell::RefCell;

    #[test]
    fn measured_wrap_preserves_unicode_and_explicit_breaks() {
        let fonts = RefCell::new(Fonts::new(
            egui::epaint::text::TextOptions::default(),
            egui::FontDefinitions::default(),
        ));
        let part = "office 起動 👀 👨‍👨‍👧‍👦 e\u{301} ".repeat(20);
        let input = format!("sequenceDiagram\nA->>B: {part}<br/>done\nB->>A: nowrap: {part}");
        let scene = prepare(
            &input,
            &|s, width| {
                fonts.borrow_mut().with_pixels_per_point(1.).layout(
                    s.to_owned(),
                    FontId::proportional(13.),
                    Color32::WHITE,
                    width,
                )
            },
            &|| false,
        )
        .unwrap();
        let labels: Vec<_> = scene
            .items
            .iter()
            .filter_map(|item| match item {
                layout::Primitive::Text {
                    kind: layout::Text::Label,
                    label,
                    ..
                } => Some(label),
                _ => None,
            })
            .collect();
        assert!(labels[0].lines().count() > 2);
        assert!(labels[0].ends_with("\ndone"));
        assert_eq!(labels[0].replace('\n', ""), format!("{part}done"));
        assert_eq!(labels[1], part.trim_end());
    }
}
