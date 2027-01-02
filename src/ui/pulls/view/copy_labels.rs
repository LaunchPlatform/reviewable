//! Hover copy controls for PR headers and Markdown link destinations.
use crate::ui::kit;
use egui::{FontId, Rect, RichText, Ui, text::LayoutJob};
use std::sync::Arc;

#[derive(Clone)]
struct Confirmation {
    source: egui::Id,
    start: f64,
    message: Option<String>,
}

pub(in crate::ui) struct CopyLabels {
    id: egui::Id,
    now: f64,
    last: Option<Confirmation>,
}

impl CopyLabels {
    pub(in crate::ui) fn new(ui: &Ui, scope: impl std::hash::Hash + std::fmt::Debug) -> Self {
        let id = ui.make_persistent_id(("copy-labels", scope));
        let now = ui.input(|i| i.time);
        let last = ui.data(|d| d.get_temp::<Confirmation>(id));
        Self { id, now, last }
    }

    pub(in crate::ui) fn title(&mut self, ui: &mut Ui, title: &str, number: u64, font: FontId) {
        let value = number.to_string();
        let mut job = LayoutJob::default();
        job.append(
            title,
            0.,
            egui::TextFormat::simple(font.clone(), ui.visuals().strong_text_color()),
        );
        job.append(
            &format!(" #{value}"),
            0.,
            egui::TextFormat::simple(font, ui.visuals().weak_text_color()),
        );
        job.wrap.max_width = ui.available_width().max(1.);
        let galley = ui.painter().layout_job(job);
        let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
        // Only the number at the end of the final line should respond to hover.
        let Some(row) = galley.rows.last() else {
            return;
        };
        let mut number_rect = row.rect().translate(rect.min.to_vec2());
        if let Some(hash) = row.glyphs.iter().rfind(|g| g.chr == '#') {
            number_rect.min.x += hash.pos.x;
        }
        self.show(
            ui,
            response.id,
            galley,
            rect,
            number_rect,
            CopyValue::Number(&value),
        );
    }

