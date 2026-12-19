//! Optional GitHub sign-in and pull-request comments.
//!
//! The window paints borrowed state and returns the button the user clicked.
//! Network work stays on a worker.

use crate::github::CommentKind;
use crate::github::PullComment;

/// Borrowed view of the GitHub window.
pub(in crate::ui) struct GitHubProps<'a> {
    pub configured: bool,
    pub login: Option<&'a str>,
    pub status: &'a str,
    pub pull_title: Option<&'a str>,
    pub comments: &'a [PullComment],
    pub draft: &'a mut String,
    pub current_path: Option<&'a str>,
    pub current_line: Option<u32>,
    pub busy: Busy,
}

/// Whether a GitHub worker is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Busy {
    Idle,
    Working,
}

impl Busy {
    fn is_working(self) -> bool {
        self == Self::Working
    }
}

/// What the user did in the GitHub window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum GitHubEvent {
    SignIn,
    SignOut,
    Refresh,
    PostConversation,
    PostInline,
    Cancel,
    Close,
}

/// Draws the GitHub window. `draft` is edited in place.
pub(in crate::ui) fn show(ui: &egui::Ui, props: &mut GitHubProps<'_>) -> Option<GitHubEvent> {
    let mut event = None;
    let mut open = true;
    egui::Window::new("GitHub")
        .id(ui.make_persistent_id("github-window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .min_width(360.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ui.ctx(), |ui| {
            event = paint_body(ui, props);
        });
    if !open {
        event = Some(GitHubEvent::Close);
    }
    event
}

fn paint_body(ui: &mut egui::Ui, props: &mut GitHubProps<'_>) -> Option<GitHubEvent> {
    if !props.configured {
        ui.label(
            "Set REVIEWABLE_GITHUB_CLIENT_ID and REVIEWABLE_GITHUB_CLIENT_SECRET, register the GitHub App callback as http://127.0.0.1/oauth/callback, then restart Reviewable.",
        );
        return None;
    }
    match props.login {
        Some(login) => {
            ui.label(format!("Signed in as {login}"));
        }
        None => {
            ui.label("GitHub is optional. Local review works without an account.");
        }
    }
    if !props.status.is_empty() {
        ui.label(props.status);
    }
    let mut event = paint_actions(ui, props);
    if let Some(title) = props.pull_title {
        ui.separator();
        ui.label(title);
    }
    paint_comments(ui, props.comments);
    if props.login.is_some()
        && let Some(posted) = paint_composer(ui, props)
    {
        event = Some(posted);
    }
    event
}

fn paint_actions(ui: &mut egui::Ui, props: &GitHubProps<'_>) -> Option<GitHubEvent> {
    let mut event = None;
    ui.horizontal(|ui| {
        if props.login.is_none() {
            if ui
                .add_enabled(
                    !props.busy.is_working(),
                    egui::Button::new("Sign in to GitHub"),
                )
                .clicked()
            {
                event = Some(GitHubEvent::SignIn);
            }
        } else if ui
            .add_enabled(!props.busy.is_working(), egui::Button::new("Sign out"))
            .clicked()
        {
            event = Some(GitHubEvent::SignOut);
        }
        if props.login.is_some()
            && ui
                .add_enabled(
                    !props.busy.is_working(),
                    egui::Button::new("Refresh comments"),
                )
                .clicked()
        {
            event = Some(GitHubEvent::Refresh);
        }
        if props.busy.is_working() && ui.button("Cancel").clicked() {
            event = Some(GitHubEvent::Cancel);
        }
    });
    event
}

fn paint_comments(ui: &mut egui::Ui, comments: &[PullComment]) {
    if comments.is_empty() {
        return;
    }
    egui::ScrollArea::vertical()
        .max_height(220.0)
        .show(ui, |ui| {
            for comment in comments {
                ui.separator();
                ui.label(format!("{} · {}", comment.author, comment_place(comment)));
                ui.label(&comment.body);
            }
        });
}

fn comment_place(comment: &PullComment) -> String {
    match comment.kind {
        CommentKind::Conversation => "Conversation".to_owned(),
        CommentKind::Review => match (&comment.path, comment.line) {
            (Some(path), Some(line)) => format!("{path}:{line}"),
            (Some(path), None) => path.clone(),
            _ => "Review".to_owned(),
        },
    }
}

fn paint_composer(ui: &mut egui::Ui, props: &mut GitHubProps<'_>) -> Option<GitHubEvent> {
    let mut event = None;
    ui.separator();
    ui.add(
        egui::TextEdit::multiline(props.draft)
            .desired_rows(3)
            .hint_text("Comment"),
    );
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !props.busy.is_working(),
                egui::Button::new("Post conversation comment"),
            )
            .clicked()
        {
            event = Some(GitHubEvent::PostConversation);
        }
        let inline = props.current_path.is_some() && props.current_line.is_some();
        if ui
            .add_enabled(
                !props.busy.is_working() && inline,
                egui::Button::new("Post on current line"),
            )
            .on_hover_text(match (props.current_path, props.current_line) {
                (Some(path), Some(line)) => format!("{path}:{line}"),
                _ => "Open a file line to comment on it".to_owned(),
            })
            .clicked()
        {
            event = Some(GitHubEvent::PostInline);
        }
    });
    event
}
