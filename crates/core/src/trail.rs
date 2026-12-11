//! An Entire Change's parent Trail, reviewer states and approval history, as the
//! overview shows them. Approvals are evidence only: an approval does not prove
//! that it counts toward a gate, so nothing here yields a merge decision.
use crate::{domain::RemoteTarget, review_details::short_timestamp};
use serde::{Deserialize, Serialize};

pub const MIRROR_APPROVAL_NOTE: &str = "Entire approvals do not count as GitHub reviews.";
pub const HISTORY_CAVEAT: &str =
    "Approval events as Entire returned them. Entire does not say whether this list is complete.";
/// What an approval event of an older head is marked with.
pub const EARLIER_COMMIT: &str = "on an earlier commit";
pub const EMPTY_HISTORY: &str = "Entire returned no approval events for this Change.";

/// The parent Trail of an Entire Change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrailIntent {
    pub number: u64,
    pub title: String,
    /// Free text from the Trail's intent document, kept as Entire returned it.
    pub intent: Option<String>,
}

/// A reviewer's state on the Change at the captured head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reviewer {
    pub login: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Entire's status as given. Values diffz does not know are shown capitalized,
    /// with underscores as spaces.
    pub status: String,
    /// Entire reports that this reviewer's approval was given on an older head.
    #[serde(default)]
    pub stale: bool,
}
impl Reviewer {
    pub fn state(&self) -> String {
        let base = match self.status.as_str() {
            "approved" if self.stale => return "Approved an older head (stale)".into(),
            "approved" => "Approved".into(),
            "changes_requested" => "Requested changes".into(),
            "pending" => "Pending".into(),
            other => capitalized(&other.replace('_', " ")),
        };
        if self.stale {
            format!("{base} · approval on an older head is stale")
        } else {
            base
        }
    }
    /// Only a current approval is shown as positive. Unknown states never are.
    pub fn approved(&self) -> bool {
        self.status == "approved" && !self.stale
    }
}

/// One approval event. Read on demand and kept in memory only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalEvent {
    pub id: String,
    pub author: String,
    pub event: String,
    pub body: Option<String>,
    /// `None` when Entire did not give a full commit ID.
    pub commit: Option<String>,
    pub created_at: String,
}
impl ApprovalEvent {
    pub fn action(&self) -> String {
        match self.event.as_str() {
            "approve" | "approved" => "approved".into(),
            "request_changes" | "changes_requested" => "requested changes".into(),
            other => other.replace('_', " "),
        }
    }
    /// The history is read only while the Change still has the displayed head,
    /// so an event on any other commit was made before that head.
    pub fn on_earlier_commit(&self, head: &str) -> bool {
        self.commit
            .as_deref()
            .is_some_and(|commit| !commit.eq_ignore_ascii_case(head))
    }
    /// Who did what, on which commit and when, without a note about the displayed head.
    pub fn describe(&self) -> String {
        let commit: String = self.commit.as_deref().map_or_else(
            || "commit unavailable".into(),
            |c| c.chars().take(10).collect(),
        );
        format!(
            "{} {} · {commit} · {}",
            self.author,
            self.action(),
            short_timestamp(&self.created_at)
        )
    }

    pub fn summary(&self, head: &str) -> String {
        let mut line = self.describe();
        if self.on_earlier_commit(head) {
            line.push_str(" · ");
            line.push_str(EARLIER_COMMIT);
        }
        line
    }
}

/// The note shown with reviewer states on a GitHub mirror, where an Entire
/// approval is not a GitHub pull request review.
pub fn approval_note(target: Option<&RemoteTarget>) -> Option<&'static str> {
    target?
        .entire
        .as_ref()
        .filter(|entire| entire.forge == "gh")
        .map(|_| MIRROR_APPROVAL_NOTE)
}

/// What the overview says when the approval history could not be read. The
/// diff, drafts and reviewer states stay as they are.
pub fn history_unavailable(reason: &str) -> String {
    format!("Approval history could not be read. {reason}")
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "b1205a52b53b2206cf168a62c0c08b4e37e4449f";

    fn reviewer(status: &str, stale: bool) -> Reviewer {
        Reviewer {
            login: "alice".into(),
            name: None,
            status: status.into(),
            stale,
        }
    }

    #[test]
    fn stale_or_unknown_reviewer_states_never_read_as_approved() {
        assert_eq!(reviewer("approved", false).state(), "Approved");
        assert!(reviewer("approved", false).approved());
        let stale = reviewer("approved", true);
        assert_eq!(stale.state(), "Approved an older head (stale)");
        assert!(!stale.approved());
        assert_eq!(
            reviewer("changes_requested", false).state(),
            "Requested changes"
        );
        let unknown = reviewer("future_state", false);
        assert_eq!(unknown.state(), "Future state");
        assert!(!unknown.approved());
        assert!(reviewer("pending", true).state().contains("stale"));
    }

    #[test]
    fn events_off_the_displayed_head_are_labelled() {
        let mut event = ApprovalEvent {
            id: "approval_1".into(),
            author: "alice".into(),
            event: "approve".into(),
            body: None,
            commit: Some(HEAD.into()),
            created_at: "2026-11-08T10:15:00Z".into(),
        };
        assert_eq!(
            event.summary(HEAD),
            "alice approved · b1205a52b5 · 2026-11-08 10:15"
        );
        event.commit = Some("0".repeat(40));
        assert!(event.on_earlier_commit(HEAD));
        assert!(event.summary(HEAD).ends_with(" · on an earlier commit"));
        assert_eq!(
            event.describe(),
            "alice approved · 0000000000 · 2026-11-08 10:15"
        );
        assert!(event.on_earlier_commit(HEAD));
        event.commit = None;
        assert!(!event.on_earlier_commit(HEAD));
        assert!(event.summary(HEAD).contains("commit unavailable"));
        event.event = "request_changes".into();
        assert!(event.summary(HEAD).starts_with("alice requested changes"));
    }
}
