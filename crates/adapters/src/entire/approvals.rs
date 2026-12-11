//! A Change's approval history, read only when the user asks for it. The route
//! declares no pagination, so the list is shown as returned and never described
//! as complete. Approvals are not turned into a merge decision.
use super::*;
use diffz_core::trail::ApprovalEvent;

const MAX_APPROVALS: usize = 1000;

#[derive(Deserialize)]
struct Wire {
    id: String,
    author: String,
    event: String,
    body: Option<String>,
    commit_sha: String,
    created_at: String,
}

impl EntireReader {
    /// Read `GET /changes/{number}/approvals` at the Change's processing
    /// placement, checking the displayed Change before and after.
    pub fn approvals(
        &self,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<Vec<ApprovalEvent>> {
        let scope = self.change_scope(target, cancel.clone())?;
        let raw = self.request_limited(
            &scope.login,
            Some(&scope.origin),
            &format!("{}/approvals", scope.endpoint),
            cancel.clone(),
            discussions::MAX_CONTEXT_BYTES,
        )?;
        let events = approval_events(&raw)?;
        self.finish_change_read(&scope, target, cancel)?;
        Ok(events)
    }
}

fn approval_events(raw: &[u8]) -> Result<Vec<ApprovalEvent>> {
    const SHAPE: &str = "Entire approval history has an unsupported shape";
    let value: Value = serde_json::from_slice(raw).map_err(|_| SHAPE)?;
    let rows = match value.get("approvals") {
        Some(Value::Array(rows)) => rows.as_slice(),
        Some(Value::Null) => &[],
        _ => return Err(SHAPE.into()),
    };
    if rows.len() > MAX_APPROVALS {
        return Err("Entire approval history exceeds its safety limit".into());
    }
    let mut ids = BTreeSet::new();
    let mut events = Vec::with_capacity(rows.len());
    for row in rows {
        let wire: Wire = serde_json::from_value(row.clone()).map_err(|_| SHAPE)?;
        let author = bounded(&wire.author, 100);
        let event = bounded(&wire.event, 64);
        if wire.id.is_empty()
            || wire.id.len() > 128
            || wire.id.chars().any(char::is_control)
            || author.is_empty()
            || event.is_empty()
            || wire.body.as_ref().is_some_and(|body| body.len() > 65536)
        {
            return Err(SHAPE.into());
        }
        // A repeated ID means the list changed while it was read.
        if !ids.insert(wire.id.clone()) {
            return Err("Entire approval history repeats an event; read it again".into());
        }
        events.push(ApprovalEvent {
            id: wire.id,
            author,
            event,
            body: wire.body,
            commit: commit_id(&wire.commit_sha).then_some(wire.commit_sha),
            created_at: bounded(&wire.created_at, 40),
        });
    }
    Ok(events)
}

fn bounded(text: &str, max: usize) -> String {
    crate::entire_context::display_text(text)
        .chars()
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(id: &str, commit: &str) -> Value {
        json!({"id": id, "author": "alice", "event": "approve", "body": null,
               "commit_sha": commit, "created_at": "2026-11-08T10:15:00Z"})
    }
    fn read(value: Value) -> Result<Vec<ApprovalEvent>> {
        approval_events(&serde_json::to_vec(&value).unwrap())
    }

    #[test]
    fn history_keeps_the_returned_order_and_marks_unusable_commits() {
        let got =
            read(json!({"approvals": [event("b", &"b".repeat(40)), event("a", "HEAD")]})).unwrap();
        assert_eq!(got[0].id, "b");
        assert_eq!(got[0].commit.as_deref(), Some("b".repeat(40).as_str()));
        assert_eq!(got[1].commit, None);
        assert!(read(json!({"approvals": null})).unwrap().is_empty());
        assert!(read(json!({"approvals": []})).unwrap().is_empty());
    }

    #[test]
    fn malformed_or_repeated_events_fail_instead_of_shrinking_the_list() {
        let mut no_author = event("a", &"b".repeat(40));
        no_author["author"] = json!("");
        for bad in [
            json!({}),
            json!({"approvals": "none"}),
            json!({"approvals": [{"id": "a"}]}),
            json!({"approvals": [no_author]}),
            json!({"approvals": [event("a", "x"), event("a", "y")]}),
        ] {
            assert!(read(bad.clone()).is_err(), "{bad}");
        }
        let many: Vec<_> = (0..=MAX_APPROVALS)
            .map(|i| event(&i.to_string(), "x"))
            .collect();
        assert!(read(json!({"approvals": many})).is_err());
    }
}
