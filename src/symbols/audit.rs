//! Test-only probe for `scripts/audit_languages.py`. Never infer trust from the corpus.
use super::{SymbolIndex, index_repo_cached, packed, sites_for_edge};
use crate::analysis::{
    AnalysisOutcome, AnalyzerKind,
    hover::Client,
    providers::{Provider, SwiftBuildDescription, Workspace},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::Duration,
};

#[derive(serde::Deserialize)]
struct Probe {
    path: String,
    line: u32,
    column: u32,
    name: String,
}

impl Probe {
    fn observe(&self, index: &SymbolIndex) -> Value {
        let path = &self.path;
        let file = &index.files[index.file_at[path]];
        let byte = packed::line_start(&file.model, self.line) + self.column;
        let text = index.line_text(path, self.line).expect("missing line");
        let (prefix, rest) = text.split_at(crate::idx(self.column));
        assert!(
            rest.starts_with(&self.name),
            "source drift at {path}:{}",
            self.line
        );
        let start = prefix.chars().count();
        let end = start + self.name.chars().count();
        let hit = index.resolve_at_byte(&self.name, path, self.line, self.column);
        let ambiguous = hit.as_ref().is_some_and(|hit| !hit.unique);
        let target = hit.filter(|hit| hit.unique).map(|hit| hit.best);
        let location = target.map(|sym| {
            let slot = index.symbol_index_by_address(&sym.address).unwrap();
            json!([sym.path, index.name_byte(slot)])
        });
        let reference = target.and_then(|sym| {
            index
                .references_for_address(&sym.address)?
                .sites
                .into_iter()
                .find(|site| {
                    site.path == *path
                        && site.line == self.line
                        && site.start == start
                        && site.end == end
                })
        });
        let edge = target.filter(|sym| sym.is_function()).and_then(|sym| {
            let caller = index.enclosing_function(path, self.line)?;
            let from = &caller.address;
            let to = &sym.address;
            sites_for_edge(index, from, to)
                .iter()
                .any(|site| {
                    site.line == self.line && site.start_col <= start && site.end_col >= end
                })
                .then(|| format!("{:?}", index.call_edge_kind(from, to)))
        });
        let marked = index
            .occurrence_marks(path, self.line, self.column, &self.name)
            .iter()
            .any(|mark| mark.line == self.line && mark.start == start && mark.end == end);
        let colored = index
            .highlights
            .get(path)
            .and_then(|h| h.lines.get(crate::idx(self.line - 1)))
            .is_some_and(|spans| {
                spans
                    .iter()
                    .any(|s| s.start <= self.column && s.end > self.column)
            });
        json!({
            "byte":byte, "character":start, "utf16":prefix.encode_utf16().count(),
            "target":location, "ambiguous":ambiguous,
            "access":reference.map(|site| site.access.label()), "edge":edge,
            "marked":marked, "colored":colored
        })
    }

    fn hover_status(&self, index: &SymbolIndex, client: Option<&Client>) -> &'static str {
        client.map_or("unsupported", |client| self.hover(index, client))
    }

    fn hover(&self, index: &SymbolIndex, client: &Client) -> &'static str {
        let text = index.line_text(&self.path, self.line).unwrap();
        let character =
            u32::try_from(text[..crate::idx(self.column)].encode_utf16().count()).unwrap();
        let (tx, rx) = mpsc::channel();
        let Some(ticket) = client.request(&self.path, self.line - 1, character, move || {
            let _ = tx.send(());
        }) else {
            return "busy";
        };
        match rx.recv_timeout(Duration::from_secs(65)) {
            Ok(()) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => return "timeout",
            Err(mpsc::RecvTimeoutError::Disconnected) => return "disconnected",
        }
        if ticket.info().is_some() {
            "available"
        } else {
            "empty"
        }
    }
}

fn analyze(root: &Path, index: &mut SymbolIndex, probes: &[Probe]) -> Value {
    let kind = AnalyzerKind::for_file(&probes[0].path).expect("unsupported language");
    assert!(
        probes
            .iter()
            .all(|p| AnalyzerKind::for_file(&p.path) == Some(kind))
    );
    let cancel = AtomicBool::default();
    let swift = if kind == AnalyzerKind::Swift
        && crate::sourcekit::checkout_build(root, &cancel) != crate::sourcekit::SwiftBuild::Absent
    {
        SwiftBuildDescription::Present
    } else {
        SwiftBuildDescription::Absent
    };
    let provider = Provider::available(index, swift)
        .into_iter()
        .find(|p| p.kind == kind)
        .expect("no eligible provider");
    let mut queries = None;
    let (result, client) = provider.run(Workspace::Checkout(root, None), &cancel, |p| {
        if let Some(total) = p.total {
            queries = Some(total);
        }
    });
    let AnalysisOutcome::Ready(links) = result else {
        panic!(
            "{} unavailable or incompatible with checkout",
            kind.server()
        );
    };
    let count = links.len();
    let selected: Vec<_> = probes
        .iter()
        .map(|probe| {
            let file = &index.files[index.file_at[&probe.path]];
            let byte = packed::line_start(&file.model, probe.line) + probe.column;
            links
                .iter()
                .find(|link| link.file == probe.path && link.start == byte)
                .map(|link| json!([link.target_file, link.target_line]))
        })
        .collect();
    index.replace_semantic(kind, links);
    let rows: Vec<_> = probes
        .iter()
        .zip(selected)
        .map(|(p, link)| {
            let mut row = p.observe(index);
            row["server_location"] = json!(link);
            row["hover"] = json!(p.hover_status(index, client.as_deref()));
            row
        })
        .collect();
    if let Some(client) = client {
        Arc::try_unwrap(client)
            .expect("sole client")
            .finish_benchmark();
    }
    json!({"server":kind.server(),"queries":queries,"links":count,"rows":rows})
}

