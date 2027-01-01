//! Reproduce #89 through comparison, indexing, Context and the settled jump.

use std::time::Duration;
use std::time::Instant;

use crate::symbols::NameRole;
use crate::test_support::TempDir;
use crate::test_support::git;
use crate::ui::Cmd;
use crate::ui::DiffMode;
use crate::ui::ReviewApp;
use crate::ui::SourceDocument;
use crate::ui::inspection::InspectionSource;

const JOBS: &str = "src/ui/app/jobs.rs";
const SESSION: &str = "src/ui/app/session.rs";

fn commit_sources(dir: &TempDir, marker: &str, [job, first, second]: [usize; 3]) {
    // Keep the reported one-based lines. Non-ASCII text before the token
    // distinguishes a character selection from a byte offset.
    let mut jobs = vec![""; job];
    jobs[job - 1] = "fn start_open_repo(café: crate::ui::OpenKind) {}";
    dir.write(JOBS, &jobs.join("\r\n"));
    let mut session = vec![""; second];
    session[first - 1] = "fn load_repo_bundle_with_progress(café: crate::ui::OpenKind) {";
    // The checkout's first use at 611 points at this return in the review.
    let body = if first == 584 { 610 } else { first };
    session[body] = "    return LoadRepoOutcome::Cancelled;";
    session[body + 1] = "}";
    session[second - 1] = "fn load_repo_bundle(café: crate::ui::OpenKind) {}";
    dir.write(SESSION, &session.join("\r\n"));
    dir.write(
        "src/ui/mod.rs",
        &format!("pub enum OpenKind {{ Reconcile }}\nfn {marker}() {{}}\nmod app;\n"),
    );
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", marker]);
}

fn divergent_checkout() -> TempDir {
    let dir = TempDir::with_files(
        "open-kind",
        &[
            ("src/lib.rs", "pub mod ui;\n"),
            ("src/ui/app/mod.rs", "mod jobs;\nmod session;\n"),
        ],
    );
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["config", "core.autocrlf", "false"]);
    commit_sources(&dir, "base_only", [4, 6, 12]);
    git(&dir, &["switch", "-c", "review"]);
    commit_sources(&dir, "review_only", [595, 584, 686]);
    // Advance the base branch so its tip differs from the displayed merge base.
    git(&dir, &["switch", "main"]);
    commit_sources(&dir, "tip_only", [7, 8, 18]);
    git(&dir, &["switch", "-c", "checkout", "main"]);
    commit_sources(&dir, "checkout_only", [825, 611, 716]);
    dir.write("src/lib.rs", "pub mod ui;\nfn dirty_only() {}\n");
    dir
}

