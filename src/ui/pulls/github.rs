//! Pull requests for repositories selected in the desktop GitHub App.
use super::{Changes, Markdown, Pull, PullStatus};
use crate::git::{ChangedFile, FileStat};
use crate::github::{Error, MergeMethod, Operation, Repositories};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Revision {
    number: u64,
    base: String,
    head: String,
    draft: bool,
    method: MergeMethod,
    cleanup: Option<Cleanup>,
}

impl Revision {
    pub(super) fn new(p: &Pull, method: MergeMethod, cleanup: Option<Cleanup>) -> Self {
        Self {
            number: p.number,
            base: p.base.clone(),
            head: p.head.clone(),
            draft: p.status == PullStatus::Draft,
            method,
            cleanup,
        }
    }

    fn verify(&self, pr: &Value) -> Result<(), Failure> {
        if pr["state"] != "OPEN"
            || pr["headRefOid"] != self.head
            || pr["baseRefName"] != self.base
            || pr["isDraft"] != self.draft
        {
            return Err(message(
                "This pull request changed. Refresh the PRs list and review it again.",
            ));
        }
        Ok(())
    }
}

pub(super) struct CachedDiff {
    pub head: String,
    pub base: String,
    pub changes: Arc<Changes>,
}

pub(super) enum Request {
    List(std::path::PathBuf),
    Lookup(String, u64),
    Details(
        String,
        u64,
        Option<CachedDiff>,
        Option<Box<crate::settings::PrAuthor>>,
    ),
    Commit(String, String),
    Compare(String, String, String),
    Merge(String, Revision),
    DeleteBranch(String, u64, Cleanup),
    Comment(String, u64, String),
}

pub(super) enum Response {
    List(String, Vec<Pull>),
    Found(Box<Pull>),
    Details(Box<Pull>, Box<Details>),
    Commit(Changes),
    Merged(Option<&'static str>),
    BranchDeleted(Option<&'static str>),
    Closed,
    Commented(String, Markdown),
}

#[derive(Default)]
pub(super) struct Details {
    pub methods: Vec<MergeMethod>,
    pub source: Option<Branch>,
    pub deletable: Option<Branch>,
    pub avatars: std::collections::HashMap<String, String>,
    pub body: Markdown,
    pub comments: Vec<(String, String, Markdown)>,
    pub created: String,
    pub labels: Vec<String>,
    pub merge_state: String,
    pub mergeable: bool,
    pub check_total: usize,
    pub check_state: String,
    pub checks: Vec<(String, String)>,
    pub reviews: Vec<(String, String)>,
    pub changes: Arc<Changes>,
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

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Expired => Self::SignIn,
            Error::Restricted => message(
                "GitHub denied this request. Check the app permissions, repository access and rate limit.",
            ),
            Error::Denied => {
                message("GitHub declined the change. Refresh and check the pull request.")
            }
            Error::Invalid => message("Could not read the GitHub response."),
            other => Self::Message(other.to_string()),
        }
    }
}

fn string(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn count(connection: &Value) -> usize {
    connection["totalCount"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or_default()
}

fn list(v: &Value) -> Vec<Pull> {
    items(v).filter_map(pull).collect()
}

fn author_identity(p: &Value) -> Option<crate::settings::PrAuthor> {
    let value = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    Some(crate::settings::PrAuthor {
        platform: "github.com".into(),
        repository: value(&p["repository"]["nameWithOwner"])?,
        repository_id: value(&p["repository"]["id"])?,
        account_id: value(&p["author"]["id"])?,
        handle: value(&p["author"]["login"])?,
    })
}

fn avatar_url(author: &Value) -> Option<String> {
    crate::github::avatar::thumbnail(author["avatarUrl"].as_str()?)
}

fn pull(p: &Value) -> Option<Pull> {
    Some(Pull {
        number: p["number"].as_u64()?,
        title: string(&p["title"]),
        author: string(&p["author"]["login"]),
        avatar_url: avatar_url(&p["author"]),
        identity: author_identity(p),
        trusted: false,
        base: string(&p["baseRefName"]),
        base_oid: string(&p["baseRefOid"]),
        branch: string(&p["headRefName"]),
        head: p["headRefOid"].as_str()?.to_owned(),
        status: if p["state"] == "MERGED" {
            PullStatus::Merged
        } else if p["isDraft"] == true {
            PullStatus::Draft
        } else {
            PullStatus::Open
        },
        commit_total: count(&p["commits"]),
        commits: items(&p["commits"]["nodes"])
            .map(|c| &c["commit"])
            .map(|c| (string(&c["oid"]), string(&c["messageHeadline"])))
            .collect(),
    })
}

fn merge_base(data: &Value) -> Result<String, Failure> {
    data["merge_base_commit"]["sha"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| message("GitHub did not return the merge base."))
}

fn unavailable(blob: &Value) -> Option<&'static str> {
    if blob["isBinary"] == true {
        Some("Binary file. No text diff.")
    } else if blob["isTruncated"] != false || !blob["text"].is_string() {
        Some("GitHub could not provide the complete file.")
    } else {
        None
    }
}

pub(super) fn document(
    api: &Repositories,
    repo: &str,
    mut revisions: super::Revisions,
    file: &ChangedFile,
    cancel: &AtomicBool,
) -> Result<(super::Center, String), Failure> {
    if revisions.find_merge_base {
        // A PR compares the branch point with the head, not today's base tip.
        let path = format!("compare/{}...{}", revisions.base, revisions.head);
        revisions.base = merge_base(&api.request(repo, Operation::Files(&path, 1), cancel)?.data)?;
    }
    let paths = file.diff_paths();
    let old = (file.status != "A").then(|| format!("{}:{}", revisions.base, paths.before));
    let new = (file.status != "D").then(|| format!("{}:{}", revisions.head, paths.current));
    let page = api.request(
        repo,
        Operation::Sources(old.as_deref(), new.as_deref()),
        cancel,
    )?;
    let objects = &page.data["data"]["repository"];
    let before = old.map(|_| &objects["before"]);
    let after = new.map(|_| &objects["after"]);
    if cancel.load(Ordering::Relaxed) {
        return Err(message("Cancelled"));
    }
    let parsed = if let Some(note) = before.into_iter().chain(after).find_map(unavailable) {
        let mut parsed = crate::diff::parse_unified("");
        parsed.note = Some(note.into());
        parsed
    } else {
        let text = crate::git::full_file_diff(
            before.and_then(|b| b["text"].as_str()),
            after.and_then(|b| b["text"].as_str()),
        )
        .map_err(|err| message(&err.to_string()))?;
        if cancel.load(Ordering::Relaxed) {
            return Err(message("Cancelled"));
        }
        crate::diff::parse_unified(&text)
    };
    Ok((
        super::Center::diff(file.path.clone(), parsed, super::DiffOrigin::GitHub),
        revisions.base,
    ))
}

fn changes(
    api: &Repositories,
    repo: &str,
    path: &str,
    head: &str,
    cancel: &AtomicBool,
) -> Result<Changes, Failure> {
    let mut out = Changes::default();
    head.clone_into(&mut out.revisions.head);
    for number in 1..=30 {
        let page = api.request(repo, Operation::Files(path, number), cancel)?;
        if number == 1 {
            if path.starts_with("compare/") {
                out.revisions.base = merge_base(&page.data)?;
            } else if path.starts_with("commits/") {
                out.revisions.base = string(&page.data["parents"][0]["sha"]);
            }
        }
        let files = page.data.get("files").unwrap_or(&page.data);
        if !files.is_array() {
            return Err(message("Could not read changed files."));
        }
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
            // The abbreviated API patch is useful only for initial navigation counts.
            out.index_file(f["patch"].as_str());
        }
        // Compare paginates commits, with up to 300 changed files on page one only.
        if path.starts_with("compare/") {
            out.compare_limit = out.files.len() == 300;
            break;
        }
        if !page.more {
            break;
        }
    }
    Ok(out)
}

