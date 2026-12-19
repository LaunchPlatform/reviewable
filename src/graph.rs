//! Turn a textual caller walk into a top-down box graph.
//!
//! Rank 0 is the outermost caller. The target sits on the last rank so several
//! callers fan in, the same way the draft review shell drew "how code reaches".

use crate::symbols::CallEdgeKind;
use crate::symbols::CallPath;
use crate::symbols::CallSite;
use crate::symbols::SymbolIndex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallNode {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) target: bool,
    /// This function is a `#[test]` (or `tokio::test` / `async_std::test`).
    pub(crate) test: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlacedNode {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) path: String,
    pub(crate) line: u32,
    pub(crate) target: bool,
    pub(crate) test: bool,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DiagramEdge {
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) points: Vec<(f32, f32)>,
    pub(crate) kind: CallEdgeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathTone {
    Normal,
    Bright,
    Dim,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Diagram {
    pub(crate) nodes: Vec<PlacedNode>,
    pub(crate) edges: Vec<DiagramEdge>,
    pub(crate) paths: Vec<Vec<CallNode>>,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

struct Built {
    nodes: Vec<CallNode>,
    edges: Vec<(usize, usize, CallEdgeKind)>,
    paths: Vec<Vec<CallNode>>,
}

pub(crate) fn diagram(path: &CallPath, index: &SymbolIndex) -> Diagram {
    let built = graph(path, index);
    let placed = place(&built.nodes, &built.edges);
    Diagram {
        nodes: placed.nodes,
        edges: placed.edges,
        paths: built.paths,
        width: placed.width,
        height: placed.height,
    }
}

fn graph(path: &CallPath, index: &SymbolIndex) -> Built {
    let mut nodes: Vec<CallNode> = Vec::new();
    let mut edges: Vec<(usize, usize, CallEdgeKind)> = Vec::new();
    let mut paths = Vec::new();
    let target_node = node_for_target(path, index);
    for chain in &path.chains {
        let mut row = Vec::new();
        let last = chain.len().saturating_sub(1);
        for (step, site) in chain.iter().enumerate() {
            // The last step is its own box. Merging it into an earlier visit of the
            // same function drops the sink, and a pathless stand-in cannot be opened.
            let sink = step == last
                && if path.address.is_empty() {
                    site.name == path.target
                } else {
                    site.address == path.address
                };
            row.push(upsert_node(
                &mut nodes,
                CallNode {
                    id: site_id(site),
                    name: site.name.clone(),
                    kind: kind_of(index, site),
                    path: site.path.clone(),
                    line: site.line,
                    target: sink,
                    test: site.test,
                },
            ));
        }
        if row.last().is_none_or(|slot| !nodes[*slot].target) {
            let sink = sink_for_chain(&nodes, &row, target_node.clone());
            row.push(upsert_node(&mut nodes, sink));
        }
        for pair in row.windows(2) {
            if pair[0] == pair[1]
                || edges
                    .iter()
                    .any(|edge| edge.0 == pair[0] && edge.1 == pair[1])
            {
                continue;
            }
            let kind = index.call_edge_kind(&nodes[pair[0]].id, &nodes[pair[1]].id);
            edges.push((pair[0], pair[1], kind));
        }
        paths.push(row.iter().map(|slot| nodes[*slot].clone()).collect());
    }
    if nodes.is_empty() {
        nodes.push(target_node);
    }
    Built {
        nodes,
        edges,
        paths,
    }
}

fn upsert_node(nodes: &mut Vec<CallNode>, node: CallNode) -> usize {
    if let Some(slot) = nodes
        .iter()
        .position(|item| item.id == node.id && item.target == node.target)
    {
        if node.test {
            nodes[slot].test = true;
        }
        return slot;
    }
    nodes.push(node);
    nodes.len() - 1
}

/// The sink appended when a chain does not already end on the target.
///
/// A repeated label is not an address. Copy a visit only when it is the same
/// symbol, never a different function that shares the display name.
fn sink_for_chain(nodes: &[CallNode], row: &[usize], fallback: CallNode) -> CallNode {
    if !fallback.path.is_empty() {
        return fallback;
    }
    let Some(found) = row.iter().rev().find_map(|slot| {
        let node = &nodes[*slot];
        let same_address =
            !fallback.id.is_empty() && !fallback.id.starts_with("name:") && node.id == fallback.id;
        same_address.then(|| node.clone())
    }) else {
        return fallback;
    };
    CallNode {
        target: true,
        ..found
    }
}

fn node_for_target(path: &CallPath, index: &SymbolIndex) -> CallNode {
    if let Some(symbol) = index.symbol_by_address(&path.address) {
        return CallNode {
            id: node_address(symbol),
            name: symbol.name.clone(),
            kind: symbol.kind.clone(),
            path: symbol.path.clone(),
            line: symbol.start_line,
            target: true,
            test: index.symbol_is_test(symbol),
        };
    }
    if !path.address.is_empty() {
        return CallNode {
            id: path.address.clone(),
            name: path.target.clone(),
            kind: crate::symbols::FUNCTION.to_owned(),
            path: String::new(),
            line: 0,
            target: true,
            test: false,
        };
    }
    node_for_name(index, &path.target)
}

fn node_for_name(index: &SymbolIndex, name: &str) -> CallNode {
    if let Some(symbol) = index
        .resolve(name, "")
        .filter(|resolved| resolved.unique)
        .map(|resolved| resolved.best)
    {
        CallNode {
            id: node_address(symbol),
            name: name.to_owned(),
            kind: symbol.kind.clone(),
            path: symbol.path.clone(),
            line: symbol.start_line,
            target: true,
            test: index.symbol_is_test(symbol),
        }
    } else {
        CallNode {
            id: format!("name:{name}"),
            name: name.to_owned(),
            kind: "name".to_owned(),
            path: String::new(),
            line: 0,
            target: true,
            test: false,
        }
    }
}

fn node_address(symbol: &crate::symbols::Symbol) -> String {
    if symbol.address.is_empty() {
        format!("{}:{}:{}", symbol.path, symbol.start_line, symbol.name)
    } else {
        symbol.address.clone()
    }
}

fn site_id(site: &CallSite) -> String {
    if !site.address.is_empty() {
        return site.address.clone();
    }
    if site.path.is_empty() || site.line == 0 {
        format!("name:{}", site.name)
    } else {
        format!("{}:{}:{}", site.path, site.line, site.name)
    }
}

fn kind_of(index: &SymbolIndex, site: &CallSite) -> String {
    if let Some(symbol) = index.symbol_by_address(&site.address) {
        return symbol.kind.clone();
    }
    index
        .symbol_at(&site.path, site.line, &site.name)
        .map_or_else(
            || crate::symbols::FUNCTION.to_owned(),
            |symbol| symbol.kind.clone(),
        )
}

struct Placed {
    nodes: Vec<PlacedNode>,
    edges: Vec<DiagramEdge>,
    width: f32,
    height: f32,
}

fn place(nodes: &[CallNode], edges: &[(usize, usize, CallEdgeKind)]) -> Placed {
    if nodes.is_empty() {
        return Placed {
            nodes: Vec::new(),
            edges: Vec::new(),
            width: 16.0,
            height: 16.0,
        };
    }
    let rows = rank_rows(nodes, edges);
    let sizes: Vec<(f32, f32)> = nodes.iter().map(node_size).collect();
    let gap_x = 28.0;
    let gap_y = 40.0;
    let pad = 16.0;
    let row_widths: Vec<f32> = rows
        .iter()
        .map(|row| {
            let sum: f32 = row.iter().map(|index| sizes[*index].0).sum();
            sum + gap_x * crate::count_f32(row.len().saturating_sub(1))
        })
        .collect();
    let board = row_widths.iter().copied().fold(160.0, f32::max);
    let mut placed_box = vec![(0.0, 0.0); nodes.len()];
    let mut y = pad;
    for (row_index, row) in rows.iter().enumerate() {
        if row.is_empty() {
            continue;
        }
        let row_h = row.iter().map(|index| sizes[*index].1).fold(0.0, f32::max);
        let mut x = pad + (board - row_widths[row_index]) / 2.0;
        for index in row {
            let (w, h) = sizes[*index];
            placed_box[*index] = (x, y + (row_h - h));
            x += w + gap_x;
        }
        y += row_h + gap_y;
    }
    let placed_nodes: Vec<PlacedNode> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let (x, y) = placed_box[index];
            let (w, h) = sizes[index];
            PlacedNode {
                id: node.id.clone(),
                name: node.name.clone(),
                kind: node.kind.clone(),
                path: node.path.clone(),
                line: node.line,
                target: node.target,
                test: node.test,
                x,
                y,
                w,
                h,
            }
        })
        .collect();
    let routed = route_edges(&placed_nodes, edges);
    let (width, height) = board_bounds(&placed_nodes, &routed, board, y - gap_y + pad, pad);
    Placed {
        nodes: placed_nodes,
        edges: routed,
        width,
        height,
    }
}

