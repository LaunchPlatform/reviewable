//! Bound work that oxmaid's source and explicit-edge budgets do not cover.
use oxmaid::{Diagram, DiagramKind, flowchart::Flowchart};
use regex::Regex;
use std::sync::LazyLock;

/// Check before parsing. In particular, the parser expands groups joined by
/// `&` into all pairs of edges and clones block spaces before checking limits.
pub(super) fn accepts(source: &str, kind: DiagramKind) -> bool {
    static ACTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?im)(?:^|;)\s*(?:click|callback|link|href)\s")
            .expect("valid action expression")
    });
    static ACTIVE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<\s*(?:img|image|script|iframe|a)\b|\b(?:url\s*\(|(?:img|href)["']?\s*:|javascript\s*:)"#)
            .expect("valid active content expression")
    });
    if source.matches(['\n', ';']).count() > 128
        || source.matches("\\n").count() + source.to_ascii_lowercase().matches("<br").count() > 32
        || ACTIVE.is_match(source)
        || (matches!(
            kind,
            DiagramKind::Flowchart
                | DiagramKind::Agentflow
                | DiagramKind::Class
                | DiagramKind::State
                | DiagramKind::Gantt
        ) && ACTION.is_match(source))
        || !safe_settings(source)
    {
        return false;
    }

    // Shape data can itself contain recursive YAML lists and mappings.
    if source.contains("@{")
        && (source.matches(['[', '{']).count() > 96 || source.matches("- ").count() > 96)
    {
        return false;
    }
    match kind {
        DiagramKind::Flowchart | DiagramKind::Agentflow => source.matches('&').count() <= 48,
        DiagramKind::Block => safe_blocks(source),
        DiagramKind::Gantt => safe_schedule(source),
        DiagramKind::Railroad | DiagramKind::ZenUml | DiagramKind::State => {
            source.matches(['(', '[', '{']).count() <= 96
        }
        _ => true,
    }
}

fn safe_blocks(source: &str) -> bool {
    static SPACE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"space:([0-9]+)").expect("valid block spacing expression"));
    // Composite sizes are calculated twice at every nesting level. Also
    // budget the total number of spaces cloned across all declarations.
    let mut remaining = 128_usize;
    source.matches("block").count() <= 12
        && SPACE.captures_iter(source).all(|space| {
            let Ok(width) = space[1].parse::<usize>() else {
                return false;
            };
            let Some(left) = remaining.checked_sub(width) else {
                return false;
            };
            remaining = left;
            true
        })
}

// Keep presentation options while excluding arbitrary CSS, security settings,
// limits, and user-controlled iteration counts and geometry.
fn safe_settings(source: &str) -> bool {
    let mut lines = source.trim_start().lines();
    if lines.next().is_some_and(|line| line.trim_end() == "---") {
        let mut settings = String::new();
        for line in lines {
            if line.trim() == "---" {
                break;
            }
            if !line.starts_with("title: ") || line.contains(['[', '{']) {
                settings.push_str(line);
                settings.push('\n');
            }
        }
        if !safe_options(&settings) {
            return false;
        }
    }
    source.split("%%{").skip(1).all(|rest| {
        rest.split_once("}%%")
            .is_some_and(|(settings, _)| safe_options(settings))
    })
}

fn safe_options(settings: &str) -> bool {
    // Require complete quoted strings so a terminator embedded in a value
    // cannot hide additional options. Reject nested lists and escapes.
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^(?:[\s{},:\w.-]|"[^"\\]*"|'[^'\\]*')*$"#).expect("valid settings expression")
    });
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([\w.-]+)['"]?\s*:"#).expect("valid settings key expression")
    });
    settings.len() <= 1024
        && settings.matches('{').count() <= 12
        && settings.matches(':').count() <= 24
        && settings.matches("- ").count() <= 16
        && !settings.contains("handDrawn")
        && TOKENS.is_match(settings)
        && KEY.captures_iter(settings).all(|key| {
            if &key[1] == "titleFontSize" {
                let value = settings[key.get(0).expect("matched key").end()..].trim_start();
                let token = value.split([',', '}', '\n']).next().unwrap_or_default();
                return token
                    .trim()
                    .parse::<u8>()
                    .is_ok_and(|size| (8..=64).contains(&size));
            }
            matches!(
                &key[1],
                "init"
                    | "initialize"
                    | "config"
                    | "theme"
                    | "look"
                    | "layout"
                    | "flowchart"
                    | "gitGraph"
                    | "mainBranchName"
                    | "xyChart"
                    | "xychart-beta"
                    | "curve"
                    | "htmlLabels"
                    | "useMaxWidth"
                    | "showData"
                    | "markdownAutoWrap"
                    | "inheritDir"
            )
        })
}

