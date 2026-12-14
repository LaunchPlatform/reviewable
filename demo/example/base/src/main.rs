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
}

fn body(ui: &mut egui::Ui) {
    let hint = "Tree";
    row(ui, "Files", hint);
}

fn row(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.label(title);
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

fn notes(ui: &mut egui::Ui) {
    ui.label("Saved");
    ui.label("Draft");
    ui.label("Reply");
    ui.label("Quote");
    ui.label("Link");
    ui.label("Code");
    ui.label("List");
    ui.label("Task");
    ui.label("Fold");
    ui.label("Rule");
    ui.label("Mark");
    ui.label("Star");
    ui.label("Flag");
    ui.label("Pin");
    ui.label("Clip");
    ui.label("Note");
    ui.label("Line");
    ui.label("Span");
    ui.label("Word");
    ui.label("Name");
    ui.label("Kind");
    ui.label("Path");
    ui.label("Blob");
    ui.label("Tree");
    ui.label("Commit");
    ui.label("Parent");
    ui.label("Author");
    ui.label("Date");
    ui.label("Subject");
    ui.label("Body");
    ui.label("File");
    ui.label("Hunk");
    ui.label("Side");
    ui.label("Base");
    ui.label("Head");
    ui.label("Index");
}