fn rank_rows(nodes: &[CallNode], edges: &[(usize, usize, CallEdgeKind)]) -> Vec<Vec<usize>> {
    let mut incoming: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for &(source, target, _) in edges {
        if source == target || source >= nodes.len() || target >= nodes.len() {
            continue;
        }
        incoming[target].push(source);
    }
    let mut rank = vec![None; nodes.len()];
    let mut visiting = vec![false; nodes.len()];
    for index in 0..nodes.len() {
        rank_of(index, &incoming, &mut rank, &mut visiting);
    }
    let max_rank = rank.iter().flatten().copied().max().unwrap_or(0);
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (index, value) in rank.iter().enumerate() {
        rows[value.unwrap_or(0)].push(index);
    }
    for row in &mut rows {
        row.sort_by_key(|index| nodes[*index].id.as_str());
    }
    order_rows(&mut rows, &incoming);
    rows
}

fn route_edges(
    placed_nodes: &[PlacedNode],
    edges: &[(usize, usize, CallEdgeKind)],
) -> Vec<DiagramEdge> {
    let mut routed = Vec::new();
    for &(source, target, kind) in edges {
        let (Some(from), Some(to)) = (placed_nodes.get(source), placed_nodes.get(target)) else {
            continue;
        };
        if source == target {
            continue;
        }
        routed.push(DiagramEdge {
            from: from.id.clone(),
            to: to.id.clone(),
            points: edge_points(from, to),
            kind,
        });
    }
    routed
}

