//! A file occupies the nearest layer in which it appears. Keep addresses
//! on the links, even when both ends project onto the same file.
use super::TestVisibility;
use crate::graph::{CallNode, Diagram};
use crate::highlight::TokenSpan;
use crate::symbols::{CallEdgeKind, SymbolIndex};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub number: u32,
    pub text: String,
    pub spans: Vec<TokenSpan>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Panel {
    pub path: String,
    pub depth: usize,
    pub nodes: Vec<CallNode>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Port {
    pub panel: usize,
    pub node: usize,
    pub line: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Link {
    pub from: Port,
    pub to: Port,
    pub kind: CallEdgeKind,
    pub depth: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Scene {
    pub scopes: BTreeMap<String, std::ops::RangeInclusive<u32>>,
    pub entries: BTreeSet<String>,
    pub limited: bool,
    pub panels: Vec<Panel>,
    pub links: Vec<Link>,
}

pub(super) const DEFAULT_DEPTH: usize = 6;
pub(super) const MAX_DEPTH: usize = 20;
pub(super) const MAX_EDGES: usize = 96;

// Recognize conventional launch functions from indexed source, never from
// missing callers: a layer limit or a hidden test can also make a root.
fn is_entry(symbol: &crate::symbols::Symbol) -> bool {
    let path = symbol.path.as_str();
    let name = symbol.name.as_str();
    let extension = path.rsplit('.').next().unwrap_or_default();
    let signature = symbol.signature.as_str();
    match extension {
        "java" => {
            name == "main"
                && signature.contains("static")
                && signature.contains("void")
                && signature.contains("String")
        }
        "cs" => name == "Main" && signature.contains("static"),
        _ if symbol.enclosing.is_some() => false,
        "rs" => {
            name == "main"
                && (path == "main.rs"
                    || path.ends_with("/main.rs")
                    || path == "build.rs"
                    || path.ends_with("/build.rs")
                    || path.starts_with("src/bin/")
                    || path.contains("/src/bin/")
                    || path.starts_with("examples/")
                    || path.contains("/examples/"))
        }
        "c" | "cpp" | "cc" | "cxx" => matches!(name, "main" | "wmain" | "WinMain" | "wWinMain"),
        "kt" | "go" => name == "main",
        _ => false,
    }
}

impl Scene {
    pub(super) fn build(graph: &Diagram, index: &SymbolIndex, visibility: TestVisibility) -> Self {
        let mut scene = Self::default();
        let mut ports = BTreeMap::new();
        // Insert the sink first so recursive visits share its port.
        for node in graph.nodes.iter().filter(|node| node.target) {
            ports.insert(&node.id, scene.place(node, 0, index));
        }
        let mut seen = BTreeSet::new();
        for depth in 1..=2 {
            for path in &graph.paths {
                let Some([caller, target]) = path.windows(2).rev().nth(depth - 1) else {
                    continue;
                };
                if !seen.insert((&caller.id, &target.id)) {
                    continue;
                }
                let Some(&to) = ports.get(&target.id) else {
                    continue;
                };
                let Some(node) = graph.nodes.iter().find(|n| n.id == caller.id) else {
                    continue;
                };
                let mut from = *ports
                    .entry(&node.id)
                    .or_insert_with(|| scene.place(node, depth, index));
                if let Some(line) = index.map_call_line(&caller.id, &target.id) {
                    from.line = line;
                }
                let kind = graph
                    .edges
                    .iter()
                    .find(|edge| edge.from == caller.id && edge.to == target.id)
                    .map_or_else(
                        || index.call_edge_kind(&caller.id, &target.id),
                        |edge| edge.kind,
                    );
                scene.links.push(Link {
                    from,
                    to,
                    kind,
                    depth,
                });
            }
        }
        scene.extend(index, visibility);
        for (slot, panel) in scene.panels.iter_mut().enumerate() {
            let calls = scene
                .links
                .iter()
                .filter(|link| link.from.panel == slot)
                .map(|link| link.from.line);
            panel.load_rows(index, calls);
        }
        scene
    }

    // Preserve the first two levels of the Paths view. Walk each new
    // function once, breadth first, even in recursive or diamond graphs.
    fn extend(&mut self, index: &SymbolIndex, visibility: TestVisibility) {
        let mut known = BTreeMap::new();
        for (panel, file) in self.panels.iter().enumerate() {
            for (node, n) in file.nodes.iter().enumerate() {
                known.insert(
                    n.id.clone(),
                    Port {
                        panel,
                        node,
                        line: n.line,
                    },
                );
            }
        }
        let mut visited: BTreeSet<_> = self
            .links
            .iter()
            .map(|l| self.node(l.to).id.clone())
            .collect();
        let mut frontier: Vec<_> = self
            .links
            .iter()
            .filter(|l| l.depth == 2)
            .map(|l| known[&self.node(l.from).id])
            .collect();
        // Probe the boundary for an eligible caller before reporting truncation.
        for depth in 3..=MAX_DEPTH + 1 {
            let mut next = Vec::new();
            for to in frontier {
                let address = self.node(to).id.clone();
                if !visited.insert(address.clone()) {
                    continue;
                }
                let callers = index
                    .map_callers(&address)
                    .filter(|site| visibility == TestVisibility::IncludeTests || !site.test)
                    .filter(|site| site.address != address);
                for (rank, site) in callers.enumerate() {
                    if depth > MAX_DEPTH || self.links.len() >= MAX_EDGES {
                        self.limited = true;
                        return;
                    }
                    if rank >= 4 {
                        self.limited = true;
                        break;
                    }
                    let mut from = *known.entry(site.address.clone()).or_insert_with(|| {
                        let node = CallNode {
                            id: site.address.clone(),
                            name: site.name,
                            kind: "function".into(),
                            path: site.path,
                            line: site.line,
                            target: false,
                            test: site.test,
                        };
                        let port = self.place(&node, depth, index);
                        next.push(port);
                        port
                    });
                    from.line = index
                        .map_call_line(&site.address, &address)
                        .unwrap_or(from.line);
                    self.links.push(Link {
                        from,
                        to,
                        depth,
                        kind: index.call_edge_kind(&site.address, &address),
                    });
                }
            }
            frontier = next;
            if frontier.is_empty() {
                break;
            }
        }
    }

    /// A branch expansion includes chains within the same file. Keep the
    /// original function identities even when a branch re-enters a file.
    pub(super) fn visible(&self, layers: usize, expanded: &BTreeSet<String>) -> (Self, Vec<usize>) {
        let mut out = Self {
            entries: self.entries.clone(),
            scopes: self.scopes.clone(),
            ..Self::default()
        };
        let mut ports = BTreeMap::new();
        let mut hidden = BTreeMap::<&str, BTreeSet<&str>>::new();
        for (file, panel) in self.panels.iter().enumerate() {
            for (node, n) in panel.nodes.iter().enumerate().filter(|(_, n)| n.target) {
                ports.insert((file, node), out.insert_node(n, 0));
            }
        }
        for l in &self.links {
            let path = self.panels[l.to.panel].path.as_str();
            let to = ports.get(&(l.to.panel, l.to.node)).copied();
            if l.depth > layers && !expanded.contains(path) {
                // Links are in hop order. Expanding this file also exposes the
                // callers of functions just revealed inside the same file.
                let callers = hidden.entry(path).or_default();
                if to.is_some() || callers.contains(self.node(l.to).id.as_str()) {
                    callers.insert(&self.node(l.from).id);
                }
                continue;
            }
            let Some(to) = to else { continue };
            let mut from = *ports
                .entry((l.from.panel, l.from.node))
                .or_insert_with(|| out.insert_node(self.node(l.from), l.depth));
            from.line = l.from.line;
            out.links.push(Link { from, to, ..*l });
        }
        for (slot, panel) in out.panels.iter_mut().enumerate() {
            let file = self.panels.iter().find(|p| p.path == panel.path);
            let anchors: Vec<_> = panel
                .nodes
                .iter()
                .map(|n| n.line)
                .chain(
                    out.links
                        .iter()
                        .filter(|l| l.from.panel == slot)
                        .map(|l| l.from.line),
                )
                .collect();
            if let Some(file) = file {
                let mut last = None;
                for row in &file.rows {
                    if row.number == 0
                        || !anchors.iter().any(|&n| {
                            (n.saturating_sub(3)..=n.saturating_add(9)).contains(&row.number)
                        })
                    {
                        continue;
                    }
                    if last.is_some_and(|n| n < row.number.saturating_sub(1)) {
                        panel.rows.push(Row {
                            number: 0,
                            text: "…".into(),
                            spans: vec![],
                        });
                    }
                    panel.rows.push(row.clone());
                    last = Some(row.number);
                }
            }
        }
        let counts = out
            .panels
            .iter()
            .map(|p| hidden.get(p.path.as_str()).map_or(0, BTreeSet::len))
            .collect();
        (out, counts)
    }

    fn place(&mut self, node: &CallNode, depth: usize, index: &SymbolIndex) -> Port {
        if let Some(symbol) = index.symbol_by_address(&node.id) {
            self.scopes
                .insert(node.id.clone(), symbol.start_line..=symbol.end_line);
            if is_entry(symbol) {
                self.entries.insert(node.id.clone());
            }
        }
        let mut definition = node.clone();
        if let Some(mark) = index.definition_mark(&node.id) {
            definition.line = mark.line;
        }
        self.insert_node(&definition, depth)
    }

    fn insert_node(&mut self, node: &CallNode, depth: usize) -> Port {
        let panel = self
            .panels
            .iter()
            .position(|file| file.path == node.path)
            .unwrap_or_else(|| {
                self.panels.push(Panel {
                    path: node.path.clone(),
                    depth,
                    nodes: vec![],
                    rows: vec![],
                });
                self.panels.len() - 1
            });
        let nodes = &mut self.panels[panel].nodes;
        let definition = node.clone();
        let port = Port {
            panel,
            node: nodes.len(),
            line: definition.line,
        };
        nodes.push(definition);
        port
    }

    pub(super) fn scope(&self, port: Port) -> std::ops::RangeInclusive<u32> {
        let node = self.node(port);
        self.scopes
            .get(&node.id)
            .cloned()
            .unwrap_or(node.line..=node.line)
    }

    pub(super) fn node(&self, port: Port) -> &CallNode {
        &self.panels[port.panel].nodes[port.node]
    }
}

impl Panel {
    fn load_rows(&mut self, index: &SymbolIndex, calls: impl Iterator<Item = u32>) {
        let mut rows = BTreeMap::new();
        for anchor in self.nodes.iter().map(|node| node.line).chain(calls) {
            for number in anchor.saturating_sub(3).max(1)..=anchor.saturating_add(9) {
                if let Some((text, spans)) = index.map_line(&self.path, number) {
                    rows.entry(number).or_insert_with(|| {
                        // Bound preview work even for generated, single-line files.
                        let text = &text[..text.floor_char_boundary(256)];
                        Row {
                            number,
                            text: text.to_owned(),
                            spans: spans.iter().take(128).copied().collect(),
                        }
                    });
                }
            }
        }
        for node in &self.nodes {
            rows.entry(node.line).or_insert_with(|| Row {
                number: node.line,
                text: node.name.clone(),
                spans: vec![],
            });
        }
        let mut last = None;
        for (number, row) in rows {
            if last.is_some_and(|n| n < number.saturating_sub(1)) {
                self.rows.push(Row {
                    number: 0,
                    text: "…".into(),
                    spans: vec![],
                });
            }
            self.rows.push(row);
            last = Some(number);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Scene;
    use crate::symbols::index_repo;
    use crate::test_support::TempDir;

    #[test]
    fn projected_caller_scope_includes_code_after_the_call_but_not_its_neighbor() {
        let root = TempDir::new("caller-scope");
        root.write(
            "src/lib.rs",
            "fn target() {}
fn caller() {
    target();
    let _ = 1;
}
fn neighbor() { target(); }",
        );
        let index = index_repo(&root);
        let path = index.production_call_path(&index.textual_call_path("target"));
        let graph = crate::graph::diagram(&path, &index);
        let full = Scene::build(&graph, &index, super::TestVisibility::ProductionOnly);
        let (scene, _) = full.visible(1, &std::collections::BTreeSet::new());
        let link = scene
            .links
            .iter()
            .find(|l| scene.node(l.from).name == "caller")
            .unwrap();
        assert_eq!(link.from.line, 3);
        assert_eq!(scene.scope(link.from), 2..=5);
    }

    #[test]
    fn the_entry_badge_follows_the_binary_not_every_outer_caller() {
        let root = TempDir::new("entry-map");
        root.write(
            "src/main.rs",
            "fn target() {}
fn main() { target(); }
fn callback() { target(); }",
        );
        let index = index_repo(&root);
        let path = index.production_call_path(&index.textual_call_path("target"));
        let graph = crate::graph::diagram(&path, &index);
        let full = Scene::build(&graph, &index, super::TestVisibility::ProductionOnly);
        let (scene, _) = full.visible(1, &std::collections::BTreeSet::new());
        assert_eq!(scene.links.len(), 2);
        let entries: Vec<_> = scene
            .links
            .iter()
            .map(|link| scene.node(link.from))
            .filter(|node| scene.entries.contains(&node.id))
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(entries, ["main"]);
    }

    #[test]
    fn deep_map_can_expand_one_file_and_trace_only_its_branch() {
        let root = TempDir::new("deep-map");
        root.write(
            "src/lib.rs",
            "mod a; mod b;
pub fn target() {}
",
        );
        root.write(
            "src/a.rs",
            "pub fn a1(){crate::target();}
pub fn a2(){a1();}
pub fn a3(){a2();}
pub fn a4(){a3();}
pub fn a5(){a4();}
pub fn a6(){a5();}
pub fn a7(){a6();}
",
        );
        root.write(
            "src/b.rs",
            "pub fn b1(){crate::target();}
pub fn b2(){b1();}
pub fn b3(){b2();}
#[test]
fn test_caller(){b2();}
",
        );
        let index = index_repo(&root);
        let path = index.production_call_path(&index.textual_call_path("target"));
        let graph = crate::graph::diagram(&path, &index);
        let full = Scene::build(&graph, &index, super::TestVisibility::ProductionOnly);
        let (two, hidden) = full.visible(2, &std::collections::BTreeSet::new());
        assert_eq!(two.links.len(), 4);
        let a = two
            .panels
            .iter()
            .position(|p| p.path == "src/a.rs")
            .unwrap();
        assert_eq!(hidden[a], 5, "a3 through a7 unfold together");
        assert_eq!(hidden.iter().sum::<usize>(), 6);
        let (branch, _) = full.visible(2, &["src/a.rs".to_owned()].into());
        assert!(
            branch
                .links
                .iter()
                .any(|l| branch.node(l.from).name == "a7")
        );
        assert!(
            !branch
                .links
                .iter()
                .any(|l| branch.node(l.from).name == "b3")
        );
        let deepest = full
            .links
            .iter()
            .find(|l| full.node(l.from).name == "a7")
            .unwrap();
        let routes = super::super::route::Routes::find(
            &full,
            super::super::route::Start::Function(deepest.from.panel, deepest.from.node),
        );
        let trace = routes.path(0);
        assert_eq!(
            trace
                .iter()
                .map(|&i| full.node(full.links[i].from).name.as_str())
                .collect::<Vec<_>>(),
            ["a7", "a6", "a5", "a4", "a3", "a2", "a1"]
        );
        assert!(!full.limited);
        assert!(
            trace
                .iter()
                .all(|&i| full.node(full.links[i].from).path == "src/a.rs")
        );
        assert!(!full.links.iter().any(|l| full.node(l.from).test));
        let tests = Scene::build(&graph, &index, super::TestVisibility::IncludeTests);
        assert!(
            tests
                .links
                .iter()
                .any(|l| tests.node(l.from).name == "test_caller")
        );
    }

    #[test]
    fn depth_warning_only_appears_when_a_caller_was_cut_off() {
        use std::fmt::Write as _;
        let root = TempDir::new("depth-limit");
        let mut source = String::from("fn step0() {}\n");
        for depth in 1..=20 {
            writeln!(source, "fn step{depth}() {{ step{}(); }}", depth - 1).unwrap();
        }
        source.push_str("#[test]\nfn outer() { step20(); }");
        root.write("src/lib.rs", &source);
        let index = index_repo(&root);
        let graph = crate::graph::diagram(&index.textual_call_path("step0"), &index);
        for visibility in [
            super::TestVisibility::ProductionOnly,
            super::TestVisibility::IncludeTests,
        ] {
            let full = Scene::build(&graph, &index, visibility);
            assert_eq!(full.links.len(), 20);
            assert_eq!(full.node(full.links[19].from).name, "step20");
            assert_eq!(
                full.limited,
                visibility == super::TestVisibility::IncludeTests
            );
            let (initial, hidden) = full.visible(6, &std::collections::BTreeSet::new());
            assert_eq!(initial.links.len(), 6);
            assert_eq!(hidden, [14]);
        }
    }

    #[test]
    fn folded_callers_keep_the_call_line_and_share_a_file_with_the_target() {
        let root = TempDir::new("file-map");
        root.write("src/lib.rs", "mod entry;\nfn target() {}\nfn middle() {\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n    target();\n}\n");
        root.write("src/entry.rs", "pub fn run() {\n    crate::middle();\n}\n");
        let index = index_repo(&root);
        let graph = crate::graph::diagram(&index.textual_call_path("target"), &index);
        let all = Scene::build(&graph, &index, super::TestVisibility::ProductionOnly);
        let (direct, _) = all.visible(1, &std::collections::BTreeSet::new());
        assert_eq!(direct.panels.len(), 1);
        assert_eq!(direct.links.len(), 1);
        let link = &direct.links[0];
        assert_eq!(link.from.panel, link.to.panel);
        assert_eq!(link.to.line, 2);
        assert_eq!(direct.node(link.from).name, "middle");
        let rows = &direct.panels[0].rows;
        assert!(rows.iter().any(|row| row.text == "…"));
        assert!(
            rows.iter()
                .any(|row| row.number == link.from.line && row.text == "    target();")
        );

        assert_eq!(all.panels.len(), 2);
        assert_eq!(all.links.len(), 2);
        let outer = &all.links[1];
        assert_eq!(all.node(outer.from).path, "src/entry.rs");
        assert_eq!(outer.from.line, 2);
        assert_eq!(all.node(outer.to).id, direct.node(link.from).id);
    }
}
