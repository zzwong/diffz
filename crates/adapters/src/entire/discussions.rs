//! Read-only repository discussion summaries and lazy message details.
//! Opaque IDs and provider metadata are preserved, never coerced into GitHub IDs
//! or interpreted as proof of a current inline anchor or reviewer approval.
use super::*;

pub(super) const MAX_PAGES: usize = 10;
pub(super) const PAGE_SIZE: usize = 100;
const MAX_MESSAGES: usize = 1000;
pub(super) const MAX_CONTEXT_BYTES: usize = 8 * 1024 * 1024;

// Re-export preserves existing adapter callers while shared service/UI consumers
// depend only on core. No snapshot persistence format is changed.
pub use diffz_core::discussion::{
    DiscussionDetail, DiscussionList, DiscussionMessage, DiscussionParticipant, DiscussionReply,
    DiscussionSummary,
};

#[derive(Deserialize)]
struct Page {
    #[serde(deserialize_with = "nullable")]
    items: Vec<DiscussionSummary>,
    #[serde(default)]
    next_cursor: Option<String>,
    event_cursor: String,
}
pub(super) fn nullable<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}
pub(super) fn cursor_valid(cursor: &str) -> bool {
    cursor.len() <= 4096 && !cursor.chars().any(char::is_control)
}
fn validate_summary(s: &DiscussionSummary, change: &str) -> Result<()> {
    if !opaque_id(&s.id)
        || s.trail_id != change
        || s.kind.is_empty()
        || s.title.len() > 65536
        || s.review_comment_id
            .as_ref()
            .is_some_and(|id| !opaque_id(id))
    {
        return Err("Entire returned malformed or cross-Change discussion metadata".into());
    }
    Ok(())
}

