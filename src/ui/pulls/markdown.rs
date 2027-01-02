//! Render worker-parsed Markdown. Overview and file previews share the image pipeline.
pub(super) mod edits;
mod flowchart;
mod layout;
use crate::ui::kit;
pub(super) use layout::Layout;
pub(super) mod menu;
mod selection;
mod sequence;
mod snippet;
mod table;
use super::images::{Images, Source};
use crate::shell::markdown::{
    Block, Cell, Diagram, DiagramBudget, Drawing, Link, Markdown as Document, Span, Style,
};
use crate::ui::ai::widgets::{Reflow, Rows};
use egui::{RichText, Ui};
use std::sync::{Arc, atomic::AtomicBool};
#[derive(Default)]
struct Clicked {
    answer: bool,
    line: Option<Arc<crate::exploration::LineLink>>,
}

#[derive(Default)]
pub(super) struct Markdown {
    pub(super) document: Arc<Document>,
    pub(super) offsets: Vec<std::ops::Range<usize>>,
    pub(super) source: String,
    pub(super) sources: Vec<Source>,
}

impl Markdown {
    #[cfg(any(test, feature = "storybook"))]
    pub(super) fn parse(source: &str) -> Self {
        Self::parse_cancelable(
            source,
            &AtomicBool::new(false),
            &mut DiagramBudget::default(),
        )
    }

    pub(super) fn parse_cancelable(
        source: &str,
        cancel: &AtomicBool,
        budget: &mut DiagramBudget,
    ) -> Self {
        Self::resolve_images(source, cancel, budget, Source::parse)
    }

    pub(super) fn resolve_images(
        source: &str,
        cancel: &AtomicBool,
        budget: &mut DiagramBudget,
        resolve: impl Fn(&str) -> Option<Source>,
    ) -> Self {
        let mut sources = Vec::new();
        let mut offsets = Vec::new();
        let document = Document::located(
            source,
            |url| {
                sources.push(resolve(url)?);
                Some(sources.len() - 1)
            },
            cancel,
            budget,
            &mut offsets,
        );
        if matches!(document.0.as_slice(), [Block::Plain(_)]) {
            sources.clear();
        }
        Self {
            document: Arc::new(document),
            offsets,
            sources,
            source: String::new(),
        }
    }

    // The first layout measures even off-screen paragraphs. Keep
    // pathological files on the virtualized source viewer instead.
    pub(super) fn fits_preview(&self) -> bool {
        self.document.0.len() <= 4096
            && self
                .document
                .0
                .iter()
                .map(|block| match block {
                    Block::Line(cell) if cell.code_block => {
                        cell.highlight.len() + cell.spans[0].text.lines().count()
                    }
                    Block::Line(cell) => cell.spans.len(),
                    Block::Table(_, rows) => {
                        rows.iter().flatten().map(|cell| cell.spans.len()).sum()
                    }
                    _ => 1,
                })
                .sum::<usize>()
                <= 16384
    }

    pub(super) fn show_preview(
        &self,
        ui: &mut Ui,
        images: &Images,
        size: f32,
        selection: &menu::Selection,
        layout: &mut Layout,
    ) {
        Self::preview_style(ui, size);
        self.show_blocks(ui, images, selection, layout, 0..self.document.0.len());
    }

    pub(super) fn preview_style(ui: &mut Ui, size: f32) {
        let style = ui.style_mut();
        let body = egui::TextStyle::Body;
        let mono = egui::TextStyle::Monospace;
        style
            .text_styles
            .entry(body)
            .and_modify(|font| font.size = size);
        style
            .text_styles
            .entry(mono)
            .and_modify(|font| font.size = font.size.max(size * 0.94));
        let colors = &mut style.visuals;
        let (body_color, code, link) = if colors.dark_mode {
            (
                egui::Color32::from_gray(215),
                egui::Color32::from_rgb(35, 40, 47),
                egui::Color32::from_rgb(112, 187, 255),
            )
        } else {
            (
                egui::Color32::from_gray(43),
                egui::Color32::from_rgb(232, 237, 242),
                egui::Color32::from_rgb(0, 92, 166),
            )
        };
        colors.widgets.noninteractive.fg_stroke.color = body_color;
        colors.code_bg_color = code;
        colors.hyperlink_color = link;
    }

    pub(super) fn show_blocks(
        &self,
        ui: &mut Ui,
        images: &Images,
        selection: &menu::Selection,
        layout: &mut Layout,
        blocks: std::ops::Range<usize>,
    ) {
        layout.prepare(ui, self.document.0.len());
        layout.start(ui, &self.document);
        self.document.render(
            ui,
            Some((images, &self.sources)),
            Some((selection, layout, blocks)),
            None,
            &mut Clicked::default(),
        );
    }

    pub(super) fn show(&self, ui: &mut Ui, images: &Images) {
        if self.document.0.is_empty() {
            ui.weak("No description provided.");
        }
        self.document.render(
            ui,
            Some((images, &self.sources)),
            None,
            None,
            &mut Clicked::default(),
        );
    }
}

fn diagram(ui: &mut Ui, chart: &Diagram) {
    use crate::ui::mermaid::Diagram as View;
    let id = ui.auto_id_with(("mermaid", &chart.source));
    let mut view = ui
        .data(|data| data.get_temp::<View>(id))
        .unwrap_or_default();
    let title = match &chart.drawing {
        Drawing::Chart(chart) => chart.title,
        Drawing::Flowchart(_) => "Flowchart",
        Drawing::Sequence(_) => "Sequence diagram",
    };
    view.show(ui, title, &chart.source, |ui| {
        let response = ui
            .push_id(id, |ui| match &chart.drawing {
                Drawing::Chart(chart) => chart.draw(ui),
                Drawing::Flowchart(flow) => flowchart::draw(ui, flow),
                Drawing::Sequence(scene) => sequence::draw(ui, scene),
            })
            .inner;
        response.context_menu(|ui| {
            selection::copy_item(ui, &response);
            if kit::menu_button(ui, "file-code", "Copy Mermaid source").clicked() {
                ui.ctx().copy_text(chart.source.clone());
                ui.close();
            }
        });
    });
    ui.data_mut(|data| data.insert_temp(id, view));
}