const LIST: &str = "query($owner:String!,$name:String!){
  repository(owner:$owner,name:$name){
    pullRequests(first:100,states:[OPEN],orderBy:{field:CREATED_AT,direction:DESC}){
      nodes{number title author{login avatarUrl ... on User{id}} repository{id nameWithOwner} isDraft baseRefName baseRefOid headRefName headRefOid
        commits(first:100){totalCount nodes{commit{oid messageHeadline}}}}
    }
  }
}";

pub(super) fn execute(
    api: Option<&Repositories>,
    req: Request,
    cancel: &AtomicBool,
) -> Result<Response, Failure> {
    let api = api.ok_or(Failure::SignIn)?;
    match req {
        Request::List(root) => {
            let repo = repository(&root).ok_or(Failure::NoRemote)?;
            if !api.allows(&repo) {
                return Err(Failure::Access(repo));
            }
            let page = api.request(&repo, Operation::Graph(LIST, None), cancel)?;
            let nodes = &page.data["data"]["repository"]["pullRequests"]["nodes"];
            if !nodes.is_array() {
                return Err(Failure::Access(repo));
            }
            Ok(Response::List(repo, list(nodes)))
        }
        Request::Lookup(repo, n) => {
            let query = "query($owner:String!,$name:String!,$number:Int!){
                repository(owner:$owner,name:$name){pullRequest(number:$number){
                    state number title author{login avatarUrl ... on User{id}} repository{id nameWithOwner}
                    isDraft baseRefName baseRefOid headRefName headRefOid
                    commits(first:100){totalCount nodes{commit{oid messageHeadline}}}
                }}}";
            let page = api.request(&repo, Operation::Graph(query, Some(n)), cancel)?;
            let pr = &page.data["data"]["repository"]["pullRequest"];
            pull(pr)
                .filter(|p| {
                    p.number == n && (p.status == PullStatus::Merged || pr["state"] == "OPEN")
                })
                .map(|p| Response::Found(Box::new(p)))
                .ok_or_else(|| message("Pull request unavailable."))
        }
        Request::Details(repo, n, cached, author) => {
            details(api, &repo, n, cached, author.as_deref(), cancel)
        }
        Request::Compare(repo, base, head) => Ok(Response::Commit(changes(
            api,
            &repo,
            &format!("compare/{base}...{head}"),
            &head,
            cancel,
        )?)),
        Request::Commit(repo, sha) => Ok(Response::Commit(changes(
            api,
            &repo,
            &format!("commits/{sha}"),
            &sha,
            cancel,
        )?)),
        Request::DeleteBranch(repo, number, cleanup) => {
            delete_branch(api, &repo, number, &cleanup, cancel).map(Response::BranchDeleted)
        }
        Request::Merge(repo, revision) => {
            // The merge endpoint checks the head SHA, but cannot pin the target branch.
            let query = "query($owner:String!,$name:String!,$number:Int!){
                repository(owner:$owner,name:$name){pullRequest(number:$number){
                    state headRefOid baseRefName isDraft
                }}}";
            let n = revision.number;
            let page = api.request(&repo, Operation::Graph(query, Some(n)), cancel)?;
            revision.verify(&page.data["data"]["repository"]["pullRequest"])?;
            let reply = api.request(
                &repo,
                Operation::Merge(n, &revision.head, revision.method),
                cancel,
            )?;
            if reply.data["merged"] != true {
                return Err(message(
                    "Merge declined. Refresh to review the latest checks.",
                ));
            }
            let warning = revision.cleanup.and_then(|cleanup| {
                delete_branch(api, &repo, n, &cleanup, cancel).unwrap_or(Some(
                    "Merged. Could not confirm deletion of the source branch on GitHub.",
                ))
            });
            Ok(Response::Merged(warning))
        }
        Request::Comment(repo, n, body) => {
            let reply = api.request(&repo, Operation::Comment(n, &body), cancel)?;
            Ok(Response::Commented(
                string(&reply.data["user"]["login"]),
                Markdown::parse(&body),
            ))
        }
    }
}

