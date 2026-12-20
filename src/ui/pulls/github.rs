//! GitHub CLI transport. Only validated github.com coordinates leave the repository.
use super::{Changes, Markdown, Pull};
use crate::git::{ChangedFile, FileStat};
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(super) enum Request {
    List(std::path::PathBuf),
    Details(String, u64),
    Commit(String, String),
    Merge(String, u64, String),
    Comment(String, u64, String),
}

pub(super) enum Response {
    List(String, Vec<Pull>),
    Details(Box<Details>),
    Commit(Changes),
    Merged,
    Commented(Markdown),
}

#[derive(Default)]
pub(super) struct Details {
    pub body: Markdown,
    pub comments: Vec<(String, String, Markdown)>,
    pub created: String,
    pub labels: Vec<String>,
    pub merge_state: String,
    pub mergeable: bool,
    pub checks: Vec<(String, String)>,
    pub reviews: Vec<(String, String)>,
    pub changes: Changes,
    pub conflict: bool,
}

#[derive(Debug)]
pub(super) enum Failure {
    NoRemote,
    SignIn,
    Access(String),
    Message(String),
}

fn coordinates(path: &str) -> Option<String> {
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    [owner, name]
        .iter()
        .all(|s| {
            !matches!(*s, "" | "." | "..")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
        .then(|| path.to_owned())
}

fn repository(root: &std::path::Path) -> Option<String> {
    let repo = gix::open(root).ok()?;
    let mut names: Vec<_> = repo
        .remote_names()
        .iter()
        .map(ToString::to_string)
        .collect();
    names.sort_by_key(|s| s != "origin");
    names.iter().find_map(|name| {
        let remote = repo.try_find_remote(name.as_str())?.ok()?;
        let url = remote.url(gix::remote::Direction::Fetch)?;
        if !url.host()?.eq_ignore_ascii_case("github.com") {
            return None;
        }
        coordinates(std::str::from_utf8(url.path.as_ref()).ok()?)
    })
}

fn message(s: &str) -> Failure {
    Failure::Message(s.to_owned())
}

fn gh(args: &[&str], cancel: &AtomicBool) -> Result<Vec<u8>, Failure> {
    if cancel.load(Ordering::Relaxed) {
        return Err(message("Cancelled"));
    }
    let mut child = Command::new("gh")
        .args(args)
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Failure::SignIn)?;
    let pipe = child.stdout.take().expect("piped stdout");
    let output = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.take(64 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    });
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) || start.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(message(
                "Request cancelled or timed out. Refresh to check GitHub.",
            ));
        }
        match child.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Ok(Some(status)) if status.success() => break,
            _ => return Err(message("GitHub request failed. Check access and refresh.")),
        }
    }
    output
        .join()
        .ok()
        .and_then(Result::ok)
        .filter(|b| b.len() <= 64 * 1024 * 1024)
        .ok_or_else(|| message("GitHub response is too large."))
}

