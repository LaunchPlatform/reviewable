//! Pull requests for repositories selected in the desktop GitHub App.
use super::snapshot::PrComparisonLoader;
use super::{Changes, Markdown, Pull, PullStatus};
use crate::github::{Error, MergeMethod, MergeRules, Operation, Repositories};
use crate::shell::ReviewTime;
use crate::shell::markdown::DiagramBudget;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cancel and submission compete for the same single-use permission.
/// Dropping the worker alone could hide a write already sent to GitHub.
#[derive(Clone, Default)]
pub(super) struct SubmissionGate(Arc<AtomicBool>);

impl SubmissionGate {
    pub(super) fn available(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }

    pub(super) fn claim(&self) -> bool {
        !self.0.swap(true, Ordering::Relaxed)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum MergePlan {
    #[default]
    Unavailable,
    Queued,
    Single,
    History {
        queued: bool,
        base: String,
        members: Vec<StackPull>,
    },
    Stack {
        id: String,
        base: String,
        // All rows through the current PR. Only included() defines merge scope.
        pulls: Vec<StackPull>,
        remaining: Vec<StackPull>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StackPull {
    pub number: u64,
    pub title: String,
    pub head: String,
    pub status: PullStatus,
}

impl MergePlan {
    fn read(pr: &Value) -> Self {
        if pr["state"] == "MERGED" {
            return Self::stack(pr).unwrap_or_default();
        }
        match pr["isInMergeQueue"].as_bool() {
            Some(true) => Self::stack(pr).unwrap_or(Self::Queued),
            Some(false) if pr.get("stack").is_some_and(Value::is_null) => Self::Single,
            Some(false) => Self::stack(pr).unwrap_or_default(),
            None => Self::Unavailable,
        }
    }

    fn stack(pr: &Value) -> Option<Self> {
        let stack = &pr["stack"];
        let entries = stack["entries"]["nodes"].as_array()?;
        if usize::try_from(stack["size"].as_u64()?).ok()? != entries.len() {
            return None;
        }
        let mut ordered = entries.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|entry| entry["position"].as_u64());
        let mut pulls = Vec::new();
        let mut selected = None;
        let mut seen = std::collections::HashSet::new();
        for (index, entry) in ordered.into_iter().enumerate() {
            if usize::try_from(entry["position"].as_u64()?).ok()? != index + 1 {
                return None;
            }
            let member = &entry["pullRequest"];
            let number = member["number"].as_u64()?;
            if !seen.insert(number) {
                return None;
            }
            let mut status = PullStatus::from_state(member["state"].as_str()?);
            if status == PullStatus::Unavailable {
                return None;
            }
            if status == PullStatus::Open && member["isDraft"].as_bool()? {
                status = PullStatus::Draft;
            }
            pulls.push(StackPull {
                number,
                title: member["title"].as_str()?.into(),
                head: member["headRefOid"].as_str()?.into(),
                status,
            });
            if pr["number"] == number && pr["headRefOid"] == member["headRefOid"] {
                selected = Some((pulls.len(), status));
            }
        }
        let base = stack["baseRefName"].as_str()?.into();
        let (selected, status) = selected?;
        let merged = pr["state"] == "MERGED";
        if (merged && status != PullStatus::Merged) || (!merged && !status.is_open()) {
            return None;
        }
        let queued = pr["isInMergeQueue"] == true;
        if merged || queued {
            return Some(Self::History {
                queued,
                base,
                members: pulls,
            });
        }
        let remaining = pulls.split_off(selected);
        Some(Self::Stack {
            id: stack["id"].as_str()?.into(),
            base,
            pulls,
            remaining,
        })
    }

    // Keep the diagram while details refresh, even when a pending review defers that refresh.
    pub(super) fn record_merge(&mut self, number: u64, dependencies: &[u64]) {
        let merged = |n| n == number || dependencies.contains(&n);
        // A merge anywhere in the stack makes the old confirmation stale.
        // Keep the rows read-only until GitHub rechecks the new base and scope.
        if let Self::Stack {
            base,
            pulls,
            remaining,
            ..
        } = self
            && pulls
                .iter()
                .chain(remaining.iter())
                .any(|p| merged(p.number))
        {
            pulls.append(remaining);
            *self = Self::History {
                queued: false,
                base: std::mem::take(base),
                members: std::mem::take(pulls),
            };
        }
        if let Self::History { members, .. } = self {
            for member in members.iter_mut().filter(|p| merged(p.number)) {
                member.status = PullStatus::Merged;
            }
        }
    }

    pub(super) fn included(&self) -> impl Iterator<Item = &StackPull> {
        let rows: &[StackPull] = match self {
            Self::Stack { pulls, .. } => pulls,
            _ => &[],
        };
        rows.iter().filter(|pr| pr.status.is_open())
    }

    pub(super) fn ready(&self) -> bool {
        matches!(self, Self::Single | Self::Stack { .. })
    }
}

pub(super) struct Revision {
    rules: MergeRules,
    pub(super) plan: MergePlan,
    pub(super) gate: SubmissionGate,
    number: u64,
    base: String,
    head: String,
    draft: bool,
    method: Option<MergeMethod>,
    cleanup: Option<Cleanup>,
}

impl Revision {
    pub(super) fn new(
        p: &Pull,
        method: Option<MergeMethod>,
        cleanup: Option<Cleanup>,
        plan: MergePlan,
        rules: MergeRules,
    ) -> Self {
        Self {
            rules,
            plan,
            gate: SubmissionGate::default(),
            number: p.number,
            base: p.base_branch.clone(),
            head: p.head_oid.clone(),
            draft: p.status == PullStatus::Draft,
            method,
            cleanup,
        }
    }

    fn verify(&self, pr: &Value) -> Result<(), Failure> {
        if self.rules == MergeRules::Bypass && !RuleStatus::read(pr).can_bypass {
            return Err(message(
                "Rule bypass is no longer available. Reload the PR and review it again.",
            ));
        }
        if !self.plan.ready()
            || MergePlan::read(pr) != self.plan
            || (pr["isMergeQueueEnabled"] == true) != self.method.is_none()
            || pr["state"] != "OPEN"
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
    ChangeStatus(String, super::lifecycle::Change),
    Merge(String, Revision),
    DeleteBranch(String, u64, Cleanup),
    RetryLocal(String, u64, Branch, std::path::PathBuf, Retry),
    Comment(String, u64, String, String),
    WriteReview(Box<super::reviews::ReviewWrite>),
}

pub(super) enum Response {
    List(String, Vec<Pull>),
    Found(Box<Pull>),
    Details(Box<Pull>, Box<Details>),
    Commit(Changes),
    StatusChanged(u64, PullStatus, Vec<super::lifecycle::Action>),
    MergeWaiting(MergeWait),
    Merged(Option<CleanupReport>),
    BranchDeleted(Option<CleanupReport>),
    Switched(super::WorkingTreeSummary, Option<CleanupReport>),
    Reviewed,
    Closed,
    Commented(String, Option<ReviewTime>, Markdown),
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct RuleStatus {
    pub can_bypass: bool,
    pub review_required: bool,
}

impl RuleStatus {
    fn read(pr: &Value) -> Self {
        let review_required = pr["reviewDecision"] == "REVIEW_REQUIRED";
        Self {
            can_bypass: pr["viewerCanMergeAsAdmin"] == true
                && (review_required
                    || matches!(
                        pr["mergeStateStatus"].as_str(),
                        Some("BLOCKED" | "BEHIND" | "UNSTABLE")
                    )),
            review_required,
        }
    }
}

pub(super) struct Check {
    pub name: String,
    pub status: String,
    pub url: Option<url::Url>,
}

#[derive(Default)]
pub(super) struct Details {
    pub rules: RuleStatus,
    pub ranges: super::ranges::Load,
    pub actions: Vec<super::lifecycle::Action>,
    pub queue_enabled: bool,
    pub plan: MergePlan,
    pub methods: Vec<MergeMethod>,
    pub source: Option<Branch>,
    pub deletable: Option<Branch>,
    pub review: super::reviews::PrReviewState,
    pub discussion_error: Option<String>,
    pub viewer_handle: Option<String>,
    pub comment_index: super::reviews::CommentIndex,
    pub inline: Option<Vec<(String, crate::shell::ReviewComment)>>,
    pub avatars: std::collections::HashMap<String, String>,
    pub body: Markdown,
    pub comments: Vec<(String, Option<ReviewTime>, Markdown)>,
    pub created: Option<ReviewTime>,
    pub labels: Vec<String>,
    pub merge_state: String,
    pub mergeable: bool,
    pub check_total: usize,
    pub check_state: String,
    pub checks: Vec<Check>,
    pub review_total: usize,
    pub reviews: Vec<(String, String)>,
    pub changes: Arc<Changes>,
    pub conflict: bool,
}

impl Details {
    pub(super) fn load_comments(
        &mut self,
        pr: &Value,
        repo: &str,
        cancel: &AtomicBool,
        budget: &mut DiagramBudget,
    ) {
        let inline = inline_comments(pr, repo, &self.changes, cancel, budget);
        self.comment_index = super::reviews::CommentIndex::build(
            &self.changes.files,
            &inline,
            &self.review.pending_comments,
        );
        for (path, total) in comment_counts(pr, &self.changes) {
            let count = self.comment_index.counts.entry(path).or_default();
            *count = (*count).max(total);
        }
        self.inline = Some(inline);
    }
}

#[derive(Debug)]
pub(super) enum Failure {
    NoRemote,
    Network,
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

pub(super) fn repository(root: &std::path::Path) -> Option<String> {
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
            Error::Restricted => message("This repository is outside the GitHub App installation."),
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

fn list(v: &Value) -> Option<Vec<Pull>> {
    v.as_array()?.iter().map(pull).collect()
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

fn stack_entry(entry: &Value) -> Option<super::StackEntry> {
    let number = entry["stack"]["number"].as_u64()?;
    let position = entry["position"].as_u64()?;
    let size = entry["stack"]["size"].as_u64()?;
    (number > 0 && (1..=size).contains(&position)).then_some(super::StackEntry {
        number,
        position,
        size,
    })
}

fn pull(p: &Value) -> Option<Pull> {
    Some(Pull {
        stack: stack_entry(&p["stackEntry"]),
        pending_count: super::reviews::pending_count(p),
        number: p["number"].as_u64()?,
        title: string(&p["title"]),
        author: string(&p["author"]["login"]),
        avatar_url: avatar_url(&p["author"]),
        identity: author_identity(p),
        trusted: false,
        base_branch: string(&p["baseRefName"]),
        base_oid: string(&p["baseRefOid"]),
        head_branch: string(&p["headRefName"]),
        cross_repository: p["isCrossRepository"] == true,
        head_oid: p["headRefOid"].as_str()?.to_owned(),
        // The open-only list omits state. Details and lookup require it.
        status: match PullStatus::from_state(p["state"].as_str().unwrap_or("OPEN")) {
            PullStatus::Open if p["isDraft"] == true => PullStatus::Draft,
            status => status,
        },
        commit_total: count(&p["commits"]),
        commits: items(&p["commits"]["nodes"])
            .map(|c| &c["commit"])
            .map(|c| (string(&c["oid"]), string(&c["messageHeadline"])))
            .collect(),
    })
}

pub(super) fn fetch_url(root: &std::path::Path, expected: &str) -> Option<String> {
    let repo = gix::open(root).ok()?;
    let mut names: Vec<_> = repo
        .remote_names()
        .iter()
        .map(ToString::to_string)
        .collect();
    names.sort_by_key(|s| s != "origin");
    names.iter().find_map(|name| {
        let r = repo.try_find_remote(name.as_str())?.ok()?;
        if !github_remote(&r)?.eq_ignore_ascii_case(expected) {
            return None;
        }
        let url = r.url(gix::remote::Direction::Fetch)?;
        matches!(url.scheme, gix::url::Scheme::Https | gix::url::Scheme::Ssh)
            .then(|| url.to_string())
    })
}

macro_rules! merge_fields {
    () => {
        "viewerCanMergeAsAdmin reviewDecision mergeStateStatus isMergeQueueEnabled isInMergeQueue stack{id baseRefName size entries(first:100){nodes{
            position pullRequest{number title state headRefOid isDraft}
        }}}"
    };
}
const MERGE_CHECK: &str = concat!(
    "query($owner:String!,$name:String!,$number:Int!){
                repository(owner:$owner,name:$name){pullRequest(number:$number){
                    number state headRefOid baseRefName isDraft ",
    merge_fields!(),
    "
                }}}"
);

const LIST: &str = "query($owner:String!,$name:String!){
  repository(owner:$owner,name:$name){
    pullRequests(first:100,states:[OPEN],orderBy:{field:CREATED_AT,direction:DESC}){
      nodes{stackEntry{position stack{number size}}
        pending:reviews(first:1,states:[PENDING]){nodes{viewerDidAuthor comments(first:1){totalCount}}}
        number title author{login avatarUrl ... on User{id}} repository{id nameWithOwner} isDraft isCrossRepository baseRefName baseRefOid headRefName headRefOid
        commits(first:100){totalCount nodes{commit{oid messageHeadline}}}}
    }
  }
}";

pub(super) fn execute(
    api: Option<&Arc<Repositories>>,
    req: Request,
    cancel: &AtomicBool,
) -> Result<Response, Failure> {
    execute_with(api, req, &PrComparisonLoader::default(), cancel)
}

pub(super) fn execute_with(
    api: Option<&Arc<Repositories>>,
    req: Request,
    checkout: &PrComparisonLoader,
    cancel: &AtomicBool,
) -> Result<Response, Failure> {
    use crate::diagnostics::{Level, event, scope};
    let _scope = scope("pulls", "execute");
    let name = match &req {
        Request::List(_) => "list",
        Request::Lookup(..) => "lookup",
        Request::Details(..) => "details",
        Request::Compare(..) => "compare",
        Request::Commit(..) => "commit",
        Request::DeleteBranch(..) => "delete_branch",
        Request::RetryLocal(..) => "retry_local",
        Request::ChangeStatus(..) => "change_status",
        Request::Merge(..) => "merge",
        Request::Comment(..) => "comment",
        Request::WriteReview(_) => "review",
    };
    event(Level::Info, "pulls", name);
    let result = execute_request(api, req, checkout, cancel);
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        event(Level::Debug, "pulls", "cancelled");
    } else if result.is_err() {
        event(Level::Error, "pulls", "failed");
    } else {
        event(Level::Info, "pulls", "complete");
    }
    result
}

enum MergeOutcome {
    Merged,
    Waiting(MergeWait),
}

fn submit_merge(
    api: &Repositories,
    repo: &str,
    revision: &Revision,
    cancel: &AtomicBool,
) -> Result<MergeOutcome, Failure> {
    let n = revision.number;
    let mut reply = match api.request(
        repo,
        Operation::Merge(n, &revision.head, revision.method, revision.rules),
        cancel,
    ) {
        Ok(page) => page,
        Err(Error::MergeUnknown | Error::Network | Error::Invalid) => {
            return Ok(MergeOutcome::Waiting(MergeWait::Unknown));
        }
        Err(error) => return Err(error.into()),
    };
    let mut request_id = None;
    let mut attempts = 0;
    loop {
        match reply.data["status"].as_str() {
            Some("merged") => return Ok(MergeOutcome::Merged),
            Some("enqueued") => return Ok(MergeOutcome::Waiting(MergeWait::Queued)),
            Some("pending") if attempts < 30 => {
                let Some(id) = reply.data["details"]["uuid"]
                    .as_str()
                    .and_then(|s| uuid::Uuid::parse_str(s).ok())
                else {
                    return Ok(MergeOutcome::Waiting(MergeWait::Unknown));
                };
                if *request_id.get_or_insert(id) != id {
                    return Ok(MergeOutcome::Waiting(MergeWait::Unknown));
                }
                for _ in 0..10 {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(MergeOutcome::Waiting(MergeWait::Unknown));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                let next = match api.request(repo, Operation::MergeResult(n, id), cancel) {
                    Ok(page) => page,
                    Err(error @ Error::Api(_)) => return Err(error.into()),
                    Err(_) => {
                        return Ok(MergeOutcome::Waiting(MergeWait::Unknown));
                    }
                };
                reply = next;
                attempts += 1;
            }
            _ => return Ok(MergeOutcome::Waiting(MergeWait::Unknown)),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum MergeWait {
    Queued,
    Unknown,
}

fn execute_request(
    api: Option<&Arc<Repositories>>,
    req: Request,
    checkout: &PrComparisonLoader,
    cancel: &AtomicBool,
) -> Result<Response, Failure> {
    let api = api.ok_or(Failure::SignIn)?;
    match req {
        Request::List(root) => {
            let repo = repository(&root).ok_or(Failure::NoRemote)?;
            if !api.allows(&repo) {
                return Err(Failure::Access(repo));
            }
            let page = match api.request(&repo, Operation::Graph(LIST, None), cancel) {
                Err(Error::Network) => return Err(Failure::Network),
                Err(Error::Restricted) => return Err(Failure::Access(repo)),
                result => result?,
            };
            let nodes = &page.data["data"]["repository"]["pullRequests"]["nodes"];
            let pulls = list(nodes).ok_or(Error::Invalid)?;
            Ok(Response::List(repo, pulls))
        }
        Request::Lookup(repo, n) => {
            let query = "query($owner:String!,$name:String!,$number:Int!){
                repository(owner:$owner,name:$name){pullRequest(number:$number){
                    stackEntry{position stack{number size}}
                    pending:reviews(first:1,states:[PENDING]){nodes{viewerDidAuthor comments(first:1){totalCount}}}
                    state number title author{login avatarUrl ... on User{id}} repository{id nameWithOwner}
                    isDraft isCrossRepository baseRefName baseRefOid headRefName headRefOid
                    commits(first:100){totalCount nodes{commit{oid messageHeadline}}}
                }}}";
            let page = api.request(&repo, Operation::Graph(query, Some(n)), cancel)?;
            let pr = &page.data["data"]["repository"]["pullRequest"];
            pull(pr)
                .filter(|p| {
                    p.number == n && pr["state"].is_string() && p.status != PullStatus::Unavailable
                })
                .map(|p| Response::Found(Box::new(p)))
                .ok_or_else(|| message("Pull request unavailable."))
        }
        Request::Details(repo, n, cached, author) => {
            let run = |cached| details(api, &repo, n, cached, author.as_deref(), checkout, cancel);
            match run(cached) {
                Err(Failure::Message(m)) if m == crate::git::review::MOVED => run(None),
                other => other,
            }
        }
        Request::Compare(repo, base, head) => Ok(Response::Commit(checkout.changes(
            &repo,
            checkout.target.as_ref().ok_or(Failure::NoRemote)?,
            Some((Some(&base), &head)),
            cancel,
        )?)),
        Request::Commit(repo, sha) => Ok(Response::Commit(checkout.changes(
            &repo,
            checkout.target.as_ref().ok_or(Failure::NoRemote)?,
            Some((None, &sha)),
            cancel,
        )?)),
        Request::DeleteBranch(repo, number, cleanup) => {
            delete_branch(api, &repo, number, &cleanup, cancel).map(Response::BranchDeleted)
        }
        Request::RetryLocal(repo, number, branch, root, retry) => {
            retry_local(api, &repo, number, branch, &root, retry, cancel)
        }
        Request::ChangeStatus(repo, change) => change.send(api, &repo, cancel),
        Request::Merge(repo, revision) => {
            // The merge endpoint checks the head SHA, but cannot pin the target branch.
            let n = revision.number;
            let page = api.request(&repo, Operation::Graph(MERGE_CHECK, Some(n)), cancel)?;
            revision.verify(&page.data["data"]["repository"]["pullRequest"])?;
            if !revision.gate.claim() {
                return Err(message("Merge cancelled."));
            }
            if let MergeOutcome::Waiting(wait) = submit_merge(api, &repo, &revision, cancel)? {
                return Ok(Response::MergeWaiting(wait));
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
        Request::WriteReview(write) => {
            write.send(api, cancel)?;
            Ok(Response::Reviewed)
        }
        Request::Comment(repo, n, head, body) => {
            let reply = api.request(&repo, Operation::Comment(n, &head, &body), cancel)?;
            Ok(Response::Commented(
                string(&reply.data["user"]["login"]),
                review_time(&reply.data["created_at"], &reply.data["html_url"]),
                Markdown::parse_cancelable(&body, cancel, &mut DiagramBudget::default()),
            ))
        }
    }
}

fn avatars(pr: &Value) -> std::collections::HashMap<String, String> {
    std::iter::once(pr)
        .chain(items(&pr["latestReviews"]["nodes"]))
        .chain(items(&pr["comments"]["nodes"]))
        .chain(items(&pr["reviewThreads"]["nodes"]).flat_map(|t| items(&t["comments"]["nodes"])))
        .filter_map(|item| {
            let author = &item["author"];
            Some((author["login"].as_str()?.to_owned(), avatar_url(author)?))
        })
        .collect()
}

fn review_time(created: &Value, url: &Value) -> Option<ReviewTime> {
    Some(ReviewTime {
        created: created.as_str()?.parse().ok()?,
        url: string(url),
    })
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
                number,
                repository_id: &branch.repository_id,
                branch: &branch.name,
                head: &branch.head,
            };
            api.request(repo, operation, cancel)?;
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
            super::WorkingTreeSummary {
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
            check_branch(api, repo, p.number, &p.head_branch, cancel).ok()?
        && branch.head == p.head_oid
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

const DETAILS: &str = concat!("query($owner:String!,$name:String!,$number:Int!){
      viewer{login avatarUrl}
      repository(owner:$owner,name:$name){pullRequest(number:$number){
        ", merge_fields!(), "
        stackEntry{position stack{number size}}
        id viewerDidAuthor viewerCanClose viewerCanReopen body createdAt url mergeable number title author{login avatarUrl ... on User{id}}
        isCrossRepository repository{id nameWithOwner viewerPermission defaultBranchRef{name}
            mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed}
        headRefOid headRefName baseRefName baseRefOid isDraft state
        commits(first:100){totalCount nodes{commit{oid messageHeadline}}}
        labels(first:100){nodes{name}}
        comments(first:100){nodes{author{login avatarUrl} createdAt url body}}
        pending:reviews(first:1,states:[PENDING]){nodes{id viewerDidAuthor body comments(first:100){
            totalCount pageInfo{hasNextPage endCursor}
            nodes{id viewerCanUpdate lastEditedAt viewerCanDelete path subjectType line startLine originalLine body replyTo{id} outdated}}}}
        reviewThreads(first:100){nodes{id path subjectType line startLine diffSide isOutdated isResolved viewerCanResolve viewerCanUnresolve
            comments(first:100){totalCount nodes{id viewerCanUpdate lastEditedAt viewerCanDelete fullDatabaseId state createdAt url author{login avatarUrl} body}}}}
        latestReviews(first:100){totalCount nodes{author{login avatarUrl} state}}
        latest:commits(last:1){nodes{commit{statusCheckRollup{state contexts(first:100){totalCount nodes{
          ... on CheckRun{name conclusion status detailsUrl permalink}
          ... on StatusContext{context state targetUrl}
        }}}}}}
      }}}");

fn discussion_path<'a>(thread: &'a Value, changes: &'a Changes) -> Option<&'a str> {
    let path = thread["path"].as_str()?;
    Some(if thread["subjectType"] == "FILE" {
        super::file_comment::current_path(path, changes)
    } else {
        path
    })
}

// File-level threads need no line anchor. GitHub's total also includes replies
// beyond the first page we render inline.
fn comment_counts(pr: &Value, changes: &Changes) -> std::collections::HashMap<String, usize> {
    let mut counts = std::collections::HashMap::new();
    for thread in items(&pr["reviewThreads"]["nodes"]) {
        if thread["isOutdated"] == true && thread["subjectType"] != "FILE" {
            continue;
        }
        if let Some(path) = discussion_path(thread, changes) {
            *counts.entry(path.to_owned()).or_default() += count(&thread["comments"]);
        }
    }
    counts
}

// Thread coordinates are valid only for the current PR comparison.
pub(super) fn inline_comments(
    pr: &Value,
    repo: &str,
    changes: &Changes,
    cancel: &AtomicBool,
    budget: &mut DiagramBudget,
) -> Vec<(String, crate::shell::ReviewComment)> {
    use crate::diff::SourceSide;
    use crate::shell::InlineDraft;
    let mut comments = Vec::new();
    let line = |v: &Value| {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
    };
    for thread in items(&pr["reviewThreads"]["nodes"]) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(path) = discussion_path(thread, changes) else {
            continue;
        };
        if thread["isOutdated"] == true && thread["subjectType"] != "FILE" {
            continue;
        }
        let anchor = (thread["subjectType"] == "FILE")
            .then(|| {
                super::file_comment::anchor(
                    thread["comments"]["nodes"][0]["body"].as_str()?,
                    path,
                    pr,
                    repo,
                    changes,
                )
            })
            .flatten();
        let (origin, start, end) = if let Some(a) = &anchor {
            (a.origin, a.start, a.end)
        } else if thread["subjectType"] == "FILE" {
            (SourceSide::After, 0, 0)
        } else {
            let Some(end) = line(&thread["line"]) else {
                continue;
            };
            let origin = match thread["diffSide"].as_str() {
                Some("LEFT") => SourceSide::Before,
                Some("RIGHT") => SourceSide::After,
                _ => continue,
            };
            (origin, line(&thread["startLine"]).unwrap_or(end), end)
        };
        let oid = if origin.is_before() {
            &pr["baseRefOid"]
        } else {
            &pr["headRefOid"]
        };
        let mut draft = InlineDraft::from_lines(path, start, end, origin);
        draft.address = crate::symbols::line_note_address(oid.as_str(), path, start, end);
        let root = comments.len();
        for node in items(&thread["comments"]["nodes"]) {
            if cancel.load(Ordering::Relaxed) {
                return comments;
            }
            let Some(id) = node["id"].as_str() else {
                continue;
            };
            let mut comment = draft.take_comment();
            comment.edit_id = (node["viewerCanUpdate"] == true).then(|| id.to_owned());
            comment.last_edited_at = node["lastEditedAt"].as_str().map(str::to_owned);
            if end == 0 && (anchor.is_some() || thread["isOutdated"] == true) {
                comment.subject = crate::shell::CommentSubject::OutdatedFile;
            }
            comment.delete_id = (node["viewerCanDelete"] == true).then(|| id.to_owned());
            comment.time = review_time(&node["createdAt"], &node["url"]);
            comment.author = format!("@{}", node["author"]["login"].as_str().unwrap_or("ghost"));
            comment.body = string(&node["body"]);
            if draft.root_comment_index.is_none()
                && end != 0
                && let Some(a) = &anchor
            {
                comment.github_body = Some(std::mem::replace(&mut comment.body, a.text.to_owned()));
            }
            comment.markdown = Some(Arc::new(
                crate::shell::markdown::Markdown::parse_cancelable(&comment.body, cancel, budget),
            ));
            comment.github_thread_id = string(&thread["id"]);
            comment.resolved = thread["isResolved"] == true;
            comment.can_toggle = thread[if comment.resolved {
                "viewerCanUnresolve"
            } else {
                "viewerCanResolve"
            }] == true;
            let database = &node["fullDatabaseId"];
            comment.database_id = database
                .as_u64()
                .or_else(|| database.as_str()?.parse().ok());
            comment.submitted = node["state"] != "PENDING";
            comments.push((id.to_owned(), comment));
            draft.root_comment_index = Some(root);
        }
    }
    comments
}

fn checks(rollup: &Value) -> Vec<Check> {
    items(&rollup["contexts"]["nodes"])
        .map(|c| {
            let field = |keys: &[&str]| {
                keys.iter()
                    .find_map(|k| c[*k].as_str().filter(|s| !s.is_empty()))
                    .unwrap_or("Pending")
                    .to_owned()
            };
            let url = ["detailsUrl", "targetUrl", "permalink"]
                .iter()
                .filter_map(|key| url::Url::parse(c[*key].as_str()?).ok())
                .find(|url| {
                    matches!(url.scheme(), "https" | "http")
                        && url.username().is_empty()
                        && url.password().is_none()
                });
            Check {
                name: field(&["name", "context"]),
                status: field(&["conclusion", "state", "status"]),
                url,
            }
        })
        .collect()
}

// Git owns the documents, file order and hunk navigation. Only GitHub knows
// which context its review endpoints accept. Match the two lists by path.
fn download_ranges(
    api: &Repositories,
    repo: &str,
    number: u64,
    cancel: &AtomicBool,
    parent: &AtomicBool,
) -> Result<std::collections::HashMap<String, super::ranges::Ranges>, Failure> {
    let _timer = crate::timing::Stage::worker("download-ranges");
    let mut ranges = std::collections::HashMap::new();
    for page in 1..=30 {
        if parent.load(Ordering::Relaxed) {
            return Err(message("Cancelled"));
        }
        let response = api.request(repo, Operation::ReviewFiles(number, page), cancel)?;
        for file in response
            .data
            .as_array()
            .ok_or_else(|| message("Could not read GitHub review ranges."))?
        {
            if cancel.load(Ordering::Relaxed) || parent.load(Ordering::Relaxed) {
                return Err(message("Cancelled"));
            }
            if let (Some(path), Some(patch)) = (file["filename"].as_str(), file["patch"].as_str()) {
                let parsed = crate::diff::parse_rows(patch);
                ranges.insert(
                    path.to_owned(),
                    super::ranges::Ranges::from_patch(&parsed.lines),
                );
            }
        }
        if !response.more {
            break;
        }
    }
    Ok(ranges)
}

// Keep the REST request parallel to Git. The download belongs to this
// comparison and is dropped immediately on Git failure or cancellation.
fn with_download(
    api: &Arc<Repositories>,
    repo: &str,
    number: u64,
    parent: Arc<AtomicBool>,
    compare: impl FnOnce() -> Result<Changes, Failure>,
) -> Result<(Changes, super::ranges::Load), Failure> {
    let api = Arc::clone(api);
    let repo = repo.to_owned();
    let download = super::Worker::spawn(
        "review-ranges",
        || {},
        move |stop| download_ranges(&api, &repo, number, stop, &parent),
    )
    .ok();
    Ok((
        compare()?,
        super::ranges::Load {
            download,
            ..Default::default()
        },
    ))
}

pub(super) fn validate_ranges(
    api: &Repositories,
    repo: &str,
    target: &crate::git::review::PrFetchTarget,
    download: Option<super::ranges::Job>,
    cancel: &AtomicBool,
) -> Result<super::ranges::Map, Failure> {
    let _timer = crate::timing::Stage::worker("review-ranges");
    let ranges = match download {
        Some(worker) => worker
            .wait_on_worker(cancel)
            .ok_or_else(|| message("Review range worker stopped."))?,
        None => download_ranges(api, repo, target.number, cancel, cancel),
    }?;
    let _validate = crate::timing::Stage::worker("validate-ranges");
    // REST pages are addressed by PR number, so a push can invalidate them.
    let query = "query($owner:String!,$name:String!,$number:Int!){
        repository(owner:$owner,name:$name){pullRequest(number:$number){state headRefOid baseRefOid}}}";
    let check = api.request(repo, Operation::Graph(query, Some(target.number)), cancel)?;
    let current = &check.data["data"]["repository"]["pullRequest"];
    if current["headRefOid"] != target.head_oid
        || current["baseRefOid"] != target.base_oid
        || PullStatus::from_state(current["state"].as_str().unwrap_or_default())
            == PullStatus::Unavailable
    {
        return Err(message(
            "The PR changed while loading review ranges. Reopen it to refresh.",
        ));
    }
    Ok(ranges)
}

fn details(
    api: &Arc<Repositories>,
    repo: &str,
    n: u64,
    cached: Option<CachedDiff>,
    author: Option<&crate::settings::PrAuthor>,
    checkout: &PrComparisonLoader,
    cancel: &AtomicBool,
) -> Result<Response, Failure> {
    let metadata = checkout.progress.enter(crate::timing::Phase::Metadata);
    let page = api.request(repo, Operation::Graph(DETAILS, Some(n)), cancel)?;
    let v = &page.data["data"]["repository"]["pullRequest"];
    if !v.is_object() {
        return Err(message("Pull request unavailable."));
    }
    let current = pull(v)
        .filter(|p| p.number == n)
        .ok_or_else(|| message("Invalid pull request response."))?;
    if current.identity.as_ref() != author
        || !v["state"].is_string()
        || current.status == PullStatus::Unavailable
    {
        return Ok(Response::Closed);
    }
    let rollup = &v["latest"]["nodes"][0]["commit"]["statusCheckRollup"];
    let mut ranges = super::ranges::Load::default();
    let changes = match cached {
        Some(diff)
            if diff.head == current.head_oid
                && diff.base == current.base_oid
                && !diff.base.is_empty() =>
        {
            diff.changes
        }
        _ => {
            drop(metadata);
            let compare = || checkout.changes(repo, &(&current).into(), None, cancel);
            let (changes, load) = with_download(
                api,
                repo,
                current.number,
                Arc::clone(&checkout.parent),
                compare,
            )?;
            ranges = load;
            Arc::new(changes)
        }
    };
    // Description, conversation and inline replies are retained together.
    let mut budget = DiagramBudget::default();
    let mut details = Details {
        discussion_error: None,
        actions: super::lifecycle::actions(v),
        rules: RuleStatus::read(v),
        queue_enabled: v["isMergeQueueEnabled"] == true,
        plan: MergePlan::read(v),
        methods: merge_methods(&v["repository"]),
        source: source(v),
        deletable: manual_cleanup(api, repo, &current, cancel),
        review: super::reviews::load(api, repo, v, cancel, Some(&changes))?,
        viewer_handle: page.data["data"]["viewer"]["login"]
            .as_str()
            .filter(|login| !login.is_empty())
            .map(|login| format!("@{login}")),
        inline: None,
        comment_index: super::reviews::CommentIndex::default(),
        avatars: avatars(v)
            .into_iter()
            .chain(avatar_url(&page.data["data"]["viewer"]).map(|url| (String::new(), url)))
            .collect(),
        body: Markdown::parse_cancelable(&string(&v["body"]), cancel, &mut budget),
        created: review_time(&v["createdAt"], &v["url"]),
        labels: items(&v["labels"]["nodes"])
            .map(|label| string(&label["name"]))
            .collect(),
        merge_state: string(&v["mergeStateStatus"]),
        mergeable: v["mergeable"] == "MERGEABLE",
        comments: items(&v["comments"]["nodes"])
            .take_while(|_| !cancel.load(Ordering::Relaxed))
            .map(|c| {
                (
                    string(&c["author"]["login"]),
                    review_time(&c["createdAt"], &c["url"]),
                    Markdown::parse_cancelable(&string(&c["body"]), cancel, &mut budget),
                )
            })
            .collect(),
        check_total: count(&rollup["contexts"]),
        check_state: string(&rollup["state"]),
        checks: checks(rollup),
        review_total: count(&v["latestReviews"]),
        reviews: items(&v["latestReviews"]["nodes"])
            .map(|r| (string(&r["author"]["login"]), string(&r["state"])))
            .collect(),
        conflict: v["mergeable"] == "CONFLICTING",
        changes,
        ranges,
    };
    details.load_comments(v, repo, cancel, &mut budget);
    Ok(Response::Details(Box::new(current), Box::new(details)))
}

#[cfg(test)]
mod tests {
    use super::{coordinates, list};

    #[test]
    fn open_list_groups_interleaved_stacks_without_renumbering_filtered_members() {
        use crate::ui::pulls::State;
        use serde_json::json;

        let entry =
            |number, position| json!({"position":position, "stack":{"number":number,"size":3}});
        let row = |number, stack| json!({"number":number, "headRefOid":"abc", "stackEntry":stack});
        let rows = list(&json!([
            row(10, entry(1, 3)),
            row(9, json!(null)),
            row(8, entry(2, 2)),
            row(7, entry(1, 1)),
            row(6, entry(3, 0)),
            row(5, entry(2, 1)),
            row(4, entry(1, 2)),
        ]))
        .unwrap();
        let mut state = State::default();
        state.apply_response(
            &egui::Context::default(),
            &[],
            Ok(super::Response::List("a/b".into(), rows)),
        );
        assert_eq!(
            state
                .open_pulls()
                .map(|(_, p)| p.number)
                .collect::<Vec<_>>(),
            [7, 4, 10, 9, 5, 8, 6]
        );
        state.set_filter("#8".into());
        let rows = state.zen_rows();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].label.contains("Stack 2 · 2/3"));
        assert_eq!(state.zen_open(8), Some(crate::ui::pulls::Event::Open(5)));
    }

    fn revision() -> super::Revision {
        super::Revision {
            rules: super::MergeRules::Enforce,
            plan: super::MergePlan::Single,
            gate: super::SubmissionGate::default(),
            number: 7,
            base: "main".into(),
            head: "abc".into(),
            draft: false,
            method: Some(super::MergeMethod::Merge),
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

    #[test]
    fn review_tree_reads_pinned_git_objects_offline() {
        use crate::test_support::{TempDir, git};
        let root = TempDir::with_files("review-tree", &[("lib.rs", "fn pinned() {}")]);
        git(&root, &["init"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);
        let oid = gix::open(&*root).unwrap().head_id().unwrap().to_string();
        root.write("lib.rs", "fn dirty() {}");
        let tree = super::super::tree::load(&oid, &root, &super::AtomicBool::default()).unwrap();
        assert_eq!(tree.sources["lib.rs"], "fn pinned() {}");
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
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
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
            let api = std::sync::Arc::new(super::Repositories::fixture(CleanupGitHub {
                head: branch.head.clone(),
                deleted: super::AtomicBool::default(),
                remote_still_present,
            }));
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
        std::sync::Arc<super::Repositories>,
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
        let api = std::sync::Arc::new(super::Repositories::fixture(CleanupGitHub {
            head: branch.head.clone(),
            deleted: super::AtomicBool::default(),
            remote_still_present: false,
        }));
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
        let recreated = std::sync::Arc::new(super::Repositories::fixture(CleanupGitHub {
            head: cleanup.branch.head.clone(),
            deleted: super::AtomicBool::default(),
            remote_still_present: true,
        }));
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
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
        for (number, method, skipped) in [
            (121, MergeMethod::Squash, false),
            (122, MergeMethod::Rebase, true),
            (123, MergeMethod::Squash, false),
        ] {
            let branch = super::deletable(&merged_branch()).unwrap();
            let revision = super::Revision {
                plan: if number == 121 {
                    super::MergePlan::read(&stacked_pr())
                } else {
                    super::MergePlan::Single
                },
                number,
                method: Some(method),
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

    fn stacked_pr() -> serde_json::Value {
        serde_json::json!({"number":121,"state":"OPEN","isDraft":false,"isInMergeQueue":false,
            "headRefOid":"tip","baseRefName":"main",
            "stack":{"id":"S1","size":2,"baseRefName":"main","entries":{"nodes":[
                {"position":1,"pullRequest":{"number":121,"title":"Base","headRefOid":"tip","isDraft":false,"state":"OPEN"}},
                {"position":2,"pullRequest":{"number":124,"title":"Next","headRefOid":"other","isDraft":false,"state":"OPEN"}}
            ]}}
        })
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
            assert!(query.contains("stack{") && query.contains("position pullRequest"));
            if vars["number"] == 121 {
                return Some(json!({"data":{"repository":{"pullRequest":stacked_pr()}}}));
            }
            return Some(
                json!({"data":{"repository":{"pullRequest":{"stack":null,"isInMergeQueue":false,"state":"OPEN","headRefOid":"tip","baseRefName":"main","isDraft":false}}}}),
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
            "/repos/org/main/pulls/121/merge-async" | "/repos/org/main/pulls/123/merge-async" => {
                json!({"sha":"tip","merge_method":"squash"})
            }
            "/repos/org/main/pulls/122/merge-async" => json!({"sha":"tip","merge_method":"rebase"}),
            "/repos/org/main/pulls/129/merge-async" => {
                json!({"sha":"abc","merge_method":"squash","bypass_rules":true})
            }
            "/repos/org/main/pulls/7/merge-async" => json!({"sha":"abc","merge_method":"merge"}),
            _ => unreachable!("unexpected merge"),
        };
        assert_eq!(body, &expected);
        json!({"status":"merged","details":{"sha":"result"}})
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
                if payload["variables"]["number"].is_null() {
                    let query = payload["query"].as_str().unwrap();
                    assert!(query.contains("states:[OPEN]"));
                    assert!(!query.contains("MERGED"));
                    json!({"data":{"repository":{"pullRequests":{"nodes":[{"number":7,"headRefOid":"abc","baseRefName":"main","isDraft":false}]}}}})
                } else {
                    let number = &payload["variables"]["number"];
                    if number == 120 || number == 124 {
                        let state = if number == 120 { "MERGED" } else { "CLOSED" };
                        return response.body(ureq::Body::builder().data(json!({"data":{"repository":{"pullRequest":{
                            "number":number,"state":state,"title":"Annotation stories","baseRefOid":"base",
                            "headRefOid":"tip","headRefName":"codex/stories","baseRefName":"master"
                        }}}}).to_string())).unwrap();
                    }
                    assert_eq!(payload["variables"]["number"], 7);
                    json!({"data":{"repository":{"pullRequest":{"number":7,"stack":null,"isInMergeQueue":false,"state":"OPEN","title":"Updated","viewerCanMergeAsAdmin":true,"reviewDecision":"REVIEW_REQUIRED","mergeStateStatus":"BLOCKED","repository":{"mergeCommitAllowed":true},"baseRefOid":"base","headRefOid":"abc","baseRefName":"main","isDraft":false,"mergeable":"MERGEABLE","comments":{"nodes":[{"author":{"login":"maya"},"body":"ok"}]},"latest":{"nodes":[{"commit":{"statusCheckRollup":{"contexts":{"nodes":[{"name":"CI","conclusion":"SUCCESS"}]}}}}]}}}}})
                }
            }
            (
                "GET",
                "/repos/org/main/pulls/7/files"
                | "/repos/org/main/pulls/120/files"
                | "/repos/org/main/pulls/124/files",
            ) => json!([
                {"filename":"other.rs","patch":"@@ -10 +10 @@\n-x\n+y"},
                {"filename":"changed.rs","patch":"@@ -3 +3 @@\n-before\n+after"}
            ]),
            ("PUT", "/repos/org/main/pulls/121/merge") => {
                response = response.status(403);
                json!({"message":"Merging stacked PRs via this endpoint is not supported. Use the asynchronous merge endpoint instead."})
            }
            ("PUT", "/repos/org/main/pulls/121/merge-async") => {
                merge_reply(parts.uri.path(), &body());
                response = response.status(202);
                json!({"status":"pending","details":{"uuid":"630b9d5e-3f2a-4f7e-8b0c-2d5f9a8c1e42"}})
            }
            (
                "GET",
                "/repos/org/main/pulls/121/merge-async/630b9d5e-3f2a-4f7e-8b0c-2d5f9a8c1e42",
            ) => json!({"status":"merged","details":{"sha":"result"}}),
            ("PUT", "/repos/org/main/pulls/125/merge-async") => {
                assert_eq!(body(), json!({"sha":"abc","merge_action":"merge_queue"}));
                json!({"status":"enqueued","details":{"message":"In queue"}})
            }
            ("PUT", "/repos/org/main/pulls/126/merge-async") => {
                response = response.status(409);
                json!({"status":"pending","details":{"expected_head_sha":"other","uuid":"630b9d5e-3f2a-4f7e-8b0c-2d5f9a8c1e42"}})
            }
            (
                "PUT",
                "/repos/org/main/pulls/127/merge-async" | "/repos/org/main/pulls/128/merge-async",
            ) => {
                response = response.status(202);
                json!({"status":"pending","details":{"uuid":"630b9d5e-3f2a-4f7e-8b0c-2d5f9a8c1e42"}})
            }
            (
                "GET",
                "/repos/org/main/pulls/127/merge-async/630b9d5e-3f2a-4f7e-8b0c-2d5f9a8c1e42",
            ) => json!({"status":"failed","details":{"message":"Required checks failed"}}),
            (
                "GET",
                "/repos/org/main/pulls/128/merge-async/630b9d5e-3f2a-4f7e-8b0c-2d5f9a8c1e42",
            ) => {
                response = response.status(404);
                json!({"message":"No result"})
            }
            ("PUT", path) => merge_reply(path, &body()),
            ("POST", "/repos/org/main/issues/7/comments") => {
                assert_eq!(body(), json!({"body":"Hello"}));
                response = response.status(201);
                json!({"id":42,"user":{"login":"maya"}, "created_at":"2026-03-02T10:15:20Z", "html_url":"https://github.com/org/main/pull/7#issuecomment-42"})
            }
            _ => unreachable!("unexpected GitHub request"),
        };
        response
            .body(ureq::Body::builder().data(reply.to_string()))
            .unwrap()
    }

    #[test]
    fn queued_conflicting_and_missing_results_never_authorize_cleanup() {
        use super::{Failure, MergeOutcome, MergeWait};
        let api = super::Repositories::fixture(OfflineGitHub);
        let run = |number| {
            let mut pr = revision();
            pr.number = number;
            if number == 125 {
                pr.method = None;
            }
            super::submit_merge(&api, "org/main", &pr, &super::AtomicBool::default())
        };
        assert!(matches!(
            run(125),
            Ok(MergeOutcome::Waiting(MergeWait::Queued))
        ));
        assert!(matches!(
            run(126),
            Ok(MergeOutcome::Waiting(MergeWait::Unknown))
        ));
        assert!(
            matches!(run(127), Err(Failure::Message(reason)) if reason.contains("Required checks failed"))
        );
        assert!(matches!(
            run(128),
            Ok(MergeOutcome::Waiting(MergeWait::Unknown))
        ));
    }

    #[test]
    fn merged_stack_keeps_history_without_authorizing_a_merge() {
        use serde_json::json;
        let member = |position, number, state: &str| {
            json!({"position":position, "pullRequest":{
                "number":number, "state":state, "headRefOid":"abc",
                "title":format!("Change {number}"), "isDraft":false
            }})
        };
        let pr = json!({"number":252,"headRefOid":"abc","state":"MERGED",
            "isInMergeQueue":false,
            "stack":{"id":"stack","size":3,"baseRefName":"master","entries":{"nodes":[
                member(3,253,"OPEN"), member(1,250,"MERGED"), member(2,252,"MERGED")
            ]}}
        });
        let plan = super::MergePlan::read(&pr);
        assert!(!plan.ready() && plan.included().next().is_none());
        assert_ne!(plan, super::MergePlan::Unavailable);
        let super::MergePlan::History { base, members, .. } = plan else {
            panic!("Expected stack history");
        };
        assert_eq!(base, "master");
        assert_eq!(
            members.iter().map(|p| p.number).collect::<Vec<_>>(),
            [250, 252, 253]
        );
        assert_eq!(members[2].status, super::PullStatus::Open);
    }

    #[test]
    fn open_stack_keeps_merged_members_in_position() {
        let mut pr = stacked_pr();
        pr["number"] = serde_json::json!(124);
        pr["headRefOid"] = serde_json::json!("other");
        pr["stack"]["entries"]["nodes"][0]["pullRequest"]["state"] = serde_json::json!("MERGED");
        let super::MergePlan::Stack { pulls, .. } = super::MergePlan::read(&pr) else {
            panic!("Expected an open stack");
        };
        assert_eq!(pulls[0].status, super::PullStatus::Merged);
    }

    #[test]
    fn queued_stack_shows_members_without_allowing_a_second_merge() {
        let mut pr = stacked_pr();
        pr["isInMergeQueue"] = serde_json::json!(true);
        let plan = super::MergePlan::read(&pr);
        assert!(!plan.ready() && plan.included().next().is_none());
        assert!(
            matches!(plan, super::MergePlan::History { queued: true, members, .. } if members.len() == 2)
        );
    }

    #[test]
    fn stack_order_and_scope_are_checked_again_before_submission() {
        use serde_json::json;
        let member = |position, number, state: &str| {
            json!({
                "position":position,"pullRequest":{"number":number,"state":state,
                "headRefOid":"abc","title":format!("Change {number}"),"isDraft":false}
            })
        };
        let mut pr = json!({"number":7,"headRefOid":"abc","state":"OPEN","baseRefName":"main","isDraft":false,
            "isInMergeQueue":false,
            "stack":{"id":"stack","size":4,"baseRefName":"release","entries":{"nodes":[
                member(4,8,"OPEN"), member(2,5,"MERGED"), member(3,7,"OPEN"), member(1,9,"OPEN")
            ]}}
        });
        let reviewed = super::Revision {
            plan: super::MergePlan::read(&pr),
            ..revision()
        };
        let super::MergePlan::Stack {
            pulls, remaining, ..
        } = &reviewed.plan
        else {
            panic!("Expected a stack")
        };
        assert_eq!(
            pulls.iter().map(|p| p.number).collect::<Vec<_>>(),
            [9, 5, 7]
        );
        assert_eq!(
            reviewed
                .plan
                .included()
                .map(|p| p.number)
                .collect::<Vec<_>>(),
            [9, 7]
        );
        assert_eq!(remaining[0].number, 8);
        assert!(reviewed.verify(&pr).is_ok());
        pr["stack"]["entries"]["nodes"][3]["pullRequest"]["headRefOid"] = json!("changed");
        assert!(reviewed.verify(&pr).is_err());
        pr["stack"]["size"] = json!(5);
        assert!(!super::MergePlan::read(&pr).ready());
        pr["stack"] = json!(null);
        assert!(reviewed.verify(&pr).is_err());
        pr["isInMergeQueue"] = json!(true);
        assert!(revision().verify(&pr).is_err());
    }

    #[test]
    fn cancelled_merge_stops_after_revision_check() {
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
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
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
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
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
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

    fn local_comparison() -> (crate::test_support::TempDir, super::Changes) {
        use crate::test_support::{TempDir, git};
        let root = TempDir::with_files(
            "pr-comparison",
            &[("old.rs", "first\ncontext\nbefore\nlast\n")],
        );
        git(&root, &["init", "-b", "main"]);
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "base"]);
        let merge = crate::git::commit_id(&root, "HEAD").unwrap();
        git(&root, &["checkout", "-b", "feature"]);
        git(&root, &["mv", "old.rs", "changed.rs"]);
        root.write("changed.rs", "first\ncontext\nafter\nlast\n");
        git(&root, &["commit", "-am", "renamed"]);
        let head = crate::git::commit_id(&root, "HEAD").unwrap();
        git(&root, &["checkout", "main"]);
        root.write("old.rs", "diverged");
        git(&root, &["commit", "-am", "advance"]);
        let tip = crate::git::commit_id(&root, "HEAD").unwrap();
        let store = std::sync::Arc::new(
            crate::git::review::Store::open(&root, crate::git::review::Retention::Persistent)
                .unwrap(),
        );
        let compare = |base| {
            super::super::snapshot::compare(
                std::sync::Arc::clone(&store),
                "offline",
                base,
                &head,
                &super::AtomicBool::default(),
                &crate::timing::Progress::default(),
            )
            .unwrap()
        };
        let range = compare(Some(&tip));
        assert_eq!(range.revisions.before_oid, merge);
        assert_eq!(compare(None).revisions.before_oid, merge);
        assert_eq!(range.files[0].old_path.as_deref(), Some("old.rs"));
        assert_eq!(range.files[0].path, "changed.rs");
        assert_eq!(range.hunks.len(), 1);
        (root, range)
    }

    #[test]
    fn file_discussion_follows_pinned_source_across_a_rename() {
        use crate::diff::SourceSide;
        let (_dir, changes) = local_comparison();
        let head = "a".repeat(40);
        let base = "b".repeat(40);
        for (side, path, rev, code, origin) in [
            ("Before", "old.rs", &base, "before", SourceSide::Before),
            ("After", "changed.rs", &head, "after", SourceSide::After),
        ] {
            let body = format!(
                "test\n\n<!-- reviewable-range-v2 {head} {base} {side} 1 2 changed.rs -->\n[{side} L1-L2](https://github.com/org/main/blob/{rev}/{path}#L1-L2)\n\n    context\n    {code}\n\n_[Reviewable](https://github.com/LaunchPlatform/reviewable) used a file comment as a [temporary workaround](https://github.com/LaunchPlatform/reviewable/issues/140) for lines outside the diff._"
            );
            let pr = serde_json::json!({"headRefOid":changes.revisions.after_oid,"baseRefOid":changes.revisions.before_oid,
                "reviewThreads":{"nodes":[{"path":"changed.rs","subjectType":"FILE","line":1,"diffSide":"RIGHT",
                "comments":{"nodes":[{"id":"a","body":body},{"id":"b","body":"abc"}]}}]}});
            let comments = super::inline_comments(
                &pr,
                "Org/Main",
                &changes,
                &super::AtomicBool::default(),
                &mut super::DiagramBudget::default(),
            );
            let root = &comments[0].1;
            assert_eq!(
                (root.start_line, root.end_line, root.source_side),
                (2, 3, origin)
            );
            assert_eq!(root.body, "test");
            assert_eq!(root.github_body.as_ref(), Some(&body));
            assert_eq!(comments[1].1.root_comment_index, Some(0));
            assert_eq!(comments[1].1.end_line, 3);
            let mut edited = pr.clone();
            for (replacement, expected) in [
                (
                    body.replace("reviewable-range-v2", "reviewable-range-v1"),
                    crate::shell::CommentSubject::File,
                ),
                (
                    body.replace(&format!("[{side} L1"), "[Original L1"),
                    crate::shell::CommentSubject::File,
                ),
                (
                    body.replace(code, "missing"),
                    crate::shell::CommentSubject::OutdatedFile,
                ),
                (
                    body.replace("https://github.com/org", "https://example.org/org"),
                    crate::shell::CommentSubject::File,
                ),
                (
                    body.replace("    context", "context"),
                    crate::shell::CommentSubject::File,
                ),
            ] {
                edited["reviewThreads"]["nodes"][0]["comments"]["nodes"][0]["body"] =
                    serde_json::json!(replacement);
                let comments = super::inline_comments(
                    &edited,
                    "org/main",
                    &changes,
                    &super::AtomicBool::default(),
                    &mut super::DiagramBudget::default(),
                );
                assert_eq!(comments[0].1.subject, expected);
                assert_eq!(comments[0].1.body, replacement);
                assert_eq!(comments[0].1.end_line, 0);
                assert_eq!(comments[1].1.root_comment_index, Some(0));
            }
            // GitHub can retain the old thread path after a rename.
            let mut renamed = pr;
            let thread = &mut renamed["reviewThreads"]["nodes"][0];
            thread["path"] = serde_json::json!("old.rs");
            thread["isOutdated"] = serde_json::json!(true);
            thread["comments"]["totalCount"] = serde_json::json!(2);
            thread["comments"]["nodes"][0]["body"] =
                serde_json::json!(body.replace("changed.rs", "old.rs"));
            let comments = super::inline_comments(
                &renamed,
                "org/main",
                &changes,
                &super::AtomicBool::default(),
                &mut super::DiagramBudget::default(),
            );
            assert_eq!(comments[0].1.path, "changed.rs");
            assert_eq!(comments[0].1.end_line, 3);
            assert_eq!(super::comment_counts(&renamed, &changes)["changed.rs"], 2);
        }
    }

    #[test]
    fn overview_prepares_full_file_while_review_refresh_is_pending() {
        use super::Repositories;
        use crate::ui::pulls::{Event, State};
        let api = std::sync::Arc::new(Repositories::fixture(OfflineGitHub));
        let (_dir, changes) = local_comparison();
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
                crate::ui::SourceDocument::Diff { .. }
            ) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(state.file.is_none() && state.hunk.is_none());
        state.handle(Event::File(0), &ctx, root);
        assert!(state.worker.is_some());
        assert!(
            matches!(state.review_document(),Some(crate::ui::SourceDocument::Diff{cache,..}) if cache.unified.rows.len()==4)
        );
    }

    #[test]
    fn comparison_opens_the_whole_file_with_only_the_edit_marked() {
        use super::Repositories;
        use crate::diff::LineKind::{Added, Context};
        use crate::ui::pulls::{Event, State};
        let api = std::sync::Arc::new(Repositories::fixture(OfflineGitHub));
        let (_dir, changes) = local_comparison();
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
            if let crate::ui::SourceDocument::Diff { cache, parsed, .. } =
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
                assert_eq!(cache.hunk_marks[0].anchor_line, 3);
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
            state.request_awaiting_trust,
            Some(Request::Details(_, 120, ..))
        ));
        assert!(state.details.is_none());
    }

    #[test]
    fn can_open_a_local_diff_while_github_ranges_are_stalled() {
        use crate::ui::pulls::{Event, State};
        use std::sync::{Arc, Mutex, mpsc};
        use std::time::{Duration, Instant};
        struct Stalled {
            base: String,
            head: String,
            started: mpsc::Sender<()>,
            resume: Mutex<mpsc::Receiver<()>>,
        }
        impl ureq::middleware::Middleware for Stalled {
            fn handle(
                &self,
                req: ureq::http::Request<ureq::SendBody<'_>>,
                _: ureq::middleware::MiddlewareNext<'_>,
            ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
                if req.uri().path() == "/graphql" {
                    let pr = serde_json::json!({"number":7, "state":"OPEN", "title":"test",
                        "baseRefOid":self.base,"headRefOid":self.head,"baseRefName":"main"});
                    let reply = serde_json::json!({"data":{"repository":{"pullRequest":pr}}});
                    return Ok(ureq::http::Response::new(
                        ureq::Body::builder().data(reply.to_string()),
                    ));
                }
                self.started.send(()).unwrap();
                let _ = self
                    .resume
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
                Ok(github_reply(req))
            }
        }
        let (root, changes) = local_comparison();
        crate::test_support::git(
            &root,
            &["remote", "add", "origin", "git@github.com:org/main.git"],
        );
        let (started, rx) = mpsc::channel();
        let (tx, resume) = mpsc::channel();
        let mut state = State::sample();
        state.list[0].number = 7;
        state.details = None;
        state.repo = "org/main".into();
        state.git_root = root.to_path_buf();
        state.repositories = Some(Arc::new(super::Repositories::fixture(Stalled {
            base: changes.revisions.before_oid,
            head: changes.revisions.after_oid,
            started,
            resume: Mutex::new(resume),
        })));
        let ctx = egui::Context::default();
        state.handle(Event::Open(0), &ctx, &root);
        let start = Instant::now();
        while state.worker.is_some() && start.elapsed() < Duration::from_secs(3) {
            state.poll(&ctx, &[]);
            std::thread::sleep(Duration::from_millis(2));
        }
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            state.details.is_some(),
            "Git files blocked by comment ranges"
        );
        state.handle(Event::File(0), &ctx, &root);
        while state.review_document().is_none() && start.elapsed() < Duration::from_secs(5) {
            state.poll(&ctx, &[]);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(matches!(
            state.review_document(),
            Some(crate::ui::SourceDocument::Diff { .. })
        ));
        eprintln!("local diff ready after {:?}", start.elapsed());
        assert!(state.changes().unwrap().review_ranges.get().is_none());
        tx.send(()).unwrap();
        for _ in 0..200 {
            state.poll(&ctx, &[]);
            if state.changes().unwrap().ranges_for(0).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(state.changes().unwrap().ranges_for(0).is_some());
        assert_eq!(state.file, Some(0));
        assert!(state.review_document().is_some());
        state.start_ranges(&ctx);
        assert!(state.details.unwrap().ranges.worker.is_none());
    }

    #[test]
    fn range_errors_allow_retry_and_parking_disconnects_late_results() {
        use crate::ui::pulls::{Event, State, Worker};
        use std::sync::{Arc, mpsc};
        let mut state = State::sample();
        state.repo = "org/main".into();
        std::sync::Arc::make_mut(&mut state.details.as_mut().unwrap().changes).review_ranges =
            std::sync::Arc::default();
        state.list[0].number = 7;
        state.list[0].base_oid = "base".into();
        state.list[0].head_oid = "abc".into();
        state.repositories = Some(Arc::new(super::Repositories::fixture(OfflineGitHub)));
        let (tx, rx) = mpsc::channel();
        let details = state.details.as_mut().unwrap();
        details.ranges.worker = Some(Worker::fixture(Arc::default(), rx));
        tx.send(Err(super::Failure::SignIn)).unwrap();
        state.poll_ranges();
        assert!(state.error.is_none());
        assert!(state.changes().is_some());
        state.handle(
            Event::RetryRanges,
            &egui::Context::default(),
            std::path::Path::new("."),
        );
        assert!(state.details.as_ref().unwrap().ranges.worker.is_some());
        let (tx, rx) = mpsc::channel();
        state.details.as_mut().unwrap().ranges.worker = Some(Worker::fixture(Arc::default(), rx));
        state.park_details();
        assert!(tx.send(Ok(std::collections::HashMap::new())).is_err());
    }

    #[test]
    fn cancelled_parent_stops_parallel_range_download() {
        let api = super::Repositories::fixture(OfflineGitHub);
        let stop = super::AtomicBool::new(true);
        // No fixture exists for PR 999. A request would panic.
        assert!(
            super::download_ranges(&api, "org/main", 999, &super::AtomicBool::default(), &stop)
                .is_err()
        );
    }

    #[test]
    fn git_failure_does_not_wait_for_a_stalled_range_request() {
        use std::sync::{Mutex, mpsc};
        use std::time::Duration;
        struct Stalled(mpsc::Sender<()>, Mutex<mpsc::Receiver<()>>);
        impl ureq::middleware::Middleware for Stalled {
            fn handle(
                &self,
                req: ureq::http::Request<ureq::SendBody<'_>>,
                _: ureq::middleware::MiddlewareNext<'_>,
            ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
                self.0.send(()).unwrap();
                let _ = self.1.lock().unwrap().recv_timeout(Duration::from_secs(5));
                Ok(github_reply(req))
            }
        }
        let (started, ready) = mpsc::channel();
        let (release, stalled) = mpsc::channel();
        let (done, result) = mpsc::channel();
        let api = std::sync::Arc::new(super::Repositories::fixture(Stalled(
            started,
            Mutex::new(stalled),
        )));
        let pull =
            super::pull(&serde_json::json!({"number":7,"baseRefOid":"base","headRefOid":"abc"}))
                .unwrap();
        let worker = std::thread::spawn(move || {
            let failure = super::with_download(
                &api,
                "org/main",
                pull.number,
                std::sync::Arc::default(),
                || {
                    ready.recv_timeout(Duration::from_secs(5)).unwrap();
                    Err(super::Failure::NoRemote)
                },
            );
            done.send(matches!(failure, Err(super::Failure::NoRemote)))
                .unwrap();
        });
        let early = result.recv_timeout(Duration::from_secs(2));
        release.send(()).unwrap();
        worker.join().unwrap();
        assert_eq!(early, Ok(true));
    }

    #[test]
    fn range_download_overlaps_git_and_validation_waits_for_git() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        };
        struct Probe(mpsc::Sender<Option<bool>>, Arc<AtomicBool>);
        impl ureq::middleware::Middleware for Probe {
            fn handle(
                &self,
                req: ureq::http::Request<ureq::SendBody<'_>>,
                _: ureq::middleware::MiddlewareNext<'_>,
            ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
                if req.uri().path() == "/graphql" {
                    self.0.send(Some(self.1.load(Ordering::Acquire))).unwrap();
                } else {
                    self.0.send(None).unwrap();
                }
                Ok(github_reply(req))
            }
        }
        let (tx, rx) = mpsc::channel();
        let compared = Arc::new(AtomicBool::default());
        let api = std::sync::Arc::new(super::Repositories::fixture(Probe(
            tx,
            Arc::clone(&compared),
        )));
        let pull =
            super::pull(&serde_json::json!({"number":7,"baseRefOid":"base","headRefOid":"abc"}))
                .unwrap();
        let (_, load) = super::with_download(
            &api,
            "org/main",
            pull.number,
            std::sync::Arc::default(),
            || {
                assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(None));
                compared.store(true, Ordering::Release);
                Ok(super::Changes::default())
            },
        )
        .unwrap();
        super::validate_ranges(
            &api,
            "org/main",
            &(&pull).into(),
            load.download,
            &AtomicBool::default(),
        )
        .unwrap();
        assert_eq!(rx.try_recv(), Ok(Some(true)));
    }

    #[test]
    fn github_ranges_follow_git_paths_and_require_the_same_head() {
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
        let (_dir, changes) = local_comparison();
        let mut pull =
            super::pull(&serde_json::json!({"number":7,"baseRefOid":"base","headRefOid":"abc"}))
                .unwrap();
        let cancel = super::AtomicBool::default();
        let ranges =
            super::validate_ranges(&api, "org/main", &(&pull).into(), None, &cancel).unwrap();
        let draft = crate::shell::InlineDraft::from_lines(
            "changed.rs",
            2,
            4,
            crate::diff::SourceSide::After,
        );
        assert_eq!(
            ranges[&changes.files[0].path].suggestion(&draft),
            Some((3, 3))
        );
        pull.head_oid = "different".into();
        assert!(super::validate_ranges(&api, "org/main", &(&pull).into(), None, &cancel).is_err());
    }

    #[test]
    fn discussion_after_closure_can_restore_a_tab_and_validate_its_ranges() {
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
        let cancel = super::AtomicBool::default();
        for number in [120, 124] {
            let lookup = super::Request::Lookup("org/main".into(), number);
            let Ok(super::Response::Found(pull)) = super::execute(Some(&api), lookup, &cancel)
            else {
                panic!("could not restore PR #{number}");
            };
            assert!(!pull.status.is_open());
            let target = pull.as_ref().into();
            let ranges = super::validate_ranges(&api, "org/main", &target, None, &cancel).unwrap();
            assert!(ranges.contains_key("changed.rs"));
        }
    }

    #[test]
    fn merged_pr_remains_viewable_after_branch_removal() {
        let api = std::sync::Arc::new(super::Repositories::fixture(OfflineGitHub));
        let (_dir, changes) = local_comparison();
        let cached = super::CachedDiff {
            base: "base".into(),
            head: "tip".into(),
            changes: std::sync::Arc::new(changes),
        };
        let request = super::Request::Details("org/main".into(), 120, Some(cached), None);
        let Ok(super::Response::Details(pull, details)) =
            super::execute(Some(&api), request, &super::AtomicBool::default())
        else {
            panic!("merged PR #120 should still load its details");
        };
        assert_eq!(pull.title, "Annotation stories");
        assert_eq!(details.changes.files[0].path, "changed.rs");
    }

    #[test]
    fn bypass_requires_current_permission_and_preserves_method_and_head() {
        let mut authorized = serde_json::json!({
            "number":129, "headRefOid":"abc", "baseRefName":"main", "state":"OPEN", "isDraft":false,
            "isInMergeQueue":false, "stack":null, "mergeStateStatus":"BLOCKED",
            "reviewDecision":"REVIEW_REQUIRED", "viewerCanMergeAsAdmin":true
        });
        let revision = super::Revision {
            number: 129,
            method: Some(super::MergeMethod::Squash),
            rules: super::MergeRules::Bypass,
            ..revision()
        };
        assert!(revision.verify(&authorized).is_ok());
        let api = super::Repositories::fixture(OfflineGitHub);
        assert!(matches!(
            super::submit_merge(&api, "org/main", &revision, &super::AtomicBool::default()),
            Ok(super::MergeOutcome::Merged)
        ));
        authorized["viewerCanMergeAsAdmin"] = serde_json::json!(false);
        assert!(revision.verify(&authorized).is_err());
    }

    #[test]
    fn blocked_merge_offers_explicit_bypass_to_authorized_viewer() {
        use super::{Repositories, Request, Response, execute};
        use crate::ui::pulls::{Event, State, page};
        let api = std::sync::Arc::new(Repositories::fixture(OfflineGitHub));
        let (dir, changes) = local_comparison();
        let cached = super::CachedDiff {
            base: "base".into(),
            head: "abc".into(),
            changes: std::sync::Arc::new(changes),
        };
        let request = Request::Details("org/main".into(), 7, Some(cached), None);
        let Ok(Response::Details(pull, details)) =
            execute(Some(&api), request, &super::AtomicBool::default())
        else {
            panic!("expected blocked PR");
        };
        let mut state = State::sample();
        state.list[0] = *pull;
        state.details = Some(details);
        let ctx = egui::Context::default();
        state.handle(Event::Confirm, &ctx, &dir);
        let render = |state: &State| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                page(ui, state);
            });
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let initial = render(&state);
        assert!(
            initial.contains("Bypass repository rules")
                && initial.contains("Approval required")
                && initial.contains("Confirm merge"),
            "{initial}"
        );
        let bypass = Event::SetMergeRules(super::MergeRules::Bypass);
        state.handle(bypass.clone(), &ctx, &dir);
        assert!(render(&state).contains("Bypass rules and merge"));
        state.handle(Event::Cancel, &ctx, &dir);
        state.handle(Event::Confirm, &ctx, &dir);
        assert!(render(&state).contains("Confirm merge"));
        state.details.as_mut().unwrap().rules.can_bypass = false;
        state.handle(bypass, &ctx, &dir);
        let denied = render(&state);
        assert!(!denied.contains("Bypass") && denied.contains("Confirm merge"));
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
        let api = std::sync::Arc::new(Repositories::fixture(OfflineGitHub));
        assert!(api.allows("Org/Main"));
        let run = |req| execute(Some(&api), req, &cancel);
        assert!(
            matches!(run(list()), Ok(Response::List(_, pulls)) if pulls.len()==1 && pulls[0].number==7)
        );
        let (_dir, changes) = local_comparison();
        let cached = super::CachedDiff {
            base: "base".into(),
            head: "abc".into(),
            changes: std::sync::Arc::new(changes),
        };
        let Ok(Response::Details(pull, details)) =
            run(Request::Details("org/main".into(), 7, Some(cached), None))
        else {
            panic!("expected details")
        };
        assert_eq!(pull.title, "Updated");
        assert_eq!(details.comments[0].0, "maya");
        assert_eq!(details.checks[0].status, "SUCCESS");
        assert_eq!(details.changes.files[0].path, "changed.rs");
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
            let refreshed = run(Request::Details("org/main".into(), 7, Some(cached), None));
            if reuse {
                let Ok(Response::Details(_, refreshed)) = refreshed else {
                    panic!("expected cached details")
                };
                assert!(std::sync::Arc::ptr_eq(&details.changes, &refreshed.changes));
            } else {
                assert!(matches!(refreshed, Err(Failure::NoRemote)));
            }
        }
        assert!(
            matches!(run(Request::Comment("org/main".into(),7,"abc".into(),"Hello".into())),Ok(Response::Commented(login,Some(time),_)) if login=="maya" && time.url == "https://github.com/org/main/pull/7#issuecomment-42" && time.created.to_string()=="2026-03-02T10:15:20Z")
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
            ])).unwrap(),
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
        let rows = list(&input).unwrap();
        assert_eq!(rows[0].status, super::PullStatus::Draft);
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

