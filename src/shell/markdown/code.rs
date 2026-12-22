//! Resolve fence labels to the same grammars as the source viewer.
use crate::highlight::{TokenSpan, highlight_indexed};
use std::sync::atomic::{AtomicBool, Ordering};

// Charge work across the whole document. Fall back to plain selectable code
// before dense or repeated snippets can flood the immediate-mode viewer.
pub(super) fn highlight_blocks(blocks: &mut [super::Block], cancel: &AtomicBool) {
    let mut bytes = 128 * 1024usize;
    let mut tokens = 4096usize;
    for block in blocks {
        if tokens == 0 || bytes == 0 || cancel.load(Ordering::Relaxed) {
            break;
        }
        if let super::Block::Line(cell) = block
            && cell.code_block
        {
            let source = &cell.spans[0].text;
            if source.len() <= bytes {
                bytes -= source.len();
                let spans = highlight(&cell.language, source, cancel);
                if spans.len() <= tokens {
                    tokens -= spans.len();
                    cell.highlight = spans;
                }
            }
        }
    }
}

fn highlight(label: &str, source: &str, cancel: &AtomicBool) -> Vec<TokenSpan> {
    if source.len() > 64 * 1024 || label.is_empty() || label.len() > 32 {
        return Vec::new();
    }
    let lower = label.to_ascii_lowercase();
    let extension = match lower.as_str() {
        "rust" => "rs",
        "javascript" => "js",
        "typescript" => "ts",
        "python" => "py",
        "golang" => "go",
        "c++" => "cpp",
        other => other,
    };
    let Some(colors) =
        highlight_indexed(&format!("snippet.{extension}"), source, None, &mut || {
            !cancel.load(Ordering::Relaxed)
        })
    else {
        return Vec::new();
    };
    // The viewer colors one line at a time. A single selectable label needs
    // byte offsets relative to the whole snippet (including CRLFs).
    let mut offset = 0;
    let mut tokens = Vec::new();
    for (line, spans) in source.split_inclusive('\n').zip(colors.lines) {
        tokens.extend(spans.into_iter().map(|mut span| {
            span.start += offset;
            span.end += offset;
            span
        }));
        offset += u32::try_from(line.len()).expect("bounded snippet");
    }
    tokens
}