// Excluded days are checked one by one during parsing. Keep large durations
// from causing years of calendar iteration per task.
fn safe_schedule(source: &str) -> bool {
    static DURATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([0-9]+(?:\.[0-9]+)?)(ms|[yMwdhms])\b").expect("valid duration expression")
    });
    if !source.to_ascii_lowercase().contains("excludes") {
        return true;
    }
    // An "until" end field resolves to another task's start. With exclusions
    // the parser walks that entire span, which has no literal duration to cap.
    if source.split([':', ',']).skip(1).any(|field| {
        field
            .trim_start()
            .strip_prefix("until")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    }) {
        return false;
    }
    // With exclusions, non-ISO end dates also trigger a day-by-day loop
    // inside the parser, before we have access to the resolved schedule.
    if source.split([';', '\n']).any(|line| {
        let mut tokens = line.split_whitespace();
        tokens
            .next()
            .is_some_and(|key| key.eq_ignore_ascii_case("dateFormat"))
            && tokens.next() != Some("YYYY-MM-DD")
    }) {
        return false;
    }
    let mut days = 0.0;
    for value in DURATION.captures_iter(source) {
        let factor = match &value[2] {
            "y" => 366.0,
            "M" => 31.0,
            "w" => 7.0,
            "d" => 1.0,
            "h" => 1.0 / 24.0,
            "m" => 1.0 / 1440.0,
            "s" => 1.0 / 86400.0,
            _ => 1.0 / 86_400_000.0,
        };
        days += value[1].parse::<f64>().unwrap_or(f64::INFINITY) * factor;
    }
    days <= 10_000.0
}

/// Check expanded models before the layout algorithm or SVG writer runs.
pub(super) fn accepts_layout(diagram: &Diagram) -> bool {
    match diagram {
        // oxmaid 0.6.2 gitgraph::rows slices the next three bytes at each
        // character looking for "<br". Only branch names reach that helper.
        Diagram::GitGraph(chart) => chart.branches.iter().all(|branch| {
            branch.name.char_indices().all(|(start, _)| {
                start + 3 >= branch.name.len() || branch.name.is_char_boundary(start + 3)
            })
        }),
        Diagram::Flowchart(chart) => {
            safe_graph(chart) && classic_edges(chart) && classic_shapes(chart)
        }
        Diagram::Agentflow(chart) => safe_graph(&chart.graph),
        Diagram::State(chart) => {
            chart.nodes.len() <= 96 && chart.nodes.iter().all(|n| n.link.is_none())
        }
        Diagram::Class(chart) => {
            chart.classes.len() <= 96
                && chart.namespaces.len() <= 16
                && chart
                    .classes
                    .iter()
                    .all(|c| c.link.is_none() && !c.have_callback)
        }
        Diagram::Venn(chart) => chart.regions.iter().all(|region| region.sets.len() <= 10),
        Diagram::Gantt(chart) => {
            readable_ticks(chart)
                && chart.tasks.iter().all(|task| task.link.is_none())
                && chart.axis_format.as_ref().is_none_or(|fmt| fmt.len() <= 64)
        }
        Diagram::Block(chart) => chart.nodes.len() <= 128,
        Diagram::Packet(chart) => chart.fields.last().is_some_and(|f| f.end < 2048),
        Diagram::Sankey(chart) => chart.links.len() <= 48,
        Diagram::Radar(chart) => chart.axes.len() <= 64 && chart.options.ticks <= 32.0,
        // Force-directed layouts simulate every pair of nodes for many rounds.
        Diagram::Mindmap(chart) => chart.nodes.len() <= 64,
        Diagram::Architecture(chart) => chart.node_order.len() <= 64 && chart.groups.len() <= 12,
        Diagram::C4(chart) => chart.boundaries.len() <= 16 && chart.elements.len() <= 96,
        Diagram::UseCase(chart) => chart.boundaries.len() <= 16 && chart.nodes.len() <= 96,
        _ => true,
    }
}

// Estimate custom tick density before oxmaid builds an SVG element per tick.
fn readable_ticks(chart: &oxmaid::gantt::Gantt) -> bool {
    let Some(interval) = &chart.tick_interval else {
        return true;
    };
    let Some(index) = interval.find(|c: char| !c.is_ascii_digit()) else {
        return false;
    };
    let Ok(count) = interval[..index].parse::<i64>() else {
        return false;
    };
    let unit = match &interval[index..] {
        "millisecond" => 1,
        "second" => 1_000,
        "minute" => 60_000,
        "hour" => 3_600_000,
        "day" => 86_400_000,
        "week" => 604_800_000,
        "month" => 2_592_000_000,
        _ => return false,
    };
    let start = chart.tasks.iter().map(|t| t.start.unix_millis()).min();
    let end = chart.tasks.iter().map(|t| t.end.unix_millis()).max();
    start.zip(end).is_some_and(|(a, b)| {
        count > 0 && b.abs_diff(a) <= count.saturating_mul(unit * 64).unsigned_abs()
    })
}