#[test]
fn inline_replies_share_raster_limits_and_keep_overflow_as_source() {
    use crate::shell::markdown::{Block, Drawing};
    let source = include_str!("../../../docs/mermaid/xychart.mmd");
    let replies = (0..8)
        .map(|n| {
            serde_json::json!({
                "id": n.to_string(), "body": format!("```mermaid\n{source}```")
            })
        })
        .collect::<Vec<_>>();
    let pr = serde_json::json!({"reviewThreads":{"nodes":[
        {"path":"lib.rs","line":1,"diffSide":"RIGHT","comments":{"nodes":replies}}
    ]}});
    let comments = inline_comments(
        &pr,
        "org/main",
        &Changes::default(),
        &AtomicBool::default(),
        &mut DiagramBudget::default(),
    );
    let mut pixels = 0;
    let mut saw_source = false;
    for (_, comment) in &comments {
        match comment.markdown.as_ref().unwrap().0.as_slice() {
            [Block::Diagram(diagram)] => {
                let Drawing::Chart(chart) = &diagram.drawing else {
                    panic!("expected raster chart")
                };
                pixels += chart.light.image.pixels.len() + chart.dark.image.pixels.len();
            }
            [Block::Line(code)] => {
                saw_source = true;
                assert_eq!(
                    code.spans
                        .iter()
                        .map(|span| span.text.as_str())
                        .collect::<String>(),
                    source
                );
            }
            _ => panic!("lost reply"),
        }
    }
    assert_eq!(comments.len(), 8);
    assert!(
        pixels > 8_000_000,
        "each reply gets a fresh document allowance"
    );
    assert!(
        pixels <= 16_000_000,
        "all replies share a single load allowance"
    );
    assert!(saw_source, "show source once the load allowance is spent");
}

