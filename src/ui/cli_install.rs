//! The optional "Shell command (`revw`)" installer window.
//!
//! Draws the current [`CliStatus`] computed by the host and returns the button
//! action the user clicked without performing filesystem I/O during paint.

use crate::cli::COMMAND_NAME;
use crate::cli::CliStatus;
use crate::cli::PathMembership;

/// Result message from the most recent install or uninstall attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CliFeedback {
    Success(String),
    Error(String),
}

pub(in crate::ui) struct CliInstallProps<'a> {
    /// Current `revw` status, or why inspecting it failed.
    pub status: &'a Result<CliStatus, String>,
    /// Optional outcome message from the last action in this window.
    pub feedback: Option<&'a CliFeedback>,
    /// Shell snippet to add the install folder to `PATH`, when missing.
    pub path_hint: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CliInstallEvent {
    Install,
    Uninstall,
    Refresh,
    Close,
}

pub(in crate::ui) fn show(ui: &egui::Ui, props: &CliInstallProps<'_>) -> Option<CliInstallEvent> {
    let mut event = None;
    let mut open = true;
    egui::Window::new(format!("Shell command ({COMMAND_NAME})"))
        .id(ui.make_persistent_id("cli-install"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .show(ui.ctx(), |ui| {
            ui.label(format!(
                "Install the optional '{COMMAND_NAME}' command to launch Reviewable from a terminal."
            ));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.monospace(COMMAND_NAME);
                ui.label("opens the current folder;");
                ui.monospace(format!("{COMMAND_NAME} <path>"));
                ui.label("opens another folder.");
            });
            ui.separator();

            match props.status {
                Ok(status) => paint_status(ui, status, props.path_hint, &mut event),
                Err(err) => {
                    ui.label(
                        egui::RichText::new(err)
                            .color(egui::Color32::from_rgb(255, 170, 170)),
                    );
                    ui.add_space(6.0);
                    if ui.button("Re-check").clicked() {
                        event = Some(CliInstallEvent::Refresh);
                    }
                }
            }

            if let Some(feedback) = props.feedback {
                ui.separator();
                match feedback {
                    CliFeedback::Success(msg) => {
                        ui.label(
                            egui::RichText::new(msg)
                                .color(egui::Color32::from_rgb(160, 224, 176)),
                        );
                    }
                    CliFeedback::Error(msg) => {
                        ui.label(
                            egui::RichText::new(msg)
                                .color(egui::Color32::from_rgb(255, 170, 170)),
                        );
                    }
                }
            }
        });
    if !open {
        event = Some(CliInstallEvent::Close);
    }
    event
}

fn paint_status(
    ui: &mut egui::Ui,
    status: &CliStatus,
    path_hint: Option<&str>,
    event: &mut Option<CliInstallEvent>,
) {
    match status {
        CliStatus::NotInstalled {
            install_path,
            path_membership,
        } => paint_not_installed(ui, install_path, *path_membership, path_hint, event),
        CliStatus::Installed {
            install_path,
            target,
            path_membership,
            shadowed_by,
        } => paint_installed(
            ui,
            install_path,
            target,
            *path_membership,
            shadowed_by.as_deref(),
            path_hint,
            event,
        ),
        CliStatus::Outdated {
            install_path,
            installed_target,
            current_target,
            path_membership,
            shadowed_by,
        } => paint_outdated(
            ui,
            install_path,
            installed_target,
            current_target,
            *path_membership,
            shadowed_by.as_deref(),
            path_hint,
            event,
        ),
        CliStatus::Conflict { existing_path, .. } => paint_conflict(ui, existing_path, event),
    }
}

fn paint_not_installed(
    ui: &mut egui::Ui,
    install_path: &std::path::Path,
    path_membership: PathMembership,
    path_hint: Option<&str>,
    event: &mut Option<CliInstallEvent>,
) {
    ui.label(egui::RichText::new("Status: Not installed").strong());
    ui.horizontal_wrapped(|ui| {
        ui.label("Install path:");
        ui.monospace(install_path.display().to_string());
    });
    if path_membership == PathMembership::MissingFromPath {
        paint_path_hint(ui, path_hint);
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(format!("Install '{COMMAND_NAME}'")).clicked() {
            *event = Some(CliInstallEvent::Install);
        }
        if ui.button("Re-check").clicked() {
            *event = Some(CliInstallEvent::Refresh);
        }
    });
}

