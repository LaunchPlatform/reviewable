//! Settings page: theme, fonts, sizes, and the Zen navigation map.
//!
//! The page fills the editor tab. It is not a floating window.

use crate::settings::Face;
use crate::settings::MAX_CODE_SIZE;
use crate::settings::MAX_INTERFACE_SIZE;
use crate::settings::MIN_CODE_SIZE;
use crate::settings::MIN_INTERFACE_SIZE;
use crate::settings::ReviewAttribution;
use crate::settings::ThemeChoice;
use crate::settings::UserSettings;
use crate::settings::ZenHud;

/// What the settings page can change.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum SettingsEvent {
    Analysis(crate::settings::LspMode, crate::settings::TrustPolicy),
    EditContainerfile(crate::analysis::AnalyzerKind),
    Theme(ThemeChoice),
    InterfaceSize(f32),
    CodeSize(f32),
    DeletionLines(u16),
    InterfaceFont(String),
    CodeFont(String),
    ZenHud(ZenHud),
    ReviewFileComments(bool),
    ReviewAttribution(ReviewAttribution),
    DeleteBranchAfterMerge(bool),
    DeleteLocalBranch(bool),
    RevokeAuthor(usize),
    ToggleDiagnostics,
    OpenLogs,
    ClearLogs,
    RevokeImages(usize),
    RestoreDefaults,
}

/// Borrowed preferences and the faces available on this machine.
pub(in crate::ui) struct SettingsProps<'a> {
    pub(in crate::ui) settings: &'a UserSettings,
    pub(in crate::ui) interface_fonts: &'a [Face],
    pub(in crate::ui) code_fonts: &'a [Face],
    pub(in crate::ui) interface_font: egui::FontId,
    pub(in crate::ui) code_font: egui::FontId,
    pub(in crate::ui) pending_action: Option<crate::diagnostics::Action>,
    pub(in crate::ui) diagnostic_status: Option<&'static str>,
    pub(in crate::ui) notice: Option<&'a str>,
}

const CODE_SAMPLE: &str = "fn review(path: &str) -> Diff {";
const INTERFACE_SAMPLE: &str = "Interface font preview";
/// Draws the settings page into the editor tab. `events` are applied by the host.
pub(in crate::ui) fn show(ui: &mut egui::Ui, props: &SettingsProps<'_>) -> Vec<SettingsEvent> {
    let mut events = Vec::new();
    super::kit::internal_page(ui, crate::shell::InternalPage::Settings, |ui| {
        paint_body(ui, props, &mut events);
    });
    events
}

fn paint_body(ui: &mut egui::Ui, props: &SettingsProps<'_>, events: &mut Vec<SettingsEvent>) {
    if let Some(notice) = props.notice {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(notice).color(ui.visuals().error_fg_color));
    }

    section(ui, "palette", "Theme", "The window color.");
    theme_row(ui, props.settings.theme, events);
    ui.separator();
    analysis_settings(ui, props.settings, events);
    ui.separator();
    section(ui, "text-aa", "Interface", "Labels, buttons, and lists.");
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
    ui.separator();
    section(ui, "code", "Code", "Diff and file text.");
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
    deletion_height(ui, props.settings.deletion_lines, events);
    ui.separator();
    section(
        ui,
        "map-trifold",
        "Zen navigation",
        "The map over the code.",
    );
    zen_row(ui, props.settings.zen_hud, events);
    ui.label(
        egui::RichText::new("J, K, and the other Zen keys keep working when the map is hidden.")
            .weak(),
    );
    ui.separator();
    pull_settings(ui, props.settings, events);
    section(
        ui,
        "git-pull-request",
        "Trusted PR authors",
        "Trust applies only to the listed repository. If you also trust the local project, Reviewable runs language servers for these PRs. Revoke to ask again on the next review.",
    );
    if props.settings.trusted_pr_authors.is_empty() {
        ui.weak("No trusted PR authors.");
    }
    for (index, author) in props.settings.trusted_pr_authors.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("@{}", author.handle));
            ui.label(format!("{}/{}", author.platform, author.repository));
            if ui.button("Revoke").clicked() {
                events.push(SettingsEvent::RevokeAuthor(index));
            }
        });
    }
    ui.separator();
    diagnostics(ui, events, props.pending_action, props.diagnostic_status);
    image_settings(ui, props.settings, events);
    ui.separator();
    restore_defaults(ui, events);
}