impl crate::shell::markdown::diagrams::Chart {
    fn draw(&self, ui: &mut Ui) -> egui::Response {
        let frame = if ui.visuals().dark_mode {
            &self.dark
        } else {
            &self.light
        };
        egui::ScrollArea::horizontal()
            .id_salt(ui.next_auto_id())
            .show(ui, |ui| {
                let (rect, mut response) = ui.allocate_exact_size(frame.size, egui::Sense::click());
                if ui.is_rect_visible(rect) {
                    // Hand off the worker's Arc only when this theme becomes visible.
                    // The document owns the texture so navigation releases it.
                    let texture = frame.texture.get_or_init(|| {
                        ui.ctx().load_texture(
                            self.title,
                            std::sync::Arc::clone(&frame.image),
                            egui::TextureOptions::LINEAR,
                        )
                    });
                    ui.painter().image(
                        texture.id(),
                        rect,
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                        egui::Color32::WHITE,
                    );
                    // Only the highlight should be visible above the rendered glyphs.
                    ui.shrink_clip_rect(rect);
                    let highlight = ui.visuals().hyperlink_color.gamma_multiply(0.35);
                    ui.visuals_mut().selection.bg_fill = highlight;
                    ui.visuals_mut().selection.stroke.color = egui::Color32::TRANSPARENT;
                    for (index, label) in frame.labels.iter().enumerate() {
                        let bounds = label.bounds.translate(rect.min.to_vec2());
                        if ui.is_rect_visible(bounds) {
                            let galley = ui.painter().layout_no_wrap(
                                label.text.clone(),
                                egui::FontId::proportional(label.size),
                                egui::Color32::TRANSPARENT,
                            );
                            if let Some(direction) = label.vertical_direction {
                                selection::vertical(
                                    ui,
                                    &mut response,
                                    index,
                                    bounds,
                                    &galley,
                                    direction,
                                );
                            } else {
                                selection::label(ui, &mut response, index, bounds.center(), galley);
                            }
                        }
                    }
                }
                response
            })
            .inner
    }
}

impl Document {
    #[cfg(any(test, feature = "storybook"))]
    pub(in crate::ui) fn show_body(&self, ui: &mut Ui) {
        self.show_review_body(ui);
    }

    pub(in crate::ui) fn show_review_body(&self, ui: &mut Ui) {
        self.render(ui, None, None, None, &mut Clicked::default());
    }

    pub(in crate::ui) fn show_answer(
        &self,
        ui: &mut Ui,
        answer: Option<(&mut Rows, Reflow)>,
    ) -> Option<Arc<crate::exploration::LineLink>> {
        let mut clicked = Clicked {
            answer: true,
            line: None,
        };
        self.render(ui, None, None, answer, &mut clicked);
        clicked.line
    }

    fn render(
        &self,
        ui: &mut Ui,
        images: Option<(&Images, &[Source])>,
        preview: Option<(&menu::Selection, &mut Layout, std::ops::Range<usize>)>,
        answer: Option<(&mut Rows, Reflow)>,
        clicked: &mut Clicked,
    ) {
        let (preview, blocks) = preview
            .map_or((None, 0..self.0.len()), |(selection, layout, blocks)| {
                (Some((selection, layout)), blocks)
            });
        let (selection, mut layout) = preview.unzip();
        let first = blocks.start;
        let mut draw = |ui: &mut Ui, index: usize, block: &Block| match block {
            Block::Plain(source) => {
                ui.weak("Large table shown as plain text.");
                ui.monospace(source);
            }
            Block::Diagram(chart) => diagram(ui, chart),
            Block::Rule => {
                ui.separator();
            }
            Block::Line(cell) => {
                let previous = match self.0[first..index].last() {
                    Some(Block::Line(prev)) => Some(prev),
                    _ => None,
                };
                let (size, key) = layout.as_mut().map(|cache| cache.line(index, ui)).unzip();
                layout::show(ui, size, std::slice::from_ref(cell), |ui| {
                    if let Some(key) = key.flatten() {
                        egui::Frame::NONE.show(ui, |ui| prepared_label(ui, cell, key));
                    } else {
                        line(ui, cell, previous, images, selection, clicked);
                    }
                });
            }
            Block::Table(columns, rows) => {
                let cache = layout
                    .as_mut()
                    .map(|cache| cache.tables.entry(index).or_default());
                table::show(ui, columns, rows, images, cache, clicked);
            }
        };
        if let Some((rows, phase)) = answer {
            rows.show(ui, &self.0, phase, |ui, index, block, _| {
                ui.scope(|ui| draw(ui, index, block)).response
            });
        } else {
            for index in blocks {
                draw(ui, index, &self.0[index]);
            }
        }
    }
}

// Always go through egui's current atlas and the normal selection menu.
// The wider cache key is valid only when it leaves the label width intact.
fn prepared_label(ui: &mut Ui, cell: &Cell, key: f32) {
    let mut job = text_job(ui.style(), Markup::current(ui), &cell.spans, || {
        ui.text_style_height(&egui::TextStyle::Body)
    });
    let width = ui.available_width().round();
    job.wrap.max_width = key;
    let galley = ui.fonts_mut(|fonts| {
        let galley = fonts.layout_job(job);
        if galley.size().x > width && key > width {
            let mut exact = (*galley.job).clone();
            exact.wrap.max_width = width;
            fonts.layout_job(exact)
        } else {
            galley
        }
    });
    menu::label(ui, egui::Label::new(galley));
}

fn line(
    ui: &mut Ui,
    cell: &Cell,
    previous: Option<&Cell>,
    images: Option<(&Images, &[Source])>,
    selection: Option<&menu::Selection>,
    clicked: &mut Clicked,
) {
    line_frame(ui, cell, previous, |ui| {
        if cell.code_block {
            snippet::show(ui, cell, selection);
        } else if selection.is_some() {
            preview_line(ui, cell, images);
        } else {
            show_cell(ui, cell, images, egui::Align::Min, clicked);
        }
    });
}

