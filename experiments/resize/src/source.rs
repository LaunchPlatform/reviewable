//! Source height experiment. For a fixed column count, any two lines with the
//! same sequence of cell widths wrap identically, regardless of their text.

use std::collections::HashMap;
use std::hint::black_box;
use std::time::{Duration, Instant};

// Snapshot of src/ui/text_view/wrap.rs at c765641. Keep the app's cell
// policy, including four-cell tabs, rather than using terminal tab stops.
fn cells_of(ch: char) -> u32 {
    match ch {
        '\t' => 4,
        ch if wide_cell(ch) => 2,
        _ => 1,
    }
}

/// East Asian wide scalars and the emoji block the fallback face draws at two cells.
fn wide_cell(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{115F}'
            | '\u{2329}'..='\u{232A}'
            | '\u{2E80}'..='\u{A4CF}'
            | '\u{AC00}'..='\u{D7A3}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE10}'..='\u{FE19}'
            | '\u{FE30}'..='\u{FE6F}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{FFE0}'..='\u{FFE6}'
            | '\u{1F300}'..='\u{1F64F}'
            | '\u{1F900}'..='\u{1F9FF}'
            | '\u{20000}'..='\u{3FFFD}'
    )
}

fn master(text: &str, columns: u32) -> u32 {
    if columns == 0 || text.is_empty() {
        return 1;
    }
    let mut col = 0u32;
    let mut rows = 1u32;
    for ch in text.chars() {
        let cells = cells_of(ch).clamp(1, columns);
        if col > 0 && col + cells > columns {
            rows = rows.saturating_add(1);
            col = 0;
        }
        col = col.saturating_add(cells);
    }
    rows.max(1)
}

// PR #295 fast path, with the same scalar fallback.
fn ascii_fast(text: &str, columns: u32) -> u32 {
    if columns == 0 || text.is_empty() {
        return 1;
    }
    if text.is_ascii() && !text.as_bytes().contains(&b'\t') {
        return u32::try_from(text.len().div_ceil(columns as usize)).unwrap_or(u32::MAX);
    }
    master(text, columns)
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct Run {
    width: u32,
    count: u32,
}

fn encode(text: &str, runs: &mut Vec<Run>) {
    runs.clear();
    if text.is_ascii() && !text.as_bytes().contains(&b'\t') {
        if !text.is_empty() {
            runs.push(Run {
                width: 1,
                count: text.len().try_into().expect("line exceeds 4 GiB"),
            });
        }
        return;
    }
    for width in text.chars().map(cells_of) {
        if let Some(last) = runs.last_mut()
            && last.width == width
            && last.count < u32::MAX
        {
            last.count += 1;
        } else {
            runs.push(Run { width, count: 1 });
        }
    }
}

fn packed(runs: &[Run], columns: u32) -> u32 {
    if columns == 0 {
        return 1;
    }
    let mut rows = 1u32;
    let mut free = columns;
    for run in runs {
        let width = run.width.min(columns);
        let fit = free / width;
        if run.count <= fit {
            free -= run.count * width;
        } else {
            // Fill the partial row, then skip homogeneous full rows. Keep
            // the final cell out of the division so an exact fill stays put.
            let remaining = run.count - fit - 1;
            let per_row = columns / width;
            rows = rows.saturating_add(1 + remaining / per_row);
            free = columns - (1 + remaining % per_row) * width;
        }
    }
    rows
}

struct Pane {
    ids: Vec<u32>,
    shapes: Vec<Box<[Run]>>,
    counts: Vec<u32>,
}

impl Pane {
    fn prepare(lines: &[String]) -> Self {
        let mut map = HashMap::<Box<[Run]>, u32>::new();
        let mut runs = Vec::new();
        let mut ids = Vec::with_capacity(lines.len());
        for line in lines {
            encode(line, &mut runs);
            let id = map.get(runs.as_slice()).copied().unwrap_or_else(|| {
                let id = map.len().try_into().expect("too many distinct lines");
                map.insert(runs.as_slice().into(), id);
                id
            });
            ids.push(id);
        }
        let mut shapes = vec![Box::default(); map.len()];
        for (shape, id) in map {
            shapes[id as usize] = shape;
        }
        Self {
            ids,
            counts: vec![0; shapes.len()],
            shapes,
        }
    }

    fn retained_bytes(&self) -> usize {
        self.ids.capacity() * size_of::<u32>()
            + self.counts.capacity() * size_of::<u32>()
            + self.shapes.capacity() * size_of::<Box<[Run]>>()
            + self
                .shapes
                .iter()
                .map(|runs| size_of_val(&**runs))
                .sum::<usize>()
    }

    fn reflow(&mut self, columns: u32) -> impl Iterator<Item = u32> + '_ {
        for (shape, count) in self.shapes.iter().zip(&mut self.counts) {
            *count = packed(shape, columns);
        }
        self.ids.iter().map(|&id| self.counts[id as usize])
    }
}

// Same strip heights as WrapPlan::row_height at an 18-point pitch. In
// split mode only body rows are benchmarked, with independently sized panes.
fn heights(
    left: impl Iterator<Item = u32>,
    right: Option<impl Iterator<Item = u32>>,
    out: &mut [f32],
) {
    fn height(rows: u32) -> f32 {
        if rows > 1 {
            rows as f32 * 18. + 2.
        } else {
            18.
        }
    }
    if let Some(right) = right {
        for (dst, (a, b)) in out.iter_mut().zip(left.zip(right)) {
            *dst = height(a.max(b));
        }
    } else {
        for (dst, rows) in out.iter_mut().zip(left) {
            *dst = height(rows);
        }
    }
}

