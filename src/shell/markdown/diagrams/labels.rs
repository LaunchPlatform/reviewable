//! Convert oxmaid's HTML-only labels to the subset of SVG understood by resvg.
use std::borrow::Cow;
use std::fmt::Write as _;

use oxmaid::text::{FontStyle, arial_width};
use roxmltree::{Document, Node};

pub(crate) struct Label {
    pub(crate) bounds: egui::Rect,
    pub(crate) text: String,
    pub(crate) size: f32,
    pub(crate) vertical_direction: Option<f32>,
}

/// Keep the text and logical coordinates from the same tree that produced
/// the pixels. Raster resolution and the user's display scale are independent.
pub(super) fn collect(tree: &resvg::usvg::Tree) -> Vec<Label> {
    use resvg::usvg::{Group, Node};

    fn visit(group: &Group, labels: &mut Vec<Label>) {
        for node in group.children() {
            match node {
                Node::Group(child) if child.opacity().get() > 0. => visit(child, labels),
                Node::Text(t) => {
                    let Some(span) = t
                        .layouted()
                        .iter()
                        .find(|s| s.visible && !s.positioned_glyphs.is_empty())
                    else {
                        continue;
                    };
                    let bounds = t.abs_bounding_box();
                    let text = t
                        .chunks()
                        .iter()
                        .map(resvg::usvg::TextChunk::text)
                        .collect::<Vec<_>>()
                        .join("\n");
                    labels.push(Label {
                        bounds: egui::Rect::from_min_size(
                            egui::pos2(bounds.x(), bounds.y()),
                            egui::vec2(bounds.width(), bounds.height()),
                        ),
                        text,
                        vertical_direction: (t.abs_transform().ky.abs()
                            > t.abs_transform().sx.abs())
                        .then(|| t.abs_transform().ky.signum()),
                        size: (span.font_size.get() * t.abs_transform().get_scale().1)
                            .clamp(1., 96.),
                    });
                }
                _ => {}
            }
        }
    }

    let mut labels = Vec::new();
    visit(tree.root(), &mut labels);
    labels
}

/// Some diagram families still emit XHTML even with `htmlLabels: false`.
/// Replace whole boxes, never copying arbitrary HTML or its attributes into SVG.
pub(super) fn normalize(svg: &str) -> Option<Cow<'_, str>> {
    if !svg.contains("foreignObject") {
        return Some(Cow::Borrowed(svg));
    }
    // The HTML serializer emits void elements without XML's closing slash.
    let xml = svg.replace("<br>", "<br/>").replace("&nbsp;", "&#160;");
    let tree = Document::parse(&xml).ok()?;
    let root_style = tree
        .descendants()
        .find(|node| node.has_tag_name("style"))
        .and_then(|node| node.text()?.split_once('}'))
        .map_or("", |(style, _)| style);
    let background = if root_style.contains("fill:#ccc;") {
        "#282828"
    } else {
        "#fff"
    };
    let size = if root_style.contains("font-size:14px;") {
        14.0
    } else {
        16.0
    };
    let mut output = String::with_capacity(xml.len());
    let mut start = 0;
    for label in tree.descendants() {
        // Journey emits an empty fill on the title. Let it inherit the theme.
        if label.has_tag_name("text")
            && let Some(fill) = label
                .attribute_node("fill")
                .filter(|a| a.value().is_empty())
        {
            output.push_str(xml.get(start..fill.range().start)?);
            start = fill.range().end;
        }
        if !label.has_tag_name("foreignObject") {
            continue;
        }
        // Journey emits an additional SVG fallback styled like the *background*
        // of its section. Replace the whole switch to avoid duplicate lettering.
        let range = label
            .parent_element()
            .filter(|p| p.has_tag_name("switch"))
            .unwrap_or(label)
            .range();
        output.push_str(xml.get(start..range.start)?);
        write_label(&mut output, label, background, size)?;
        start = range.end;
    }
    output.push_str(&xml[start..]);
    Some(Cow::Owned(output))
}

