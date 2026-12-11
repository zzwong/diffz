//! Bounded session metadata for the captured immutable commit range.
//!
//! Wire contracts: RepoSessionsOutputBody and SessionListItem in Entire's
//! regional OpenAPI (2026-11-05). The reader requests base/head and limit=10;
//! this module never requests transcripts or retains the response object.

use diffz_core::review_details::{AgentSession, AgentSessions, SessionCoverage};
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_ROWS: usize = 10;

/// An optional metadata read that failed must not fail the code review. Transport
/// errors and credentials are never kept.
pub(crate) fn unavailable() -> AgentSessions {
    AgentSessions {
        coverage: SessionCoverage::Unavailable,
        rows: vec![],
        url: None,
    }
}

/// Keep only a few identifying fields. In particular, do not retain `prompt`,
/// `displayName` (which may fall back to the prompt), or arbitrary session data.
pub(crate) fn read(response: &Value, repository: &str, placement: &str) -> AgentSessions {
    let Some(envelope) = Envelope::read(response, repository, placement) else {
        return unavailable();
    };
    if !envelope.access {
        return unavailable();
    }

    let mut unreadable = false;
    let mut identities = BTreeSet::new();
    let mut rows = Vec::with_capacity(MAX_ROWS);
    for value in envelope.sessions.iter().take(MAX_ROWS) {
        let Some((id, row)) = session_row(value) else {
            unreadable = true;
            continue;
        };
        if !identities.insert(id) {
            unreadable = true;
            continue;
        }
        rows.push(row);
    }
    let more = envelope.more || envelope.sessions.len() > MAX_ROWS;
    // A further page with nothing usable on this one says more about the history
    // than about how many rows are shown.
    let coverage = if !envelope.complete || unreadable || (more && rows.is_empty()) {
        SessionCoverage::Incomplete
    } else if more {
        SessionCoverage::More
    } else {
        SessionCoverage::Complete
    };
    AgentSessions {
        coverage,
        rows,
        url: None,
    }
}

/// Entire's page for the Change, from the Change detail's `url`. Only a plain https
/// link on the host the review was opened from, or one of its subdomains, is kept;
/// anything else falls back to the canonical Change address.
pub(crate) fn change_url(raw: &str, host: &str) -> Option<String> {
    let url = crate::entire_context::safe_details_url(raw)?;
    let parsed = url::Url::parse(&url).ok()?;
    let found = parsed.host_str()?.to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    (parsed.port().is_none()
        && (found == host
            || found
                .strip_suffix(&host)
                .is_some_and(|sub| sub.ends_with('.'))))
    .then_some(url)
}

struct Envelope<'a> {
    sessions: &'a [Value],
    access: bool,
    complete: bool,
    more: bool,
}
impl<'a> Envelope<'a> {
    fn read(value: &'a Value, repository: &str, placement: &str) -> Option<Self> {
        let sessions = match value.get("sessions")? {
            Value::Array(rows) => rows.as_slice(),
            Value::Null => &[],
            _ => return None,
        };
        let more = match value.get("next_cursor")? {
            Value::String(cursor) => !cursor.is_empty(),
            Value::Null => false,
            _ => return None,
        };
        let access = value.get("app_has_access")?.as_bool()?;
        let branch = value.get("session_branch_exists")?.as_bool()?;
        let complete = value.get("history_complete")?.as_bool()?;
        let status = value.get("history_status")?.as_str()?;
        let repo = value.get("repo_full_name")?.as_str()?;
        // Cell responses identify either the bare owner/repository pair or,
        // before its display metadata resolves, the canonical placement ULID.
        // Match before rendering any rows or claiming that a range is empty.
        if repo.is_empty() || (!repo.eq_ignore_ascii_case(repository) && repo != placement) {
            return None;
        }
        let source = value.get("source")?.as_str()?;
        Some(Self {
            sessions,
            access,
            // Unknown history states and missing storage must never become an
            // exhaustive empty result, even if another flag claims completeness.
            complete: complete && status == "complete" && branch && !source.is_empty(),
            more,
        })
    }
}

fn session_row(value: &Value) -> Option<(&str, AgentSession)> {
    let raw_id = value.get("sessionId")?.as_str()?;
    let id = display_text(raw_id, 80);
    if id.is_empty() {
        return None;
    }
    let agent = nullable_text(value.get("agent")?)?;
    let model = nullable_text(value.get("model")?)?;
    let started = value.get("startedAt")?.as_str()?;
    let active = value.get("lastActivityAt")?.as_str()?;
    let field = |raw: &str, limit| Some(display_text(raw, limit)).filter(|s| !s.is_empty());
    let row = AgentSession {
        id,
        agent: agent.and_then(|a| field(a, 48)),
        model: model.and_then(|m| field(m, 64)),
        started_at: field(started, 40),
        last_activity_at: field(active, 40),
    };
    Some((raw_id, row))
}

fn nullable_text(value: &Value) -> Option<Option<&str>> {
    match value {
        Value::Null => Some(None),
        Value::String(s) => Some(Some(s)),
        _ => None,
    }
}

