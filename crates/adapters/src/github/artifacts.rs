//! GitHub Pull Request Artifacts reader via the documented REST API.
//!
//! Uses [`GithubReader::request`] directly so cancellation, subprocess limits,
//! pinned API version, and rate-limit handling are shared with the rest of the
//! GitHub adapter without requiring the preview `gh pr-artifact` CLI extension.

use super::GithubReader;
use crate::{AdapterError, Result};
use diffz_core::{
    domain::RemoteTarget,
    pr_artifacts::{
        ArtifactDetailPage, ArtifactKind, ArtifactList, ArtifactSummary, ArtifactVersion,
        MAX_ARTIFACT_HTML_PREVIEW_BYTES, MAX_ARTIFACT_LIST_ITEMS, MAX_ARTIFACT_MARKDOWN_BYTES,
        is_github_pr,
    },
    provider::Cancellation,
};
use serde_json::Value;
use std::sync::Arc;

/// Upper bound on raw JSON response size accepted from the artifacts endpoints.
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const DETAIL_PER_PAGE: u32 = 10;
const MAX_VERSIONS_PER_PAGE: usize = 50;
const MAX_NAME_CHARS: usize = 200;
const MAX_LOGIN_CHARS: usize = 100;
const MAX_TIMESTAMP_CHARS: usize = 40;
const MAX_UNKNOWN_TYPE_CHARS: usize = 40;

fn valid_segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn validate_target(target: &RemoteTarget) -> Result<()> {
    if !is_github_pr(target) {
        return Err("Pull request artifacts are only available for GitHub pull requests.".into());
    }
    if !valid_segment(&target.repository.owner) || !valid_segment(&target.repository.name) {
        return Err("Invalid GitHub repository identity for pull request artifacts.".into());
    }
    Ok(())
}

fn classify_status(status: u16, detail_number: Option<u64>) -> AdapterError {
    match status {
        401 | 403 => AdapterError::Message(
            "GitHub denied access to pull request artifacts; check your gh login and repository permissions."
                .into(),
        ),
        404 | 410 | 501 => match detail_number {
            Some(number) => AdapterError::Message(format!(
                "Pull request artifact #{number} was not found."
            )),
            None => AdapterError::Message(
                "Pull request artifacts are not available for this pull request or GitHub host."
                    .into(),
            ),
        },
        429 => AdapterError::Message(
            "GitHub rate-limited pull request artifact reads; try again shortly.".into(),
        ),
        500..=599 => AdapterError::Message(format!(
            "GitHub pull request artifacts are temporarily unavailable (HTTP {status})."
        )),
        _ => AdapterError::Message(format!(
            "Reading pull request artifacts failed with HTTP {status}."
        )),
    }
}

fn clean_text(raw: Option<&str>, max_chars: usize) -> String {
    let Some(s) = raw else {
        return String::new();
    };
    let mut out = String::new();
    let mut count = 0;
    for ch in s.chars() {
        if count >= max_chars {
            break;
        }
        if ch.is_control() {
            if matches!(ch, '\n' | '\r' | '\t') && !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
                count += 1;
            }
            continue;
        }
        out.push(ch);
        count += 1;
    }
    out.trim().to_string()
}

fn clean_opt(raw: Option<&str>, max_chars: usize) -> Option<String> {
    let s = clean_text(raw, max_chars);
    (!s.is_empty()).then_some(s)
}

fn clean_oid(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(s.to_ascii_lowercase())
    } else {
        None
    }
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn bound_body(kind: &ArtifactKind, raw: Option<&str>) -> (Option<Arc<str>>, usize, bool) {
    let Some(text) = raw else {
        return (None, 0, false);
    };
    let bytes = text.len();
    match kind {
        ArtifactKind::Generic => {
            if bytes <= MAX_ARTIFACT_MARKDOWN_BYTES {
                (Some(Arc::from(text)), bytes, false)
            } else {
                (None, bytes, true)
            }
        }
        ArtifactKind::EmbeddedHtml => {
            let truncated = bytes > MAX_ARTIFACT_HTML_PREVIEW_BYTES;
            let preview = truncate_utf8(text, MAX_ARTIFACT_HTML_PREVIEW_BYTES);
            (Some(Arc::from(preview)), bytes, truncated)
        }
        ArtifactKind::Unknown(_) => (None, bytes, bytes > 0),
    }
}