    pub(in crate::ui) fn branch(&mut self, ui: &mut Ui, name: &str) {
        let color = ui.visuals().hyperlink_color;
        let mut label =
            LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(14.), color);
        let padding = 7.;
        let available = ui.max_rect().width() - 2. * padding;
        label.wrap = egui::text::TextWrapping::truncate_at_width(available.max(1.));
        let galley = ui.painter().layout_job(label);
        let size = egui::vec2(galley.size().x + 2. * padding, 24.);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, 6., color.gamma_multiply(0.13));
        self.show(ui, response.id, galley, rect, rect, CopyValue::Branch(name));
    }

    pub(in crate::ui::pulls) fn destination(
        &mut self,
        ui: &mut Ui,
        mut line: LayoutJob,
        tip: &str,
    ) {
        // Reserve the icon slot so the entire URL remains visible and selectable.
        line.wrap.max_width = (ui.available_width() - 24.).max(1.);
        let galley = ui.painter().layout_job(line);
        let size = egui::vec2(galley.size().x + 24., galley.size().y.max(20.));
        let (hover, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        let rect = Rect::from_min_size(hover.min, galley.size());
        self.show(
            ui,
            response.id,
            galley,
            rect,
            hover,
            CopyValue::Destination(tip),
        );
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        id: egui::Id,
        mut galley: Arc<egui::Galley>,
        rect: Rect,
        hover: Rect,
        value: CopyValue<'_>,
    ) {
        let (_, target) = hover.split_left_right_at_x((hover.right() - 24.).max(hover.left()));
        let actions = kit::HoverActions::for_rect(ui, hover);
        let mut overlay = ui.new_child(egui::UiBuilder::new().max_rect(target).layout(
            egui::Layout::centered_and_justified(egui::Direction::TopDown),
        ));
        let fade = actions.opacity(&overlay);
        let destination = matches!(value, CopyValue::Destination(_));
        if fade > 0. && !destination {
            let edge = target.left() + 3. - (rect.center().x - galley.size().x * 0.5);
            if let Some(row) = Arc::make_mut(&mut galley).rows.last_mut() {
                let mesh = &mut Arc::make_mut(&mut row.row).visuals.mesh;
                for vertex in &mut mesh.vertices {
                    let weight =
                        egui::remap_clamp(vertex.pos.x + row.pos.x, edge - 10. ..=edge, 0. ..=1.);
                    vertex.color = vertex.color.gamma_multiply(1. - weight * fade);
                }
            }
        }
        let mut text = egui::Label::new(Arc::clone(&galley));
        if destination {
            // A selectable label keeps the tooltip interactive before the button appears.
            text = text.selectable(true);
        }
        ui.place(rect, text);
        let tip = match value {
            CopyValue::Destination(tip) => tip,
            CopyValue::Branch(_) => "Copy branch name",
            CopyValue::Number(_) => "Copy PR number",
        };
        if fade <= 0. {
            // Keep the keyboard stop without laying out an invisible glyph or
            // letting a tap on the text activate the hidden copy button.
            let (_, response) =
                overlay.allocate_exact_size(target.size(), egui::Sense::focusable_noninteractive());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), tip)
            });
            return;
        }
        let age = self
            .last
            .as_ref()
            .filter(|c| c.source == id)
            .map_or(f64::INFINITY, |c| self.now - c.start);
        let checked = age < 1.2;
        let Some((glyph, mut font)) = kit::phosphor_icon(if checked { "check" } else { "copy" })
        else {
            return;
        };
        if checked {
            let t = kit::narrow_f32((age / 0.24).min(1.));
            font.size *= 1. + 0.22 * (std::f32::consts::PI * t).sin();
        }
        overlay.multiply_opacity(fade);
        let copy = egui::Button::new(RichText::new(glyph.to_string()).font(font)).frame(false);
        if kit::describe(overlay.add(copy), tip)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            let (text, message) = match value {
                CopyValue::Destination(_) => (galley.text(), None),
                CopyValue::Branch(name) => (name, Some(format!("Copied {name}"))),
                CopyValue::Number(n) => (n, Some(format!("Copied #{n}"))),
            };
            ui.ctx().copy_text(text.to_owned());
            let confirmation = Confirmation {
                source: id,
                start: self.now,
                message,
            };
            ui.data_mut(|d| d.insert_temp(self.id, confirmation.clone()));
            self.last = Some(confirmation);
        }
    }

    pub(in crate::ui) fn feedback(&self, ui: &Ui) {
        let Some(last) = &self.last else { return };
        let age = kit::narrow_f32(self.now - last.start);
        if age >= 2. {
            ui.data_mut(|d| d.remove::<Confirmation>(self.id));
            return;
        }
        if (0.25..1.8).contains(&age) {
            let next = if age < 1.2 { 1.2 } else { 1.8 };
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f32(next - age));
        } else {
            ui.ctx().request_repaint();
        }
        // In a tooltip the animated checkmark is enough.
        let Some(message) = &last.message else { return };
        let opacity = (age / 0.16).min((2. - age) / 0.2).clamp(0., 1.);
        let anchor = ui.clip_rect().intersect(ui.ctx().content_rect());
        let mut painter = ui
            .ctx()
            .layer_painter(egui::LayerId::new(egui::Order::Foreground, self.id));
        painter.set_opacity(opacity);
        let color = ui.visuals().strong_text_color();
        let mut job =
            LayoutJob::simple_singleline(message.clone(), FontId::proportional(14.), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width((anchor.width() - 60.).max(1.));
        let text = painter.layout_job(job);
        let center = anchor.center_bottom() - egui::vec2(0., 42. - 16. * (1. - opacity));
        let pill = Rect::from_center_size(center, text.size() + egui::vec2(32., 16.));
        painter.rect_filled(pill, 18., ui.visuals().window_fill);
        painter.rect_stroke(
            pill,
            18.,
            ui.visuals().window_stroke,
            egui::StrokeKind::Inside,
        );
        painter.galley(center - text.size() * 0.5, text, color);
    }
}

#[derive(Clone, Copy)]
enum CopyValue<'a> {
    Destination(&'a str),
    Branch(&'a str),
    Number(&'a str),
}

#[test]
fn keyboard_can_copy_a_branch_without_hover() {
    let ctx = egui::Context::default();
    kit::install_fonts(&ctx);
    let frame = |key| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| CopyLabels::new(ui, "keyboard").branch(ui, "feature/search"),
        );
        out.textures_delta.clear();
        out.platform_output.commands
    };
    let copied = |cmd: &egui::OutputCommand| matches!(cmd, egui::OutputCommand::CopyText(text) if text == "feature/search");
    assert!(!frame(egui::Key::Tab).iter().any(copied));
    assert!(frame(egui::Key::Enter).iter().any(copied));
}
