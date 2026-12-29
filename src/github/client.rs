//! Only these two GitHub hosts receive credentials. Never follow redirects.
use super::{API_ORIGIN, Error, Result};
use crate::diagnostics::github::Request;
use serde::de::DeserializeOwned;
use std::time::Duration;

pub(super) trait Transport {
    fn post<T: DeserializeOwned>(&self, path: &str, fields: &[(&str, &str)]) -> Result<T>;
    fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T>;
}

pub(super) struct Client(ureq::Agent);

impl Client {
    pub(super) fn new() -> Self {
        Self(
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(15)))
                .max_redirects(0)
                .user_agent("Reviewable-Desktop")
                .http_status_as_error(false)
                .build()
                .into(),
        )
    }
}

fn body_error(error: &ureq::Error, diagnostic: &Request) -> Error {
    // ureq streams larger or unbounded bodies through serde_json's reader.
    if matches!(error, ureq::Error::Io(_) | ureq::Error::Timeout(_))
        || matches!(error, ureq::Error::Json(source) if source.is_io())
    {
        diagnostic.failed("network");
        Error::Network
    } else {
        diagnostic.failed("invalid_response");
        Error::Invalid
    }
}

fn decode<T: DeserializeOwned>(
    mut diagnostic: Request,
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T> {
    let mut response = response.map_err(|_| {
        diagnostic.failed("network");
        Error::Network
    })?;
    diagnostic.received(&response);
    // Never pass an OAuth payload to the error classifier.
    diagnostic.auth_status();
    match response.status().as_u16() {
        // OAuth servers can return a structured error with HTTP 400.
        200 | 400 => response
            .body_mut()
            .read_json()
            .map_err(|error| body_error(&error, &diagnostic)),
        401 => Err(Error::Expired),
        403 | 429 => Err(Error::Restricted),
        _ => Err(Error::Network),
    }
}

impl Transport for Client {
    fn post<T: DeserializeOwned>(&self, path: &str, fields: &[(&str, &str)]) -> Result<T> {
        decode(
            Request::new(
                if path == "device/code" {
                    "oauth.device"
                } else {
                    "oauth.token"
                },
                None,
                None,
            ),
            self.0
                .post(format!("https://github.com/login/{path}"))
                .header("Accept", "application/json")
                .send_form(fields.iter().copied()),
        )
    }
    fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T> {
        decode(
            Request::new(
                if path == "/user" {
                    "account.user"
                } else {
                    "account.installations"
                },
                None,
                None,
            ),
            self.0
                .get(format!("{API_ORIGIN}{path}"))
                .header("Accept", "application/vnd.github+json")
                .header("Authorization", format!("Bearer {token}"))
                .call(),
        )
    }
}

/// Built by the account worker after verifying the installation list.
/// Credentials stay private to the GitHub client.
pub(crate) struct Repositories {
    pub(crate) account_id: u64,
    client: Client,
    token: String,
    allowed: std::collections::HashSet<String>,
}

impl Repositories {
    pub(super) fn new(account_id: u64, token: &str, access: &[super::Access]) -> Self {
        Self {
            account_id,
            client: Client::new(),
            token: token.to_owned(),
            allowed: access
                .iter()
                .flat_map(|a| &a.repos)
                .map(|r| r.to_ascii_lowercase())
                .collect(),
        }
    }

    pub(crate) fn allows(&self, repo: &str) -> bool {
        self.allowed.contains(&repo.to_ascii_lowercase())
    }

    pub(crate) fn request(
        &self,
        repo: &str,
        operation: Operation<'_>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Page> {
        self.request_with(repo, operation, cancel, operation.diagnostic())
    }

    pub(crate) fn request_with(
        &self,
        repo: &str,
        operation: Operation<'_>,
        cancel: &std::sync::atomic::AtomicBool,
        mut diagnostic: Request,
    ) -> Result<Page> {
        super::check(cancel)?;
        if !self.allows(repo) {
            crate::diagnostics::event(
                crate::diagnostics::Level::Warn,
                "github",
                "access_restricted",
            );
            return Err(Error::Restricted);
        }
        let auth = format!("Bearer {}", self.token);
        let agent = &self.client.0;
        let base = format!("{API_ORIGIN}/repos/{repo}");
        let graphql = || {
            agent
                .post(format!("{API_ORIGIN}/graphql"))
                .header("Authorization", &auth)
        };
        let response = match operation {
            Operation::GraphInput(query, variables) => {
                graphql().send_json(serde_json::json!({"query":query,"variables":variables}))
            }
            Operation::ReviewFiles(number, page) => agent
                .get(format!(
                    "{base}/pulls/{number}/files?per_page=100&page={page}"
                ))
                .header("Authorization", auth)
                .call(),
            Operation::LineComment(number, body) => agent
                .post(format!("{base}/pulls/{number}/comments"))
                .header("Authorization", auth)
                .send_json(body),
            Operation::Graph(query, number) | Operation::Branch(query, number, _) => {
                let branch = match operation {
                    Operation::Branch(_, _, branch) => Some(branch),
                    _ => None,
                };
                let (owner, name) = repo.split_once('/').ok_or(Error::Invalid)?;
                let payload = serde_json::json!({
                    "query": query,
                    "variables": {"owner":owner,"name":name,"number":number,"branch":branch,"qualified":branch.map(|name| format!("refs/heads/{name}"))}
                });
                graphql().send_json(payload)
            }
            Operation::DeleteBranch {
                number: _,
                repository_id,
                branch,
                head,
            } => {
                // Pin the deletion to the reviewed commit even if a push races confirmation.
                let query = "mutation($repository:ID!, $name:GitRefname!, $head:GitObjectID!) {
                    updateRefs(input:{repositoryId:$repository,refUpdates:[{
                        name:$name,beforeOid:$head,afterOid:\"0000000000000000000000000000000000000000\"
                    }]}) { clientMutationId }
                }";
                graphql().send_json(serde_json::json!({
                    "query": query,
                    "variables": {"repository":repository_id,"name":format!("refs/heads/{branch}"),"head":head}
                }))
            }
            Operation::Merge(n, sha, method, rules) => agent
                .put(format!("{base}/pulls/{n}/merge-async"))
                .header("Authorization", auth)
                .send_json({
                    let mut body = match method {
                        Some(method) => serde_json::json!({"sha":sha,"merge_method":method}),
                        None => serde_json::json!({"sha":sha,"merge_action":"merge_queue"}),
                    };
                    if rules == MergeRules::Bypass {
                        body["bypass_rules"] = serde_json::Value::Bool(true);
                    }
                    body
                }),
            Operation::MergeResult(n, id) => agent
                .get(format!("{base}/pulls/{n}/merge-async/{id}"))
                .header("Authorization", auth)
                .call(),
            Operation::Comment(n, _, body) => agent
                .post(format!("{base}/issues/{n}/comments"))
                .header("Authorization", auth)
                .send_json(serde_json::json!({"body":body})),
        };
        let response = response.map_err(|_| {
            diagnostic.failed("network");
            Error::Network
        })?;
        diagnostic.received(&response);
        super::check(cancel).inspect_err(|_| diagnostic.cancelled())?;
        decode_page(operation, &diagnostic, response, &self.token)
    }
}

