//! Compare commit indexes without executing either checkout or starting language servers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use petgraph::algo::kosaraju_scc;
use petgraph::graphmap::DiGraphMap;
use serde::Serialize;

use super::{IndexBatch, IndexOutcome, Symbol, SymbolIndex};
use crate::cli::ReportFormat;
use crate::git;

mod matching;
#[cfg(test)]
mod tests;

/// Compare two local revisions in the current repository, returning HTML or JSON.
///
/// # Errors
/// Returns an error if a revision cannot be resolved, indexed or serialized.
pub fn architecture_report(base: &str, head: &str, format: ReportFormat) -> Result<String, String> {
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let root = git::toplevel(&here).map_err(|e| e.to_string())?;
    let report = compare(&root, base, head)?;
    let data = serde_json::to_string(&report).map_err(|e| e.to_string())?;
    Ok(match format {
        ReportFormat::Json => data,
        ReportFormat::Html => html(&data),
    })
}

fn html(data: &str) -> String {
    // Repository names can contain HTML, including closing script tags.
    include_str!("report.html").replace("__REPORT__", &data.replace('<', "\\u003c"))
}

fn compare(root: &Path, base: &str, head: &str) -> Result<Report, String> {
    let cancel = AtomicBool::new(false);
    let mut batch = IndexBatch::new(root, &cancel);
    // Pin both refs before starting either potentially long index build.
    let resolve = |rev: &str| {
        git::commit_id(root, rev).ok_or_else(|| format!("Cannot resolve commit {rev:?}"))
    };
    let base = resolve(base)?;
    let head = resolve(head)?;
    let mut load = |oid: String| {
        let IndexOutcome::Ready(index) = batch.build(Some(&oid), |_| {})? else {
            return Err("Index cancelled".to_owned());
        };
        Ok(Snapshot::new(oid, &index))
    };
    let before = load(base)?;
    let after = load(head)?;
    batch.finish();
    Ok(diff(before, after))
}

#[derive(Clone, Serialize)]
struct Definition {
    path: String,
    line: u32,
    name: String,
    owner: Option<String>,
    visibility: Option<String>,
}

impl Definition {
    fn directory(&self) -> &str {
        self.path.rsplit_once('/').map_or(".", |(dir, _)| dir)
    }
}

fn visibility(s: &Symbol) -> Option<String> {
    if !Path::new(&s.path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
    {
        return None;
    }
    let sig = s.signature.trim_start();
    if let Some(rest) = sig.strip_prefix("pub") {
        if let Some(scope) = rest.trim_start().strip_prefix('(') {
            let (scope, _) = scope.split_once(')')?;
            return Some(format!("pub({scope})"));
        }
        return Some("pub".into());
    }
    sig.split_whitespace()
        .take_while(|word| !word.contains('('))
        .any(|word| word == "fn")
        .then(|| "private".into())
}

struct Function {
    def: Definition,
    body: String,
}

type Edge = (usize, usize);

struct Snapshot {
    stats: Stats,
    functions: Vec<Function>,
    links: BTreeSet<Edge>,
}

#[derive(Serialize)]
struct Stats {
    truncated: bool,
    files_skipped: usize,
    commit: String,
    functions: usize,
    links: usize,
    cross_directory: usize,
    cyclic_groups: Vec<Vec<String>>,
}

impl Snapshot {
    fn new(commit: String, index: &SymbolIndex) -> Self {
        let mut functions = vec![];
        let mut ids = BTreeMap::new();
        for (id, s) in index.symbols.iter().enumerate() {
            if !s.is_function() || index.name_byte_is_test(id) {
                continue;
            }
            ids.insert(id, functions.len());
            functions.push(Function {
                def: Definition {
                    path: s.path.clone(),
                    line: s.start_line,
                    name: s.name.clone(),
                    owner: s.enclosing.clone(),
                    visibility: visibility(s),
                },
                body: s.body.clone(),
            });
        }
        let mut links = BTreeSet::new();
        for (i, targets) in &index.call_graph.callees {
            if let Some(&a) = ids.get(i) {
                for j in targets {
                    if let Some(&b) = ids.get(j) {
                        links.insert((a, b));
                    }
                }
            }
        }
        let mut graph = DiGraphMap::<&str, ()>::new();
        let mut cross_directory = 0;
        for &(i, j) in &links {
            let a = functions[i].def.directory();
            let b = functions[j].def.directory();
            if a != b {
                graph.add_edge(a, b, ());
                cross_directory += 1;
            }
        }
        let mut cyclic_groups = vec![];
        for group in kosaraju_scc(&graph) {
            if group.len() > 1 {
                let mut paths: Vec<_> = group.into_iter().map(str::to_owned).collect();
                paths.sort();
                cyclic_groups.push(paths);
            }
        }
        cyclic_groups.sort();
        let stats = Stats {
            truncated: index.truncated,
            files_skipped: index.files_skipped,
            commit,
            functions: functions.len(),
            links: links.len(),
            cross_directory,
            cyclic_groups,
        };
        Self {
            stats,
            functions,
            links,
        }
    }
}

#[derive(Serialize)]
struct Change {
    before: Option<Definition>,
    after: Option<Definition>,
}

#[derive(Serialize)]
struct Report {
    before: Stats,
    after: Stats,
    // Indices into nodes are local to this report and stable across both frames.
    nodes: Vec<Change>,
    removed: Vec<Edge>,
    added: Vec<Edge>,
    retained: Vec<Edge>,
}

impl Change {
    fn changed(&self) -> bool {
        match (&self.before, &self.after) {
            (Some(a), Some(b)) => {
                a.path != b.path || a.visibility != b.visibility || a.name != b.name
            }
            _ => true,
        }
    }
}

fn diff(before: Snapshot, after: Snapshot) -> Report {
    let mut nodes: Vec<_> = before
        .functions
        .iter()
        .map(|f| Change {
            before: Some(f.def.clone()),
            after: None,
        })
        .collect();
    let matches = matching::pair(&before.functions, &after.functions);
    let mut map = Vec::new();
    for (f, old) in after.functions.into_iter().zip(matches) {
        let id = old.unwrap_or_else(|| {
            nodes.push(Change {
                before: None,
                after: None,
            });
            nodes.len() - 1
        });
        nodes[id].after = Some(f.def);
        map.push(id);
    }
    let new: BTreeSet<_> = after.links.iter().map(|&(a, b)| (map[a], map[b])).collect();
    let removed: Vec<_> = before.links.difference(&new).copied().collect();
    let added: Vec<_> = new.difference(&before.links).copied().collect();
    let mut keep: BTreeSet<_> = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.changed())
        .map(|(i, _)| i)
        .collect();
    let retained: Vec<_> = before
        .links
        .intersection(&new)
        .filter(|(a, b)| keep.contains(a) || keep.contains(b))
        .copied()
        .collect();
    for &(a, b) in added.iter().chain(&removed).chain(&retained) {
        keep.extend([a, b]);
    }
    let mut compact = vec![0; nodes.len()];
    for (id, &old) in keep.iter().enumerate() {
        compact[old] = id;
    }
    let remap = |links: Vec<Edge>| {
        links
            .into_iter()
            .map(|(a, b)| (compact[a], compact[b]))
            .collect()
    };
    Report {
        before: before.stats,
        after: after.stats,
        nodes: nodes
            .into_iter()
            .enumerate()
            .filter_map(|(i, n)| keep.contains(&i).then_some(n))
            .collect(),
        added: remap(added),
        removed: remap(removed),
        retained: remap(retained),
    }
}
