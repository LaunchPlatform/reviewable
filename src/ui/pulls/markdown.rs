//! Parse on the request worker. Remote HTML and images never load external resources.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

#[derive(Default)]
pub(super) struct Markdown(Vec<Vec<egui::RichText>>);

impl Markdown {
    pub(super) fn parse(source: &str) -> Self {
        let mut lines = Vec::new();
        let mut line = Vec::new();
        let (mut strong, mut emphasis, mut heading, mut code) = (false, false, false, false);
        for event in Parser::new_ext(source, Options::ENABLE_TASKLISTS) {
            match event {
                Event::Start(Tag::Heading { .. }) => heading = true,
                Event::Start(Tag::Strong) => strong = true,
                Event::End(TagEnd::Strong) => strong = false,
                Event::Start(Tag::Emphasis) => emphasis = true,
                Event::End(TagEnd::Emphasis) => emphasis = false,
                Event::Start(Tag::CodeBlock(_)) => code = true,
                Event::Start(Tag::Item) => line.push(egui::RichText::new("• ")),
                Event::TaskListMarker(done) => {
                    line.pop();
                    if let Some((icon, font)) =
                        crate::ui::kit::phosphor_icon(if done { "check" } else { "square" })
                    {
                        line.push(egui::RichText::new(icon.to_string()).font(font));
                        line.push(egui::RichText::new(" "));
                    } else {
                        line.push(egui::RichText::new(if done { "[x] " } else { "[ ] " }));
                    }
                }
                Event::Code(text) => line.push(egui::RichText::new(text).code()),
                Event::Text(text) => {
                    let mut span = egui::RichText::new(text);
                    if heading {
                        span = span.strong().size(15.);
                    }
                    if strong {
                        span = span.strong();
                    }
                    if emphasis {
                        span = span.italics();
                    }
                    if code {
                        span = span.code();
                    }
                    line.push(span);
                }
                Event::SoftBreak => line.push(egui::RichText::new(" ")),
                Event::HardBreak
                | Event::End(
                    TagEnd::Heading(_) | TagEnd::Paragraph | TagEnd::Item | TagEnd::CodeBlock,
                ) => {
                    if !line.is_empty() {
                        lines.push(std::mem::take(&mut line));
                    }
                    heading = false;
                    code = false;
                }
                _ => {}
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        Self(lines)
    }

    pub(super) fn show(&self, ui: &mut egui::Ui) {
        if self.0.is_empty() {
            ui.weak("No description provided.");
        }
        for block in &self.0 {
            let mut job = egui::text::LayoutJob::default();
            for span in block {
                span.clone().append_to(
                    &mut job,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
            }
            for section in &mut job.sections {
                section.format.line_height = Some(section.format.font_id.size * 1.45);
            }
            ui.add(egui::Label::new(job).wrap());
        }
    }
}
