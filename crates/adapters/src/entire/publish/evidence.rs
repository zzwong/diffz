//! Reconciliation may run after the Change advances. Verify the current
//! account and route, but compare evidence against the original revision.
use super::*;
use crate::entire::discussions::{MAX_CONTEXT_BYTES, MAX_PAGES, cursor_valid, nullable};
use std::collections::BTreeMap;

// The CLI can re-escape a byte as six JSON bytes (e.g. \u003e).
// Allow the full batch, a repeated 64 KiB summary per page, plus 4 MiB
// for the review envelope, pagination and up to 100 finding records.
const MAX_REVIEW_BYTES: usize =
    6 * (MAX_ENTIRE_BATCH_BYTES + MAX_PAGES * MAX_REVIEW_SUMMARY_BYTES) + 4 * 1024 * 1024;

#[derive(Deserialize)]
pub(super) struct Event {
    pub(super) id: String,
    author: String,
    event: String,
    commit_sha: String,
    body: Option<String>,
}
#[derive(Deserialize)]
struct History {
    #[serde(deserialize_with = "nullable")]
    approvals: Vec<Event>,
}

impl EntireReader {
    /// Take one sample per evidence page. A failed check leaves the operation
    /// unresolved until the user explicitly asks again.
    fn evidence_page(&self, scope: &Scope, endpoint: &str, limit: usize) -> Result<Vec<u8>> {
        let request = self.read_request(&scope.login, Some(&scope.origin), endpoint, limit)?;
        let output = Runner::run(request, Cancellation::default())?;
        if !output.status.success() || response_status(&output.stderr) != Some(200) {
            return Err("Could not read Entire review evidence. No retry was attempted.".into());
        }
        Ok(output.stdout)
    }

    pub(super) fn approval_rows(&self, scope: &Scope) -> Result<Vec<Event>> {
        let raw = self.evidence_page(
            scope,
            &format!("{}/approvals", scope.endpoint),
            MAX_CONTEXT_BYTES,
        )?;
        let history: History =
            serde_json::from_slice(&raw).map_err(|_| "Invalid Entire approval history")?;
        let mut ids = BTreeSet::new();
        if history.approvals.len() > 1000
            || history
                .approvals
                .iter()
                .any(|a| !opaque_id(&a.id) || !ids.insert(&a.id))
        {
            return Err("Incomplete or repeated Entire approval identities".into());
        }
        Ok(history.approvals)
    }

    pub(crate) fn reconcile(&self, store: &Store, mut e: OutboxEntry) -> Result<OutboxEntry> {
        let p = &e.prepared;
        if !p.verify(&EntireRules) || !EntireRules.supports(p.verdict) {
            return Err("Entire preview could not be verified".into());
        }
        let scope = self.routed_scope(&p.target, Cancellation::default())?;
        self.check_change(&scope, &p.target)?;
        let original = phase(p);
        let id = match e.phase.as_ref() {
            Some(OutboxPhase::Review { started: None, .. }) => {
                e.diagnostic = Some("No review ID was saved. No findings were sent and the start will not be retried.".into());
                return Ok(e);
            }
            Some(
                actual @ OutboxPhase::Review {
                    started: Some(started),
                    requests,
                },
            ) if original.can_advance_to(actual)
                && opaque_id(&started.review_id)
                && opaque_id(&started.code_version_id) =>
            {
                self.review_matches(&scope, p, requests, started)?
                    .then(|| started.review_id.clone())
            }
            Some(actual @ OutboxPhase::Approval { request }) if actual == &original => {
                let me = self.json(&scope.login, None, "/api/v1/me", Cancellation::default())?;
                if me["global"]["accountId"] != p.target.account {
                    return Err("Entire account changed".into());
                }
                let handle = me["global"]["handle"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty());
                let frozen: Value = serde_json::from_str(&request.payload)?;
                let body = frozen["body"].as_str().unwrap_or_default();
                let mut matches = self.approval_rows(&scope)?.into_iter().filter(|a| {
                    !e.baseline_review_ids.contains(&a.id)
                        && matches!(a.event.as_str(), "approved" | "approve")
                        && a.commit_sha == request.expected_head_sha
                        && a.body.as_deref().unwrap_or_default() == body
                        && (a.author == p.target.account || Some(a.author.as_str()) == handle)
                });
                matches
                    .next()
                    .filter(|_| matches.next().is_none())
                    .map(|a| a.id)
            }
            _ => return Err("Entire request checkpoint differs from the prepared review".into()),
        };
        if let Some(id) = id {
            self.check_change(&scope, &p.target)?;
            let login = self.login(Cancellation::default())?;
            if self.account(&login, Cancellation::default())? != p.target.account {
                return Err("Entire account changed".into());
            }
            e.state = OutboxState::Confirmed;
            e.remote_id = Some(id);
            e.diagnostic = None;
            store.record_outcome(&e, &EntireRules)?;
        }
        Ok(e)
    }

