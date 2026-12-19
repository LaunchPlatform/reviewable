//! GitHub window stories. Fixtures only; no network and no keychain.

use super::Story;
use super::StoryState;
use crate::github::CommentKind;
use crate::github::PullComment;
use crate::ui::github::GitHubEvent;
use crate::ui::github::GitHubProps;

const GROUP: &str = "GitHub";

pub(super) fn stories() -> Vec<Story> {
    vec![
        Story {
            group: GROUP,
            name: "Signed out",
            make: || Box::new(Fixture::signed_out()),
        },
        Story {
            group: GROUP,
            name: "Signed in with comments",
            make: || Box::new(Fixture::signed_in()),
        },
        Story {
            group: GROUP,
            name: "App credentials missing",
            make: || Box::new(Fixture::unconfigured()),
        },
    ]
}

struct Fixture {
    configured: bool,
    login: Option<String>,
    status: String,
    pull_title: Option<String>,
    comments: Vec<PullComment>,
    draft: String,
}

impl Fixture {
    fn signed_out() -> Self {
        Self {
            configured: true,
            login: None,
            status: String::new(),
            pull_title: None,
            comments: Vec::new(),
            draft: String::new(),
        }
    }

    fn signed_in() -> Self {
        Self {
            configured: true,
            login: Some("octocat".to_owned()),
            status: "Loaded 1 comment.".to_owned(),
            pull_title: Some("#12 Add GitHub comments".to_owned()),
            comments: vec![PullComment {
                id: 1,
                kind: CommentKind::Review,
                author: "octocat".to_owned(),
                body: "This branch should stay local until submit.".to_owned(),
                path: Some("src/lib.rs".to_owned()),
                line: Some(4),
            }],
            draft: String::new(),
        }
    }

    fn unconfigured() -> Self {
        Self {
            configured: false,
            login: None,
            status: String::new(),
            pull_title: None,
            comments: Vec::new(),
            draft: String::new(),
        }
    }
}

impl StoryState for Fixture {
    fn ui(&mut self, ui: &mut egui::Ui) {
        let mut props = GitHubProps {
            configured: self.configured,
            login: self.login.as_deref(),
            status: &self.status,
            pull_title: self.pull_title.as_deref(),
            comments: &self.comments,
            draft: &mut self.draft,
            current_path: Some("src/lib.rs"),
            current_line: Some(4),
            busy: crate::ui::github::Busy::Idle,
        };
        if let Some(event) = crate::ui::github::show(ui, &mut props) {
            match event {
                GitHubEvent::SignIn => "Opening GitHub…".clone_into(&mut self.status),
                GitHubEvent::SignOut => {
                    self.login = None;
                    self.comments.clear();
                    self.pull_title = None;
                    "Signed out of GitHub.".clone_into(&mut self.status);
                }
                GitHubEvent::Refresh => "Loaded comments.".clone_into(&mut self.status),
                GitHubEvent::PostConversation | GitHubEvent::PostInline => {
                    self.draft.clear();
                    "Comment posted.".clone_into(&mut self.status);
                }
                GitHubEvent::Cancel | GitHubEvent::Close => {}
            }
        }
    }
}
