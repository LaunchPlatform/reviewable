//! Pull requests for repositories selected in the desktop GitHub App.
use super::{Changes, Markdown, Pull, PullStatus};
use crate::git::{ChangedFile, FileStat};
use crate::github::{Error, MergeMethod, Operation, Repositories};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cancel and submission compete for the same single-use permission.
/// Dropping the worker alone could hide a merge already sent to GitHub.
#[derive(Clone, Default)]
pub(super) struct MergeGate(Arc<AtomicBool>);

impl MergeGate {
    pub(super) fn available(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }

    pub(super) fn claim(&self) -> bool {
        !self.0.swap(true, Ordering::Relaxed)
    }
}

pub(super) struct Revision {
    pub(super) gate: MergeGate,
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
            gate: MergeGate::default(),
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
    RetryLocal(String, u64, Branch, std::path::PathBuf, Retry),
    Comment(String, u64, String),
}

pub(super) enum Response {
    List(String, Vec<Pull>),
    Found(Box<Pull>),
    Details(Box<Pull>, Box<Details>),
    Commit(Changes),
    Merged(Option<CleanupReport>),
    BranchDeleted(Option<CleanupReport>),
    Switched(super::Checkout, Option<CleanupReport>),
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
        github_remote(&remote)
    })
}

fn github_remote(remote: &gix::Remote<'_>) -> Option<String> {
    let url = remote.url(gix::remote::Direction::Fetch)?;
    if !url.host()?.eq_ignore_ascii_case("github.com") {
        return None;
    }
    coordinates(std::str::from_utf8(url.path.as_ref()).ok()?)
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
        Request::RetryLocal(repo, number, branch, root, retry) => {
            retry_local(api, &repo, number, branch, &root, retry, cancel)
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
            if !revision.gate.claim() {
                return Err(message("Merge cancelled."));
            }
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
            let report = revision.cleanup.and_then(|cleanup| {
                delete_branch(api, &repo, n, &cleanup, cancel).unwrap_or(Some(
                    CleanupReport::Skipped(
                        "Merged. Could not confirm deletion of the source branch on GitHub.",
                    ),
                ))
            });
            Ok(Response::Merged(report))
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
    pub default: String,
    pub repository_id: String,
    pub name: String,
    pub head: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Retry {
    Local,
    Switch,
}

pub(super) enum CleanupReport {
    CheckedOut(String),
    Skipped(&'static str),
    Warning(String),
    Refreshed(crate::git::BranchCatalog),
    RemovedWithWarning(Option<crate::git::BranchCatalog>, String),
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
) -> Result<Option<CleanupReport>, Failure> {
    let branch = &cleanup.branch;
    let check = || check_branch(api, repo, number, &branch.name, cancel);
    match check()? {
        BranchState::Present(current) if &current == branch => {
            let operation = Operation::DeleteBranch {
                repository_id: &branch.repository_id,
                branch: &branch.name,
                head: &branch.head,
            };
            let reply = api.request(repo, operation, cancel)?;
            if !reply.data["data"]["updateRefs"].is_object() {
                return Err(message("GitHub did not confirm branch deletion."));
            }
            if cleanup.local.is_some()
                && !matches!(check(), Ok(BranchState::Gone(b)) if &b == branch)
            {
                return Ok(Some(CleanupReport::Warning(
                    "Kept the local branch because GitHub did not verify the merge and remote branch removal.".into(),
                )));
            }
        }
        // GitHub may have automatically removed the source as part of the merge.
        BranchState::Gone(current) if &current == branch => {}
        _ => {
            return Err(message(
                "Branch unavailable or changed. Reopen the pull request to refresh.",
            ));
        }
    }
    Ok(cleanup
        .local
        .as_deref()
        .and_then(|root| local_cleanup(root, repo, branch, cancel)))
}

fn local_cleanup(
    root: &std::path::Path,
    repo: &str,
    branch: &Branch,
    cancel: &AtomicBool,
) -> Option<CleanupReport> {
    match delete_local(root, repo, branch, cancel) {
        Err(reason) => Some(CleanupReport::Warning(format!(
            "Remote branch removed. Local branch {} {reason}",
            branch.name
        ))),
        Ok(LocalRemoval::CheckedOut) => Some(CleanupReport::CheckedOut(format!(
            "Remote branch removed. Local branch {} is checked out here.",
            branch.name
        ))),
        Ok(LocalRemoval::ConfigLeft) => Some(CleanupReport::RemovedWithWarning(
            crate::git::branch_catalog(root).ok(),
            format!(
                "Local and remote branches {} removed. Git could not remove the local branch configuration.",
                branch.name
            ),
        )),
        Ok(LocalRemoval::Complete) => crate::git::branch_catalog(root)
            .ok()
            .map(CleanupReport::Refreshed),
    }
}

fn remote_gone(repository: &Value, branch: &Branch) -> bool {
    let pr = &repository["pullRequest"];
    repository["id"] == branch.repository_id
        && repository.get("ref") == Some(&Value::Null)
        && pr["state"] == "MERGED"
        && pr["headRefName"] == branch.name
        && pr["headRefOid"] == branch.head
}

#[derive(Debug, PartialEq, Eq)]
enum LocalRemoval {
    CheckedOut,
    Complete,
    ConfigLeft,
}

fn retry_local(
    api: &Repositories,
    repo: &str,
    number: u64,
    branch: Branch,
    root: &std::path::Path,
    retry: Retry,
    cancel: &AtomicBool,
) -> Result<Response, Failure> {
    let current = match check_branch(api, repo, number, &branch.name, cancel) {
        Ok(current) => current,
        Err(Failure::Message(msg)) => {
            return Ok(Response::BranchDeleted(Some(CleanupReport::Warning(msg))));
        }
        Err(other) => return Err(other),
    };
    if !matches!(current, BranchState::Gone(b) if b == branch) {
        let reason = "Local branch kept. GitHub could not verify the merged PR, default branch and remote removal.";
        return Ok(Response::BranchDeleted(Some(CleanupReport::Warning(
            reason.into(),
        ))));
    }
    if retry == Retry::Switch {
        if let Err(report) = switch_default(root, repo, &branch, cancel) {
            return Ok(Response::BranchDeleted(Some(report)));
        }
        let report = local_cleanup(root, repo, &branch, cancel);
        if cancel.load(Ordering::Relaxed) {
            return Err(message("Cleanup cancelled."));
        }
        let (tree, truncated) = crate::worktree::working_tree(root);
        return Ok(Response::Switched(
            super::Checkout {
                branch: branch.default,
                tree,
                truncated,
            },
            report,
        ));
    }
    Ok(Response::BranchDeleted(local_cleanup(
        root, repo, &branch, cancel,
    )))
}

fn switch_default(
    root: &std::path::Path,
    expected: &str,
    branch: &Branch,
    cancel: &AtomicBool,
) -> Result<(), CleanupReport> {
    let (repo, _) = verified_local(root, expected, branch, cancel)
        .map_err(|reason| CleanupReport::Warning(format!("Local branch {} {reason}", branch.name)))?
        .ok_or_else(|| CleanupReport::Warning("Local branch no longer exists.".into()))?;
    if repo
        .head_name()
        .ok()
        .flatten()
        .is_none_or(|head| head.as_bstr() != format!("refs/heads/{}", branch.name).as_bytes())
    {
        return Err(CleanupReport::Warning(
            "The checkout changed. Check the current branch and retry local cleanup.".into(),
        ));
    }
    let target = format!("refs/heads/{}", branch.default);
    let available = repo
        .find_reference(target.as_str())
        .is_ok_and(|r| r.name().as_bstr() == target.as_bytes() && r.try_id().is_some());
    if !available {
        return Err(CleanupReport::Warning(format!(
            "Default branch {} is unavailable locally. Switch manually and retry local cleanup.",
            branch.default
        )));
    }
    crate::git::switch_clean(root, &branch.name, &branch.head, &branch.default, cancel)
        .map_err(CleanupReport::CheckedOut)
}

fn verified_local(
    root: &std::path::Path,
    expected: &str,
    branch: &Branch,
    cancel: &AtomicBool,
) -> Result<Option<(gix::Repository, gix::ObjectId)>, String> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err("cleanup was cancelled.")
        } else {
            Ok(())
        }
    };
    check()?;
    if !repository(root)
        .ok_or("was kept because the checkout’s GitHub remote could not be verified.")?
        .eq_ignore_ascii_case(expected)
    {
        return Err("was kept because the checkout points to another repository.".into());
    }
    let repo = gix::open(root)
        .map_err(|_| "could not be checked. Could not open the local repository.")?;
    let name = format!("refs/heads/{}", branch.name);
    let oid = gix::ObjectId::from_hex(branch.head.as_bytes())
        .map_err(|_| "was kept because the PR head is invalid.")?;
    // Direct lookup may resolve a differently cased ref on a case-insensitive filesystem.
    let mut found = false;
    let read_error = "could not be checked. Git could not read the local branches.";
    for reference in repo
        .references()
        .map_err(|_| read_error)?
        .local_branches()
        .map_err(|_| read_error)?
    {
        check()?;
        let reference = reference.map_err(|_| read_error)?;
        if reference.name().as_bstr() != name.as_bytes() {
            continue;
        }
        let current = reference
            .try_id()
            .ok_or("is a symbolic ref and was kept.")?
            .detach();
        if current != oid {
            return Err(format!(
                "was kept at {current}. The merged PR head was {oid}."
            ));
        }
        let fetch = gix::remote::Direction::Fetch;
        if let Some(upstream) = reference.remote_ref_name(fetch)
            && upstream
                .map_err(|_| "has an invalid upstream branch.")?
                .as_bstr()
                != name.as_bytes()
        {
            return Err("tracks a different upstream branch and was kept.".into());
        }
        if reference.remote_name(fetch).is_some() {
            let unavailable = "was kept because its upstream repository could not be verified.";
            let remote = reference
                .remote(fetch)
                .ok_or(unavailable)?
                .map_err(|_| unavailable)?;
            if !github_remote(&remote)
                .ok_or(unavailable)?
                .eq_ignore_ascii_case(expected)
            {
                return Err("tracks another repository and was kept.".into());
            }
        }
        found = true;
        break;
    }
    check()?;
    Ok(found.then_some((repo, oid)))
}

