//! The outbox owns both POSTs. Every mutation runs once, with no read retry
//! wrapper. Only a checkpointed review can receive a findings batch.
use super::{discussions::Scope, *};
use crate::store::Store;
use diffz_core::review::*;
use serde::Serialize;
use serde_json::value::to_raw_value;
use std::cell::OnceCell;

mod evidence;

#[derive(Serialize)]
struct Approval<'a> {
    event: &'static str,
    expected_head_sha: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<&'a str>,
}

#[derive(Serialize)]
struct Batch<'a> {
    summary: Option<&'a str>,
    comments: Vec<Comment<'a>>,
}

#[derive(Serialize)]
struct Comment<'a> {
    client_id: String,
    body: &'a str,
    severity: &'static str,
    location: Location<'a>,
}

#[derive(Serialize)]
struct Location<'a> {
    granularity: &'static str,
    file_path: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected_text: Option<&'a str>,
}

fn client_id(p: &PreparedReview, c: &PreparedComment) -> String {
    digest(&[b"entire-finding", p.id.0.as_bytes(), c.draft.0.as_bytes()])
}

pub(super) fn payload(p: &PreparedReview) -> Box<RawValue> {
    let summary = (!p.summary.trim().is_empty()).then_some(p.summary.as_str());
    match p.verdict {
        Verdict::Approve => to_raw_value(&Approval {
            event: "approve",
            expected_head_sha: &p.target.head,
            body: summary,
        }),
        Verdict::Comment => {
            let comments = p
                .comments
                .iter()
                .map(|c| {
                    let range = !c.file_level && c.start_line != c.line;
                    Comment {
                        client_id: client_id(p, c),
                        body: &c.body,
                        severity: "low",
                        location: Location {
                            granularity: if c.file_level {
                                "file"
                            } else if range {
                                "range"
                            } else {
                                "line"
                            },
                            file_path: &c.path,
                            start_line: (!c.file_level).then_some(c.start_line),
                            end_line: range.then_some(c.line),
                            selected_text: c.selected_text.as_deref(),
                        },
                    }
                })
                .collect();
            to_raw_value(&Batch { summary, comments })
        }
        Verdict::RequestChanges => to_raw_value(&()),
    }
    .expect("serializable Entire request")
}

pub(crate) fn phase(p: &PreparedReview) -> OutboxPhase {
    let payload = payload(p).get().to_owned();
    if p.verdict == Verdict::Approve {
        return OutboxPhase::Approval {
            request: ApprovalRequest {
                payload,
                expected_head_sha: p.target.head.clone(),
            },
        };
    }
    let key = |step: &[u8]| digest(&[step, p.id.0.as_bytes(), p.fingerprint.as_bytes()]);
    OutboxPhase::Review {
        requests: ReviewRequests {
            start_payload:
                serde_json::json!({"base_sha":p.target.comparison_base,"head_sha":p.target.head})
                    .to_string(),
            publish_payload: payload,
            start_idempotency_key: key(b"entire-start"),
            publish_idempotency_key: key(b"entire-publish"),
            client_ids: p
                .comments
                .iter()
                .map(|c| (c.draft.clone(), client_id(p, c)))
                .collect(),
        },
        started: None,
    }
}

enum Failure {
    Rejected(String),
    Unknown(String),
}
type Attempt<T> = std::result::Result<T, Failure>;
const MOVED: &str = "The Change head moved. Refresh before preparing another review.";