#[test]
fn inline_threads_keep_the_root_and_skip_outdated_ranges() {
    let pr = serde_json::json!({"baseRefOid":"base","reviewThreads":{"nodes":[
        {"id":"thread","viewerCanResolve":true,"path":"f","line":8,"startLine":5,"diffSide":"LEFT","comments":{"nodes":[
            {"id":"a","author":{"login":"maya"},"body":"Why?"},
            {"id":"b","author":{"login":"alex"},"body":"Because.","createdAt":"2026-02-03T14:15:16Z","url":"https://github.com/o/r/pull/1#discussion_r2"}]}},
        {"path":"f","line":9,"isOutdated":true,"diffSide":"RIGHT","comments":{"nodes":[{"id":"c"}]}}
    ]}});
    let comments = inline_comments(
        &pr,
        "org/main",
        &Changes::default(),
        &AtomicBool::default(),
        &mut DiagramBudget::default(),
    );
    assert_eq!(comments.len(), 2);
    let reply = &comments[1].1;
    assert_eq!(reply.root_comment_index, Some(0));
    assert!(comments[0].1.can_toggle);
    assert_eq!(comments[0].1.github_thread_id, "thread");
    assert_eq!(reply.author, "@alex");
    assert!(comments[0].1.time.is_none());
    let time = reply.time.as_ref().unwrap();
    assert_eq!(time.created.to_string(), "2026-02-03T14:15:16Z");
    assert_eq!(time.url, "https://github.com/o/r/pull/1#discussion_r2");
    assert_eq!((reply.start_line, reply.end_line), (5, 8));
    assert!(reply.source_side.is_before());
    assert_eq!(
        reply.address,
        crate::symbols::line_note_address(Some("base"), "f", 5, 8)
    );
}

