//! Never forward URLs, GraphQL text, submitted bodies or error strings.
use super::{Debug, Error, Info, NEXT, Relaxed, emit};
use serde::Serialize;
use serde_json::Value;
use std::time::Instant;

#[derive(Clone, Serialize)]
pub(crate) struct Fields {
    request: u64,
    endpoint: &'static str,
    pr: Option<u64>,
    revision: Option<String>,
    status: Option<u16>,
    request_id: Option<String>,
    request_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    validation: Option<Validation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    comment: Option<Comment>,
}

impl Fields {
    pub(super) fn omit_identifiers(&mut self) {
        self.pr = None;
        self.revision = None;
        self.request_id = None;
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Comment {
    pub(crate) delivery: &'static str,
    pub(crate) start_line: Option<u64>,
    pub(crate) start_side: Option<&'static str>,
    pub(crate) line: Option<u64>,
    pub(crate) side: Option<&'static str>,
    pub(crate) inside_hunk: Option<bool>,
    pub(crate) pending_review: Option<bool>,
}

#[derive(Clone, Serialize)]
struct Validation {
    resource: Option<&'static str>,
    field: Option<&'static str>,
    code: Option<&'static str>,
    message: Option<&'static str>,
    error_type: Option<&'static str>,
    path: Vec<Value>,
}

fn label(v: &Value) -> Option<&'static str> {
    const SAFE: &[&str] = &[
        "PullRequestReviewComment",
        "PullRequestReview",
        "PullRequest",
        "IssueComment",
        "ReviewThread",
        "line",
        "start_line",
        "side",
        "start_side",
        "position",
        "path",
        "body",
        "commit_id",
        "pull_request_review_id",
        "pull_request_review_thread.line",
        "pull_request_review_thread.start_line",
        "result",
        "item",
        "addPullRequestReviewThreadReply",
        "deletePullRequestReviewComment",
        "updatePullRequestReviewComment",
        "resolveReviewThread",
        "unresolveReviewThread",
        "user_id",
        "review_thread",
        "diff_hunk",
        "base",
        "custom",
        "invalid",
        "missing",
        "missing_field",
        "already_exists",
        "unprocessable",
        "not_found",
        "too_large",
        "too_small",
        "UNPROCESSABLE",
        "FORBIDDEN",
        "NOT_FOUND",
        "UNAUTHORIZED",
        "RATE_LIMITED",
        "VALIDATION_FAILED",
        "updateRefs",
        "addPullRequestReviewThread",
        "addPullRequestReview",
        "submitPullRequestReview",
        "addPullRequestReviewComment",
        "addComment",
        "input",
        "thread",
        "pullRequestReview",
        "subject",
    ];
    let s = v.as_str()?;
    Some(
        SAFE.iter()
            .copied()
            .find(|item| *item == s)
            .unwrap_or("redacted"),
    )
}

fn message(v: &Value) -> Option<&'static str> {
    let s = v.as_str()?.to_ascii_lowercase();
    Some(
        if s.contains("only have one pending review")
            || s.contains("pending review already exists")
            || s.contains("already have a pending review")
            || s.contains("already has a pending review")
        {
            "pending review already exists"
        } else if s.contains("diff hunk")
            || s.contains("diff_hunk")
            || s.contains("could not resolve to a line")
            || s.contains("line must be part of the diff")
        {
            "line outside diff hunk"
        } else if s.contains("line")
            && (s.contains("invalid")
                || s.contains("could not resolve")
                || s.contains("could not be resolved"))
        {
            "unresolvable line"
        } else if s.contains("validation failed") {
            "validation failed"
        } else if s.contains("resource not accessible") {
            "resource not accessible"
        } else if s.contains("bad credentials") {
            "bad credentials"
        } else {
            "redacted"
        },
    )
}

impl Validation {
    fn from_error(v: &Value) -> Self {
        Self {
            resource: label(&v["resource"]),
            field: label(&v["field"]),
            code: label(&v["code"]).or_else(|| label(&v["extensions"]["code"])),
            message: if v["message"] == "could not be resolved"
                && matches!(
                    v["field"].as_str(),
                    Some(
                        "line"
                            | "start_line"
                            | "pull_request_review_thread.line"
                            | "pull_request_review_thread.start_line"
                    )
                ) {
                Some("unresolvable line")
            } else {
                message(if v.is_string() { v } else { &v["message"] })
            },
            error_type: label(&v["type"]).or_else(|| label(&v["extensions"]["type"])),
            path: v["path"]
                .as_array()
                .into_iter()
                .flatten()
                .take(32)
                .map(|p| {
                    p.as_u64()
                        .map_or_else(|| Value::from(label(p).unwrap_or("redacted")), Value::from)
                })
                .collect(),
        }
    }
}