fn avatars(pr: &Value) -> std::collections::HashMap<String, String> {
    std::iter::once(pr)
        .chain(items(&pr["latestReviews"]["nodes"]))
        .chain(items(&pr["comments"]["nodes"]))
        .filter_map(|item| {
            let author = &item["author"];
            Some((author["login"].as_str()?.to_owned(), avatar_url(author)?))
        })
        .collect()
}

fn date(value: &Value) -> String {
    value
        .as_str()
        .and_then(|v| v.get(..10))
        .unwrap_or_default()
        .to_owned()
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Branch {
    pub repository_id: String,
    pub name: String,
    pub head: String,
}

pub(super) struct Cleanup {
    pub branch: Branch,
    pub local: Option<std::path::PathBuf>,
}

fn delete_branch(
    api: &Repositories,
    repo: &str,
    number: u64,
    cleanup: &Cleanup,
    cancel: &AtomicBool,
) -> Result<Option<&'static str>, Failure> {
    let branch = &cleanup.branch;
    if check_branch(api, repo, number, &branch.name, cancel)?.as_ref() != Some(branch) {
        return Err(message(
            "Branch unavailable or changed. Reopen the pull request to refresh.",
        ));
    }
    let operation = Operation::DeleteBranch {
        repository_id: &branch.repository_id,
        branch: &branch.name,
        head: &branch.head,
    };
    let reply = api.request(repo, operation, cancel)?;
    if !reply.data["data"]["updateRefs"].is_object() {
        return Err(message("GitHub did not confirm branch deletion."));
    }
    if let Some(root) = &cleanup.local {
        let query = "query($owner:String!,$name:String!,$number:Int!,$branch:String!){
            repository(owner:$owner,name:$name){
                id ref(qualifiedName:$branch){name}
                pullRequest(number:$number){state headRefName headRefOid}
            }}";
        let name = format!("refs/heads/{}", branch.name);
        let verified = api
            .request(repo, Operation::Branch(query, Some(number), &name), cancel)
            .is_ok_and(|page| remote_gone(&page.data["data"]["repository"], branch));
        if !verified {
            return Ok(Some(
                "Kept the local branch because GitHub did not verify the merge and remote branch removal.",
            ));
        }
        if delete_local(root, repo, branch, cancel).is_none() {
            return Ok(Some(
                "Remote branch deleted. Local cleanup could not finish. Check for local changes or a checked-out branch.",
            ));
        }
    }
    Ok(None)
}

fn remote_gone(repository: &Value, branch: &Branch) -> bool {
    let pr = &repository["pullRequest"];
    repository["id"] == branch.repository_id
        && repository.get("ref") == Some(&Value::Null)
        && pr["state"] == "MERGED"
        && pr["headRefName"] == branch.name
        && pr["headRefOid"] == branch.head
}

fn delete_local(
    root: &std::path::Path,
    expected: &str,
    branch: &Branch,
    cancel: &AtomicBool,
) -> Option<()> {
    if cancel.load(Ordering::Relaxed) || !repository(root)?.eq_ignore_ascii_case(expected) {
        return None;
    }
    let mut repo = gix::open(root).ok()?;
    let name = format!("refs/heads/{}", branch.name);
    let Some(reference) = repo.try_find_reference(name.as_str()).ok()? else {
        return Some(());
    };
    let oid = reference.try_id()?.detach();
    if oid.to_string() != branch.head || cancel.load(Ordering::Relaxed) {
        return None;
    }
    // gitoxide checks all worktrees and locks the ref against concurrent pushes or commits.
    repo.delete_local_branches_if_unchanged([(
        name.try_into().ok()?,
        gix::refs::Target::Object(oid),
    )])
    .ok()
}

fn merge_methods(repo: &Value) -> Vec<MergeMethod> {
    [
        ("mergeCommitAllowed", MergeMethod::Merge),
        ("squashMergeAllowed", MergeMethod::Squash),
        ("rebaseMergeAllowed", MergeMethod::Rebase),
    ]
    .into_iter()
    .filter_map(|(key, method)| (repo[key] == true).then_some(method))
    .collect()
}

fn source(pr: &Value) -> Option<Branch> {
    let repo = &pr["repository"];
    let name = pr["headRefName"].as_str()?;
    let head = pr["headRefOid"].as_str()?;
    let id = repo["id"].as_str()?;
    (pr["isCrossRepository"] == false
        && matches!(
            repo["viewerPermission"].as_str(),
            Some("WRITE" | "MAINTAIN" | "ADMIN")
        )
        && repo["defaultBranchRef"]["name"].as_str()? != name
        && pr["baseRefName"].as_str()? != name)
        .then(|| Branch {
            repository_id: id.into(),
            name: name.into(),
            head: head.into(),
        })
}

fn deletable(pr: &Value) -> Option<Branch> {
    let branch = source(pr)?;
    let reference = &pr["headRef"];
    (pr["state"] == "MERGED"
        && reference["repository"]["id"] == branch.repository_id
        && reference["name"] == branch.name
        && reference["target"]["oid"] == branch.head
        && reference["associatedPullRequests"]["totalCount"] == 0)
        .then_some(branch)
}

fn check_branch(
    api: &Repositories,
    repo: &str,
    n: u64,
    name: &str,
    cancel: &AtomicBool,
) -> Result<Option<Branch>, Failure> {
    let page = api.request(repo, Operation::Branch(BRANCH, Some(n), name), cancel)?;
    let repository = &page.data["data"]["repository"];
    if repository["dependents"]["totalCount"] != 0
        || repository["pullRequest"]["headRefName"] != name
    {
        return Ok(None);
    }
    Ok(deletable(&repository["pullRequest"]))
}

