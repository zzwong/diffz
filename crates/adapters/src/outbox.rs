//! Publication records durable outcomes conservatively. No state permits an automatic retry.
use crate::{
    Result,
    entire::{EntireReader, EntireRules},
    github::scope::GithubKey,
    provider::{ReviewRemote, SendOutcome, valid_review_id},
    store::Store,
};
use diffz_core::{domain::*, provider::ReviewRules, review::*};
use serde_json::Value;
use std::sync::{Arc, Mutex};

enum Transport {
    Single(Arc<dyn ReviewRemote>),
    Entire(Arc<EntireReader>),
}

pub struct Outbox {
    store: Arc<Store>,
    rules: Arc<dyn ReviewRules>,
    remote: Transport,
    gate: Mutex<()>,
}
impl Outbox {
    pub fn new(
        store: Arc<Store>,
        rules: Arc<dyn ReviewRules>,
        remote: Arc<dyn ReviewRemote>,
    ) -> Self {
        Self {
            store,
            rules,
            remote: Transport::Single(remote),
            gate: Mutex::new(()),
        }
    }
    pub(crate) fn entire(store: Arc<Store>, reader: Arc<EntireReader>) -> Self {
        Self {
            store,
            rules: Arc::new(EntireRules),
            remote: Transport::Entire(reader),
            gate: Mutex::new(()),
        }
    }
    pub fn publish(&self, p: PreparedReview) -> Result<OutboxEntry> {
        let _guard = self.gate.lock().map_err(|_| "publication gate poisoned")?;
        let mut entry = self.store.operation(&p.id)?;
        if entry.state != OutboxState::Prepared
            || entry.prepared.fingerprint != p.fingerprint
            || !p.verify(&*self.rules)
        {
            return Err(
                "the operation differs from its prepared review; an uncertain send cannot be retried"
                    .into(),
            );
        }
        if p.target.provider.is_github() && GithubKey::new(&p.target).is_err() {
            return Err("the pull request identity could not be verified".into());
        }
        // A pending result for this PR and account also blocks a new UUID from sending again.
        if self.store.outbox()?.iter().any(|x| {
            x.prepared.id != p.id
                && matches!(x.state, OutboxState::UnknownOutcome | OutboxState::InFlight)
                && same_target(&x.prepared.target, &p.target)
        }) {
            return Err("this target already has an operation whose result is unresolved".into());
        }
        // Preview approval excludes later draft edits. Check the saved versions again before sending.
        let saved = self.store.drafts(&p.snapshot)?;
        for comment in &p.comments {
            if !saved.iter().any(|d| {
                d.id == comment.draft
                    && d.version == comment.version
                    && d.body == comment.body
                    && !d.published
                    && d.is_saved()
            }) {
                return Err(
                    "the saved text is newer or already published; prepare another preview".into(),
                );
            }
        }
        let remote = match &self.remote {
            Transport::Entire(reader) => return reader.publish(&self.store, entry),
            Transport::Single(remote) => remote,
        };
        let current = remote.current(&p.target)?;
        if current != p.target || !current.open || current.pending_review {
            entry.state = OutboxState::Rejected;
            entry.diagnostic =
                Some("The PR revision, repository, account, or pending-review state no longer matches the preview.".into());
            self.store.transition(&entry, &*self.rules)?;
            return Ok(entry);
        }
        entry.baseline_review_ids = remote
            .reviews(&p.target)?
            .iter()
            .map(|r| review_id(&p.target.provider, r))
            .collect::<Option<_>>()
            .ok_or("could not establish a valid review baseline")?;
        // The baseline lookup took time, so check the remote state again just before sending.
        if remote.current(&p.target)? != p.target {
            return Err("the PR changed just before sending; no request was made".into());
        }
        entry.state = OutboxState::InFlight;
        self.store.transition(&entry, &*self.rules)?;
        // A failure after this point creates InFlight; on the next open, the database changes it to UnknownOutcome.
        match remote.send(&p) {
            SendOutcome::Rejected(code) => {
                entry.state = OutboxState::Rejected;
                entry.diagnostic = Some(format!(
                    "Provider refused this request (HTTP {code}); drafts remain"
                ));
            }
            SendOutcome::Unknown(reason) => {
                entry.state = OutboxState::UnknownOutcome;
                entry.diagnostic = Some(reason);
            }
            SendOutcome::Accepted(response) => {
                entry.remote_id = review_id(&p.target.provider, &response);
                let verified = match entry.remote_id.as_ref() {
                    Some(id)
                        if p.target.provider.is_github()
                            && entry.baseline_review_ids.contains(id) =>
                    {
                        false
                    }
                    Some(id) => remote.comments(&p.target, id).ok().is_some_and(|comments| {
                        matches_review(&p, &response, &comments, self.rules.marks_reviews())
                    }),
                    None => false,
                };
                if verified
                    && (!p.target.provider.is_github()
                        || Self::check_identity(remote.as_ref(), &p.target).is_ok())
                {
                    entry.state = OutboxState::Confirmed;
                    entry.diagnostic = None;
                } else {
                    entry.state = OutboxState::UnknownOutcome;
                    entry.diagnostic = Some("The server accepted the request, but the review or comment could not be fully verified.".into());
                }
            }
        }
        self.store.record_outcome(&entry, &*self.rules)?;
        Ok(entry)
    }
    pub fn reconcile(&self, id: &OperationId) -> Result<OutboxEntry> {
        let _guard = self.gate.lock().map_err(|_| "publication gate poisoned")?;
        let mut e = self.store.operation(id)?;
        if e.state != OutboxState::UnknownOutcome {
            return Ok(e);
        }
        let remote = match &self.remote {
            Transport::Entire(reader) => return reader.reconcile(&self.store, e),
            Transport::Single(remote) => remote,
        };
        let target = &e.prepared.target;
        if target.provider.is_github() && GithubKey::new(target).is_err() {
            return Err("reconciliation requires a verified pull request identity".into());
        }
        Self::check_identity(remote.as_ref(), target)?;
        let reviews = remote.reviews(&e.prepared.target)?;
        let mut matches = vec![];
        for r in reviews {
            let Some(id) = review_id(&target.provider, &r) else {
                continue;
            };
            if target.provider.is_github() && e.baseline_review_ids.contains(&id) {
                continue;
            }
            if let Some(known) = &e.remote_id {
                if known != &id {
                    continue;
                }
            } else if e.baseline_review_ids.contains(&id) {
                continue;
            }
            let marked = self.rules.marks_reviews();
            if !matches_metadata(&e.prepared, &r, marked) {
                continue;
            }
            let comments = remote.comments(target, &id)?;
            if matches_review(&e.prepared, &r, &comments, marked) {
                matches.push(id)
            }
        }
        if matches.len() == 1 {
            if target.provider.is_github() {
                Self::check_identity(remote.as_ref(), target)?;
            }
            e.state = OutboxState::Confirmed;
            e.remote_id = matches.pop();
            e.diagnostic = None;
            self.store.record_outcome(&e, &*self.rules)?;
        }
        // With zero or several matches, keep UnknownOutcome and provide no resend route.
        Ok(e)
    }

