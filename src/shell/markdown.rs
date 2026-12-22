//! Parsed GitHub text shared by pull requests and review comments.
pub(crate) mod diagrams;
mod flowchart;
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
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Cell {
    pub(crate) code_block: bool,
    pub(crate) spans: Vec<Span>,
    pub(crate) images: Vec<usize>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Span {
    pub(crate) text: String,
    pub(crate) style: Style,
    pub(crate) link: Option<Arc<str>>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Style {
    Text {
        strong: bool,
        emphasis: bool,
        heading: Option<pulldown_cmark::HeadingLevel>,
        strike: bool,
    },
    Code,
    Marker,
    Task(bool),
    Image,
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
            if let Some(chart) = charts.parse(source, &|| cancel.load(Ordering::Relaxed)) {
                blocks.push(Block::Diagram(Box::new(chart)));
                *self = Self::default();
                return;
            }
        }
        let cell = std::mem::take(self);
        if !cell.spans.is_empty() {
            blocks.push(Block::Line(cell));
        }
    }

    fn push(&mut self, text: impl Into<String>, style: Style, link: Option<Arc<str>>) {
        self.spans.push(Span {
            text: text.into(),
            style,
            link,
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

fn is_mermaid(kind: &CodeBlockKind<'_>) -> bool {
    matches!(kind, CodeBlockKind::Fenced(info) if info.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("mermaid")))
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
        mut image: impl FnMut(&str) -> Option<usize>,
        cancel: &AtomicBool,
        budget: &mut DiagramBudget,
    ) -> Self {
        let (mut blocks, mut lists, mut row) = (Vec::new(), Vec::new(), Vec::new());
        let mut cells = 0;
        let mut header = false;
        let mut cell = Cell::default();
        let mut mermaid = false;
        let mut charts = mermaid::Charts::new(budget);
        let (mut strong, mut emphasis, mut strike, mut heading) = (false, false, false, None);
        let mut destination: Option<Arc<str>> = None;
        let options =
            Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
        for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
            if cancel.load(Ordering::Relaxed) {
                return Self::default();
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
            match event {
                Event::Start(Tag::Table(columns)) => blocks.push(Block::Table(columns, Vec::new())),
                // Sparse rows expand into many empty cells. Bound work per frame.
                Event::Start(Tag::TableCell) => {
                    cells += 1;
                    if cells > 1024 {
                        return Self(vec![Block::Plain(source.to_owned())]);
                    }
                }
                Event::Start(Tag::TableHead) => header = true,
                Event::End(TagEnd::TableCell) => row.push(std::mem::take(&mut cell)),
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
                    mermaid = charts.has_capacity() && is_mermaid(&kind);
                    cell.finish(&mut blocks, None, cancel);
                    cell.code_block = true;
                }
                Event::Start(Tag::Link { dest_url, .. }) => {
                    destination = (dest_url.starts_with("https://")
                        || dest_url.starts_with("http://"))
                    .then(|| Arc::from(dest_url.as_ref()));
                }
                Event::End(TagEnd::Link) => destination = None,
                Event::Start(Tag::Image { dest_url, .. }) => {
                    if let Some(index) = image(&dest_url) {
                        cell.images.push(index);
                    }
                    cell.push("Image ", Style::Image, None);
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
                Event::Text(text) if mermaid => {
                    cell.push(fence_text(source, range, text), style, None);
                }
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
                    heading = None;
                }
                _ => {}
            }
        }
        cell.finish(&mut blocks, None, cancel);
        Self(blocks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
