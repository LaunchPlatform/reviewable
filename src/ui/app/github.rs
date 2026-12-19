//! Background GitHub sign-in and pull-request comment jobs.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc;

use super::jobs::wake_ui;
use crate::github::AppConfig;
use crate::github::CommentSide;
use crate::github::GitHubError;
use crate::github::NewComment;
use crate::github::PullComment;
use crate::github::PullTarget;
use crate::github::TokenStore;
use crate::github::create_comment;
use crate::github::find_open_pull;
use crate::github::github_repo_for_root;
use crate::github::keychain_store;
use crate::github::list_comments;
use crate::github::refresh_session;
use crate::github::sign_in;
use crate::github::sign_out;
use crate::ui::GitHubAction;
use crate::ui::GitHubDialog;
use crate::ui::GitHubWait;

pub(in crate::ui) enum GitHubUpdate {
    Progress(String),
    SignedIn {
        login: String,
    },
    SignedOut,
    NoSession,
    Comments {
        pull: PullTarget,
        comments: Vec<PullComment>,
    },
    Posted,
    Failed(String),
    Cancelled,
}

impl crate::ui::ReviewApp {
    pub(super) fn apply_github(&mut self, action: GitHubAction) {
        match action {
            GitHubAction::Open => {
                if self.github_dialog.is_none() {
                    self.github_dialog = Some(GitHubDialog::new());
                }
                self.restore_github_login();
            }
            GitHubAction::SignIn => self.start_github_job(GitHubOp::SignIn),
            GitHubAction::SignOut => self.start_github_job(GitHubOp::SignOut),
            GitHubAction::Refresh => self.start_github_job(GitHubOp::Refresh),
            GitHubAction::PostConversation => self.start_github_job(GitHubOp::PostConversation),
            GitHubAction::PostInline => self.start_github_job(GitHubOp::PostInline),
            GitHubAction::Cancel => self.cancel_github_job(),
            GitHubAction::Close => {
                self.cancel_github_job();
                self.github_dialog = None;
            }
        }
    }