const BRANCH: &str = "query($owner:String!,$name:String!,$number:Int!,$branch:String!){
    repository(owner:$owner,name:$name){
        dependents:pullRequests(first:1,states:[OPEN],baseRefName:$branch){totalCount}
        pullRequest(number:$number){
        state headRefOid headRefName baseRefName isCrossRepository
        repository{id defaultBranchRef{name} viewerPermission}
        headRef{name target{oid} repository{id} associatedPullRequests(first:1,states:[OPEN]){totalCount}}
    }}}";

const DETAILS: &str = "query($owner:String!,$name:String!,$number:Int!){
      repository(owner:$owner,name:$name){pullRequest(number:$number){
        body createdAt mergeable mergeStateStatus number title author{login avatarUrl ... on User{id}}
        isCrossRepository repository{id nameWithOwner viewerPermission defaultBranchRef{name}
            mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed}
        headRefOid headRefName baseRefName baseRefOid isDraft state
        commits(first:100){totalCount nodes{commit{oid messageHeadline}}}
        labels(first:100){nodes{name}}
        comments(first:100){nodes{author{login avatarUrl} createdAt body}}
        latestReviews(first:100){nodes{author{login avatarUrl} state}}
        latest:commits(last:1){nodes{commit{statusCheckRollup{state contexts(first:100){totalCount nodes{
          ... on CheckRun{name conclusion status}
          ... on StatusContext{context state}
        }}}}}}
      }}}";

fn details(
    api: &Repositories,
    repo: &str,
    n: u64,
    cached: Option<CachedDiff>,
    author: Option<&crate::settings::PrAuthor>,
    cancel: &AtomicBool,
) -> Result<Response, Failure> {
    let page = api.request(repo, Operation::Graph(DETAILS, Some(n)), cancel)?;
    let v = &page.data["data"]["repository"]["pullRequest"];
    if !v.is_object() {
        return Err(message("Pull request unavailable."));
    }
    let current = pull(v)
        .filter(|p| p.number == n)
        .ok_or_else(|| message("Invalid pull request response."))?;
    if current.identity.as_ref() != author
        || !matches!(v["state"].as_str(), Some("OPEN" | "MERGED"))
    {
        return Ok(Response::Closed);
    }
    let rollup = &v["latest"]["nodes"][0]["commit"]["statusCheckRollup"];
    let details = Details {
        methods: merge_methods(&v["repository"]),
        source: source(v),
        // Optional cleanup permissions must never prevent reading the review.
        deletable: if current.status == PullStatus::Merged {
            check_branch(api, repo, n, &current.branch, cancel)
                .ok()
                .flatten()
                .filter(|b| b.head == current.head)
        } else {
            None
        },
        avatars: avatars(v),
        body: Markdown::parse(&string(&v["body"])),
        created: date(&v["createdAt"]),
        labels: items(&v["labels"]["nodes"])
            .map(|label| string(&label["name"]))
            .collect(),
        merge_state: string(&v["mergeStateStatus"]),
        mergeable: v["mergeable"] == "MERGEABLE",
        comments: items(&v["comments"]["nodes"])
            .map(|c| {
                (
                    string(&c["author"]["login"]),
                    date(&c["createdAt"]),
                    Markdown::parse(&string(&c["body"])),
                )
            })
            .collect(),
        check_total: count(&rollup["contexts"]),
        check_state: string(&rollup["state"]),
        checks: items(&rollup["contexts"]["nodes"])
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
        reviews: items(&v["latestReviews"]["nodes"])
            .map(|r| (string(&r["author"]["login"]), string(&r["state"])))
            .collect(),
        conflict: v["mergeable"] == "CONFLICTING",
        changes: match cached {
            Some(diff)
                if diff.head == current.head
                    && diff.base == current.base_oid
                    && !diff.base.is_empty() =>
            {
                diff.changes
            }
            _ => {
                let mut files = changes(
                    api,
                    repo,
                    &format!("pulls/{n}/files"),
                    &current.head,
                    cancel,
                )?;
                files.revisions.base.clone_from(&current.base_oid);
                files.revisions.find_merge_base = true;
                // REST paginates by mutable PR number. Never cache pages across a push.
                let verify = "query($owner:String!,$name:String!,$number:Int!){
                    repository(owner:$owner,name:$name){pullRequest(number:$number){
                        state headRefOid baseRefOid
                    }}}";
                let latest = api.request(repo, Operation::Graph(verify, Some(n)), cancel)?;
                let revision = &latest.data["data"]["repository"]["pullRequest"];
                if revision["state"] != "OPEN" && revision["state"] != "MERGED" {
                    return Ok(Response::Closed);
                }
                if revision["state"] != v["state"]
                    || revision["headRefOid"] != current.head
                    || revision["baseRefOid"] != current.base_oid
                {
                    return Err(message(
                        "The PR changed while downloading files. Reopen it to refresh.",
                    ));
                }
                Arc::new(files)
            }
        },
    };
    Ok(Response::Details(Box::new(current), Box::new(details)))
}

#[cfg(test)]
mod tests {
    use super::{coordinates, list};

    fn revision() -> super::Revision {
        super::Revision {
            number: 7,
            base: "main".into(),
            head: "abc".into(),
            draft: false,
            method: super::MergeMethod::Merge,
            cleanup: None,
        }
    }

    struct OfflineGitHub;
    impl ureq::middleware::Middleware for OfflineGitHub {
        fn handle(
            &self,
            req: ureq::http::Request<ureq::SendBody<'_>>,
            _: ureq::middleware::MiddlewareNext<'_>,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            Ok(github_reply(req))
        }
    }

    fn merged_branch() -> serde_json::Value {
        serde_json::json!({
            "state":"MERGED","isCrossRepository":false,"headRefName":"topic/work","headRefOid":"tip",
            "baseRefName":"main","repository":{"id":"repo","defaultBranchRef":{"name":"master"},"viewerPermission":"WRITE"},
            "headRef":{"name":"topic/work","repository":{"id":"repo"},"target":{"oid":"tip"},"associatedPullRequests":{"totalCount":0}}
        })
    }