#[test]
#[ignore = "run with scripts/audit_languages.py"]
fn measure() {
    let root = std::env::var_os("REVIEWABLE_AUDIT_ROOT").unwrap();
    let root = Path::new(&root).canonicalize().unwrap();
    let probes: Vec<Probe> = serde_json::from_reader(std::io::stdin().lock()).unwrap();
    assert!(!probes.is_empty());
    let mut index = index_repo_cached(&root, None);
    assert!(!index.truncated, "index truncated");
    let observe = |idx: &SymbolIndex| probes.iter().map(|p| p.observe(idx)).collect::<Vec<_>>();
    let rows = observe(&index);
    let temp = tempfile::tempdir().unwrap();
    let cache = reviewable_model::Cache::open(temp.path());
    for _ in 0..2 {
        let cached = index_repo_cached(&root, Some(&cache));
        assert!(cached.symbols == index.symbols, "cached symbols disagree");
        assert_eq!(observe(&cached), rows, "cached navigation differs");
    }
    let mut report = json!({
        "cache":reviewable_model::cache::FORMAT_VERSION,
        "symbols":index.symbols.len(),"indexed":index.files_indexed,"skipped":index.files_skipped,
        "paths":index.files.iter().map(|f|&f.path).collect::<Vec<_>>(),
        "syntax":{"rows":rows}
    });
    if let Some(allowed) = std::env::var_os("REVIEWABLE_AUDIT_TRUSTED_ROOT") {
        assert_eq!(Path::new(&allowed).canonicalize().unwrap(), root);
        report["lsp"] = analyze(&root, &mut index, &probes);
    }
    println!("AUDIT {report}");
}

#[test]
fn observes_utf16_and_inverse_edge_at_the_same_use() {
    let source = "def ping():\n    return 1\ndef caller():\n    print('🐝', ping())\n";
    let root = crate::test_support::TempDir::with_files("audit-unicode", &[("example.py", source)]);
    let index = index_repo_cached(&root, None);
    let row = Probe {
        path: "example.py".into(),
        line: 4,
        column: 18,
        name: "ping".into(),
    }
    .observe(&index);
    assert_eq!(row["target"], json!(["example.py", 4]));
    assert_eq!(row["character"], 15);
    assert_eq!(row["utf16"], 16);
    assert_eq!(row["access"], "call");
    assert_eq!(row["edge"], "Direct");
    assert_eq!(row["marked"], true);
}

#[test]
fn audit_hover_queue_reports_busy_and_disconnected_distinctly() {
    let root =
        crate::test_support::TempDir::with_files("audit-client", &[("example.py", "ping()\n")]);
    let index = index_repo_cached(&root, None);
    let probe = Probe {
        path: "example.py".into(),
        line: 1,
        column: 0,
        name: "ping".into(),
    };
    assert_eq!(probe.hover_status(&index, None), "unsupported");
    let (client, reply) = crate::analysis::hover::fixture();
    let _first = client.request(&probe.path, 0, 0, || {}).unwrap();
    let _second = client.request(&probe.path, 0, 0, || {}).unwrap();
    let busy = probe.hover(&index, &client);
    drop(reply);
    let disconnected = probe.hover(&index, &client);
    assert_eq!((busy, disconnected), ("busy", "disconnected"));
}

#[derive(serde::Deserialize)]
struct Expected {
    #[serde(flatten)]
    probe: Probe,
    byte: u32,
    target: (String, u32),
    caller: Option<u32>,
    kind: String,
}