fn board_bounds(
    placed_nodes: &[PlacedNode],
    routed: &[DiagramEdge],
    board: f32,
    min_y: f32,
    pad: f32,
) -> (f32, f32) {
    let mut max_x = board + pad * 2.0;
    let mut max_y = min_y.max(pad);
    for node in placed_nodes {
        max_x = max_x.max(node.x + node.w + pad);
        max_y = max_y.max(node.y + node.h + pad);
    }
    for edge in routed {
        for (x, y) in &edge.points {
            max_x = max_x.max(*x + pad);
            max_y = max_y.max(*y + pad);
        }
    }
    (max_x, max_y)
}

fn rank_of(
    index: usize,
    incoming: &[Vec<usize>],
    rank: &mut [Option<usize>],
    visiting: &mut [bool],
) -> usize {
    if let Some(value) = rank[index] {
        return value;
    }
    if visiting[index] {
        return 0;
    }
    visiting[index] = true;
    let mut value = 0;
    for pred in &incoming[index] {
        value = value.max(rank_of(*pred, incoming, rank, visiting).saturating_add(1));
    }
    visiting[index] = false;
    rank[index] = Some(value);
    value
}

fn order_rows(rows: &mut [Vec<usize>], incoming: &[Vec<usize>]) {
    let mut index_of = vec![0usize; incoming.len()];
    for _ in 0..4 {
        for row in rows.iter() {
            for (position, index) in row.iter().enumerate() {
                index_of[*index] = position;
            }
        }
        for row in rows.iter_mut() {
            row.sort_by(|left, right| {
                bary(*left, incoming, &index_of)
                    .partial_cmp(&bary(*right, incoming, &index_of))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(index_of[*left].cmp(&index_of[*right]))
            });
        }
    }
}

fn bary(index: usize, incoming: &[Vec<usize>], index_of: &[usize]) -> f32 {
    let preds = &incoming[index];
    if preds.is_empty() {
        return crate::count_f32(index_of[index]);
    }
    let sum: usize = preds.iter().map(|pred| index_of[*pred]).sum();
    crate::count_f32(sum) / crate::count_f32(preds.len())
}