fn delete_local(
    root: &std::path::Path,
    expected: &str,
    branch: &Branch,
    cancel: &AtomicBool,
) -> Result<LocalRemoval, String> {
    use gix::repository::branch::delete::{CheckedOutError, CleanupError};
    let Some((mut repo, oid)) = verified_local(root, expected, branch, cancel)? else {
        return Ok(LocalRemoval::Complete);
    };
    let name = format!("refs/heads/{}", branch.name);
    // gitoxide checks all worktrees and locks the ref against concurrent commits.
    let result = repo.delete_local_branches_if_unchanged([(
        name.try_into().map_err(|_| "has an invalid ref name.")?,
        gix::refs::Target::Object(oid),
    )]);
    match result {
        Ok(()) => Ok(LocalRemoval::Complete),
        Err(err) if err.downcast_any_ref::<CleanupError>().is_some() => {
            Ok(LocalRemoval::ConfigLeft)
        }
        Err(err) => {
            if let Some(busy) = err.downcast_any_ref::<CheckedOutError>() {
                if let [path] = busy.worktree_dirs.as_slice()
                    && path
                        .canonicalize()
                        .is_ok_and(|p| root.canonicalize().is_ok_and(|r| r == p))
                    && repo.head_name().ok().flatten().is_some_and(|head| {
                        head.as_bstr() == format!("refs/heads/{}", branch.name).as_bytes()
                    })
                {
                    return Ok(LocalRemoval::CheckedOut);
                }
                let paths = busy
                    .worktree_dirs
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "is checked out or in use at {paths}. Switch branches there before retrying."
                ));
            }
            Err(format!("could not be deleted. {err:#}"))
        }
    }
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
            default: string(&repo["defaultBranchRef"]["name"]),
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

