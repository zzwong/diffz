//! Read-only provider discussion metadata. Opaque IDs stay separate from legacy
//! numeric comments; a finding's location is only an anchor once `placement`
//! verifies it against the displayed diff.
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod placement;
pub use placement::{
    Placement, ReviewVersion, SOURCE, Unplaced, annotation, place, place_rows, severity,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscussionSummary {
    pub id: String,
    pub trail_id: String,
    pub title: String,
    pub kind: String,
    pub resolved: bool,
    pub message_count: u64,
    pub created_at: String,
    pub updated_at: String,
    pub last_message_at: Option<String>,
    pub last_message_author: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub participants: Vec<DiscussionParticipant>,
    pub etag: Option<String>,
    pub created_by: Option<String>,
    pub created_by_identity: Value,
    pub resolved_by: Option<String>,
    pub resolved_by_identity: Value,
    pub resolved_at: Option<String>,
    pub review_comment_id: Option<String>,
    /// Original provider finding metadata, including any versioned location.
    /// Not a verified anchor in the displayed diff.
    pub review_comment: Value,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscussionParticipant {
    pub login: String,
    pub identity: Value,
    pub actor_account_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscussionReply {
    pub id: String,
    pub author: String,
    pub identity: Value,
    pub created_at: String,
    pub body: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscussionMessage {
    pub id: String,
    pub etag: Option<String>,
    pub author: String,
    pub identity: Value,
    pub created_at: String,
    pub body: String,
    #[serde(deserialize_with = "nullable")]
    pub replies: Vec<DiscussionReply>,
}
/// A bounded list for one pinned Change. Access filtering still applies even
/// when `has_more` is false; this is not proof of global completeness.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscussionList {
    pub items: Vec<DiscussionSummary>,
    pub has_more: bool,
    /// Event watermarks are not page cursors and do not guarantee a transaction.
    pub event_cursors: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscussionDetail {
    pub discussion: DiscussionSummary,
    #[serde(deserialize_with = "nullable")]
    pub messages: Vec<DiscussionMessage>,
    #[serde(alias = "eventCursor")]
    pub event_cursor: String,
}
/// One Entire finding from a Change's review comments list. Its location is in
/// the finding's original code version, not a verified anchor in the displayed diff.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub trail_id: String,
    pub review_id: String,
    pub code_version_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub severity: Option<String>,
    pub status: String,
    pub stale_outcome: String,
    #[serde(default)]
    pub actor_display_name: Option<String>,
    #[serde(default)]
    pub actor_identity: Value,
    /// Present when an agent run published the finding.
    #[serde(default)]
    pub source: Option<FindingSource>,
    pub location: FindingLocation,
    #[serde(default, deserialize_with = "nullable")]
    pub suggested_changes: Vec<SuggestedChange>,
    #[serde(default)]
    pub discussion_id: Option<String>,
    #[serde(default)]
    pub discussion_message_count: u64,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindingSource {
    pub agent: FindingAgent,
    pub run_id: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindingAgent {
    pub id: String,
    pub name: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindingLocation {
    pub granularity: String,
    #[serde(default)]
    pub file_path: Option<String>,
    #[serde(default)]
    pub start_line: Option<u64>,
    #[serde(default)]
    pub end_line: Option<u64>,
    #[serde(default)]
    pub code_version_id: Option<String>,
    /// The text of the located lines in the finding's code version.
    #[serde(default)]
    pub selected_text: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestedChange {
    pub change_type: String,
    #[serde(default)]
    pub patch: Option<String>,
    #[serde(default)]
    pub instruction: Option<String>,
}
/// A bounded list for one pinned Change, including stale and dismissed findings.
/// Access filtering still applies when `has_more` is false.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindingList {
    pub items: Vec<Finding>,
    pub has_more: bool,
    pub event_cursors: Vec<String>,
    /// The code version of each review the findings belong to, as far as it
    /// could be read.
    #[serde(default)]
    pub versions: Vec<ReviewVersion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationKind {
    Finding,
    Discussion,
    Unknown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorKind {
    Agent,
    /// Repository runners, plugins and service accounts.
    Automation,
    Person,
    Unknown,
}
/// Rows sort by group: findings on files by path, then Change-level findings,
/// then discussions.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConversationGroup {
    File(String),
    Change,
    Discussions,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthorFilter {
    #[default]
    All,
    /// Agents and other automation.
    Agents,
    People,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FindingFilter {
    /// Open findings that Entire does not mark stale.
    #[default]
    OpenCurrent,
    All,
}
/// A Trail and its repository Change have separate discussion endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscussionScope {
    Change,
    Trail,
}

/// One finding or discussion as the Comments tab lists it. A finding and its
/// reply thread form one row.
#[derive(Debug, Clone)]
pub struct ConversationRow {
    pub kind: ConversationKind,
    pub group: ConversationGroup,
    pub title: String,
    pub author: String,
    pub author_kind: AuthorKind,
    /// Messages in the reply thread, as Entire counts them.
    pub message_count: u64,
    pub last_activity: String,
    pub finding: Option<Finding>,
    /// The thread that selecting the row loads.
    pub discussion_id: Option<String>,
    /// Resolution can change without a new message or a change to the finding.
    pub discussion_owner: String,
    pub discussion_updated_at: Option<String>,
    /// Resolution of the discussion itself, never the finding's workflow status.
    pub resolved: bool,
    /// Set by `place_rows` for findings.
    pub placement: Option<Placement>,
}
impl ConversationRow {
    pub fn shown(&self, authors: AuthorFilter, findings: FindingFilter) -> bool {
        let author = match authors {
            AuthorFilter::All => true,
            AuthorFilter::Agents => {
                matches!(self.author_kind, AuthorKind::Agent | AuthorKind::Automation)
            }
            AuthorFilter::People => self.author_kind == AuthorKind::Person,
        };
        let status = match (findings, &self.finding) {
            (FindingFilter::OpenCurrent, Some(f)) => {
                f.status == "open" && f.stale_outcome != "stale"
            }
            _ => true,
        };
        author && status
    }
}

impl DiscussionSummary {
    /// A missing reverse link does not contradict the finding's explicit ID.
    pub fn agrees_with(&self, finding: &Finding) -> bool {
        self.trail_id == finding.trail_id
            && self
                .review_comment_id
                .as_ref()
                .is_none_or(|id| *id == finding.id)
    }
}

/// Joins findings with their reply threads, so each appears once, and orders
/// the rows by group and most recent activity.
pub fn conversation(findings: &FindingList, discussions: &DiscussionList) -> Vec<ConversationRow> {
    let mut claims = std::collections::HashMap::new();
    for id in findings
        .items
        .iter()
        .filter_map(|f| f.discussion_id.as_deref())
    {
        *claims.entry(id).or_insert(0) += 1;
    }
    let mut joined = std::collections::HashSet::new();
    let mut rows = Vec::with_capacity(findings.items.len() + discussions.items.len());
    for f in &findings.items {
        // An explicit ID can still load messages outside the bounded list.
        // Never substitute another discussion or hide a disputed summary.
        let (discussion_id, thread) = if let Some(id) = &f.discussion_id {
            let summary = discussions.items.iter().find(|d| d.id == *id);
            if summary.is_some_and(|d| claims[id.as_str()] != 1 || !d.agrees_with(f)) {
                (None, None)
            } else {
                (Some(id.clone()), summary)
            }
        } else {
            let mut candidates = discussions.items.iter().filter(|d| {
                d.review_comment_id.as_ref() == Some(&f.id) && d.trail_id == f.trail_id
            });
            let thread = candidates
                .next()
                .filter(|d| candidates.next().is_none() && !claims.contains_key(d.id.as_str()));
            (thread.map(|d| d.id.clone()), thread)
        };
        if let Some(d) = thread {
            joined.insert(d.id.as_str());
        }
        let title = f
            .title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| f.body.as_deref().and_then(first_line))
            .unwrap_or("Untitled finding");
        let (author, author_kind) = match &f.source {
            Some(s) if !s.agent.name.trim().is_empty() => (s.agent.name.clone(), AuthorKind::Agent),
            Some(_) => (
                identity_name(&f.actor_identity, f.actor_display_name.as_deref()),
                AuthorKind::Agent,
            ),
            None => (
                identity_name(&f.actor_identity, f.actor_display_name.as_deref()),
                author_kind(&f.actor_identity),
            ),
        };
        rows.push(ConversationRow {
            kind: ConversationKind::Finding,
            group: match f.location.file_path.as_deref().filter(|p| !p.is_empty()) {
                Some(path) => ConversationGroup::File(path.into()),
                None => ConversationGroup::Change,
            },
            title: title.trim().into(),
            author,
            author_kind,
            message_count: thread.map_or(f.discussion_message_count, |d| d.message_count),
            last_activity: thread
                .and_then(|d| d.last_message_at.clone())
                .filter(|at| *at > f.updated_at)
                .unwrap_or_else(|| f.updated_at.clone()),
            discussion_id,
            discussion_owner: f.trail_id.clone(),
            discussion_updated_at: thread.map(|d| d.updated_at.clone()),
            resolved: thread.is_some_and(|d| d.resolved),
            finding: Some(f.clone()),
            placement: None,
        });
    }
    for d in discussions
        .items
        .iter()
        .filter(|d| !joined.contains(d.id.as_str()))
    {
        // Trail summaries can put an opaque account ID in created_by.
        let login = d
            .created_by
            .as_deref()
            .filter(|name| Some(*name) != d.created_by_identity["account_id"].as_str());
        let author = identity_name(&d.created_by_identity, login);
        rows.push(ConversationRow {
            // A finding thread whose finding is not in the list keeps the finding kind.
            kind: match d.kind.as_str() {
                "general" | "discussion" => ConversationKind::Discussion,
                "review_comment" | "code_review" => ConversationKind::Finding,
                _ => ConversationKind::Unknown,
            },
            group: ConversationGroup::Discussions,
            title: if d.title.trim().is_empty() {
                "Untitled discussion".into()
            } else {
                d.title.trim().into()
            },
            author,
            author_kind: author_kind(&d.created_by_identity),
            message_count: d.message_count,
            last_activity: d
                .last_message_at
                .clone()
                .unwrap_or_else(|| d.updated_at.clone()),
            finding: None,
            discussion_id: Some(d.id.clone()),
            discussion_owner: d.trail_id.clone(),
            discussion_updated_at: Some(d.updated_at.clone()),
            resolved: d.resolved,
            placement: None,
        });
    }
    rows.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then_with(|| b.last_activity.cmp(&a.last_activity))
    });
    rows
}
fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|l| !l.is_empty())
}
fn identity_name(identity: &Value, display: Option<&str>) -> String {
    // An agent identity may have neither a display name nor a username.
    display
        .into_iter()
        .chain(
            [
                &identity["display_name"],
                &identity["username"],
                &identity["agent"]["name"],
            ]
            .into_iter()
            .filter_map(Value::as_str),
        )
        .find(|name| !name.trim().is_empty())
        .unwrap_or("unknown")
        .trim()
        .into()
}
fn author_kind(identity: &Value) -> AuthorKind {
    match identity["kind"].as_str() {
        Some("agent") => AuthorKind::Agent,
        Some("automation" | "service_account") => AuthorKind::Automation,
        Some("account" | "forgeUser" | "gitAuthor") => AuthorKind::Person,
        _ => AuthorKind::Unknown,
    }
}
fn nullable<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn finding(
        id: &str,
        status: &str,
        stale: &str,
        identity: Value,
        source: Option<&str>,
    ) -> Finding {
        serde_json::from_value(json!({
            "id": id, "trail_id": "change", "review_id": "review", "code_version_id": "version",
            "title": null, "body": "\n  First line\nSecond", "severity": "high", "status": status,
            "stale_outcome": stale, "actor_display_name": null, "actor_identity": identity,
            "source": source.map(|name| json!({"agent": {"id": "agent", "name": name}, "run_id": "run"})),
            "location": {"granularity": "line", "file_path": "src/a.rs", "start_line": 3, "end_line": 3},
            "created_at": "2026-11-08T00:00:00Z", "updated_at": "2026-11-08T00:00:00Z"
        }))
        .unwrap()
    }
    fn discussion(id: &str, kind: &str, finding: Option<&str>) -> DiscussionSummary {
        serde_json::from_value(json!({
            "id": id, "trail_id": "change", "title": "Thread", "kind": kind, "resolved": false,
            "message_count": 3, "created_at": "2026-11-08T00:00:00Z",
            "updated_at": "2026-11-09T00:00:00Z", "last_message_at": "2026-11-10T00:00:00Z",
            "last_message_author": null, "participants": null, "etag": null, "created_by": null,
            "created_by_identity": {"kind": "account", "display_name": "Bea"}, "resolved_by": null,
            "resolved_by_identity": null, "resolved_at": null, "review_comment_id": finding,
            "review_comment": null
        }))
        .unwrap()
    }
    fn lists(findings: Vec<Finding>, discussions: Vec<DiscussionSummary>) -> Vec<ConversationRow> {
        conversation(
            &FindingList {
                items: findings,
                has_more: false,
                event_cursors: vec![],
                versions: vec![],
            },
            &DiscussionList {
                items: discussions,
                has_more: false,
                event_cursors: vec![],
            },
        )
    }

    #[test]
    fn a_finding_and_its_thread_form_one_row_under_the_finding() {
        let mut linked = finding(
            "f1",
            "open",
            "current",
            json!({"kind": "account"}),
            Some("Reviewer"),
        );
        linked.discussion_id = Some("d1".into());
        let rows = lists(
            vec![
                linked,
                finding("f2", "open", "current", json!({"kind": "account"}), None),
            ],
            vec![
                discussion("d1", "review_comment", None),
                discussion("d2", "review_comment", Some("f2")),
                discussion("d3", "general", None),
            ],
        );
        assert_eq!(rows.len(), 3);
        let threads: Vec<_> = rows.iter().map(|r| r.discussion_id.as_deref()).collect();
        assert!(
            threads.contains(&Some("d1"))
                && threads.contains(&Some("d2"))
                && threads.contains(&Some("d3"))
        );
        let joined = rows
            .iter()
            .find(|r| r.discussion_id.as_deref() == Some("d1"))
            .unwrap();
        assert_eq!(joined.kind, ConversationKind::Finding);
        assert_eq!(joined.message_count, 3);
        assert_eq!(joined.last_activity, "2026-11-10T00:00:00Z");
        assert_eq!(rows[2].kind, ConversationKind::Discussion);
        assert_eq!(rows[2].group, ConversationGroup::Discussions);
    }

    #[test]
    fn explicit_links_win_in_either_order_and_ambiguous_threads_stay_readable() {
        let mut f = finding("f", "open", "current", Value::Null, None);
        let mut one = discussion("one", "review_comment", Some("f"));
        one.resolved = true;
        let three = discussion("three", "review_comment", Some("f"));
        for summaries in [
            vec![one.clone(), three.clone()],
            vec![three.clone(), one.clone()],
        ] {
            f.discussion_id = Some("three".into());
            let rows = lists(vec![f.clone()], summaries.clone());
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].discussion_id.as_deref(), Some("three"));
            assert!(!rows[0].resolved);
            assert_eq!(rows[1].discussion_id.as_deref(), Some("one"));
            assert!(rows[1].resolved);
            f.discussion_id = None;
            let rows = lists(vec![f.clone()], summaries);
            assert_eq!(rows.len(), 3);
            assert!(!rows[0].resolved && rows[0].discussion_id.is_none());
            for id in ["one", "three"] {
                assert!(
                    rows[1..]
                        .iter()
                        .any(|r| r.discussion_id.as_deref() == Some(id))
                );
            }
        }
        f.discussion_id = Some("three".into());
        let rows = lists(vec![f.clone()], vec![one.clone()]);
        assert_eq!(rows[0].discussion_id.as_deref(), Some("three"));
        assert!(!rows[0].resolved);
        assert_eq!(rows[1].discussion_id.as_deref(), Some("one"));
        one.review_comment_id = Some("other".into());
        f.discussion_id = Some("one".into());
        let rows = lists(vec![f.clone()], vec![one.clone()]);
        assert!(!rows[0].resolved && rows[0].discussion_id.is_none());
        assert_eq!(rows[1].discussion_id.as_deref(), Some("one"));
        one.review_comment_id = None;
        let mut other = f.clone();
        other.id = "other".into();
        let rows = lists(vec![f.clone(), other.clone()], vec![]);
        assert!(
            rows.iter()
                .all(|r| !r.resolved && r.discussion_id.as_deref() == Some("one"))
        );
        let rows = lists(vec![f, other], vec![one]);
        assert_eq!(rows.len(), 3);
        assert!(
            rows[..2]
                .iter()
                .all(|r| !r.resolved && r.discussion_id.is_none())
        );
        assert_eq!(rows[2].discussion_id.as_deref(), Some("one"));
    }

    #[test]
    fn only_a_discussion_summary_can_resolve_a_thread() {
        let mut f = finding("f", "resolved", "current", Value::Null, None);
        f.discussion_id = Some("d".into());
        assert!(!lists(vec![f.clone()], vec![])[0].resolved);
        let mut d = discussion("d", "review_comment", Some("f"));
        assert!(!lists(vec![f.clone()], vec![d.clone()])[0].resolved);
        f.status = "open".into();
        d.resolved = true;
        let joined = lists(vec![f], vec![d]);
        assert!(joined[0].resolved);
        assert!(joined[0].shown(AuthorFilter::All, FindingFilter::OpenCurrent));
    }

    #[test]
    fn authors_come_from_the_agent_source_then_the_account_and_otherwise_stay_unknown() {
        let rows = lists(
            vec![
                finding(
                    "agent",
                    "open",
                    "current",
                    json!({"kind": "account", "display_name": "Publisher"}),
                    Some("Security reviewer"),
                ),
                finding(
                    "person",
                    "open",
                    "current",
                    json!({"kind": "account", "display_name": "Alice"}),
                    None,
                ),
                finding(
                    "runner",
                    "open",
                    "current",
                    json!({"kind": "automation", "username": "ci"}),
                    None,
                ),
                finding("unknown", "open", "current", json!({"kind": "robot"}), None),
                finding(
                    "unsourced",
                    "open",
                    "current",
                    json!({"kind": "agent", "display_name": null, "agent": {"id": "a", "name": "Linter"}}),
                    None,
                ),
            ],
            vec![discussion("d", "poll", None), {
                let mut d = discussion("by-agent", "general", None);
                d.created_by_identity = json!({"kind": "agent", "display_name": null,
                    "agent": {"id": "a", "name": "Security reviewer"}, "run_id": "run"});
                d
            }],
        );
        let by = |id: &str| {
            rows.iter()
                .find(|r| r.finding.as_ref().is_some_and(|f| f.id == id))
                .unwrap()
        };
        assert_eq!(
            (by("agent").author.as_str(), by("agent").author_kind),
            ("Security reviewer", AuthorKind::Agent)
        );
        assert_eq!(
            (by("person").author.as_str(), by("person").author_kind),
            ("Alice", AuthorKind::Person)
        );
        assert_eq!(
            (by("runner").author.as_str(), by("runner").author_kind),
            ("ci", AuthorKind::Automation)
        );
        assert_eq!(
            (by("unknown").author.as_str(), by("unknown").author_kind),
            ("unknown", AuthorKind::Unknown)
        );
        assert_eq!(
            (by("unsourced").author.as_str(), by("unsourced").author_kind),
            ("Linter", AuthorKind::Agent)
        );
        let by_agent = rows
            .iter()
            .find(|r| r.discussion_id.as_deref() == Some("by-agent"))
            .unwrap();
        assert_eq!(
            (by_agent.author.as_str(), by_agent.author_kind),
            ("Security reviewer", AuthorKind::Agent)
        );
        assert_eq!(by("person").title, "First line");
        let other = rows.iter().find(|r| r.finding.is_none()).unwrap();
        assert_eq!(
            (other.kind, other.author.as_str()),
            (ConversationKind::Unknown, "Bea")
        );
    }

    #[test]
    fn the_default_filter_shows_open_current_findings_and_authors_filter_apart() {
        let rows = lists(
            vec![
                finding("open", "open", "current", json!({"kind": "account"}), None),
                finding("stale", "open", "stale", json!({"kind": "account"}), None),
                finding(
                    "dismissed",
                    "dismissed",
                    "current",
                    json!({"kind": "account"}),
                    None,
                ),
                finding("agent", "open", "current", json!({}), Some("Reviewer")),
            ],
            vec![discussion("d", "general", None)],
        );
        let shown = |authors, findings| -> Vec<String> {
            rows.iter()
                .filter(|r| r.shown(authors, findings))
                .map(|r| {
                    r.finding
                        .as_ref()
                        .map_or("discussion".into(), |f| f.id.clone())
                })
                .collect()
        };
        let mut open = shown(AuthorFilter::default(), FindingFilter::default());
        open.sort();
        assert_eq!(open, ["agent", "discussion", "open"]);
        assert_eq!(shown(AuthorFilter::Agents, FindingFilter::All), ["agent"]);
        let mut people = shown(AuthorFilter::People, FindingFilter::All);
        people.sort();
        assert_eq!(people, ["discussion", "dismissed", "open", "stale"]);
    }
}
