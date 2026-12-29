use super::{Story, StoryState};
use crate::github::{Access, Error};
use crate::ui::github::{View, show};

struct Fixture(View);

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if matches!(show(ui, &self.0), Some(crate::ui::github::Event::Refresh)) {
            self.0 = View {
                login: Some("octocat".into()),
                access: Some(vec![]),
                ..View::default()
            };
        }
    }
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            folder: "Integrations/Pages",
            tags: &["authentication"],
            group: "GitHub",
            name: "Connect",
            make: || Box::new(Fixture(View::default())),
        },
        Story {
            folder: "Integrations/Pages",
            tags: &["authentication"],
            group: "GitHub",
            name: "Device code",
            make: || {
                Box::new(Fixture(View {
                    code: Some("ABCD-EFGH".into()),
                    busy: Some(std::time::Instant::now()),
                    signing_in: true,
                    ..View::default()
                }))
            },
        },
        Story {
            folder: "Integrations/Pages",
            tags: &["authentication"],
            group: "GitHub",
            name: "Awaiting installation",
            make: || {
                Box::new(Fixture(View {
                    login: Some("octocat".into()),
                    access: Some(vec![]),
                    ..View::default()
                }))
            },
        },
        Story {
            folder: "Integrations/Pages",
            tags: &["authentication"],
            group: "GitHub",
            name: "Repository access",
            make: || {
                Box::new(Fixture(View {
                    login: Some("octocat".into()),
                    access: Some(vec![Access {
                        avatar_url: None,
                        owner: "LaunchPlatform".into(),
                        repos: vec!["LaunchPlatform/reviewable".into()],
                    }]),
                    ..View::default()
                }))
            },
        },
        Story {
            folder: "Integrations/Pages",
            tags: &["authentication"],
            group: "GitHub",
            name: "Reauthorize",
            make: || {
                Box::new(Fixture(View {
                    error: Some(Error::Expired),
                    ..View::default()
                }))
            },
        },
        Story {
            group: "GitHub",
            folder: "Integrations/Pages",
            tags: &["authentication", "error"],
            name: "Retry saved connection",
            make: || {
                Box::new(Fixture(View {
                    error: Some(Error::Network),
                    ..View::default()
                }))
            },
        },
    ]
}