enum BranchState {
    Present(Branch),
    Gone(Branch),
    Unavailable,
}

fn manual_cleanup(api: &Repositories, repo: &str, p: &Pull, cancel: &AtomicBool) -> Option<Branch> {
    // Optional cleanup permissions must never prevent reading the review.
    if p.status == PullStatus::Merged
        && let BranchState::Present(branch) =
            check_branch(api, repo, p.number, &p.branch, cancel).ok()?
        && branch.head == p.head
    {
        return Some(branch);
    }
    None
}

fn check_branch(
    api: &Repositories,
    repo: &str,
    n: u64,
    name: &str,
    cancel: &AtomicBool,
) -> Result<BranchState, Failure> {
    let page = api.request(repo, Operation::Branch(BRANCH, Some(n), name), cancel)?;
    let repository = &page.data["data"]["repository"];
    if repository["dependents"]["totalCount"] != 0
        || repository["pullRequest"]["headRefName"] != name
    {
        return Ok(BranchState::Unavailable);
    }
    let pr = &repository["pullRequest"];
    if let Some(branch) = deletable(pr) {
        return Ok(BranchState::Present(branch));
    }
    if pr.get("headRef") == Some(&Value::Null)
        && let Some(branch) = source(pr)
        && remote_gone(repository, &branch)
    {
        return Ok(BranchState::Gone(branch));
    }
    Ok(BranchState::Unavailable)
}