fn number(value: &str) -> Option<f64> {
    value.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

fn write_label(
    output: &mut String,
    label: Node<'_, '_>,
    background: &str,
    size: f64,
) -> Option<()> {
    let mut text = String::new();
    for node in label.descendants().skip(1) {
        if node.is_text() {
            text.push_str(node.text()?);
        } else {
            match node.tag_name().name() {
                "div" | "span" | "b" | "i" | "strong" | "em" | "code" => (),
                "p" if text.is_empty() => (),
                "p" | "br" => text.push('\n'),
                _ => return None,
            }
        }
    }
    // Kanban reserves empty boxes of zero size for absent metadata.
    if text.is_empty() {
        return Some(());
    }
    // oxmaid escapes multiline state names both when splitting the HTML
    // and when serializing it. The result is still text, never parsed as markup.
    if text.contains('&')
        && label.ancestors().any(|n| {
            n.attribute("class")
                .is_some_and(|c| c.contains("statediagram-state"))
        })
    {
        text = text
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
    }
    let width = number(label.attribute("width")?)?;
    let height = number(label.attribute("height")?)?;
    let x = number(label.attribute("x").unwrap_or("0"))?;
    let y = number(label.attribute("y").unwrap_or("0"))?;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    if let Some(transform) = label.attribute("transform") {
        let (dx, dy) = transform
            .strip_prefix("translate(")?
            .strip_suffix(')')?
            .split_once(',')?;
        write!(
            output,
            r#"<g transform="translate({}, {})">"#,
            number(dx)?,
            number(dy)?
        )
        .ok()?;
    }
    // The browser paints an opaque backdrop where labels cross edges.
    if label
        .children()
        .any(|n| n.attribute("class") == Some("labelBkg"))
    {
        write!(output, r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" style="fill:{background};opacity:1;stroke:none"/>"#).ok()?;
    }
    let lines = wrap(&text, width, size);
    let count = f64::from(u32::try_from(lines.len()).ok()?);
    let line_height = (height / count).min(24.0);
    let mut center = y + (height - line_height * (count - 1.0)) / 2.0;
    let middle = x + width / 2.0;
    for line in lines {
        let escaped = line
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        write!(output, r#"<text x="{middle}" y="{center}" text-anchor="middle" dominant-baseline="central" style="fill:inherit;stroke:none">{escaped}</text>"#).ok()?;
        center += line_height;
    }
    if label.has_attribute("transform") {
        output.push_str("</g>");
    }
    Some(())
}

// oxmaid measures labels at 14 or 16px with a 1.5 line height, but leaves
// soft wrapping to the browser. Use its own font metrics for those breaks.
fn wrap(text: &str, width: f64, size: f64) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut used = 0.0;
        for word in paragraph.split_inclusive(' ') {
            let next = arial_width(word.trim_end(), size, FontStyle::Regular);
            if !line.is_empty() && used + next > width + 1.0 {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
            }
            line.push_str(word);
            used += arial_width(word, size, FontStyle::Regular);
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::normalize;
    use roxmltree::Document;

    #[test]
    fn translated_labels_keep_entities_and_line_breaks() {
        let svg = r#"<svg><foreignObject transform="translate(1, 2)" width="120" height="42"><div><span><p>&lt;Test&gt; &amp; Δ<br>two</p></span></div></foreignObject></svg>"#;
        let output = normalize(svg).expect("oxmaid state note");
        let tree = Document::parse(&output).expect("valid SVG");
        let lines: Vec<_> = tree
            .descendants()
            .filter(|n| n.is_element() && matches!(n.tag_name().name(), "text" | "tspan"))
            .filter_map(|n| n.text())
            .collect();
        assert_eq!(lines, ["<Test> & Δ", "two"]);
        assert!(
            tree.descendants()
                .any(|node| node.attribute("transform") == Some("translate(1, 2)")),
            "retain label placement"
        );
    }

    #[test]
    fn quoted_state_name_and_edge_both_display_ampersands() {
        let svg =
            oxmaid::render("stateDiagram-v2\n  state \"Log & View<br>OK\" as A\n  A --> B : A & B")
                .expect("state diagram");
        let output = normalize(&svg).expect("supported HTML");
        let tree = Document::parse(&output).expect("valid SVG");
        for name in ["Log & View", "A & B"] {
            assert!(
                tree.descendants()
                    .any(|n| n.has_tag_name("text") && n.text() == Some(name)),
                "missing {name}"
            );
        }
    }

    #[test]
    fn journey_has_one_visible_copy_of_each_label() {
        let svg = oxmaid::render("journey\n  section Open\n    Read summary: 5: Reviewer")
            .expect("journey");
        let output = normalize(&svg).expect("supported HTML");
        assert!(
            !output.contains("<foreignObject"),
            "resvg ignores foreign objects"
        );
        assert_eq!(output.matches("Read summary").count(), 1);
    }

    #[test]
    fn unknown_markup_and_malformed_boxes_fail_closed() {
        for content in ["<img src='local'/>", "<div>unclosed", "<script/>"] {
            let svg = format!(
                "<svg><foreignObject width='90' height='21'>{content}</foreignObject></svg>"
            );
            assert!(normalize(&svg).is_none(), "reject {content}");
        }
        assert!(
            normalize("<svg><foreignObject width='NaN' height='21'>Oops</foreignObject></svg>")
                .is_none(),
            "reject non-finite layout"
        );
    }
}
