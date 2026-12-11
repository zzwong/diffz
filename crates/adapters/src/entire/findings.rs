//! Read-only Change findings, including stale and dismissed ones, and the code
//! version each finding's review covers. Locations stay in each finding's
//! original code version; matching them to the diff happens in core.
use super::discussions::{MAX_CONTEXT_BYTES, MAX_PAGES, PAGE_SIZE, Scope, cursor_valid, nullable};
use super::*;
use diffz_core::discussion::{Finding, FindingList, ReviewVersion};

const MAX_TEXT: usize = 65536;
const MAX_SUGGESTIONS: usize = 16;
/// Review detail reads per findings read. Findings in reviews past this stay off
/// the diff lines.
const MAX_REVIEWS: usize = 20;
const MAX_REVIEW_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct ReviewDetail {
    review: ReviewIdentity,
    code_version: CodeVersion,
}
#[derive(Deserialize)]
struct ReviewIdentity {
    id: String,
    trail_id: String,
    code_version_id: String,
}
#[derive(Deserialize)]
struct CodeVersion {
    id: String,
    trail_id: String,
    #[serde(default)]
    head_sha: Option<String>,
}

#[derive(Deserialize)]
struct Page {
    #[serde(deserialize_with = "nullable")]
    comments: Vec<Finding>,
    #[serde(default)]
    next_cursor: Option<String>,
    event_cursor: String,
}
fn short(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)
}
fn validate(f: &Finding, change: &str) -> Result<()> {
    let long = |s: &Option<String>| s.as_ref().is_some_and(|s| s.len() > MAX_TEXT);
    if !opaque_id(&f.id)
        || f.trail_id != change
        || !opaque_id(&f.review_id)
        || !short(&f.code_version_id)
        || !short(&f.status)
        || f.stale_outcome.len() > 128
        || long(&f.title)
        || long(&f.body)
        || f.severity.as_ref().is_some_and(|s| s.len() > 128)
        || f.discussion_id.as_ref().is_some_and(|id| !opaque_id(id))
        || f.location
            .file_path
            .as_ref()
            .is_some_and(|p| p.len() > 4096)
        || f.suggested_changes.len() > MAX_SUGGESTIONS
        || f.suggested_changes
            .iter()
            .any(|c| c.change_type.len() > 128 || long(&c.patch) || long(&c.instruction))
    {
        return Err("Entire returned a malformed or cross-Change finding".into());
    }
    Ok(())
}

impl EntireReader {
    /// Read at most 1,000 findings across ten pages and 8 MiB. Entire leaves out
    /// stale and dismissed findings unless asked, so every page sends both filters.
    pub fn findings(&self, target: &RemoteTarget, cancel: Cancellation) -> Result<FindingList> {
        let scope = self.change_scope(target, cancel.clone())?;
        let mut result = FindingList {
            items: vec![],
            has_more: false,
            event_cursors: vec![],
            versions: vec![],
        };
        let path = format!("{}/reviews/comments", scope.endpoint);
        let mut cursor = String::new();
        let mut cursors = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut bytes = 0;
        for _ in 0..MAX_PAGES {
            if cancel.cancelled() {
                return Err("Entire finding read cancelled".into());
            }
            let mut params = vec![
                ("stale", "any"),
                ("include_dismissed", "true"),
                ("per_page", "100"),
            ];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let raw = self.request_limited(
                &scope.login,
                Some(&scope.origin),
                &query(&path, &params),
                cancel.clone(),
                MAX_CONTEXT_BYTES - bytes,
            )?;
            bytes += raw.len();
            let page: Page = serde_json::from_slice(&raw)
                .map_err(|_| "Entire finding page has an unsupported shape")?;
            if page.comments.len() > PAGE_SIZE || !cursor_valid(&page.event_cursor) {
                return Err("Entire finding page exceeds its safety limit".into());
            }
            for item in page.comments {
                validate(&item, &scope.change)?;
                if !ids.insert(item.id.clone()) {
                    return Err("Entire finding pages repeat an identity; reload the list".into());
                }
                result.items.push(item);
            }
            result.event_cursors.push(page.event_cursor);
            cursor = page.next_cursor.unwrap_or_default();
            result.has_more = !cursor.is_empty();
            if !result.has_more {
                break;
            }
            if !cursor_valid(&cursor) || !cursors.insert(cursor.clone()) {
                return Err(
                    "Entire finding pagination returned an invalid or repeated cursor".into(),
                );
            }
        }
        result.versions = self.review_versions(&scope, &result.items, &cancel)?;
        self.finish_change_read(&scope, target, cancel)?;
        Ok(result)
    }

    /// The code version of each review that has findings on files. A review whose
    /// detail cannot be read, or does not agree with itself or this Change, is
    /// left out, so its findings stay off the diff lines while the list loads.
    fn review_versions(
        &self,
        scope: &Scope,
        findings: &[Finding],
        cancel: &Cancellation,
    ) -> Result<Vec<ReviewVersion>> {
        let reviews: BTreeSet<&str> = findings
            .iter()
            .filter(|f| f.location.granularity != "whole_change")
            .map(|f| f.review_id.as_str())
            .collect();
        let mut versions = vec![];
        for id in reviews.into_iter().take(MAX_REVIEWS) {
            // Only the review and its code version are wanted, not its findings.
            let path = query(
                &format!("{}/reviews/{}", scope.endpoint, encode(id)),
                &[("per_page", "1")],
            );
            let read = self.request_limited(
                &scope.login,
                Some(&scope.origin),
                &path,
                cancel.clone(),
                MAX_REVIEW_BYTES,
            );
            if cancel.cancelled() {
                return Err("Entire finding read cancelled".into());
            }
            let Some(detail) = read
                .ok()
                .and_then(|raw| serde_json::from_slice::<ReviewDetail>(&raw).ok())
            else {
                continue;
            };
            let head = detail
                .code_version
                .head_sha
                .filter(|sha| sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()));
            if detail.review.id != id
                || detail.review.trail_id != scope.change
                || detail.code_version.trail_id != scope.change
                || detail.review.code_version_id != detail.code_version.id
                || !short(&detail.code_version.id)
            {
                continue;
            }
            versions.push(ReviewVersion {
                review_id: id.into(),
                code_version_id: detail.code_version.id,
                head_sha: head,
            });
        }
        Ok(versions)
    }
}