    // Bracket GitHub evidence reads: a slug can change hands between requests.
    // Neither a later revision nor closure invalidates evidence for the sent head.
    fn check_identity(remote: &dyn ReviewRemote, target: &RemoteTarget) -> Result<()> {
        let current = remote.current(target)?;
        if current.account != target.account {
            return Err(
                "reconciliation requires the account that originally sent this review".into(),
            );
        }
        if target.provider.is_github()
            && (!same_pr(target, &current) || current.compare.is_some() || current.entire.is_some())
        {
            return Err("reconciliation requires the original repository and pull request".into());
        }
        Ok(())
    }
}
fn review_id(provider: &ProviderId, review: &Value) -> Option<String> {
    let id = match &review["id"] {
        Value::String(id) => id.clone(),
        n => n.as_u64()?.to_string(),
    };
    valid_review_id(provider, &id).then_some(id)
}

// An unresolved send follows repository renames and later revisions. Evidence
// reads below still require the original GitHub route to match exactly.
pub(crate) fn same_target(a: &RemoteTarget, b: &RemoteTarget) -> bool {
    let (left, right) = (&a.repository, &b.repository);
    if a.provider != b.provider
        || a.account != b.account
        || !left.host.eq_ignore_ascii_case(&right.host)
        || a.pr != b.pr
        || a.compare != b.compare
        || left.id != right.id
    {
        return false;
    }
    match (&a.entire, &b.entire) {
        (Some(x), Some(y)) => {
            x.forge == y.forge && x.repository_id == y.repository_id && x.change_id == y.change_id
        }
        (None, None) => left.id != 0 || (left.owner == right.owner && left.name == right.name),
        _ => false,
    }
}