fn restore_defaults(ui: &mut egui::Ui, events: &mut Vec<SettingsEvent>) {
    let mut restore = egui::Button::new("Restore defaults");
    if let Some((glyph, font)) = super::kit::phosphor_icon("arrow-counter-clockwise") {
        restore = restore.left_text(egui::RichText::new(glyph.to_string()).font(font));
    }
    if ui
        .add(restore)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        events.push(SettingsEvent::RestoreDefaults);
    }
}

pub(in crate::ui) fn diagnostics(
    ui: &mut egui::Ui,
    events: &mut Vec<SettingsEvent>,
    pending: Option<crate::diagnostics::Action>,
    status: Option<&str>,
) {
    use crate::diagnostics;
    section(
        ui,
        "pulse",
        "Diagnostics",
        "Local operation timing, version, and sanitized error details. Up to four 1 MiB files, replaced as they fill. No code, comments, or credentials.",
    );
    let summary = diagnostics::summary();
    ui.label(&summary);
    let id = ui.make_persistent_id("confirm-clear-logs");
    let confirming = ui.data(|d| d.get_temp::<bool>(id).unwrap_or_default());
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(if diagnostics::verbose() {
                "Restore startup level"
            } else {
                "Enable debug until exit"
            })
            .clicked()
        {
            events.push(SettingsEvent::ToggleDiagnostics);
        }
        if ui
            .add_enabled(pending.is_none(), egui::Button::new("Open logs folder"))
            .clicked()
        {
            events.push(SettingsEvent::OpenLogs);
        }
        if ui.button("Copy diagnostic info").clicked() {
            ui.ctx().copy_text(summary);
        }
        if confirming {
            if ui
                .add_enabled(pending.is_none(), egui::Button::new("Delete all logs now"))
                .clicked()
            {
                events.push(SettingsEvent::ClearLogs);
                ui.data_mut(|d| d.remove::<bool>(id));
            }
            if ui.button("Cancel").clicked() {
                ui.data_mut(|d| d.remove::<bool>(id));
            }
        } else if ui
            .add_enabled(pending.is_none(), egui::Button::new("Clear logs…"))
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(id, true));
        }
    });
    if let Some(status) = status {
        ui.label(status);
    }
}

fn image_settings(ui: &mut egui::Ui, settings: &UserSettings, events: &mut Vec<SettingsEvent>) {
    ui.separator();
    section(
        ui,
        "image",
        "External PR images",
        "These repositories may load images from third-party hosts in descriptions and comments. Add a repository from the warning on a pull request.",
    );
    if settings.image_repos.is_empty() {
        ui.weak("No repositories allowed.");
    }
    for (index, repo) in settings.image_repos.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("github.com/{}", repo.name));
            if ui.button("Revoke").clicked() {
                events.push(SettingsEvent::RevokeImages(index));
            }
        });
    }
}

fn pull_settings(ui: &mut egui::Ui, settings: &UserSettings, events: &mut Vec<SettingsEvent>) {
    section(
        ui,
        "git-merge",
        "Pull requests",
        "You can override the defaults for each review or merge.",
    );
    let mut attribution = settings.review_attribution == ReviewAttribution::Include;
    if ui
        .checkbox(
            &mut attribution,
            "Include “Reviewed with Reviewable” in GitHub reviews by default",
        )
        .changed()
    {
        events.push(SettingsEvent::ReviewAttribution(if attribution {
            ReviewAttribution::Include
        } else {
            ReviewAttribution::Omit
        }));
    }
    ui.weak("The footer links to Reviewable on GitHub.");
    ui.add_space(8.0);
    let mut fallback = settings.review_file_comments;
    if ui
        .checkbox(
            &mut fallback,
            "Use file comments for lines outside the GitHub diff",
        )
        .changed()
    {
        events.push(SettingsEvent::ReviewFileComments(fallback));
    }
    ui.weak("Include the selected code and a permanent link. Turn off to require a range within one diff hunk.");
    ui.add_space(8.0);
    let mut delete = settings.delete_branch_after_merge;
    if ui
        .checkbox(
            &mut delete,
            "Delete the source branch after merging by default",
        )
        .changed()
    {
        events.push(SettingsEvent::DeleteBranchAfterMerge(delete));
    }
    let mut local = settings.delete_local_branch;
    if ui
        .checkbox(
            &mut local,
            "Also delete the local branch after GitHub confirms deletion",
        )
        .changed()
    {
        events.push(SettingsEvent::DeleteLocalBranch(local));
    }
    ui.weak("Applies to automatic and manual deletion. Changed branches and branches checked out in any worktree are kept.");
    ui.separator();
}

