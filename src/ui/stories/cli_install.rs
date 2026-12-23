//! Shell command (`revw`) installer stories. All states are fixed fixtures, not disk I/O.

use std::path::PathBuf;

use super::Story;
use super::StoryState;
use crate::cli::CliStatus;
use crate::cli::PathMembership;
use crate::ui::cli_install::CliFeedback;
use crate::ui::cli_install::CliInstallEvent;
use crate::ui::cli_install::CliInstallProps;
use crate::ui::cli_install::CliProgressView;

const GROUP: &str = "CLI installer";

fn story(name: &'static str, make: fn() -> Box<dyn StoryState>) -> Story {
    Story {
        folder: "Integrations/Pages",
        tags: &["installation"],
        group: GROUP,
        name,
        make,
    }
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        story("Not installed", || {
            Box::new(Fixture::new(
                Some(Ok(CliStatus::NotInstalled {
                    install_path: PathBuf::from("/usr/local/bin/revw"),
                    path_membership: PathMembership::OnPath,
                })),
                None,
                None,
                None,
            ))
        }),
        story("Installing", || {
            Box::new(Fixture::new(
                Some(Ok(CliStatus::NotInstalled {
                    install_path: PathBuf::from("/usr/local/bin/revw"),
                    path_membership: PathMembership::OnPath,
                })),
                None,
                None,
                Some(("Installing 'revw'", "Writing launcher…", Some(0.35))),
            ))
        }),
        story("Installed", || {
            Box::new(Fixture::new(
                Some(Ok(CliStatus::Installed {
                    install_path: PathBuf::from("/usr/local/bin/revw"),
                    target: PathBuf::from("/Applications/Reviewable.app"),
                    path_membership: PathMembership::OnPath,
                    shadowed_by: None,
                })),
                Some(CliFeedback::Success(
                    "Installed 'revw' at /usr/local/bin/revw.".to_owned(),
                )),
                None,
                None,
            ))
        }),
        story("Not on PATH", || {
            Box::new(Fixture::new(
                Some(Ok(CliStatus::Installed {
                    install_path: PathBuf::from("/home/ada/.local/bin/revw"),
                    target: PathBuf::from("/usr/bin/reviewable"),
                    path_membership: PathMembership::MissingFromPath,
                    shadowed_by: None,
                })),
                None,
                Some("export PATH=\"/home/ada/.local/bin:$PATH\"".to_owned()),
                None,
            ))
        }),
        story("Outdated target", || {
            Box::new(Fixture::new(
                Some(Ok(CliStatus::Outdated {
                    install_path: PathBuf::from("/usr/local/bin/revw"),
                    installed_target: PathBuf::from("/Users/ada/Downloads/Reviewable.app"),
                    current_target: PathBuf::from("/Applications/Reviewable.app"),
                    path_membership: PathMembership::OnPath,
                    shadowed_by: None,
                })),
                None,
                None,
                None,
            ))
        }),
        story("Conflict on PATH", || {
            Box::new(Fixture::new(
                Some(Ok(CliStatus::Conflict {
                    install_path: PathBuf::from("/usr/local/bin/revw"),
                    existing_path: PathBuf::from("/opt/homebrew/bin/revw"),
                })),
                None,
                None,
                None,
            ))
        }),
    ]
}

struct Fixture {
    status: Option<Result<CliStatus, String>>,
    feedback: Option<CliFeedback>,
    path_hint: Option<String>,
    busy: Option<(&'static str, &'static str, Option<f32>)>,
    last: String,
}

impl Fixture {
    fn new(
        status: Option<Result<CliStatus, String>>,
        feedback: Option<CliFeedback>,
        path_hint: Option<String>,
        busy: Option<(&'static str, &'static str, Option<f32>)>,
    ) -> Self {
        Self {
            status,
            feedback,
            path_hint,
            busy,
            last: "none".to_owned(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Last event: {}", self.last));
        let props = CliInstallProps {
            status: self.status.as_ref(),
            feedback: self.feedback.as_ref(),
            path_hint: self.path_hint.as_deref(),
            busy: self.busy.map(|(title, detail, fraction)| CliProgressView {
                visible: true,
                title,
                detail,
                fraction,
            }),
        };
        let Some(event) = crate::ui::cli_install::show(ui, &props) else {
            return;
        };
        self.last = format!("{event:?}");
        match event {
            CliInstallEvent::Install => {
                self.status = Some(Ok(CliStatus::Installed {
                    install_path: PathBuf::from("/usr/local/bin/revw"),
                    target: PathBuf::from("/Applications/Reviewable.app"),
                    path_membership: PathMembership::OnPath,
                    shadowed_by: None,
                }));
                self.feedback = Some(CliFeedback::Success(
                    "Installed 'revw' at /usr/local/bin/revw.".to_owned(),
                ));
            }
            CliInstallEvent::Uninstall => {
                self.status = Some(Ok(CliStatus::NotInstalled {
                    install_path: PathBuf::from("/usr/local/bin/revw"),
                    path_membership: PathMembership::OnPath,
                }));
                self.feedback = Some(CliFeedback::Success("Removed 'revw'.".to_owned()));
            }
            CliInstallEvent::Cancel => {
                self.busy = None;
            }
            CliInstallEvent::Refresh => {}
        }
    }
}