fn drain_workers(app: &mut ReviewApp, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.view_wait.is_some() || app.index_wait.is_some() {
        assert!(Instant::now() < deadline, "view or index worker timed out");
        app.poll_background(ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_sources(app: &mut ReviewApp, ctx: &egui::Context) {
    drain_workers(app, ctx);
    assert!(app.error.is_none(), "{:?}", app.error);
}

fn check_pane(
    app: &mut ReviewApp,
    ctx: &egui::Context,
    pane: InspectionSource,
    [job, first, second]: [u32; 3],
) {
    let (side, present, absent) = match pane {
        InspectionSource::After | InspectionSource::File => (1, "review_only", "base_only"),
        InspectionSource::Before => (0, "base_only", "review_only"),
    };
    let index = app.session.as_ref().unwrap().index_for(pane).unwrap();
    let has = |name: &str| index.symbols.iter().any(|symbol| symbol.name == name);
    assert!(has(present), "missing {present} in {pane:?}");
    assert!(
        !has(absent) && !has("tip_only") && !has("checkout_only") && !has("dirty_only"),
        "unrelated symbols in {pane:?}"
    );
    app.apply(Cmd::References {
        name: "OpenKind".to_owned(),
        file: "src/ui/mod.rs".to_owned(),
        line: Some(1),
        column: Some(9),
        role: NameRole::Value,
        inspection_source: Some(pane),
    });
    let session = app.session.as_ref().unwrap();
    let oid = match pane {
        InspectionSource::After | InspectionSource::File => session.index_oid(),
        InspectionSource::Before => session.before_oid(),
    }
    .unwrap();
    let panes = &session.inspections;
    let refs = match pane {
        InspectionSource::After | InspectionSource::File => &panes.current_refs,
        InspectionSource::Before => &panes.before_refs,
    }
    .as_ref()
    .expect("OpenKind reference list");
    assert!(
        refs.address
            .starts_with(&format!("reviewable://commit/{oid}/src/ui/mod.rs#")),
        "unexpected definition address {}",
        refs.address
    );
    let locations: Vec<_> = refs
        .sites
        .iter()
        .map(|s| (s.path.as_str(), s.line))
        .collect();
    assert_eq!(
        locations,
        [(JOBS, job), (SESSION, first), (SESSION, second)]
    );
    let sites = refs.sites.clone();
    for site in sites {
        app.apply(Cmd::OpenReference {
            path: site.path.clone(),
            line: site.line,
            name: "OpenKind".to_owned(),
            start: site.start,
            end: site.end,
            pane,
        });
        wait_for_sources(app, ctx);
        // Exercise the caret placement at the end of the animation too.
        let start = ctx.input(|input| input.time);
        for time in [start + 0.1, start + 0.6] {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                app.prepare_frame_jump(ui.ctx());
            });
            output.textures_delta.clear();
        }
        let session = app.session.as_ref().unwrap();
        let SourceDocument::Diff { path, parsed, .. } = &session.center else {
            panic!("reference left the diff");
        };
        assert_eq!(path, &site.path);
        assert_eq!(session.highlight_line, Some(site.line));
        let selection = app.code.selection.expect("selected reference");
        assert_eq!(selection.display_pane.index(), side);
        let row = &parsed.rows[selection.anchor.row];
        let line = if side == 0 { row.left_no } else { row.right_no };
        assert_eq!(line, Some(site.line));
        assert_eq!(
            crate::ui::text_view::selected_text(session, app.diff_mode, selection),
            "OpenKind"
        );
    }
}

#[test]
fn open_kind_references_use_displayed_commits_on_both_sides() {
    let dir = divergent_checkout();
    let ctx = egui::Context::default();
    let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
    app.diff_mode = DiffMode::Split;
    wait_for_sources(&mut app, &ctx);
    app.apply(Cmd::SelectBranch("main".to_owned()));
    app.apply(Cmd::SelectBranch("review".to_owned()));
    wait_for_sources(&mut app, &ctx);
    app.open_diff("src/ui/mod.rs", None, "", crate::git::FULL_FILE_CONTEXT);
    wait_for_sources(&mut app, &ctx);
    check_pane(&mut app, &ctx, InspectionSource::After, [595, 584, 686]);
    check_pane(&mut app, &ctx, InspectionSource::Before, [4, 6, 12]);
}

#[test]
fn stale_worktree_reference_preserves_the_editor_and_history() {
    let definition = "pub enum OpenKind { Reconcile }\n";
    let first_use = "fn load(kind: crate::OpenKind) {}\n";
    let dir = TempDir::with_files(
        "stale-reference",
        &[("lib.rs", definition), ("load.rs", first_use)],
    );
    let mut app = ReviewApp::new(None);
    app.session = Some(crate::ui::fixtures::file_session(
        dir.to_path_buf(),
        crate::symbols::index_repo(&dir),
        "lib.rs",
        definition,
    ));
    app.sync_tab();
    app.apply(Cmd::References {
        name: "OpenKind".to_owned(),
        file: "lib.rs".to_owned(),
        line: Some(1),
        column: Some(9),
        role: NameRole::Value,
        inspection_source: None,
    });
    let refs = app
        .session
        .as_ref()
        .unwrap()
        .inspections
        .current_refs
        .as_ref()
        .unwrap();
    let site = &refs.sites[0];
    // A matching line and token alone cannot establish source identity.
    dir.write("load.rs", &format!("{first_use}fn edited() {{}}\n"));
    let history = app.tabs.earlier().len();
    app.apply(Cmd::OpenReference {
        path: site.path.clone(),
        line: site.line,
        name: refs.name.clone(),
        start: site.start,
        end: site.end,
        pane: InspectionSource::After,
    });
    drain_workers(&mut app, &egui::Context::default());
    assert!(
        app.error
            .as_deref()
            .is_some_and(|err| err.contains("changed since indexing")),
        "unexpected error: {:?}",
        app.error
    );
    assert_eq!(app.capture().path, "lib.rs");
    assert_eq!(app.tabs.active().view.path, "lib.rs");
    assert_eq!(app.tabs.earlier().len(), history);
}

#[test]
fn reopening_a_worktree_file_reindexes_even_if_the_use_line_is_identical() {
    let ctx = egui::Context::default();
    let original = "fn run() { helper(); }\r\nfn helper() {}\r\n";
    let dir = TempDir::with_files("worktree-reindex", &[("lib.rs", original)]);
    let mut app = ReviewApp::new(None);
    app.session = Some(crate::ui::fixtures::file_session(
        dir.to_path_buf(),
        crate::symbols::index_repo(&dir),
        "lib.rs",
        original,
    ));
    let generation = app.index_generation;
    app.show_file("lib.rs", None, "");
    wait_for_sources(&mut app, &ctx);
    assert_eq!(app.index_generation, generation);

    let edited = "fn run() { helper(); }\r\n// changed\r\nfn helper() {}\r\n";
    dir.write("lib.rs", edited);
    app.show_file("lib.rs", None, "");
    wait_for_sources(&mut app, &ctx);
    assert!(app.index_generation > generation);
    let session = app.session.as_mut().unwrap();
    let current = session.index_for(InspectionSource::After).unwrap();
    assert_eq!(current.line_text("lib.rs", 3), Some("fn helper() {}"));

    // A worker that saw a later edit cannot supply this displayed document.
    dir.write("lib.rs", original);
    let incompatible = crate::symbols::index_repo(&dir);
    assert!(session.worktree_changed(&incompatible));
    session.index = std::sync::Arc::new(incompatible);
    assert!(session.index_for(InspectionSource::After).is_none());
}

#[test]
fn moving_a_branch_rejects_the_saved_diff_tab_and_preserves_the_active_view() {
    let dir = divergent_checkout();
    let ctx = egui::Context::default();
    let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
    wait_for_sources(&mut app, &ctx);
    app.apply(Cmd::SelectBranch("review".to_owned()));
    wait_for_sources(&mut app, &ctx);
    app.open_diff("src/ui/mod.rs", None, "", crate::git::FULL_FILE_CONTEXT);
    wait_for_sources(&mut app, &ctx);
    let saved = app.tabs.active_index();
    app.code.selection = Some(crate::ui::CodeSelection {
        anchor: crate::ui::TextLoc { row: 0, col: 0 },
        head: crate::ui::TextLoc { row: 0, col: 3 },
        display_pane: crate::ui::CodePane::Single,
        dragging: false,
    });
    app.apply(Cmd::Change {
        path: JOBS.to_owned(),
        new_tab: true,
    });
    wait_for_sources(&mut app, &ctx);
    app.apply(Cmd::SelectBranch("checkout".to_owned()));
    wait_for_sources(&mut app, &ctx);
    app.sync_tab();
    let current = app.tabs.active_index();
    let active = app.capture();
    let selection = app.code.selection;
    assert_ne!(current, saved);
    assert!(app.tabs.tabs()[saved].view.reference.is_none());
    assert!(app.selections[saved].is_some());

    git(&dir, &["branch", "-f", "review", "checkout"]);
    app.select_tab(saved);
    drain_workers(&mut app, &ctx);
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("saved comparison changed")),
        "{:?}",
        app.error
    );
    assert_eq!(app.tabs.active_index(), current);
    assert_eq!(app.capture(), active);
    assert_eq!(app.code.selection, selection);
}

