//! On-demand checkpoint metadata for the commits in a Change's frozen range.
//! Only display fields are kept: prompts, summaries, transcripts and arbitrary
//! payloads are ignored and never stored. A permission refusal is reported as
//! inaccessible storage, never as an empty list or proof that no work happened.
use super::discussions::cursor_valid;
use super::*;
use diffz_core::review_details::{
    CheckpointCommit, CheckpointReport, CheckpointRow, CheckpointStatus,
};
use std::collections::HashSet;

pub(super) const MAX_COMMITS: usize = 250;
pub(super) const MAX_PAGES: usize = 10;
pub(super) const CHECKPOINT_LIMIT: usize = 50;
const MAX_CHECKPOINT_FILES: usize = 64;
const MAX_ID_CHARS: usize = 128;
const MAX_PATH_BYTES: usize = 4096;
const MAX_STATUS_CHARS: usize = 64;
const UNSUPPORTED_STATUS: &str = "Entire checkpoint status has an unsupported shape";
const UNSUPPORTED_COMMITS: &str = "Entire commit list has an unsupported shape";
const UNSUPPORTED_CHECKPOINTS: &str = "Entire checkpoint list has an unsupported shape";

enum HttpOutcome {
    Ok(Vec<u8>),
    Inaccessible,
    Unavailable(String),
}

