//! Phosphor icon font install and icon buttons.

use iconflow::Pack;
use iconflow::Size;
use iconflow::Style;
use iconflow::fonts;
use iconflow::try_icon;

pub(super) fn install_icon_fonts(ctx: &egui::Context) {
    let mut definitions = egui::FontDefinitions::default();
    let fallback_fonts: Vec<String> = definitions.font_data.keys().cloned().collect();
    for font in fonts() {
        definitions.font_data.insert(
            font.family.to_string(),
            std::sync::Arc::new(egui::FontData::from_static(font.bytes)),
        );
        let family = definitions
            .families
            .entry(egui::FontFamily::Name(font.family.into()))
            .or_default();
        family.insert(0, font.family.to_string());
        for fallback in &fallback_fonts {
            if fallback != font.family {
                family.push(fallback.clone());
            }
        }
    }
    crate::ui::file_icons::install_file_icon_font(&mut definitions);
    ctx.set_fonts(definitions);
}

pub(in crate::ui) fn icon_button(ui: &mut egui::Ui, name: &str, tip: &str) -> egui::Response {
    match phosphor_icon(name) {
        Some((glyph, font)) => ui
            .add(egui::Button::new(
                egui::RichText::new(glyph.to_string()).font(font),
            ))
            .on_hover_text(tip),
        None => ui.button(name).on_hover_text(tip),
    }
}

pub(in crate::ui) fn phosphor_icon(name: &str) -> Option<(char, egui::FontId)> {
    let icon = try_icon(Pack::Phosphor, name, Style::Regular, Size::Regular).ok()?;
    let glyph = char::from_u32(icon.codepoint)?;
    Some((
        glyph,
        egui::FontId::new(16.0, egui::FontFamily::Name(icon.family.into())),
    ))
}