#[test]
#[ignore = "requires an independent reference inventory and frozen source archive"]
fn rust_coverage() {
    use std::collections::{BTreeMap, HashSet};
    let root = std::path::PathBuf::from(std::env::var_os("REVIEWABLE_AUDIT_ROOT").unwrap());
    let oracle = std::env::var_os("REVIEWABLE_ORACLE").unwrap();
    let start = std::time::Instant::now();
    let mut index = index_repo_cached(&root, None);
    assert!(!index.truncated);
    let mut local = HashSet::new();
    let trusted = std::env::var_os("REVIEWABLE_AUDIT_TRUSTED_ROOT");
    let attempted = trusted.is_some();
    if let Some(path) = trusted {
        assert_eq!(
            root.canonicalize().unwrap(),
            Path::new(&path).canonicalize().unwrap()
        );
        let provider = Provider::available(&index, SwiftBuildDescription::Absent)
            .into_iter()
            .find(|p| p.kind == AnalyzerKind::Rust)
            .unwrap();
        let cancel = AtomicBool::default();
        let (result, client) = provider.run(Workspace::Checkout(&root, None), &cancel, |_| {});
        let AnalysisOutcome::Ready(links) = result else {
            panic!("analysis failed")
        };
        local.extend(links.iter().map(|l| (l.file.clone(), l.start)));
        index.replace_semantic(AnalyzerKind::Rust, links);
        println!("published {:?}", start.elapsed());
        if let Some(client) = client {
            Arc::try_unwrap(client).unwrap().finish_benchmark();
        }
    }
    let queries: HashSet<_> = index
        .semantic_queries()
        .iter()
        .map(|q| (q.file.clone(), q.start))
        .collect();
    println!(
        "files={} skipped={} selected={} local={} applied={} elapsed={:?}",
        index.files_indexed,
        index.files_skipped,
        queries.len(),
        local.len(),
        index.semantic_target_count(),
        start.elapsed()
    );
    let mut edges = BTreeMap::<_, Vec<_>>::new();
    for (&(from, to), spans) in &index.call_graph.edge_spans {
        for &(a, b) in spans {
            edges
                .entry((index.symbols[from].path.as_str(), index.name_byte(from)))
                .or_default()
                .push((a, b, to));
        }
    }
    let functions: BTreeMap<_, _> = index
        .symbols
        .iter()
        .enumerate()
        .filter(|(_, s)| s.is_function())
        .map(|(i, s)| ((s.path.as_str(), index.name_byte(i)), i))
        .collect();
    let mut counts = BTreeMap::new();
    let mut references = BTreeMap::new();
    for line in std::fs::read_to_string(oracle).unwrap().lines() {
        let e: Expected = serde_json::from_str(line).unwrap();
        let p = e.probe;
        assert_ne!(e.caller, Some(e.byte), "declaration in inventory");
        let file = &index.files[index.file_at[&p.path]];
        assert_eq!(packed::line_start(&file.model, p.line) + p.column, e.byte);
        assert!(
            index.files[index.file_at[&e.target.0]].source[crate::idx(e.target.1)..]
                .starts_with(&p.name)
        );
        let Some(&target) = functions.get(&(e.target.0.as_str(), e.target.1)) else {
            *counts
                .entry("excluded unindexed".to_owned())
                .or_insert(0usize) += 1;
            continue;
        };
        let text = index.line_text(&p.path, p.line).unwrap();
        let (prefix, rest) = text.split_at(crate::idx(p.column));
        assert!(rest.starts_with(&p.name));
        let expected = &index.symbols[target].address;
        let hit = index.resolve_at_byte(&p.name, &p.path, p.line, p.column);
        let status = match hit {
            Some(h) if !h.unique => "ambiguous",
            Some(h) if &h.best.address == expected => "correct",
            Some(_) => "different",
            None => "missing",
        };
        *counts
            .entry(format!("definition {status}"))
            .or_insert(0usize) += 1;
        let refs = references
            .entry(target)
            .or_insert_with(|| index.references_for_address(expected).unwrap());
        let col = prefix.chars().count();
        let member = refs.sites.iter().any(|s| {
            s.path == p.path
                && s.line == p.line
                && s.start == col
                && s.end == col + p.name.chars().count()
        });
        *counts.entry(format!("reference {member}")).or_default() += 1;
        let Some(caller) = e.caller else { continue };
        let key = (p.path.as_str(), caller);
        if e.kind == "other" || !functions.contains_key(&key) {
            continue;
        }
        let targets: Vec<_> = edges
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|&&(a, b, _)| a <= e.byte && e.byte < b)
            .map(|t| t.2)
            .collect();
        let edge = if targets.iter().any(|&t| t != target) {
            "different"
        } else if targets.is_empty() {
            "missing"
        } else {
            "correct"
        };
        let pos = (p.path, e.byte);
        let reason = if !attempted {
            "not_attempted"
        } else if !queries.contains(&pos) {
            "not_selected"
        } else if local.contains(&pos) {
            "local"
        } else {
            "no_link"
        };
        *counts
            .entry(format!("edge {edge} {} {reason}", e.kind))
            .or_default() += 1;
    }
    assert!(!references.is_empty(), "no comparable function uses");
    println!("COVERAGE {}", json!(counts));
}
