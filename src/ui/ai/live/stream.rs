//! Only publish stable Markdown blocks. Keep partial syntax on the request worker.
use crate::shell::markdown::Markdown;
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Default)]
pub(super) struct Delta {
    pub raw: String,
    pub ready: Option<Arc<Markdown>>,
}

#[derive(Default)]
pub(in crate::ui) struct Preview {
    text: String,
    published: usize,
    checked: usize,
}

impl Preview {
    pub(in crate::ui) fn push(
        &mut self,
        chunk: &str,
        cancel: &AtomicBool,
    ) -> Option<Arc<Markdown>> {
        self.text.push_str(chunk);
        // Bound repeated parsing on long or adversarial streams.
        if !chunk.contains('\n')
            || self.text.len() > 65536
            || (self.checked > 0 && self.text.len() < self.checked + self.checked / 16)
        {
            return None;
        }
        self.checked = self.text.len();
        let (_, answer) = super::super::split_thinking(&self.text);
        let ready = complete(answer);
        if ready.len() <= self.published {
            return None;
        }
        self.published = ready.len();
        Some(super::super::render(ready, cancel))
    }
}

fn complete(source: &str) -> &str {
    use pulldown_cmark::{Event, Options, Parser};
    let mut depth = 0usize;
    let mut end = 0;
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_GFM
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        // A blank line inside an unfinished fence or list is part of its
        // enclosing parser range. Never treat an artificial EOF as closure.
        if depth == 0
            && range.end < source.len()
            && source[range.end..]
                .trim_start_matches([' ', '\t', '\r'])
                .starts_with('\n')
        {
            end = range.end;
        }
    }
    &source[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::markdown::Block;

    #[test]
    fn table_and_fenced_code_never_appear_as_partial_rows_or_fences() {
        let cancel = AtomicBool::new(false);
        let mut p = Preview::default();
        let first = p.push("**Visible**\n\n| A | B |\n", &cancel).unwrap();
        assert_eq!(first.0.len(), 1);
        assert!(p.push("|---|---|\n| 1 |", &cancel).is_none());
        let table = p.push(" 2 |\n\n```rust\nfn f() {\n\n", &cancel).unwrap();
        assert!(matches!(&table.0[..], [Block::Line(_), Block::Table(_,rows)] if rows.len()==2));
        assert!(p.push("    x();\n\n", &cancel).is_none());
        let code = p.push("}\n```\n\nNext", &cancel).unwrap();
        assert_eq!(code.0.len(), 3);
    }
}
