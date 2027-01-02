//! Parsed GitHub text shared by pull requests and review comments.
mod code;
pub(crate) mod diagrams;
mod flowchart;
mod inline;
mod mermaid;
pub(crate) mod sequence;
pub(crate) use diagrams::Budget as DiagramBudget;
pub(crate) use mermaid::{Diagram, Drawing, LABEL_SIZE};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Markdown(pub(crate) Vec<Block>);

#[derive(Debug, PartialEq)]
pub(crate) enum Block {
    Line(Cell),
    Diagram(Box<Diagram>),
    Table(Vec<Alignment>, Vec<Vec<Cell>>),
    Plain(String),
    Rule,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Quote {
    pub(crate) alert: Option<pulldown_cmark::BlockQuoteKind>,
    pub(crate) continued: bool,
}

#[derive(Default, Debug, PartialEq, Clone)]
pub(crate) struct Cell {
    pub(crate) code_block: bool,
    pub(crate) spans: Vec<Span>,
    // Passive source metadata for comparison, independent of clickable links.
    pub(crate) destinations: Vec<Destination>,
    pub(crate) language: String,
    pub(crate) highlight: Vec<crate::highlight::TokenSpan>,
    pub(crate) indent: u8,
    pub(crate) quote: Option<Quote>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Destination {
    pub(crate) label: std::ops::Range<usize>,
    pub(crate) url: Arc<str>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Link {
    Web(Arc<str>),
    Changed(Arc<UrlChange>),
    Citation(Arc<crate::exploration::LineLink>),
}

/// Prepared on the comparison worker. The two sides are passive tooltip text.
#[derive(Debug, PartialEq)]
pub(crate) struct UrlChange {
    pub(crate) before: Arc<str>,
    pub(crate) after: Arc<str>,
    pub(crate) removed: Vec<std::ops::Range<usize>>,
    pub(crate) added: Vec<std::ops::Range<usize>>,
}

impl UrlChange {
    pub(crate) fn web_target(&self) -> Option<&str> {
        inline::web_url(&self.after)
    }
}

#[derive(Debug, PartialEq, Clone)]
pub(crate) struct Span {
    pub(crate) text: String,
    pub(crate) style: Style,
    pub(crate) link: Option<Link>,
    pub(crate) revision: Option<crate::diff::LineKind>,
    pub(crate) edits: Option<Box<Edits>>,
}

#[derive(Debug, PartialEq, Clone)]
pub(crate) struct Edits {
    pub(crate) kind: crate::diff::LineKind,
    pub(crate) bytes: Vec<std::ops::Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Style {
    Text {
        strong: bool,
        emphasis: bool,
        heading: Option<pulldown_cmark::HeadingLevel>,
        strike: bool,
    },
    Code,
    Marker,
    Alert,
    Task(bool),
    Image {
        index: Option<usize>,
        width: Option<u16>,
    },
}

impl Cell {
    fn finish(
        &mut self,
        blocks: &mut Vec<Block>,
        charts: Option<&mut mermaid::Charts<'_>>,
        cancel: &AtomicBool,
    ) {
        if let Some(charts) = charts {
            let source = self.spans.iter().map(|s| s.text.as_str()).collect();
            if let Some(chart) =
                charts.parse(source, &self.language, &|| cancel.load(Ordering::Relaxed))
            {
                blocks.push(Block::Diagram(Box::new(chart)));
                *self = Self::default();
                return;
            }
        }
        if self.code_block && !self.spans.is_empty() {
            let source: String = self.spans.drain(..).map(|s| s.text).collect();
            self.push(source, Style::Code, None);
        }
        let cell = std::mem::take(self);
        if !cell.spans.is_empty() {
            blocks.push(Block::Line(cell));
        }
    }

    fn push(&mut self, text: impl Into<String>, style: Style, link: Option<Link>) {
        self.spans.push(Span {
            text: text.into(),
            style,
            link,
            revision: None,
            edits: None,
        });
    }
}

fn list_marker(lists: &mut [Option<u64>]) -> String {
    let Some(Some(n)) = lists.last_mut() else {
        return "• ".into();
    };
    let marker = format!("{n}. ");
    *n = n.saturating_add(1);
    marker
}

// pulldown-cmark starts a new text span at the LF of each CRLF.
// Restore the omitted byte without reintroducing quote/list prefixes.
fn fence_text(
    source: &str,
    range: std::ops::Range<usize>,
    text: pulldown_cmark::CowStr<'_>,
) -> String {
    if text.starts_with('\n') && source[..range.start].ends_with('\r') {
        source[range.start - 1..range.end].to_owned()
    } else {
        text.into_string()
    }
}

pub(crate) fn supported(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ["md", "markdown", "mdown", "mkd", "mkdn"]
                .iter()
                .any(|s| ext.eq_ignore_ascii_case(s))
        })
}

/// Some models wrap the entire answer in a fence. Only unwrap one complete
/// document, leaving examples embedded in prose and adjacent fences alone.
fn fenced_answer(source: &str) -> Option<&str> {
    let source = source.trim();
    if !source.starts_with(['`', '~']) {
        return None;
    }
    let (Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))), range) =
        Parser::new(source).into_offset_iter().next()?
    else {
        return None;
    };
    // CommonMark also accepts an unterminated fence at EOF.
    let (opening, rest) = source.split_once('\n')?;
    let (body, closing) = rest.rsplit_once('\n')?;
    let marker = opening.chars().next()?;
    let width = opening.chars().take_while(|&c| c == marker).count();
    if closing.starts_with("    ") {
        return None;
    }
    let closing = closing.trim_start_matches(' ');
    if range.end != source.len() || closing.len() < width || !closing.chars().all(|c| c == marker) {
        return None;
    }
    if info.eq_ignore_ascii_case("markdown") || info.eq_ignore_ascii_case("md") {
        return Some(body);
    }
    // An unlabeled fence may contain code with # comments. Require a
    // heading followed by a list before treating it as prose.
    if info.is_empty() {
        let mut events = Parser::new(body);
        if matches!(events.next(), Some(Event::Start(Tag::Heading { .. })))
            && events.any(|e| matches!(e, Event::Start(Tag::List(_))))
        {
            return Some(body);
        }
    }
    None
}

