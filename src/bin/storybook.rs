//! Component stories. No repository and no review shell.
//!
//! The stories live in `reviewable::ui::stories`. This binary only opens the window.

fn main() -> eframe::Result {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Storybook")
            .with_inner_size([960.0, 780.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Storybook",
        native_options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            reviewable::ui::kit::install_fonts(&cc.egui_ctx);
            Ok(Box::new(reviewable::ui::stories::Browser::default()))
        }),
    )
}