fn section(ui: &mut egui::Ui, symbol: &str, title: &str, detail: &str) {
    ui.horizontal_wrapped(|ui| {
        super::kit::icon(ui, symbol, 18.);
        ui.strong(egui::RichText::new(title).size(super::kit::section_size(ui)));
    });
    ui.label(egui::RichText::new(detail).weak());
}

fn theme_row(ui: &mut egui::Ui, current: ThemeChoice, events: &mut Vec<SettingsEvent>) {
    ui.horizontal_wrapped(|ui| {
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

fn deletion_height(ui: &mut egui::Ui, mut lines: u16, events: &mut Vec<SettingsEvent>) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Deleted lines popup height (lines)");
        let response = ui
            .add(egui::DragValue::new(&mut lines).range(1..=crate::settings::MAX_DELETION_LINES))
            .labelled_by(label.id);
        if response.changed() {
            events.push(SettingsEvent::DeletionLines(lines));
        }
    });
    ui.weak("Unified diffs show up to this many deleted lines when the popup opens.");
}

fn size_row(ui: &mut egui::Ui, salt: &str, value: f32, min: f32, max: f32) -> f32 {
    let mut size = value;
    ui.push_id(salt, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label("Size");
            ui.spacing_mut().slider_width = (ui.available_width() - 96.).clamp(64., 280.);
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
    ui.horizontal_wrapped(|ui| {
        ui.label("Font");
        egui::ComboBox::from_id_salt(ui.make_persistent_id(salt))
            .selected_text(label)
            .width(ui.available_width().min(320.))
            .truncate()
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
    ui.horizontal_wrapped(|ui| {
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

fn analysis_settings(ui: &mut egui::Ui, settings: &UserSettings, events: &mut Vec<SettingsEvent>) {
    use super::kit::labeled_icon;
    use crate::settings::{LspMode, TrustPolicy};
    section(
        ui,
        "shield",
        "Language servers and containers",
        "Changing mode resets trust to Ask every time.",
    );
    let mode = settings.lsp_mode;
    let policy = settings.lsp_trust;
    ui.horizontal_wrapped(|ui| {
        for (value, icon, label) in [
            (LspMode::Container, "cube", "Podman / Docker"),
            (LspMode::Host, "desktop", "Host"),
        ] {
            if ui
                .selectable_label(mode == value, labeled_icon(icon, label))
                .clicked()
                && mode != value
            {
                events.push(SettingsEvent::Analysis(value, TrustPolicy::Ask));
            }
        }
    });
    if mode == LspMode::Host {
        ui.colored_label(
            ui.visuals().error_fg_color,
            "Host tools can run project code with your permissions, change files, read secrets and use the network.",
        );
    } else {
        ui.label("Rust or Swift. Prefers rootless Podman. Builds download tools and request locked Rust package names and versions from crates.io. Analysis runs offline.");
        if ui
            .button(labeled_icon("note-pencil", "Edit Containerfile…"))
            .on_hover_text("Open the recipe in your config folder. Existing edits are preserved.")
            .clicked()
        {
            events.push(SettingsEvent::EditContainerfile(
                crate::analysis::AnalyzerKind::Rust,
            ));
        }
        if ui
            .button(labeled_icon("note-pencil", "Edit Swift Containerfile…"))
            .clicked()
        {
            events.push(SettingsEvent::EditContainerfile(
                crate::analysis::AnalyzerKind::Swift,
            ));
        }
        ui.weak("Custom recipes run during builds with network access. Only use edits you trust.");
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(
                policy == TrustPolicy::Ask,
                labeled_icon("question", "Ask every time"),
            )
            .clicked()
            && policy != TrustPolicy::Ask
        {
            events.push(SettingsEvent::Analysis(mode, TrustPolicy::Ask));
        }
        if mode == LspMode::Container
            && ui
                .selectable_label(
                    policy == TrustPolicy::Always,
                    labeled_icon("shield-check", "Always trust"),
                )
                .clicked()
            && policy != TrustPolicy::Always
        {
            events.push(SettingsEvent::Analysis(mode, TrustPolicy::Always));
        }
    });
    if mode == LspMode::Host {
        ui.colored_label(
            ui.visuals().error_fg_color,
            "Always trust lets any eligible checkout, including future updates, run code on this computer without another prompt. A compromised repository could take over your account.",
        );
        if policy == TrustPolicy::Always {
            ui.strong("Always trust on host is enabled.");
        } else if ui
            .button(labeled_icon(
                "shield-warning",
                "I accept the risk — always trust on host",
            ))
            .clicked()
        {
            events.push(SettingsEvent::Analysis(mode, TrustPolicy::Always));
        }
    }
}
