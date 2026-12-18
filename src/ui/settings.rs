//! Settings page: theme, fonts, sizes, and the Zen navigation map.
//!
//! The page fills the editor tab. It is not a floating window.

use crate::settings::Face;
use crate::settings::MAX_CODE_SIZE;
use crate::settings::MAX_INTERFACE_SIZE;
use crate::settings::MIN_CODE_SIZE;
use crate::settings::MIN_INTERFACE_SIZE;
use crate::settings::ThemeChoice;
use crate::settings::UserSettings;
use crate::settings::ZenHud;

/// What the settings page can change.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum SettingsEvent {
    Theme(ThemeChoice),
    InterfaceSize(f32),
    CodeSize(f32),
    InterfaceFont(String),
    CodeFont(String),
    ZenHud(ZenHud),
    RestoreDefaults,
}

/// Borrowed preferences and the faces available on this machine.
pub(in crate::ui) struct SettingsProps<'a> {
    pub(in crate::ui) settings: &'a UserSettings,
    pub(in crate::ui) interface_fonts: &'a [Face],
    pub(in crate::ui) code_fonts: &'a [Face],
    pub(in crate::ui) interface_font: egui::FontId,
    pub(in crate::ui) code_font: egui::FontId,
    pub(in crate::ui) notice: Option<&'a str>,
}

const CODE_SAMPLE: &str = "fn review(path: &str) -> Diff {";
const INTERFACE_SAMPLE: &str = "Reviewable";
const PAGE_PAD: f32 = 28.0;
const PAGE_MAX: f32 = 760.0;

/// Draws the settings page into the editor tab. `events` are applied by the host.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &SettingsProps<'_>) -> Vec<SettingsEvent> {
    let mut events = Vec::new();
    let page = ui.available_rect_before_wrap();
    if page.width() < 1.0 || page.height() < 1.0 {
        return events;
    }
    ui.painter().rect_filled(page, 0.0, ui.visuals().panel_fill);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("settings-page")
            .max_rect(page)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(page.intersect(child.clip_rect()));
    egui::ScrollArea::vertical()
        .id_salt(child.make_persistent_id("settings-scroll"))
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let width = (page.width() - PAGE_PAD * 2.0).clamp(240.0, PAGE_MAX);
            ui.add_space(PAGE_PAD);
            ui.horizontal(|ui| {
                ui.add_space(PAGE_PAD);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    paint_body(ui, props, &mut events);
                });
            });
            ui.add_space(PAGE_PAD);
        });
    ui.advance_cursor_after_rect(page);
    events
}

fn paint_body(ui: &mut egui::Ui, props: &SettingsProps<'_>, events: &mut Vec<SettingsEvent>) {
    ui.label(egui::RichText::new("Settings").heading());
    ui.add_space(4.0);
    ui.label(egui::RichText::new("Saved on this machine.").weak());
    if let Some(notice) = props.notice {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(notice).color(egui::Color32::from_rgb(255, 170, 140)));
    }
    ui.add_space(16.0);
    section(ui, "Theme", "The window color.");
    theme_row(ui, props.settings.theme, events);
    ui.add_space(18.0);
    section(ui, "Interface", "Labels, buttons, and lists.");
    let interface_size = size_row(
        ui,
        "interface-size",
        props.settings.interface_size,
        MIN_INTERFACE_SIZE,
        MAX_INTERFACE_SIZE,
    );
    if (interface_size - props.settings.interface_size).abs() > f32::EPSILON {
        events.push(SettingsEvent::InterfaceSize(interface_size));
    }
    font_combo(
        ui,
        "interface-font",
        &props.settings.interface_font,
        props.interface_fonts,
        events,
        SettingsEvent::InterfaceFont,
    );
    let mut sample = props.interface_font.clone();
    sample.size = interface_size;
    ui.add_space(4.0);
    ui.label(egui::RichText::new(INTERFACE_SAMPLE).font(sample));
    ui.add_space(18.0);
    section(ui, "Code", "Diff and file text.");
    let code_size = size_row(
        ui,
        "code-size",
        props.settings.code_size,
        MIN_CODE_SIZE,
        MAX_CODE_SIZE,
    );
    if (code_size - props.settings.code_size).abs() > f32::EPSILON {
        events.push(SettingsEvent::CodeSize(code_size));
    }
    font_combo(
        ui,
        "code-font",
        &props.settings.code_font,
        props.code_fonts,
        events,
        SettingsEvent::CodeFont,
    );
    let mut code_sample = props.code_font.clone();
    code_sample.size = code_size;
    ui.add_space(4.0);
    ui.label(egui::RichText::new(CODE_SAMPLE).font(code_sample));
    ui.add_space(18.0);
    section(ui, "Zen navigation", "The map over the code.");
    zen_row(ui, props.settings.zen_hud, events);
    ui.label(
        egui::RichText::new("J, K, and the other Zen keys keep working when the map is hidden.")
            .weak(),
    );
    ui.add_space(18.0);
    if ui
        .button("Restore defaults")
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        events.push(SettingsEvent::RestoreDefaults);
    }
}