impl EntireReader {
    /// Read at most 1,000 summaries, without fetching message bodies. Every page
    /// uses processing placement, and both ends revalidate the displayed Change.
    /// Endpoint/shape errors fail explicitly rather than returning an empty list.
    pub fn discussions(
        &self,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<DiscussionList> {
        let scope = self.change_scope(target, cancel.clone())?;
        let mut result = DiscussionList {
            items: vec![],
            has_more: false,
            event_cursors: vec![],
        };
        let mut cursor = String::new();
        let mut cursors = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut bytes = 0;
        for _ in 0..MAX_PAGES {
            if cancel.cancelled() {
                return Err("Entire discussion read cancelled".into());
            }
            let endpoint = query(
                &format!("{}/discussions", scope.endpoint),
                &[("per_page", "100"), ("cursor", &cursor)],
            );
            let raw = self.request_limited(
                &scope.login,
                Some(&scope.origin),
                &endpoint,
                cancel.clone(),
                MAX_CONTEXT_BYTES - bytes,
            )?;
            bytes += raw.len();
            let page: Page = serde_json::from_slice(&raw)
                .map_err(|_| "Entire discussion page has an unsupported shape")?;
            if page.items.len() > PAGE_SIZE || !cursor_valid(&page.event_cursor) {
                return Err("Entire discussion page exceeds its safety limit".into());
            }
            for item in page.items {
                validate_summary(&item, &scope.change)?;
                // A moving list can repeat an ID; reject rather than silently
                // discard potentially changed content and claim completeness.
                if !ids.insert(item.id.clone()) {
                    return Err(
                        "Entire discussion pages repeat an identity; refresh the list".into(),
                    );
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
                    "Entire discussion pagination returned an invalid or repeated cursor".into(),
                );
            }
        }
        self.finish_change_read(&scope, target, cancel)?;
        Ok(result)
    }

    /// Fetch messages only when a caller expands a known opaque discussion ID.
    /// Replies and finding metadata remain separate, unanchored provider data.
    pub fn discussion(
        &self,
        target: &RemoteTarget,
        id: &str,
        cancel: Cancellation,
    ) -> Result<DiscussionDetail> {
        if !opaque_id(id) {
            return Err("Invalid Entire discussion identity".into());
        }
        let scope = self.change_scope(target, cancel.clone())?;
        let endpoint = format!("{}/discussions/{}", scope.endpoint, encode(id));
        let raw = self.request_limited(
            &scope.login,
            Some(&scope.origin),
            &endpoint,
            cancel.clone(),
            MAX_CONTEXT_BYTES,
        )?;
        let detail: DiscussionDetail = serde_json::from_slice(&raw)
            .map_err(|_| "Entire discussion detail has an unsupported shape")?;
        validate_summary(&detail.discussion, &scope.change)?;
        if detail.discussion.id != id || !cursor_valid(&detail.event_cursor) {
            return Err("Entire returned a different discussion identity".into());
        }
        let mut ids = BTreeSet::new();
        for message in &detail.messages {
            if !opaque_id(&message.id) || !ids.insert(&message.id) || message.body.len() > 65536 {
                return Err("Entire discussion has invalid or repeated message identities".into());
            }
            for reply in &message.replies {
                if !opaque_id(&reply.id) || !ids.insert(&reply.id) || reply.body.len() > 65536 {
                    return Err("Entire discussion has invalid or repeated reply identities".into());
                }
            }
            if ids.len() > MAX_MESSAGES {
                return Err("Entire discussion exceeds the message safety limit".into());
            }
        }
        self.finish_change_read(&scope, target, cancel)?;
        Ok(detail)
    }

    /// Login, routing and Change identity for an on-demand read about the
    /// displayed Change. Both ends of the read check that the Change still has
    /// the displayed head, base and merge base.
    pub(super) fn change_scope(
        &self,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<Scope> {
        let mut scope = self.routed_scope(target, cancel.clone())?;
        let detail = self.validated_change(&scope, target, cancel)?;
        scope.branch = change_branch(&detail);
        Ok(scope)
    }
    pub(super) fn routed_scope(
        &self,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<Scope> {
        if target.provider != ProviderId::ENTIRE {
            return Err("This review is not an Entire Change".into());
        }
        let entire = target
            .entire
            .as_ref()
            .ok_or("Entire Change identity is missing; reopen the Trail")?;
        let address = TrailAddress::parse(&entire.address)?;
        if address.forge != entire.forge || address.project != target.repository.owner {
            return Err("Entire Change target has inconsistent routing".into());
        }
        let login = self.login(cancel.clone())?;
        if self.account(&login, cancel.clone())? != target.account {
            return Err("Entire account changed; reopen the Trail".into());
        }
        let repo = self.repository(&login, &address, &target.repository.name, cancel.clone())?;
        if repo.id != entire.repository_id
            || repo.placement != entire.placement_id
            || repo.origin != entire.api_origin
        {
            return Err("Entire repository placement changed; reopen the Trail".into());
        }
        Ok(Scope {
            login,
            origin: repo.origin,
            endpoint: change_endpoint(&repo.placement, target.pr),
            placement: repo.placement,
            change: entire.change_id.clone(),
            branch: None,
        })
    }
    pub(super) fn finish_change_read(
        &self,
        scope: &Scope,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<()> {
        self.validated_change(scope, target, cancel)?;
        Ok(())
    }
    pub(super) fn validated_change(
        &self,
        scope: &Scope,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<Value> {
        if cancel.cancelled() {
            return Err("Entire read cancelled".into());
        }
        let value = self.json(
            &scope.login,
            Some(&scope.origin),
            &scope.endpoint,
            cancel.clone(),
        )?;
        const MOVED: &str = "Entire Change moved. Refresh to verify the Change, base and head.";
        if value["id"].as_str() != Some(&scope.change)
            || value["number"].as_u64() != Some(target.pr)
        {
            return Err(MOVED.into());
        }
        if value["head_sha"].as_str() != Some(&target.head) {
            return Err(
                "The Entire Change moved to a new head. Refresh to review the latest revision."
                    .into(),
            );
        }
        if value["base_sha"]
            .as_str()
            .is_some_and(|sha| sha != target.target_tip)
            || value["merge_base_sha"]
                .as_str()
                .is_some_and(|sha| sha != target.comparison_base)
        {
            return Err(MOVED.into());
        }
        let revisions = self.change_revisions(
            &scope.login,
            &scope.origin,
            &scope.placement,
            &value,
            cancel.clone(),
        )?;
        if revisions.base != target.target_tip || revisions.merge_base != target.comparison_base {
            return Err(MOVED.into());
        }
        let current = self.login(cancel.clone())?;
        if self.account(&current, cancel)? != target.account {
            return Err("Entire account changed during the read".into());
        }
        Ok(value)
    }
}
pub(super) struct Scope {
    pub(super) login: Login,
    pub(super) origin: String,
    pub(super) endpoint: String,
    pub(super) placement: String,
    pub(super) change: String,
    pub(super) branch: Option<String>,
}
