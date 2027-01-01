//! Offline, seeded navigation trace through the PR queue and egui. The dwell
//! deadline never waits for syntax, so skipped frames remain in the denominator.
use super::*;
use crate::test_support::{TempDir, git};
use crate::ui::pulls::{CommitSelection, NavKey, State};
use std::time::{Duration, Instant};

fn fixture() -> (TempDir, Changes) {
    let root = TempDir::with_files("navigation", &[]);
    git(&root, &["init"]);
    for i in 0..12 {
        let line = "pub fn work(a: usize) -> usize { let b = a + 1; b * 2 }\n";
        let text = line.repeat([100_000, 500_000, 990_000][i % 3] / line.len());
        root.write(&format!("f{i:02}.rs"), &format!("// {i}\n{text}"));
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    let base = git::commit_id(&root, "HEAD").unwrap();
    for i in 0..12 {
        let path = format!("f{i:02}.rs");
        let text = std::fs::read_to_string(root.join(&path)).unwrap();
        root.write(&path, &text.replacen("work", "edit", 1));
    }
    git(&root, &["commit", "-am", "head"]);
    let head = git::commit_id(&root, "HEAD").unwrap();
    let store = Store::open(&root, git::review::Retention::Session).unwrap();
    let files = git::review::changed_files(&root, &base, &head, &AtomicBool::default()).unwrap();
    (root, assemble(Arc::new(store), base, &head, files))
}

#[test]
#[ignore = "release mode navigation trace"]
fn rust_review_navigation() {
    let (_root, changes) = fixture();
    let ctx = egui::Context::default();
    let rev = &changes.revisions;
    for (name, sequence, dwell) in [
        (
            "rapid",
            (0..12).chain((1..11).rev()).collect::<Vec<_>>(),
            50,
        ),
        (
            "random",
            vec![
                3, 8, 5, 9, 0, 4, 11, 6, 2, 7, 1, 10, 4, 0, 9, 3, 11, 8, 1, 7,
            ],
            250,
        ),
        ("repeat", [0, 1, 2, 1].repeat(5), 250),
    ] {
        let mut state = State {
            one_time_access: true,
            commit: Some((
                CommitSelection::One {
                    oid: rev.after_oid.clone(),
                },
                changes.clone(),
            )),
            ..Default::default()
        };
        let mut ready = 0;
        let mut samples = [Vec::new(), Vec::new()];
        for &i in &sequence {
            let start = Instant::now();
            if name == "rapid" {
                state.step(if state.file.is_some_and(|j| j > i) {
                    NavKey::K
                } else {
                    NavKey::J
                });
            } else {
                state.select_file(i);
            }
            assert_eq!(state.file, Some(i));
            ready += usize::from(state.review_document().is_some());
            let mut seen = [false; 2];
            while start.elapsed() < Duration::from_millis(dwell) {
                state.poll_document(&ctx);
                if let Some(center) = state.review_document() {
                    let mut viewer = state.viewer.borrow_mut();
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1200., 800.),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            viewer.show(
                                ui,
                                center,
                                Some(0),
                                None,
                                (&rev.before_oid, &rev.after_oid),
                                &|_| None,
                            );
                        },
                    );
                    output.textures_delta.clear();
                    observe(
                        &mut samples,
                        &mut seen,
                        [true, viewer.visible_color()],
                        start.elapsed(),
                        Duration::from_millis(dwell),
                    );
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        for (label, mut times) in ["text", "color"].into_iter().zip(samples) {
            times.sort();
            let n = times.len();
            let percentile = |p: usize| times.get((n * p).div_ceil(100).saturating_sub(1));
            println!(
                "{name} {label} ready {ready}/{} frames {n} p50 {:?} p95 {:?} max {:?}",
                sequence.len(),
                percentile(50),
                percentile(95),
                times.last()
            );
        }
    }
}

fn observe(
    samples: &mut [Vec<Duration>; 2],
    seen: &mut [bool; 2],
    visible: [bool; 2],
    elapsed: Duration,
    deadline: Duration,
) {
    if elapsed > deadline {
        return;
    }
    for (k, visible) in visible.into_iter().enumerate() {
        if visible && !seen[k] {
            samples[k].push(elapsed);
            seen[k] = true;
        }
    }
}

#[test]
fn frames_finishing_after_navigation_do_not_count() {
    let mut times = [Vec::new(), Vec::new()];
    let mut seen = [false; 2];
    let dwell = Duration::from_millis(50);
    observe(
        &mut times,
        &mut seen,
        [true, false],
        Duration::from_millis(15),
        dwell,
    );
    observe(
        &mut times,
        &mut seen,
        [true, true],
        Duration::from_millis(62),
        dwell,
    );
    assert_eq!(times, [vec![Duration::from_millis(15)], vec![]]);
}