fn classic_edges(chart: &Flowchart) -> bool {
    use oxmaid::flowchart::EdgeEnd;

    // A layout-only link can become a visible relationship when its style
    // is ignored. Only swimlanes emit link styles in oxmaid's classic mode.
    if chart.config.layout.as_deref() != Some("swimlane")
        && (!chart.default_link_styles.is_empty()
            || chart.edges.iter().any(|edge| !edge.styles.is_empty()))
    {
        return false;
    }
    // Empty leaf clusters have no geometry, and cluster-to-self edges are
    // skipped by the node loop router. Both silently lose connections.
    chart.subgraphs.iter().enumerate().all(|(index, _)| {
        chart.nodes.iter().any(|node| node.subgraph == Some(index))
            || chart
                .subgraphs
                .iter()
                .any(|group| group.parent == Some(index))
    }) && chart
        .edges
        .iter()
        .all(|edge| edge.from != edge.to || matches!(edge.from, EdgeEnd::Node(_)))
}

// Other shapes silently become rectangles in oxmaid's classic renderer.
fn classic_shapes(chart: &Flowchart) -> bool {
    use oxmaid::flowchart::NodeShape as Shape;
    let swimlane = chart.config.layout.as_deref() == Some("swimlane");
    chart.nodes.iter().all(|node| {
        node.icon.is_none()
            && match node.shape {
                Shape::Rect
                | Shape::Rounded
                | Shape::Stadium
                | Shape::Subroutine
                | Shape::Cylinder
                | Shape::Circle
                | Shape::DoubleCircle
                | Shape::Diamond
                | Shape::Hexagon
                | Shape::Odd
                | Shape::LeanRight
                | Shape::LeanLeft
                | Shape::TrapezoidBottom
                | Shape::TrapezoidTop => true,
                Shape::Text | Shape::Ellipse => swimlane,
                _ => false,
            }
    })
}

