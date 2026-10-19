mod diff;
mod git;
mod graph;
mod highlight;
mod index_files;
mod shell;
mod symbols;
mod ui;

fn main() -> eframe::Result {
    let path = std::env::args().nth(1);
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Reviewable")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([880.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Reviewable",
        native_options,
        Box::new(move |_cc| Ok(Box::new(ui::ReviewApp::new(path)))),
    )
}