impl EntireReader {
    /// Read checkpoint metadata for the Change's frozen commit range. This is a
    /// lazy read only; results stay in the caller's memory and are never saved
    /// into a Snapshot.
    pub fn checkpoints(
        &self,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<CheckpointReport> {
        let scope = self.change_scope(target, cancel.clone())?;
        let placement = target
            .entire
            .as_ref()
            .ok_or("Entire Change identity is missing; reopen the Trail")?
            .placement_id
            .clone();
        if cancel.cancelled() {
            return Err("Entire checkpoint read cancelled".into());
        }

        // Step A: does the caller's login have checkpoint storage access?
        let status_endpoint = format!("/api/v1/repos/{placement}/checkpoint-status");
        match self.checkpoint_get(
            &scope.login,
            &scope.origin,
            &status_endpoint,
            cancel.clone(),
        )? {
            HttpOutcome::Inaccessible => return Ok(CheckpointReport::inaccessible()),
            HttpOutcome::Unavailable(reason) => return Ok(CheckpointReport::unavailable(reason)),
            HttpOutcome::Ok(raw) => match read_status(&raw) {
                Ok(StatusAccess::Accessible) => {}
                Ok(StatusAccess::Inaccessible) => return Ok(CheckpointReport::inaccessible()),
                Ok(StatusAccess::Unavailable(reason)) | Err(reason) => {
                    return Ok(CheckpointReport::unavailable(reason));
                }
            },
        }

        // Step B: collect the commits in the pinned range.
        let mut commits = HashSet::new();
        let mut timeline = Vec::new();
        let mut commits_capped = false;
        let mut token: Option<String> = None;
        let mut seen_tokens = BTreeSet::new();
        for page in 0..MAX_PAGES {
            if cancel.cancelled() {
                return Err("Entire checkpoint read cancelled".into());
            }
            let mut params = vec![
                ("ref", target.head.as_str()),
                ("notRef", target.comparison_base.as_str()),
            ];
            if let Some(token) = token.as_deref() {
                params.push(("pageToken", token));
            }
            let endpoint = query(&format!("/api/v1/git/repos/{placement}/commits"), &params);
            let raw = match self.checkpoint_get(
                &scope.login,
                &scope.origin,
                &endpoint,
                cancel.clone(),
            )? {
                HttpOutcome::Inaccessible => return Ok(CheckpointReport::inaccessible()),
                HttpOutcome::Unavailable(reason) => {
                    return Ok(CheckpointReport::unavailable(reason));
                }
                HttpOutcome::Ok(raw) => raw,
            };
            let (page_commits, next) = match read_commit_page(&raw) {
                Ok(page) => page,
                Err(reason) => return Ok(CheckpointReport::unavailable(reason)),
            };
            for commit in page_commits {
                let sha = commit.sha.to_ascii_lowercase();
                if !commits.contains(&sha) && commits.len() >= MAX_COMMITS {
                    commits_capped = true;
                    break;
                }
                if commits.insert(sha) {
                    timeline.push(commit);
                }
            }
            if commits_capped {
                break;
            }
            let Some(next) = next else { break };
            if commits.len() >= MAX_COMMITS {
                // The page reached the commit cap and still has a next page.
                commits_capped = true;
                break;
            }
            if page + 1 == MAX_PAGES {
                commits_capped = true;
                break;
            }
            if !cursor_valid(&next) || !seen_tokens.insert(next.clone()) {
                return Ok(CheckpointReport::unavailable(
                    "Entire commit pagination returned an invalid or repeated cursor",
                ));
            }
            token = Some(next);
        }

        // Step C: list checkpoints, then keep only those whose commit is in range.
        let limit = CHECKPOINT_LIMIT.to_string();
        let mut params = Vec::with_capacity(2);
        if let Some(branch) = scope.branch.as_deref() {
            params.push(("branch", branch));
        }
        params.push(("limit", &limit));
        let endpoint = query(&format!("/api/v1/repos/{placement}/checkpoints"), &params);
        let raw =
            match self.checkpoint_get(&scope.login, &scope.origin, &endpoint, cancel.clone())? {
                HttpOutcome::Inaccessible => return Ok(CheckpointReport::inaccessible()),
                HttpOutcome::Unavailable(reason) => {
                    return Ok(CheckpointReport::unavailable(reason));
                }
                HttpOutcome::Ok(raw) => raw,
            };
        let (rows, capped) = match read_checkpoints(&raw) {
            Ok(Some(rows)) => rows,
            Ok(None) => return Ok(CheckpointReport::inaccessible()),
            Err(reason) => return Ok(CheckpointReport::unavailable(reason)),
        };
        let rows: Vec<CheckpointRow> = rows
            .into_iter()
            .filter(|row| commits.contains(&row.commit.to_ascii_lowercase()))
            .collect();
        let capped_at = capped.then_some(CHECKPOINT_LIMIT);
        let commits_capped_at = commits_capped.then_some(commits.len());
        self.finish_change_read(&scope, target, cancel)?;
        Ok(CheckpointReport {
            status: CheckpointStatus::Available {
                capped_at,
                commits_capped_at,
            },
            commits: timeline,
            rows,
        })
    }

    fn checkpoint_get(
        &self,
        login: &Login,
        origin: &str,
        endpoint: &str,
        cancel: Cancellation,
    ) -> Result<HttpOutcome> {
        if cancel.cancelled() {
            return Err("Entire checkpoint read cancelled".into());
        }
        match self.request_failure(
            login,
            Some(origin),
            endpoint,
            cancel.clone(),
            discussions::MAX_CONTEXT_BYTES,
        ) {
            Ok(Ok(bytes)) => Ok(HttpOutcome::Ok(bytes)),
            Ok(Err(failure)) if failure.is_permission_denied() => Ok(HttpOutcome::Inaccessible),
            Ok(Err(failure)) => Ok(HttpOutcome::Unavailable(failure.message())),
            Err(error) if cancel.cancelled() => Err(error),
            Err(error) => Ok(HttpOutcome::Unavailable(error.to_string())),
        }
    }
}

enum StatusAccess {
    Accessible,
    Inaccessible,
    Unavailable(String),
}

fn read_status(raw: &[u8]) -> std::result::Result<StatusAccess, String> {
    let value: Value = serde_json::from_slice(raw).map_err(|_| UNSUPPORTED_STATUS.to_string())?;
    let object = value.as_object().ok_or(UNSUPPORTED_STATUS)?;
    // An app may have storage access while the viewer cannot read its data.
    // Check explicit denials across all fields before rejecting malformed ones.
    let mut known = false;
    let mut malformed = false;
    for key in [
        "viewer_can_see_checkpoint_data",
        "accessible",
        "hasAccess",
        "has_access",
        "appHasAccess",
        "app_has_access",
    ] {
        if let Some(value) = object.get(key)
            && !value.is_null()
        {
            known = true;
            match value.as_bool() {
                Some(false) => return Ok(StatusAccess::Inaccessible),
                Some(true) => {}
                None => malformed = true,
            }
        }
    }
    if let Some(value) = object.get("status")
        && !value.is_null()
    {
        let Some(raw_status) = value.as_str() else {
            return Err(UNSUPPORTED_STATUS.into());
        };
        let status = raw_status.trim().to_ascii_lowercase();
        if matches!(
            status.as_str(),
            "inaccessible" | "forbidden" | "denied" | "no_access" | "permission_denied"
        ) {
            return Ok(StatusAccess::Inaccessible);
        }
        if malformed {
            return Err(UNSUPPORTED_STATUS.into());
        }
        if matches!(status.as_str(), "available" | "accessible" | "ok" | "ready") {
            return Ok(StatusAccess::Accessible);
        }
        let bounded: String = status.chars().take(MAX_STATUS_CHARS).collect();
        return Ok(StatusAccess::Unavailable(format!(
            "Entire checkpoint status is {bounded}"
        )));
    }
    if malformed {
        return Err(UNSUPPORTED_STATUS.into());
    }
    if known {
        Ok(StatusAccess::Accessible)
    } else {
        Err(UNSUPPORTED_STATUS.into())
    }
}

fn read_commit_page(
    raw: &[u8],
) -> std::result::Result<(Vec<CheckpointCommit>, Option<String>), String> {
    let value: Value = serde_json::from_slice(raw).map_err(|_| UNSUPPORTED_COMMITS.to_string())?;
    let object = value.as_object().ok_or(UNSUPPORTED_COMMITS)?;
    let rows = match object.get("commits") {
        Some(Value::Array(rows)) => rows.as_slice(),
        Some(Value::Null) => &[],
        _ => return Err(UNSUPPORTED_COMMITS.into()),
    };
    let mut commits = Vec::with_capacity(rows.len());
    for row in rows {
        let raw = match row {
            Value::String(text) => text.as_str(),
            Value::Object(_) => ["sha", "commit", "id"]
                .iter()
                .find_map(|key| row.get(*key).and_then(Value::as_str))
                .ok_or(UNSUPPORTED_COMMITS)?,
            _ => return Err(UNSUPPORTED_COMMITS.into()),
        };
        if !commit_id(raw) {
            return Err(UNSUPPORTED_COMMITS.into());
        }
        let subject = row
            .get("message")
            .and_then(Value::as_str)
            .and_then(|message| message.lines().next())
            .and_then(|line| bounded_field(line, 120));
        commits.push(CheckpointCommit {
            sha: raw.to_owned(),
            subject,
        });
    }
    let next = match object
        .get("nextPageToken")
        .or_else(|| object.get("next_page_token"))
    {
        Some(Value::String(token)) if !token.is_empty() => {
            if !cursor_valid(token) {
                return Err("Entire commit pagination returned an invalid cursor".into());
            }
            Some(token.clone())
        }
        Some(Value::String(_)) | Some(Value::Null) | None => None,
        _ => return Err(UNSUPPORTED_COMMITS.into()),
    };
    Ok((commits, next))
}

// None means the list itself reported a loss of access after the status read.
fn read_checkpoints(raw: &[u8]) -> std::result::Result<Option<(Vec<CheckpointRow>, bool)>, String> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|_| UNSUPPORTED_CHECKPOINTS.to_string())?;
    let object = value.as_object().ok_or(UNSUPPORTED_CHECKPOINTS)?;
    match object.get("app_has_access") {
        Some(Value::Bool(false)) => return Ok(None),
        Some(Value::Bool(true)) | None => {}
        _ => return Err(UNSUPPORTED_CHECKPOINTS.into()),
    }
    let rows = match object.get("checkpoints") {
        Some(Value::Array(rows)) => rows.as_slice(),
        Some(Value::Null) => &[],
        _ => return Err(UNSUPPORTED_CHECKPOINTS.into()),
    };
    let capped = rows.len() >= CHECKPOINT_LIMIT;
    let mut out = Vec::with_capacity(rows.len().min(CHECKPOINT_LIMIT));
    for row in rows.iter().take(CHECKPOINT_LIMIT) {
        let object = row.as_object().ok_or(UNSUPPORTED_CHECKPOINTS)?;
        let id = object
            .get("checkpointId")
            .or_else(|| object.get("id"))
            .and_then(Value::as_str)
            .and_then(checkpoint_id)
            .ok_or(UNSUPPORTED_CHECKPOINTS)?;
        let commit = ["commit", "commitSha", "commit_sha"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str))
            .filter(|sha| commit_id(sha))
            .ok_or(UNSUPPORTED_CHECKPOINTS)?
            .to_owned();
        let agent = match object.get("agent") {
            Some(Value::String(agent)) => bounded_field(agent, 48),
            Some(Value::Object(agent)) => ["name", "id"]
                .iter()
                .find_map(|key| agent.get(*key).and_then(Value::as_str))
                .and_then(|agent| bounded_field(agent, 48)),
            _ => object
                .get("agents")
                .and_then(Value::as_array)
                .and_then(|agents| {
                    let names = agents
                        .iter()
                        .filter_map(Value::as_str)
                        .filter_map(|a| bounded_field(a, 48))
                        .take(4)
                        .collect::<Vec<_>>();
                    bounded_field(&names.join(", "), 48)
                }),
        };
        let created_at = ["createdAt", "created_at"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str))
            .and_then(|at| bounded_field(at, 40));
        let session_count = ["sessionCount", "session_count"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_u64))
            .and_then(|n| u32::try_from(n).ok());
        let raw_files = ["filesTouched", "files_touched", "files"]
            .iter()
            .find_map(|key| match object.get(*key) {
                Some(Value::Array(files)) => Some(files.as_slice()),
                _ => None,
            })
            .unwrap_or(&[]);
        let mut files = Vec::new();
        let mut seen = BTreeSet::new();
        for file in raw_files {
            if files.len() >= MAX_CHECKPOINT_FILES {
                break;
            }
            let raw_path = match file {
                Value::String(path) => Some(path.as_str()),
                Value::Object(file) => ["path", "filePath"]
                    .iter()
                    .find_map(|key| file.get(*key).and_then(Value::as_str)),
                _ => None,
            };
            let Some(raw_path) = raw_path else { continue };
            let Some(path) = sanitize_path(raw_path) else {
                continue;
            };
            if seen.insert(path.clone()) {
                files.push(path);
            }
        }
        out.push(CheckpointRow {
            id,
            agent,
            created_at,
            commit,
            files,
            session_count,
        });
    }
    Ok(Some((out, capped)))
}

