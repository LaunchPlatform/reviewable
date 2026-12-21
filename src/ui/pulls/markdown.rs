//! Parse on the request worker. Raw HTML stays inert.
use super::images::{Images, Source};
use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd};

#[derive(Default)]
pub(super) struct Markdown {
    blocks: Vec<Block>,
    pub(super) sources: Vec<Source>,
}

enum Block {
    Line(Cell),
    Table(Vec<Alignment>, Vec<Vec<Cell>>),
}

#[derive(Default)]
struct Cell {
    spans: Vec<egui::RichText>,
    images: Vec<usize>,
}

impl Markdown {
    pub(super) fn parse(source: &str) -> Self {
        let mut doc = Self::default();
        let mut cells = 0;
        let mut row = Vec::new();
        let mut images = Vec::new();
        let mut strike = false;
        let mut header = false;
        let mut line = Vec::new();
        let (mut strong, mut emphasis, mut heading, mut code) = (false, false, false, false);
        for event in Parser::new_ext(
            source,
            Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
        ) {
            match event {
                Event::Start(Tag::Table(columns)) => {
                    doc.blocks.push(Block::Table(columns, Vec::new()));
                }
                // Sparse rows expand into many empty cells. Keep work per frame bounded.
                Event::Start(Tag::TableCell) => {
                    cells += 1;
                    if cells > 1024 {
                        return Self::plain(source);
                    }
                }
                Event::Start(Tag::TableHead) => header = true,
                Event::End(TagEnd::TableCell) => row.push(Cell {
                    spans: std::mem::take(&mut line),
                    images: std::mem::take(&mut images),
                }),
                Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                    header = false;
                    if let Some(Block::Table(_, rows)) = doc.blocks.last_mut() {
                        rows.push(std::mem::take(&mut row));
                    }
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    line.push(egui::RichText::new("Image ").weak());
                    if let Some(src) = Source::parse(&dest_url) {
                        images.push(doc.sources.len());
                        doc.sources.push(src);
                    }
                }
                Event::Start(Tag::Strikethrough) => strike = true,
                Event::End(TagEnd::Strikethrough) => strike = false,
                Event::Start(Tag::Heading { .. }) => heading = true,
                Event::Start(Tag::Strong) => strong = true,
                Event::End(TagEnd::Strong) => strong = false,
                Event::Start(Tag::Emphasis) => emphasis = true,
                Event::End(TagEnd::Emphasis) => emphasis = false,
                Event::Start(Tag::CodeBlock(_)) => code = true,
                Event::Start(Tag::Item) => line.push(egui::RichText::new("• ")),
                Event::TaskListMarker(done) => {
                    task_marker(&mut line, if done { "check" } else { "square" });
                }
                Event::Code(text) => line.push(egui::RichText::new(text).code()),
                Event::Text(text) => {
                    let mut span = egui::RichText::new(text);
                    if heading {
                        span = span.strong().size(15.);
                    }
                    if strike {
                        span = span.strikethrough();
                    }
                    if strong || header {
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
                        doc.blocks.push(Block::Line(Cell {
                            spans: std::mem::take(&mut line),
                            images: std::mem::take(&mut images),
                        }));
                    }
                    heading = false;
                    code = false;
                }
                _ => {}
            }
        }
        if !line.is_empty() {
            doc.blocks.push(Block::Line(Cell {
                spans: line,
                images,
            }));
        }
        doc
    }

    fn plain(source: &str) -> Self {
        Self {
            blocks: vec![Block::Line(Cell {
                spans: vec![
                    egui::RichText::new("Large table shown as plain text.\n").weak(),
                    egui::RichText::new(source).monospace(),
                ],
                images: Vec::new(),
            })],
            sources: Vec::new(),
        }
    }

    pub(super) fn show(&self, ui: &mut egui::Ui, images: &Images) {
        if self.blocks.is_empty() {
            ui.weak("No description provided.");
        }
        for block in &self.blocks {
            match block {
                Block::Line(cell) => self.cell(ui, cell, images, egui::Align::Min),
                Block::Table(columns, rows) => {
                    let gap = ui.spacing().item_spacing.x;
                    let width = ((ui.available_width() + gap) / crate::count_f32(columns.len())
                        - gap)
                        .max(96.);
                    egui::ScrollArea::horizontal()
                        .id_salt(ui.next_auto_id())
                        .show(ui, |ui| {
                            for (i, row) in rows.iter().enumerate() {
                                if i == 1 {
                                    ui.separator();
                                }
                                let fill = if i % 2 == 0 {
                                    ui.visuals().code_bg_color
                                } else {
                                    egui::Color32::TRANSPARENT
                                };
                                egui::Frame::NONE.fill(fill).show(ui, |ui| {
                                    ui.horizontal_top(|ui| {
                                        for (cell, align) in row.iter().zip(columns) {
                                            let align = match align {
                                                Alignment::Right => egui::Align::Max,
                                                Alignment::Center => egui::Align::Center,
                                                _ => egui::Align::Min,
                                            };
                                            ui.allocate_ui_with_layout(
                                                egui::vec2(width, 0.),
                                                egui::Layout::top_down(align),
                                                |ui| {
                                                    ui.set_width(width);
                                                    self.cell(ui, cell, images, align);
                                                },
                                            );
                                        }
                                    });
                                });
                            }
                        });
                }
            }
        }
    }

    fn cell(&self, ui: &mut egui::Ui, cell: &Cell, images: &Images, align: egui::Align) {
        let mut job = egui::text::LayoutJob::default();
        for span in &cell.spans {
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
        ui.add(egui::Label::new(job).wrap().halign(align));
        for &index in &cell.images {
            if let Some(texture) = images.texture(&self.sources[index]) {
                ui.add(egui::Image::new(texture).max_width(ui.available_width()));
            }
        }
    }
}

fn task_marker(line: &mut Vec<egui::RichText>, name: &str) {
    line.pop();
    if let Some((icon, font)) = crate::ui::kit::phosphor_icon(name) {
        line.push(egui::RichText::new(icon.to_string()).font(font));
        line.push(egui::RichText::new(" "));
    } else {
        line.push(egui::RichText::new(if name == "check" {
            "[x] "
        } else {
            "[ ] "
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_tables_fall_back_to_plain_text() {
        let source = format!("| A | B | C |\n| - | - | - |\n{}", "| one |\n".repeat(400));
        let doc = Markdown::parse(&source);
        assert!(matches!(doc.blocks.as_slice(), [Block::Line(_)]));
    }

    #[test]
    fn column_alignment_moves_short_labels_to_the_requested_edge() {
        let doc =
            Markdown::parse("| Left | Center | Right |\n| :--- | :---: | ---: |\n| A | B | C |");
        let ctx = egui::Context::default();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 300.),
                )),
                ..Default::default()
            },
            |ui| doc.show(ui, &Images::default()),
        );
        let x = |text: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => {
                        Some(t.pos.x + t.galley.rect.center().x)
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert!(x("A") < 40.);
        assert!((x("B") - 300.).abs() < 15.);
        assert!(x("C") > 560.);
        output.drop_without_applying_deltas();
    }
}
