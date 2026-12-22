use super::super::tree;
use crate::analysis::{
    AnalysisOutcome, AnalyzerKind,
    providers::{Provider, SwiftBuildDescription, Workspace},
};
use crate::symbols::SymbolIndex;
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

#[test]
#[ignore = "requires an explicitly trusted Git revision"]
fn measure_pr() {
    let root = std::path::PathBuf::from(std::env::var_os("REVIEWABLE_BENCH_ROOT").unwrap());
    let oid = std::env::var("REVIEWABLE_BENCH_OID").unwrap();
    let cancel = AtomicBool::default();
    let start = Instant::now();
    let tree = tree::load(&oid, &root, &cancel).unwrap();
    let read = start.elapsed();
    let index = SymbolIndex::reviewed_tree(
        &tree.sources,
        &oid,
        crate::git::review::Retention::Persistent,
        &cancel,
    );
    let syntax = start.elapsed();
    let mut data = json!({
        "elapsed_s": syntax.as_secs_f64(),
        "skipped": index.files_skipped, "truncated": index.truncated,
        "read_s": read.as_secs_f64(), "syntax_s": syntax.saturating_sub(read).as_secs_f64(),
        "files": index.files_indexed, "symbols": index.symbols.len(),
        "queries": index.semantic_queries().len()
    });
    if std::env::var("REVIEWABLE_BENCH_TRUST_RUST").as_deref() == Ok("1") {
        let provider = Provider::available(&index, SwiftBuildDescription::Absent)
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(
            crate::git::commit_id(&root, "HEAD").as_deref(),
            Some(oid.as_str())
        );
        let mut query = None;
        let mut ticket = None;
        let (tx, rx) = std::sync::mpsc::channel();
        let (outcome, client) = provider.run_interactive(
            Workspace::PullRequest(&root, &oid),
            &cancel,
            |p| {
                if p.stage == crate::analysis::AnalysisStage::Querying && p.completed == 0 {
                    query = Some(start.elapsed());
                }
            },
            |client| {
                let path = "src/ui/hover_toolbar.rs";
                if let Some(line) = tree
                    .sources
                    .get(path)
                    .and_then(|s| s.lines().position(|l| l == "    let mut event = None;"))
                {
                    ticket = client.request_with_preview(
                        path,
                        u32::try_from(line).unwrap(),
                        12,
                        move || {
                            let _ = tx.send(start.elapsed());
                        },
                        || {},
                    );
                }
            },
        );
        let received = start.elapsed();
        let AnalysisOutcome::Ready(links) = outcome else {
            panic!("analysis failed")
        };
        data["load_s"] = json!(query.unwrap().saturating_sub(syntax).as_secs_f64());
        data["queries_s"] = json!(received.saturating_sub(query.unwrap()).as_secs_f64());
        data["links"] = json!(links.len());
        let mut enriched = index.clone();
        enriched.replace_semantic_cancellable(AnalyzerKind::Rust, links, &cancel);
        data["applied"] = json!(enriched.semantic_target_count());
        data["apply_s"] = json!(start.elapsed().saturating_sub(received).as_secs_f64());
        data["elapsed_s"] = json!(start.elapsed().as_secs_f64());
        if oid == "e3dd4b347d23674678bfa2daaba18f567cc778b3" {
            assert!(ticket.is_some(), "missing PR 190 hover probe");
        }
        if let Some(ticket) = ticket {
            assert!(
                ticket
                    .preview()
                    .is_some_and(|i| i.text.contains("Option<HoverToolbarEvent>")),
                "missing inferred toolbar type"
            );
            data["hover_s"] = json!(rx.try_recv().unwrap().as_secs_f64());
        }
        std::hint::black_box(&index);
        if let Some(client) = client {
            std::sync::Arc::try_unwrap(client)
                .expect("sole benchmark client")
                .finish_benchmark();
        }
    }
    println!("BENCH {data}");
}