impl EntireReader {
    pub(crate) fn publish(&self, store: &Store, mut e: OutboxEntry) -> Result<OutboxEntry> {
        let p = &e.prepared;
        if let Some(OutboxPhase::Review { requests, .. }) = &e.phase
            && requests.publish_payload.len() > MAX_ENTIRE_BATCH_BYTES
        {
            return Err("Entire findings exceed the 2 MiB batch limit.".into());
        }
        if !p.verify(&EntireRules)
            || !EntireRules.supports(p.verdict)
            || p.comments.len() > 100
            || e.phase.as_ref() != Some(&phase(p))
            || (p.verdict == Verdict::Approve && !p.comments.is_empty())
            || (p.verdict == Verdict::Comment
                && p.comments.is_empty()
                && p.summary.trim().is_empty())
        {
            return Err("Entire requests differ from the preview".into());
        }
        let scope = match self.preflight(&mut e) {
            Ok(scope) => scope,
            Err(error) => {
                e.state = OutboxState::Rejected;
                e.diagnostic = Some(format!("No write sent. {error}"));
                store.transition(&e, &EntireRules)?;
                return Ok(e);
            }
        };
        e.state = OutboxState::InFlight;
        store.transition(&e, &EntireRules)?;
        match self.submit(&scope, store, &mut e) {
            Ok(id) => {
                e.state = OutboxState::Confirmed;
                e.remote_id = Some(id);
            }
            Err(Failure::Rejected(reason)) => {
                e.state = OutboxState::Rejected;
                e.diagnostic = Some(reason);
            }
            Err(Failure::Unknown(reason)) => {
                e.state = OutboxState::UnknownOutcome;
                e.diagnostic = Some(
                    if matches!(e.phase, Some(OutboxPhase::Review { started: None, .. })) {
                        format!("{reason} No review ID was saved. No findings were sent.")
                    } else {
                        reason
                    },
                );
            }
        }
        store.record_outcome(&e, &EntireRules)?;
        Ok(e)
    }

    fn preflight(&self, e: &mut OutboxEntry) -> Result<Scope> {
        let t = &e.prepared.target;
        if self.curl.is_none() {
            return Err("Install curl to publish to Entire".into());
        }
        let scope = self.routed_scope(t, Cancellation::default())?;
        if e.prepared.verdict == Verdict::Approve {
            e.baseline_review_ids = self
                .approval_rows(&scope)?
                .into_iter()
                .map(|a| a.id)
                .collect();
        }
        let detail = self.validated_change(&scope, t, Cancellation::default())?;
        if !matches!(detail["status"].as_str(), Some("open" | "draft")) {
            return Err("The Change is no longer open. Refresh to check its status.".into());
        }
        Ok(scope)
    }

    fn submit(&self, scope: &Scope, store: &Store, e: &mut OutboxEntry) -> Attempt<String> {
        let p = &e.prepared;
        match e.phase.as_ref().expect("validated phase") {
            OutboxPhase::Approval { request } => {
                let frozen: Value = serde_json::from_str(&request.payload)
                    .map_err(|_| Failure::Rejected("Invalid saved Entire approval.".into()))?;
                let response = self.post(scope, "approvals", None, &request.payload)?;
                let a = &response["approval"];
                if response["ok"] == true
                    && matches!(a["event"].as_str(), Some("approved" | "approve"))
                    && (a["body"].is_null() || a["body"].is_string())
                    && a["body"].as_str().unwrap_or_default()
                        == frozen["body"].as_str().unwrap_or_default()
                    && a["commit_sha"] == request.expected_head_sha
                    && let Some(id) = a["id"].as_str().filter(|id| opaque_id(id))
                    && !e.baseline_review_ids.iter().any(|old| old == id)
                {
                    return Ok(id.into());
                }
                Err(Failure::Unknown(
                    "Entire did not return a verifiable new approval.".into(),
                ))
            }
            OutboxPhase::Review { requests, .. } => {
                let response = self.post(
                    scope,
                    "reviews",
                    Some(&requests.start_idempotency_key),
                    &requests.start_payload,
                )?;
                let started = validate_start_metadata(&response, p, scope)?;
                if !self.review_revision_matches(
                    scope,
                    &p.target,
                    &started,
                    &response,
                    &OnceCell::new(),
                ) {
                    return Err(Failure::Rejected(
                        "Could not verify the Entire review base and head. No findings were sent. Refresh before preparing another review.".into(),
                    ));
                }
                let path = format!("reviews/{}/comments", started.review_id);
                let next = OutboxPhase::Review {
                    requests: requests.clone(),
                    started: Some(started.clone()),
                };
                let checkpoint = store
                    .update_outbox_phase(p, next, &EntireRules)
                    .map_err(|_| Failure::Unknown("Could not save the started review.".into()))?;
                let sent = self
                    .post(
                        scope,
                        &path,
                        Some(&requests.publish_idempotency_key),
                        &requests.publish_payload,
                    )
                    .map(|response| complete_batch(&response, requests));
                e.phase = checkpoint.phase;
                if !sent? {
                    return Err(Failure::Unknown(
                        "Entire returned incomplete or conflicting finding results.".into(),
                    ));
                }
                Ok(started.review_id)
            }
        }
    }

