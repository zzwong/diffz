use crate::Result;
use diffz_core::{
    domain::{FileId, ProviderId, RemoteTarget, Side, Snapshot},
    provider::{Cancellation, ReviewRules, SourceChoice},
    review::PreparedReview,
    review_details::Release,
    revisions::BlobRead,
};
use serde_json::Value;
use std::sync::Arc;

pub trait ReviewProvider: Send + Sync {
    /// Use the registered transport, never a separate PATH lookup for a saved review.
    fn github_scope_reader(&self) -> Option<&crate::github::GithubReader> {
        None
    }
    fn discussions(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<diffz_core::discussion::DiscussionList> {
        Err("This provider cannot read discussions".into())
    }
    fn discussion(
        &self,
        target: &RemoteTarget,
        id: &str,
        cancel: Cancellation,
    ) -> Result<diffz_core::discussion::DiscussionDetail> {
        self.scoped_discussion(
            target,
            diffz_core::discussion::DiscussionScope::Change,
            id,
            cancel,
        )
    }
    fn scoped_discussion(
        &self,
        _target: &RemoteTarget,
        _scope: diffz_core::discussion::DiscussionScope,
        _id: &str,
        _cancel: Cancellation,
    ) -> Result<diffz_core::discussion::DiscussionDetail> {
        Err("This provider cannot read discussion detail".into())
    }
    fn approvals(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<Vec<diffz_core::trail::ApprovalEvent>> {
        Err("This provider cannot read approval history".into())
    }
    /// The other Changes in the Trail that holds `target`, as a picker.
    fn trail_changes(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<Arc<dyn ReviewChoices>> {
        Err("This review is not part of a Trail".into())
    }

    fn findings(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<diffz_core::discussion::FindingList> {
        Err("This provider cannot read findings".into())
    }
    fn checkpoints(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<diffz_core::review_details::CheckpointReport> {
        Err("This provider cannot read checkpoints".into())
    }
    fn pr_artifacts(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<diffz_core::pr_artifacts::ArtifactList> {
        Err("This provider cannot read pull request artifacts".into())
    }
    fn pr_artifact_detail(
        &self,
        _target: &RemoteTarget,
        _number: u64,
        _page: u32,
        _cancel: Cancellation,
    ) -> Result<diffz_core::pr_artifacts::ArtifactDetailPage> {
        Err("This provider cannot read pull request artifact history".into())
    }

    fn rules(&self) -> Arc<dyn ReviewRules>;
    fn open(&self, address: &str, cancel: Cancellation) -> Result<Snapshot>;
    fn open_or_select(&self, address: &str, cancel: Cancellation) -> Result<ProviderOpen> {
        self.open(address, cancel)
            .map(Box::new)
            .map(ProviderOpen::Snapshot)
    }
    fn open_with_excerpt(
        &self,
        address: &str,
        cancel: Cancellation,
        _excerpt: Option<diffz_core::provider::ExcerptSink>,
    ) -> Result<ProviderOpen> {
        self.open_or_select(address, cancel)
    }
    /// Whether `open` would take this address. Only parses; nothing runs.
    fn accepts(&self, address: &str) -> bool;
    fn source(
        &self,
        target: &RemoteTarget,
        path: &str,
        revision: &str,
        cancel: Cancellation,
    ) -> Result<Vec<u8>>;
    fn image_blob(
        &self,
        _snapshot: &Snapshot,
        _file: &FileId,
        _side: Side,
        _cap: u64,
        _cancel: Cancellation,
    ) -> BlobRead {
        BlobRead::Unavailable("Hosted reviews do not provide file bytes.".into())
    }
    fn remote(&self) -> Result<Arc<dyn ReviewRemote>>;
    fn outbox(&self, store: Arc<crate::store::Store>) -> Result<crate::outbox::Outbox> {
        Ok(crate::outbox::Outbox::new(
            store,
            self.rules(),
            self.remote()?,
        ))
    }
    /// A compare's releases and the warnings reading them raised; nothing for other targets.
    fn releases(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<(Vec<Release>, Vec<String>)> {
        Ok((vec![], vec![]))
    }
    /// Who last changed lines `first..=last` of each path at the head, one entry per path.
    /// A path whose blame could not be read is `None`; the rest still count.
    fn blame(
        &self,
        _target: &RemoteTarget,
        _spans: &[Span],
        _cancel: Cancellation,
    ) -> Result<Vec<Option<Blame>>> {
        Err("This provider cannot read blame".into())
    }
}

/// A path and the head lines `first..=last` whose blame is wanted.
pub type Span = (String, u32, u32);
/// Blamed `(first line, last line, commit)` ranges, in line order.
pub type Blame = Vec<(u32, u32, String)>;

pub enum SendOutcome {
    Accepted(Value),
    Rejected(u16),
    Unknown(String),
}

/// GitHub review and GitLab summary-note endpoints require canonical decimal IDs.
pub(crate) fn numeric_review_id(id: &str) -> Result<u64> {
    id.parse::<u64>()
        .ok()
        .filter(|n| *n > 0 && !id.starts_with(['+', '0']))
        .ok_or_else(|| "invalid numeric review ID".into())
}

pub(crate) fn valid_review_id(provider: &ProviderId, id: &str) -> bool {
    if provider.is_github() || *provider == ProviderId::GITLAB {
        numeric_review_id(id).is_ok()
    } else {
        !id.trim().is_empty()
    }
}

/// Reviews and comments are normalized to GitHub's API shape so the outbox can match them.
pub trait ReviewRemote: Send + Sync {
    fn current(&self, t: &RemoteTarget) -> Result<RemoteTarget>;
    fn reviews(&self, t: &RemoteTarget) -> Result<Vec<Value>>;
    fn comments(&self, t: &RemoteTarget, id: &str) -> Result<Vec<Value>>;
    fn send(&self, p: &PreparedReview) -> SendOutcome;
}

/// A selectable source is transient; persisted reviews still hold one Snapshot.
pub enum ProviderOpen {
    Snapshot(Box<Snapshot>),
    Choices(Arc<dyn ReviewChoices>),
}
pub trait ReviewChoices: std::fmt::Debug + Send + Sync {
    fn title(&self) -> &str;
    fn possibly_partial(&self) -> bool;
    fn entries(&self) -> &[SourceChoice];
    fn open(&self, index: usize, cancel: Cancellation) -> Result<Snapshot>;
}