#[test]
fn check_links_preserve_run_and_status_targets_and_ignore_non_web_urls() {
    assert!(DETAILS.contains("detailsUrl"));
    assert!(DETAILS.contains("targetUrl"));
    let rows = checks(&serde_json::json!({"contexts":{"nodes":[
        {"name":"Test","conclusion":null,"status":"IN_PROGRESS","detailsUrl":"https://github.com/o/r/actions/runs/42/job/7"},
        {"context":"Preview","state":"FAILURE","targetUrl":"https://ci.example.com/build?id=42"},
        {"name":"Summary","detailsUrl":null,"permalink":"https://github.com/o/r/runs/1"},
        {"name":"Local","detailsUrl":"file:///tmp/run"},
        {"context":"Missing","targetUrl":null},
        {"context":"Invalid","targetUrl":"bad link"},
        {"name":"Credentials","detailsUrl":"https://name:pass@ci.example.com"}
    ]}}));
    assert_eq!(rows[0].status, "IN_PROGRESS");
    assert_eq!(
        rows[0].url.as_ref().unwrap().as_str(),
        "https://github.com/o/r/actions/runs/42/job/7"
    );
    assert_eq!(rows[1].name, "Preview");
    assert_eq!(rows[1].status, "FAILURE");
    assert_eq!(
        rows[1].url.as_ref().unwrap().as_str(),
        "https://ci.example.com/build?id=42"
    );
    assert_eq!(
        rows[2].url.as_ref().unwrap().as_str(),
        "https://github.com/o/r/runs/1"
    );
    assert!(rows[3..].iter().all(|row| row.url.is_none()));
}