fn paint_installed(
    ui: &mut egui::Ui,
    install_path: &std::path::Path,
    target: &std::path::Path,
    path_membership: PathMembership,
    shadowed_by: Option<&std::path::Path>,
    path_hint: Option<&str>,
    event: &mut Option<CliInstallEvent>,
) {
    ui.label(
        egui::RichText::new("Status: Installed")
            .strong()
            .color(egui::Color32::from_rgb(160, 224, 176)),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label("Command:");
        ui.monospace(install_path.display().to_string());
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Launches:");
        ui.monospace(target.display().to_string());
    });
    paint_path_warnings(ui, path_membership, shadowed_by, path_hint);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(format!("Uninstall '{COMMAND_NAME}'")).clicked() {
            *event = Some(CliInstallEvent::Uninstall);
        }
        if ui.button("Re-check").clicked() {
            *event = Some(CliInstallEvent::Refresh);
        }
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "status variant fields forwarded for painting without an extra wrapper"
)]
fn paint_outdated(
    ui: &mut egui::Ui,
    install_path: &std::path::Path,
    installed_target: &std::path::Path,
    current_target: &std::path::Path,
    path_membership: PathMembership,
    shadowed_by: Option<&std::path::Path>,
    path_hint: Option<&str>,
    event: &mut Option<CliInstallEvent>,
) {
    ui.label(
        egui::RichText::new("Status: Installed (points to another copy)")
            .strong()
            .color(egui::Color32::from_rgb(245, 200, 120)),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label("Command:");
        ui.monospace(install_path.display().to_string());
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("Currently points to:");
        ui.monospace(installed_target.display().to_string());
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("This app:");
        ui.monospace(current_target.display().to_string());
    });
    paint_path_warnings(ui, path_membership, shadowed_by, path_hint);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button(format!("Update '{COMMAND_NAME}'")).clicked() {
            *event = Some(CliInstallEvent::Install);
        }
        if ui.button("Uninstall").clicked() {
            *event = Some(CliInstallEvent::Uninstall);
        }
    });
}

fn paint_conflict(
    ui: &mut egui::Ui,
    existing_path: &std::path::Path,
    event: &mut Option<CliInstallEvent>,
) {
    ui.label(
        egui::RichText::new("Status: Command name already in use")
            .strong()
            .color(egui::Color32::from_rgb(255, 170, 170)),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label("Existing command:");
        ui.monospace(existing_path.display().to_string());
    });
    ui.label(format!(
        "Reviewable will not overwrite an unmanaged '{COMMAND_NAME}' command. Remove or rename it, then click Re-check."
    ));
    ui.add_space(8.0);
    if ui.button("Re-check").clicked() {
        *event = Some(CliInstallEvent::Refresh);
    }
}

fn paint_path_warnings(
    ui: &mut egui::Ui,
    path_membership: PathMembership,
    shadowed_by: Option<&std::path::Path>,
    path_hint: Option<&str>,
) {
    if let Some(other) = shadowed_by {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "Warning: {} appears earlier on PATH and will run instead.",
                other.display()
            ))
            .color(egui::Color32::from_rgb(245, 200, 120)),
        );
    } else if path_membership == PathMembership::MissingFromPath {
        paint_path_hint(ui, path_hint);
    }
}

fn paint_path_hint(ui: &mut egui::Ui, path_hint: Option<&str>) {
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new("This folder is not currently on PATH.")
            .color(egui::Color32::from_rgb(245, 200, 120)),
    );
    if let Some(hint) = path_hint {
        ui.horizontal_wrapped(|ui| {
            ui.monospace(hint);
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(hint.to_owned());
            }
        });
    }
}
