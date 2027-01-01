//! Shared controls and layout for the review window and Storybook.

mod actions;
mod annotation;
mod button;
pub(super) mod choice;
mod motion;
pub(super) mod row;

pub(super) use actions::{HoverActions, Readiness, accent, action_label, primary};
pub(super) use annotation::{AnnotationKind, annotation_inset};
pub(super) use button::{
    COMPACT_SIZE, animated, button, button_state, compact_icon_button, describe, filled_button,
    icon_control, small_button,
};
pub(super) use motion::{Toggle, interaction, selection};

use iconflow::Pack;
use iconflow::Size;
use iconflow::Style;
use iconflow::fonts;
use iconflow::try_icon;

/// Phosphor and file-type fonts, before any machine faces are added.
pub(in crate::ui) fn base_font_definitions() -> egui::FontDefinitions {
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
    definitions
}

/// Installs the Phosphor icon fonts and the file-type icon font on `ctx`.
pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(base_font_definitions());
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

#[cfg(test)]
pub(super) fn menu_text(icon: &str, title: &str) -> String {
    let (glyph, _) = phosphor_icon(icon).expect("known menu icon");
    format!("{glyph}{title}")
}

pub(super) fn menu_button(ui: &mut egui::Ui, icon: &str, title: &str) -> egui::Response {
    ui.add(button(action_label(
        ui,
        icon,
        title,
        egui::Color32::PLACEHOLDER,
    )))
    .accessible_name(title)
}

pub(super) fn menu_item(ui: &mut egui::Ui, icon: &str, title: &str) -> bool {
    if menu_button(ui, icon, title).clicked() {
        ui.close();
        return true;
    }
    false
}

/// Keep an icon and its label on the same button-height line.
pub(super) fn icon_label(
    ui: &egui::Ui,
    glyph: char,
    icon_font: egui::FontId,
    color: egui::Color32,
    name: &str,
) -> egui::text::LayoutJob {
    let name_font = egui::TextStyle::Button.resolve(ui.style());
    let row_height = ui.ctx().fonts_mut(|fonts| fonts.row_height(&name_font));
    let mark = glyph.to_string();
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &mark,
        0.0,
        egui::TextFormat {
            font_id: icon_font,
            color,
            valign: egui::Align::Center,
            line_height: Some(row_height),
            ..Default::default()
        },
    );
    job.append(
        name,
        ui.spacing().icon_spacing,
        egui::TextFormat {
            font_id: name_font,
            color: egui::Color32::PLACEHOLDER,
            valign: egui::Align::Center,
            line_height: Some(row_height),
            ..Default::default()
        },
    );
    job
}

/// A button showing a Phosphor icon, or the icon name when the glyph is missing.
pub fn icon_button(ui: &mut egui::Ui, name: &str, tip: &str) -> egui::Response {
    button::icon_button(ui, name, tip)
}

/// A child Ui that fills `rect`, top down, clipped to it.
pub(in crate::ui) fn column_ui(
    parent: &mut egui::Ui,
    rect: egui::Rect,
    id: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return;
    }
    let mut child = parent.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(child.clip_rect()));
    body(&mut child);
}

/// A drag handle over `rect`. Shows `cursor` on hover and returns the pointer while dragged.
pub(in crate::ui) fn drag_handle(
    ui: &mut egui::Ui,
    id: &str,
    rect: egui::Rect,
    cursor: egui::CursorIcon,
) -> Option<egui::Pos2> {
    let response = ui.interact(rect, ui.make_persistent_id(id), egui::Sense::drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(cursor);
    }
    let amount = interaction(
        ui,
        response.id,
        (response.hovered() || response.dragged()).into(),
    );
    let horizontal = cursor == egui::CursorIcon::ResizeVertical;
    let axis = if horizontal {
        egui::Vec2::X
    } else {
        egui::Vec2::Y
    };
    let center = rect.center();
    let half = axis * (0.5 * rect.size().dot(axis));
    let accent = ui.visuals().hyperlink_color;
    if amount > 0. {
        ui.painter().line_segment(
            [center - half, center + half],
            egui::Stroke::new(1. + amount, accent.gamma_multiply(amount * 0.72)),
        );
    }
    if half.length_sq() >= 24. * 24. {
        let grip = axis * (14. + 5. * amount);
        let color = ui
            .visuals()
            .weak_text_color()
            .gamma_multiply(0.6)
            .lerp_to_gamma(accent, amount);
        ui.painter().line_segment(
            [center - grip, center + grip],
            egui::Stroke::new(2. + amount, color),
        );
    }
    if response.dragged() {
        response.interact_pointer_pos()
    } else {
        None
    }
}

/// Clamps a channel/alpha value in `0.0..=255.0` to `u8`, rounding to nearest.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to finite 0.0..=255.0 before narrowing to u8"
)]
pub(in crate::ui) fn clamped_u8(value: f32) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    value.round().clamp(0.0, f32::from(u8::MAX)) as u8
}

/// Floors a non-negative finite `f32` to `u32` (clamped to `0..=u16::MAX`).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to finite 0.0..=65535.0 before narrowing to u32"
)]
pub(in crate::ui) fn floor_u32(value: f32) -> u32 {
    if !value.is_finite() {
        return 0;
    }
    value.floor().clamp(0.0, f32::from(u16::MAX)) as u32
}