fn safe_graph(chart: &Flowchart) -> bool {
    chart.nodes.len() <= 96
        && chart.subgraphs.len() <= 16
        && chart.nodes.iter().all(|n| {
            n.link.is_none()
                && [n.asset_width, n.asset_height]
                    .into_iter()
                    .flatten()
                    .all(|size| (1.0..=512.0).contains(&size))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_subgraph_endpoints_cannot_lose_their_incoming_edge() {
        let source = "flowchart LR\nsubgraph Empty\nend\nA -->|urgent| Empty";
        assert!(!accepts_layout(&oxmaid::parse(source).unwrap()));
        let nested = source.replace("Empty\nend", "Empty\nsubgraph Child\nB --> C\nend\nend");
        assert!(accepts_layout(&oxmaid::parse(&nested).unwrap()));
    }

    #[test]
    fn omitted_subgraph_self_loops_require_source_fallback() {
        let source = "flowchart LR\nsubgraph Retry\nA --> B\nend\nRetry -->|failed| Retry";
        assert!(!accepts_layout(&oxmaid::parse(source).unwrap()));
        let node_loop = source.replace("Retry -->|failed| Retry", "A -->|failed| A");
        assert!(accepts_layout(&oxmaid::parse(&node_loop).unwrap()));
    }

    #[test]
    fn hidden_layout_links_must_not_become_visible_relationships() {
        let graph = "flowchart LR\nA --- B\nB --- C";
        assert!(accepts_layout(&oxmaid::parse(graph).unwrap()));
        for target in ["1", "default"] {
            let source = format!("{graph}\nlinkStyle {target} stroke:transparent,stroke-width:0px");
            assert!(
                !accepts_layout(&oxmaid::parse(&source).unwrap()),
                "{source}"
            );
        }
    }

    #[test]
    fn classic_flowcharts_preserve_unsupported_shapes_as_source() {
        for shape in [
            "shape: doc",
            "shape: start",
            "icon: 'fa:user', form: 'circle'",
        ] {
            let source = format!("flowchart LR\nA@{{ {shape} }} --> B");
            assert!(
                !accepts_layout(&oxmaid::parse(&source).unwrap()),
                "{source}"
            );
        }
    }

    #[test]
    fn excluded_days_cannot_expand_an_until_dependency_before_layout() {
        let source = "gantt\nexcludes 2024-01-01\nX :x, 9999-01-01, 1d\nY :2020-01-01, until x";
        assert!(!accepts(source, DiagramKind::Gantt));
        assert!(safe_schedule(&source.replace("excludes 2024-01-01", "")));
        assert!(safe_schedule(&source.replace("until x", "2d")));
        assert!(safe_schedule(
            "gantt\nexcludes weekends\nWait until ready :2026-01-01, 2d"
        ));
    }

    #[test]
    fn bound_custom_calendar_iteration_and_tick_density() {
        let crowded = "gantt\ntickInterval 1hour\nA :2026-01-01, 2026-04-01";
        assert!(!accepts_layout(&oxmaid::parse(crowded).unwrap()));
        assert!(accepts_layout(
            &oxmaid::parse(&crowded.replace("1hour", "1week")).unwrap()
        ));
        assert!(!safe_schedule(
            "gantt\ndateFormat DD/MM/YYYY\nexcludes 01/01/2026\nA :01/01/2000, 01/01/2100"
        ));
    }

    #[test]
    fn custom_main_branch_can_be_checked_out() {
        let source = "---\nconfig:\n  gitGraph:\n    mainBranchName: master\n---\ngitGraph\ncommit\nbranch next\ncommit\ncheckout master\nmerge next";
        assert!(accepts(source, DiagramKind::GitGraph));
        assert!(accepts_layout(&oxmaid::parse(source).unwrap()));
    }

    #[test]
    fn branch_names_respect_utf8_boundaries() {
        let history = oxmaid::parse("gitGraph\ncommit\nbranch \"🚀\"\ncommit").unwrap();
        assert!(
            !accepts_layout(&history),
            "oxmaid panics while splitting this branch label"
        );
        let safe = oxmaid::parse("gitGraph\ncommit id: \"🚀\"\nbranch \"发布\"\ncommit").unwrap();
        assert!(accepts_layout(&safe), "keep supported Unicode labels");
    }

    #[test]
    fn journey_verbs_do_not_trigger_link_filtering() {
        let source = "journey\nsection Review\nLink a patch: 5: Reviewer";
        assert!(
            accepts(source, oxmaid::detect(source).unwrap()),
            "journey tasks are plain text"
        );
    }

    #[test]
    fn stops_expansion_before_parse() {
        // parse_with checks the edge count only after creating the Cartesian product.
        let group = "a & ".repeat(200);
        let fanout = format!("graph LR\n{group}b --> {group}c");
        let nested = format!(
            "%%{{init: {}0{}}}%%\npie\n\"a\": 1",
            "[".repeat(500),
            "]".repeat(500)
        );
        for source in [
            &fanout[..],
            &nested,
            "block-beta\nspace:999999",
            "gantt\nexcludes weekends\nTask :2020-01-01, 2000000d",
        ] {
            assert!(
                !accepts(source, oxmaid::detect(source).unwrap()),
                "unsafe input: {source}"
            );
        }
    }

    #[test]
    fn rejects_active_content_but_keeps_presentation_settings() {
        for source in [
            "flowchart LR\nA --> B;click B call run()",
            "---\ntitle: Hello\n---suffix\nconfig:\n  maxEdges: 1000\n---\nflowchart LR\nA --> B",
            "%%{init: {'theme':'a}%%b', 'themeCSS':'body {}'}}%%\npie\n\"a\": 1",
            "flowchart LR\nA@{ img: 'file:///image' }",
            "%%{init: {'themeCSS':'body {}'}}%%\npie\n\"a\": 1",
            "---\nconfig:\n  securityLevel: loose\n---\nflowchart LR\nA --> B",
        ] {
            assert!(
                !accepts(source, oxmaid::detect(source).unwrap()),
                "active input: {source}"
            );
        }
        let source = "---\ntitle: Summary\nconfig:\n  theme: dark\n---\nflowchart LR\nA & B --> C";
        assert!(
            accepts(source, DiagramKind::Flowchart),
            "ordinary branching diagram"
        );
        let graph = oxmaid::parse(source).unwrap();
        assert!(accepts_layout(&graph), "branching remains renderable");
        assert_eq!(graph.edge_count(), 2);
    }

    #[test]
    fn bounds_venn_unions_even_when_there_are_few_unique_sets() {
        let chart =
            oxmaid::parse("venn-beta\nset A\nset B\nunion A,B,A,B,A,B,A,B,A,B,A,B").unwrap();
        assert!(
            !accepts_layout(&chart),
            "pairwise expansion includes repeated set IDs"
        );
    }

    #[test]
    fn checks_expanded_packet_ranges_before_rendering() {
        let packet = oxmaid::parse("packet-beta\n+8: \"Version\"\n+9000000: \"Data\"").unwrap();
        assert!(
            !accepts_layout(&packet),
            "a short field can span thousands of SVG rows"
        );
    }
}
