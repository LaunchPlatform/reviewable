//! Only these two GitHub hosts receive credentials. Never follow redirects.
use super::{API_ORIGIN, Error, Result};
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

fn decode<T: DeserializeOwned>(
    response: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<T> {
    let mut response = response.map_err(|_| Error::Network)?;
    match response.status().as_u16() {
        // OAuth servers can return a structured error with HTTP 400.
        200 | 400 => response.body_mut().read_json().map_err(|_| Error::Invalid),
        401 => Err(Error::Expired),
        403 | 429 => Err(Error::Restricted),
        _ => Err(Error::Network),
    }
}

impl Transport for Client {
    fn post<T: DeserializeOwned>(&self, path: &str, fields: &[(&str, &str)]) -> Result<T> {
        decode(
            self.0
                .post(format!("https://github.com/login/{path}"))
                .header("Accept", "application/json")
                .send_form(fields.iter().copied()),
        )
    }
    fn get<T: DeserializeOwned>(&self, path: &str, token: &str) -> Result<T> {
        decode(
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
        super::check(cancel)?;
        if !self.allows(repo) {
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
            Operation::Sources(before, after) => {
                let (owner, name) = repo.split_once('/').ok_or(Error::Invalid)?;
                let query = "query($owner:String!, $name:String!, $before:String!, $after:String!, $old:Boolean!, $new:Boolean!) {
                    repository(owner:$owner, name:$name) {
                        before:object(expression:$before) @include(if:$old) { ... on Blob { text isBinary isTruncated } }
                        after:object(expression:$after) @include(if:$new) { ... on Blob { text isBinary isTruncated } }
                    }
                }";
                graphql().send_json(serde_json::json!({
                    "query": query,
                    "variables": {"owner":owner,"name":name,
                        "before":before.unwrap_or_default(),"after":after.unwrap_or_default(),
                        "old":before.is_some(),"new":after.is_some()}
                }))
            }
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
            Operation::Tree(oid) => agent
                .get(format!("{base}/git/trees/{oid}?recursive=1"))
                .header("Authorization", auth)
                .call(),
            Operation::Files(path, page) => agent
                .get(format!("{base}/{path}?per_page=100&page={page}"))
                .header("Authorization", auth)
                .call(),
            Operation::DeleteBranch {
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
            Operation::Merge(n, sha, method) => agent
                .put(format!("{base}/pulls/{n}/merge"))
                .header("Authorization", auth)
                .send_json(serde_json::json!({"sha":sha,"merge_method":method})),
            Operation::Comment(n, body) => agent
                .post(format!("{base}/issues/{n}/comments"))
                .header("Authorization", auth)
                .send_json(serde_json::json!({"body":body})),
        };
        let mut response = response.map_err(|_| Error::Network)?;
        super::check(cancel)?;
        match response.status().as_u16() {
            200 | 201 => (),
            401 => return Err(Error::Expired),
            403 | 404 | 429 => return Err(Error::Restricted),
            405 | 409 | 422 => return Err(Error::Denied),
            _ => return Err(Error::Network),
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
            .map_err(|_| Error::Invalid)?;
        if data.get("errors").is_some() {
            return Err(Error::Restricted);
        }
        Ok(Page { data, more })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Clone, Copy)]
pub(crate) enum Operation<'a> {
    Graph(&'a str, Option<u64>),
    Branch(&'a str, Option<u64>, &'a str),
    Sources(Option<&'a str>, Option<&'a str>),
    Tree(&'a str),
    Files(&'a str, u32),
    DeleteBranch {
        repository_id: &'a str,
        branch: &'a str,
        head: &'a str,
    },
    Merge(u64, &'a str, MergeMethod),
    Comment(u64, &'a str),
}

pub(crate) struct Page {
    pub data: serde_json::Value,
    pub more: bool,
}

#[cfg(test)]
impl Repositories {
    pub(crate) fn fixture(middleware: impl ureq::middleware::Middleware) -> Self {
        Self {
            account_id: 1,
            client: Client(
                ureq::Agent::config_builder()
                    .middleware(middleware)
                    .build()
                    .into(),
            ),
            token: "fixture".into(),
            allowed: ["org/main".to_owned()].into(),
        }
    }
}
