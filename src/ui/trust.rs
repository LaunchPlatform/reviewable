//! The first-open banner. Names from the files until the project is trusted.

use super::kit::phosphor_icon;

pub(in crate::ui) enum TrustBannerEvent {
    None,
    Trust,
    Syntax,
}

pub(in crate::ui) const BANNER_TITLE: &str = "Trust this project?";

pub(in crate::ui) fn banner_body() -> &'static str {
    "Names and modules come from the files as written. Trusting this project also resolves imports, types, and macros. Build scripts and procedural macros stay off."
}

pub(in crate::ui) fn show(ui: &mut egui::Ui) -> TrustBannerEvent {
    let mut event = TrustBannerEvent::None;
    let fill = ui.visuals().extreme_bg_color;
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some((glyph, font)) = phosphor_icon("shield-warning") {
                    ui.label(egui::RichText::new(glyph.to_string()).font(font));
                }
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(BANNER_TITLE).strong());
                    ui.label(banner_body());
                });
                if ui.button("Trust project").clicked() {
                    event = TrustBannerEvent::Trust;
                }
                if ui.button("Names only").clicked() {
                    event = TrustBannerEvent::Syntax;
                }
            });
        });
    event
}

#[cfg(test)]
mod tests {
    #[test]
    fn banner_explains_what_trust_adds() {
        let body = super::banner_body();
        assert!(body.contains("imports"));
        assert!(body.contains("macros"));
        assert!(!body.to_lowercase().contains("rust-analyzer"));
        assert!(!body.to_lowercase().contains("parser"));
        assert!(!body.to_lowercase().contains("untrusted"));
    }
}