/// Narrows a UI layout or timing `f64` to `f32` for egui coordinates.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "egui layout coordinates and durations are f32"
)]
pub(in crate::ui) fn narrow_f32(value: f64) -> f32 {
    value as f32
}

pub(super) fn page_icon(page: crate::shell::InternalPage) -> &'static str {
    use crate::shell::InternalPage;
    match page {
        InternalPage::RustSource(_) => "code",
        InternalPage::ShellCommand => "terminal",
        InternalPage::AiModels => "sparkle",
        InternalPage::Settings => "gear",
        InternalPage::GitHub => "github-logo",
        InternalPage::PullRequest(_) => "git-pull-request",
    }
}

/// Shared heading and scrollable card for internal pages.
pub(super) fn internal_page(
    ui: &mut egui::Ui,
    page: crate::shell::InternalPage,
    body: impl FnOnce(&mut egui::Ui),
) {
    egui::ScrollArea::vertical()
        .id_salt(page.address())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Split the page gutter between the outside of the card and its contents.
            let (outer, inner) = match ui.available_width() {
                width if width < 460. => (12, 14),
                width if width < 1000. => (16, 15),
                _ => (20, 19),
            };
            egui::Frame::NONE.inner_margin(outer).show(ui, |ui| {
                page_style(ui);
                ui.horizontal_wrapped(|ui| {
                    icon(ui, page_icon(page), 24.);
                    ui.heading(page.title());
                });
                egui::Frame::group(ui.style())
                    .inner_margin(inner)
                    .corner_radius(8.)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        body(ui);
                    });
            });
        });
}

pub(super) fn section_size(ui: &egui::Ui) -> f32 {
    egui::TextStyle::Body.resolve(ui.style()).size + 3.
}

fn page_style(ui: &mut egui::Ui) {
    let mut heading = egui::TextStyle::Body.resolve(ui.style());
    heading.size += 9.;
    let style = ui.style_mut();
    style.text_styles.insert(egui::TextStyle::Heading, heading);
    style.spacing.item_spacing = egui::vec2(8., 10.);
    style.spacing.button_padding = egui::vec2(12., 6.);
    style.spacing.interact_size.y = 32.;
}

pub(super) fn icon(ui: &mut egui::Ui, name: &str, size: f32) {
    if let Some((glyph, mut font)) = phosphor_icon(name) {
        font.size = size;
        ui.label(egui::RichText::new(glyph.to_string()).font(font));
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to finite 0.0..=u32::MAX before narrowing to usize"
)]
pub(in crate::ui) fn clamped_usize(value: f32) -> usize {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let capped = f64::from(value).floor().min(f64::from(u32::MAX));
    crate::idx(capped as u32)
}

#[cfg(test)]
mod tests {
    use super::clamped_u8;
    use super::floor_u32;

    #[test]
    fn internal_pages_use_the_tab_width_with_responsive_margins() {
        use crate::shell::InternalPage;
        let ctx = egui::Context::default();
        super::install_fonts(&ctx);
        for page in [
            InternalPage::ShellCommand,
            InternalPage::AiModels,
            InternalPage::Settings,
            InternalPage::GitHub,
        ] {
            for width in [300., 900., 1600.] {
                let mut margins = (0., 0.);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 800.),
                    )),
                    ..Default::default()
                };
                let output = ctx.run_ui(input, |ui| {
                    let tab = ui.available_rect_before_wrap();
                    let fonts = |ui: &egui::Ui| {
                        [egui::TextStyle::Body, egui::TextStyle::Button]
                            .map(|style| style.resolve(ui.style()))
                    };
                    let inherited = fonts(ui);
                    super::internal_page(ui, page, |ui| {
                        assert_eq!(fonts(ui), inherited);
                        let body = ui.available_rect_before_wrap();
                        margins = (body.left() - tab.left(), tab.right() - body.right());
                    });
                });
                output.drop_without_applying_deltas();
                let (left, right) = margins;
                assert!(
                    (left - right).abs() < 2.,
                    "{page:?} unbalanced at {width}: {margins:?}"
                );
                let range = if width < 420. {
                    20.0..=30.0
                } else {
                    32.0..=49.0
                };
                assert!(range.contains(&left), "{page:?} at {width}: {margins:?}");
            }
        }
    }

    #[test]
    fn clamped_u8_bounds_and_rounds_channels() {
        assert_eq!(clamped_u8(-10.0), 0);
        assert_eq!(clamped_u8(f32::NAN), 0);
        assert_eq!(clamped_u8(f32::INFINITY), 0);
        assert_eq!(clamped_u8(12.6), 13);
        assert_eq!(clamped_u8(300.0), 255);
    }

    #[test]
    fn floor_u32_floors_and_clamps_counts() {
        assert_eq!(floor_u32(-5.0), 0);
        assert_eq!(floor_u32(f32::NAN), 0);
        assert_eq!(floor_u32(f32::INFINITY), 0);
        assert_eq!(floor_u32(23.9), 23);
        assert_eq!(floor_u32(100_000.0), u32::from(u16::MAX));
    }
}
