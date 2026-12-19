//! Optional GitHub App sign-in and pull-request comments.
//!
//! GitHub stays off until the user signs in. Tokens live in the OS keychain.
//! Network work belongs on a worker thread.

mod comments;
mod oauth;
mod pkce;
mod remote;
mod store;

pub(crate) use comments::CommentKind;
pub(crate) use comments::CommentSide;
pub(crate) use comments::NewComment;
pub(crate) use comments::PullComment;
pub(crate) use comments::PullTarget;
pub(crate) use comments::create_comment;
pub(crate) use comments::find_open_pull;
pub(crate) use comments::list_comments;
pub(crate) use oauth::AppConfig;
pub(crate) use oauth::GitHubError;
pub(crate) use oauth::refresh_session;
pub(crate) use oauth::sign_in;
pub(crate) use oauth::sign_out;
pub(crate) use remote::GitHubRepo;
pub(crate) use remote::origin_fetch_url;
pub(crate) use remote::parse_github_remote;
#[cfg(test)]
pub(crate) use store::MemoryStore;
pub(crate) use store::TokenStore;
pub(crate) use store::keychain_store;