pub(crate) struct Request {
    fields: Fields,
    started: Instant,
    _scope: super::Scope,
}
impl Request {
    pub(crate) fn new(endpoint: &'static str, pr: Option<u64>, revision: Option<&str>) -> Self {
        Self::with_comment(
            endpoint,
            pr,
            revision,
            (endpoint == "issues.comments.create").then_some(Comment {
                delivery: "conversation",
                start_line: None,
                start_side: None,
                line: None,
                side: None,
                inside_hunk: None,
                pending_review: None,
            }),
        )
    }
    pub(crate) fn with_comment(
        endpoint: &'static str,
        pr: Option<u64>,
        revision: Option<&str>,
        comment: Option<Comment>,
    ) -> Self {
        let scope = super::scope("github", "request");
        let fields = Fields {
            request: NEXT.fetch_add(1, Relaxed),
            endpoint,
            pr,
            revision: revision
                .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(|s| s[..12].to_owned()),
            status: None,
            request_id: None,
            request_ms: 0,
            validation: None,
            comment,
        };
        if super::enabled(Debug) && endpoint != "review.preflight" {
            emit(Debug, "github", "send", Some(fields.clone()));
        }
        Self {
            fields,
            started: Instant::now(),
            _scope: scope,
        }
    }

    pub(crate) fn received(&mut self, response: &ureq::http::Response<ureq::Body>) {
        self.fields.status = Some(response.status().as_u16());
        self.fields.request_id = response
            .headers()
            .get("x-github-request-id")
            .and_then(|s| s.to_str().ok())
            .filter(|s| {
                s.len() <= 64
                    && s.split(':').count() == 5
                    && s.split(':')
                        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_hexdigit()))
            })
            .map(str::to_owned);
        self.record(super::Trace, "headers_received", None);
    }

    pub(crate) fn auth_status(&self) {
        // Device flow can return HTTP 400 while waiting for authorization.
        match self.fields.status {
            Some(200 | 400) => self.record(Debug, "auth_response", None),
            Some(401 | 403) => self.failed("authorization"),
            Some(429) => self.failed("rate_limited"),
            _ => self.failed("http_error"),
        }
    }

    pub(crate) fn failed(&self, reason: &'static str) {
        self.record(Error, reason, None);
    }
    fn record(&self, level: super::Level, event: &'static str, validation: Option<Validation>) {
        if !super::enabled(level) {
            return;
        }
        let mut fields = self.fields.clone();
        fields.request_ms = self.started.elapsed().as_millis();
        fields.validation = validation;
        emit(level, "github", event, Some(fields));
    }
    pub(crate) fn cancelled(&self) {
        self.record(Info, "cancelled_after_response", None);
    }
    pub(crate) fn received_data(&self) {
        self.record(Debug, "response", None);
    }
    pub(crate) fn submitted(&self) {
        self.record(Info, "submitted", None);
    }
    pub(crate) fn merged(&self) {
        self.record(Info, "merged", None);
    }
    pub(crate) fn rejection(&self, data: &Value) {
        let reason = match self.fields.status {
            Some(401 | 403) => "authorization",
            Some(429) => "rate_limited",
            Some(422) => "validation",
            Some(200..=299) => "graphql_error",
            _ => "http_error",
        };
        self.record(
            Error,
            reason,
            data.get("message").map(|_| Validation::from_error(data)),
        );
        if let Some(errors) = data.get("errors") {
            for error in errors
                .as_array()
                .map_or_else(|| std::slice::from_ref(errors), Vec::as_slice)
            {
                self.record(Error, "api_error", Some(Validation::from_error(error)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Comment, Request, Value};
    use crate::diagnostics::{CAPTURE, scope};
    use crate::github::{Error, Operation, Repositories};
    use serde_json::json;
    use std::sync::atomic::AtomicBool;

    fn collect(run: impl FnOnce()) -> Vec<Value> {
        CAPTURE.set(Some(Vec::new()));
        run();
        let lines = CAPTURE.take().unwrap();
        for line in &lines {
            for secret in [
                "PRIVATE",
                "fixture",
                "org/main",
                "ghp_",
                "Authorization",
                "cookie",
                "/home/",
                "https://",
                "secret.rs",
            ] {
                assert!(!line.contains(secret), "leaked {secret}");
            }
        }
        lines
            .iter()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn reply(status: u16, data: &Value) -> ureq::http::Response<ureq::Body> {
        ureq::http::Response::builder()
            .status(status)
            .header("x-github-request-id", "ABCD:1234:56:78:90")
            .header("set-cookie", "PRIVATE")
            .body(ureq::Body::builder().data(data.to_string()))
            .unwrap()
    }

    #[test]
    fn github_unresolvable_line_wording() {
        assert_eq!(
            super::message(&json!("Start line could not be resolved PRIVATE")),
            Some("unresolvable line")
        );
    }

    #[test]
    fn pr_122_distinguishes_direct_comment_failures() {
        for (end, pending, detail, expected) in [
            (
                19,
                false,
                "Could not resolve to a line in the diff hunk PRIVATE",
                "line outside diff hunk",
            ),
            (
                14,
                true,
                "User can only have one pending review per pull request PRIVATE",
                "pending review already exists",
            ),
        ] {
            let data = json!({"message":"Validation Failed","errors":[{"resource":"PullRequestReviewComment","field":"line","code":"custom","message":detail},{"field":"PRIVATE","message":"ghp_PRIVATE"}]});
            let records = collect(|| {
                let mut request = Request::with_comment(
                    "pulls.comments.create",
                    Some(122),
                    Some(&"a".repeat(40)),
                    Some(Comment {
                        delivery: "publish_now",
                        start_line: Some(12),
                        start_side: Some("RIGHT"),
                        line: Some(end),
                        side: Some("RIGHT"),
                        inside_hunk: Some((10..=15).contains(&end)),
                        pending_review: Some(pending),
                    }),
                );
                request.received(&reply(422, &data));
                request.rejection(&data);
            });
            let errors: Vec<_> = records
                .iter()
                .filter(|r| r["event"] == "api_error")
                .collect();
            assert_eq!(errors.len(), 2);
            let fields = &errors[0]["github"];
            assert_eq!(fields["status"], 422);
            assert_eq!(fields["revision"], "aaaaaaaaaaaa");
            assert_eq!(fields["validation"]["message"], expected);
            assert_eq!(fields["comment"]["pending_review"], pending);
            assert_eq!(fields["comment"]["inside_hunk"], end <= 15);
            assert_eq!(errors[1]["github"]["validation"]["message"], "redacted");
        }
    }

    struct CancelOnReply(std::sync::Arc<AtomicBool>);
    impl ureq::middleware::Middleware for CancelOnReply {
        fn handle(
            &self,
            _: ureq::http::Request<ureq::SendBody<'_>>,
            _: ureq::middleware::MiddlewareNext<'_>,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            self.0.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(reply(201, &json!({"id":1,"body":"PRIVATE"})))
        }
    }
    #[test]
    fn cancelled_write_keeps_status_without_assuming_success() {
        let records = collect(|| {
            let cancel = std::sync::Arc::new(AtomicBool::new(false));
            let api = Repositories::fixture(CancelOnReply(std::sync::Arc::clone(&cancel)));
            assert!(matches!(
                api.request("org/main", COMMENT, &cancel),
                Err(Error::Cancelled)
            ));
        });
        let cancelled = records
            .iter()
            .find(|r| r["event"] == "cancelled_after_response")
            .unwrap();
        assert_eq!(cancelled["level"], "INFO");
        assert_eq!(cancelled["github"]["status"], 201);
        assert_eq!(cancelled["github"]["request_id"], "ABCD:1234:56:78:90");
        assert!(!records.iter().any(|r| r["event"] == "submitted"));
    }

    struct Offline(u16, Value);
    impl ureq::middleware::Middleware for Offline {
        fn handle(
            &self,
            _: ureq::http::Request<ureq::SendBody<'_>>,
            _: ureq::middleware::MiddlewareNext<'_>,
        ) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            Ok(reply(self.0, &self.1))
        }
    }

    fn send(status: u16, data: Value, operation: Operation<'_>) -> Result<(), Error> {
        Repositories::fixture(Offline(status, data))
            .request("org/main", operation, &AtomicBool::new(false))
            .map(|_| ())
    }

    const MUTATION: Operation<'static> = Operation::DeleteBranch {
        number: 122,
        repository_id: "PRIVATE",
        branch: "PRIVATE",
        head: "PRIVATE",
    };
    const COMMENT: Operation<'static> =
        Operation::Comment(122, "PRIVATE", "PRIVATE body /home/user/secret.rs");

    #[test]
    fn graphql_http_success_can_hide_rejection_or_missing_data() {
        let records = collect(|| {
            assert!(matches!(
                send(
                    200,
                    json!({"errors":[{"type":"UNPROCESSABLE","path":["updateRefs",0,"PRIVATE"],"message":"PRIVATE"}]}),
                    MUTATION
                ),
                Err(Error::Api(_))
            ));
            for data in [json!({"data":{"updateRefs":null}}), json!({"data":{}})] {
                assert_eq!(send(200, data, MUTATION), Err(Error::Invalid));
            }
        });
        let error = records.iter().find(|r| r["event"] == "api_error").unwrap();
        assert_eq!(error["github"]["validation"]["error_type"], "UNPROCESSABLE");
        assert_eq!(
            error["github"]["validation"]["path"],
            json!(["updateRefs", 0, "redacted"])
        );
        assert_eq!(
            records
                .iter()
                .filter(|r| r["event"] == "missing_mutation_result")
                .count(),
            2
        );
        assert!(!records.iter().any(|r| r["event"] == "submitted"));
    }

    #[test]
    fn successful_submissions_are_separate_from_refresh_failure() {
        let records = collect(|| {
            let job = scope("pulls", "comment");
            send(201, json!({"id":1,"body":"PRIVATE"}), COMMENT).unwrap();
            drop(job);
            let mutation = scope("pulls", "delete_branch");
            send(
                200,
                json!({"data":{"updateRefs":{"clientMutationId":null}}}),
                MUTATION,
            )
            .unwrap();
            drop(mutation);
            let _refresh = scope("pulls", "refresh");
            assert!(matches!(
                send(
                    403,
                    json!({"message":"PRIVATE"}),
                    Operation::Graph("PRIVATE", Some(122))
                ),
                Err(Error::Api(_))
            ));
        });
        let outcomes: Vec<_> = records
            .iter()
            .filter(|r| r["level"] == "ERROR" || r["level"] == "INFO")
            .collect();
        assert_eq!(outcomes.len(), 3);
        assert_eq!(outcomes[0]["event"], "submitted");
        assert_eq!(outcomes[1]["event"], "submitted");
        assert_eq!(outcomes[2]["event"], "authorization");
        assert_ne!(outcomes[0]["operation"], outcomes[2]["operation"]);
        for outcome in &outcomes {
            assert_eq!(outcome["github"]["pr"], 122);
            assert!(records.iter().any(|r| r["event"] == "send"
                && r["operation"] == outcome["operation"]
                && r["github"]["request"] == outcome["github"]["request"]));
        }
        assert_ne!(
            outcomes[0]["github"]["request"],
            outcomes[2]["github"]["request"]
        );
    }

    #[test]
    fn empty_comment_response_cannot_be_reported_as_submitted() {
        let records = collect(|| {
            for body in [json!({}), json!({"id":null}), json!({"id":0})] {
                assert_eq!(send(201, body, COMMENT), Err(Error::Invalid));
            }
        });
        assert!(
            records
                .iter()
                .any(|r| r["event"] == "missing_mutation_result")
        );
        assert!(!records.iter().any(|r| r["event"] == "submitted"));
    }

    #[test]
    fn pending_review_classifier_requires_a_positive_match() {
        for message in ["No pending review found", "Review is not pending"] {
            assert_eq!(super::message(&json!(message)), Some("redacted"));
        }
        let records = collect(|| {
            let body = json!({"errors":["User can only have one pending review per pull request PRIVATE"]});
            assert!(matches!(send(422, body, COMMENT), Err(Error::Api(_))));
        });
        assert!(
            records
                .iter()
                .any(|r| r["github"]["validation"]["message"] == "pending review already exists")
        );
    }

    #[test]
    fn mutation_result_is_checked_independently_of_error_format() {
        assert_eq!(
            send(
                200,
                json!({"data":{"updateRefs":null},"errors":[]}),
                MUTATION
            ),
            Err(Error::Invalid)
        );
        assert!(matches!(
            send(
                200,
                json!({"errors":[{"message":"PRIVATE"},{"extensions":{"code":"UNPROCESSABLE"}}]}),
                MUTATION
            ),
            Err(Error::Api(_))
        ));
    }

    #[test]
    fn rest_error_uses_only_reviewed_metadata() {
        let records = collect(|| {
            let data = json!({"message":"Validation failed","errors":[{"resource":"PullRequestReviewComment","field":"line","message":"line must be part of the diff ghp_PRIVATE","code":"custom","value":"PRIVATE"}],"body":"PRIVATE"});
            assert!(matches!(send(422, data, COMMENT), Err(Error::Api(_))));
            let mut request = Request::new("pullRequest", None, Some("https://PRIVATE"));
            let mut response = reply(401, &Value::Null);
            response
                .headers_mut()
                .insert("x-github-request-id", "ghp_PRIVATE".parse().unwrap());
            request.received(&response);
            request.failed("authorization");
        });
        let error = records.iter().find(|r| r["event"] == "api_error").unwrap();
        assert_eq!(error["github"]["request_id"], "ABCD:1234:56:78:90");
        assert_eq!(error["github"]["comment"]["delivery"], "conversation");
        assert_eq!(error["github"]["validation"]["code"], "custom");
        assert_eq!(error["github"]["validation"]["field"], "line");
        assert_eq!(
            error["github"]["validation"]["resource"],
            "PullRequestReviewComment"
        );
    }
}