#[test]
fn module_segments_jump_to_the_start_of_the_file_in_the_clicked_revision() {
    let dir = divergent_checkout();
    let ctx = egui::Context::default();
    let mut app = ReviewApp::open_sync_for_test(dir.display().to_string());
    app.diff_mode = DiffMode::Split;
    app.apply(Cmd::SelectBranch("review".to_owned()));
    wait_for_sources(&mut app, &ctx);
    for (pane, side, line) in [
        (InspectionSource::After, 1, 595),
        (InspectionSource::Before, 0, 4),
    ] {
        for (name, path) in [("crate", "src/lib.rs"), ("ui", "src/ui/mod.rs")] {
            app.open_diff(JOBS, None, "", crate::git::FULL_FILE_CONTEXT);
            wait_for_sources(&mut app, &ctx);
            let session = app.session.as_ref().unwrap();
            let index = session.index_for(pane).unwrap();
            let source = index.line_text(JOBS, line).unwrap();
            let column = u32::try_from(source.find(name).unwrap()).unwrap();
            let oid = match pane {
                InspectionSource::After | InspectionSource::File => session.index_oid(),
                InspectionSource::Before => session.before_oid(),
            };
            let address = reviewable_model::line_address(oid, path, 1);
            app.apply(Cmd::Goto {
                name: name.to_owned(),
                file: JOBS.to_owned(),
                line: Some(line),
                column: Some(column),
                from_diff: true,
                new_tab: false,
                role: NameRole::Value,
                inspection_source: Some(pane),
            });
            wait_for_sources(&mut app, &ctx);
            let view = app.capture();
            assert_eq!(view.path, path);
            assert_eq!(
                view.highlight_source,
                Some(crate::ui::CodePane::split_source(side))
            );
            assert_eq!(view.line, 1);
            assert_eq!(app.tabs.active().view.address, address);
            let target = view.reference.unwrap();
            assert_eq!(target.span, (0, 0));
            assert_eq!(target.token, "");
        }
    }
}