fn parse_kind(raw: Option<&str>) -> ArtifactKind {
    match raw {
        Some("generic") => ArtifactKind::Generic,
        Some("embedded_html") => ArtifactKind::EmbeddedHtml,
        other => ArtifactKind::from_api(&clean_text(other, MAX_UNKNOWN_TYPE_CHARS)),
    }
}

fn parse_summary(v: &Value) -> Option<ArtifactSummary> {
    let number = v.get("number").and_then(Value::as_u64).filter(|&n| n > 0)?;
    let id = v.get("id").and_then(Value::as_u64).unwrap_or(number);
    let kind = parse_kind(v.get("type").and_then(Value::as_str));
    let mut name = clean_text(v.get("name").and_then(Value::as_str), MAX_NAME_CHARS);
    if name.is_empty() {
        name = format!("Artifact #{number}");
    }
    let (body, body_bytes, body_truncated) =
        bound_body(&kind, v.get("body").and_then(Value::as_str));
    let commit_oid = clean_oid(v.get("commit_oid").and_then(Value::as_str));
    let creator = clean_opt(
        v.pointer("/creator/login").and_then(Value::as_str),
        MAX_LOGIN_CHARS,
    );
    let updated_by = clean_opt(
        v.pointer("/updated_by_actor/login").and_then(Value::as_str),
        MAX_LOGIN_CHARS,
    );
    let created_at = clean_text(
        v.get("created_at").and_then(Value::as_str),
        MAX_TIMESTAMP_CHARS,
    );
    let updated_at = clean_text(
        v.get("updated_at").and_then(Value::as_str),
        MAX_TIMESTAMP_CHARS,
    );
    Some(ArtifactSummary {
        id,
        number,
        kind,
        name,
        body,
        body_bytes,
        body_truncated,
        commit_oid,
        creator,
        updated_by,
        created_at,
        updated_at,
    })
}

fn parse_version(kind: &ArtifactKind, v: &Value) -> Option<ArtifactVersion> {
    let version = v
        .get("version")
        .and_then(Value::as_u64)
        .filter(|&n| n > 0)?;
    let name = clean_text(v.get("name").and_then(Value::as_str), MAX_NAME_CHARS);
    let (body, body_bytes, body_truncated) =
        bound_body(kind, v.get("body").and_then(Value::as_str));
    let commit_oid = clean_oid(v.get("commit_oid").and_then(Value::as_str));
    let actor = clean_opt(
        v.pointer("/actor/login").and_then(Value::as_str),
        MAX_LOGIN_CHARS,
    );
    let created_at = clean_text(
        v.get("created_at").and_then(Value::as_str),
        MAX_TIMESTAMP_CHARS,
    );
    Some(ArtifactVersion {
        version,
        name,
        body,
        body_bytes,
        body_truncated,
        commit_oid,
        actor,
        created_at,
    })
}

fn parse_list_json(bytes: &[u8]) -> Result<ArtifactList> {
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err("GitHub pull request artifacts response exceeded size limit.".into());
    }
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| "GitHub returned invalid artifacts JSON.")?;
    let array = value
        .as_array()
        .ok_or("GitHub pull request artifacts response was not a list.")?;
    let truncated = array.len() > MAX_ARTIFACT_LIST_ITEMS;
    let items = array
        .iter()
        .take(MAX_ARTIFACT_LIST_ITEMS)
        .filter_map(parse_summary)
        .collect();
    Ok(ArtifactList { items, truncated })
}

