//! Run only through scripts/benchmark-index.py, with a private cache.
use std::io::Write as _;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::analysis::providers::{Provider, SwiftBuildDescription, Workspace};
use crate::analysis::{AnalysisOutcome, AnalysisStage, AnalyzerKind};
use serde_json::json;

#[test]
#[ignore = "requires an explicit benchmark checkout and cache"]
fn measure_open() {
    let root = std::path::PathBuf::from(std::env::var_os("REVIEWABLE_BENCH_ROOT").unwrap());
    let cache = reviewable_model::Cache::open(std::env::var_os("REVIEWABLE_BENCH_CACHE").unwrap());
    let cancel = AtomicBool::new(false);
    let opened = Instant::now();
    // Source archives can be benchmarked without the Git session phase.
    let bundle = root
        .join(".git")
        .exists()
        .then(|| super::session::load_repo_bundle(&root, crate::ui::OpenKind::AnyPath).unwrap());
    let open_time = bundle.as_ref().map(|_| opened.elapsed().as_secs_f64());
    let start = Instant::now();
    let mut files_done = None;
    let mut tree_done = None;
    let crate::symbols::IndexOutcome::Ready(index) =
        crate::symbols::index_repo_cached_with_progress(&root, Some(&cache), &cancel, |progress| {
            match progress.stage {
                crate::symbols::IndexStage::BuildingTree => files_done = Some(start.elapsed()),
                crate::symbols::IndexStage::ResolvingModules => tree_done = Some(start.elapsed()),
                _ => {}
            }
        })
    else {
        panic!("index cancelled")
    };
    let syntax = start.elapsed();
    let mut data = json!({
        "open_s": open_time,
        "files": index.files_indexed, "symbols": index.symbols.len(), "queries": index.semantic_queries().len(),
        "truncated": index.truncated, "skipped": index.files_skipped,
        "files_s": files_done.unwrap().as_secs_f64(),
        "tree_and_projection_s": tree_done.unwrap().saturating_sub(files_done.unwrap()).as_secs_f64(),
        "resolution_s": syntax.saturating_sub(tree_done.unwrap()).as_secs_f64(),
        "syntax_s": syntax.as_secs_f64()
    });
    assert!(index.files_indexed > 0, "no indexable files");
    let mut hover = None;
    if std::env::var("REVIEWABLE_BENCH_TRUST_RUST").as_deref() == Ok("1") {
        let provider = Provider::available(&index, SwiftBuildDescription::Absent)
            .into_iter()
            .find(|p| p.kind == AnalyzerKind::Rust)
            .expect("no Rust sources");
        let mut querying = None;
        let mut previews = Vec::new();
        let mut displayed = None;
        let (outcome, client) = provider.run_interactive(
            Workspace::Checkout(&root, None),
            &cancel,
            |p| {
                if p.stage == AnalysisStage::Querying && p.completed == 0 {
                    querying = Some(start.elapsed());
                }
            },
            |client| {
                if let Ok(file) = std::env::var("REVIEWABLE_BENCH_VISIBLE") {
                    client.focus.update(&file, "");
                }
            },
            Some(crate::analysis::schedule::Sweep {
                publish: &mut |links| {
                    let mut preview = index.clone();
                    preview.replace_semantic_cancellable(AnalyzerKind::Rust, links, &cancel);
                    let count = preview.semantic_target_count();
                    previews
                        .push(json!({"applied":count,"elapsed_s":start.elapsed().as_secs_f64()}));
                    displayed = Some(preview);
                    Ok(())
                },
            }),
        );
        data["previews"] = json!(previews);
        let links = match outcome {
            AnalysisOutcome::Ready(links) => links,
            other => panic!("analysis did not complete: {other:?}"),
        };
        hover = client;
        let received = start.elapsed();
        data["links"] = json!(links.len());
        data["load_s"] = json!(querying.unwrap().saturating_sub(syntax).as_secs_f64());
        data["queries_s"] = json!(received.saturating_sub(querying.unwrap()).as_secs_f64());
        // The window retains its syntax snapshot for trust revocation.
        if !links.is_empty() {
            let mut enriched = index.clone();
            enriched.replace_semantic_cancellable(AnalyzerKind::Rust, links, &cancel);
            data["applied"] = json!(enriched.semantic_target_count());
            std::hint::black_box((&index, &displayed));
        }
        data["apply_s"] = json!(start.elapsed().saturating_sub(received).as_secs_f64());
    }
    data["elapsed_s"] = json!(opened.elapsed().as_secs_f64());
    if let Some(client) = hover {
        std::sync::Arc::try_unwrap(client)
            .expect("sole benchmark client")
            .finish_benchmark();
    }
    writeln!(std::io::stdout().lock(), "BENCH {data}").unwrap();
}