    #[test]
    fn cleanup_requires_an_unchanged_same_repo_source_branch() {
        use serde_json::json;
        let pr = merged_branch();
        assert!(super::deletable(&pr).is_some());
        for (path, value) in [
            ("/state", json!("OPEN")),
            ("/headRef", json!(null)),
            ("/isCrossRepository", json!(true)),
            ("/repository/viewerPermission", json!("READ")),
            ("/headRef/repository/id", json!("other")),
            ("/headRef/target/oid", json!("new")),
            ("/headRef/associatedPullRequests/totalCount", json!(1)),
            ("/baseRefName", json!("topic/work")),
            ("/repository/defaultBranchRef/name", json!("topic/work")),
        ] {
            let mut changed = pr.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(super::deletable(&changed).is_none(), "{path}");
        }
    }

    #[test]
    fn deletion_rechecks_open_dependents_and_pins_the_head() {
        let api = super::Repositories::fixture(OfflineGitHub);
        let run = |n, branch| {
            super::execute(
                Some(&api),
                super::Request::DeleteBranch(
                    "org/main".into(),
                    n,
                    super::Cleanup {
                        branch,
                        local: None,
                    },
                ),
                &super::AtomicBool::default(),
            )
        };
        let mut branch = super::deletable(&merged_branch()).unwrap();
        assert!(matches!(
            run(121, branch.clone()),
            Ok(super::Response::BranchDeleted(None))
        ));
        assert!(run(122, branch.clone()).is_err());
        branch.head = "old".into();
        assert!(run(121, branch).is_err());
    }

    #[test]
    fn merge_options_follow_repo_rules() {
        use super::MergeMethod::{Rebase, Squash};
        let repo = serde_json::json!({"mergeCommitAllowed":false,"squashMergeAllowed":true,"rebaseMergeAllowed":true});
        assert_eq!(super::merge_methods(&repo), [Squash, Rebase]);
    }

    #[test]
    fn remote_verification_requires_explicit_absence_and_the_same_merged_pr() {
        use serde_json::json;
        let branch = super::deletable(&merged_branch()).unwrap();
        let mut repo = json!({"id":"repo","pullRequest":merged_branch()});
        assert!(!super::remote_gone(&repo, &branch));
        repo["ref"] = json!(null);
        assert!(super::remote_gone(&repo, &branch));
        for (path, value) in [
            ("/ref", json!({"name":"topic/work"})),
            ("/id", json!("other")),
            ("/pullRequest/state", json!("OPEN")),
            ("/pullRequest/headRefOid", json!("changed")),
            ("/pullRequest/headRefName", json!("different")),
        ] {
            let mut changed = repo.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(!super::remote_gone(&changed, &branch), "{path}");
        }
    }

    #[test]
    fn local_cleanup_preserves_changed_and_checked_out_branches() {
        use crate::test_support::{TempDir, git};
        let root = TempDir::new("local-cleanup");
        git(&root, &["init", "-b", "main"]);
        git(
            &root,
            &["remote", "add", "origin", "https://github.com/org/main.git"],
        );
        git(&root, &["commit", "--allow-empty", "-m", "initial"]);
        git(&root, &["branch", "topic/work"]);
        let repo = gix::open(&root).unwrap();
        let mut branch = super::deletable(&merged_branch()).unwrap();
        let delete =
            |repo, branch| super::delete_local(&root, repo, branch, &super::AtomicBool::default());
        assert!(delete("org/main", &branch).is_none());
        branch.head = repo.head_id().unwrap().to_string();
        assert!(delete("other/repo", &branch).is_none());
        let linked = TempDir::new("cleanup-worktree");
        git(
            &root,
            &["worktree", "add", &linked.to_string_lossy(), "topic/work"],
        );
        assert!(delete("org/main", &branch).is_none());
        assert!(repo.find_reference("refs/heads/topic/work").is_ok());
        git(&linked, &["checkout", "--detach"]);
        assert!(delete("org/main", &branch).is_some());
        assert!(repo.find_reference("refs/heads/topic/work").is_err());
        assert!(repo.find_reference("refs/heads/main").is_ok());
    }

    #[test]
    fn merge_then_cleanup_keeps_merge_success_if_branch_is_unsafe() {
        use super::{MergeMethod, Request, Response};
        let api = super::Repositories::fixture(OfflineGitHub);
        for (number, method, skipped) in [
            (121, MergeMethod::Squash, false),
            (122, MergeMethod::Rebase, true),
        ] {
            let branch = super::deletable(&merged_branch()).unwrap();
            let revision = super::Revision {
                number,
                method,
                head: branch.head.clone(),
                cleanup: Some(super::Cleanup {
                    branch,
                    local: None,
                }),
                ..revision()
            };
            let result = super::execute(
                Some(&api),
                Request::Merge("org/main".into(), revision),
                &super::AtomicBool::default(),
            );
            assert!(
                matches!(result, Ok(Response::Merged(warning)) if warning.is_some() == skipped)
            );
        }
    }

    fn cleanup_reply(payload: &serde_json::Value) -> Option<serde_json::Value> {
        use serde_json::json;
        let vars = &payload["variables"];
        let query = payload["query"].as_str()?;
        if query.starts_with("mutation") {
            assert!(query.contains("updateRefs") && query.contains("beforeOid:$head"));
            assert!(query.contains("afterOid:\"0000000000000000000000000000000000000000\""));
            assert_eq!(
                vars,
                &json!({"repository":"repo","name":"refs/heads/topic/work","head":"tip"})
            );
            return Some(json!({"data":{"updateRefs":{"clientMutationId":null}}}));
        }
        if matches!(vars["number"].as_u64(), Some(121 | 122)) && vars["branch"].is_null() {
            return Some(
                json!({"data":{"repository":{"pullRequest":{"state":"OPEN","headRefOid":"tip","baseRefName":"main","isDraft":false}}}}),
            );
        }
        if vars["branch"] != "topic/work" {
            return None;
        }
        assert!(query.contains("baseRefName:$branch"));
        let count = u32::from(vars["number"] == 122);
        Some(
            json!({"data":{"repository":{"dependents":{"totalCount":count},"pullRequest":merged_branch()}}}),
        )
    }