fn parse_detail_json(bytes: &[u8], page: u32) -> Result<ArtifactDetailPage> {
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err("GitHub pull request artifact response exceeded size limit.".into());
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| "GitHub returned invalid artifact detail JSON.")?;
    let artifact = value
        .get("artifact")
        .and_then(parse_summary)
        .ok_or("GitHub artifact detail response is missing artifact metadata.")?;
    let versions = value
        .get("versions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(MAX_VERSIONS_PER_PAGE)
                .filter_map(|v| parse_version(&artifact.kind, v))
                .collect()
        })
        .unwrap_or_default();
    let has_next_page = value
        .get("has_next_page")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok(ArtifactDetailPage {
        artifact,
        versions,
        page,
        has_next_page,
    })
}

impl GithubReader {
    pub fn pr_artifacts(
        &self,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<ArtifactList> {
        validate_target(target)?;
        let endpoint = format!(
            "repos/{}/{}/pulls/{}/artifacts?commit_oid=all",
            target.repository.owner, target.repository.name, target.pr
        );
        let response = self.request(
            &target.repository.host,
            &endpoint,
            "GET",
            None,
            "Accept: application/vnd.github+json",
            cancel,
        )?;
        if response.status != 200 {
            return Err(classify_status(response.status, None));
        }
        parse_list_json(&response.body)
    }

    pub fn pr_artifact_detail(
        &self,
        target: &RemoteTarget,
        number: u64,
        page: u32,
        cancel: Cancellation,
    ) -> Result<ArtifactDetailPage> {
        validate_target(target)?;
        if number == 0 {
            return Err("Invalid pull request artifact number.".into());
        }
        let page = page.max(1);
        let endpoint = format!(
            "repos/{}/{}/pulls/{}/artifacts/{number}?page={page}&per_page={DETAIL_PER_PAGE}",
            target.repository.owner, target.repository.name, target.pr
        );
        let response = self.request(
            &target.repository.host,
            &endpoint,
            "GET",
            None,
            "Accept: application/vnd.github+json",
            cancel,
        )?;
        if response.status != 200 {
            return Err(classify_status(response.status, Some(number)));
        }
        parse_detail_json(&response.body, page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_with_markdown_unassociated_and_bounded_html() {
        let big_html = format!("<!doctype html><p>{}</p>", "a".repeat(40_000));
        let payload = serde_json::json!([
            {
                "id": 823200,
                "number": 1,
                "type": "generic",
                "name": "visual-walkthrough.md",
                "body": "# Walkthrough\n\n![Shot](https://github.com/user-attachments/assets/2b73adb5-237f-4bbe-86a2-92e0720cc09a)",
                "commit_oid": "268cf8f341b0240054f124680bfa29ac6a8a3ada",
                "creator": { "login": "reviewer" },
                "updated_by_actor": { "login": "reviewer" },
                "created_at": "2026-12-19T03:13:04Z",
                "updated_at": "2026-12-19T03:13:04Z"
            },
            {
                "id": 298191,
                "number": 2,
                "type": "generic",
                "name": "Copilot\nReview\x07",
                "body": "Summary",
                "commit_oid": null,
                "creator": { "login": "Copilot" },
                "updated_by_actor": { "login": "Copilot" },
                "created_at": "2026-12-14T19:47:05Z",
                "updated_at": "2026-12-14T19:47:05Z"
            },
            {
                "id": 299988,
                "number": 5,
                "type": "embedded_html",
                "name": "Visual Diff",
                "body": big_html,
                "commit_oid": "969d614991210b9c6120bee0fe6ddd47afd1f1c6",
                "creator": { "login": "github-actions[bot]" },
                "updated_by_actor": { "login": "github-actions[bot]" },
                "created_at": "2026-12-14T21:34:17Z",
                "updated_at": "2026-12-14T21:34:17Z"
            }
        ]);
        let bytes = serde_json::to_vec(&payload).unwrap();
        let list = parse_list_json(&bytes).unwrap();
        assert!(!list.truncated);
        assert_eq!(list.items.len(), 3);

        assert_eq!(list.items[0].kind, ArtifactKind::Generic);
        assert!(list.items[0].body.is_some());
        assert!(!list.items[0].body_truncated);

        assert_eq!(list.items[1].name, "Copilot Review");
        assert!(list.items[1].commit_oid.is_none());

        assert_eq!(list.items[2].kind, ArtifactKind::EmbeddedHtml);
        assert_eq!(list.items[2].body_bytes, big_html.len());
        assert!(list.items[2].body_truncated);
        assert_eq!(
            list.items[2].body.as_ref().unwrap().len(),
            MAX_ARTIFACT_HTML_PREVIEW_BYTES
        );
    }

    #[test]
    fn parses_detail_with_shared_sha_revisions_and_pagination() {
        let payload = serde_json::json!({
            "artifact": {
                "id": 823200,
                "number": 1,
                "type": "generic",
                "name": "visual-walkthrough.md",
                "body": "v4 body",
                "commit_oid": "268cf8f341b0240054f124680bfa29ac6a8a3ada",
                "creator": { "login": "reviewer" },
                "updated_by_actor": { "login": "reviewer" },
                "created_at": "2026-12-19T02:45:48Z",
                "updated_at": "2026-12-19T03:13:04Z"
            },
            "versions": [
                {
                    "version": 4,
                    "name": "visual-walkthrough.md",
                    "body": "v4 body",
                    "commit_oid": "268cf8f341b0240054f124680bfa29ac6a8a3ada",
                    "actor": { "login": "reviewer" },
                    "created_at": "2026-12-19T03:13:04Z"
                },
                {
                    "version": 2,
                    "name": "visual-walkthrough.md",
                    "body": "v2 body",
                    "commit_oid": "5599a57e3d8c3eb4985e8e2e87c2167e947f3d76",
                    "actor": { "login": "reviewer" },
                    "created_at": "2026-12-19T03:10:52Z"
                },
                {
                    "version": 1,
                    "name": "visual-walkthrough.md",
                    "body": "v1 body",
                    "commit_oid": "5599a57e3d8c3eb4985e8e2e87c2167e947f3d76",
                    "actor": { "login": "reviewer" },
                    "created_at": "2026-12-19T02:45:48Z"
                }
            ],
            "has_next_page": true
        });
        let bytes = serde_json::to_vec(&payload).unwrap();
        let detail = parse_detail_json(&bytes, 1).unwrap();
        assert_eq!(detail.artifact.number, 1);
        assert_eq!(detail.versions.len(), 3);
        assert_eq!(detail.versions[1].version, 2);
        assert_eq!(detail.versions[2].version, 1);
        assert_eq!(detail.versions[1].commit_oid, detail.versions[2].commit_oid);
        assert!(detail.has_next_page);
    }

    #[test]
    fn discards_oversized_markdown_body_without_failing_list() {
        let huge_md = "x".repeat(MAX_ARTIFACT_MARKDOWN_BYTES + 10);
        let payload = serde_json::json!([{
            "id": 1,
            "number": 1,
            "type": "generic",
            "name": "huge.md",
            "body": huge_md,
            "commit_oid": null,
            "created_at": "2026-12-19T03:13:04Z",
            "updated_at": "2026-12-19T03:13:04Z"
        }]);
        let list = parse_list_json(&serde_json::to_vec(&payload).unwrap()).unwrap();
        assert_eq!(list.items.len(), 1);
        assert!(list.items[0].body.is_none());
        assert!(list.items[0].body_truncated);
        assert_eq!(list.items[0].body_bytes, MAX_ARTIFACT_MARKDOWN_BYTES + 10);
    }

    #[test]
    fn distinguishes_status_errors_from_empty_list() {
        let empty = parse_list_json(b"[]").unwrap();
        assert!(empty.items.is_empty());

        assert!(
            classify_status(404, None)
                .to_string()
                .contains("not available")
        );
        assert!(classify_status(404, Some(3)).to_string().contains("#3"));
        assert!(
            classify_status(403, None)
                .to_string()
                .contains("denied access")
        );
        assert!(
            classify_status(429, None)
                .to_string()
                .contains("rate-limited")
        );
        assert!(classify_status(503, None).to_string().contains("503"));
    }
}