fn string(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn json(bytes: &[u8]) -> Result<Value, Failure> {
    serde_json::from_slice(bytes).map_err(|_| message("Invalid GitHub response."))
}

fn list(v: &Value) -> Vec<Pull> {
    items(v)
        .filter_map(|p| {
            Some(Pull {
                number: p["number"].as_u64()?,
                title: string(&p["title"]),
                author: string(&p["author"]["login"]),
                base: string(&p["baseRefName"]),
                branch: string(&p["headRefName"]),
                head: p["headRefOid"].as_str()?.to_owned(),
                draft: p["isDraft"].as_bool().unwrap_or_default(),
                commits: items(&p["commits"])
                    .map(|c| (string(&c["oid"]), string(&c["messageHeadline"])))
                    .collect(),
            })
        })
        .collect()
}

fn changes(endpoint: &str, cancel: &AtomicBool) -> Result<Changes, Failure> {
    let bytes = gh(
        &["api", "--hostname", "github.com", "--paginate", endpoint],
        cancel,
    )?;
    let mut out = Changes::default();
    for page in serde_json::Deserializer::from_slice(&bytes).into_iter::<Value>() {
        let page = page.map_err(|_| message("Could not read changed files."))?;
        let files = page.get("files").unwrap_or(&page);
        for f in items(files) {
            if cancel.load(Ordering::Relaxed) {
                return Err(message("Cancelled"));
            }
            let count =
                |key: &str| u32::try_from(f[key].as_u64().unwrap_or_default()).unwrap_or(u32::MAX);
            out.files.push(ChangedFile {
                hunk_count: 0,
                path: string(&f["filename"]),
                old_path: f["previous_filename"].as_str().map(str::to_owned),
                status: match f["status"].as_str() {
                    Some("added") => "A",
                    Some("removed") => "D",
                    Some("renamed") => "R",
                    Some("copied") => "C",
                    _ => "M",
                }
                .into(),
                stat: FileStat::Lines {
                    added: count("additions"),
                    removed: count("deletions"),
                },
            });
            out.add_patch(f["patch"].as_str().unwrap_or_default());
        }
    }
    Ok(out)
}

pub(super) fn execute(req: Request, cancel: &AtomicBool) -> Result<Response, Failure> {
    match req {
        Request::List(root) => {
            let repo = repository(&root).ok_or(Failure::NoRemote)?;
            gh(&["auth", "status", "--hostname", "github.com"], cancel)
                .map_err(|_| Failure::SignIn)?;
            let bytes = gh(
                &[
                    "pr",
                    "list",
                    "--repo",
                    &repo,
                    "--limit",
                    "100",
                    "--json",
                    "number,title,author,isDraft,baseRefName,headRefName,headRefOid,commits",
                ],
                cancel,
            )
            .map_err(|_| Failure::Access(repo.clone()))?;
            Ok(Response::List(repo, list(&json(&bytes)?)))
        }
        Request::Details(repo, n) => details(&repo, n, cancel),
        Request::Commit(repo, sha) => Ok(Response::Commit(changes(
            &format!("repos/{repo}/commits/{sha}?per_page=100"),
            cancel,
        )?)),
        Request::Merge(repo, n, head) => {
            let reply = json(&gh(
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "PUT",
                    &format!("repos/{repo}/pulls/{n}/merge"),
                    "-f",
                    &format!("sha={head}"),
                ],
                cancel,
            )?)?;
            if reply["merged"] != true {
                return Err(message(
                    "Merge declined. Refresh to review the latest checks.",
                ));
            }
            Ok(Response::Merged)
        }
        Request::Comment(repo, n, body) => {
            gh(
                &[
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "POST",
                    &format!("repos/{repo}/issues/{n}/comments"),
                    "-f",
                    &format!("body={body}"),
                ],
                cancel,
            )?;
            Ok(Response::Commented(Markdown::parse(&body)))
        }
    }
}

/// Read avatar URLs separately so unavailable pictures never delay the review.
pub(super) fn pictures(
    repo: &str,
    number: u64,
    cancel: &AtomicBool,
    mut publish: impl FnMut(String, egui::ColorImage),
) -> Result<(), Failure> {
    let Some((owner, name)) = repo.split_once('/') else {
        return Ok(());
    };
    let query = "query=query($owner:String!,$name:String!,$number:Int!){
      repository(owner:$owner,name:$name){pullRequest(number:$number){
        author{login avatarUrl}
        comments(first:100){nodes{author{login avatarUrl}}}
        latestReviews(first:100){nodes{author{login avatarUrl}}}
      }}}";
    let value = json(&gh(
        &[
            "api",
            "graphql",
            "-f",
            query,
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
            "-F",
            &format!("number={number}"),
        ],
        cancel,
    )?)?;
    let pr = &value["data"]["repository"]["pullRequest"];
    let mut seen = std::collections::HashSet::new();

    for item in std::iter::once(pr)
        .chain(items(&pr["latestReviews"]["nodes"]))
        .chain(items(&pr["comments"]["nodes"]))
    {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let author = &item["author"];
        let login = string(&author["login"]);
        if !login.is_empty()
            && seen.insert(login.clone())
            && let Some(image) = crate::github::avatar::fetch(&string(&author["avatarUrl"]))
        {
            let size = [
                usize::try_from(image.width()).expect("bounded width"),
                usize::try_from(image.height()).expect("bounded height"),
            ];
            publish(
                login,
                egui::ColorImage::from_rgba_unmultiplied(size, &image),
            );
        }
    }
    Ok(())
}