    pub(super) fn poll_github(&mut self, ctx: &egui::Context) {
        let Some(wait) = &self.github_wait else {
            return;
        };
        let generation = wait.generation;
        let mut done = None;
        let mut progress = None;
        let mut disconnected = false;
        loop {
            match wait.rx.try_recv() {
                Ok(GitHubUpdate::Progress(detail)) => progress = Some(detail),
                Ok(update) => {
                    done = Some(update);
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if let Some(detail) = progress
            && let Some(wait) = &mut self.github_wait
        {
            wait.detail = detail;
        }
        if let Some(update) = done {
            self.github_wait = None;
            if generation == self.github_generation {
                self.apply_github_update(update);
            }
            ctx.request_repaint();
            return;
        }
        if disconnected {
            self.github_wait = None;
            if generation == self.github_generation
                && let Some(dialog) = &mut self.github_dialog
            {
                "GitHub worker stopped unexpectedly.".clone_into(&mut dialog.status);
            }
            ctx.request_repaint();
        }
    }

    fn restore_github_login(&mut self) {
        if self.github_wait.is_some() {
            return;
        }
        self.start_github_job(GitHubOp::Restore);
    }

    fn start_github_job(&mut self, op: GitHubOp) {
        if self.github_wait.is_some() && !matches!(op, GitHubOp::Restore) {
            return;
        }
        if matches!(op, GitHubOp::Restore) && self.github_wait.is_some() {
            return;
        }
        let Some(config) = AppConfig::from_env() else {
            if let Some(dialog) = &mut self.github_dialog {
                "GitHub App credentials are not set in the environment."
                    .clone_into(&mut dialog.status);
            }
            return;
        };
        self.github_generation = self.github_generation.saturating_add(1);
        let generation = self.github_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        let notify = Arc::clone(&self.repaint_ctx);
        let store = Arc::clone(&self.github_store);
        let root = self.session.as_ref().map(|session| session.root.clone());
        let branch = self
            .session
            .as_ref()
            .map(|session| session.review_branch.clone());
        let review_oid = self
            .session
            .as_ref()
            .map(|session| session.review_oid.clone())
            .unwrap_or_default();
        let draft = self
            .github_dialog
            .as_ref()
            .map(|dialog| dialog.draft.clone())
            .unwrap_or_default();
        let path = self.tabs.active().view.path.clone();
        let line = self.tabs.active().view.line;
        let side =
            if self.tabs.active().view.highlight_side == Some(0) && self.tabs.active().view.split {
                CommentSide::Left
            } else {
                CommentSide::Right
            };
        match std::thread::Builder::new()
            .name("reviewable-github".to_owned())
            .spawn(move || {
                let send = |update: GitHubUpdate| {
                    let _ = tx.send(update);
                    wake_ui(&notify);
                };
                send(GitHubUpdate::Progress(op.detail().to_owned()));
                let result = run_github_op(&GitHubJob {
                    op,
                    config: &config,
                    store: store.as_ref(),
                    cancel: &worker_cancel,
                    root: root.as_deref(),
                    branch: branch.as_deref(),
                    review_oid: &review_oid,
                    draft: &draft,
                    path: &path,
                    line,
                    side,
                });
                send(result);
            }) {
            Ok(_) => {
                self.github_wait = Some(GitHubWait {
                    generation,
                    detail: op.detail().to_owned(),
                    cancel,
                    rx,
                });
            }
            Err(err) => {
                if let Some(dialog) = &mut self.github_dialog {
                    dialog.status = format!("Could not start GitHub worker: {err}");
                }
            }
        }
    }

    fn cancel_github_job(&mut self) {
        if let Some(wait) = &self.github_wait {
            wait.cancel.store(true, Ordering::Relaxed);
        }
        self.github_wait = None;
        self.github_generation = self.github_generation.saturating_add(1);
        if let Some(dialog) = &mut self.github_dialog {
            "GitHub request cancelled.".clone_into(&mut dialog.status);
        }
    }

    fn apply_github_update(&mut self, update: GitHubUpdate) {
        let refresh_after_post = matches!(update, GitHubUpdate::Posted);
        let signed_in = matches!(update, GitHubUpdate::SignedIn { .. });
        let Some(dialog) = &mut self.github_dialog else {
            return;
        };
        match update {
            GitHubUpdate::Progress(_) | GitHubUpdate::Cancelled | GitHubUpdate::NoSession => {}
            GitHubUpdate::SignedIn { login } => {
                dialog.login = Some(login);
                "Signed in to GitHub.".clone_into(&mut dialog.status);
            }
            GitHubUpdate::SignedOut => {
                dialog.login = None;
                dialog.comments.clear();
                dialog.pull = None;
                "Signed out of GitHub.".clone_into(&mut dialog.status);
            }
            GitHubUpdate::Comments { pull, comments } => {
                dialog.status = format!("Loaded {} comments.", comments.len());
                dialog.pull = Some(pull);
                dialog.comments = comments;
            }
            GitHubUpdate::Posted => {
                dialog.draft.clear();
                "Comment posted.".clone_into(&mut dialog.status);
            }
            GitHubUpdate::Failed(message) => dialog.status = message,
        }
        if refresh_after_post || (signed_in && self.session.is_some()) {
            self.start_github_job(GitHubOp::Refresh);
        }
    }
}

#[derive(Clone, Copy)]
enum GitHubOp {
    Restore,
    SignIn,
    SignOut,
    Refresh,
    PostConversation,
    PostInline,
}

impl GitHubOp {
    fn detail(self) -> &'static str {
        match self {
            Self::Restore => "Checking the saved GitHub session…",
            Self::SignIn => "Waiting for GitHub in the system browser…",
            Self::SignOut => "Clearing the saved GitHub session…",
            Self::Refresh => "Reading comments for this branch…",
            Self::PostConversation | Self::PostInline => "Sending the comment as you…",
        }
    }
}

#[derive(Clone, Copy)]
struct GitHubJob<'a> {
    op: GitHubOp,
    config: &'a AppConfig,
    store: &'a dyn TokenStore,
    cancel: &'a AtomicBool,
    root: Option<&'a std::path::Path>,
    branch: Option<&'a str>,
    review_oid: &'a str,
    draft: &'a str,
    path: &'a str,
    line: u32,
    side: CommentSide,
}

fn run_github_op(job: &GitHubJob<'_>) -> GitHubUpdate {
    let GitHubJob {
        op,
        config,
        store,
        cancel,
        path,
        line,
        side,
        ..
    } = *job;
    if cancel.load(Ordering::Relaxed) {
        return GitHubUpdate::Cancelled;
    }
    match op {
        GitHubOp::Restore => match store.load() {
            Ok(Some(session)) => GitHubUpdate::SignedIn {
                login: session.login,
            },
            Ok(None) => GitHubUpdate::NoSession,
            Err(err) => GitHubUpdate::Failed(err.to_string()),
        },
        GitHubOp::SignIn => match sign_in(config, store, cancel, |url| {
            webbrowser::open(url).map_err(|err| GitHubError::Message(err.to_string()))
        }) {
            Ok(user) => GitHubUpdate::SignedIn { login: user.login },
            Err(GitHubError::Cancelled) => GitHubUpdate::Cancelled,
            Err(err) => GitHubUpdate::Failed(err.to_string()),
        },
        GitHubOp::SignOut => match sign_out(config, store) {
            Ok(()) => GitHubUpdate::SignedOut,
            Err(err) => GitHubUpdate::Failed(err.to_string()),
        },
        GitHubOp::Refresh => load_comments(job),
        GitHubOp::PostConversation => post_comment(job, None),
        GitHubOp::PostInline => post_comment(job, Some((path, line, side))),
    }
}

fn load_comments(job: &GitHubJob<'_>) -> GitHubUpdate {
    if job.cancel.load(Ordering::Relaxed) {
        return GitHubUpdate::Cancelled;
    }
    match pull_and_token(job) {
        Ok((token, repo, pull)) => {
            if job.cancel.load(Ordering::Relaxed) {
                return GitHubUpdate::Cancelled;
            }
            match list_comments(&job.config.api_base, &token, &repo, pull.number) {
                Ok(comments) => GitHubUpdate::Comments { pull, comments },
                Err(err) => GitHubUpdate::Failed(err.to_string()),
            }
        }
        Err(err) => GitHubUpdate::Failed(err),
    }
}

fn post_comment(job: &GitHubJob<'_>, inline: Option<(&str, u32, CommentSide)>) -> GitHubUpdate {
    if job.cancel.load(Ordering::Relaxed) {
        return GitHubUpdate::Cancelled;
    }
    match pull_and_token(job) {
        Ok((token, repo, pull)) => {
            if inline.is_some() && job.review_oid != pull.head_sha {
                return GitHubUpdate::Failed(
                    "Open the pull request head before commenting on a line.".to_owned(),
                );
            }
            if job.cancel.load(Ordering::Relaxed) {
                return GitHubUpdate::Cancelled;
            }
            let new = NewComment {
                body: job.draft.to_owned(),
                path: inline
                    .map(|(path, _, _)| path)
                    .filter(|path| !path.is_empty())
                    .map(ToOwned::to_owned),
                line: inline
                    .filter(|(path, _, _)| !path.is_empty())
                    .map(|(_, line, _)| line.max(1)),
                side: inline.map_or(CommentSide::Right, |(_, _, side)| side),
            };
            match create_comment(&job.config.api_base, &token, &repo, &pull, &new) {
                Ok(_) => GitHubUpdate::Posted,
                Err(err) => GitHubUpdate::Failed(err.to_string()),
            }
        }
        Err(err) => GitHubUpdate::Failed(err),
    }
}

fn pull_and_token(
    job: &GitHubJob<'_>,
) -> Result<(String, crate::github::GitHubRepo, PullTarget), String> {
    let session = refresh_session(job.config, job.store).map_err(|err| err.to_string())?;
    let root = job
        .root
        .ok_or_else(|| "Open a repository to load pull request comments.".to_owned())?;
    let branch = job
        .branch
        .filter(|branch| !branch.is_empty())
        .ok_or_else(|| "Open a branch review to find its pull request.".to_owned())?;
    let repo = github_repo_for_root(root)
        .ok_or_else(|| "No github.com remote named upstream or origin.".to_owned())?;
    let pull = find_open_pull(
        &job.config.api_base,
        &session.access_token,
        &repo,
        branch,
        job.review_oid,
    )
    .map_err(|err| err.to_string())?;
    Ok((session.access_token, repo, pull))
}

/// Default keychain store for the desktop app.
pub(super) fn default_store() -> Arc<dyn TokenStore> {
    Arc::new(keychain_store())
}
