//! Synthetic review prose. Keep the pitch fixed to isolate line breaking from
//! measuring headings, embedded widgets and variable-height Markdown sections.
use egui::{Align, Color32, FontId, TextFormat, text::LayoutJob};

fn body() -> TextFormat {
    TextFormat {
        font_id: FontId::proportional(14.0),
        color: Color32::from_gray(215),
        line_height: Some(20.0),
        valign: Align::Center,
        ..Default::default()
    }
}

fn inline_code() -> TextFormat {
    TextFormat {
        font_id: FontId::monospace(14.0),
        background: Color32::from_rgb(35, 40, 47),
        ..body()
    }
}

fn plain(text: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, body());
    job
}

/// Unique text per paragraph prevents egui's galley cache from treating a
/// large review as a handful of repeated labels.
pub fn jobs(count: usize) -> Vec<LayoutJob> {
    (0..count)
        .map(|i| {
            let n = i + 1;
            match i % 5 {
                0 => plain(&format!("Why does the check on line {n} run twice?")),
                1 => plain(&format!(
                    "In commit {n:08x} the worker checks the generation before queuing the result. \
                     A second check when draining the channel prevents a late reply from replacing \
                     the current view if you switch files while the worker is running."
                )),
                2 => {
                    let mut job = plain("Could we move ");
                    job.append(&format!("refresh_{n}()"), 0.0, inline_code());
                    job.append(" outside the loop? It rebuilds the index for ", 0.0, body());
                    job.append(
                        "every file",
                        0.0,
                        TextFormat {
                            italics: true,
                            ..body()
                        },
                    );
                    job.append(" in the range.", 0.0, body());
                    job
                }
                3 => {
                    let mut job = plain("The test ");
                    job.append(
                        &format!("ui::pulls::markdown::tests::resize_case_{n}"),
                        0.0,
                        inline_code(),
                    );
                    job.append(
                        " covers the first render. Try scrolling to the last table row, narrowing \
                         the pane and then copying the final paragraph. The selection should stay \
                         on the same text after the line breaks change.",
                        0.0,
                        body(),
                    );
                    job
                }
                _ => plain(&format!(
                    "I checked the Windows and Linux builds for PR #{n}. Both passed, \
                     including the offline tests for renamed files."
                )),
            }
        })
        .collect()
}

/// Separate from timing inputs so that rare line-break rules and missing
/// fallback fonts don't dominate the measurement.
#[cfg(test)]
pub fn edge_cases() -> Vec<LayoutJob> {
    let mut cases: Vec<_> = [
        " ",
        "X",
        " leading   and trailing whitespace    ",
        "tabs\tat\tword\tboundaries",
        "foo\u{a0}bar baz\u{2009}quux",
        "one-long-branch-name/with.dots_and/slashes?check=1&label=review",
        "AVATAR office affinity ff fi ffi To Wo",
        "café cafe\u{301} über déjà vu Straße",
        "混合textと日本語、「句読点」を確認。English中文不会换行？",
        "مرحبًا بكم في تجربة مراجعة الشفرة",
        "👩🏽‍💻 proposed 🧪 tests for 🇯🇵 and 🇨🇦",
    ]
    .into_iter()
    .map(plain)
    .collect();
    cases.push(plain(&"W".repeat(512)));
    let mut mixed = plain("src/");
    mixed.append("ui/text_view", 0.0, inline_code());
    mixed.append("/wrap.rs", 0.0, body());
    cases.push(mixed);
    cases
}
