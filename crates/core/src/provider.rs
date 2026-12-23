//! The GUI receives typed services instead of subprocesses or SQL handles.
use crate::review_details::description::{Access, Failure, Source, VideoPrompt, VideoSource};
use crate::scope::{
    LocalAction, LocalOutcome, ReviewScope, ScopeOptions, ScopeResult, ScopedComparison,
    Unavailable,
};
use crate::{anchor::ViewportAnchor, domain::*, patch::FileChange, review::*};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
#[derive(Debug, Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpenRequest {
    Fixture(String),
    Patch(PathBuf),
    Remote {
        provider: ProviderId,
        address: String,
    },
    LocalGit {
        root: PathBuf,
        base: String,
        head: String,
    },
    LocalChanges(PathBuf),
    LocalIndex(PathBuf),
    LocalWorktree(PathBuf),
    Resume(SnapshotId),
}
/// A bounded, display-only excerpt. It cannot represent a review or a write target.
#[derive(Debug)]
pub struct SavedExcerpt {
    pub revision: String,
    pub path: String,
    pub rows: Vec<crate::patch::PatchRow>,
}

pub type ExcerptSink = Box<dyn FnOnce(SavedExcerpt) + Send>;

/// A source recognized in free text, with the name to show for what was recognized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    pub request: OpenRequest,
    pub label: String,
}
pub trait ReviewRules: Send + Sync {
    fn id(&self) -> ProviderId;
    fn name(&self) -> &str;
    fn open_label(&self) -> &str;
    fn address_label(&self) -> &str;
    fn address_hint(&self) -> &str;
    fn address_help(&self) -> &str;
    fn write_flag(&self) -> &str;
    /// Why publication is unavailable for this provider, independent of launch flags.
    /// Local drafts and exports remain available for read-only sources.
    fn read_only_reason(&self) -> Option<&str> {
        None
    }
    fn preview_note(&self) -> Option<&str> {
        None
    }
    fn reopen_address(&self, target: &RemoteTarget) -> String;
    /// Why an immutable browser link cannot be built for a source line.
    fn source_link_unavailable_reason(&self) -> Option<&str> {
        None
    }
    fn line_url(&self, target: &RemoteTarget, path: &str, revision: &str, line: u32) -> String;
    fn supports(&self, _verdict: Verdict) -> bool {
        true
    }
    fn check(
        &self,
        _verdict: Verdict,
        _summary: &str,
        _drafts: &[Draft],
    ) -> Result<(), ReviewError> {
        Ok(())
    }
    fn position(
        &self,
        _target: &RemoteTarget,
        _file: &FileChange,
        _draft: &Draft,
    ) -> Result<Option<Box<RawValue>>, ReviewError> {
        Ok(None)
    }
    /// Fingerprinted: serialize structs, not maps, and never reorder existing fields.
    fn payload(&self, review: &PreparedReview) -> Box<RawValue>;
    fn marks_reviews(&self) -> bool {
        false
    }
}
impl dyn ReviewRules {
    pub fn reopen(&self, target: &RemoteTarget) -> OpenRequest {
        OpenRequest::Remote {
            provider: self.id(),
            address: self.reopen_address(target),
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SavedView {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub review_summary: String,
    #[serde(default)]
    pub review_verdict: Option<Verdict>,
    pub preferences: Preferences,
    pub anchors: BTreeMap<String, ViewportAnchor>,
    pub selected_file: Option<FileId>,
}
#[derive(Debug, Clone)]
pub struct Opened {
    pub snapshot: Snapshot,
    pub drafts: Vec<Draft>,
    pub view: SavedView,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentSession {
    pub id: SnapshotId,
    pub title: String,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub draft_count: usize,
    #[serde(default)]
    pub reviewed_files: usize,
    #[serde(default)]
    pub total_files: usize,
    #[serde(default)]
    pub provider: Option<ProviderId>,
    #[serde(default)]
    pub repo_slug: Option<String>,
    #[serde(default)]
    pub pr_number: Option<u64>,
    #[serde(default)]
    pub head_oid: Option<String>,
    #[serde(default)]
    pub local_path: Option<PathBuf>,
}
/// An in-memory choice. The request is for later refresh only; opening must go
/// through its owning SourceChoices handle to preserve provider identity pins.
#[derive(Debug, Clone)]
pub struct SourceChoice {
    pub label: String,
    pub request: OpenRequest,
}
/// Opaque, read-only discovery handle. No credentials or serialized selection
/// tokens cross into the UI. Call `open` on a bounded background worker.
pub trait SourceChoices: std::fmt::Debug + Send + Sync {
    fn title(&self) -> &str;
    fn possibly_partial(&self) -> bool;
    fn entries(&self) -> &[SourceChoice];
    fn open(&self, index: usize, cancel: Cancellation) -> Result<Opened, ServiceError>;
    fn preview(&self, index: usize, cancel: Cancellation) -> Result<Opened, ServiceError> {
        self.open(index, cancel)
    }
}
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct ServiceError {
    pub message: String,
    pub choices: Option<Arc<dyn SourceChoices>>,
}
impl From<String> for ServiceError {
    fn from(message: String) -> Self {
        Self {
            message,
            choices: None,
        }
    }
}
impl From<&str> for ServiceError {
    fn from(s: &str) -> Self {
        s.to_string().into()
    }
}
/// Call synchronous implementations from a bounded worker, never during GPUI update or render.
pub trait WorkbenchServices: Send + Sync {
    /// Read only the report explicitly selected by the reviewer.
    fn check_findings_report(
        &self,
        _snapshot: &Snapshot,
        _path: &std::path::Path,
    ) -> Result<crate::findings::Report, ServiceError> {
        Err("Findings reports are unavailable.".into())
    }

    /// Worker only, after video eligibility checks. May block on the first local
    /// probe. Only process shutdown can interrupt the shared discovery.
    fn discover_video_decoder(
        &self,
        _shutdown: &Cancellation,
    ) -> Option<Arc<dyn crate::media::video::Decoder>> {
        self.video_decoder()
    }

    /// Cache only for rendering and dispatch. Never start or wait for a probe.
    fn video_decoder(&self) -> Option<Arc<dyn crate::media::video::Decoder>> {
        None
    }

    /// Check the literal and cache without starting or waiting for discovery.
    /// Only a worker holding a shared media slot may act on a positive result.
    fn needs_video_discovery(&self, _: &Arc<Snapshot>, _: &VideoSource) -> bool {
        false
    }

    /// Recheck the literal and cached availability without starting or waiting for discovery.
    fn video_prompt(&self, _: &Arc<Snapshot>, _: &VideoSource) -> Option<VideoPrompt> {
        None
    }

    /// A response is not a preview until the byte decoder admits it.
    fn read_video_poster(
        &self,
        _: &Arc<Snapshot>,
        _: &VideoSource,
        _: VideoPrompt,
        _: Cancellation,
    ) -> Result<crate::media::video::Poster, crate::review_details::description::VideoFailure> {
        Err(crate::review_details::description::VideoFailure::Request)
    }

    /// Classify without DNS. Show the exact host in `Access::Load` before requesting consent.
    fn description_access(&self, _: &Arc<Snapshot>, _: &Source) -> Access {
        Access::Blocked
    }
    /// Pass the Load prompt only on explicit activation, never when opening a review.
    fn read_description_image(
        &self,
        _: &Arc<Snapshot>,
        _: &Source,
        _: Option<Access>,
        _: Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        Err(Failure::Blocked)
    }

    /// Classify an image source belonging to an immutable pull request artifact revision.
    fn artifact_image_access(&self, _: &Arc<Snapshot>, _: &Arc<str>, _: &Source) -> Access {
        Access::Blocked
    }
    /// Read an image from an immutable pull request artifact revision using the same
    /// credential isolation, redirect allowlist, and consent policy as descriptions.
    fn read_artifact_image(
        &self,
        _: &Arc<Snapshot>,
        _: &Arc<str>,
        _: &Source,
        _: Option<Access>,
        _: Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        Err(Failure::Blocked)
    }

    /// Lazy read of pull request artifacts. In-memory only; never persisted.
    fn pr_artifacts(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<crate::pr_artifacts::ArtifactList, ServiceError> {
        Err("This provider cannot read pull request artifacts".into())
    }
    /// Lazy read of one pull request artifact's paginated revision history.
    fn pr_artifact_detail(
        &self,
        _target: &RemoteTarget,
        _number: u64,
        _page: u32,
        _cancel: Cancellation,
    ) -> Result<crate::pr_artifacts::ArtifactDetailPage, ServiceError> {
        Err("This provider cannot read pull request artifact history".into())
    }

    /// Lazy read only; caller must bind results to its current session generation.
    /// Unsupported/error is not an empty successful history. Never persists data.
    fn discussions(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<crate::discussion::DiscussionList, ServiceError> {
        Err("This provider cannot read discussions".into())
    }
    fn discussion(
        &self,
        target: &RemoteTarget,
        id: &str,
        cancel: Cancellation,
    ) -> Result<crate::discussion::DiscussionDetail, ServiceError> {
        self.scoped_discussion(
            target,
            crate::discussion::DiscussionScope::Change,
            id,
            cancel,
        )
    }
    fn scoped_discussion(
        &self,
        _target: &RemoteTarget,
        _scope: crate::discussion::DiscussionScope,
        _id: &str,
        _cancel: Cancellation,
    ) -> Result<crate::discussion::DiscussionDetail, ServiceError> {
        Err("This provider cannot read discussion detail".into())
    }
    /// Lazy read of an Entire Change's approval history. Never persisted, and an
    /// error is not an empty history.
    fn approvals(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<Vec<crate::trail::ApprovalEvent>, ServiceError> {
        Err("This provider cannot read approval history".into())
    }
    /// The readable Changes of the Trail holding `target`. Opening one makes a
    /// new review; drafts stay with the review they were written in.
    fn trail_changes(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<Arc<dyn SourceChoices>, ServiceError> {
        Err("This review is not part of a Trail".into())
    }
    /// Lazy read with the same rules as `discussions`. Never persists data.
    fn findings(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<crate::discussion::FindingList, ServiceError> {
        Err("This provider cannot read findings".into())
    }
    /// Lazy read of the checkpoints linked to a range's commits. In-memory only;
    /// an error is not an empty or unsuccessful-work result. Never persists data.
    fn checkpoints(
        &self,
        _target: &RemoteTarget,
        _cancel: Cancellation,
    ) -> Result<crate::review_details::CheckpointReport, ServiceError> {
        Err("This provider cannot read checkpoints".into())
    }

    fn open(&self, request: OpenRequest, cancel: Cancellation) -> Result<Opened, ServiceError>;
    /// Record a saved review only after the reader installs its read-only preview.
    fn record_resume(&self, _id: &SnapshotId) -> Result<(), ServiceError> {
        Ok(())
    }
    /// Make a new source durable without replacing a saved session or advertising it on Home.
    fn stage_source(
        &self,
        _opened: &mut Opened,
        _cancel: &Cancellation,
    ) -> Result<(), ServiceError> {
        Ok(())
    }
    /// Publish the metadata and order of a source that reached the reader.
    fn record_install(&self, snapshot: &Snapshot) -> Result<(), ServiceError> {
        self.record_resume(&snapshot.id)
    }
    /// Read a source without changing a saved session or its order.
    fn preview(
        &self,
        _request: OpenRequest,
        _cancel: Cancellation,
    ) -> Result<Opened, ServiceError> {
        Err("This source cannot preview revisions.".into())
    }
    /// A startup reader may paint saved lines while the ordinary open continues.
    fn preview_with_excerpt(
        &self,
        request: OpenRequest,
        cancel: Cancellation,
        _excerpt: Option<ExcerptSink>,
    ) -> Result<Opened, ServiceError> {
        self.preview(request, cancel)
    }
    fn scope_options(
        &self,
        _snapshot: &Snapshot,
        _cancel: Cancellation,
    ) -> ScopeResult<ScopeOptions> {
        Err(Unavailable::Unsupported)
    }
    /// Everything drops the projection without a read, even for unsupported sources.
    fn compare_scope(
        &self,
        _snapshot: &Snapshot,
        scope: ReviewScope,
        _cancel: Cancellation,
    ) -> ScopeResult<Option<ScopedComparison>> {
        match scope {
            ReviewScope::Everything => Ok(None),
            _ => Err(Unavailable::Unsupported),
        }
    }
    fn local_review(
        &self,
        snapshot: &Snapshot,
        action: LocalAction,
        cancel: Cancellation,
    ) -> ScopeResult<()> {
        match self.try_local_review(snapshot, action, cancel)? {
            LocalOutcome::Saved => Ok(()),
            LocalOutcome::Refused(disclosure) => Err(disclosure.reason()),
        }
    }
    fn try_local_review(
        &self,
        _snapshot: &Snapshot,
        _action: LocalAction,
        _cancel: Cancellation,
    ) -> ScopeResult<LocalOutcome> {
        Err(Unavailable::Unsupported)
    }
    /// Finish a pending check collection without retaining the review patch.
    fn save_checks(
        &self,
        _id: &SnapshotId,
        _pending: &crate::review_details::PendingChecks,
    ) -> Result<(), ServiceError> {
        Ok(())
    }
    /// Replace metadata for the active snapshot only. In-memory sources need no write.
    fn save_refresh(
        &self,
        _current: &SnapshotId,
        _snapshot: &Snapshot,
        _cancel: &Cancellation,
    ) -> Result<(), ServiceError> {
        Ok(())
    }
    /// Inherited marks seed a new session only. A saved view wins as a whole.
    fn accept_revision(
        &self,
        _opened: &mut Opened,
        _initial: Preferences,
    ) -> Result<(), ServiceError> {
        Err("This source cannot save revisions.".into())
    }
    /// Load the files claimed by all lenses for one review.
    fn load_revisions(
        &self,
        snapshot: &Snapshot,
        requests: &[crate::revisions::Request],
        cancel: &Cancellation,
    ) -> Option<crate::revisions::Revisions> {
        crate::revisions::load(
            snapshot,
            requests,
            |file, side| self.read_file(snapshot, &file.id, side, cancel.clone()),
            cancel,
        )
    }

    /// The whole of `file` on `side` of `snapshot`, for lenses that parse files. Blocks on
    /// processes or the network. A read already running when `cancel` fires still finishes.
    fn read_file(
        &self,
        _snapshot: &Snapshot,
        _file: &FileId,
        _side: Side,
        _cancel: Cancellation,
    ) -> crate::revisions::FileRead {
        crate::revisions::FileRead::Unavailable("This source cannot read file contents.".into())
    }
    /// The bytes of `file` on `side` of `snapshot`, for content that is not text, unless it
    /// is over `cap` bytes. Blocks on processes. A cancelled read may still finish.
    fn read_blob(
        &self,
        _snapshot: &Snapshot,
        _file: &FileId,
        _side: Side,
        _cap: u64,
        _cancel: Cancellation,
    ) -> crate::revisions::BlobRead {
        crate::revisions::BlobRead::Unavailable("This source cannot read file contents.".into())
    }
    fn source_lines(
        &self,
        _target: &RemoteTarget,
        _path: &str,
        _revision: &str,
        _start: u32,
        _count: u32,
        _cancel: Cancellation,
    ) -> Result<Vec<String>, ServiceError> {
        Err("Provider source context cannot be retrieved".into())
    }
    /// Reads the head blame of `paths` in a compare of releases and attributes their added
    /// lines to those releases. A file whose blame could not be read comes back `None`; a
    /// cancelled read is an error, so nothing of it is kept.
    fn blame(
        &self,
        _snapshot: Arc<Snapshot>,
        _paths: Vec<String>,
        _cancel: Cancellation,
    ) -> Result<crate::review_details::BlameRead, ServiceError> {
        Err("Release attribution cannot be read here".into())
    }
    /// Saves only newly read release attribution. Unreadable paths stay in memory for this
    /// session, so a later session asks again.
    fn save_blame(
        &self,
        _snapshot: &SnapshotId,
        _releases_key: &str,
        _found: &crate::review_details::BlameRead,
    ) -> Result<(), ServiceError> {
        Err("Release attribution cannot be saved here".into())
    }
    fn save_draft(&self, draft: Draft) -> Result<u64, ServiceError>;
    fn discard_draft(&self, id: DraftId, version: u64) -> Result<(), ServiceError>;
    fn save_view(&self, snapshot: &SnapshotId, view: SavedView) -> Result<(), ServiceError>;
    fn settings(&self) -> Result<Settings, ServiceError> {
        Ok(Settings::default())
    }
    fn save_settings(&self, _settings: Settings) -> Result<(), ServiceError> {
        Ok(())
    }
    fn recent(&self) -> Result<Vec<RecentSession>, ServiceError>;
    fn hide_recent(&self, _id: Option<SnapshotId>) -> Result<(), ServiceError> {
        Err("History management unavailable".into())
    }
    fn prepare(
        &self,
        snapshot: &SnapshotId,
        drafts: Vec<Draft>,
        verdict: Verdict,
        summary: String,
    ) -> Result<PreparedReview, ServiceError>;
    /// Preview-only results never enter the outbox.
    fn prepare_preview(
        &self,
        snapshot: &SnapshotId,
        drafts: Vec<Draft>,
        verdict: Verdict,
        summary: String,
    ) -> Result<ReviewPreview, ServiceError> {
        self.prepare(snapshot, drafts, verdict, summary)
            .map(|p| ReviewPreview::Ready(Box::new(p)))
    }
    fn publish(&self, prepared: PreparedReview) -> Result<OutboxEntry, ServiceError>;
    fn outbox(&self) -> Result<Vec<OutboxEntry>, ServiceError>;
    fn reconcile(&self, operation: OperationId) -> Result<OutboxEntry, ServiceError>;
    fn export(
        &self,
        context: crate::export::ContextExport,
        destination: PathBuf,
    ) -> Result<(), ServiceError>;
    fn writes_enabled(&self) -> bool;
    fn writes_enabled_for(&self, _provider: &ProviderId) -> bool {
        false
    }
    fn providers(&self) -> Vec<Arc<dyn ReviewRules>> {
        vec![]
    }
    fn provider(&self, id: &ProviderId) -> Option<Arc<dyn ReviewRules>> {
        self.providers().into_iter().find(|p| p.id() == *id)
    }
    /// What `input` opens, when it names a patch file or a review address.
    fn detect(&self, _input: &str) -> Option<Detected> {
        None
    }
    /// The host `request` would contact when it is neither a provider's public one nor one the
    /// user has signed in to, so the address is confirmed before it is opened. Blocks on a process.
    fn unconfirmed_host(&self, _request: &OpenRequest) -> Option<String> {
        None
    }
    fn fresh_id(&self) -> String;
    /// `snapshot` with a compare's releases, which are read after it opens because a long
    /// range takes many more requests. The result is saved; failing to read them is a warning.
    fn releases(
        &self,
        snapshot: &Snapshot,
        _cancel: Cancellation,
    ) -> Result<Snapshot, ServiceError> {
        Ok(snapshot.clone())
    }
    fn home_cached(&self) -> Result<crate::home::HomeCache, ServiceError> {
        Ok(Default::default())
    }
    fn home_health(&self, _cancel: Cancellation) -> Vec<crate::home::ProviderHealth> {
        Vec::new()
    }
    fn home_refresh(
        &self,
        _include_gitlab: bool,
        _cancel: Cancellation,
    ) -> Result<crate::home::HomeCache, ServiceError> {
        Ok(Default::default())
    }
    fn home_repo_prs(
        &self,
        _provider: &ProviderId,
        _slug: &str,
        _cancel: Cancellation,
    ) -> Result<Vec<crate::home::RemotePrSummary>, ServiceError> {
        Ok(Vec::new())
    }
    fn home_pr_briefing(
        &self,
        _provider: &ProviderId,
        _slug: &str,
        _number: u64,
        _cancel: Cancellation,
    ) -> Result<crate::home::RemotePrBriefing, ServiceError> {
        Err("PR briefing is unavailable".into())
    }
    fn home_local_summary(
        &self,
        path: &std::path::Path,
        _cancel: Cancellation,
    ) -> crate::home::LocalRepoSummary {
        crate::home::LocalRepoSummary {
            path: path.to_path_buf(),
            branch: String::new(),
            dirty_count: 0,
            staged_count: 0,
            ahead_count: 0,
            changed_files: Vec::new(),
            error: Some("Local Git is unavailable".into()),
        }
    }
    fn home_check_freshness(
        &self,
        _sessions: &[RecentSession],
        _cancel: Cancellation,
    ) -> Vec<crate::home::UpstreamFreshness> {
        Vec::new()
    }
}
