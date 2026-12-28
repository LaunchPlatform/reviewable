//! Preserve symbol identity and call order for the file map.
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
pub(crate) struct DiagramEdge {
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) kind: CallEdgeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Diagram {
    pub(crate) nodes: Vec<CallNode>,
    pub(crate) edges: Vec<DiagramEdge>,
    pub(crate) paths: Vec<Vec<CallNode>>,
}

pub(crate) fn diagram(path: &CallPath, index: &SymbolIndex) -> Diagram {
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
    let edges = edges
        .into_iter()
        .map(|(from, to, kind)| DiagramEdge {
            from: nodes[from].id.clone(),
            to: nodes[to].id.clone(),
            kind,
        })
        .collect();
    Diagram {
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
        assert!(
            drawn.paths.is_empty(),
            "target with no callers has no chains"
        );
    }
}