    fn check_change(&self, scope: &Scope, t: &RemoteTarget) -> Result<()> {
        let detail = self.json(
            &scope.login,
            Some(&scope.origin),
            &scope.endpoint,
            Cancellation::default(),
        )?;
        if detail["id"] != scope.change || detail["number"] != t.pr {
            return Err("Reconciliation requires the original Entire Change".into());
        }
        Ok(())
    }

    // Only an explicit null permits resolving the base from the review diff.
    // Cache that evidence for this review, but check every page's own pins.
    pub(super) fn review_revision_matches(
        &self,
        scope: &Scope,
        target: &RemoteTarget,
        started: &StartedReview,
        version: &Value,
        diff_verified: &OnceCell<bool>,
    ) -> bool {
        if version["head_sha"] != target.head {
            return false;
        }
        match version.get("base_sha") {
            Some(Value::String(base)) => base == &target.comparison_base,
            Some(Value::Null) => {
                *diff_verified.get_or_init(|| self.review_diff_matches(scope, target, started))
            }
            _ => false,
        }
    }

    // A push-created code version may have no stored base. Its review diff
    // resolves the comparison. Ignore the patch itself and verify all pins.
    fn review_diff_matches(
        &self,
        scope: &Scope,
        target: &RemoteTarget,
        started: &StartedReview,
    ) -> bool {
        #[derive(Deserialize)]
        struct DiffPins {
            code_version_id: String,
            base_sha: String,
            head_sha: String,
        }
        let path = format!("{}/reviews/{}/diff", scope.endpoint, started.review_id);
        let Ok(raw) = self.evidence_page(scope, &path, MAX_RESPONSE) else {
            return false;
        };
        serde_json::from_slice::<DiffPins>(&raw).is_ok_and(|diff| {
            diff.code_version_id == started.code_version_id
                && diff.head_sha == target.head
                && diff.base_sha == target.comparison_base
        })
    }

    fn review_matches(
        &self,
        scope: &Scope,
        p: &PreparedReview,
        requests: &ReviewRequests,
        started: &StartedReview,
    ) -> Result<bool> {
        let batch: Value = serde_json::from_str(&requests.publish_payload)?;
        let mut expected = BTreeMap::new();
        for item in batch["comments"]
            .as_array()
            .ok_or("Invalid saved findings")?
        {
            expected.insert(text(item, "/client_id")?, item);
        }
        let path = format!("{}/reviews/{}", scope.endpoint, started.review_id);
        let mut cursor = String::new();
        let mut cursors = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut remaining = MAX_REVIEW_BYTES;
        let diff_verified = OnceCell::new();
        for _ in 0..MAX_PAGES {
            let mut params = vec![("stale", "any"), ("include_dismissed", "true")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let raw = self.evidence_page(scope, &query(&path, &params), remaining)?;
            remaining -= raw.len();
            let page: Value =
                serde_json::from_slice(&raw).map_err(|_| "Invalid Entire review evidence")?;
            let r = &page["review"];
            let v = &page["code_version"];
            if r["id"] != started.review_id
                || r["trail_id"] != scope.change
                || r["code_version_id"] != started.code_version_id
                || r.get("summary") != batch.get("summary")
                || r["actor_id"] != p.target.account
                || v["id"] != started.code_version_id
                || v["trail_id"] != scope.change
                || v["repo_id"] != scope.placement
                || !self.review_revision_matches(scope, &p.target, started, v, &diff_verified)
                || page
                    .pointer("/counts/total")
                    .is_some_and(|total| total != p.comments.len())
            {
                return Ok(false);
            }
            let comments = match page.get("comments") {
                Some(Value::Array(items)) => items.as_slice(),
                Some(Value::Null) => &[],
                _ => return Ok(false),
            };
            for c in comments {
                let Some(item) = c["client_id"].as_str().and_then(|id| expected.remove(id)) else {
                    return Ok(false);
                };
                let loc = &c["location"];
                if !c["id"]
                    .as_str()
                    .is_some_and(|id| opaque_id(id) && ids.insert(id.to_owned()))
                    || c["review_id"] != started.review_id
                    || c["code_version_id"] != started.code_version_id
                    || c["trail_id"] != scope.change
                    || c["repo_id"] != scope.placement
                    || c["actor_id"] != p.target.account
                    || c["body"] != item["body"]
                    || c["severity"] != "low"
                    || loc
                        .get("code_version_id")
                        .is_some_and(|id| id != &started.code_version_id)
                    || loc
                        .get("review_comment_id")
                        .is_some_and(|id| id != &c["id"])
                    || [
                        "granularity",
                        "file_path",
                        "start_line",
                        "end_line",
                        "start_column",
                        "end_column",
                        "selected_text",
                    ]
                    .iter()
                    .any(|&field| loc[field] != item["location"][field])
                {
                    return Ok(false);
                }
            }
            cursor = match page.get("next_cursor") {
                None | Some(Value::Null) => return Ok(expected.is_empty()),
                Some(Value::String(s)) if s.is_empty() => return Ok(expected.is_empty()),
                Some(Value::String(s)) if cursor_valid(s) && cursors.insert(s.clone()) => s.clone(),
                _ => return Ok(false),
            };
        }
        Ok(false)
    }
}