impl Markdown {
    #[cfg(test)]
    pub(crate) fn parse(source: &str) -> Self {
        Self::parse_cancelable(
            source,
            &AtomicBool::new(false),
            &mut DiagramBudget::default(),
        )
    }

    /// Run on the GitHub request worker, after extracting any file anchor.
    pub(crate) fn parse_cancelable(
        source: &str,
        cancel: &AtomicBool,
        budget: &mut DiagramBudget,
    ) -> Self {
        Self::with_images(source, |_| None, cancel, budget)
    }

    pub(crate) fn with_images(
        source: &str,
        image: impl FnMut(&str) -> Option<usize>,
        cancel: &AtomicBool,
        budget: &mut DiagramBudget,
    ) -> Self {
        let charts = mermaid::Charts::new(budget);
        Self::parse_blocks(source, image, cancel, charts, |_| None, &mut Vec::new())
    }

    pub(crate) fn ai_reply(
        source: &str,
        cancel: &AtomicBool,
        cite: impl FnMut(&str) -> Option<Arc<crate::exploration::LineLink>>,
    ) -> Self {
        let mut budget = DiagramBudget::default();
        let mut charts = mermaid::Charts::new(&mut budget);
        charts.ai_reply = true;
        let source = fenced_answer(source).unwrap_or(source);
        Self::parse_blocks(source, |_| None, cancel, charts, cite, &mut Vec::new())
    }

    pub(crate) fn located(
        source: &str,
        image: impl FnMut(&str) -> Option<usize>,
        cancel: &AtomicBool,
        budget: &mut DiagramBudget,
        offsets: &mut Vec<std::ops::Range<usize>>,
    ) -> Self {
        Self::parse_blocks(
            source,
            image,
            cancel,
            mermaid::Charts::new(budget),
            |_| None,
            offsets,
        )
    }