/// Plain, single-line text with bounded scanning and output. Directional
/// controls and invisible formatting cannot disguise the surrounding labels.
fn display_text(raw: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut length = 0;
    let mut pending_space = false;
    let mut truncated = false;
    for (index, ch) in raw.chars().enumerate() {
        if index >= limit * 4 {
            truncated = true;
            break;
        }
        if matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        {
            continue;
        }
        if ch.is_control() || ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        let needed = 1 + usize::from(pending_space);
        if length + needed > limit {
            truncated = true;
            break;
        }
        if pending_space {
            out.push(' ');
        }
        out.push(ch);
        length += needed;
        pending_space = false;
    }
    if truncated && !out.is_empty() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session(id: &str) -> Value {
        json!({
            "sessionId": id,
            "agent": "Claude Code",
            "model": "example-model",
            "startedAt": "2026-11-05T10:00:00Z",
            "lastActivityAt": "2026-11-05T11:00:00Z",
            "displayName": "SENSITIVE_PROMPT_FALLBACK",
            "prompt": "SENSITIVE_RAW_PROMPT",
            "customName": "SENSITIVE_CUSTOM_NAME",
            "unrecognized": {"transcript": "SENSITIVE_TRANSCRIPT"}
        })
    }

    fn response(sessions: Value) -> Value {
        json!({
            "sessions": sessions,
            "next_cursor": null,
            "repo_full_name": "acme/widget",
            "app_has_access": true,
            "session_branch_exists": true,
            "history_status": "complete",
            "history_complete": true,
            "source": "db"
        })
    }

    const REPOSITORY: &str = "acme/widget";
    const PLACEMENT: &str = "01JBBBBBBBBBBBBBBBBBBBBBBB";
    const EMPTY: &str = "Entire reports no indexed sessions for this range. This does not rule out unrecorded work.";

    fn mapped(value: Value) -> AgentSessions {
        read(&value, REPOSITORY, PLACEMENT)
    }

    fn ids(got: &AgentSessions) -> Vec<&str> {
        got.rows.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn keeps_only_selected_metadata_without_prompts_or_transcripts() {
        let got = mapped(response(json!([
            session("session-1"),
            session("session-2"),
            session("session-3")
        ])));
        assert_eq!(got.coverage, SessionCoverage::Complete);
        assert_eq!(got.coverage_line(), "All indexed sessions for this range");
        assert_eq!(ids(&got), ["session-1", "session-2", "session-3"]);
        assert_eq!(
            got.rows[0],
            AgentSession {
                id: "session-1".into(),
                agent: Some("Claude Code".into()),
                model: Some("example-model".into()),
                started_at: Some("2026-11-05T10:00:00Z".into()),
                last_activity_at: Some("2026-11-05T11:00:00Z".into()),
            }
        );
        let persisted = serde_json::to_string(&got).unwrap();
        assert!(!persisted.contains("SENSITIVE"));
    }

    #[test]
    fn repository_identity_accepts_canonical_name_or_exact_placement() {
        for repository in [REPOSITORY, "ACME/Widget", PLACEMENT] {
            let mut page = response(json!([session("session-1")]));
            page["repo_full_name"] = json!(repository);
            let got = mapped(page);
            assert_eq!(ids(&got), ["session-1"], "{repository}");
            assert_eq!(got.coverage, SessionCoverage::Complete, "{repository}");
        }
    }

    #[test]
    fn contradictory_repository_identity_is_unavailable_before_rows_or_empty_claims() {
        for repository in [
            "other/widget",
            "acme/other",
            "",
            "acme/widget/extra",
            "et/acme/widget",
            " acme/widget",
            "acme/widget ",
            "01JFFFFFFFFFFFFFFFFFFFFFFF",
            "01jbbbbbbbbbbbbbbbbbbbbbbb",
        ] {
            for sessions in [json!([session("must-not-show")]), json!([])] {
                let mut page = response(sessions);
                page["repo_full_name"] = json!(repository);
                let got = mapped(page);
                assert_eq!(got, unavailable(), "{repository}");
                assert!(
                    !serde_json::to_string(&got)
                        .unwrap()
                        .contains("must-not-show")
                );
            }
        }
    }

    #[test]
    fn null_and_empty_lists_describe_indexed_data_without_claiming_no_agent_work() {
        for sessions in [Value::Null, json!([])] {
            let got = mapped(response(sessions));
            assert_eq!(got.coverage, SessionCoverage::Complete);
            assert!(got.rows.is_empty());
            assert_eq!(got.coverage_line(), EMPTY);
        }
    }

    #[test]
    fn each_coverage_signal_maps_to_its_line_and_never_to_the_empty_one() {
        let mut denied = response(json!([session("must-not-show")]));
        denied["app_has_access"] = json!(false);
        let mut mismatch = response(json!([session("must-not-show")]));
        mismatch["repo_full_name"] = json!("other/widget");
        let mut malformed = response(json!([session("session-1"), {"sessionId": 7}]));
        malformed["sessions"][1]["prompt"] = json!("SENSITIVE");
        let cases = [
            (
                "next_cursor",
                json!("another-page"),
                "More sessions exist; showing 1",
            ),
            (
                "history_complete",
                json!(false),
                "Session history is incomplete",
            ),
            (
                "history_status",
                json!("indexing"),
                "Session history is incomplete",
            ),
            (
                "session_branch_exists",
                json!(false),
                "Session history is incomplete",
            ),
        ];
        for (field, value, line) in cases {
            let mut page = response(json!([session("session-1")]));
            page[field] = value.clone();
            assert_eq!(mapped(page).coverage_line(), line, "{field}");

            let mut empty = response(json!([]));
            empty[field] = value;
            let got = mapped(empty);
            assert_eq!(got.coverage, SessionCoverage::Incomplete, "{field}");
            assert_ne!(got.coverage_line(), EMPTY, "{field}");
        }
        for (name, page, line) in [
            ("denied", denied, "Session metadata is unavailable"),
            ("mismatch", mismatch, "Session metadata is unavailable"),
            ("malformed", malformed, "Session history is incomplete"),
        ] {
            let got = mapped(page);
            assert_eq!(got.coverage_line(), line, "{name}");
            assert!(
                !serde_json::to_string(&got)
                    .unwrap()
                    .contains("must-not-show")
            );
            assert!(!serde_json::to_string(&got).unwrap().contains("SENSITIVE"));
        }
    }

    #[test]
    fn inaccessible_or_malformed_envelopes_are_unavailable() {
        for field in [
            "sessions",
            "next_cursor",
            "repo_full_name",
            "app_has_access",
            "session_branch_exists",
            "history_status",
            "history_complete",
            "source",
        ] {
            let mut missing = response(json!([]));
            missing.as_object_mut().unwrap().remove(field);
            assert_eq!(mapped(missing), unavailable(), "{field}");
        }
        let mut wrong_type = response(json!([]));
        wrong_type["next_cursor"] = json!(23);
        assert_eq!(mapped(wrong_type), unavailable());
    }

    #[test]
    fn caps_rows_and_marks_omitted_duplicate_or_malformed_entries() {
        let sessions: Vec<_> = (0..11).map(|i| session(&format!("session-{i}"))).collect();
        let got = mapped(response(json!(sessions)));
        assert_eq!(got.rows.len(), MAX_ROWS);
        assert!(!ids(&got).contains(&"session-10"));
        assert_eq!(got.coverage, SessionCoverage::More);
        assert_eq!(got.coverage_line(), "More sessions exist; showing 10");

        let got = mapped(response(
            json!([session("same"), session("same"), {"prompt": "SENSITIVE"}]),
        ));
        assert_eq!(ids(&got), ["same"]);
        assert_eq!(got.coverage, SessionCoverage::Incomplete);
    }

    #[test]
    fn change_links_stay_on_the_reviewed_host() {
        for url in [
            "https://entire.com/et/acme/-/trails/42/changes/widget/7",
            "https://app.entire.com/changes/7",
            "https://ENTIRE.com/x",
        ] {
            assert!(change_url(url, "entire.com").is_some(), "{url}");
        }
        for url in [
            "http://entire.com/x",
            "https://notentire.com/x",
            "https://entire.com.evil.example/x",
            "https://entire.com:8443/x",
            "https://user@entire.com/x",
            "https://entire.com/x y",
            "javascript:alert(1)",
            "",
        ] {
            assert_eq!(change_url(url, "entire.com"), None, "{url}");
        }
    }

    #[test]
    fn nullable_agent_metadata_is_preserved_as_unknown_and_text_is_bounded() {
        let mut row = session("session-1");
        row["agent"] = Value::Null;
        row["model"] = Value::Null;
        row["lastActivityAt"] = json!("");
        let got = mapped(response(json!([row])));
        assert_eq!(got.rows[0].agent, None);
        assert_eq!(got.rows[0].model, None);
        assert_eq!(got.rows[0].last_activity_at, None);
        assert_eq!(
            got.rows[0].started_at.as_deref(),
            Some("2026-11-05T10:00:00Z")
        );

        let mut row = session("id\n\u{202e}visible");
        row["agent"] = json!("A\r\n\tB\u{001b}\u{2066}C");
        row["model"] = json!("界".repeat(1_000));
        let got = mapped(response(json!([row])));
        let row = &got.rows[0];
        assert_eq!(row.id, "id visible");
        assert_eq!(row.agent.as_deref(), Some("A B C"));
        let model = row.model.as_deref().unwrap();
        assert!(model.ends_with('…'));
        assert!(model.chars().count() <= 65);
        for text in [&row.id, row.agent.as_ref().unwrap(), &model.to_owned()] {
            assert!(!text.chars().any(char::is_control));
            assert!(!text.contains(['\u{202e}', '\u{2066}']));
        }
    }
}
