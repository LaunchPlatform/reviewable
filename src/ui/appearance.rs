//! Applies saved preferences to egui: theme, text styles, and the code face.

use std::sync::Arc;

use super::kit;
use crate::settings::LoadedFace;
use crate::settings::MONOSPACE_FONT;
use crate::settings::PROPORTIONAL_FONT;
use crate::settings::ThemeChoice;
use crate::settings::UserSettings;
use crate::settings::code_choices;
use crate::settings::interface_choices;
use crate::settings::resolve_id;

/// Code face and the row metrics that have to move with it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct CodeMetrics {
    pub(in crate::ui) size: f32,
    pub(in crate::ui) row_h: f32,
    pub(in crate::ui) deleted_lines_popup_height: u16,
    pub(in crate::ui) annotation_width: crate::settings::AnnotationWidth,
    pub(in crate::ui) symbol_hover_delay_ms: u16,
    pub(in crate::ui) gutter_w: f32,
    pub(in crate::ui) font: egui::FontId,
}

impl Default for CodeMetrics {
    fn default() -> Self {
        Self::from_settings(&UserSettings::default(), &[])
    }
}

impl CodeMetrics {
    pub(in crate::ui) fn from_settings(settings: &UserSettings, loaded: &[LoadedFace]) -> Self {
        let id = resolve_id(&settings.code_font, &code_choices(loaded), MONOSPACE_FONT);
        Self {
            size: settings.code_size,
            row_h: settings.row_height(),
            deleted_lines_popup_height: settings.deleted_lines_popup_height,
            annotation_width: settings.annotation_width,
            symbol_hover_delay_ms: settings.symbol_hover_delay_ms,
            gutter_w: settings.gutter_width(),
            font: egui::FontId::new(settings.code_size, family_for(&id)),
        }
    }
}

pub(in crate::ui) fn interface_font(
    settings: &UserSettings,
    loaded: &[LoadedFace],
) -> egui::FontId {
    let id = resolve_id(
        &settings.interface_font,
        &interface_choices(loaded),
        PROPORTIONAL_FONT,
    );
    egui::FontId::new(settings.interface_size, family_for(&id))
}

pub(in crate::ui) fn family_for(id: &str) -> egui::FontFamily {
    match id {
        MONOSPACE_FONT => egui::FontFamily::Monospace,
        PROPORTIONAL_FONT => egui::FontFamily::Proportional,
        other => egui::FontFamily::Name(other.into()),
    }
}

/// Installs icon fonts plus any faces discovered on this machine.
pub(in crate::ui) fn install_fonts(ctx: &egui::Context, faces: &[LoadedFace]) {
    let mut definitions = kit::base_font_definitions();
    for face in faces {
        insert_face(&mut definitions, face);
    }
    ctx.set_fonts(definitions);
}

fn insert_face(definitions: &mut egui::FontDefinitions, face: &LoadedFace) {
    definitions.font_data.insert(
        face.id.clone(),
        Arc::new(egui::FontData::from_blob(Arc::clone(&face.bytes), 0)),
    );
    let family = definitions
        .families
        .entry(egui::FontFamily::Name(face.id.clone().into()))
        .or_default();
    if !family.iter().any(|name| name == &face.id) {
        family.insert(0, face.id.clone());
    }
    for fallback in ["Ubuntu-Light", "Hack"] {
        if !family.iter().any(|name| name == fallback) {
            family.push(fallback.to_owned());
        }
    }
}

/// Which palette the columns and the code use.
///
/// This is the theme egui has already applied for the frame, not the saved
/// preference. `set_theme` takes effect on the next pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Shade {
    Dark,
    Light,
}

impl Shade {
    pub(in crate::ui) fn current(ui: &egui::Ui) -> Self {
        if ui.visuals().dark_mode {
            Self::Dark
        } else {
            Self::Light
        }
    }
}

/// Fills `rect` when the theme is light.
///
/// The three columns do not paint their own ground. Dark mode leaves the
/// window clear color, which is the near-black the editor already uses.
/// That clear color stays in place when the chrome switches to light, so the
/// columns have to cover it.
pub(in crate::ui) fn paint_column_ground(ui: &egui::Ui, rect: egui::Rect) {
    if Shade::current(ui) == Shade::Light {
        ui.painter().rect_filled(rect, 0.0, egui::Color32::WHITE);
    }
}

pub(in crate::ui) fn apply_colors(v: &mut egui::Visuals) {
    if !v.dark_mode {
        use egui::Color32;
        v.weak_text_color = Some(Color32::from_rgb(82, 96, 116));
        v.warn_fg_color = Color32::from_rgb(144, 70, 6);
        v.error_fg_color = Color32::from_rgb(172, 32, 46);
        v.hyperlink_color = Color32::from_rgb(20, 82, 166);
        v.selection.bg_fill = Color32::from_rgb(207, 227, 255);
        v.selection.stroke.color = Color32::from_rgb(15, 64, 131);
        v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(37, 48, 65);
        v.widgets.inactive.fg_stroke.color = Color32::from_rgb(37, 48, 65);
    }
}

/// Theme, interface text styles, and the code metrics for this frame.
pub(in crate::ui) fn apply_style(
    ctx: &egui::Context,
    settings: &UserSettings,
    loaded: &[LoadedFace],
) {
    ctx.set_theme(match settings.theme {
        ThemeChoice::Dark => egui::ThemePreference::Dark,
        ThemeChoice::Light => egui::ThemePreference::Light,
        ThemeChoice::System => egui::ThemePreference::System,
    });
    let interface = interface_font(settings, loaded);
    let small = interface.size * (9.0 / 13.0);
    let heading = interface.size * (18.0 / 13.0);
    ctx.all_styles_mut(|style| {
        apply_colors(&mut style.visuals);
        style.text_styles.insert(
            egui::TextStyle::Small,
            egui::FontId::new(small, interface.family.clone()),
        );
        style
            .text_styles
            .insert(egui::TextStyle::Body, interface.clone());
        style
            .text_styles
            .insert(egui::TextStyle::Button, interface.clone());
        style.text_styles.insert(
            egui::TextStyle::Heading,
            egui::FontId::new(heading, interface.family.clone()),
        );
        style.text_styles.insert(
            egui::TextStyle::Monospace,
            egui::FontId::new(interface.size, egui::FontFamily::Monospace),
        );
    });
    install_code_metrics(ctx, CodeMetrics::from_settings(settings, loaded));
}

fn metrics_id() -> egui::Id {
    egui::Id::unique("reviewable.code_metrics")
}

pub(in crate::ui) fn install_code_metrics(ctx: &egui::Context, metrics: CodeMetrics) {
    ctx.data_mut(|data| data.insert_temp(metrics_id(), metrics));
}

pub(in crate::ui) fn code_metrics(ctx: &egui::Context) -> CodeMetrics {
    ctx.data(|data| data.get_temp(metrics_id()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_theme_secondary_text_and_warnings_are_legible() {
        let ctx = egui::Context::default();
        let settings = UserSettings {
            theme: ThemeChoice::Light,
            ..Default::default()
        };
        apply_style(&ctx, &settings, &[]);
        let style = ctx.global_style();
        let v = &style.visuals;
        for color in [
            v.weak_text_color(),
            v.warn_fg_color,
            v.error_fg_color,
            v.hyperlink_color,
        ] {
            let c = egui::Rgba::from(color);
            let luminance = c.r() * 0.2126 + c.g() * 0.7152 + c.b() * 0.0722 + 1. - c.a();
            assert!(
                1.05 / (luminance + 0.05) >= 4.5,
                "{color:?} fails contrast on white"
            );
        }
    }
}