fn checkpoint_id(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.chars().count() > MAX_ID_CHARS {
        return None;
    }
    let id = crate::entire_context::display_text(raw);
    (!id.is_empty()).then_some(id)
}

fn bounded_field(raw: &str, limit: usize) -> Option<String> {
    let text = crate::entire_context::display_text(raw);
    if text.is_empty() {
        return None;
    }
    let mut out: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        out.push('…');
    }
    Some(out)
}

fn sanitize_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES {
        return None;
    }
    let path = RepoPath::new(raw.as_bytes().to_vec()).ok()?;
    Some(path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(rows: Value) -> CheckpointReport {
        let raw = serde_json::to_vec(&json!({"checkpoints": rows})).unwrap();
        let (rows, capped) = read_checkpoints(&raw).unwrap().unwrap();
        CheckpointReport {
            status: CheckpointStatus::Available {
                capped_at: capped.then_some(CHECKPOINT_LIMIT),
                commits_capped_at: None,
            },
            commits: vec![],
            rows,
        }
    }

    #[test]
    fn checkpoint_rows_keep_only_bounded_display_fields_and_ignore_transcripts() {
        let raw = serde_json::to_vec(&json!({"checkpoints": [{
            "id": "2026-12/session:1",
            "agent": "Claude Code",
            "createdAt": "2026-11-08T10:15:00Z",
            "commitSha": "b".repeat(40),
            "filesTouched": ["src/a.rs", "src/a.rs", "./bad", "/abs", "notes.md"],
            "sessionCount": 2,
            "prompt": "PRIVATE PROMPT",
            "summary": "PRIVATE SUMMARY",
            "transcript": "PRIVATE TRANSCRIPT"
        }]}))
        .unwrap();
        let (rows, capped) = read_checkpoints(&raw).unwrap().unwrap();
        assert!(!capped);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.id, "2026-12/session:1");
        assert_eq!(row.agent.as_deref(), Some("Claude Code"));
        assert_eq!(row.created_at.as_deref(), Some("2026-11-08T10:15:00Z"));
        assert_eq!(row.commit, "b".repeat(40));
        assert_eq!(row.session_count, Some(2));
        assert_eq!(row.files, ["src/a.rs", "notes.md"]);
        let text = format!("{:?}", rows);
        for private in ["PRIVATE PROMPT", "PRIVATE SUMMARY", "PRIVATE TRANSCRIPT"] {
            assert!(!text.contains(private), "{private}");
        }
    }

    #[test]
    fn both_checkpoint_id_shapes_and_camel_or_snake_wire_names_are_accepted() {
        let raw = serde_json::to_vec(&json!({"checkpoints": [
            {"id": "cp_current_01", "commit": "a".repeat(40), "files_touched": ["a.rs"], "session_count": 1},
            {"id": "old-style:2026/42", "commit": "c".repeat(40), "files": null}
        ]})).unwrap();
        let (rows, capped) = read_checkpoints(&raw).unwrap().unwrap();
        assert!(!capped);
        let ids: Vec<_> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["cp_current_01", "old-style:2026/42"]);
    }

    #[test]
    fn indexed_checkpoint_uses_the_live_id_and_agent_list() {
        let raw = serde_json::to_vec(&json!({"checkpoints": [{
            "checkpointId":"cp1", "commitSha":"a".repeat(40), "agents":["Claude Code","Codex"],
            "filesTouched":["settings.toml"], "sessionCount":2, "sessions":[{"prompt":"PRIVATE"}]
        }]}))
        .unwrap();
        let (rows, _) = read_checkpoints(&raw).unwrap().unwrap();
        assert_eq!(rows[0].id, "cp1");
        assert_eq!(rows[0].agent.as_deref(), Some("Claude Code, Codex"));
        assert_eq!(rows[0].files, ["settings.toml"]);
        assert_eq!(rows[0].session_count, Some(2));
        assert!(!format!("{rows:?}").contains("PRIVATE"));
    }

    #[test]
    fn a_list_at_the_limit_is_capped() {
        let rows: Vec<_> = (0..CHECKPOINT_LIMIT)
            .map(|i| json!({"id": format!("cp{i}"), "commit": "a".repeat(40)}))
            .collect();
        let report = report(Value::Array(rows));
        assert_eq!(
            report.status,
            CheckpointStatus::Available {
                capped_at: Some(CHECKPOINT_LIMIT),
                commits_capped_at: None,
            }
        );
        assert_eq!(report.status_line().as_deref(), Some("Result capped at 50"));
    }

    #[test]
    fn status_distinguishes_accessible_inaccessible_and_unavailable() {
        assert!(matches!(
            read_status(br#"{"accessible":true}"#),
            Ok(StatusAccess::Accessible)
        ));
        assert!(matches!(
            read_status(br#"{"hasAccess":false}"#),
            Ok(StatusAccess::Inaccessible)
        ));
        assert!(matches!(
            read_status(br#"{"status":"forbidden"}"#),
            Ok(StatusAccess::Inaccessible)
        ));
        assert!(
            read_status(br#"{"app_has_access":true,"viewer_can_see_checkpoint_data":"false"}"#)
                .is_err()
        );
        assert!(matches!(
            read_status(br#"{"viewer_can_see_checkpoint_data":"false","app_has_access":false}"#),
            Ok(StatusAccess::Inaccessible)
        ));
        assert!(matches!(
            read_status(br#"{"viewer_can_see_checkpoint_data":1,"hasAccess":false}"#),
            Ok(StatusAccess::Inaccessible)
        ));
        assert!(matches!(
            read_status(br#"{"viewer_can_see_checkpoint_data":"bad","status":"forbidden"}"#),
            Ok(StatusAccess::Inaccessible)
        ));
        assert!(
            read_status(br#"{"viewer_can_see_checkpoint_data":"bad","status":"available"}"#)
                .is_err()
        );
        assert!(read_status(br#"not json"#).is_err());
        assert!(read_status(br#"{}"#).is_err());
        let long = format!(r#"{{"status":"{}"}}"#, "x".repeat(500));
        let Ok(StatusAccess::Unavailable(reason)) = read_status(long.as_bytes()) else {
            panic!("long unknown status must be unavailable");
        };
        assert!(reason.chars().count() <= "Entire checkpoint status is ".len() + MAX_STATUS_CHARS);
        assert!(!reason.contains(&"x".repeat(MAX_STATUS_CHARS + 1)));
    }

    #[test]
    fn change_branch_accepts_known_keys_and_rejects_unbounded_or_control_input() {
        for key in [
            "branch",
            "headBranch",
            "head_branch",
            "sourceBranch",
            "source_branch",
        ] {
            assert_eq!(
                change_branch(&json!({key: "feature/work"})),
                Some("feature/work".into()),
                "{key}"
            );
        }
        assert_eq!(change_branch(&json!({})), None);
        assert_eq!(
            change_branch(&json!({"branch": null, "headBranch": "release"})),
            Some("release".into())
        );
        assert_eq!(change_branch(&json!({"branch": "bad\nname"})), None);
        assert_eq!(change_branch(&json!({"branch": ""})), None);
        assert_eq!(change_branch(&json!({"branch": "a".repeat(257)})), None);
        assert_eq!(
            change_branch(&json!({"branch": "a".repeat(256)})),
            Some("a".repeat(256))
        );
    }

    #[test]
    fn commit_pages_read_both_token_spellings_and_validate_shas() {
        let sha = "a".repeat(40);
        let raw = serde_json::to_vec(&json!({
            "commits": [{"sha": sha, "message":"Fix the build\n\nPrivate details"}, sha],
            "next_page_token": "next"
        }))
        .unwrap();
        let (page, next) = read_commit_page(&raw).unwrap();
        assert_eq!(page[0].sha, sha);
        assert_eq!(page[0].subject.as_deref(), Some("Fix the build"));
        assert_eq!(page[1].subject, None);
        assert_eq!(next.as_deref(), Some("next"));
        assert!(read_commit_page(br#"{"commits":[{"sha":"HEAD"}]}"#).is_err());
    }

    #[test]
    fn report_annotations_only_exist_for_available_reports_in_the_diff() {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\n";
        let snapshot = Snapshot::new(
            "t".into(),
            parse_patch(patch.as_bytes(), ParseLimits::default()).unwrap(),
            None,
            vec![],
        );
        let rows = vec![CheckpointRow {
            id: "cp".into(),
            agent: None,
            created_at: None,
            commit: "a".repeat(40),
            files: vec!["a.rs".into(), "outside.rs".into()],
            session_count: None,
        }];
        let available = CheckpointReport {
            status: CheckpointStatus::Available {
                capped_at: None,
                commits_capped_at: None,
            },
            commits: vec![],
            rows: rows.clone(),
        };
        let annotations = available.file_annotations(&snapshot);
        assert_eq!(annotations.len(), 1);
        assert_eq!(annotations[0].anchor.path(), "a.rs");
        assert_eq!(
            annotations[0].severity,
            diffz_core::annotation::Severity::Note
        );
        assert_eq!(annotations[0].source, "entire");
        for status in [
            CheckpointStatus::Inaccessible,
            CheckpointStatus::Unavailable("x".into()),
        ] {
            let failed = CheckpointReport {
                status,
                commits: vec![],
                rows: rows.clone(),
            };
            assert!(failed.file_annotations(&snapshot).is_empty());
        }
        let diff: HashSet<&str> = ["a.rs"].into_iter().collect();
        assert_eq!(available.files_outside_diff(&diff), ["outside.rs"]);
    }
}