#[test]
fn details_request_comment_timestamps_and_permalinks() {
    assert!(DETAILS.contains("fullDatabaseId state createdAt url"));
    assert!(DETAILS.contains("createdAt url body"));
    assert!(DETAILS.contains("createdAt url mergeable"));
}

#[test]
fn file_counts_include_native_file_threads_and_all_replies() {
    let pr = serde_json::json!({"reviewThreads":{"nodes":[
        {"path":"a","subjectType":"FILE","line":null,"comments":{"totalCount":2,"nodes":[{"id":"root","body":"File note"},{"id":"reply"}]}},
        {"path":"a","line":7,"diffSide":"RIGHT","isResolved":true,"comments":{"totalCount":103,"nodes":[{"id":"line"}]}},
        {"path":"b","line":1,"diffSide":"LEFT","comments":{"totalCount":1,"nodes":[{"id":"pending","state":"PENDING"}]}},
        {"path":"b","isOutdated":true,"comments":{"totalCount":9}}
    ]}});
    assert_eq!(
        comment_counts(&pr, &Changes::default()),
        std::collections::HashMap::from([("a".into(), 105), ("b".into(), 1)])
    );
}

#[test]
fn inline_thread_renders_markdown_and_preserves_github_source() {
    let source = "**Read** [the docs](https://example.org/guide)";
    let reply = "Try this:\n\n```rust\nlet n = 1;\n```";
    let pr = serde_json::json!({"reviewThreads":{"nodes":[
        {"path":"lib.rs","line":1,"diffSide":"RIGHT","comments":{"nodes":[
            {"id":"root","body":source},{"id":"reply","body":reply}
        ]}}
    ]}});
    let comments = inline_comments(
        &pr,
        "org/main",
        &Changes::default(),
        &AtomicBool::default(),
        &mut DiagramBudget::default(),
    )
    .into_iter()
    .map(|(_, c)| c)
    .collect::<Vec<_>>();
    assert_eq!(comments[0].body, source);
    assert_eq!(comments[1].body, reply);
    let ctx = egui::Context::default();
    crate::ui::kit::install_fonts(&ctx);
    let paint = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let mut state = crate::ui::inline_annotations::InlineAnnotationUi {
                    threads: &mut crate::ui::inline_annotations::Threads::default(),
                    mapped: None,
                    avatar: &|_| None,
                    comments: &comments,
                    draft: &mut None,
                    edit_id: &mut None,
                    draft_scroll: &mut false,
                    draft_focus: &mut false,
                };
                crate::ui::inline_annotations::paint_inline_block(
                    ui,
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 450.)),
                    0,
                    &mut state,
                );
            },
        );
        out.textures_delta.clear();
        out
    };
    let out = paint(vec![]);
    let texts = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        texts.iter().any(|t| t.galley.text().trim() == "Read"),
        "raw Markdown in root"
    );
    assert!(
        texts.iter().any(|t| t.galley.text().trim() == "let n = 1;"
            && t.galley.job.sections[0].format.font_id.family == egui::FontFamily::Monospace),
        "reply code must be monospaced"
    );
    let link = texts
        .iter()
        .find(|t| t.galley.text() == "the docs")
        .expect("link label");
    let pos = link.pos
        + link.galley.rows[0]
            .rect_without_leading_space()
            .center()
            .to_vec2();
    paint(vec![egui::Event::PointerMoved(pos)]);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    paint(vec![button(true)]);
    let click = paint(vec![button(false)]);
    assert!(click.platform_output.commands.iter().any(|cmd| matches!(cmd, egui::OutputCommand::OpenUrl(link) if link.url == "https://example.org/guide")));
}

#[test]
fn file_discussions_ignore_placeholder_lines_and_keep_replies() {
    for placeholder in [Some(1), None] {
        let pr = serde_json::json!({"reviewThreads":{"nodes":[
            {"path":"f","subjectType":"FILE","line":placeholder,"diffSide":"RIGHT",
             "comments":{"nodes":[{"id":"a","body":"**note**"},{"id":"b","body":"reply"}]}},
            {"path":"f","subjectType":"LINE","line":1,"diffSide":"RIGHT","comments":{"nodes":[{"id":"c"}]}}
        ]}});
        let comments = inline_comments(
            &pr,
            "org/main",
            &Changes::default(),
            &AtomicBool::default(),
            &mut DiagramBudget::default(),
        );
        assert_eq!(comments.len(), 3);
        assert_eq!(comments[0].1.end_line, 0);
        assert_eq!(comments[0].1.body, "**note**");
        assert_eq!(comments[1].1.root_comment_index, Some(0));
        assert_eq!(comments[2].1.end_line, 1);
    }
}
