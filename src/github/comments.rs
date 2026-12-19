//! Read and write pull-request comments as the signed-in user.

use serde_json::Value;
use serde_json::json;

use super::oauth::GitHubError;
use super::oauth::api_get;
use super::oauth::api_post;
use super::remote::GitHubRepo;

/// Conversation comment or inline review comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommentKind {
    Conversation,
    Review,
}

/// One comment on a pull request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullComment {
    pub(crate) id: u64,
    pub(crate) kind: CommentKind,
    pub(crate) author: String,
    pub(crate) body: String,
    pub(crate) path: Option<String>,
    pub(crate) line: Option<u32>,
}

/// Open pull request used for comment calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PullTarget {
    pub(crate) number: u64,
    pub(crate) head_sha: String,
    pub(crate) title: String,
}

/// New comment to post as the signed-in user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NewComment {
    pub(crate) body: String,
    pub(crate) path: Option<String>,
    pub(crate) line: Option<u32>,
    pub(crate) side: CommentSide,
}

/// Diff side for an inline review comment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommentSide {
    Left,
    Right,
}

impl CommentSide {
    fn as_github(self) -> &'static str {
        match self {
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
        }
    }
}

/// Finds the open pull request whose head is `owner:branch`.
///
/// # Errors
///
/// Returns an error when GitHub rejects the request or no matching pull exists.
pub(crate) fn find_open_pull(
    api_base: &str,
    token: &str,
    repo: &GitHubRepo,
    branch: &str,
) -> Result<PullTarget, GitHubError> {
    let url = format!(
        "{}/repos/{}/{}/pulls?head={}:{}&state=open",
        api_base.trim_end_matches('/'),
        repo.owner,
        repo.name,
        repo.owner,
        branch
    );
    let value = api_get(&url, token)?;
    let Some(first) = value.as_array().and_then(|items| items.first()) else {
        return Err(GitHubError::Message(format!(
            "No open pull request for branch {branch}."
        )));
    };
    parse_pull(first)
}

/// Lists conversation comments and inline review comments.
///
/// # Errors
///
/// Returns an error when GitHub rejects either list request.
pub(crate) fn list_comments(
    api_base: &str,
    token: &str,
    repo: &GitHubRepo,
    pull: u64,
) -> Result<Vec<PullComment>, GitHubError> {
    let base = api_base.trim_end_matches('/');
    let conversation = api_get(
        &format!(
            "{base}/repos/{}/{}/issues/{pull}/comments",
            repo.owner, repo.name
        ),
        token,
    )?;
    let review = api_get(
        &format!(
            "{base}/repos/{}/{}/pulls/{pull}/comments",
            repo.owner, repo.name
        ),
        token,
    )?;
    let mut comments = Vec::new();
    comments.extend(parse_comment_list(
        &conversation,
        CommentKind::Conversation,
    )?);
    comments.extend(parse_comment_list(&review, CommentKind::Review)?);
    Ok(comments)
}

/// Posts a conversation comment, or an inline review comment when `path` and `line` are set.
///
/// # Errors
///
/// Returns an error when the body is empty or GitHub rejects the write.
pub(crate) fn create_comment(
    api_base: &str,
    token: &str,
    repo: &GitHubRepo,
    pull: &PullTarget,
    draft: &NewComment,
) -> Result<PullComment, GitHubError> {
    let body = draft.body.trim();
    if body.is_empty() {
        return Err(GitHubError::Message(
            "A GitHub comment needs text.".to_owned(),
        ));
    }
    let base = api_base.trim_end_matches('/');
    if let (Some(path), Some(line)) = (draft.path.as_deref(), draft.line) {
        let payload = json!({
            "body": body,
            "commit_id": pull.head_sha,
            "path": path,
            "line": line,
            "side": draft.side.as_github(),
        });
        let value = api_post(
            &format!(
                "{base}/repos/{}/{}/pulls/{}/comments",
                repo.owner, repo.name, pull.number
            ),
            token,
            &payload,
        )?;
        parse_comment(&value, CommentKind::Review)
    } else {
        let payload = json!({ "body": body });
        let value = api_post(
            &format!(
                "{base}/repos/{}/{}/issues/{}/comments",
                repo.owner, repo.name, pull.number
            ),
            token,
            &payload,
        )?;
        parse_comment(&value, CommentKind::Conversation)
    }
}

fn parse_pull(value: &Value) -> Result<PullTarget, GitHubError> {
    let number = value
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| GitHubError::Message("pull request had no number".to_owned()))?;
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let head_sha = value
        .get("head")
        .and_then(|head| head.get("sha"))
        .and_then(Value::as_str)
        .ok_or_else(|| GitHubError::Message("pull request had no head sha".to_owned()))?
        .to_owned();
    Ok(PullTarget {
        number,
        head_sha,
        title,
    })
}

fn parse_comment_list(value: &Value, kind: CommentKind) -> Result<Vec<PullComment>, GitHubError> {
    let Some(items) = value.as_array() else {
        return Err(GitHubError::Message(
            "GitHub comment list was not an array".to_owned(),
        ));
    };
    items.iter().map(|item| parse_comment(item, kind)).collect()
}

