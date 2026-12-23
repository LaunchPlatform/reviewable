use super::{Story, StoryState};
use crate::github::{Access, Error};
use crate::ui::github::{View, show};

struct Fixture(View);

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let _ = show(ui, &self.0);
    }
}

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: "GitHub",
            name: "Connect",
            make: || Box::new(Fixture(View::default())),
        },
        Story {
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
