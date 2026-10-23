//! Shared widget kit: the icon fonts and Phosphor glyphs every component draws with.
//!
//! The review window and the storybook both call [`install_fonts`] once, so a
//! component paints the same glyphs in either host.

use iconflow::Pack;
use iconflow::Size;
use iconflow::Style;
use iconflow::fonts;
use iconflow::try_icon;

/// Installs the Phosphor icon fonts and the file-type icon font on `ctx`.
pub fn install_fonts(ctx: &egui::Context) {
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
    super::file_icons::install_file_icon_font(&mut definitions);
    ctx.set_fonts(definitions);
}

/// A Phosphor glyph and its 16 pt font. `None` when the pack has no such icon.
pub fn phosphor_icon(name: &str) -> Option<(char, egui::FontId)> {
    let icon = try_icon(Pack::Phosphor, name, Style::Regular, Size::Regular).ok()?;
    let glyph = char::from_u32(icon.codepoint)?;
    Some((
        glyph,
        egui::FontId::new(16.0, egui::FontFamily::Name(icon.family.into())),
    ))
}

/// A button showing a Phosphor icon, or the icon name when the glyph is missing.
pub fn icon_button(ui: &mut egui::Ui, name: &str, tip: &str) -> egui::Response {
    match phosphor_icon(name) {
        Some((glyph, font)) => ui
            .add(egui::Button::new(
                egui::RichText::new(glyph.to_string()).font(font),
            ))
            .on_hover_text(tip),
        None => ui.button(name).on_hover_text(tip),
    }
}