fn decode_page(
    operation: Operation<'_>,
    diagnostic: &Request,
    mut response: ureq::http::Response<ureq::Body>,
    token: &str,
) -> Result<Page> {
    let status = response.status().as_u16();
    // A conflict belongs to a different submission. Never follow its UUID or run our cleanup.
    if (matches!(operation, Operation::Merge(..)) && (status == 409 || status >= 500))
        || (matches!(operation, Operation::MergeResult(..)) && status != 200)
    {
        diagnostic.failed("merge_unknown");
        return Err(Error::MergeUnknown);
    }
    if !(matches!(status, 200 | 201) || status == 202 && matches!(operation, Operation::Merge(..)))
    {
        return Err(http_error(response, token, operation, diagnostic));
    }
    let more = response
        .headers()
        .get("link")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h.contains("rel=\"next\""));
    let data: serde_json::Value = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_json()
        .map_err(|error| body_error(&error, diagnostic))?;
    let errors = &data["errors"];
    if !errors.is_null() && !errors.as_array().is_some_and(Vec::is_empty) {
        diagnostic.rejection(&data);
        // Only a denial at the repository root invalidates the whole list.
        // Rate limits and errors on nested fields can be retried in place.
        if matches!(operation, Operation::Graph(_, None))
            && errors.as_array().is_some_and(|errors| {
                errors.iter().any(|error| {
                    matches!(error["type"].as_str(), Some("NOT_FOUND" | "FORBIDDEN"))
                        && error["path"].as_array().is_some_and(
                            |path| matches!(path.as_slice(), [field] if field == "repository"),
                        )
                })
            })
        {
            return Err(Error::Restricted);
        }
        if let Operation::GraphInput(_, variables) = operation {
            let input = &variables["input"];
            let location = input["threads"].get(0).unwrap_or(input);
            if let Some(error) = range_error(&data, location) {
                return Err(error);
            }
        }
        return Err(api_error("GitHub GraphQL", &data, token));
    }
    match operation {
        Operation::Comment(..) | Operation::LineComment(..)
            if data["id"].as_u64().is_none_or(|id| id == 0) =>
        {
            diagnostic.failed("missing_mutation_result");
            return Err(Error::Invalid);
        }
        Operation::DeleteBranch { .. } if !data["data"]["updateRefs"].is_object() => {
            diagnostic.failed("missing_mutation_result");
            return Err(Error::Invalid);
        }
        Operation::Comment(..) | Operation::LineComment(..) | Operation::DeleteBranch { .. } => {
            diagnostic.submitted();
        }
        Operation::Merge(..) | Operation::MergeResult(..) => match data["status"].as_str() {
            Some("merged")
                if status == 200
                    && data["details"]["sha"]
                        .as_str()
                        .is_some_and(|sha| !sha.is_empty()) =>
            {
                diagnostic.merged();
            }
            Some("pending" | "enqueued") => diagnostic.submitted(),
            Some("failed") => {
                diagnostic.failed("merge_declined");
                return Err(api_error("GitHub", &data["details"], token));
            }
            _ => {
                diagnostic.failed("invalid_response");
                return Err(Error::Invalid);
            }
        },
        Operation::GraphInput(query, vars) if query.starts_with("mutation") => {
            let result = &data["data"]["result"];
            let valid = if let Some(id) = vars["input"]["clientMutationId"].as_str() {
                result["clientMutationId"] == id
            } else {
                result["item"]["id"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty())
            };
            if !valid {
                diagnostic.failed("missing_mutation_result");
                return Err(Error::Invalid);
            }
            diagnostic.submitted();
        }
        _ => diagnostic.received_data(),
    }
    Ok(Page { more, data })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MergeRules {
    Enforce,
    Bypass,
}