const BRANCH: &str = "query($owner:String!,$name:String!,$number:Int!,$branch:String!,$qualified:String!){
    repository(owner:$owner,name:$name){
        id ref(qualifiedName:$qualified){name}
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
        deletable: manual_cleanup(api, repo, &current, cancel),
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
            gate: super::MergeGate::default(),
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

    struct CleanupGitHub {
        head: String,
        deleted: super::AtomicBool,
        remote_still_present: bool,
    }

    impl ureq::middleware::Middleware for CleanupGitHub {
        fn handle(
            &self,
            req: ureq::http::Request<ureq::SendBody<'_>>,
            _: ureq::middleware::MiddlewareNext<'_>,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            Ok(ureq::http::Response::new(
                ureq::Body::builder().data(self.reply(req).to_string()),
            ))
        }
    }

    impl CleanupGitHub {
        fn reply(&self, req: ureq::http::Request<ureq::SendBody<'_>>) -> serde_json::Value {
            use super::Ordering::Relaxed;
            use serde_json::{Value, json};
            let payload: Value = serde_json::from_reader(req.into_body().into_reader()).unwrap();
            let vars = &payload["variables"];
            if payload["query"].as_str().unwrap().starts_with("mutation") {
                assert_eq!(vars["head"], self.head);
                assert!(!self.deleted.swap(true, Relaxed));
                json!({"data":{"updateRefs":{"clientMutationId":null}}})
            } else {
                assert_eq!(vars["qualified"], "refs/heads/topic/work");
                assert!(
                    payload["query"]
                        .as_str()
                        .unwrap()
                        .contains("ref(qualifiedName:$qualified)")
                );
                let mut pr = merged_branch();
                pr["headRefOid"] = json!(self.head);
                pr["headRef"]["target"]["oid"] = json!(self.head);
                let mut reference = json!({"name":"topic/work"});
                if self.deleted.load(Relaxed) {
                    pr["headRef"] = Value::Null;
                    if !self.remote_still_present {
                        reference = Value::Null;
                    }
                }
                json!({"data":{"repository":{"id":"repo","ref":reference,"dependents":{"totalCount":0},"pullRequest":pr}}})
            }
        }
    }

    #[test]
    fn local_cleanup_waits_for_confirmed_remote_removal_and_refreshes_the_picker() {
        use crate::test_support::{TempDir, git};
        let root = TempDir::new("verified-cleanup");
        git(&root, &["init", "-b", "main"]);
        git(
            &root,
            &["remote", "add", "origin", "https://github.com/org/main.git"],
        );
        git(&root, &["commit", "--allow-empty", "-m", "initial"]);
        git(&root, &["branch", "topic/work"]);
        let repo = gix::open(&*root).unwrap();
        let mut branch = super::deletable(&merged_branch()).unwrap();
        branch.head = repo.head_id().unwrap().to_string();
        for remote_still_present in [true, false] {
            let api = super::Repositories::fixture(CleanupGitHub {
                head: branch.head.clone(),
                deleted: super::AtomicBool::default(),
                remote_still_present,
            });
            let cleanup = super::Cleanup {
                branch: branch.clone(),
                local: Some(root.to_path_buf()),
            };
            let report = super::delete_branch(
                &api,
                "org/main",
                121,
                &cleanup,
                &super::AtomicBool::default(),
            )
            .unwrap();
            assert_eq!(
                repo.find_reference("refs/heads/topic/work").is_ok(),
                remote_still_present
            );
            if remote_still_present {
                assert!(matches!(report, Some(super::CleanupReport::Warning(_))));
            } else {
                assert!(
                    matches!(report, Some(super::CleanupReport::Refreshed(c)) if c.names == ["main"])
                );
            }
        }
    }

    fn checked_out_source() -> (
        crate::test_support::TempDir,
        super::Repositories,
        super::Cleanup,
    ) {
        use crate::test_support::{TempDir, git};
        let root = TempDir::new("checked-out-source");
        git(&root, &["init", "-b", "main"]);
        git(
            &root,
            &["remote", "add", "origin", "https://github.com/org/main.git"],
        );
        git(&root, &["commit", "--allow-empty", "-m", "initial"]);
        git(&root, &["branch", "master"]);
        git(&root, &["checkout", "-b", "topic/work"]);
        git(&root, &["config", "branch.topic/work.remote", "origin"]);
        git(
            &root,
            &["config", "branch.topic/work.merge", "refs/heads/topic/work"],
        );
        let repo = gix::open(&*root).unwrap();
        let mut branch = super::deletable(&merged_branch()).unwrap();
        branch.head = repo.head_id().unwrap().to_string();
        let api = super::Repositories::fixture(CleanupGitHub {
            head: branch.head.clone(),
            deleted: super::AtomicBool::default(),
            remote_still_present: false,
        });
        let cleanup = super::Cleanup {
            branch,
            local: Some(root.to_path_buf()),
        };
        let report = super::delete_branch(
            &api,
            "org/main",
            121,
            &cleanup,
            &super::AtomicBool::default(),
        )
        .unwrap();
        let Some(super::CleanupReport::CheckedOut(msg)) = report else {
            panic!("expected a local cleanup warning")
        };
        assert!(
            msg.contains("checked out") && msg.contains("topic/work"),
            "{msg}"
        );
        assert!(repo.find_reference("refs/heads/topic/work").is_ok());

        (root, api, cleanup)
    }

    #[test]
    fn switch_retry_requires_verified_removal_and_a_clean_unchanged_checkout() {
        use crate::test_support::git;
        let (root, api, cleanup) = checked_out_source();
        let repo = gix::open(&*root).unwrap();
        let retry = || {
            super::Request::RetryLocal(
                "org/main".into(),
                121,
                cleanup.branch.clone(),
                root.to_path_buf(),
                super::Retry::Switch,
            )
        };
        let recreated = super::Repositories::fixture(CleanupGitHub {
            head: cleanup.branch.head.clone(),
            deleted: super::AtomicBool::default(),
            remote_still_present: true,
        });
        let cancel = super::AtomicBool::default();
        assert!(matches!(
            super::execute(Some(&recreated), retry(), &cancel),
            Ok(super::Response::BranchDeleted(Some(
                super::CleanupReport::Warning(_)
            )))
        ));
        assert!(repo.find_reference("refs/heads/topic/work").is_ok());
        git(&root, &["checkout", "main"]);
        assert!(matches!(
            super::execute(Some(&api), retry(), &cancel),
            Ok(super::Response::BranchDeleted(Some(
                super::CleanupReport::Warning(_)
            )))
        ));
        assert_eq!(
            repo.head_name().unwrap().unwrap().as_bstr(),
            "refs/heads/main"
        );
        git(&root, &["checkout", "topic/work"]);
        let dirty = root.join("untracked");
        std::fs::write(&dirty, "keep").unwrap();
        assert!(matches!(
            super::execute(Some(&api), retry(), &cancel),
            Ok(super::Response::BranchDeleted(Some(
                super::CleanupReport::CheckedOut(_)
            )))
        ));
        assert_eq!(
            repo.head_name().unwrap().unwrap().as_bstr(),
            "refs/heads/topic/work"
        );
        std::fs::remove_file(dirty).unwrap();
        assert!(matches!(
            super::execute(Some(&api), retry(), &cancel),
            Ok(super::Response::Switched(
                _,
                Some(super::CleanupReport::Refreshed(_))
            ))
        ));
        assert_eq!(
            repo.head_name().unwrap().unwrap().as_bstr(),
            "refs/heads/master"
        );
        assert!(repo.find_reference("refs/heads/topic/work").is_err());
    }

    #[test]
    fn retry_after_manual_switch_leaves_the_users_branch_alone() {
        use crate::test_support::git;
        let (root, api, cleanup) = checked_out_source();
        let repo = gix::open(&*root).unwrap();
        let cancel = super::AtomicBool::default();
        git(&root, &["checkout", "main"]);
        let request = super::Request::RetryLocal(
            "org/main".into(),
            121,
            cleanup.branch,
            root.to_path_buf(),
            super::Retry::Local,
        );
        assert!(matches!(
            super::execute(Some(&api), request, &cancel),
            Ok(super::Response::BranchDeleted(Some(
                super::CleanupReport::Refreshed(_)
            )))
        ));
        assert_eq!(
            repo.head_name().unwrap().unwrap().as_bstr(),
            "refs/heads/main"
        );
        assert!(repo.find_reference("refs/heads/topic/work").is_err());
    }

    #[test]
    fn cleanup_of_packed_tracking_branch_after_rebase_merge() {
        use crate::test_support::{TempDir, git};
        let root = TempDir::new("packed-tracking");
        git(&root, &["init", "-b", "master"]);
        git(
            &root,
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:LaunchPlatform/reviewable.git",
            ],
        );
        git(&root, &["commit", "--allow-empty", "-m", "base"]);
        git(&root, &["checkout", "-b", "codex/pr-merge-options"]);
        git(&root, &["commit", "--allow-empty", "-m", "topic"]);
        git(
            &root,
            &[
                "update-ref",
                "refs/remotes/origin/codex/pr-merge-options",
                "HEAD",
            ],
        );
        git(
            &root,
            &["branch", "--set-upstream-to=origin/codex/pr-merge-options"],
        );
        let repo = gix::open(&*root).unwrap();
        let branch = super::Branch {
            default: "master".into(),
            repository_id: "repo".into(),
            name: "codex/pr-merge-options".into(),
            head: repo.head_id().unwrap().to_string(),
        };
        git(&root, &["checkout", "master"]);
        git(&root, &["commit", "--allow-empty", "-m", "rebased"]);
        git(&root, &["pack-refs", "--all"]);
        let result = super::delete_local(
            &root,
            "LaunchPlatform/reviewable",
            &branch,
            &super::AtomicBool::default(),
        );
        assert_eq!(result, Ok(super::LocalRemoval::Complete));
        assert!(
            gix::open(&*root)
                .unwrap()
                .find_reference("refs/heads/codex/pr-merge-options")
                .is_err()
        );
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
        let repo = gix::open(&*root).unwrap();
        let mut branch = super::deletable(&merged_branch()).unwrap();
        let delete = |repo, branch: &super::Branch| {
            super::delete_local(&root, repo, branch, &super::AtomicBool::default())
        };
        branch.head = "0".repeat(40);
        assert!(
            delete("org/main", &branch)
                .unwrap_err()
                .contains("merged PR head")
        );
        branch.head = repo.head_id().unwrap().to_string();
        assert!(delete("other/repo", &branch).is_err());
        git(
            &root,
            &["config", "branch.topic/work.merge", "refs/heads/different"],
        );
        assert!(
            delete("org/main", &branch)
                .unwrap_err()
                .contains("different upstream branch")
        );
        git(&root, &["config", "--unset", "branch.topic/work.merge"]);
        let linked = TempDir::new("cleanup-worktree");
        git(
            &root,
            &["worktree", "add", &linked.to_string_lossy(), "topic/work"],
        );
        assert!(
            delete("org/main", &branch)
                .unwrap_err()
                .contains("cleanup-worktree")
        );
        assert!(repo.find_reference("refs/heads/topic/work").is_ok());
        git(&linked, &["checkout", "--detach"]);
        assert!(delete("org/main", &branch).is_ok());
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
            (123, MergeMethod::Squash, false),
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
        if matches!(vars["number"].as_u64(), Some(121..=123)) && vars["branch"].is_null() {
            return Some(
                json!({"data":{"repository":{"pullRequest":{"state":"OPEN","headRefOid":"tip","baseRefName":"main","isDraft":false}}}}),
            );
        }
        if vars["branch"] != "topic/work" {
            return None;
        }
        assert!(query.contains("baseRefName:$branch"));
        if vars["number"] == 123 {
            let mut pr = merged_branch();
            pr["headRef"] = json!(null);
            return Some(
                json!({"data":{"repository":{"id":"repo","ref":null,"dependents":{"totalCount":0},"pullRequest":pr}}}),
            );
        }
        let count = u32::from(vars["number"] == 122);
        Some(
            json!({"data":{"repository":{"dependents":{"totalCount":count},"pullRequest":merged_branch()}}}),
        )
    }

    fn merge_reply(path: &str, body: &serde_json::Value) -> serde_json::Value {
        use serde_json::json;
        let expected = match path {
            "/repos/org/main/pulls/121/merge" | "/repos/org/main/pulls/123/merge" => {
                json!({"sha":"tip","merge_method":"squash"})
            }
            "/repos/org/main/pulls/122/merge" => json!({"sha":"tip","merge_method":"rebase"}),
            "/repos/org/main/pulls/7/merge" => json!({"sha":"abc","merge_method":"merge"}),
            _ => unreachable!("unexpected merge"),
        };
        assert_eq!(body, &expected);
        json!({"merged":true})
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
            ("PUT", path) => merge_reply(path, &body()),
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
    fn cancelled_merge_stops_after_revision_check() {
        let api = super::Repositories::fixture(OfflineGitHub);
        let revision = revision();
        assert!(revision.gate.claim());
        let result = super::execute(
            Some(&api),
            super::Request::Merge("org/main".into(), revision),
            &super::AtomicBool::default(),
        );
        assert!(matches!(result, Err(super::Failure::Message(msg)) if msg == "Merge cancelled."));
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