fn line_frame(ui: &mut Ui, cell: &Cell, previous: Option<&Cell>, draw: impl FnOnce(&mut Ui)) {
    // Bridge only adjacent lines from the same quote in this rendered range.
    let mut top = ui.next_widget_position().y;
    if let Some(quote) = cell.quote
        && quote.continued
        && let Some(prev) = previous
        && prev.quote.is_some_and(|q| q.alert == quote.alert)
    {
        let gap = ui.spacing().item_spacing.y;
        top -= gap;
        let list_item = |line: &Cell| {
            matches!(
                line.spans.first().map(|s| &s.style),
                Some(Style::Marker | Style::Task(_))
            )
        };
        if list_item(prev) && list_item(cell) {
            ui.add_space(-gap * 0.5);
        }
    }
    let indent = (f32::from(cell.indent) * 18.).min(ui.available_width() * 0.35);
    let margin = if cell.quote.is_some() { 12. } else { 0. };
    let result = egui::Frame::NONE
        .inner_margin(egui::epaint::MarginF32 {
            left: indent + margin,
            ..Default::default()
        })
        .show(ui, draw);
    let frame = result.response.rect;
    if let Some(quote) = cell.quote {
        use pulldown_cmark::BlockQuoteKind as Kind;
        let color = match quote.alert {
            Some(Kind::Warning | Kind::Caution) => ui.visuals().warn_fg_color,
            Some(_) => ui.visuals().hyperlink_color,
            None => ui.visuals().weak_text_color(),
        };
        ui.painter()
            .vline(frame.left() + 2., top..=frame.bottom(), (3., color));
    }
}

fn preview_line(ui: &mut Ui, cell: &Cell, images: Option<(&Images, &[Source])>) {
    if let Some((first, rest)) = cell.spans.split_first() {
        match first.style {
            Style::Marker | Style::Task(_) => {
                ui.horizontal_top(|ui| {
                    ui.add_space(6.);
                    run(
                        ui,
                        std::slice::from_ref(first),
                        egui::Align::Min,
                        &mut Clicked::default(),
                    );
                    ui.vertical(|ui| {
                        show_content(ui, rest, images, egui::Align::Min, &mut Clicked::default());
                    });
                });
                return;
            }
            Style::Text {
                heading: Some(_), ..
            } => ui.add_space(4.),
            _ => {}
        }
    }
    show_cell(ui, cell, images, egui::Align::Min, &mut Clicked::default());
}

fn show_cell(
    ui: &mut Ui,
    cell: &Cell,
    images: Option<(&Images, &[Source])>,
    align: egui::Align,
    clicked: &mut Clicked,
) {
    show_content(ui, &cell.spans, images, align, clicked);
}

fn show_content(
    ui: &mut Ui,
    spans: &[Span],
    images: Option<(&Images, &[Source])>,
    align: egui::Align,
    clicked: &mut Clicked,
) {
    if spans
        .iter()
        .all(|s| s.link.is_none() && !matches!(s.style, Style::Image { .. }))
    {
        if !spans.is_empty() {
            run(ui, spans, align, clicked);
        }
        return;
    }
    wrapped_content(ui, spans, images, align, clicked);
}

fn wrapped_content(
    ui: &mut Ui,
    spans: &[Span],
    images: Option<(&Images, &[Source])>,
    align: egui::Align,
    clicked: &mut Clicked,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        for chunk in spans.chunk_by(|a, b| {
            a.link == b.link
                && !matches!(a.style, Style::Image { .. })
                && !matches!(b.style, Style::Image { .. })
        }) {
            let first = &chunk[0];
            let Style::Image { index, width } = first.style else {
                run(ui, chunk, align, clicked);
                continue;
            };
            if let Some((textures, sources)) = images
                && let Some(src) = index.and_then(|i| sources.get(i))
                && let Some(texture) = textures.texture(src)
            {
                let max = width
                    .map_or(f32::INFINITY, f32::from)
                    .min(ui.max_rect().width());
                let mut image = egui::Image::new(texture).max_width(max);
                if first.link.is_some() {
                    image = image.sense(egui::Sense::click());
                }
                let response = ui.add(image);
                if ui.is_rect_visible(response.rect) {
                    textures.visible(src, ui.ctx());
                }
                response.container_context_menu(|ui| {
                    if ui.add(kit::button("Copy image")).clicked() {
                        textures.copy(src, ui.ctx());
                        ui.close();
                    }
                    if let Some(Link::Web(url)) = &first.link {
                        copy_link(ui, url);
                    }
                });
                if let Some(Link::Web(link)) = &first.link {
                    if response.clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(link.to_string()));
                    }
                    response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(link.as_ref());
                } else if !first.text.is_empty() {
                    response.on_hover_text(&first.text);
                }
            } else {
                run(ui, chunk, align, clicked);
            }
        }
    });
}

fn copy_link(ui: &mut Ui, link: &str) {
    if ui.add(kit::button("Copy link address")).clicked() {
        ui.ctx().copy_text(link.to_owned());
        ui.close();
    }
}

#[derive(Clone, Copy)]
enum Markup {
    Clean,
    Diff,
}

impl Markup {
    fn current(ui: &Ui) -> Self {
        if ui.stack().has_class(edits::DIFF_BLOCK) {
            Self::Diff
        } else {
            Self::Clean
        }
    }
}