fn node_size(node: &CallNode) -> (f32, f32) {
    let chars = crate::count_f32(node.name.chars().count().max(node.kind.chars().count()));
    // Wide enough for a full Rust name when the panel has room. Fit-to-width
    // compresses horizontal space while preserving both lines of text.
    let width = (chars * 7.6 + 40.0).clamp(148.0, 560.0);
    (width, 56.0)
}

/// Keep both label rows at their natural height. The diagram scrolls
/// horizontally once its narrowest node reaches the readable minimum.
pub(crate) fn fit_to_width(diagram: &Diagram, available: f32) -> Diagram {
    let available = available.max(1.0);
    if diagram.width <= available || diagram.width <= 1.0 {
        return diagram.clone();
    }
    let scale = diagram
        .nodes
        .iter()
        .map(|node| 110.0 / node.w)
        .fold(available / diagram.width, f32::max)
        .min(1.0);
    Diagram {
        nodes: diagram
            .nodes
            .iter()
            .map(|node| PlacedNode {
                x: node.x * scale,
                w: (node.w * scale).max(8.0),
                ..node.clone()
            })
            .collect(),
        edges: diagram
            .edges
            .iter()
            .map(|edge| DiagramEdge {
                from: edge.from.clone(),
                to: edge.to.clone(),
                kind: edge.kind,
                points: edge.points.iter().map(|(x, y)| (x * scale, *y)).collect(),
            })
            .collect(),
        paths: diagram.paths.clone(),
        width: diagram.width * scale,
        height: diagram.height,
    }
}

/// Path indexes whose consecutive steps are the directed edge `from` -> `to`.
pub(crate) fn paths_through_edge(paths: &[Vec<CallNode>], from: &str, to: &str) -> Vec<usize> {
    paths
        .iter()
        .enumerate()
        .filter(|(_, chain)| {
            chain
                .windows(2)
                .any(|pair| pair[0].id == from && pair[1].id == to)
        })
        .map(|(index, _)| index)
        .collect()
}

/// Tone for a node when `highlighted` paths are selected.
///
/// An empty list leaves every node at the normal tone. A node on any selected
/// path is bright. A node on none of them is dim.
pub(crate) fn path_tone(node_id: &str, highlighted: &[usize], paths: &[Vec<CallNode>]) -> PathTone {
    membership_tone(highlighted, paths, |chain| {
        chain.iter().any(|node| node.id == node_id)
    })
}

/// Tone for an edge when `highlighted` paths are selected. Same rules as [`path_tone`].
pub(crate) fn edge_tone(
    from: &str,
    to: &str,
    highlighted: &[usize],
    paths: &[Vec<CallNode>],
) -> PathTone {
    membership_tone(highlighted, paths, |chain| {
        chain
            .windows(2)
            .any(|pair| pair[0].id == from && pair[1].id == to)
    })
}

fn membership_tone(
    highlighted: &[usize],
    paths: &[Vec<CallNode>],
    on_chain: impl Fn(&[CallNode]) -> bool,
) -> PathTone {
    if highlighted.is_empty() {
        return PathTone::Normal;
    }
    let on_path = highlighted
        .iter()
        .any(|index| paths.get(*index).is_some_and(|chain| on_chain(chain)));
    if on_path {
        PathTone::Bright
    } else {
        PathTone::Dim
    }
}

fn edge_points(from: &PlacedNode, to: &PlacedNode) -> Vec<(f32, f32)> {
    let x1 = from.x + from.w / 2.0;
    let y1 = from.y + from.h;
    let x2 = to.x + to.w / 2.0;
    let y2 = to.y;
    if (x1 - x2).abs() < 1.0 {
        vec![(x1, y1), (x2, y2)]
    } else {
        let mid = f32::midpoint(y1, y2);
        vec![(x1, y1), (x1, mid), (x2, mid), (x2, y2)]
    }
}

#[cfg(test)]
mod tests {
    use super::diagram;
    use crate::symbols::CallPath;
    use crate::symbols::CallSite;
    use crate::symbols::Symbol;
    use crate::symbols::SymbolIndex;

