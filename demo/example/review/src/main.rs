impl eframe::App for DemoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ctx, |ui| {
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
    let _pressed = ui.button(title).clicked();
    ui.label(hint);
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