fn text_job(
    style: &egui::Style,
    markup: Markup,
    spans: &[Span],
    body_height: impl Fn() -> f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let append = |job: &mut egui::text::LayoutJob, span: RichText| {
        span.append_to(
            job,
            style,
            egui::FontSelection::Default,
            egui::Align::Center,
        );
    };
    for span in spans {
        let first_section = job.sections.len();
        let mut text = RichText::new(&span.text);
        match span.style {
            Style::Text {
                strong,
                emphasis,
                heading,
                strike,
            } => {
                if strike {
                    text = text.strikethrough();
                }
                if let Some(level) = heading {
                    let scale = match level {
                        pulldown_cmark::HeadingLevel::H1 => 1.7,
                        pulldown_cmark::HeadingLevel::H2 => 1.4,
                        _ => 1.15,
                    };
                    text = text.strong().size(body_height() * scale);
                } else if strong {
                    text = text.strong();
                }
                if emphasis {
                    text = text.italics();
                }
            }
            Style::Marker => text = text.strong(),
            Style::Alert => text = text.strong().color(style.visuals.hyperlink_color),
            Style::Image { .. } => {
                text = if span.text.is_empty() {
                    RichText::new("Image").weak()
                } else {
                    text.weak().italics()
                }
            }
            Style::Code => text = text.code(),
            Style::Task(done) => {
                if let Some((icon, font)) =
                    crate::ui::kit::phosphor_icon(if done { "check" } else { "square" })
                {
                    append(&mut job, RichText::new(icon.to_string()).font(font));
                    text = RichText::new(" ");
                }
            }
        }
        if let Some(kind) = span.revision {
            let removed = kind == crate::diff::LineKind::Removed;
            let color = match (style.visuals.dark_mode, removed) {
                (true, true) => egui::Color32::from_rgb(255, 142, 148),
                (true, false) => egui::Color32::from_rgb(109, 221, 164),
                (false, true) => egui::Color32::from_rgb(171, 32, 54),
                (false, false) => egui::Color32::from_rgb(0, 109, 68),
            };
            text = if removed {
                text.strikethrough()
            } else {
                text.underline()
            }
            .color(color);
        }
        let offset = job.text.len();
        let start = job.sections.len();
        append(&mut job, text);
        if matches!(markup, Markup::Diff)
            && let Some(edits) = &span.edits
        {
            edits::highlight(style, &mut job, start, offset, edits.kind, &edits.bytes);
        }
        for section in &mut job.sections[first_section..] {
            let format = &mut section.format;
            format.line_height = Some(format.font_id.size * 1.45);
            // egui's strong() changes color only. Enlarge the glyphs while keeping
            // the uniform line height required for cached paragraph reflow.
            if matches!(
                span.style,
                Style::Text {
                    strong: true,
                    heading: None,
                    ..
                }
            ) {
                format.font_id.size *= 1.1;
            }
        }
    }
    job
}

fn run(ui: &mut Ui, spans: &[Span], align: egui::Align, clicked: &mut Clicked) {
    let job = text_job(ui.style(), Markup::current(ui), spans, || {
        ui.text_style_height(&egui::TextStyle::Body)
    });
    let link = spans[0].link.as_ref();
    if let Some((prefix, rest)) = split_overlong_run(ui, &job) {
        paint_run(ui, prefix, link, align, clicked);
        paint_run(ui, rest, link, align, clicked);
    } else {
        paint_run(ui, job, link, align, clicked);
    }
}

// epaint 0.37 can apply a label's first-row indent again on a later row
// with no word boundary. It inserts an empty row and shifts the next glyphs
// left of the paragraph. Start a fresh label at that word so only its first
// row has to clear the preceding text.
fn split_overlong_run(
    ui: &Ui,
    job: &egui::text::LayoutJob,
) -> Option<(egui::text::LayoutJob, egui::text::LayoutJob)> {
    let width = ui.available_width();
    let indent = width - ui.available_size_before_wrap().x;
    if !ui.layout().main_wrap() || !width.is_finite() || indent <= 0. {
        return None;
    }
    let mut probe = job.clone();
    probe.wrap.max_width = width;
    probe.first_row_min_height = ui.cursor().height();
    probe.sections.first_mut()?.leading_space = indent;
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(probe));
    let empty = galley.rows.iter().position(|row| row.glyphs.is_empty())?;
    if empty == 0 || galley.rows[empty].ends_with_newline {
        return None;
    }
    let chars = galley.rows[..empty]
        .iter()
        .map(|row| row.char_count_including_newline().0)
        .sum();
    let (at, _) = job.text.char_indices().nth(chars)?;
    let mut prefix = egui::text::LayoutJob::default();
    let mut rest = egui::text::LayoutJob::default();
    for section in &job.sections {
        let start = section.byte_range.start.0;
        let end = section.byte_range.end.0;
        if start < at {
            prefix.append(&job.text[start..end.min(at)], 0., section.format.clone());
        }
        if at < end {
            rest.append(&job.text[start.max(at)..end], 0., section.format.clone());
        }
    }
    Some((prefix, rest))
}

fn changed_link(
    ui: &mut Ui,
    mut job: egui::text::LayoutJob,
    change: &crate::shell::markdown::UrlChange,
) {
    let accent = ui.visuals().warn_fg_color;
    for section in &mut job.sections {
        section.format.background = accent.gamma_multiply(0.22);
        if section.format.underline.is_empty() {
            section.format.underline = egui::Stroke::new(1.5, accent);
        }
    }
    let response = if let Some(url) = change.web_target() {
        let response = ui.link(job);
        if response.clicked_with_open_in_background() || response.clicked() {
            ui.open_url(egui::OpenUrl {
                url: url.to_owned(),
                new_tab: response.clicked_with_open_in_background(),
            });
        }
        response.context_menu(|ui| copy_link(ui, url));
        response
    } else {
        ui.add(egui::Label::new(job).wrap())
    };
    crate::ui::copy_menu::selectable_tooltip(&response).show(|ui| {
        ui.set_max_width(460.);
        ui.horizontal(|ui| {
            if let Some((glyph, font)) = kit::phosphor_icon("link") {
                ui.label(RichText::new(glyph).font(font).color(accent));
            }
            ui.strong("Link destination changed");
        });
        let mut copy = super::view::CopyLabels::new(ui, "link-destinations");
        for (label, tip, url, kind, ranges) in [
            (
                "Before",
                "Copy Before URL",
                &change.before,
                crate::diff::LineKind::Removed,
                &change.removed,
            ),
            (
                "After",
                "Copy After URL",
                &change.after,
                crate::diff::LineKind::Added,
                &change.added,
            ),
        ] {
            ui.label(RichText::new(label).small());
            if url.is_empty() {
                ui.weak("No destination");
            } else {
                let mut line = egui::text::LayoutJob::simple(
                    url.to_string(),
                    egui::TextStyle::Monospace.resolve(ui.style()),
                    ui.visuals().strong_text_color(),
                    ui.available_width(),
                );
                edits::highlight(ui.style(), &mut line, 0, 0, kind, ranges);
                copy.destination(ui, line, tip);
            }
        }
        copy.feedback(ui);
    });
}