#[derive(Clone, Copy)]
pub(crate) enum Operation<'a> {
    Graph(&'a str, Option<u64>),
    Branch(&'a str, Option<u64>, &'a str),
    GraphInput(&'a str, &'a serde_json::Value),
    ReviewFiles(u64, u32),
    LineComment(u64, &'a serde_json::Value),
    DeleteBranch {
        number: u64,
        repository_id: &'a str,
        branch: &'a str,
        head: &'a str,
    },
    MergeResult(u64, uuid::Uuid),
    Merge(u64, &'a str, Option<MergeMethod>, MergeRules),
    Comment(u64, &'a str, &'a str),
}

impl Operation<'_> {
    fn diagnostic(self) -> Request {
        match self {
            Self::Graph(query, n) => Request::new(
                if n.is_none() {
                    "pullRequests"
                } else if query.contains("mergeable") {
                    "pullRequest.details"
                } else {
                    "pullRequest"
                },
                n,
                None,
            ),
            Self::GraphInput(query, _) => Request::new(
                if query.starts_with("mutation ChangePullRequest(") {
                    "changePullRequestStatus"
                } else if query.contains("deletePullRequestReviewComment") {
                    "deletePullRequestReviewComment"
                } else if query.contains("viewerCanDelete body state") {
                    "checkReviewComment"
                } else {
                    "reviewComments"
                },
                None,
                None,
            ),
            Self::ReviewFiles(n, _) => Request::new("pulls.files", Some(n), None),
            Self::LineComment(n, _) => Request::new("pulls.comments.create", Some(n), None),
            Self::Branch(_, n, _) => Request::new("branch", n, None),
            Self::DeleteBranch { number, head, .. } => {
                Request::new("updateRefs", Some(number), Some(head))
            }
            Self::MergeResult(n, _) => Request::new("pulls.merge_result", Some(n), None),
            Self::Merge(n, head, ..) => Request::new("pulls.merge", Some(n), Some(head)),
            Self::Comment(n, head, _) => {
                Request::new("issues.comments.create", Some(n), Some(head))
            }
        }
    }
}

pub(crate) struct Page {
    pub more: bool,
    pub data: serde_json::Value,
}

#[cfg(test)]
impl Repositories {
    pub(crate) fn fixture(middleware: impl ureq::middleware::Middleware) -> Self {
        Self {
            account_id: 1,
            client: Client(
                ureq::Agent::config_builder()
                    .http_status_as_error(false)
                    .middleware(middleware)
                    .build()
                    .into(),
            ),
            token: "fixture".into(),
            allowed: ["org/main".to_owned()].into(),
        }
    }
}

fn http_error(
    mut response: ureq::http::Response<ureq::Body>,
    token: &str,
    operation: Operation<'_>,
    diagnostic: &Request,
) -> Error {
    let status = response.status();
    if status.as_u16() == 401 {
        diagnostic.failed("authorization");
        return Error::Expired;
    }
    let data: serde_json::Value = response
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()
        .unwrap_or_default();
    diagnostic.rejection(&data);
    if status.as_u16() == 422
        && let Operation::LineComment(_, body) = operation
    {
        // A review may have started on GitHub since the preflight check.
        if data["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .chain([&data["message"]])
            .filter_map(|e| e["message"].as_str().or_else(|| e.as_str()))
            .any(|message| message.to_ascii_lowercase().contains("pending review"))
        {
            return Error::PendingReview;
        }
        if let Some(error) = range_error(&data, body) {
            return error;
        }
    }
    let detail =
        if matches!(operation, Operation::Merge(..)) && data["details"]["message"].is_string() {
            &data["details"]
        } else {
            &data
        };
    api_error(&format!("GitHub HTTP {status}"), detail, token)
}

fn range_error(data: &serde_json::Value, location: &serde_json::Value) -> Option<Error> {
    for error in data["errors"].as_array()? {
        let line = match (error["field"].as_str(), error["message"].as_str()) {
            (Some("pull_request_review_thread.line"), Some("could not be resolved"))
            | (None, Some("Line could not be resolved")) => &location["line"],
            (Some("pull_request_review_thread.start_line"), Some("could not be resolved")) => {
                &location["start_line"]
            }
            (None, Some("Start line could not be resolved")) => &location["startLine"],
            _ => continue,
        };
        if let Some(n) = line.as_u64() {
            return Some(Error::Api(format!(
                "GitHub couldn’t resolve L{n}. Select lines within one PR patch hunk and retry."
            )));
        }
    }
    None
}

// Only show structured diagnostics, never headers, raw bodies or request variables.
fn api_error(source: &str, data: &serde_json::Value, token: &str) -> Error {
    let mut reasons = Vec::new();
    for e in data["errors"].as_array().into_iter().flatten().take(3) {
        let Some(message) = e["message"]
            .as_str()
            .or_else(|| e.as_str())
            .or_else(|| e["code"].as_str())
        else {
            continue;
        };
        let reason = match e["field"].as_str() {
            Some(field) => format!("{field} {message}"),
            None => message.to_owned(),
        };
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }
    let detail = if reasons.is_empty() {
        data["message"]
            .as_str()
            .unwrap_or("Request failed.")
            .to_owned()
    } else {
        reasons.join(" · ")
    };
    let clean = detail
        .replace(token, "[redacted]")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Error::Api(format!("{source} · {clean:.300}"))
}

#[test]
fn offline_body_read_is_distinct_from_malformed_json() {
    struct Interrupted;
    impl std::io::Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::ConnectionReset.into())
        }
    }
    for (body, expected) in [
        (ureq::Body::builder().reader(Interrupted), Error::Network),
        (ureq::Body::builder().data("invalid"), Error::Invalid),
    ] {
        let reply = ureq::http::Response::new(body);
        assert_eq!(
            decode::<serde_json::Value>(Request::new("account.user", None, None), Ok(reply)),
            Err(expected)
        );
    }
    let reply = ureq::http::Response::new(ureq::Body::builder().reader(Interrupted));
    assert!(matches!(
        decode_page(
            Operation::Graph("query", None),
            &Request::new("pulls.list", None, None),
            reply,
            "fixture"
        ),
        Err(Error::Network)
    ));
}
