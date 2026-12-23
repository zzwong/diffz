//! Read-only repository discussion summaries and lazy message details.
//! Opaque IDs and provider metadata are preserved, never coerced into GitHub IDs
//! or interpreted as proof of a current inline anchor or reviewer approval.
use super::*;
use diffz_core::discussion::DiscussionScope;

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
    #[serde(default, alias = "nextPageToken")]
    next_cursor: Option<String>,
    #[serde(alias = "eventCursor")]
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
fn validate_summary(s: &DiscussionSummary, owner: &str) -> Result<()> {
    if !opaque_id(&s.id)
        || s.trail_id != owner
        || s.kind.is_empty()
        || s.title.len() > 65536
        || s.review_comment_id
            .as_ref()
            .is_some_and(|id| !opaque_id(id))
    {
        return Err("Entire returned malformed or mismatched discussion metadata".into());
    }
    Ok(())
}

impl Parent {
    fn discussions_path(&self) -> String {
        format!(
            "/api/v1/{}/{}/trails/{}/discussions",
            self.forge, self.project, self.id
        )
    }
}
fn pinned_parent(detail: &Value, address: &TrailAddress, pin: &str) -> Result<Parent> {
    let TrailSelection::Project { number, .. } = address.selection else {
        return Err("Entire Change has no project Trail address".into());
    };
    Parent::read(detail, Some(number), None, address)?
        .filter(|p| p.id == pin)
        .ok_or_else(|| "Entire Change has a different parent Trail".into())
}

impl EntireReader {
    // The project can live on a different cell. Never follow a response URL
    // or infer a Trail from the repository Change number.
    fn discussion_parent(
        &self,
        scope: &Scope,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<Option<(Parent, String)>> {
        let entire = target.entire.as_ref().ok_or("Missing Entire target")?;
        let detail = self.validated_change(scope, target, cancel.clone())?;
        let Some(pin) = &entire.project_trail_id else {
            return Ok(None);
        };
        let address = TrailAddress::parse(&entire.address)?;
        let parent = pinned_parent(&detail, &address, pin)?;
        let Some((origin, project_id)) = self.resolve_project(&scope.login, &address, cancel)?
        else {
            // A repository reader need not have project access.
            return Ok(None);
        };
        if parent.project_id != project_id {
            return Err("Entire returned a different project for this Trail".into());
        }
        Ok(Some((parent, origin)))
    }

    fn finish_discussions(
        &self,
        scope: &Scope,
        target: &RemoteTarget,
        parent: Option<&Parent>,
        cancel: Cancellation,
    ) -> Result<()> {
        let detail = self.validated_change(scope, target, cancel)?;
        if let Some(parent) = parent {
            let address = TrailAddress::parse(
                &target
                    .entire
                    .as_ref()
                    .ok_or("Missing Entire target")?
                    .address,
            )?;
            if &pinned_parent(&detail, &address, &parent.id)? != parent {
                return Err("Entire changed the parent Trail during the read".into());
            }
        }
        Ok(())
    }

    /// Change threads and standalone Trail discussions share the page and byte
    /// limits. Messages are loaded only when the user opens a row.
    pub fn discussions(
        &self,
        target: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<DiscussionList> {
        let scope = self.routed_scope(target, cancel.clone())?;
        let parent = self.discussion_parent(&scope, target, cancel.clone())?;
        let mut result = DiscussionList {
            items: vec![],
            has_more: false,
            event_cursors: vec![],
        };
        let mut ids = BTreeSet::new();
        let mut bytes = 0;
        let mut pages = 0;
        let change_path = format!("{}/discussions", scope.endpoint);
        let mut sources = vec![(&scope.origin, change_path, &scope.change, None)];
        if let Some((trail, origin)) = &parent {
            sources.push((
                origin,
                trail.discussions_path(),
                &trail.id,
                Some(trail.project_id.as_str()),
            ));
        }
        for (origin, path, owner, project) in sources {
            let mut cursor = String::new();
            let mut cursors = BTreeSet::new();
            loop {
                if pages == MAX_PAGES {
                    result.has_more = true;
                    break;
                }
                pages += 1;
                if cancel.cancelled() {
                    return Err("Entire discussion read cancelled".into());
                }
                let endpoint = match project {
                    Some(id) => query(
                        &path,
                        &[
                            ("project_id", id),
                            ("pageSize", "100"),
                            ("pageToken", &cursor),
                        ],
                    ),
                    None => query(&path, &[("per_page", "100"), ("cursor", &cursor)]),
                };
                let raw = match self.request_failure(
                    &scope.login,
                    Some(origin),
                    &endpoint,
                    cancel.clone(),
                    MAX_CONTEXT_BYTES - bytes,
                )? {
                    Ok(raw) => raw,
                    Err(f)
                        if project.is_some() && cursor.is_empty() && f.is_permission_denied() =>
                    {
                        break;
                    }
                    Err(f) => return Err(f.message().into()),
                };
                bytes += raw.len();
                let page: Page = serde_json::from_slice(&raw)
                    .map_err(|_| "Entire discussion page has an unsupported shape")?;
                if page.items.len() > PAGE_SIZE || !cursor_valid(&page.event_cursor) {
                    return Err("Entire discussion page exceeds its safety limit".into());
                }
                for item in page.items {
                    validate_summary(&item, owner)?;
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
                        "Entire discussion pagination returned an invalid or repeated cursor"
                            .into(),
                    );
                }
            }
        }
        self.finish_discussions(&scope, target, parent.as_ref().map(|(p, _)| p), cancel)?;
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
        self.scoped_discussion(target, DiscussionScope::Change, id, cancel)
    }

    pub fn scoped_discussion(
        &self,
        target: &RemoteTarget,
        kind: DiscussionScope,
        id: &str,
        cancel: Cancellation,
    ) -> Result<DiscussionDetail> {
        if !opaque_id(id) {
            return Err("Invalid Entire discussion identity".into());
        }
        let scope = self.routed_scope(target, cancel.clone())?;
        let parent = match kind {
            DiscussionScope::Change => {
                self.validated_change(&scope, target, cancel.clone())?;
                None
            }
            DiscussionScope::Trail => Some(
                self.discussion_parent(&scope, target, cancel.clone())?
                    .ok_or("Entire Trail discussions are unavailable to this login")?,
            ),
        };
        let (origin, endpoint, owner) = match &parent {
            Some((p, origin)) => (
                origin,
                query(
                    &format!("{}/{}", p.discussions_path(), encode(id)),
                    &[("project_id", &p.project_id)],
                ),
                &p.id,
            ),
            None => (
                &scope.origin,
                format!("{}/discussions/{}", scope.endpoint, encode(id)),
                &scope.change,
            ),
        };
        let raw = self.request_limited(
            &scope.login,
            Some(origin),
            &endpoint,
            cancel.clone(),
            MAX_CONTEXT_BYTES,
        )?;
        let detail: DiscussionDetail = serde_json::from_slice(&raw)
            .map_err(|_| "Entire discussion detail has an unsupported shape")?;
        validate_summary(&detail.discussion, owner)?;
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
        self.finish_discussions(&scope, target, parent.as_ref().map(|(p, _)| p), cancel)?;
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