    fn site(name: &str, line: u32) -> CallSite {
        CallSite {
            name: name.to_owned(),
            path: "src/lib.rs".to_owned(),
            line,
            address: String::new(),
            test: false,
        }
    }

    fn symbol(name: &str, line: u32) -> Symbol {
        Symbol {
            name: name.to_owned(),
            kind: "function".to_owned(),
            path: "src/lib.rs".to_owned(),
            start_line: line,
            end_line: line + 2,
            signature_end_line: line,
            signature: format!("fn {name}()"),
            enclosing: None,
            body: String::new(),
            body_start: 0,
            address: String::new(),
        }
    }

    #[test]
    fn only_the_selected_commit_id_is_a_target() {
        let mut wrapper = site("commit_id", 685);
        wrapper.path = "src/git/mod.rs".into();
        wrapper.address = "wrapper".into();
        let mut backend = site("commit_id", 261);
        backend.path = "src/git/cli.rs".into();
        backend.address = "backend".into();
        let path = CallPath {
            target: backend.name.clone(),
            address: backend.address.clone(),
            chains: vec![vec![wrapper, backend]],
            callees: Vec::new(),
            truncated: false,
            definitions: 3,
        };
        let drawn = diagram(&path, &SymbolIndex::default());
        let targets: Vec<_> = drawn
            .nodes
            .iter()
            .filter(|n| n.target)
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(targets, ["backend"]);
        assert_eq!(drawn.nodes.len(), 2);
    }

    #[test]
    fn a_chain_stacks_boxes_toward_the_target() {
        let mut index = SymbolIndex::default();
        index.symbols.push(symbol("main", 1));
        index.symbols.push(symbol("caller", 5));
        index.symbols.push(symbol("greet", 9));
        let path = CallPath {
            target: "greet".to_owned(),
            address: String::new(),
            chains: vec![vec![site("main", 1), site("caller", 5), site("greet", 9)]],
            callees: Vec::new(),
            truncated: false,
            definitions: 1,
        };
        let drawn = diagram(&path, &index);
        assert_eq!(drawn.nodes.len(), 3);
        assert_eq!(drawn.edges.len(), 2);
        let y = |name: &str| drawn.nodes.iter().find(|node| node.name == name).unwrap().y;
        assert!(y("main") < y("caller") && y("caller") < y("greet"));
        assert!(
            drawn
                .nodes
                .iter()
                .any(|node| node.target && node.name == "greet")
        );
        assert_eq!(drawn.paths.len(), 1);
        assert_eq!(drawn.paths[0].len(), 3);
    }

    #[test]
    fn callers_share_the_row_above_the_target() {
        let mut index = SymbolIndex::default();
        index.symbols.push(symbol("left", 1));
        index.symbols.push(symbol("right", 8));
        index.symbols.push(symbol("target", 20));
        let path = CallPath {
            target: "target".to_owned(),
            address: String::new(),
            chains: vec![
                vec![site("left", 1), site("target", 20)],
                vec![site("right", 8), site("target", 20)],
            ],
            callees: Vec::new(),
            truncated: false,
            definitions: 1,
        };
        let drawn = diagram(&path, &index);
        let node = |name: &str| drawn.nodes.iter().find(|node| node.name == name).unwrap();
        assert!((node("left").y - node("right").y).abs() < 1.0);
        assert!(node("target").y > node("left").y);
        assert_eq!(drawn.edges.len(), 2);
        assert!(drawn.edges.iter().any(|edge| edge.points.len() >= 2));
    }

