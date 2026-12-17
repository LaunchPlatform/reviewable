//! Settings window: theme, fonts, sizes, and the Zen navigation map.

use crate::settings::Face;
use crate::settings::MAX_CODE_SIZE;
use crate::settings::MAX_INTERFACE_SIZE;
use crate::settings::MIN_CODE_SIZE;
use crate::settings::MIN_INTERFACE_SIZE;
use crate::settings::ThemeChoice;
use crate::settings::UserSettings;
use crate::settings::ZenHud;

/// What the settings window can change.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum SettingsEvent {
    Theme(ThemeChoice),
    InterfaceSize(f32),
    CodeSize(f32),
    InterfaceFont(String),
    CodeFont(String),
    ZenHud(ZenHud),
    RestoreDefaults,
    Close,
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

/// Draws the settings window. `events` are applied by the host.
pub(in crate::ui) fn show(ui: &egui::Ui, props: &SettingsProps<'_>) -> Vec<SettingsEvent> {
    let mut events = Vec::new();
    let mut open = true;
    egui::Window::new("Settings")
        .id(ui.make_persistent_id("settings-window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .show(ui.ctx(), |ui| {
            paint_body(ui, props, &mut events);
        });
    if !open {
        events.push(SettingsEvent::Close);
    }
    events
}

fn paint_body(ui: &mut egui::Ui, props: &SettingsProps<'_>, events: &mut Vec<SettingsEvent>) {
    if let Some(notice) = props.notice {
        ui.label(egui::RichText::new(notice).color(egui::Color32::from_rgb(255, 170, 140)));
        ui.add_space(6.0);
    }
    ui.label(egui::RichText::new("Theme").strong());
    theme_row(ui, props.settings.theme, events);
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);
    ui.label(egui::RichText::new("Interface").strong());
    ui.label(egui::RichText::new("Labels, buttons, and lists.").weak());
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
    ui.label(egui::RichText::new(INTERFACE_SAMPLE).font(sample));
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);
    ui.label(egui::RichText::new("Code").strong());
    ui.label(egui::RichText::new("Diff and file text.").weak());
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
    ui.label(egui::RichText::new(CODE_SAMPLE).font(code_sample));
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);
    ui.label(egui::RichText::new("Zen navigation").strong());
    zen_row(ui, props.settings.zen_hud, events);
    ui.label(
        egui::RichText::new("J, K, and the other Zen keys keep working when the map is hidden.")
            .weak(),
    );
    ui.add_space(10.0);
    paint_footer(ui, events);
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
            .width(220.0)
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

fn paint_footer(ui: &mut egui::Ui, events: &mut Vec<SettingsEvent>) {
    ui.horizontal(|ui| {
        if ui
            .button("Restore defaults")
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
        {
            events.push(SettingsEvent::RestoreDefaults);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button("Close")
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                events.push(SettingsEvent::Close);
            }
        });
    });
}