fn paint_run(
    ui: &mut Ui,
    job: egui::text::LayoutJob,
    link: Option<&Link>,
    align: egui::Align,
    clicked: &mut Clicked,
) {
    match link {
        Some(Link::Web(link)) if clicked.answer && link.starts_with("https://github.com/") => {
            let mut job = job;
            for section in &mut job.sections {
                section.format.color = ui.visuals().hyperlink_color;
            }
            let response = ui.link(job).on_hover_text(link.as_ref());
            if response.clicked() || response.middle_clicked() {
                let new_tab = response.middle_clicked() || ui.input(|i| i.modifiers.command);
                crate::ui::ai::follow_github(ui.ctx(), link, new_tab.into());
            }
            response.context_menu(|ui| {
                if ui.add(kit::button("Open in browser")).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(link.to_string()));
                    ui.close();
                }
                copy_link(ui, link);
            });
        }
        Some(Link::Web(link)) => {
            ui.hyperlink_to(job, link.as_ref())
                .context_menu(|ui| copy_link(ui, link));
        }
        Some(Link::Changed(change)) => changed_link(ui, job, change),
        Some(Link::Citation(target)) => {
            if ui.link(job).on_hover_text(&target.address).clicked() {
                clicked.line = Some(Arc::clone(target));
            }
        }
        None => {
            menu::label(ui, egui::Label::new(job).wrap().halign(align));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_link_copy(
        frame: &impl Fn(Vec<egui::Event>) -> egui::FullOutput,
        hovered: &egui::FullOutput,
        url: &str,
    ) {
        use egui::{Event, OutputCommand, Shape};
        let center = |output: &egui::FullOutput, text: &str| {
            output.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == text => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
        };
        let copy = kit::phosphor_icon("copy").unwrap().0.to_string();
        assert!(
            center(hovered, &copy).is_none(),
            "copy stays hidden until URL hover"
        );
        for value in ["https://example.org/old", url] {
            let inside = center(hovered, value).unwrap();
            frame(vec![Event::PointerMoved(inside)]);
            for _ in 0..20 {
                frame(vec![]);
            }
            let output = frame(vec![]);
            assert_eq!(center(&output, value), Some(inside), "URL stays in place");
            let pos = center(&output, &copy).expect("hover reveals copy beside URL");
            assert!(pos.x > inside.x && (pos.y - inside.y).abs() < 6.);
            assert_eq!(
                output
                    .shapes
                    .iter()
                    .filter(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == copy))
                    .count(),
                1
            );
            let button = |pressed| Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos)]);
            frame(vec![button(true)]);
            let out = frame(vec![button(false)]);
            assert!(
                out.platform_output
                    .commands
                    .iter()
                    .any(|cmd| matches!(cmd, OutputCommand::CopyText(s) if s == value))
            );
            assert!(
                !out.platform_output
                    .commands
                    .iter()
                    .any(|cmd| matches!(cmd, OutputCommand::OpenUrl(_)))
            );
        }
        frame(vec![Event::PointerMoved(egui::pos2(900., 900.))]);
        for _ in 0..30 {
            frame(vec![]);
        }
        assert!(center(&frame(vec![]), url).is_none());
    }

    #[test]
    fn changed_link_opens_only_the_allowed_after_url() {
        use egui::{Event, OutputCommand, PointerButton, Shape};
        for (url, expected) in [
            ("https://example.org/new", Some("https://example.org/new")),
            ("../new", None),
            ("file:///new", None),
        ] {
            let old = Document::parse("[guide](https://example.org/old)");
            let new = Document::parse(&format!("[guide]({url})"));
            let Some(edits::Revision::Prose(cells)) =
                edits::Revision::merge(&old.0[0], &new.0[0], std::iter::empty())
            else {
                panic!("expected a tracked link");
            };
            let ctx = egui::Context::default();
            kit::install_fonts(&ctx);
            let frame = |events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        show_cell(
                            ui,
                            &cells[0],
                            None,
                            egui::Align::Min,
                            &mut Clicked::default(),
                        );
                    },
                );
                output.textures_delta.clear();
                output
            };
            let first = frame(vec![]);
            let pos = first
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Text(t) if t.galley.text() == "guide" => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .unwrap();
            let shows = |output: &egui::FullOutput, value: &str| {
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == value))
            };
            assert!(!shows(&first, url));
            frame(vec![Event::PointerMoved(pos)]);
            // Advance past the hover delay and tooltip fade without sleeping.
            for _ in 0..60 {
                frame(vec![]);
            }
            let hovered = frame(vec![]);
            assert!(shows(&hovered, "Link destination changed"));
            assert!(shows(&hovered, "https://example.org/old"));
            assert!(shows(&hovered, url));
            check_link_copy(&frame, &hovered, url);
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let out = frame(vec![Event::PointerMoved(pos), button(true), button(false)]);
            let opened = out
                .platform_output
                .commands
                .iter()
                .find_map(|cmd| match cmd {
                    OutputCommand::OpenUrl(target) => Some(target.url.as_str()),
                    _ => None,
                });
            assert_eq!(opened, expected);
        }
    }

    #[test]
    fn chat_path_after_a_link_wraps_inside_the_answer() {
        let doc = Document::parse(
            "In [PR #385](https://github.com/LaunchPlatform/reviewable/pull/385), see (`reviewable-ai/src/installation.rs:44–50,67–105`).",
        );
        let ctx = egui::Context::default();
        for width in [240., 320., 520.] {
            let mut bounds = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.add_space(10.);
                ui.set_width(width);
                bounds = ui.max_rect();
                let mut rows = Rows::default();
                let _ = doc.show_answer(ui, Some((&mut rows, Reflow::Measure)));
            });
            output.textures_delta.clear();
            let mut rendered = String::new();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    for row in &text.galley.rows {
                        for glyph in &row.glyphs {
                            let x = text.pos.x + row.pos.x;
                            assert!(
                                x + glyph.pos.x >= bounds.left() - 1.
                                    && x + glyph.max_x() <= bounds.right() + 1.,
                                "glyph {:?} at {}..{} outside {bounds:?}",
                                glyph.chr,
                                x + glyph.pos.x,
                                x + glyph.max_x()
                            );
                            rendered.push(glyph.chr);
                        }
                    }
                }
            }
            assert_eq!(
                rendered,
                "In PR #385, see (reviewable-ai/src/installation.rs:44–50,67–105)."
            );
        }
    }

    #[test]
    fn quoted_tasks_keep_icon_metrics_and_emphasis_on_the_body_line() {
        let doc = Document::parse("> - [x] **Ready** now");
        let Block::Line(cell) = &doc.0[0] else {
            panic!("expected task")
        };
        let job = text_job(
            &egui::Style::default(),
            Markup::Clean,
            &cell.spans,
            || unreachable!(),
        );
        let icon = &job.sections[0].format;
        assert!(icon.line_height.is_some());
        let strong = &job.sections[job.sections.len() - 2].format;
        let body = &job.sections.last().unwrap().format;
        assert!(strong.font_id.size > body.font_id.size);
        assert_eq!(strong.line_height, body.line_height);
    }

    #[test]
    fn quote_bar_spans_paragraphs_and_bullets_but_stops_between_quotes() {
        let doc = Document::parse(
            "> **Review**\n>\n> - first\n> - second\n>\n> End\n\n> Separate\n>\n> > Nested\n>\n> Back",
        );
        let ctx = egui::Context::default();
        for chat in [false, true] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.spacing_mut().item_spacing.y = 8.;
                let mut rows = Rows::default();
                let _ = doc.show_answer(ui, chat.then_some((&mut rows, Reflow::Measure)));
            });
            output.textures_delta.clear();
            let mut bars = Vec::<(f32, f32)>::new();
            for shape in output.shapes {
                if let egui::Shape::LineSegment { points: [a, b], .. } = shape.shape
                    && (a.x - b.x).abs() < f32::EPSILON
                {
                    if let Some(last) = bars.last_mut()
                        && a.y <= last.1
                    {
                        last.1 = last.1.max(b.y);
                    } else {
                        bars.push((a.y, b.y));
                    }
                }
            }
            assert_eq!(bars.len(), 4, "{bars:?}");
            assert!(bars[0].1 - bars[0].0 > 3. * (bars[1].1 - bars[1].0));
        }
    }

    #[test]
    fn scrolled_preview_matches_fresh_layout_after_reflow() {
        use egui::{Pos2, Rect, Shape, vec2};
        let source = format!(
            "{}| Name | Description |\n| --- | --- |\n{}\nLast paragraph",
            "A **wrapped** paragraph with a link to [the docs](https://example.org).\n\n"
                .repeat(12),
            "| Test | Some more words to wrap in narrow columns |\n".repeat(20),
        );
        let doc = Markdown::parse(&source);
        let ctx = egui::Context::default();
        let paint = |layout: &mut Layout, width, size, offset| {
            let mut extent = 0.;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 220.))),
                    ..Default::default()
                },
                |ui| {
                    extent = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(offset)
                        .show(ui, |ui| {
                            doc.show_preview(
                                ui,
                                &Images::default(),
                                size,
                                &menu::Selection::default(),
                                layout,
                            );
                        })
                        .content_size
                        .y;
                },
            );
            output.textures_delta.clear();
            let text = output
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    Shape::Text(t) => Some((t.pos, t.galley.text().to_owned())),
                    _ => None,
                })
                .collect::<Vec<_>>();
            (extent, text)
        };
        let mut layout = Layout::default();
        for (width, size) in [(650., 16.), (320., 16.), (320., 21.)] {
            let (height, _) = paint(&mut layout, width, size, 0.);
            let offset = height - 220.;
            let cached = paint(&mut layout, width, size, offset);
            assert!(cached.1.iter().any(|(_, text)| text == "Last paragraph"));
            assert_eq!(cached, paint(&mut Layout::default(), width, size, offset));
        }
    }

    #[test]
    fn malformed_html_does_not_turn_following_blocks_into_links() {
        let doc = Document::parse(
            "<a href=\"https://example.org\">click\n\n# Heading\n\n<div><b>one</b> <i>two</i></div>",
        );
        let [Block::Line(first), Block::Line(heading), Block::Line(words)] = &doc.0[..] else {
            panic!("expected three paragraphs");
        };
        assert_eq!(
            first.spans[0].link,
            Some(Link::Web(Arc::from("https://example.org")))
        );
        assert_eq!(heading.spans[0].link, None);
        assert_eq!(
            words
                .spans
                .iter()
                .map(|span| span.text.as_str())
                .collect::<String>(),
            "one two"
        );
    }

    #[test]
    fn readme_html_images_reach_the_same_resolver_as_markdown() {
        let mut targets = Vec::new();
        let doc = Document::with_images(
            r#"<img src="docs/reviewable-demo.gif" alt="Reviewable demo" width="1280">

<!-- <img src="hidden"> -->
<p align="center"><IMG alt='Badge' src="status.png?a=1&amp;b=2"></p>

![Logo](logo.png)"#,
            |url| {
                targets.push(url.to_owned());
                Some(targets.len() - 1)
            },
            &AtomicBool::new(false),
            &mut DiagramBudget::default(),
        );
        assert_eq!(
            targets,
            ["docs/reviewable-demo.gif", "status.png?a=1&b=2", "logo.png"]
        );
        assert!(matches!(&doc.0[0], Block::Line(c) if c.spans[0].text == "Reviewable demo"));
    }

    #[test]
    fn a_description_gets_more_space_than_a_count() {
        let doc = Markdown::parse(
            "| ID | Description |\n| -- | -- |\n| 7 | A description with several words and room to breathe. |",
        );
        let mut output = egui::Context::default().run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 300.),
                )),
                ..Default::default()
            },
            |ui| doc.show(ui, &Images::default()),
        );
        output.textures_delta.clear();
        let description = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with("A description") => Some(t),
                _ => None,
            })
            .unwrap();
        assert!(
            description.pos.x < 240.,
            "half the table wasted on a single digit at {:?}",
            description.pos
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn copy_fades_in_only_over_its_block_and_preserves_line_endings() {
        use egui::{Event, OutputCommand, PointerButton, Shape};
        let source = "fn main() {\r\n    let x = 42;\r\n}\r\n";
        let doc = Markdown::parse(&format!(
            "```rust ignore\r\n{source}```\r\n\r\n    unrelated"
        ));
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let glyph = crate::ui::kit::phosphor_icon("copy").unwrap().0.to_string();
        let frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500., 400.),
                    )),
                    ..Default::default()
                },
                |ui| doc.show(ui, &Images::default()),
            );
            output.textures_delta.clear();
            output
        };
        let buttons = |out: &egui::FullOutput| {
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == glyph => {
                        Some(t.pos + t.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let idle = frame(vec![]);
        assert_eq!(buttons(&idle), Vec::<egui::Pos2>::new());
        let code = idle
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().starts_with("fn main") => Some(t),
                _ => None,
            })
            .unwrap();
        assert!(
            code.galley
                .job
                .sections
                .windows(2)
                .any(|pair| pair[0].format.color != pair[1].format.color)
        );
        frame(vec![Event::PointerMoved(code.pos + egui::vec2(4., 4.))]);
        let visible = buttons(&frame(vec![]));
        assert_eq!(visible.len(), 1);
        let pos = visible[0];
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let out = frame(vec![Event::PointerMoved(pos), button(true), button(false)]);
        assert!(
            out.platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, OutputCommand::CopyText(text) if text == source))
        );
    }

    fn check_drag(
        frame: &impl Fn(Vec<egui::Event>) -> egui::FullOutput,
        start: egui::Pos2,
        end: egui::Pos2,
        expected: &str,
    ) {
        use egui::{Event, OutputCommand, PointerButton};
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![Event::PointerMoved(start), button(start, true)]);
        frame(vec![Event::PointerMoved(end)]);
        frame(vec![button(end, false)]);
        let copied = frame(vec![Event::Copy]);
        let texts: Vec<_> = copied
            .platform_output
            .commands
            .iter()
            .filter_map(|cmd| {
                if let OutputCommand::CopyText(text) = cmd {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(texts, [expected]);
    }

    fn check_menu(
        frame: &impl Fn(Vec<egui::Event>) -> egui::FullOutput,
        pos: egui::Pos2,
        expected: &str,
    ) {
        use egui::{Event, OutputCommand, PointerButton, Shape};
        let click = |pos, button| {
            let event = |pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), event(true)]);
            frame(vec![event(false)])
        };
        click(pos, PointerButton::Secondary);
        let menu = frame(vec![]);
        let item = |name: &str| {
            menu.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == name => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                _ => None,
            })
        };
        assert!(
            item(crate::ui::kit::menu_text("file-code", "Copy Mermaid source").as_str()).is_some(),
            "missing source action"
        );
        let copied = click(
            item(crate::ui::kit::menu_text("copy", "Copy").as_str())
                .expect("missing selection action"),
            PointerButton::Primary,
        );
        assert!(
            copied
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, OutputCommand::CopyText(text) if text == expected)),
            "expected {expected}"
        );
    }

    #[test]
    fn mermaid_drag_copies_rendered_text_without_the_fence_or_neighboring_labels() {
        use egui::Shape;
        for (source, label) in [
            ("flowchart LR\nA[Select file] --> B[Read]", "Select file"),
            ("flowchart LR\nA -->|Cached| B", "Cached"),
            ("sequenceDiagram\nAlice->>Bob: Read file", "Read file"),
            ("sequenceDiagram\nAlice->>Bob: Read file", "Alice"),
            ("classDiagram\nReview *-- Comment : contains", "Review"),
        ] {
            let doc = Document::parse(&format!("```mermaid\n{source}\n```"));
            let ctx = egui::Context::default();
            crate::ui::kit::install_fonts(&ctx);
            let frame = |events| {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| doc.show_body(ui),
                );
                out.textures_delta.clear();
                out
            };
            let out = frame(vec![]);
            let text = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == label => Some(t),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label} in {source}"));
            let bounds = text.galley.rect.translate(text.pos.to_vec2());
            let start = bounds.shrink(0.5).left_center();
            let end = bounds.shrink(0.5).right_center();
            check_drag(&frame, start, end, label);
            if label == "Select file" {
                // A reverse drag should also be able to copy a single word.
                let cursor = text.galley.pos_from_cursor(egui::text::CCursor::new(7));
                check_drag(&frame, end, text.pos + cursor.center().to_vec2(), "file");
            }

            let expected = if label == "Select file" {
                "file"
            } else {
                label
            };
            check_menu(&frame, bounds.right_center() - egui::vec2(3., 0.), expected);
        }
    }

    // Derive the drag from the rendered chart and the SVG axis, independently
    // of any horizontal egui text laid over the image.
    #[test]
    fn vertical_axis_drag_copies_the_rotated_label() {
        use egui::Shape;
        let source = include_str!("../../../docs/mermaid/xychart.mmd");
        let doc = Document::parse(&format!("```mermaid\n{source}\n```"));
        let [Block::Diagram(diagram)] = &doc.0[..] else {
            panic!("missing chart")
        };
        let Drawing::Chart(chart) = &diagram.drawing else {
            panic!("expected raster chart")
        };
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Dark);
        let frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| doc.show_body(ui),
            );
            out.textures_delta.clear();
            out
        };
        let out = frame(vec![]);
        let image = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    Some(m.calc_bounds())
                }
                _ => None,
            })
            .unwrap();
        let axis = chart
            .dark
            .labels
            .iter()
            .find(|l| l.text == "Count")
            .unwrap();
        let bounds = axis.bounds.translate(image.min.to_vec2());
        assert!(bounds.height() > bounds.width(), "{bounds:?}");
        let start = bounds.shrink(1.).center_bottom();
        let end = bounds.shrink(1.).center_top();
        check_drag(&frame, start, end, "Count");
        // The C is at the bottom. Both drag directions must give reading order.
        let middle = start.lerp(end, 0.45);
        check_drag(&frame, start, middle, "Co");
        check_drag(&frame, end, middle, "unt");
        check_menu(&frame, end + egui::vec2(0., 3.), "unt");
    }

    #[test]
    fn mermaid_toolbar_toggles_one_chart_and_copies_its_exact_source() {
        check_toolbar("flowchart LR\n  A[Select] --> B[Read]\n");
    }

    #[test]
    fn sequence_toolbar_preserves_comments_indentation_and_line_endings() {
        check_toolbar("sequenceDiagram\r\n  %% begin\r\n  A->>B: Select\r\n");
    }

    #[test]
    fn class_diagrams_use_the_mermaid_toolbar_and_keep_original_source() {
        let input = "classDiagram\n  Review *-- Comment : contains\n";
        let doc = Document::parse(&format!("```mermaid\n{input}```"));
        let [Block::Diagram(chart)] = &doc.0[..] else {
            panic!("class diagram was left as plain code");
        };
        assert_eq!(chart.source, input);
        check_toolbar(input);
    }

    fn position(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        out.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == label => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            _ => None,
        })
    }

    fn check_toolbar(source: &str) {
        use egui::{Event, OutputCommand, PointerButton};
        let displayed = source.trim_end().replace("\r\n", "\n");
        let doc = Markdown::parse(&format!(
            "```mermaid\n{source}```\n\n```mermaid\ngraph TD\nC[Other] --> D\n```"
        ));
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let uploads = std::cell::Cell::new(0);
        let frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    doc.show(ui, &Images::default());
                },
            );
            uploads.set(
                uploads.get()
                    + out
                        .textures_delta
                        .set
                        .iter()
                        .filter(|(id, _)| **id != egui::TextureId::default())
                        .count(),
            );
            out.textures_delta.clear();
            out
        };
        let icon = |name| crate::ui::kit::phosphor_icon(name).unwrap().0.to_string();
        let click = |out: &egui::FullOutput, name| {
            let pos = position(out, &icon(name)).expect("visible Mermaid action");
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![Event::PointerMoved(pos), button(true), button(false)])
        };
        let initial = frame(vec![]);
        let chart = source.starts_with("class");
        if chart {
            assert_eq!(uploads.get(), 1);
            frame(vec![]);
            assert_eq!(uploads.get(), 1);
        }
        assert!(position(&initial, &icon("code")).is_none());
        assert!(position(&initial, &icon("copy")).is_none());
        let title = ["Class diagram", "Sequence diagram", "Flowchart"]
            .iter()
            .find_map(|label| position(&initial, label))
            .expect("visible diagram title");
        frame(vec![Event::PointerMoved(title)]);
        let hovered = frame(vec![]);
        click(&hovered, "code");
        let code = frame(vec![]);
        assert!(position(&code, &displayed).is_some());
        assert!(
            position(
                &code,
                if source.starts_with("sequence") {
                    "1\n2\n3"
                } else {
                    "1\n2"
                }
            )
            .is_some()
        );
        assert!(position(&code, "Select").is_none());
        assert!(position(&code, "Other").is_some());
        let copied = click(&code, "copy");
        assert!(
            copied
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, OutputCommand::CopyText(text) if text == source))
        );
        let feedback = frame(vec![]);
        assert!(position(&feedback, &icon("check")).is_some());
        click(&feedback, "eye");
        let restored = frame(vec![]);
        if chart {
            assert_eq!(uploads.get(), 1);
            assert!(restored.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default())));
            ctx.set_theme(egui::Theme::Light);
            frame(vec![]);
            frame(vec![]);
            assert_eq!(uploads.get(), 2);
        } else {
            assert!(position(&restored, "Select").is_some());
        }
        assert!(position(&restored, &displayed).is_none());
    }

    #[test]
    fn ai_reply_mermaid_warning_keeps_source_and_skips_valid_diagrams_and_code() {
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let edge = "a[Read] --> b[Check]";
        for (language, source, expected, warns) in [
            ("mermaid", edge, edge, true),
            (
                "Mermaid",
                "flowchart LR\nA -->",
                "flowchart LR\nA -->",
                true,
            ),
            ("text", edge, edge, false),
            ("", edge, edge, false),
            (
                "mermaid",
                "flowchart TD\na[Read] --> b[Check]",
                "Read",
                false,
            ),
        ] {
            let fence = format!("```{language}\n{source}\n```");
            let doc = Document::ai_reply(&fence, &AtomicBool::new(false), |_| None);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| doc.show_body(ui));
            let visible = position(&output, expected).is_some();
            let warned = output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text().contains("Could not render Mermaid"))
            });
            output.drop_without_applying_deltas();
            assert!(visible, "{fence}");
            assert_eq!(warned, warns, "{fence}");
        }
    }

    #[test]
    fn unsupported_mermaid_and_non_mermaid_fences_preserve_the_code() {
        for (language, source) in [
            ("text", "flowchart LR\nA --> B"),
            ("", "graph TD\nA --> B"),
            ("mermaid", "sequenceDiagram\nA->>B: Hello\nloop missing end"),
            ("mermaid", "flowchart LR\nA -->"),
            (
                "mermaid",
                "flowchart LR\nA --> B\nsubgraph unclosed\nC --> D",
            ),
            (
                "mermaid",
                &format!("graph TD\nA[{}] --> B", "y\\n".repeat(2_000)),
            ),
            ("mermaid", &format!("graph TD\n{}", "A --> B\n".repeat(500))),
        ] {
            let doc = Document::parse(&format!("```{language}\n{source}\n```"));
            let [Block::Line(cell)] = doc.0.as_slice() else {
                panic!("expected the entire code block for {language}");
            };
            assert!(cell.spans.iter().all(|s| s.style == Style::Code));
            let text: String = cell.spans.iter().map(|s| s.text.as_str()).collect();
            assert_eq!(text, format!("{source}\n"));
        }
    }
    #[test]
    fn mermaid_flowchart_paints_labels_left_to_right_instead_of_source() {
        let doc = Markdown::parse(
            "```mermaid\nflowchart LR\n  A[Select file] --> B[Read pinned local Git blobs]\n```",
        );
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            doc.show(ui, &Images::default());
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => Some((t.galley.text(), t.pos.x)),
                _ => None,
            })
            .collect();
        let valid = labels.windows(2).any(|pair| matches!(pair, [("Select file", a), ("Read pinned local Git blobs", b)] if a < b))
            && !labels.iter().any(|(label, _)| label.contains("flowchart LR"));
        let actual = format!("{labels:?}");
        output.drop_without_applying_deltas();
        assert!(valid, "{actual}");
    }

    #[test]
    fn sparse_tables_fall_back_to_plain_text() {
        let source = format!("| A | B | C |\n| - | - | - |\n{}", "| one |\n".repeat(400));
        let doc = Markdown::parse(&source);
        assert!(matches!(doc.document.0.as_slice(), [Block::Plain(_)]));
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

#[cfg(test)]
#[path = "../../../experiments/resize/widget.rs"]
mod resize_experiment;
