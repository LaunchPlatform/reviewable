//! Reflow a shaped, left-aligned paragraph without shaping or tessellating it again.
//! Rebuild when text, styles, font metrics or pixels per point change. Only the width
//! may vary between queries. The original galley can be dropped after preparation.

use egui::{emath::GuiRounding as _, epaint::Fonts, text::LayoutJob};
use std::sync::Arc;

#[derive(Debug)]
struct Bounds {
    left: f32,
    advance: f32,
}

// One bit per possible break in each of three priority classes. A normal
// sentence has many space candidates, so only the last word or two of bits
// are typically touched, regardless of the number of glyphs on the line.
const BLOCK: usize = 64;
type Candidates = [u64; 3];

#[derive(Debug)]
pub(super) struct Paragraph {
    bounds: Box<[Bounds]>,
    candidates: Box<[Candidates]>,
    intrinsic: f32,
    scale: f32,
    row_height: f32,
    ordered: bool,
}

impl Paragraph {
    pub(super) fn prepare(fonts: &mut Fonts, scale: f32, mut job: LayoutJob) -> Option<Self> {
        let height = job.sections.first()?.format.line_height?;
        if job.text.contains('\n')
            || job.wrap.break_anywhere
            || job.wrap.max_rows != usize::MAX
            || job.justify
            || job.halign != egui::Align::LEFT
            || !job.round_output_to_gui
            || job.first_row_min_height != 0.
            || job
                .sections
                .iter()
                .any(|s| s.leading_space != 0. || s.format.line_height != Some(height))
        {
            return None;
        }
        // Retain the exact advance used by epaint's single-row shortcut.
        job.wrap.max_width = f32::INFINITY;
        job.round_output_to_gui = false;
        let unwrapped = fonts.layout_uncached(scale, Arc::new(job));
        let [row] = unwrapped.rows.as_slice() else {
            return None;
        };
        let glyphs = &row.glyphs;
        // A positive first offset enables epaint's indentation-only first row.
        if glyphs.first()?.pos.x > 0. {
            return None;
        }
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
                advance: glyph.advance_width,
            });
            let next = glyphs.get(i + 1).map(|g| g.chr);
            if let Some(rank) = priority(glyph.chr, next) {
                candidates[i / BLOCK][rank] |= 1 << (i % BLOCK);
            }
        }
        Some(Self {
            bounds: bounds.into_boxed_slice(),
            candidates: candidates.into_boxed_slice(),
            intrinsic: unwrapped.intrinsic_size().x,
            scale,
            row_height: row.size.y,
            ordered,
        })
    }

    /// Return occupied size and the widest whole-point cache key preserving all
    /// break decisions. Increasing width cannot make a fitting glyph overflow.
    /// Stop before *any* previous overflow would fit, including the initial
    /// whole-paragraph check. This also works for unordered advances.
    pub(super) fn reflow(&self, width: f32) -> (egui::Vec2, f32) {
        // GalleyCache rounds input widths. LayoutJob::effective_wrap_width
        // then tolerates another half point for rounded output.
        let limit = width.round() + 0.5;
        // epaint clamps small overshoots, but lets a wide glyph expand
        // the parent. This can change the wrap width of every later block.
        let size = |occupied: f32, height: f32| {
            let mut x = occupied.round_ui();
            if occupied <= width.round() + 1. {
                x = x.min(width.round());
            }
            egui::vec2(x, height.round_ui())
        };
        let n = self.bounds.len();
        if self.intrinsic <= limit {
            return (size(self.intrinsic, self.row_height), f32::INFINITY);
        }

        let mut occupied = 0.0_f32;
        let mut threshold = self.intrinsic;
        let mut y = 0.;
        let mut origin = 0.0;
        let mut start = 0;
        let mut probe = 1; // An oversized first glyph occupies a line by itself.
        while probe < n {
            let rest = &self.bounds[probe..];
            let fit = if self.ordered {
                rest.partition_point(|g| g.left + g.advance - origin <= limit)
            } else {
                // Negative spacing and combining marks can invalidate binary search.
                rest.iter()
                    .position(|g| g.left + g.advance - origin > limit)
                    .unwrap_or(rest.len())
            };
            let overflow = probe + fit;
            if overflow == n {
                break;
            }
            threshold =
                threshold.min(self.bounds[overflow].left + self.bounds[overflow].advance - origin);
            start = self.choose(start, overflow);
            // Match epaint's order of operations. Only the final row is
            // measured before translating its glyphs to the row origin.
            let end = &self.bounds[start - 1];
            occupied = occupied.max(end.left - origin + end.advance);
            y = (y + self.row_height).round_to_pixels(self.scale);
            origin = self.bounds[start].left;
            // egui attempts at most one break per glyph. Characters after the
            // chosen break remain eligible, but overflow is never retested.
            probe = overflow + 1;
        }
        let end = &self.bounds[n - 1];
        occupied = occupied.max(end.left + end.advance - origin);
        // epaint rounds the next row origin to physical pixels but takes
        // the final extent from the bottom of the last row in GUI points.
        (
            size(occupied, y + self.row_height),
            (threshold - 0.5).ceil() - 1.,
        )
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
                    fallback = base + BLOCK
                        - usize::try_from(matches.leading_zeros())
                            .expect("a u64 has at most 64 leading zeros");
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
// Copyright (c) 2018-2021 Emil Ernerfeldt <emil.ernerfeldt@gmail.com>
//
// Permission is hereby granted, free of charge, to any
// person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the
// Software without restriction, including without
// limitation the rights to use, copy, modify, merge,
// publish, distribute, sublicense, and/or sell copies of
// the Software, and to permit persons to whom the Software
// is furnished to do so, subject to the following
// conditions:
//
// The above copyright notice and this permission notice
// shall be included in all copies or substantial portions
// of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
// ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
// TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
// PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
// SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
// CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
// IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.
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
    use egui::text::TextFormat;

    // Losing a break near a mask boundary, or rounding each row in GUI points,
    // shifts all the following blocks when the user resizes a scrolled preview.
    #[test]
    fn resized_extent_matches_native_labels_across_font_scales() {
        let mut fonts = Fonts::new(
            egui::epaint::TextOptions::default(),
            egui::FontDefinitions::default(),
        );
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for text in [
                format!(
                    "a b-{}./{} {}",
                    "x".repeat(61),
                    "w".repeat(67),
                    "k".repeat(130)
                ),
                "漢字。かな、x次の文字を確認。 A\u{a0}B\tC 👩‍💻 e\u{301} ".to_owned(),
                "some-URL/with?a=b&k=4, plus trailing spaces     ".to_owned(),
            ] {
                let mut job = LayoutJob::default();
                let mut format = TextFormat {
                    font_id: egui::FontId::proportional(14.),
                    line_height: Some(14. * 1.45),
                    ..Default::default()
                };
                job.append(&text, 0., format.clone());
                format.italics = true;
                job.append("second span", 0., format);
                let paragraph = Paragraph::prepare(&mut fonts, scale, job.clone()).unwrap();
                let mut view = fonts.with_pixels_per_point(scale);
                for width in [0., 1., 13., 49.49, 49.5, 99., 431., 730., 2500.] {
                    job.wrap.max_width = width;
                    let expected = view.layout_job(job.clone());
                    let (extent, key) = paragraph.reflow(width);
                    assert!(key >= width.round());
                    job.wrap.max_width = key;
                    let reused = view.layout_job(job.clone());
                    assert!(
                        expected
                            .rows
                            .iter()
                            .map(|row| row.glyphs.len())
                            .eq(reused.rows.iter().map(|row| row.glyphs.len()))
                    );
                    assert_eq!(extent, expected.size(), "{width} at {scale}x, {text}");
                }
            }
        }
    }
}
