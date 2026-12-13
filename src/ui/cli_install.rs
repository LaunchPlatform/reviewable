//! The optional "Shell command (`revw`)" installer window.
//!
//! Draws the current [`CliStatus`] computed off the UI thread by the host and
//! returns the button action the user clicked without performing I/O during paint.

use std::path::Path;

use crate::cli::COMMAND_NAME;
use crate::cli::CliStatus;
use crate::cli::PathMembership;

/// Result message from the most recent install or uninstall attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CliFeedback {
    Success(String),
    Error(String),
}

/// Borrowed live progress for an in-flight CLI installer operation.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct CliProgressView<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    pub fraction: Option<f32>,
}

pub(in crate::ui) struct CliInstallProps<'a> {
    /// Current `revw` status, or `None` while the initial check is still running.
    pub status: Option<&'a Result<CliStatus, String>>,
    /// Optional outcome message from the last action in this window.
    pub feedback: Option<&'a CliFeedback>,
    /// Active background operation progress (disables action buttons while running).
    pub busy: Option<CliProgressView<'a>>,
    /// Shell snippet to add the install folder to `PATH`, when missing.
    pub path_hint: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum CliInstallEvent {
    Install,
    Uninstall,
    Refresh,
    Cancel,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlsState {
    Enabled,
    Disabled,
}

impl ControlsState {
    fn is_enabled(self) -> bool {
        self == Self::Enabled
    }
}

pub(in crate::ui) fn show(ui: &egui::Ui, props: &CliInstallProps<'_>) -> Option<CliInstallEvent> {
    let mut event = None;
    let mut open = true;
    let controls = if props.busy.is_some() {
        ControlsState::Disabled
    } else {
        ControlsState::Enabled
    };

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
                Some(Ok(status)) => {
                    paint_status(ui, status, props.path_hint, controls, &mut event);
                }
                Some(Err(err)) => {
                    ui.label(
                        egui::RichText::new(err)
                            .color(egui::Color32::from_rgb(255, 170, 170)),
                    );
                    ui.add_space(6.0);
                    if ui
                        .add_enabled(controls.is_enabled(), egui::Button::new("Re-check"))
                        .clicked()
                    {
                        event = Some(CliInstallEvent::Refresh);
                    }
                }
                None => {}
            }

            if let Some(progress) = props.busy {
                ui.add_space(6.0);
                let banner = super::progress::ProgressProps {
                    title: progress.title,
                    detail: progress.detail,
                    fraction: progress.fraction,
                    cancel_label: Some("Cancel"),
                };
                if super::progress::show(ui, &banner) == Some(super::progress::ProgressEvent::Cancel)
                {
                    event = Some(CliInstallEvent::Cancel);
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

struct PathNotice<'a> {
    membership: PathMembership,
    shadowed_by: Option<&'a Path>,
    hint: Option<&'a str>,
}

fn paint_status(
    ui: &mut egui::Ui,
    status: &CliStatus,
    path_hint: Option<&str>,
    controls: ControlsState,
    event: &mut Option<CliInstallEvent>,
) {
    match status {
        CliStatus::NotInstalled {
            install_path,
            path_membership,
        } => paint_not_installed(
            ui,
            install_path,
            *path_membership,
            path_hint,
            controls,
            event,
        ),
        CliStatus::Installed {
            install_path,
            target,
            path_membership,
            shadowed_by,
        } => {
            let notice = PathNotice {
                membership: *path_membership,
                shadowed_by: shadowed_by.as_deref(),
                hint: path_hint,
            };
            paint_installed(ui, install_path, target, &notice, controls, event);
        }
        CliStatus::Outdated {
            install_path,
            installed_target,
            current_target,
            path_membership,
            shadowed_by,
        } => {
            let notice = PathNotice {
                membership: *path_membership,
                shadowed_by: shadowed_by.as_deref(),
                hint: path_hint,
            };
            paint_outdated(
                ui,
                install_path,
                installed_target,
                current_target,
                &notice,
                controls,
                event,
            );
        }
        CliStatus::Conflict { existing_path, .. } => {
            paint_conflict(ui, existing_path, controls, event);
        }
    }
}

fn paint_not_installed(
    ui: &mut egui::Ui,
    install_path: &Path,
    path_membership: PathMembership,
    path_hint: Option<&str>,
    controls: ControlsState,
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
        if ui
            .add_enabled(
                controls.is_enabled(),
                egui::Button::new(format!("Install '{COMMAND_NAME}'")),
            )
            .clicked()
        {
            *event = Some(CliInstallEvent::Install);
        }
        if ui
            .add_enabled(controls.is_enabled(), egui::Button::new("Re-check"))
            .clicked()
        {
            *event = Some(CliInstallEvent::Refresh);
        }
    });
}

fn paint_installed(
    ui: &mut egui::Ui,
    install_path: &Path,
    target: &Path,
    notice: &PathNotice<'_>,
    controls: ControlsState,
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
    paint_path_warnings(ui, notice);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                controls.is_enabled(),
                egui::Button::new(format!("Uninstall '{COMMAND_NAME}'")),
            )
            .clicked()
        {
            *event = Some(CliInstallEvent::Uninstall);
        }
        if ui
            .add_enabled(controls.is_enabled(), egui::Button::new("Re-check"))
            .clicked()
        {
            *event = Some(CliInstallEvent::Refresh);
        }
    });
}

fn paint_outdated(
    ui: &mut egui::Ui,
    install_path: &Path,
    installed_target: &Path,
    current_target: &Path,
    notice: &PathNotice<'_>,
    controls: ControlsState,
    event: &mut Option<CliInstallEvent>,
) {
    let same_target = installed_target == current_target;
    let heading = if same_target {
        "Status: Update available (older launcher script)"
    } else {
        "Status: Installed (points to another copy)"
    };
    ui.label(
        egui::RichText::new(heading)
            .strong()
            .color(egui::Color32::from_rgb(245, 200, 120)),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label("Command:");
        ui.monospace(install_path.display().to_string());
    });
    if same_target {
        ui.horizontal_wrapped(|ui| {
            ui.label("Launches:");
            ui.monospace(current_target.display().to_string());
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.label("Currently points to:");
            ui.monospace(installed_target.display().to_string());
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("This app:");
            ui.monospace(current_target.display().to_string());
        });
    }
    paint_path_warnings(ui, notice);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                controls.is_enabled(),
                egui::Button::new(format!("Update '{COMMAND_NAME}'")),
            )
            .clicked()
        {
            *event = Some(CliInstallEvent::Install);
        }
        if ui
            .add_enabled(controls.is_enabled(), egui::Button::new("Uninstall"))
            .clicked()
        {
            *event = Some(CliInstallEvent::Uninstall);
        }
    });
}

fn paint_conflict(
    ui: &mut egui::Ui,
    existing_path: &Path,
    controls: ControlsState,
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
    if ui
        .add_enabled(controls.is_enabled(), egui::Button::new("Re-check"))
        .clicked()
    {
        *event = Some(CliInstallEvent::Refresh);
    }
}

fn paint_path_warnings(ui: &mut egui::Ui, notice: &PathNotice<'_>) {
    if let Some(other) = notice.shadowed_by {
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "Warning: {} appears earlier on PATH and will run instead.",
                other.display()
            ))
            .color(egui::Color32::from_rgb(245, 200, 120)),
        );
    } else if notice.membership == PathMembership::MissingFromPath {
        paint_path_hint(ui, notice.hint);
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
