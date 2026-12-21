//! Parsed GitHub text shared by pull requests and review comments.
mod flowchart;
pub(crate) use flowchart::{Flowchart, LABEL_SIZE};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::sync::Arc;

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Markdown(pub(crate) Vec<Block>);

#[derive(Debug, PartialEq)]
pub(crate) enum Block {
    Line(Cell),
    Flowchart(Box<Flowchart>),
    Table(Vec<Alignment>, Vec<Vec<Cell>>),
    Plain(String),
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Cell {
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
        heading: bool,
        strike: bool,
    },
    Code,
    Task(bool),
    Image,
}

impl Cell {
    fn push(&mut self, text: impl Into<String>, style: Style, link: Option<Arc<str>>) {
        self.spans.push(Span {
            text: text.into(),
            style,
            link,
        });
    }
}

impl Markdown {
    /// Run on the GitHub request worker, after extracting any file anchor.
    pub(crate) fn parse(source: &str) -> Self {
        Self::with_images(source, |_| None)
    }

    pub(crate) fn with_images(source: &str, mut image: impl FnMut(&str) -> Option<usize>) -> Self {
        let mut blocks = Vec::new();
        let mut cells = 0;
        let mut row = Vec::new();
        let mut header = false;
        let mut cell = Cell::default();
        let mut mermaid = false;
        let mut diagram_budget = 8;
        let mut strike = false;
        let (mut strong, mut emphasis, mut heading, mut code) = (false, false, false, false);
        let mut destination: Option<Arc<str>> = None;
        for event in Parser::new_ext(
            source,
            Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
        ) {
            let style = if code {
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
                Event::Start(Tag::Heading { .. }) => heading = true,
                Event::Start(Tag::Strong) => strong = true,
                Event::End(TagEnd::Strong) => strong = false,
                Event::Start(Tag::Emphasis) => emphasis = true,
                Event::End(TagEnd::Emphasis) => emphasis = false,
                Event::Start(Tag::CodeBlock(kind)) => {
                    code = true;
                    mermaid = diagram_budget > 0
                        && cell.spans.is_empty()
                        && matches!(kind, CodeBlockKind::Fenced(info) if info.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("mermaid")));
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
                Event::Start(Tag::Item) => cell.push("• ", style, None),
                Event::TaskListMarker(done) => {
                    cell.spans.pop();
                    cell.push(if done { "[x] " } else { "[ ] " }, Style::Task(done), None);
                }
                Event::Code(text) => {
                    cell.push(text.into_string(), Style::Code, destination.clone());
                }
                Event::Text(text) => cell.push(text.into_string(), style, destination.clone()),
                Event::SoftBreak => cell.push(" ", style, destination.clone()),
                Event::HardBreak
                | Event::End(
                    TagEnd::Heading(_) | TagEnd::Paragraph | TagEnd::Item | TagEnd::CodeBlock,
                ) => {
                    if std::mem::take(&mut mermaid) {
                        diagram_budget -= 1;
                        let source = cell.spans.iter().map(|s| s.text.as_str()).collect();
                        if let Some(chart) = Flowchart::parse(source) {
                            blocks.push(Block::Flowchart(Box::new(chart)));
                            cell = Cell::default();
                        }
                    }
                    if !cell.spans.is_empty() {
                        blocks.push(Block::Line(std::mem::take(&mut cell)));
                    }
                    heading = false;
                    code = false;
                }
                _ => {}
            }
        }
        if !cell.spans.is_empty() {
            blocks.push(Block::Line(cell));
        }
        Self(blocks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mermaid_comments_cannot_inject_edges_after_semicolons() {
        let doc = Markdown::parse("```mermaid\nflowchart LR\n  %% old; C --> D\nA --> B\n```");
        let [Block::Flowchart(chart)] = doc.0.as_slice() else {
            panic!("expected a chart with one uncommented edge");
        };
        assert_eq!(chart.flow.edges.len(), 1);
        let ids: Vec<_> = chart
            .flow
            .nodes
            .iter()
            .map(|node| node.id.as_str())
            .collect();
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