    #[test]
    fn one_hovered_path_brightens_only_its_nodes() {
        let mut index = SymbolIndex::default();
        index.symbols.push(symbol("left", 1));
        index.symbols.push(symbol("right", 8));
        index.symbols.push(symbol("target", 20));
        let path = CallPath {
            target: "target".to_owned(),
            address: String::new(),
            chains: vec![
                vec![site("left", 1), site("target", 20)],
                vec![site("right", 8), site("target", 20)],
            ],
            callees: Vec::new(),
            truncated: false,
            definitions: 1,
        };
        let drawn = diagram(&path, &index);
        let node = |name: &str| drawn.nodes.iter().find(|node| node.name == name).unwrap();
        assert!(drawn.paths[0].iter().any(|step| step.name == "left"));
        assert!(drawn.paths[1].iter().any(|step| step.name == "right"));
        assert_eq!(
            super::path_tone(&node("left").id, &[0], &drawn.paths),
            super::PathTone::Bright
        );
        assert_eq!(
            super::path_tone(&node("right").id, &[0], &drawn.paths),
            super::PathTone::Dim
        );
        assert_eq!(
            super::path_tone(&node("target").id, &[0], &drawn.paths),
            super::PathTone::Bright
        );
        assert_eq!(
            super::path_tone(&node("left").id, &[], &drawn.paths),
            super::PathTone::Normal
        );
        assert_eq!(
            super::edge_tone(&node("left").id, &node("target").id, &[0], &drawn.paths),
            super::PathTone::Bright
        );
        assert_eq!(
            super::edge_tone(&node("right").id, &node("target").id, &[0], &drawn.paths),
            super::PathTone::Dim
        );
        assert_eq!(
            super::path_tone(&node("right").id, &[1], &drawn.paths),
            super::PathTone::Bright
        );
        assert_eq!(
            super::path_tone(&node("left").id, &[1], &drawn.paths),
            super::PathTone::Dim
        );
    }

    #[test]
    fn an_edge_shared_by_two_paths_brightens_both() {
        let mut index = SymbolIndex::default();
        let add = |index: &mut SymbolIndex, name: &str, line: u32| {
            let mut symbol = symbol(name, line);
            symbol.address = format!("id:{name}");
            index.symbols.push(symbol);
        };
        add(&mut index, "main", 1);
        add(&mut index, "other", 8);
        add(&mut index, "helper", 14);
        add(&mut index, "target", 20);
        let step_at = |name: &str, line: u32| {
            let mut step = site(name, line);
            step.address = format!("id:{name}");
            step
        };
        let path = CallPath {
            target: "target".to_owned(),
            address: "id:target".to_owned(),
            chains: vec![
                vec![
                    step_at("main", 1),
                    step_at("helper", 14),
                    step_at("target", 20),
                ],
                vec![
                    step_at("other", 8),
                    step_at("helper", 14),
                    step_at("target", 20),
                ],
            ],
            callees: Vec::new(),
            truncated: false,
            definitions: 1,
        };
        let drawn = diagram(&path, &index);
        let node = |name: &str| drawn.nodes.iter().find(|node| node.name == name).unwrap();
        let through =
            super::paths_through_edge(&drawn.paths, &node("helper").id, &node("target").id);
        assert_eq!(through, vec![0, 1]);
        assert_eq!(
            super::paths_through_edge(&drawn.paths, &node("main").id, &node("helper").id),
            vec![0]
        );
        assert_eq!(
            super::path_tone(&node("main").id, &through, &drawn.paths),
            super::PathTone::Bright
        );
        assert_eq!(
            super::path_tone(&node("other").id, &through, &drawn.paths),
            super::PathTone::Bright
        );
        assert_eq!(
            super::edge_tone(
                &node("helper").id,
                &node("target").id,
                &through,
                &drawn.paths
            ),
            super::PathTone::Bright
        );
        assert_eq!(
            super::edge_tone(&node("main").id, &node("helper").id, &[1], &drawn.paths),
            super::PathTone::Dim
        );
    }

    #[test]
    fn empty_caller_list_still_draws_the_target() {
        let mut index = SymbolIndex::default();
        index.symbols.push(symbol("poll_highlight", 281));
        let path = CallPath {
            target: "poll_highlight".to_owned(),
            address: String::new(),
            chains: Vec::new(),
            callees: Vec::new(),
            truncated: false,
            definitions: 1,
        };
        let drawn = diagram(&path, &index);
        assert_eq!(drawn.nodes.len(), 1);
        let node = &drawn.nodes[0];
        assert!(node.target);
        assert_eq!(node.name, "poll_highlight");
        assert!(node.w > 1.0);
        assert!(node.h > 1.0);
        assert!(drawn.width >= node.w);
        assert!(drawn.height >= node.h);
        assert!(
            drawn.paths.is_empty(),
            "target with no callers has no chains"
        );
    }
}