    #[expect(
        clippy::too_many_lines,
        reason = "Keep paired Markdown start and end events together"
    )]
    fn parse_blocks(
        source: &str,
        mut image: impl FnMut(&str) -> Option<usize>,
        cancel: &AtomicBool,
        mut charts: mermaid::Charts<'_>,
        mut cite: impl FnMut(&str) -> Option<Arc<crate::exploration::LineLink>>,
        offsets: &mut Vec<std::ops::Range<usize>>,
    ) -> Self {
        let mut start = None;
        let (mut blocks, mut lists, mut row) = (Vec::new(), Vec::new(), Vec::new());
        let mut cells = 0;
        let mut header = false;
        let mut cell = Cell::default();
        let mut mermaid = false;
        let (mut strong, mut emphasis, mut strike, mut heading) = (false, false, false, None);
        let mut destination: Option<Link> = None;
        let mut inline_target = None;
        let mut quotes = Vec::new();
        let mut html = String::new();
        let mut alt: Option<(usize, String)> = None;
        let options = Options::ENABLE_GFM
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH;
        for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
            if cancel.load(Ordering::Relaxed) {
                return Self::default();
            }
            if let Some((depth, text)) = &mut alt {
                match event {
                    Event::Start(Tag::Image { .. }) => *depth += 1,
                    Event::End(TagEnd::Image) if *depth == 1 => {
                        if let Some(span) = cell.spans.last_mut() {
                            span.text = std::mem::take(text);
                        }
                        alt = None;
                    }
                    Event::End(TagEnd::Image) => *depth -= 1,
                    Event::Text(s) | Event::Code(s) => text.push_str(&s),
                    Event::SoftBreak | Event::HardBreak => text.push(' '),
                    _ => {}
                }
                continue;
            }
            if cell.spans.is_empty() {
                cell.quote = quotes.last().map(|&(alert, first)| Quote {
                    alert,
                    continued: blocks.len() > first,
                });
                cell.indent =
                    u8::try_from(lists.len().saturating_sub(1).min(6)).unwrap_or_default();
            }
            let style = if cell.code_block {
                Style::Code
            } else {
                Style::Text {
                    strong: strong || header,
                    emphasis,
                    heading,
                    strike,
                }
            };
            let opening = matches!(event, Event::Start(_));
            let count = blocks.len();
            let bytes = range.clone();
            match event {
                Event::Rule => {
                    cell.finish(&mut blocks, None, cancel);
                    blocks.push(Block::Rule);
                }
                Event::Start(Tag::BlockQuote(kind)) => {
                    cell.finish(&mut blocks, None, cancel);
                    quotes.push((kind, blocks.len()));
                    if let Some(alert) = kind {
                        cell.quote = Some(Quote {
                            alert: kind,
                            continued: false,
                        });
                        cell.push(format!("{alert:?}\n"), Style::Alert, None);
                    }
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    quotes.pop();
                    // Resuming the parent starts a new run after the nested quote.
                    if let Some((_, first)) = quotes.last_mut() {
                        *first = blocks.len();
                    }
                }
                Event::FootnoteReference(id) => cell.push(format!("[{id}]"), Style::Marker, None),
                Event::Start(Tag::FootnoteDefinition(id)) => {
                    cell.push(format!("[{id}] "), Style::Marker, None);
                }
                Event::Html(text) => html.push_str(&text),
                Event::End(TagEnd::HtmlBlock) => {
                    cell.html(&html, &mut image, &mut destination, &style);
                    html.clear();
                    destination = None;
                    cell.finish(&mut blocks, None, cancel);
                }
                Event::InlineHtml(text) => cell.html(&text, &mut image, &mut destination, &style),
                Event::Start(Tag::Table(columns)) => blocks.push(Block::Table(columns, Vec::new())),
                // Sparse rows expand into many empty cells. Bound work per frame.
                Event::Start(Tag::TableCell) => {
                    cells += 1;
                    if cells > 1024 {
                        offsets.clear();
                        offsets.push(0..source.len());
                        return Self(vec![Block::Plain(source.to_owned())]);
                    }
                }
                Event::Start(Tag::TableHead) => header = true,
                Event::End(TagEnd::TableCell) => {
                    destination = None;
                    row.push(std::mem::take(&mut cell));
                }
                Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                    header = false;
                    if let Some(Block::Table(_, rows)) = blocks.last_mut() {
                        rows.push(std::mem::take(&mut row));
                    }
                }
                Event::Start(Tag::Strikethrough) => strike = true,
                Event::End(TagEnd::Strikethrough) => strike = false,
                Event::Start(Tag::Heading { level, .. }) => heading = Some(level),
                Event::Start(Tag::Strong) => strong = true,
                Event::End(TagEnd::Strong) => strong = false,
                Event::Start(Tag::Emphasis) => emphasis = true,
                Event::End(TagEnd::Emphasis) => emphasis = false,
                Event::Start(Tag::CodeBlock(kind)) => {
                    cell.finish(&mut blocks, None, cancel);
                    cell.code_block = true;
                    if let CodeBlockKind::Fenced(info) = kind {
                        cell.language = info.split_whitespace().next().unwrap_or_default().into();
                        mermaid = charts.accepts_fence(&cell.language);
                    }
                }
                Event::Start(Tag::Link {
                    dest_url,
                    link_type,
                    ..
                }) => {
                    if link_type == pulldown_cmark::LinkType::Inline {
                        inline_target = Some((cell.spans.len(), Arc::from(dest_url.as_ref())));
                    }
                    destination =
                        inline::link(&dest_url).or_else(|| cite(&dest_url).map(Link::Citation));
                }
                Event::End(TagEnd::Link) => {
                    destination = None;
                    if let Some((first, url)) = inline_target.take() {
                        cell.destinations.push(Destination {
                            label: first..cell.spans.len(),
                            url,
                        });
                    }
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    cell.push(
                        "",
                        Style::Image {
                            index: image(&dest_url),
                            width: None,
                        },
                        destination.clone(),
                    );
                    alt = Some((1, String::new()));
                }
                Event::Start(Tag::List(start)) => {
                    cell.finish(&mut blocks, None, cancel);
                    lists.push(start);
                }
                Event::End(TagEnd::List(_)) => {
                    lists.pop();
                }
                Event::Start(Tag::Item) => cell.push(list_marker(&mut lists), Style::Marker, None),
                Event::TaskListMarker(done) => {
                    cell.spans.pop();
                    cell.push(if done { "[x] " } else { "[ ] " }, Style::Task(done), None);
                }
                Event::Code(text) => {
                    cell.push(text.into_string(), Style::Code, destination.clone());
                }
                Event::Text(text) if cell.code_block => {
                    cell.push(fence_text(source, range, text), style, None);
                }
                Event::Text(text) if destination.is_none() => cell.prose(&text, &style),
                Event::Text(text) => cell.push(text.into_string(), style, destination.clone()),
                Event::SoftBreak => cell.push(" ", style, destination.clone()),
                Event::HardBreak
                | Event::End(
                    TagEnd::Heading(_) | TagEnd::Paragraph | TagEnd::Item | TagEnd::CodeBlock,
                ) => {
                    cell.finish(
                        &mut blocks,
                        std::mem::take(&mut mermaid).then_some(&mut charts),
                        cancel,
                    );
                    inline_target = None;
                    if !matches!(event, Event::HardBreak) {
                        heading = None;
                        destination = None;
                    }
                }
                _ => {}
            }
            // Container starts span their entire subtree. A list marker or
            // paragraph can finish before a nested list, fence or hard break.
            if blocks.len() > count {
                if let Some(first) = start.take() {
                    let end =
                        if matches!(blocks.last(), Some(Block::Rule)) || cell.code_block || opening
                        {
                            bytes.start
                        } else {
                            bytes.end
                        };
                    offsets.push(first..end.max(first + 1));
                }
                offsets.resize(blocks.len(), bytes.clone());
            }
            if cell.code_block || !cell.spans.is_empty() || !html.is_empty() {
                start.get_or_insert(bytes.start);
            } else {
                start = None;
            }
        }
        cell.finish(&mut blocks, None, cancel);
        offsets.resize(blocks.len(), start.unwrap_or(0)..source.len());
        code::highlight_blocks(&mut blocks, cancel);
        Self(blocks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_reply_renders_a_fenced_document_as_markdown() {
        let review = "### Code Review\n\n1. **Parsing** uses `Markdown`.\n2. Add tests.";
        let expected = Markdown::parse(review);
        for language in ["markdown", "MD", ""] {
            let reply = format!("```{language}\n\n{review}\n```");
            assert_eq!(
                Markdown::ai_reply(&reply, &AtomicBool::new(false), |_| None),
                expected,
                "review inside {language:?} fence"
            );
        }
    }

    #[test]
    fn ai_reply_preserves_nested_code_in_a_longer_fence() {
        let review = "### Example\n\n```rust\nlet x = 1;\n```";
        let reply = format!("````markdown\n{review}\n   ````");
        assert_eq!(
            Markdown::ai_reply(&reply, &AtomicBool::new(false), |_| None),
            Markdown::parse(review)
        );
    }

    #[test]
    fn ai_reply_keeps_code_examples_and_incomplete_fences() {
        for reply in [
            "```rust\n### Code Review\n```",
            "```\n# comment\necho hello\n```",
            "Example:\n\n```markdown\n### Heading\n```",
            "```markdown\n### Heading\n```\nMore text",
            "```markdown\n### Heading\n```\n```rust\nlet x = 1;\n```",
            "```markdown\n### Heading",
            "```markdown\n### Heading\n    ```",
            "```\n# Build\ncargo build\n# Test\ncargo test\n```",
        ] {
            assert_eq!(
                Markdown::ai_reply(reply, &AtomicBool::new(false), |_| None),
                Markdown::parse(reply),
                "{reply}"
            );
        }
    }

    #[test]
    fn ordered_steps_resume_after_a_nested_list() {
        let doc = Markdown::parse("3. first\n   - detail\n4. second");
        let markers: Vec<_> = doc
            .0
            .iter()
            .filter_map(|block| match block {
                Block::Line(cell) => Some(cell.spans[0].text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(markers, ["3. ", "• ", "4. "]);
    }

    #[test]
    fn tight_list_fences_keep_bullets_out_of_the_diagram_source() {
        let doc = Markdown::parse("- ```mermaid\n  sequenceDiagram\n  A->>B: hi\n  ```\n- next");
        let [
            Block::Line(prefix),
            Block::Diagram(chart),
            Block::Line(next),
        ] = &doc.0[..]
        else {
            panic!("the list marker must not prevent rendering: {doc:?}");
        };
        assert_eq!(prefix.spans[0].text, "• ");
        assert_eq!(chart.source, "sequenceDiagram\nA->>B: hi\n");
        assert_eq!(next.spans.last().unwrap().text, "next");
    }

    #[test]
    fn mermaid_comments_cannot_inject_edges_after_semicolons() {
        let doc = Markdown::parse("```mermaid\nflowchart LR\n  %% old; C --> D\nA --> B\n```");
        let [Block::Diagram(chart)] = doc.0.as_slice() else {
            panic!("expected a chart with one uncommented edge");
        };
        let Drawing::Flowchart(flow) = &chart.drawing else {
            panic!("wrong diagram type")
        };
        assert_eq!(flow.edges.len(), 1);
        let ids: Vec<_> = flow.nodes.iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids, ["A", "B"]);
    }

    #[test]
    fn mermaid_malformed_quoted_label_stays_visible_as_source() {
        let source = "flowchart LR\nA --> B[\"foo]\n";
        let doc = Markdown::parse(&format!("```mermaid\n{source}```"));
        let [Block::Line(cell)] = doc.0.as_slice() else {
            panic!("a partial diagram would hide the malformed label");
        };
        assert_eq!(
            cell.spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>(),
            source
        );
    }
}