fn bench(label: &str, left: &[String], right: Option<&[String]>) {
    assert!(right.is_none_or(|r| left.len() == r.len()));
    let start = Instant::now();
    let mut a = Pane::prepare(left);
    let mut b = right.map(Pane::prepare);
    let prep = start.elapsed();
    let panes = std::iter::once(&a).chain(b.as_ref());
    let bytes = panes.clone().map(Pane::retained_bytes).sum::<usize>();
    let shapes = panes.map(|pane| pane.shapes.len()).sum::<usize>();
    println!(
        "source {label}, {} rows, {shapes} shapes, prep {prep:?}, retained {bytes} B",
        left.len()
    );
    let mut output = [(); 3].map(|()| vec![0f32; left.len()]);
    let mut times = [(); 3].map(|()| Vec::new());
    // Rotate order. Check every output element outside the timed regions.
    for i in 0..=60 {
        let l = black_box(24 + i as u32);
        let r = black_box(112 - i as u32);
        for pass in 0..3 {
            let variant = (pass + i) % 3;
            let dst = &mut output[variant];
            let start = Instant::now();
            match variant {
                0 => heights(
                    left.iter().map(|s| master(s, l)),
                    right.map(|v| v.iter().map(|s| master(s, r))),
                    dst,
                ),
                1 => heights(
                    left.iter().map(|s| ascii_fast(s, l)),
                    right.map(|v| v.iter().map(|s| ascii_fast(s, r))),
                    dst,
                ),
                _ => heights(a.reflow(l), b.as_mut().map(|p| p.reflow(r)), dst),
            }
            black_box(dst);
            let elapsed = start.elapsed();
            if i > 0 {
                times[variant].push(elapsed);
            }
        }
        for (index, ((actual, fast), prepared)) in
            output[0].iter().zip(&output[1]).zip(&output[2]).enumerate()
        {
            assert_eq!(
                (*actual, *actual),
                (*fast, *prepared),
                "{label} at {l}, {r} row {index}"
            );
        }
    }
    for (name, mut samples) in ["master", "#295", "prepared"].into_iter().zip(times) {
        samples.sort_unstable();
        let micros = |t: Duration| t.as_secs_f64() * 1e6;
        println!(
            "  {name} median {:.2} us, p95 {:.2} us",
            micros(samples[29]).midpoint(micros(samples[30])),
            micros(samples[56])
        );
    }
}

pub fn run() {
    // Actual app sources repeated to a fixed size, with per-line variation
    // in the tabbed fixture and one shape per line in the stress test.
    let code = include_str!("../../../src/ui/viewer.rs");
    let ascii: Vec<_> = code
        .lines()
        .filter(|s| s.is_ascii() && !s.contains('\t'))
        .cycle()
        .take(100_000)
        .map(String::from)
        .collect();
    let mixed: Vec<_> = ascii
        .iter()
        .enumerate()
        .map(|(i, s)| format!("\t{s}\t// 変更 {i} 🦀"))
        .collect();
    bench("ASCII", &ascii, None);
    bench("mixed", &mixed, None);
    bench("split", &ascii, Some(&mixed));
    let unique: Vec<_> = (0..32768)
        .map(|i| {
            format!(
                "{}\t{}界{}",
                "a".repeat(i % 32),
                "b".repeat((i / 32) % 32),
                "c".repeat(i / 1024)
            )
        })
        .collect();
    bench("unique", &unique, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_fills_and_straddling_tabs_preserve_empty_cells() {
        let mut runs = Vec::new();
        for (text, width, expected) in [
            ("", 8, 1),
            ("abcd", 4, 1),
            ("ab\tcd", 4, 3),
            ("xxx界界", 3, 3),
            ("x界\t", 1, 3),
            ("a\tb", 0, 1),
        ] {
            encode(text, &mut runs);
            assert_eq!(packed(&runs, width), expected, "{text:?}");
        }
    }

    // A run that starts in a partially filled row may spill, fill an
    // integral number of subsequent rows and leave no room for the next run.
    #[test]
    fn all_short_cell_sequences_match_the_scalar_packer() {
        let mut runs = Vec::new();
        for mut bits in 0..3usize.pow(7) {
            let text: String = (0..7)
                .map(|_| {
                    let ch = ['x', '界', '\t'][bits % 3];
                    bits /= 3;
                    ch
                })
                .collect();
            encode(&text, &mut runs);
            for cols in 1..=28 {
                assert_eq!(
                    packed(&runs, cols),
                    master(&text, cols),
                    "{text:?} at {cols}"
                );
            }
        }
    }

    #[test]
    fn equal_cell_totals_do_not_imply_equal_wraps() {
        let lines = ["ab\tcd", "abcd\t", "xy\tzw"].map(String::from);
        let mut pane = Pane::prepare(&lines);
        assert_eq!(pane.reflow(4).collect::<Vec<_>>(), [3, 2, 3]);
        assert_eq!(pane.reflow(8).collect::<Vec<_>>(), [1, 1, 1]);
    }
}