fn date(value: &Value) -> String {
    value
        .as_str()
        .and_then(|v| v.get(..10))
        .unwrap_or_default()
        .to_owned()
}

fn details(repo: &str, n: u64, cancel: &AtomicBool) -> Result<Response, Failure> {
    let v = json(&gh(
        &[
            "pr",
            "view",
            &n.to_string(),
            "--repo",
            repo,
            "--json",
            "body,comments,statusCheckRollup,latestReviews,mergeable,mergeStateStatus,labels,createdAt",
        ],
        cancel,
    )?)?;
    let details = Details {
        body: Markdown::parse(&string(&v["body"])),
        created: date(&v["createdAt"]),
        labels: items(&v["labels"])
            .map(|label| string(&label["name"]))
            .collect(),
        merge_state: string(&v["mergeStateStatus"]),
        mergeable: v["mergeable"] == "MERGEABLE",
        comments: items(&v["comments"])
            .map(|c| {
                (
                    string(&c["author"]["login"]),
                    date(&c["createdAt"]),
                    Markdown::parse(&string(&c["body"])),
                )
            })
            .collect(),
        checks: items(&v["statusCheckRollup"])
            .map(|c| {
                let field = |keys: &[&str]| {
                    keys.iter()
                        .find_map(|k| c[*k].as_str().filter(|s| !s.is_empty()))
                        .unwrap_or("Pending")
                        .to_owned()
                };
                (
                    field(&["name", "context"]),
                    field(&["conclusion", "state", "status"]),
                )
            })
            .collect(),
        reviews: items(&v["latestReviews"])
            .map(|r| (string(&r["author"]["login"]), string(&r["state"])))
            .collect(),
        conflict: v["mergeable"] == "CONFLICTING",
        changes: changes(
            &format!("repos/{repo}/pulls/{n}/files?per_page=100"),
            cancel,
        )?,
    };
    Ok(Response::Details(Box::new(details)))
}

#[cfg(test)]
mod tests {
    use super::{coordinates, list};

    #[test]
    fn resolves_ssh_and_https_github_remotes_without_contacting_them() {
        use crate::test_support::{TempDir, git};
        let root = TempDir::new("pull-remotes");
        git(&root, &["init"]);
        git(
            &root,
            &["remote", "add", "other", "https://github.com/org/other.git"],
        );
        assert_eq!(super::repository(&root).as_deref(), Some("org/other"));
        git(
            &root,
            &["remote", "add", "origin", "git@github.com:org/main.git"],
        );
        assert_eq!(super::repository(&root).as_deref(), Some("org/main"));
    }

    #[test]
    fn remote_path_is_only_owner_and_repo() {
        assert_eq!(coordinates("/acme/app.git").as_deref(), Some("acme/app"));
        assert_eq!(
            coordinates("other/my.project/").as_deref(),
            Some("other/my.project")
        );
        for path in [
            "acme/../other",
            "x/y?query",
            "a/b/c",
            "user@host/repo",
            "../repo",
            "/repo",
        ] {
            assert_eq!(coordinates(path), None);
        }
    }
    #[test]
    fn maps_cli_commit_and_draft_fields() {
        let input = serde_json::json!([{"number":14,"isDraft":true,"author":{"login":"maya"},"headRefOid":"eafc412","commits":[{"oid":"eafc412","messageHeadline":"Fix"}]}]);
        let rows = list(&input);
        assert!(rows[0].draft);
        assert_eq!(rows[0].author, "maya");
        assert_eq!(rows[0].commits[0].1, "Fix");
    }
}