fn section(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.label(egui::RichText::new(title).strong());
    ui.label(egui::RichText::new(detail).weak());
    ui.add_space(6.0);
}

fn theme_row(ui: &mut egui::Ui, current: ThemeChoice, events: &mut Vec<SettingsEvent>) {
    ui.horizontal(|ui| {
        theme_button(ui, current, ThemeChoice::Dark, "Dark", events);
        theme_button(ui, current, ThemeChoice::Light, "Light", events);
        theme_button(ui, current, ThemeChoice::System, "Match system", events);
    });
}

fn theme_button(
    ui: &mut egui::Ui,
    current: ThemeChoice,
    choice: ThemeChoice,
    label: &str,
    events: &mut Vec<SettingsEvent>,
) {
    let response = ui
        .selectable_label(current == choice, label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() && current != choice {
        events.push(SettingsEvent::Theme(choice));
    }
}

fn size_row(ui: &mut egui::Ui, salt: &str, value: f32, min: f32, max: f32) -> f32 {
    let mut size = value;
    ui.push_id(salt, |ui| {
        ui.horizontal(|ui| {
            ui.label("Size");
            ui.spacing_mut().slider_width = (ui.available_width() - 8.0).max(160.0);
            ui.add(
                egui::Slider::new(&mut size, min..=max)
                    .clamping(egui::SliderClamping::Edits)
                    .step_by(0.5)
                    .fixed_decimals(1),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        });
    });
    size
}

fn font_combo(
    ui: &mut egui::Ui,
    salt: &str,
    selected: &str,
    choices: &[Face],
    events: &mut Vec<SettingsEvent>,
    choose: fn(String) -> SettingsEvent,
) {
    let label = choice_label(selected, choices);
    ui.horizontal(|ui| {
        ui.label("Font");
        egui::ComboBox::from_id_salt(ui.make_persistent_id(salt))
            .selected_text(label)
            .width(280.0)
            .show_ui(ui, |ui| {
                for face in choices {
                    let response = ui
                        .selectable_label(face.id == selected, &face.label)
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if response.clicked() && face.id != selected {
                        events.push(choose(face.id.clone()));
                    }
                }
            });
    });
}

fn choice_label(id: &str, choices: &[Face]) -> String {
    choices
        .iter()
        .find(|face| face.id == id)
        .map_or_else(|| id.to_owned(), |face| face.label.clone())
}

fn zen_row(ui: &mut egui::Ui, current: ZenHud, events: &mut Vec<SettingsEvent>) {
    ui.horizontal(|ui| {
        ui.label("Navigation map");
        hud_button(ui, current, ZenHud::Shown, "Show", events);
        hud_button(ui, current, ZenHud::Hidden, "Hide", events);
    });
}

fn hud_button(
    ui: &mut egui::Ui,
    current: ZenHud,
    choice: ZenHud,
    label: &str,
    events: &mut Vec<SettingsEvent>,
) {
    let response = ui
        .selectable_label(current == choice, label)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() && current != choice {
        events.push(SettingsEvent::ZenHud(choice));
    }
}