    fn github_reply(
        req: ureq::http::Request<ureq::SendBody<'_>>,
    ) -> ureq::http::Response<ureq::Body> {
        use serde_json::{Value, json};
        assert_eq!(
            format!(
                "{}://{}",
                req.uri().scheme_str().unwrap(),
                req.uri().authority().unwrap()
            ),
            crate::github::API_ORIGIN
        );
        assert_eq!(req.headers()["Authorization"], "Bearer fixture");
        let (parts, body) = req.into_parts();
        let mut response = ureq::http::Response::builder();
        let body = || serde_json::from_reader::<_, Value>(body.into_reader()).unwrap();
        let reply = match (parts.method.as_str(), parts.uri.path()) {
            ("POST", "/graphql") => {
                let payload = body();
                if let Some(reply) = cleanup_reply(&payload) {
                    return response
                        .body(ureq::Body::builder().data(reply.to_string()))
                        .unwrap();
                }
                assert_eq!(payload["variables"]["owner"], "org");
                assert_eq!(payload["variables"]["name"], "main");
                if let Some(before) = payload["variables"]["before"].as_str() {
                    if before == "parent:lib.rs" {
                        assert_eq!(payload["variables"]["after"], "tip:lib.rs");
                        return response
                            .body(
                                ureq::Body::builder().data(
                                    json!({"data":{"repository":{
                                        "before":{"text":"a\nb\nc\n","isTruncated":false},
                                        "after":{"text":"a\nB\nc\n","isTruncated":false}
                                    }}})
                                    .to_string(),
                                ),
                            )
                            .unwrap();
                    }
                    assert_eq!(before, "merge:old.rs");
                    assert_eq!(payload["variables"]["after"], "def:changed.rs");
                    json!({"data":{"repository":{
                        "before":{"text":"first\ncontext\nbefore\nlast\n","isTruncated":false,"isBinary":false},
                        "after":{"text":"first\ncontext\nafter\nlast\n","isTruncated":false,"isBinary":false}
                    }}})
                } else if payload["variables"]["number"].is_null() {
                    let query = payload["query"].as_str().unwrap();
                    assert!(query.contains("states:[OPEN]"));
                    assert!(!query.contains("MERGED"));
                    json!({"data":{"repository":{"pullRequests":{"nodes":[{"number":7,"headRefOid":"abc","baseRefName":"main","isDraft":false}]}}}})
                } else {
                    if payload["variables"]["number"] == 120 {
                        return response.body(ureq::Body::builder().data(json!({"data":{"repository":{"pullRequest":{
                            "number":120,"state":"MERGED","title":"Annotation stories","baseRefOid":"base",
                            "headRefOid":"tip","headRefName":"codex/stories","baseRefName":"master"
                        }}}}).to_string())).unwrap();
                    }
                    assert_eq!(payload["variables"]["number"], 7);
                    json!({"data":{"repository":{"pullRequest":{"number":7,"state":"OPEN","title":"Updated","baseRefOid":"base","headRefOid":"abc","baseRefName":"main","isDraft":false,"mergeable":"MERGEABLE","comments":{"nodes":[{"author":{"login":"maya"},"body":"ok"}]},"latest":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"nodes":[{"name":"CI","conclusion":"SUCCESS"}]}}}}]}}}}})
                }
            }
            ("GET", "/repos/org/main/commits/tip") => {
                json!({"parents":[{"sha":"parent"}],"files":[{"filename":"lib.rs","status":"modified"}]})
            }
            ("GET", "/repos/org/main/compare/abc...def") => {
                assert_eq!(parts.uri.query(), Some("per_page=100&page=1"));
                response = response.header(
                    "Link",
                    format!("<{}/next>; rel=\"next\"", crate::github::API_ORIGIN),
                );
                json!({"merge_base_commit":{"sha":"merge"},"files":[{"filename":"changed.rs","previous_filename":"old.rs","status":"renamed","patch":"@@ -3 +3 @@\n-before\n+after"}]})
            }
            ("GET", "/repos/org/main/pulls/120/files") => json!([{"filename":"stories.rs"}]),
            ("GET", "/repos/org/main/pulls/7/files") => {
                if parts.uri.query() == Some("per_page=100&page=1") {
                    response = response.header(
                        "Link",
                        format!("<{}/next>; rel=\"next\"", crate::github::API_ORIGIN),
                    );
                    json!([{"filename":"one"}])
                } else {
                    assert_eq!(parts.uri.query(), Some("per_page=100&page=2"));
                    json!([{"filename":"two"}])
                }
            }
            ("PUT", "/repos/org/main/pulls/121/merge") => {
                assert_eq!(body(), json!({"sha":"tip","merge_method":"squash"}));
                json!({"merged":true})
            }
            ("PUT", "/repos/org/main/pulls/122/merge") => {
                assert_eq!(body(), json!({"sha":"tip","merge_method":"rebase"}));
                json!({"merged":true})
            }
            ("PUT", "/repos/org/main/pulls/7/merge") => {
                assert_eq!(body(), json!({"sha":"abc","merge_method":"merge"}));
                json!({"merged":true})
            }
            ("POST", "/repos/org/main/issues/7/comments") => {
                assert_eq!(body(), json!({"body":"Hello"}));
                response = response.status(201);
                json!({"user":{"login":"maya"}})
            }
            _ => unreachable!("unexpected GitHub request"),
        };
        response
            .body(ureq::Body::builder().data(reply.to_string()))
            .unwrap()
    }

    #[test]
    fn refuses_merge_when_reviewed_head_has_changed() {
        let api = super::Repositories::fixture(OfflineGitHub);
        let request = super::Request::Merge(
            "org/main".into(),
            super::Revision {
                head: "obsolete".into(),
                ..revision()
            },
        );
        let result = super::execute(
            Some(&api),
            request,
            &std::sync::atomic::AtomicBool::default(),
        );
        assert!(matches!(result, Err(super::Failure::Message(_))));
    }

    #[test]
    fn refuses_retargeted_pr_even_with_unchanged_head() {
        let api = super::Repositories::fixture(OfflineGitHub);
        let changed = || super::Revision {
            base: "release".into(),
            ..revision()
        };
        let request = super::Request::Merge("org/main".into(), changed());
        let result = super::execute(
            Some(&api),
            request,
            &std::sync::atomic::AtomicBool::default(),
        );
        assert!(matches!(result, Err(super::Failure::Message(_))));
    }

    #[test]
    fn disconnect_clears_the_review_and_draft() {
        let mut state = super::super::State::sample();
        state.repositories = Some(std::sync::Arc::new(super::Repositories::fixture(
            OfflineGitHub,
        )));
        state.draft = "private draft".into();
        state.sync_access(None, &egui::Context::default(), std::path::Path::new("."));
        assert!(state.unavailable());
        assert!(state.list.is_empty() && state.details.is_none() && state.draft.is_empty());
    }

    #[test]
    fn complete_sources_use_pr_merge_base_and_commit_first_parent_even_without_a_patch() {
        use super::{Repositories, Request, Response, document, execute};
        let api = Repositories::fixture(OfflineGitHub);
        let cancel = std::sync::atomic::AtomicBool::default();
        let repo = "org/main";
        let Ok(Response::Commit(commit)) = execute(
            Some(&api),
            Request::Commit(repo.into(), "tip".into()),
            &cancel,
        ) else {
            panic!("missing commit")
        };
        let (center, base) =
            document(&api, repo, commit.revisions, &commit.files[0], &cancel).unwrap();
        assert_eq!(base, "parent");
        assert!(
            matches!(center,crate::ui::Center::Diff{cache,..} if cache.unified.rows.len()==3 && cache.hunk_marks[0].line==2)
        );
        let mut file = commit.files[0].clone();
        file.old_path = Some("old.rs".into());
        file.path = "changed.rs".into();
        let revs = super::super::Revisions {
            base: "abc".into(),
            head: "def".into(),
            find_merge_base: true,
        };
        let (_, base) = document(&api, repo, revs, &file, &cancel).unwrap();
        assert_eq!(base, "merge");
    }

    #[test]
    fn overview_prepares_full_file_while_review_refresh_is_pending() {
        use super::{Repositories, Request, Response, execute};
        use crate::ui::pulls::{Event, State};
        let api = std::sync::Arc::new(Repositories::fixture(OfflineGitHub));
        let Ok(Response::Commit(changes)) = execute(
            Some(&api),
            Request::Compare("org/main".into(), "abc".into(), "def".into()),
            &std::sync::atomic::AtomicBool::default(),
        ) else {
            panic!("missing changes")
        };
        let mut state = State::sample();
        state.repo = "org/main".into();
        state.repositories = Some(api);
        state.details.as_mut().unwrap().changes = std::sync::Arc::new(changes);
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        let (_tx, rx) = std::sync::mpsc::channel();
        state.worker = Some(crate::ui::worker::Worker::fixture(
            std::sync::Arc::default(),
            rx,
        ));
        for _ in 0..100 {
            state.poll(&ctx, &[]);
            if matches!(
                state.changes().unwrap().patches[0],
                crate::ui::Center::Diff { .. }
            ) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(state.file.is_none() && state.hunk.is_none());
        state.handle(Event::File(0), &ctx, root);
        assert!(state.worker.is_some());
        assert!(
            matches!(state.review_document(),Some(crate::ui::Center::Diff{cache,..}) if cache.unified.rows.len()==4)
        );
    }

    #[test]
    fn comparison_opens_the_whole_file_with_only_the_edit_marked() {
        use super::{Repositories, Request, Response, execute};
        use crate::diff::LineKind::{Added, Context};
        use crate::ui::pulls::{Event, State};
        let api = std::sync::Arc::new(Repositories::fixture(OfflineGitHub));
        let Ok(Response::Commit(changes)) = execute(
            Some(&api),
            Request::Compare("org/main".into(), "abc".into(), "def".into()),
            &std::sync::atomic::AtomicBool::default(),
        ) else {
            panic!("missing comparison")
        };
        let mut state = State::sample();
        state.repo = "org/main".into();
        state.repositories = Some(api);
        state.commit = Some((
            crate::ui::commits::CommitSelection::One { oid: "def".into() },
            changes,
        ));
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        state.handle(Event::File(0), &ctx, root);
        for _ in 0..100 {
            state.poll(&ctx, &[]);
            if let crate::ui::Center::Diff { cache, parsed, .. } =
                &state.changes().unwrap().patches[0]
            {
                let lines: Vec<_> = cache
                    .unified
                    .rows
                    .iter()
                    .map(|r| (r.text.as_str(), r.kind))
                    .collect();

                assert_eq!(
                    lines,
                    [
                        ("first", Context),
                        ("context", Context),
                        ("after", Added),
                        ("last", Context)
                    ]
                );
                assert_eq!(parsed.rows.len(), 4);
                assert_eq!(parsed.rows[2].left_text.as_deref(), Some("before"));
                assert_eq!(cache.hunk_marks[0].line, 3);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("full document unavailable");
    }

    #[test]
    fn merged_tab_restores_metadata_before_approval() {
        use super::super::{Request, State};
        let mut state = State {
            repo: "org/main".into(),
            repositories: Some(std::sync::Arc::new(super::Repositories::fixture(
                OfflineGitHub,
            ))),
            ..State::default()
        };
        let ctx = egui::Context::default();
        let root = std::path::Path::new(".");
        let view = crate::shell::InternalPage::PullRequest(120).snapshot();
        state.restore(1, 120, &view, &ctx, root);
        for _ in 0..200 {
            state.poll(&ctx, &[]);
            if state.worker.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        state.restore(1, 120, &view, &ctx, root);
        assert_eq!(state.number(), Some(120));
        assert!(matches!(
            state.pending_review,
            Some(Request::Details(_, 120, ..))
        ));
        assert!(state.details.is_none());
    }

    #[test]
    fn merged_pr_remains_viewable_after_branch_removal() {
        let api = super::Repositories::fixture(OfflineGitHub);
        let request = super::Request::Details("org/main".into(), 120, None, None);
        let Ok(super::Response::Details(pull, details)) =
            super::execute(Some(&api), request, &super::AtomicBool::default())
        else {
            panic!("merged PR #120 should still load its details");
        };
        assert_eq!(pull.title, "Annotation stories");
        assert_eq!(details.changes.files[0].path, "stories.rs");
    }

    #[test]
    fn app_connection_handles_selected_repos_and_review_actions() {
        use super::{Failure, Repositories, Request, Response, execute};
        use crate::test_support::{TempDir, git};
        let root = TempDir::new("app-pulls");
        git(&root, &["init"]);
        git(
            &root,
            &["remote", "add", "origin", "git@github.com:org/main.git"],
        );
        let cancel = std::sync::atomic::AtomicBool::default();
        let list = || Request::List(root.to_path_buf());
        assert!(matches!(
            execute(None, list(), &cancel),
            Err(Failure::SignIn)
        ));
        let api = Repositories::fixture(OfflineGitHub);
        assert!(api.allows("Org/Main"));
        let run = |req| execute(Some(&api), req, &cancel);
        assert!(
            matches!(run(list()), Ok(Response::List(_, pulls)) if pulls.len()==1 && pulls[0].number==7)
        );
        let Ok(Response::Details(pull, details)) =
            run(Request::Details("org/main".into(), 7, None, None))
        else {
            panic!("expected details")
        };
        assert_eq!(pull.title, "Updated");
        assert_eq!(details.comments[0].0, "maya");
        assert_eq!(details.checks[0].1, "SUCCESS");
        assert_eq!(details.changes.files[1].path, "two");
        for (head, base, reuse) in [
            ("abc", "base", true),
            ("old", "base", false),
            ("abc", "old", false),
        ] {
            let cached = super::CachedDiff {
                head: head.into(),
                base: base.into(),
                changes: std::sync::Arc::clone(&details.changes),
            };
            let Ok(Response::Details(_, refreshed)) =
                run(Request::Details("org/main".into(), 7, Some(cached), None))
            else {
                panic!("expected refreshed details")
            };
            assert_eq!(
                std::sync::Arc::ptr_eq(&details.changes, &refreshed.changes),
                reuse
            );
        }
        let Ok(Response::Commit(range)) = run(Request::Compare(
            "org/main".into(),
            "abc".into(),
            "def".into(),
        )) else {
            panic!("expected compare")
        };
        assert_eq!(range.files[0].path, "changed.rs");
        assert_eq!(range.hunks.len(), 1);
        assert!(
            matches!(run(Request::Comment("org/main".into(),7,"Hello".into())),Ok(Response::Commented(login,_)) if login=="maya")
        );
        assert!(matches!(
            run(Request::Merge("org/main".into(), revision())),
            Ok(Response::Merged(None))
        ));
        git(
            &root,
            &[
                "remote",
                "set-url",
                "origin",
                "git@github.com:org/other.git",
            ],
        );
        assert!(matches!(run(list()), Err(Failure::Access(repo)) if repo=="org/other"));
        assert!(run(Request::Merge("org/other".into(), revision())).is_err());
    }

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
    fn next_pr_paints_cached_author_before_details_arrive() {
        use super::super::{State, page};
        let ctx = egui::Context::default();
        crate::ui::kit::install_fonts(&ctx);
        let author = serde_json::json!({"login":"fangpenlin","avatarUrl":"https://avatars.githubusercontent.com/u/42?v=4"});
        let first = serde_json::json!({"number":112,"headRefOid":"abc","author":author});
        let urls = super::avatars(&first);
        let mut state = State {
            list: list(&serde_json::json!([
                first,
                {"number":113,"headRefOid":"ee8a461","author":{"login":"fangpenlin","avatarUrl":"https://avatars.githubusercontent.com/u/42?s=96"}},
                {"number":114,"headRefOid":"def","author":{"login":"another"}}
            ])),
            ..State::default()
        };
        state.select_pull(0);
        let texture = ctx.load_texture(
            "cached",
            egui::ColorImage::filled([2, 2], egui::Color32::RED),
            egui::TextureOptions::LINEAR,
        );
        let id = texture.id();
        state
            .pictures
            .textures
            .insert(urls["fangpenlin"].clone(), texture);
        for (index, expected) in [(1, true), (2, false)] {
            state.select_pull(index);
            assert!(state.details.is_none());
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                page(ui, &state);
            });
            output.textures_delta.clear();
            let painted = output.shapes.iter().any(|s| s.shape.texture_id() == id);
            assert_eq!(painted, expected, "cached portrait on PR index {index}");
        }
    }

    #[test]
    fn maps_graphql_commit_and_draft_fields() {
        let input = serde_json::json!([{"number":14,"isDraft":true,"repository":{"id":"R1","nameWithOwner":"acme/main"},"author":{"id":"U1","login":"maya"},"headRefOid":"eafc412","commits":{"nodes":[{"commit":{"oid":"eafc412","messageHeadline":"Fix"}}]}}]);
        let rows = list(&input);
        assert!(rows[0].status == super::PullStatus::Draft);
        assert_eq!(rows[0].author, "maya");
        let key = rows[0].identity.as_ref().unwrap();
        assert_eq!(key.handle, "maya");
        assert_eq!(key.platform, "github.com");
        assert_eq!(key.repository, "acme/main");
        assert_eq!(key.repository_id, "R1");
        assert_eq!(key.account_id, "U1");
        assert_eq!(rows[0].commits[0].1, "Fix");
    }
}
