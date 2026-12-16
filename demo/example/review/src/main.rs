impl eframe::App for DemoApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show_inside(ui, |ui| {
            show(ui);
        });
    }
}

fn show(ui: &mut egui::Ui) {
    header(ui);
    body(ui);
}

fn header(ui: &mut egui::Ui) {
    let title = "Demo";
    ui.heading(title);
    row(ui, "Open", "Recent");
}

fn body(ui: &mut egui::Ui) {
    let hint = "Tree";
    row(ui, "Files", hint);
    row(ui, "Diff", hint);
}

fn row(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.label(title);
    let pressed = ui.button(title).clicked();
    ui.label(hint);
    // The chip shows the hint. Its `ui` and `title` are not this row's.
    ui.horizontal(|ui| {
        ui.label(hint);
        let title = hint;
        ui.label(egui::RichText::new(title).weak());
    });
    let padding = ui.spacing().button_padding;
    let available = ui.available_rect_before_wrap();
    let galley = egui::WidgetText::from(title).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        available.width(),
        egui::TextStyle::Button,
    );
    let desired = egui::vec2(
        (galley.size().x + 2.0 * padding.x).max(ui.spacing().interact_size.x),
        (galley.size().y + 2.0 * padding.y).max(ui.spacing().interact_size.y),
    );
    let (_, rect) = ui.allocate_space(desired);
    let response = ui.interact(rect, ui.make_persistent_id(title), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui
            .style()
            .interact_selectable(&response, response.hovered());
        if pressed || response.hovered() || response.has_focus() {
            ui.painter().rect(
                rect.expand(visuals.expansion),
                visuals.corner_radius,
                visuals.bg_fill,
                visuals.bg_stroke,
                egui::StrokeKind::Inside,
            );
        }
        let pos = egui::pos2(
            rect.left() + padding.x,
            response.rect.center().y - galley.size().y / 2.0,
        );
        let clip = rect.intersect(ui.clip_rect());
        ui.painter_at(clip)
            .galley(pos, galley, visuals.text_color());
    }
    if pressed || response.clicked() {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
}

struct DemoApp;

fn main() {
    let _ = eframe::run_native(
        theme::WINDOW,
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(DemoApp))),
    );
}

mod summary;
mod theme;

fn notes(ui: &mut egui::Ui) {
    for title in ["Saved", "Draft", "Reply", "Quote", "Link", "Code"] {
        paint_title(ui, title);
    }
    for title in ["Rail", "Lens", "Jump", "Mark", "Band", "Tail"] {
        paint_title(ui, title);
    }
}

fn paint_title(ui: &mut egui::Ui, title: &str) {
    let width = ui.available_width();
    let height = ui.spacing().interact_size.y;
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    if ui.is_rect_visible(rect) {
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            title,
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        );
    }
}