fn same_pr(a: &RemoteTarget, b: &RemoteTarget) -> bool {
    a.provider == b.provider
        && a.repository == b.repository
        && a.pr == b.pr
        && a.account == b.account
}
fn matches_metadata(p: &PreparedReview, r: &Value, marked: bool) -> bool {
    if marked && r["fingerprint"].as_str() != Some(p.fingerprint.as_str()) {
        return false;
    }
    r["commit_id"].as_str() == Some(p.target.head.as_str())
        && r["state"].as_str() == Some(p.verdict.remote_state())
        && r["body"].as_str().unwrap_or_default() == p.summary
        && r["user"]["login"].as_str() == Some(p.target.account.as_str())
}
fn comment_key(c: &Value) -> Option<(String, String, String, u64, u64)> {
    let line = c["line"].as_u64().or_else(|| c["original_line"].as_u64())?;
    let start = c["start_line"]
        .as_u64()
        .or_else(|| c["original_start_line"].as_u64())
        .unwrap_or(line);
    let side = c["side"].as_str()?;
    let start_side = c["start_side"].as_str().unwrap_or(side);
    if start_side != side {
        return None;
    }
    Some((
        c["path"].as_str()?.into(),
        c["body"].as_str()?.into(),
        side.into(),
        start,
        line,
    ))
}
pub fn matches_review(p: &PreparedReview, r: &Value, comments: &[Value], marked: bool) -> bool {
    if !matches_metadata(p, r, marked) || comments.len() != p.comments.len() {
        return false;
    }
    let mut expected: Vec<_> = p
        .comments
        .iter()
        .map(|c| {
            (
                c.path.clone(),
                c.body.clone(),
                c.side.api().to_owned(),
                u64::from(c.start_line),
                u64::from(c.line),
            )
        })
        .collect();
    let Some(mut actual) = comments.iter().map(comment_key).collect::<Option<Vec<_>>>() else {
        return false;
    };
    expected.sort();
    actual.sort();
    expected == actual
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn target(provider: ProviderId) -> RemoteTarget {
        serde_json::from_value(json!({
            "provider":provider, "repository":{"host":"example.com","id":17,"owner":"org","name":"repo"},
            "account":"viewer", "pr":7, "target_tip":"a".repeat(40), "comparison_base":"a".repeat(40),
            "head":"b".repeat(40), "open":true, "pending_review":false
        })).unwrap()
    }

    #[test]
    fn unresolved_send_follows_numeric_repositories_across_renames() {
        for provider in [ProviderId::GITHUB, ProviderId::GITLAB] {
            let a = target(provider);
            let mut b = a.clone();
            b.repository.host.make_ascii_uppercase();
            b.repository.name = "renamed".into();
            b.head = "c".repeat(40);
            assert!(same_target(&a, &b));
            assert!(!same_pr(&a, &b));
            for change in 0..6 {
                let mut other = b.clone();
                match change {
                    0 => other.repository.id += 1,
                    1 => other.account = "other".into(),
                    2 => other.repository.host = "another.example.com".into(),
                    3 => other.pr += 1,
                    4 => other.provider = ProviderId::ENTIRE,
                    _ => {
                        other.compare = Some(CompareRefs {
                            base: "main".into(),
                            head: "topic".into(),
                            direct: false,
                        })
                    }
                }
                assert!(!same_target(&a, &other));
            }
        }
    }

    #[test]
    fn unresolved_entire_changes_use_opaque_identity_even_with_the_same_slug_and_number() {
        let mut a = target(ProviderId::ENTIRE);
        a.repository.id = 0;
        let mut b = a.clone();
        b.repository.name = "other".into();
        assert!(!same_target(&a, &b));
        a.entire = Some(EntireTarget {
            forge: "forge".into(),
            repository_id: "repo-A".into(),
            placement_id: "placement".into(),
            change_id: "change".into(),
            api_origin: "https://example.com".into(),
            address: "https://example.com/repo/7".into(),
            project_trail_id: None,
        });
        let mut b = a.clone();
        b.head = "c".repeat(40);
        assert!(same_target(&a, &b));
        b.entire.as_mut().unwrap().repository_id = "repo-B".into();
        assert!(!same_target(&a, &b));
        b = a.clone();
        b.entire.as_mut().unwrap().change_id = "different".into();
        assert!(!same_target(&a, &b));
    }

    #[test]
    fn provider_review_evidence_requires_an_exact_id() {
        let opaque = "01J05FFFFFFFFFFFFFFFFFFFFF";
        for provider in [ProviderId::GITHUB, ProviderId::GITLAB, ProviderId::ENTIRE] {
            for invalid in json!(["", " ", -1, 1.0, true, {}, []]).as_array().unwrap() {
                assert_eq!(review_id(&provider, &json!({"id":invalid})), None);
            }
            for zero in [json!(0), json!("0")] {
                assert_eq!(
                    review_id(&provider, &json!({"id":zero})).as_deref(),
                    (provider == ProviderId::ENTIRE).then_some("0")
                );
            }
            for id in [json!(444), json!("444")] {
                assert_eq!(
                    review_id(&provider, &json!({"id":id})).as_deref(),
                    Some("444")
                );
            }
            assert_eq!(
                review_id(&provider, &json!({"id":opaque})).as_deref(),
                (provider == ProviderId::ENTIRE).then_some(opaque)
            );
        }
    }
}
