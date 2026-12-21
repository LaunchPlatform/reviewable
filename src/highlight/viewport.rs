//! One mailbox per document side. The UI only publishes the latest one-based
//! visible rows. The owning syntax worker services it between capture batches.
use super::{Highlighted, collect_captures, highlight_queries, paint_lines};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use tree_sitter::Tree;
type Latest = Arc<Mutex<Option<Arc<Highlighted>>>>;

pub(crate) struct Viewport {
    rows: Arc<AtomicU64>,
    latest: Latest,
}
pub(crate) struct Publisher {
    rows: Arc<AtomicU64>,
    latest: Latest,
    last: Option<(u32, u32)>,
    attempt: u64,
    ctx: egui::Context,
}

impl Viewport {
    pub(crate) fn pair(ctx: egui::Context) -> (Self, Publisher) {
        let rows = Arc::new(AtomicU64::new(0));
        let latest = Latest::default();
        (
            Self {
                rows: Arc::clone(&rows),
                latest: Arc::clone(&latest),
            },
            Publisher {
                rows,
                latest,
                last: None,
                attempt: 0,
                ctx,
            },
        )
    }
    pub(crate) fn request(&self, first: u32, last: u32) {
        self.rows
            .store(u64::from(first) << 32 | u64::from(last), Ordering::Relaxed);
    }
    pub(crate) fn poll(&self) -> Option<Arc<Highlighted>> {
        self.latest.try_lock().ok()?.take()
    }
}

impl Publisher {
    pub(super) fn update(
        &mut self,
        lang: &dyn reviewable_model::Language,
        source: &str,
        tree: &Tree,
    ) {
        let rows = self.rows.load(Ordering::Relaxed);
        let first = u32::try_from(rows >> 32).unwrap_or_default();
        let last = u32::try_from(rows & u64::from(u32::MAX)).unwrap_or_default();
        if self.attempt == rows
            || first == 0
            || last < first
            || self.last.is_some_and(|(a, b)| a <= first && b >= last)
        {
            return;
        }
        let a = first.saturating_sub(32).max(1);
        let b = last.saturating_add(32);
        let _timer = crate::timing::Stage::worker("viewport-query");
        self.attempt = rows;
        if let Some(colors) = window(lang, source, tree, a, b) {
            self.last = Some((a, b));
            *self
                .latest
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(colors));
            self.ctx.request_repaint();
        }
    }
}

fn window(
    lang: &dyn reviewable_model::Language,
    source: &str,
    tree: &Tree,
    first: u32,
    last: u32,
) -> Option<Highlighted> {
    let start = crate::idx(first.checked_sub(1)?);
    let end = crate::idx(last);
    let mut starts = std::iter::once(0).chain(source.match_indices('\n').map(|(i, _)| i + 1));
    let lo = starts.nth(start)?;
    let hi = starts
        .nth(end.checked_sub(start + 1)?)
        .unwrap_or(source.len());
    if lo >= hi || hi - lo > 128 * 1024 {
        return None;
    }
    let mut raw = Vec::new();
    let mut order = 0;
    for query in highlight_queries(lang).iter() {
        collect_captures(
            query,
            tree.root_node(),
            source,
            &super::Region::Visible(lo..hi),
            &mut raw,
            &mut order,
            &mut || true,
        )?;
    }
    let mut colors = paint_lines(&source[lo..hi], &mut raw, lo);
    colors.source_lines = Some((first..).take(colors.lines.len()).collect());
    Some(colors)
}

#[test]
fn windows_equal_whole_rust_even_inside_multiline_constructs() {
    let source = format!(
        r###"/* outer
/* nested */ café
*/
#[cfg_attr(
    test, allow(dead_code)
)]
fn work<'a,T:Copy>(x:&'a T) -> &'a T {{
    let s = r##"hello
        🦀 /* not a comment */
    "##;
    println!(
        "{{}}",s
    );
{}
    x
}}"###,
        "    let _ = Some(42);\n".repeat(1000)
    );
    let lang = reviewable_model::for_highlight(std::path::Path::new("x.rs")).unwrap();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&lang.grammar()).unwrap();
    let tree = parser.parse(&source, None).unwrap();
    let full = super::highlight_tree(lang, &source, &tree).unwrap();
    for first in (1..=16).chain([500, 1000]) {
        let partial = window(lang, &source, &tree, first, first + 2).unwrap();
        let offset = crate::idx(first - 1);
        assert_eq!(partial.lines, full.lines[offset..offset + 3]);
    }
}

#[test]
fn scrolling_replaces_pending_window_and_dropping_view_isolates_next_file() {
    let source = "fn test() {}\n".repeat(500);
    let lang = reviewable_model::for_highlight(std::path::Path::new("x.rs")).unwrap();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&lang.grammar()).unwrap();
    let tree = parser.parse(&source, None).unwrap();
    let (view, mut worker) = Viewport::pair(egui::Context::default());
    view.request(1, 20);
    worker.update(lang, &source, &tree);
    view.request(400, 420);
    worker.update(lang, &source, &tree);
    let latest = view.poll().unwrap();
    assert_eq!(
        latest.source_lines.as_ref().unwrap(),
        &(368..=452).collect::<Vec<_>>()
    );
    view.request(120, 150);
    drop(view);
    let (next, _) = Viewport::pair(egui::Context::default());
    worker.update(lang, &source, &tree);
    assert!(next.poll().is_none());
}

#[cfg(test)]
impl Viewport {
    pub(crate) fn requested(&self) -> (u32, u32) {
        let rows = self.rows.load(Ordering::Relaxed);
        (
            u32::try_from(rows >> 32).unwrap(),
            u32::try_from(rows & u64::from(u32::MAX)).unwrap(),
        )
    }
}

#[test]
fn oversize_window_does_not_hide_later_smaller_request() {
    let source = format!("//{}\n{}", "x".repeat(132_000), "fn f() {}\n".repeat(100));
    let lang = reviewable_model::for_highlight(std::path::Path::new("x.rs")).unwrap();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&lang.grammar()).unwrap();
    let tree = parser.parse(&source, None).unwrap();
    let (view, mut worker) = Viewport::pair(egui::Context::default());
    view.request(1, 35);
    worker.update(lang, &source, &tree);
    assert!(view.poll().is_none());
    view.request(34, 67);
    worker.update(lang, &source, &tree);
    assert!(view.poll().is_some());
}