fn parse_comment(value: &Value, kind: CommentKind) -> Result<PullComment, GitHubError> {
    let id = value
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| GitHubError::Message("comment had no id".to_owned()))?;
    let body = value
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let author = value
        .get("user")
        .and_then(|user| user.get("login"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let path = value
        .get("path")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let line = value
        .get("line")
        .and_then(Value::as_u64)
        .and_then(|line| u32::try_from(line).ok());
    Ok(PullComment {
        id,
        kind,
        author,
        body,
        path,
        line,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    use super::CommentKind;
    use super::CommentSide;
    use super::NewComment;
    use super::create_comment;
    use super::find_open_pull;
    use super::list_comments;
    use super::parse_comment;
    use super::parse_pull;
    use crate::github::GitHubRepo;
    use serde_json::json;

    #[test]
    fn reads_pull_and_review_comment_fields() {
        let pull = parse_pull(&json!({
            "number": 12,
            "title": "Add auth",
            "head": { "sha": "abc123" }
        }))
        .expect("pull");
        assert_eq!(pull.number, 12);
        assert_eq!(pull.head_sha, "abc123");

        let comment = parse_comment(
            &json!({
                "id": 9,
                "body": "nit",
                "user": { "login": "octocat" },
                "path": "src/lib.rs",
                "line": 4
            }),
            CommentKind::Review,
        )
        .expect("comment");
        assert_eq!(comment.author, "octocat");
        assert_eq!(comment.path.as_deref(), Some("src/lib.rs"));
        assert_eq!(comment.line, Some(4));
    }

    #[test]
    fn finds_lists_and_posts_comments_as_the_user() {
        let github = MockGitHub::start();
        let repo = GitHubRepo {
            owner: "LaunchPlatform".to_owned(),
            name: "reviewable".to_owned(),
        };
        let pull = find_open_pull(&github.base, "ghu_test", &repo, "topic").expect("pull");
        assert_eq!(pull.number, 12);
        let comments = list_comments(&github.base, "ghu_test", &repo, pull.number).expect("list");
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].kind, CommentKind::Conversation);
        assert_eq!(comments[1].kind, CommentKind::Review);

        let conversation = create_comment(
            &github.base,
            "ghu_test",
            &repo,
            &pull,
            &NewComment {
                body: "Looks good.".to_owned(),
                path: None,
                line: None,
                side: CommentSide::Right,
            },
        )
        .expect("conversation");
        assert_eq!(conversation.kind, CommentKind::Conversation);
        assert_eq!(conversation.body, "Looks good.");

        let inline = create_comment(
            &github.base,
            "ghu_test",
            &repo,
            &pull,
            &NewComment {
                body: "Nit.".to_owned(),
                path: Some("src/lib.rs".to_owned()),
                line: Some(4),
                side: CommentSide::Left,
            },
        )
        .expect("inline");
        assert_eq!(inline.kind, CommentKind::Review);
        assert_eq!(inline.path.as_deref(), Some("src/lib.rs"));
        drop(github);
    }

    struct MockGitHub {
        base: String,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl MockGitHub {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
            let addr = listener.local_addr().expect("addr");
            listener.set_nonblocking(true).expect("nonblocking");
            let stop = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&stop);
            let thread = thread::spawn(move || {
                while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let mut buf = [0_u8; 8192];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let (status, body) = mock_response(&req);
                            let response = format!(
                                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            let _ = stream.write_all(response.as_bytes());
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base: format!("http://{addr}"),
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for MockGitHub {
        fn drop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn mock_response(req: &str) -> (&'static str, &'static str) {
        if req.starts_with("GET /repos/LaunchPlatform/reviewable/pulls?") {
            (
                "200 OK",
                r#"[{"number":12,"title":"Add auth","head":{"sha":"abc123"}}]"#,
            )
        } else if req.starts_with("GET /repos/LaunchPlatform/reviewable/issues/12/comments") {
            (
                "200 OK",
                r#"[{"id":1,"body":"Ship it.","user":{"login":"octocat"}}]"#,
            )
        } else if req.starts_with("GET /repos/LaunchPlatform/reviewable/pulls/12/comments") {
            (
                "200 OK",
                r#"[{"id":2,"body":"nit","user":{"login":"octocat"},"path":"src/lib.rs","line":4}]"#,
            )
        } else if req.starts_with("POST /repos/LaunchPlatform/reviewable/issues/12/comments") {
            (
                "201 Created",
                r#"{"id":3,"body":"Looks good.","user":{"login":"octocat"}}"#,
            )
        } else if req.starts_with("POST /repos/LaunchPlatform/reviewable/pulls/12/comments") {
            (
                "201 Created",
                r#"{"id":4,"body":"Nit.","user":{"login":"octocat"},"path":"src/lib.rs","line":4}"#,
            )
        } else {
            ("404 Not Found", r#"{"message":"no"}"#)
        }
    }
}
