//! Correct renderer defaults that are illegible on the Markdown canvas.
use std::fmt::Write as _;

pub(super) fn adjust(svg: &str, theme: &str) -> String {
    let Some((header, body)) = svg.split_once('>') else {
        return svg.to_owned();
    };
    let role = header
        .split_once("aria-roledescription=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map_or("", |(role, _)| role);
    let dark = theme == "dark";
    // SVG draws in document order. Keep Sankey text above translucent flows.
    if role == "sankey"
        && let Some((start, rest)) = svg.split_once(r#"<g class="node-labels""#)
        && let Some((labels, ribbons)) = rest.split_once(r#"<g class="links""#)
        && let Some(links) = ribbons.strip_suffix("</svg>")
    {
        let (ink, halo) = if dark {
            ("white", "#222")
        } else {
            ("#222", "white")
        };
        return format!(
            r#"{start}<g class="links"{links}<g class="node-labels"{labels}<style>.node-labels text{{fill:{ink};stroke:{halo};stroke-width:3;paint-order:stroke}}</style></svg>"#
        );
    }
    let css = match role {
        "wardley" if dark => ".wardley-node-label{fill:#edf1f6}".to_owned(),
        "c4" if dark => r##"[stroke="#444444"]{stroke:#bcc6d4} marker path{fill:#bcc6d4} text[fill="#444444"]{fill:#edf1f6;stroke:#212121;stroke-width:3;paint-order:stroke}"##.to_owned(),
        "c4" => r##"text[fill="#444444"]{stroke:white;stroke-width:3;paint-order:stroke}"##.to_owned(),
        "gantt" if dark => "#oxmaid .tick line{stroke:#718094} #oxmaid .tick text,#oxmaid .taskTextOutsideRight,#oxmaid .taskTextOutsideLeft{fill:#edf1f6}".to_owned(),
        "radar" | "mindmap" => series_styles(role,theme),
        "treeView" if dark => "#oxmaid .treeView-node-label{fill:#e5e7eb} #oxmaid .treeView-node-line{stroke:#aab9c9} #oxmaid .treeView-node-description{fill:#90d393}".to_owned(),
        "treeView" => String::new(),
        // The generated default point colour contains a NaN lightness.
        "quadrantChart" if dark => r#".data-point circle[fill="hsl(180, 1.5873015873%, NaN%)"]{fill:#83ccff}"#.to_owned(),
        "agentflow" if dark => "#oxmaid .nodes .node .label-container, #oxmaid .cluster.flow-cluster rect{stroke:#a6b8cb!important;stroke-width:1.5}".to_owned(),
        "swimlane" if dark => SWIMLANE.to_owned(),
        "zenuml" if dark => ZEN_UML.to_owned(),
        _ => return svg.to_owned(),
    };
    let mut output = String::with_capacity(svg.len() + css.len() + 32);
    output.push_str(header);
    if matches!(role, "radar" | "treeView") {
        pad_labels(&mut output, svg, role);
    }
    output.push('>');
    // Append after oxmaid's stylesheet so equally specific rules take effect.
    if let Some(inner) = body.strip_suffix("</svg>") {
        output.push_str(inner);
        output.push_str("<style>");
        output.push_str(&css);
        output.push_str("</style></svg>");
    } else {
        output.push_str(body);
    }
    output
}

// Browsers can paint outside overflow=visible, a raster target cannot.
fn pad_labels(header: &mut String, svg: &str, role: &str) -> Option<()> {
    let tree = roxmltree::Document::parse(svg).ok()?;
    let view = tree.root_element().attribute_node("viewBox")?;
    let mut values = view.value().split_ascii_whitespace().map(str::parse::<f64>);
    let [x, y, w, h] = [
        values.next()?.ok()?,
        values.next()?.ok()?,
        values.next()?.ok()?,
        values.next()?.ok()?,
    ];
    let margin = if role == "radar" {
        tree.descendants()
            .filter(|n| {
                matches!(
                    n.attribute("class"),
                    Some("radarAxisLabel" | "radarLegendText")
                )
            })
            .filter_map(|n| n.text())
            .map(|s| oxmaid::text::text_width(s, 12.))
            .fold(16., f64::max)
    } else {
        8. + w * 0.06
    };
    header.get(view.range_value())?;
    header.replace_range(
        view.range_value(),
        &format!("{} {} {} {}", x - margin, y - 8., w + 2. * margin, h + 16.),
    );
    Some(())
}

fn series_styles(role: &str, theme: &str) -> String {
    let colors = if theme == "dark" {
        [
            "#76c5ff", "#ffb468", "#79deb4", "#e9a2f5", "#eb848f", "#ffdf79", "#b4a5ff", "#67dbef",
            "#c7e392", "#fda1ce", "#c3cad8", "#ceb39d",
        ]
    } else {
        [
            "#1665b4", "#b95010", "#117a62", "#853099", "#bc3b42", "#886409", "#6144ba", "#0c7790",
            "#568117", "#b03c7c", "#536075", "#86634a",
        ]
    };
    let mut css = String::new();
    if role == "radar" {
        css.push_str("#oxmaid .radarGraticule{fill:none;stroke:#87909d;stroke-opacity:0.6}");
    } else if theme == "dark" {
        css.push_str("#oxmaid .section-root .label-container{fill:#325578} #oxmaid .section-root text{fill:white}");
    }
    for (i, color) in colors.iter().enumerate() {
        if role == "radar" {
            let _ = write!(
                css,
                "#oxmaid .radarCurve-{i}, #oxmaid .radarLegendBox-{i}{{stroke:{color};fill:{color};fill-opacity:0.24}}"
            );
        } else {
            // oxmaid emits negative widths at deeper levels, hiding branches.
            let _ = write!(
                css,
                "#oxmaid .edgePaths .section-edge-{i}{{stroke:{color};stroke-width:3;fill:none}}"
            );
        }
    }
    css
}

const SWIMLANE: &str = "
.swimlane-body,.swimlane-title{fill:#243140;stroke:#71869a}
.node rect,.node polygon,.node circle,.node ellipse,.node path{fill:#343951;stroke:#aca9ef}
text,marker path,marker circle{fill:#e7edf7}
.flowchart-link,marker path{stroke:#e7edf7}
.edge-labels rect{fill:#243140}
";

const ZEN_UML:&str="
.zenuml,.zenuml .seq-number{fill:#e7edf7}
.zenuml .frame-border-inner{fill:#212932}
.zenuml .frame-border-outer{fill:#95a6b7}
.zenuml .participant-box,.zenuml .occurrence,.zenuml .fragment-header,.zenuml .divider-bg{fill:#344456}
.zenuml .participant-box,.zenuml .lifeline,.zenuml .frame-header-line,.zenuml .fragment-border,.zenuml .group-outline,.zenuml .participant-icon,.zenuml .fragment-icon{stroke:#95a6b7}
.zenuml .message-line,.zenuml .return-line,.zenuml .arrow-head{stroke:#e7edf7}
.zenuml .arrow-head{fill:#e7edf7}
.zenuml .arrow-open{fill:none}
";
#[cfg(test)]
mod tests {
    use super::adjust;
    use resvg::usvg::{Options, Resolvers, Tree};

    #[test]
    fn wardley_anchor_uses_visible_ink_on_dark_maps() {
        let svg = oxmaid::render(include_str!("../../../../docs/mermaid/wardley.mmd")).unwrap();
        assert!(adjust(&svg, "dark").contains(".wardley-node-label{fill:#edf1f6}"));
    }

    #[test]
    fn sankey_labels_are_above_the_ribbons() {
        let svg = oxmaid::render(include_str!("../../../../docs/mermaid/sankey.mmd")).unwrap();
        let painted = adjust(&svg, "dark");
        assert!(
            painted.find("class=\"links\"").unwrap()
                < painted.find("class=\"node-labels\"").unwrap()
        );
    }

    fn parse(svg: &str) -> Tree {
        Tree::from_str(svg, &Options::default(), &Resolvers::default()).expect("valid SVG")
    }

    #[test]
    fn tree_and_radar_leave_room_for_projecting_labels() {
        for source in [
            include_str!("../../../../docs/mermaid/tree-view.mmd"),
            include_str!("../../../../docs/mermaid/radar.mmd"),
        ] {
            let svg = oxmaid::render(source).expect("diagram");
            let original = parse(&svg).size();
            for theme in ["default", "dark"] {
                let padded = parse(&adjust(&svg, theme)).size();
                assert!(
                    padded.width() > original.width(),
                    "labels can extend outside the original viewport"
                );
            }
        }
    }

    #[test]
    fn branch_lines_survive_invalid_negative_stroke_widths() {
        let svg =
            oxmaid::render(include_str!("../../../../docs/mermaid/mindmap.mmd")).expect("mindmap");
        let adjusted = adjust(&svg, "default");
        let tree = parse(&adjusted);
        let path = tree
            .node_by_id("oxmaid-edge_1_2")
            .expect("link to the Files leaf");
        assert!(
            path.abs_stroke_bounding_box().expect("stroke").height()
                > path.abs_bounding_box().expect("path bounds").height(),
            "leaf must have a visible stroke"
        );
    }
}