    fn post(&self, scope: &Scope, path: &str, key: Option<&str>, body: &str) -> Attempt<Value> {
        let url = format!("{}{}/{path}", scope.origin, scope.endpoint);
        let mut request = Self::curl_request(
            self.curl.as_ref().expect("checked curl"),
            &scope.login,
            &url,
            "POST",
            "Accept: application/json",
        );
        // A quoted curl config value keeps the frozen JSON and bearer off
        // argv. JSON string escaping protects quotes, backslashes and newlines.
        let mut config = String::from("header = \"Content-Type: application/json\"\n");
        if let Some(key) = key {
            config.push_str(&format!("header = \"Idempotency-Key: {key}\"\n"));
        }
        config.push_str(&format!(
            "data-binary = {}\n",
            serde_json::to_string(body).expect("JSON string")
        ));
        request.stdin.extend(config.as_bytes());
        let lost = || Failure::Unknown("Entire result unknown. No retry was attempted.".into());
        let output = Runner::run(request, Cancellation::default()).map_err(|_| lost())?;
        if !output.status.success() {
            return Err(lost());
        }
        let (status, raw) = raw_response(output.stdout).map_err(|_| lost())?;
        match status {
            200 | 201 if status == 200 || path == "reviews" => {
                serde_json::from_slice(&raw).map_err(|_| lost())
            }
            409 if path == "approvals" => {
                let moved = serde_json::from_slice::<Value>(&raw).is_ok_and(|problem| {
                    problem["code"] == "approval_head_mismatch"
                        || problem["type"] == "https://entire.com/errors/approval_head_mismatch"
                });
                let reason = if moved {
                    MOVED
                } else {
                    "Entire refused the approval (HTTP 409). Approvals may be disabled or unavailable for this Change."
                };
                Err(Failure::Rejected(reason.into()))
            }
            409 => Err(Failure::Rejected(
                "Entire refused this review (HTTP 409). No findings were published. Refresh and review the Change.".into(),
            )),
            400..=499 if !matches!(status, 408 | 429) => Err(Failure::Rejected(format!(
                "Entire refused the request (HTTP {status}). Drafts remain local."
            ))),
            _ => Err(Failure::Unknown(format!(
                "Entire result unknown (HTTP {status}). No retry was attempted."
            ))),
        }
    }
}

fn validate_start_metadata(v: &Value, p: &PreparedReview, scope: &Scope) -> Attempt<StartedReview> {
    let invalid = || {
        Failure::Rejected(
            "Entire returned a different or invalid review identity. No findings were sent.".into(),
        )
    };
    if v["trail_id"] != scope.change || v["repo_id"] != scope.placement {
        return Err(invalid());
    }
    let id = |field: &str| {
        v[field]
            .as_str()
            .filter(|id| opaque_id(id))
            .map(str::to_owned)
            .ok_or_else(invalid)
    };
    let limit = v["limits"]["max_comments_per_batch"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(invalid)?;
    if p.comments.len() > limit as usize || p.comments.len() > 100 {
        return Err(Failure::Rejected(format!(
            "Entire allows {limit} findings per batch. No findings were sent."
        )));
    }
    Ok(StartedReview {
        review_id: id("review_id")?,
        code_version_id: id("code_version_id")?,
        max_comments_per_batch: Some(limit),
    })
}

fn complete_batch(response: &Value, requests: &ReviewRequests) -> bool {
    let mut pending: BTreeSet<_> = requests
        .client_ids
        .iter()
        .map(|(_, id)| id.as_str())
        .collect();
    let Some(items) = response["results"].as_array() else {
        return false;
    };
    items.iter().all(|item| {
        item["error"].is_null()
            && matches!(item["status"].as_str(), Some("created" | "existing"))
            && item["client_id"]
                .as_str()
                .is_some_and(|id| pending.remove(id))
    }) && pending.is_empty()
}
