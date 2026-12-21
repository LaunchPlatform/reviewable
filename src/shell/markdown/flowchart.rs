//! Restrict the upstream flowchart parser to complete, paintable chains.
use egui_mermaid::layout::{self, Diagram, Flow};
use regex::Regex;
use std::sync::LazyLock;

pub(super) fn parse(source: &str, measure: &impl Fn(&str) -> (f32, f32)) -> Option<Flow> {
    // The upstream parser silently ignores unknown statements. Only pass it
    // complete chains we can paint, bounding layout before graph expansion.
    static CHAIN: LazyLock<Regex> = LazyLock::new(|| {
        let id = r"[A-Za-z0-9_]+(?:-[A-Za-z0-9_]+)*";
        let label = r#"(?:"[^"]+"|[^"\[\](){}]+)"#;
        let node = format!(r"{id}(?:\[{label}\]|\({label}\)|\{{{label}\}})?");
        Regex::new(&format!(r"^{node}(?:\s*-->\s*(?:\|[^|]+\|\s*)?{node})+$"))
            .expect("valid Mermaid chain expression")
    });
    if source.len() > 8192 {
        return None;
    }
    let mut lines = source
        .lines()
        .map(str::trim)
        // A Mermaid comment extends to the newline, including semicolons.
        .filter(|line| !line.starts_with("%%") || line.starts_with("%%{"))
        .flat_map(|line| line.split(';'))
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let header = lines.next()?;
    let mut words = header.split_whitespace();
    if !matches!(words.next(), Some("flowchart" | "graph"))
        || !matches!(words.next(), Some("LR" | "RL" | "TD" | "TB" | "BT"))
        || words.next().is_some()
    {
        return None;
    }
    let mut input = header.to_owned();
    let mut edges = 0;
    for line in lines {
        edges += line.matches("-->").count();
        if edges > 32 || line.contains("%%") || !CHAIN.is_match(line) {
            return None;
        }
        input.push('\n');
        input.push_str(line);
    }
    if edges == 0 {
        return None;
    }

    // Bound soft breaks before measuring untrusted multiline labels.
    if input.matches("\\n").count() + input.matches("<br").count() > 32 {
        return None;
    }
    let Diagram::Flow(flow) = layout::parse(&input, &measure) else {
        return None;
    };
    (flow.size.1 <= 2048.
        && flow.edges.len() == edges
        && flow.nodes.iter().all(|n| {
            matches!(
                n.shape,
                layout::Shape::Rect | layout::Shape::Round | layout::Shape::Diamond
            )
        }))
    .then_some(flow)
}
