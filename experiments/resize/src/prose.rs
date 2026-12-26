//! Reflow a shaped, left-aligned paragraph without shaping or tessellating it again.
//! Rebuild when text, styles, font metrics or pixels per point change. Only the width
//! may vary between queries. The original galley can be dropped after preparation.

use egui::Galley;

#[derive(Debug)]
struct Bounds {
    left: f32,
    right: f32,
}

// One bit per possible break in each of three priority classes. A normal
// sentence has many space candidates, so only the last word or two of bits
// are typically touched, regardless of the number of glyphs on the line.
const BLOCK: usize = 64;
type Candidates = [u64; 3];

#[derive(Debug)]
pub(super) struct Prepared {
    bounds: Box<[Bounds]>,
    candidates: Box<[Candidates]>,
    intrinsic: f32,
    rounding_margin: f32,
    ordered: bool,
}

impl Prepared {
    /// Preparing with output rounding off retains the exact paragraph advance
    /// for the single-row fast path, even when targeting rounded layout jobs.
    pub(super) fn new(unwrapped: &Galley, target: &egui::text::LayoutJob) -> Self {
        let job = &unwrapped.job;
        assert!(!unwrapped.elided && unwrapped.rows.len() == 1);
        assert!(!job.justify && job.halign == egui::Align::LEFT && !job.wrap.break_anywhere);
        let glyphs = &unwrapped.rows[0].glyphs;
        let mut bounds = Vec::with_capacity(glyphs.len());
        let mut candidates = vec![[0; 3]; glyphs.len().div_ceil(BLOCK)];
        let mut ordered = true;
        let mut prev = f32::NEG_INFINITY;
        for (i, glyph) in glyphs.iter().enumerate() {
            let right = glyph.max_x();
            ordered &= prev <= right;
            prev = right;
            bounds.push(Bounds {
                left: glyph.pos.x,
                right,
            });
            let next = glyphs.get(i + 1).map(|g| g.chr);
            if let Some(rank) = priority(glyph.chr, next) {
                candidates[i / BLOCK][rank] |= 1 << (i % BLOCK);
            }
        }
        Self {
            bounds: bounds.into_boxed_slice(),
            candidates: candidates.into_boxed_slice(),
            intrinsic: unwrapped.intrinsic_size().x,
            rounding_margin: if target.round_output_to_gui { 0.5 } else { 0.0 },
            ordered,
        }
    }

    /// Owned bytes including metadata, excluding allocator overhead and query scratch.
    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + size_of_val(&*self.bounds) + size_of_val(&*self.candidates)
    }

    /// Exclusive character offsets including trailing whitespace, as in egui rows.
    pub(super) fn breaks(&self, width: f32, ends: &mut Vec<usize>) {
        ends.clear();
        // GalleyCache rounds input widths independently of output rounding.
        let limit = width.round() + self.rounding_margin;
        let n = self.bounds.len();
        if n == 0 || self.intrinsic <= limit {
            ends.push(n);
            return;
        }

        let mut origin = 0.0;
        let mut start = 0;
        let mut probe = 1; // An oversized first glyph occupies a line by itself.
        while probe < n {
            let rest = &self.bounds[probe..];
            let fit = if self.ordered {
                rest.partition_point(|g| g.right - origin <= limit)
            } else {
                // Negative spacing and combining marks can invalidate binary search.
                rest.iter()
                    .position(|g| g.right - origin > limit)
                    .unwrap_or(rest.len())
            };
            let overflow = probe + fit;
            if overflow == n {
                break;
            }
            start = self.choose(start, overflow);
            ends.push(start);
            origin = self.bounds[start].left;
            // egui attempts at most one break per glyph. Characters after the
            // chosen break remain eligible, but overflow is never retested.
            probe = overflow + 1;
        }
        ends.push(n);
    }

    fn choose(&self, start: usize, overflow: usize) -> usize {
        let last = overflow - 1;
        let mut fallback = overflow;
        let mut best = 3;
        let mut mask = u64::MAX >> (BLOCK - 1 - last % BLOCK);
        for block in (start / BLOCK..=last / BLOCK).rev() {
            let base = block * BLOCK;
            if start > base {
                mask &= u64::MAX << (start - base);
            }
            for (rank, bits) in self.candidates[block][..best].iter().enumerate() {
                let matches = bits & mask;
                if matches != 0 {
                    fallback = base + BLOCK - usize::try_from(matches.leading_zeros()).unwrap();
                    if rank == 0 {
                        return fallback;
                    }
                    best = rank;
                    break;
                }
            }
            mask = u64::MAX;
        }
        fallback
    }
}

// Match epaint 0.37's word boundaries, including its restricted CJK ranges
// and line-start exclusions (epaint/src/text/unicode.rs, MIT/Apache-2.0).
fn cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}' | '\u{2B740}'..='\u{2B81F}')
}

fn priority(c: char, next: Option<char>) -> Option<usize> {
    const FORBIDDEN: &str = r#")]｝〕〉》」』】〙〗〟'"｠»ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻‐゠–〜?!‼⁇⁈⁉・、:;,。.！％），．：；？］”’…"#;
    if (c.is_whitespace() && c != '\u{a0}')
        || (cjk(c) && !next.is_some_and(|n| FORBIDDEN.contains(n)))
    {
        Some(0)
    } else if c == '-' {
        Some(1)
    } else if c.is_ascii_punctuation() {
        Some(2)
    } else if next.is_some_and(cjk) {
        Some(0)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, Context, FontId, text::LayoutJob};

    #[test]
    fn break_offsets_match_egui_even_across_mask_boundaries() {
        // A stale dash or missed space in a preceding block changes every
        // downstream offset, even when the total number of rows stays equal.
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.ctx().fonts_mut(|fonts| {
                let mut ends = Vec::new();
                for text in [
                    String::new(),
                    format!(
                        "a b-{}./{} {}",
                        "x".repeat(61),
                        "w".repeat(67),
                        "k".repeat(130)
                    ),
                    "漢字。かな、x次の文字を確認。 A\u{a0}B\tC 👩‍💻 e\u{301} ".to_owned(),
                    "some-URL/with?a=b&k=4, plus trailing spaces     ".to_owned(),
                ] {
                    let mut job = LayoutJob::simple(
                        text,
                        FontId::proportional(14.),
                        Color32::WHITE,
                        f32::INFINITY,
                    );
                    job.round_output_to_gui = false;
                    let galley = fonts.layout_job(job.clone());
                    for rounded in [false, true] {
                        job.round_output_to_gui = rounded;
                        let prepared = Prepared::new(&galley, &job);
                        for width in [0.0, 1., 13., 49.49, 49.5, 99., 431., 730., 2500.] {
                            job.wrap.max_width = width;
                            let expected = fonts.layout_job(job.clone());
                            prepared.breaks(width, &mut ends);
                            let mut offset = 0;
                            let actual: Vec<_> = expected
                                .rows
                                .iter()
                                .map(|r| {
                                    offset += r.glyphs.len();
                                    offset
                                })
                                .collect();
                            assert_eq!(ends, actual, "{width} {rounded} {:?}", job.text);
                        }
                    }
                }
            });
        })
        .drop_without_applying_deltas();
    }
}
