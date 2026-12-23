use crate::{
    annotation::{Anchor, Annotation, Severity},
    domain::{FileId, Side, Snapshot, SourcePoint, ThreadComment},
    patch::{RowKind, SideRows},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

pub mod description;
mod suggestions;
pub use suggestions::{Replacement, ThreadPart};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Overview {
    /// An installed desktop review can finish its SHA-bound checks after
    /// verification. This slot belongs to one capture, never a cache key.
    #[serde(skip)]
    pub pending_checks: Option<std::sync::Arc<PendingChecks>>,
    /// Only an explicit PUBLIC response permits showing an excerpt before a live open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub github_public: bool,
    pub description: Option<String>,
    /// Username of whoever created the merge or pull request.
    #[serde(default)]
    pub author: Option<String>,
    /// The review verdict when the snapshot was taken, if any reviewer ruled.
    #[serde(default)]
    pub decision: Option<ReviewDecision>,
    pub checks: Vec<Check>,
    /// GitHub and GitLab read checks separately from other review metadata.
    /// Older snapshots and sources without that read leave this unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_collection: Option<CheckCollection>,
    pub notices: Vec<ReviewNotice>,
    pub captured_at: Option<u64>,
    pub conversation: Vec<ConversationComment>,
    /// A compare's release tags in range order, each with what changed since the one before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub releases: Vec<Release>,
    /// Head-side lines per path, attributed to the releases that last changed them. Filled one
    /// file at a time as files are shown; `None` where the blame could not be read, which is
    /// kept for this session only, so a later one reads it again.
    #[serde(
        default,
        skip_serializing_if = "BlameRead::is_empty",
        serialize_with = "read_blame"
    )]
    pub blame: BlameRead,
    /// A local compare's commits. Absent for every other source, and for staged and working-tree
    /// reviews, which have no commit range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commits: Option<crate::commits::CommitList>,
    /// Agent sessions behind the reviewed commits. Only Entire reviews carry them; reviews
    /// saved before this field existed keep their session lines in `notices` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<AgentSessions>,
    /// The parent Trail of an Entire Change, when the reader could see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trail: Option<crate::trail::TrailIntent>,
    /// Reviewer states from an Entire Change. `None` where the source gave none,
    /// including reviews saved before diffz read them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewers: Option<Vec<crate::trail::Reviewer>>,
}

/// One completion per capture. A listener never blocks a thread or keeps the
/// review patch alive while a check provider responds.
#[derive(Debug, Default)]
pub struct PendingChecks {
    capture: std::sync::OnceLock<i64>,
    result: std::sync::OnceLock<Overview>,
    ready: event_listener::Event,
}

impl PendingChecks {
    /// Distinguish overlapping reads of the same snapshot. Only the live
    /// process holding the store's writer lock can complete a read.
    pub fn capture_id(&self) -> i64 {
        use std::sync::atomic::{AtomicI64, Ordering};
        static NEXT: AtomicI64 = AtomicI64::new(1);
        *self
            .capture
            .get_or_init(|| NEXT.fetch_add(1, Ordering::Relaxed))
    }

    pub fn finish(&self, result: Overview) {
        if self.result.set(result).is_ok() {
            self.ready.notify(usize::MAX);
        }
    }

    pub fn get(&self) -> Option<&Overview> {
        self.result.get()
    }

    pub fn into_inner(self) -> Option<Overview> {
        self.result.into_inner()
    }

    pub async fn wait(&self) {
        let listener = self.ready.listen();
        if self.get().is_none() {
            listener.await;
        }
    }
}

impl Overview {
    /// While pending, no old results or "no checks" count may be shown.
    pub fn check_results(&self) -> Option<&Self> {
        match &self.pending_checks {
            Some(slot) => slot.get(),
            None => Some(self),
        }
    }

    /// Preserve the original on-disk representation. Resolve only the overview,
    /// never clone the patch or wait for network I/O inside a store operation.
    pub(crate) fn serialize_snapshot<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let Some(result) = self.pending_checks.as_ref().and_then(|slot| slot.get()) else {
            return self.serialize(serializer);
        };
        let mut complete = self.clone();
        complete.pending_checks = None;
        complete.checks.clone_from(&result.checks);
        complete.notices.clone_from(&result.notices);
        complete.check_collection = result.check_collection;
        complete.serialize(serializer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckCollection {
    Complete,
    /// At least one check read failed. Keep any rows from successful reads.
    Incomplete,
}

/// Only the reader knows whether a notice reports a failure. Keep facts in
/// the original string format so every older notice stays neutral.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewNotice {
    Error(String),
    #[serde(untagged)]
    Fact(String),
}

impl ReviewNotice {
    pub fn text(&self) -> &str {
        match self {
            Self::Error(text) | Self::Fact(text) => text,
        }
    }
}

/// Session metadata for the reviewed commit range. Saved reviews are plain text, so this
/// never holds a prompt, a display name (which can fall back to the prompt) or a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSessions {
    pub coverage: SessionCoverage,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<AgentSession>,
    /// Entire's own page for the Change, where the full session records live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}
/// One session, with display text already sanitized by the adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSession {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<String>,
}
/// How much of the range's session history the rows cover. A complete result with no rows
/// is the only state that reads as empty, and even that does not rule out unrecorded work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionCoverage {
    Complete,
    /// Entire has further pages; only the first is read.
    More,
    /// History is still indexing, storage is missing, or some rows could not be read.
    Incomplete,
    /// A state written by a newer release reads as unavailable rather than failing the load.
    #[serde(other)]
    Unavailable,
}
impl AgentSessions {
    /// The line above the list that says how far the rows can be trusted.
    pub fn coverage_line(&self) -> String {
        match self.coverage {
            SessionCoverage::Complete if self.rows.is_empty() => {
                "Entire reports no indexed sessions for this range. This does not rule out unrecorded work.".into()
            }
            SessionCoverage::Complete => "All indexed sessions for this range".into(),
            SessionCoverage::More => format!("More sessions exist; showing {}", self.rows.len()),
            SessionCoverage::Incomplete => "Session history is incomplete".into(),
            SessionCoverage::Unavailable => "Session metadata is unavailable".into(),
        }
    }
}
impl AgentSession {
    /// The leading characters of the ID, enough to tell sessions apart in a list.
    pub fn short_id(&self) -> String {
        const SHOWN: usize = 12;
        if self.id.chars().count() <= SHOWN {
            return self.id.clone();
        }
        let mut short: String = self.id.chars().take(SHOWN).collect();
        short.push('…');
        short
    }
}
/// How much of a Change's checkpoint list could be read. Only `Available` permits
/// interpreting an empty list; accessible storage with no rows is still not proof
/// that no agent work happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckpointStatus {
    Available {
        capped_at: Option<usize>,
        commits_capped_at: Option<usize>,
    },
    Inaccessible,
    Unavailable(String),
}

/// One checkpoint linked to a commit in the reviewed range. Display-only and held
/// in memory: it never carries a prompt, summary, transcript or arbitrary payload,
/// and is never written to a saved Snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointRow {
    pub id: String,
    pub agent: Option<String>,
    pub created_at: Option<String>,
    pub commit: String,
    /// Bounded, sanitized repo-relative paths touched by this checkpoint.
    pub files: Vec<String>,
    pub session_count: Option<u32>,
}

/// Display metadata from the pinned commit range, kept only while the review is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointCommit {
    pub sha: String,
    pub subject: Option<String>,
}

/// The bounded result of an on-demand checkpoint read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointReport {
    pub status: CheckpointStatus,
    /// In provider order, including commits with no listed checkpoint.
    pub commits: Vec<CheckpointCommit>,
    pub rows: Vec<CheckpointRow>,
}

impl CheckpointReport {
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            status: CheckpointStatus::Unavailable(reason.into()),
            commits: vec![],
            rows: vec![],
        }
    }

    pub fn inaccessible() -> Self {
        Self {
            status: CheckpointStatus::Inaccessible,
            commits: vec![],
            rows: vec![],
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(self.status, CheckpointStatus::Available { .. })
    }

    pub fn status_line(&self) -> Option<String> {
        match &self.status {
            CheckpointStatus::Inaccessible => {
                Some("Checkpoint storage is not accessible to you.".into())
            }
            CheckpointStatus::Unavailable(_) => Some("Checkpoints unavailable".into()),
            CheckpointStatus::Available {
                capped_at,
                commits_capped_at,
            } => {
                let mut lines = Vec::new();
                if let Some(n) = capped_at {
                    lines.push(format!("Result capped at {n}"));
                }
                if let Some(n) = commits_capped_at {
                    lines.push(format!("Commit range capped at {n}"));
                }
                if !lines.is_empty() {
                    return Some(lines.join("; "));
                }
                if self.rows.is_empty() {
                    Some(
                        "Entire reports no checkpoints for these commits. This does not rule out unrecorded work."
                            .into(),
                    )
                } else {
                    None
                }
            }
        }
    }

    /// Distinct files touched by listed checkpoints that are outside the diff.
    pub fn files_outside_diff(&self, diff_paths: &HashSet<&str>) -> Vec<String> {
        self.collect_files(|path| !diff_paths.contains(path))
    }

    fn collect_files(&self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        const REPORT_FILE_LIMIT: usize = 256;
        let mut files = std::collections::BTreeSet::new();
        for row in &self.rows {
            for path in &row.files {
                if keep(path) {
                    files.insert(path.clone());
                    if files.len() >= REPORT_FILE_LIMIT {
                        return files.into_iter().collect();
                    }
                }
            }
        }
        files.into_iter().collect()
    }

    /// File-level annotations for diff files touched by listed checkpoints. Only a
    /// complete `Available` report produces any; failed or inaccessible reads never
    /// mark files as untouched or unrecorded.
    pub fn file_annotations(&self, snapshot: &Snapshot) -> Vec<Annotation> {
        if !self.is_complete() {
            return vec![];
        }
        let displayed: HashSet<String> = snapshot
            .patch
            .files
            .iter()
            .map(|file| file.display_path())
            .collect();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for row in &self.rows {
            for path in &row.files {
                if !displayed.contains(path) || !seen.insert(path.as_str()) {
                    continue;
                }
                out.push(Annotation {
                    anchor: Anchor::File { path: path.clone() },
                    severity: Severity::Note,
                    title: CHECKPOINT_ANNOTATION_TITLE.into(),
                    body: None,
                    source: crate::discussion::SOURCE.into(),
                });
            }
        }
        out
    }
}

/// Title used for the file-level note attached by checkpoint reports.
pub const CHECKPOINT_ANNOTATION_TITLE: &str = "Touched by an agent session";

/// Whether `annotation` is the file-level note checkpoint reports attach to a
/// touched diff file. These notes drive the tree/diff session badge and stay out
/// of the Annotations tab count and list.
pub fn is_checkpoint_annotation(annotation: &Annotation) -> bool {
    annotation.source == crate::discussion::SOURCE
        && annotation.severity == Severity::Note
        && matches!(annotation.anchor, Anchor::File { .. })
        && annotation.title == CHECKPOINT_ANNOTATION_TITLE
}

/// Per path, the attributed head lines, or `None` where the blame could not be read.
pub type BlameRead = std::collections::BTreeMap<String, Option<Vec<Blamed>>>;
/// A blame range's release index is meaningful only for this exact release list.
pub fn releases_key(releases: &[Release]) -> String {
    let bytes = serde_json::to_vec(releases).expect("release metadata is serializable");
    crate::domain::digest(&[b"releases-v1", &bytes])
}
fn read_blame<S: serde::Serializer>(blame: &BlameRead, s: S) -> Result<S::Ok, S::Error> {
    s.collect_map(blame.iter().filter(|(_, b)| b.is_some()))
}
/// One step of a compare: from the previous release (or the merge base) to `commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// `None` for the untagged commits after the last tag, up to the compare's head.
    pub tag: Option<String>,
    pub commit: String,
    /// Commit date of `commit`, RFC 3339.
    pub date: Option<String>,
    pub commits: u64,
    pub files: Vec<ReleaseFile>,
    /// Body of the provider's release for this tag, if one exists.
    pub notes: Option<String>,
    pub url: Option<String>,
    /// Every commit this step adds, merged branches included, so blamed lines find their release.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shas: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseFile {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
    /// The path this release renamed the file from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
}
/// Head lines `start..=end`, last changed by `commit`, which release `release` added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blamed {
    pub start: u32,
    pub end: u32,
    pub release: usize,
    pub commit: String,
}
impl Release {
    /// The tag, or `head` for the untagged tail.
    pub fn name<'a>(&'a self, head: &'a str) -> &'a str {
        self.tag.as_deref().unwrap_or(head)
    }
}
/// For each path at the head, the indexes of the releases that touched it, oldest first.
/// A file renamed inside the range is found under its head path in the releases before the rename.
pub fn releases_by_path(releases: &[Release]) -> std::collections::HashMap<&str, Vec<usize>> {
    let mut paths: std::collections::HashMap<&str, Vec<usize>> = Default::default();
    // Newest first, each earlier name maps to the name the file has at the head.
    let mut renamed: std::collections::HashMap<&str, &str> = Default::default();
    for (i, r) in releases.iter().enumerate().rev() {
        for f in &r.files {
            let head = renamed.get(f.path.as_str()).copied().unwrap_or(&f.path);
            paths.entry(head).or_default().push(i);
            if let Some(previous) = &f.previous {
                renamed.insert(previous, head);
            }
        }
    }
    for touched in paths.values_mut() {
        touched.sort_unstable();
        touched.dedup();
    }
    paths
}
/// Keeps the blamed `(first line, last line, commit)` ranges whose commit one of `releases`
/// added. Lines last changed before the range, the unchanged context, are left out.
pub fn attribute(releases: &[Release], ranges: &[(u32, u32, String)]) -> Vec<Blamed> {
    let release: std::collections::HashMap<&str, usize> = releases
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.shas.iter().map(move |sha| (sha.as_str(), i)))
        .collect();
    let mut found: Vec<Blamed> = ranges
        .iter()
        .filter_map(|(start, end, commit)| {
            Some(Blamed {
                start: *start,
                end: *end,
                release: *release.get(commit.as_str())?,
                commit: commit.clone(),
            })
        })
        .collect();
    found.sort_unstable_by_key(|b| b.start);
    found
}
/// Opens the one warning that names every file whose blame could not be read.
pub const UNBLAMED: &str = "Release attribution is unavailable for";
/// Whether this comparison can attribute additions to releases.
pub fn needs_blame(overview: &Overview, path: &str) -> bool {
    overview.releases.len() >= 2
        && overview.releases.iter().any(|r| !r.shas.is_empty())
        && !overview.blame.contains_key(path)
}

/// Head lines `first..=last` around `file`'s added lines, while a compare of two releases or
/// more has not yet read that file's blame. Files without added lines need none, and neither
/// do releases saved before they carried their commits, since no line could be attributed.
pub fn blame_span(overview: &Overview, file: &crate::patch::FileChange) -> Option<(u32, u32)> {
    if !needs_blame(overview, &file.display_path()) {
        return None;
    }
    file.hunks
        .iter()
        .flat_map(|h| h.rows.iter())
        .filter(|r| r.kind == crate::patch::RowKind::Added)
        .filter_map(|r| r.new_line())
        .fold(None, |span, n| {
            Some(span.map_or((n, n), |(first, last): (u32, u32)| {
                (first.min(n), last.max(n))
            }))
        })
}
/// `from` with `found` laid over its blame. It copies the snapshot, so it belongs off the UI thread.
pub fn with_blame(from: &crate::domain::Snapshot, found: BlameRead) -> crate::domain::Snapshot {
    let mut s = from.clone();
    s.overview.blame.extend(found);
    s
}
/// Whether blame read from `from` may still be laid over `current`: only while `current` is
/// `from` itself. A reload replaces it even under the same id, and may number the releases anew.
pub fn blame_applies(
    current: &std::sync::Arc<crate::domain::Snapshot>,
    from: &std::sync::Arc<crate::domain::Snapshot>,
) -> bool {
    std::sync::Arc::ptr_eq(current, from)
}
impl Overview {
    /// Names the files whose blame could not be read, if any.
    pub fn unblamed_warning(&self) -> Option<String> {
        unblamed_warning(&self.blame)
    }
    /// The blamed range holding head line `line` of `path`, once that file's blame is read.
    pub fn blamed(&self, path: &str, line: u32) -> Option<&Blamed> {
        blamed(&self.blame, path, line)
    }
    /// The release an added row of `path` came from. Removed and unchanged rows have none:
    /// blame at the head cannot see a removal, and context predates the range.
    pub fn row_release(&self, path: &str, row: crate::patch::RowRef<'_>) -> Option<&Blamed> {
        row_release(&self.blame, path, row)
    }
}
/// Names files whose blame could not be read in the current session.
pub fn unblamed_warning(blame: &BlameRead) -> Option<String> {
    let failed: Vec<&str> = blame
        .iter()
        .filter(|(_, b)| b.is_none())
        .map(|(path, _)| path.as_str())
        .collect();
    let shown = failed
        .iter()
        .take(3)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    match failed.len() {
        0 => None,
        1 => Some(format!(
            "{UNBLAMED} {shown}: its blame could not be read, so its lines show no release."
        )),
        n => Some(format!(
            "{UNBLAMED} {n} files whose blame could not be read, so their lines show no release: {shown}{}.",
            if n > 3 { ", …" } else { "" }
        )),
    }
}
/// The blamed range holding head line `line` of `path`.
pub fn blamed<'a>(blame: &'a BlameRead, path: &str, line: u32) -> Option<&'a Blamed> {
    let ranges = blame.get(path)?.as_deref()?;
    let at = ranges.partition_point(|b| b.end < line);
    ranges.get(at).filter(|b| b.start <= line)
}
/// The release an added row of `path` came from.
pub fn row_release<'a>(
    blame: &'a BlameRead,
    path: &str,
    row: crate::patch::RowRef<'_>,
) -> Option<&'a Blamed> {
    if row.kind != crate::patch::RowKind::Added {
        return None;
    }
    blamed(blame, path, row.new_line()?)
}
/// What can be said of a removed line, given the names of the releases that touched its file.
pub fn removed_in(names: &[&str]) -> String {
    match names {
        [] => "Removed in this range".into(),
        [one] => format!("Removed in {one}"),
        [first, .., last] if names.len() > 4 => format!(
            "Removed in one of {} releases, {first} to {last}",
            names.len()
        ),
        many => format!("Removed in one of: {}", many.join(", ")),
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
}
impl ReviewDecision {
    pub fn label(self) -> &'static str {
        match self {
            ReviewDecision::Approved => "approved",
            ReviewDecision::ChangesRequested => "changes requested",
        }
    }
}
/// Computes a verdict from provider events reported as `(reviewer, state)` pairs in arrival order.
/// Each reviewer contributes only their latest APPROVED, CHANGES_REQUESTED, or DISMISSED state.
/// COMMENTED and PENDING are ignored; one active change request outweighs every approval.
pub fn review_decision<'a>(
    reviews: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<ReviewDecision> {
    let mut latest = std::collections::BTreeMap::new();
    for (user, state) in reviews {
        if matches!(state, "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED") {
            latest.insert(user, state);
        }
    }
    if latest.values().any(|s| *s == "CHANGES_REQUESTED") {
        Some(ReviewDecision::ChangesRequested)
    } else if latest.values().any(|s| *s == "APPROVED") {
        Some(ReviewDecision::Approved)
    } else {
        None
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub kind: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub url: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationComment {
    pub id: u64,
    pub author: String,
    pub body: String,
    /// Creation timestamp from the provider, RFC 3339. Snapshots made before this field existed leave it empty.
    #[serde(default)]
    pub created_at: Option<String>,
}
/// Converts `2026-09-04T14:22:31Z` to `2026-09-04 14:22` (UTC). Other input is returned unchanged.
pub fn short_timestamp(rfc3339: &str) -> String {
    let Some(prefix) = rfc3339.get(0..16) else {
        return rfc3339.to_owned();
    };
    let b = prefix.as_bytes();
    let digits = |range: Range<usize>| {
        b.get(range)
            .is_some_and(|bytes| bytes.iter().all(u8::is_ascii_digit))
    };
    if b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && digits(11..13)
        && digits(14..16)
    {
        format!("{} {}", &prefix[..10], &prefix[11..16])
    } else {
        rfc3339.to_owned()
    }
}
/// Counts root threads with `id == root_id`. Comments whose `id != root_id` are replies and do not affect path totals.
pub fn thread_counts(comments: &[ThreadComment]) -> std::collections::BTreeMap<String, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for c in comments {
        if c.id == c.root_id {
            *counts.entry(c.path.clone()).or_insert(0) += 1;
        }
    }
    counts
}
/// Count a file once, even if several commits touched it. Ignore stale view keys.
pub fn reviewed_progress<'a>(
    viewed: &std::collections::BTreeMap<String, bool>,
    files: impl IntoIterator<Item = &'a String>,
) -> (usize, usize) {
    let files: std::collections::HashSet<_> = files.into_iter().collect();
    let reviewed = files
        .iter()
        .filter(|id| viewed.get(**id) == Some(&true))
        .count();
    (reviewed, files.len())
}
/// Use this field solely for display; retain the unmodified provider body separately for export and identity.
pub fn visible_markdown(body: &str) -> String {
    let Ok(root) = markdown::to_mdast(body, &markdown::ParseOptions::gfm()) else {
        return "Markdown preview unavailable".into();
    };
    shared_text(body, &root, |_, text, out| out.push_str(text))
        .map_or_else(|| "Markdown preview unavailable".into(), |s| s.text)
}

/// Short, plain prose for a review sidebar or a collapsed conversation.
/// Never truncate the input inside a hidden comment or a code block.
pub fn review_summary(body: &str, limit: usize) -> Option<String> {
    use markdown::mdast::Node;
    if body.len() > 16 * 1024 || body.trim().is_empty() {
        return None;
    }
    // Keep images as non-text nodes. The rendered Markdown fallback would
    // turn a leading badge into the first paragraph of the review.
    let options = markdown::ParseOptions::gfm();
    let mut root = markdown::to_mdast(body, &options).ok()?;
    let code = code_ranges(&root)?;
    let comments = comment_ranges(body, &code);
    if !comments.is_empty() {
        let references = description::shared_references(body, &root, &comments)?;
        let (visible, _) = visible_with(
            body,
            &code,
            &comments,
            Projection::Description(&mut |at, out| {
                let (end, text) = references.get(&at)?;
                out.push_str(text);
                Some(*end)
            }),
        );
        root = markdown::to_mdast(&visible, &options).ok()?;
    }
    fn prose(node: &Node, text: &mut String) {
        match node {
            Node::Text(t) => text.push_str(&t.value),
            Node::InlineCode(c) => text.push_str(&c.value),
            Node::Break(_) => text.push(' '),
            Node::List(_) | Node::ListItem(_) | Node::Blockquote(_) => {
                for child in node.children().unwrap() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    prose(child, text);
                }
            }
            _ => {
                if let Some(children) = node.children() {
                    for child in children {
                        prose(child, text);
                    }
                }
            }
        }
    }
    let blocks = root.children()?;
    let mut text = String::new();
    for block in blocks
        .iter()
        .filter(|b| matches!(b, Node::Paragraph(_)))
        .chain(
            blocks
                .iter()
                .filter(|b| matches!(b, Node::List(_) | Node::Blockquote(_))),
        )
        .chain(blocks.iter().filter(|b| matches!(b, Node::Heading(_))))
    {
        text.clear();
        prose(block, &mut text);
        if !text.trim().is_empty() {
            let mut chars = text
                .split_whitespace()
                .flat_map(|word| std::iter::once(' ').chain(word.chars()))
                .skip(1);
            let mut summary: String = chars.by_ref().take(limit).collect();
            if chars.next().is_some() {
                summary.push('…');
            }
            return Some(summary);
        }
    }
    None
}

struct SharedText {
    text: String,
    references_resolved: bool,
}

fn shared_text(
    body: &str,
    root: &markdown::mdast::Node,
    render_code: impl FnMut(usize, &str, &mut String),
) -> Option<SharedText> {
    let code = code_ranges(root)?;
    let comments = comment_ranges(body, &code);
    let references = description::shared_references(body, root, &comments)?;
    let (visible, kept) = visible_with(body, &code, &comments, Projection::Shared(references));
    Some(SharedText {
        text: finish_text(visible, kept, render_code),
        references_resolved: !comments.is_empty(),
    })
}

// An incomplete comment can hide later blocks, even code and link definitions.
fn comment_ranges(body: &str, code: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut comments = vec![];
    let mut end = 0;
    for (at, _) in body.match_indices('<') {
        if at < end {
            continue;
        }
        let i = code.partition_point(|r| r.end <= at);
        if code.get(i).is_some_and(|r| r.contains(&at)) {
            continue;
        }
        if !body[at..].starts_with("<!--") {
            if let Some(len) = description::html::tag_len(&body[at..]) {
                end = at + len;
            }
            continue;
        }
        end = body[at + 4..]
            .find("-->")
            .map_or(body.len(), |i| at + 4 + i + 3);
        comments.push(at..end);
    }
    comments
}

// A structured projection handles images at original, visible positions only.
type Project<'a> = dyn FnMut(usize, &mut String) -> Option<usize> + 'a;
enum Projection<'a> {
    Shared(std::collections::BTreeMap<usize, (usize, String)>),
    Description(&'a mut Project<'a>),
}

fn visible_with(
    body: &str,
    code: &[Range<usize>],
    comments: &[Range<usize>],
    mut project: Projection<'_>,
) -> (String, Vec<(usize, Range<usize>)>) {
    let shared = matches!(project, Projection::Shared(_));
    let mut visible = String::with_capacity(body.len());
    let mut kept_code = Vec::new();
    let (mut at, mut line_end, mut next_code) = (0, 0, 0);
    let mut comments = comments.iter().peekable();
    let mut comment_gap = false;
    while at < body.len() {
        while next_code < code.len() && code[next_code].end <= at {
            next_code += 1;
        }
        while comments.peek().is_some_and(|r| r.end <= at) {
            comments.next();
        }
        if let Some(comment) = comments.next_if(|r| r.contains(&at)) {
            at = comment.end;
            comment_gap = true;
            continue;
        }
        if code.get(next_code).is_some_and(|range| range.start == at) {
            let range = &code[next_code];
            let text = &body[range.clone()];
            separate_code_delimiters(&mut visible, text, comment_gap);
            let start = visible.len();
            visible.push_str(text);
            if shared {
                kept_code.push((at, start..visible.len()));
            }
            comment_gap = false;
            at = range.end;
            continue;
        }
        if at >= line_end {
            line_end = body[at..].find('\n').map_or(body.len(), |i| at + i + 1);
        }
        let rest = &body[at..line_end];
        if shared
            && rest
                .get(..4)
                .is_some_and(|s| s.eq_ignore_ascii_case("<img"))
        {
            if let Some(len) = description::html::tag_len(&body[at..]) {
                visible.push_str("[image]");
                comment_gap = false;
                at += len;
            } else {
                at = line_end;
            }
        } else {
            separate_code_delimiters(&mut visible, rest, comment_gap);
            // A hidden gap can expose either delimiter of a link or image.
            if comment_gap
                && ((visible.ends_with(['!', ']']) && rest.starts_with(description::UNAVAILABLE))
                    || (visible.ends_with(description::UNAVAILABLE)
                        && rest.starts_with(['(', '[', ':'])))
            {
                visible.push(' ');
            } else if comment_gap && !shared {
                // A removed comment must not join the two halves of an image opener.
                if visible.ends_with('!') && rest.starts_with('[') {
                    visible.push_str("<!---->");
                } else if let Some((i, _)) = visible
                    .char_indices()
                    .rev()
                    .take(3)
                    .find(|&(_, c)| c == '<')
                    && "<img".starts_with(&visible[i..].to_ascii_lowercase())
                {
                    visible.replace_range(i..i + 1, "&lt;");
                }
            }
            // Record link positions only after separating joined delimiters.
            let replacement = match &mut project {
                Projection::Description(replace) => replace(at, &mut visible),
                Projection::Shared(edits) => edits.get(&at).map(|(end, text)| {
                    visible.push_str(text);
                    *end
                }),
            };
            if let Some(end) = replacement {
                at = end;
            } else {
                let c = rest.chars().next().unwrap();
                visible.push(c);
                at += c.len_utf8();
            }
            comment_gap = false;
        }
    }

    (visible, kept_code)
}

fn finish_text(
    visible: String,
    kept_code: Vec<(usize, Range<usize>)>,
    mut render_code: impl FnMut(usize, &str, &mut String),
) -> String {
    // Comment removal can join `!` and `[` into an image opener. Keep the
    // existing final replacement, but use original code's output ranges so
    // preprocessing cannot reinterpret and then rewrite a literal example.
    let mut out = String::with_capacity(visible.len());
    let mut at = 0;
    for (source, range) in kept_code {
        out.push_str(&visible[at..range.start].replace("![", "[image: "));
        render_code(source, &visible[range.clone()], &mut out);
        at = range.end;
    }
    out.push_str(&visible[at..].replace("![", "[image: "));
    // Leading indentation and trailing spaces may belong to literal code.
    out
}

/// Preserve the boundary between code delimiters when hidden metadata vanishes.
/// An empty inline HTML comment renders nothing, unlike an inserted text space.
fn separate_code_delimiters(out: &mut String, next: &str, comment_gap: bool) {
    if comment_gap && out.ends_with('`') && next.starts_with('`') {
        out.push_str("<!---->");
    }
}

/// Byte ranges from the same Markdown parser the desktop renderer uses. Walking
/// the tree, rather than scanning fences, also covers code nested in lists/quotes.
fn code_ranges(root: &markdown::mdast::Node) -> Option<Vec<Range<usize>>> {
    use markdown::mdast::Node;
    let mut pending = vec![root];
    let mut ranges = Vec::new();
    while let Some(node) = pending.pop() {
        if matches!(node, Node::Code(_) | Node::InlineCode(_)) {
            let position = node.position()?;
            ranges.push(position.start.offset..position.end.offset);
        } else if let Some(children) = node.children() {
            pending.extend(children);
        }
    }
    ranges.sort_unstable_by_key(|range| range.start);
    Some(ranges)
}
pub use crate::scroll::BoundaryScroll;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadLocation {
    Line(crate::domain::SourcePoint),
    File(crate::domain::SourcePoint),
    Outdated,
}

fn verified_comparison(snapshot: &crate::domain::Snapshot, comment: &ThreadComment) -> bool {
    use crate::domain::{ProviderId, same_object_id};
    let Some(remote) = &snapshot.remote else {
        return comment.commit_id.is_empty();
    };
    if !same_object_id(&comment.commit_id, &remote.head) {
        return false;
    }
    if remote.provider == ProviderId::GITLAB {
        return comment.gitlab_refs.as_ref().is_some_and(|refs| {
            same_object_id(&refs.base_sha, &remote.comparison_base)
                && same_object_id(&refs.start_sha, &remote.target_tip)
        });
    }
    remote.provider.is_github()
}

pub fn thread_location(snapshot: &Snapshot, comment: &ThreadComment) -> ThreadLocation {
    resolve(snapshot, comment, &mut HashMap::new(), &mut None)
}

fn resolve(
    snapshot: &Snapshot,
    comment: &ThreadComment,
    validated: &mut HashMap<(usize, usize, Side), Option<SideRows>>,
    end_kind: &mut Option<RowKind>,
) -> ThreadLocation {
    let Some(side) = comment.side else {
        return ThreadLocation::Outdated;
    };
    if !verified_comparison(snapshot, comment)
        || comment.start_side != comment.start_line.map(|_| side)
        || comment
            .start_line
            .is_some_and(|n| n == 0 || comment.line.is_none_or(|end| n > end))
    {
        return ThreadLocation::Outdated;
    }
    let line = comment.line.filter(|_| comment.file_level != Some(true));
    // GitHub addresses both sides by the path in the file list. GitLab
    // positions carry the corresponding side's path, including on renames.
    let listed = line.is_none()
        || snapshot
            .remote
            .as_ref()
            .is_some_and(|r| r.provider.is_github());
    let other = match side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    };
    let mut files = snapshot.patch.files.iter().enumerate().filter(|(_, file)| {
        if let Some(path) = comment
            .gitlab_refs
            .as_ref()
            .and_then(|r| r.other_path.as_ref())
        {
            // GitLab repeats the listed path on the absent side of an add/delete.
            let expected = match other {
                Side::Left => &file.old_path,
                Side::Right => &file.new_path,
            };
            if expected.as_ref().unwrap_or_else(|| file.path()).bytes() != path.as_bytes() {
                return false;
            }
        }
        if listed {
            return file.path().bytes() == comment.path.as_bytes();
        }
        let path = match side {
            Side::Left => &file.old_path,
            Side::Right => &file.new_path,
        };
        path.as_ref()
            .is_some_and(|p| p.bytes() == comment.path.as_bytes())
    });
    let Some((index, file)) = files.next() else {
        return ThreadLocation::Outdated;
    };
    if files.next().is_some() {
        return ThreadLocation::Outdated;
    }
    if let Some(line) = line {
        let Some(hunk) = file.range_hunk(side, comment.start_line.unwrap_or(line), line) else {
            return ThreadLocation::Outdated;
        };
        let mut offset = |side, line| {
            validated
                .entry((index, hunk, side))
                .or_insert_with(|| SideRows::index(&file.hunks[hunk], side))
                .as_ref()?
                .offset(line)
        };
        let Some(end) = offset(side, line) else {
            return ThreadLocation::Outdated;
        };
        if let Some(refs) = &comment.gitlab_refs {
            use crate::domain::{GitlabRefs, ProviderId};
            let rows = &file.hunks[hunk].rows;
            let start = if let Some(start) = refs.removed_start_line {
                if snapshot
                    .remote
                    .as_ref()
                    .is_none_or(|r| r.provider != ProviderId::GITLAB)
                    || side != Side::Right
                    || refs.other_path.is_none()
                    || comment.start_line.is_some()
                    || refs.other_start_line.is_some()
                    || rows.at(end).kind != RowKind::Added
                    || file.range_hunk(Side::Left, start, start) != Some(hunk)
                {
                    return ThreadLocation::Outdated;
                }
                // Old and new numbers are incomparable. Only physical offsets
                // in one verified hunk establish direction and distance.
                let Some(i) = offset(Side::Left, start) else {
                    return ThreadLocation::Outdated;
                };
                if i >= end || end - i > 10_000 || rows.at(i).kind != RowKind::Removed {
                    return ThreadLocation::Outdated;
                }
                Some(i)
            } else {
                comment.start_line.and_then(|n| offset(side, n))
            };
            // Two coordinates assert a single context row, not two independent
            // in-range lines (even adjacent removal/addition rows can share a number).
            for (here, there, code) in [
                (Some(end), refs.other_line, &refs.line_code),
                (start, refs.other_start_line, &refs.start_line_code),
            ] {
                if there.is_none() && code.is_none() {
                    continue;
                }
                let Some(i) = here else {
                    return ThreadLocation::Outdated;
                };
                let row = rows.at(i);
                if code
                    .as_ref()
                    .is_some_and(|code| !GitlabRefs::matches_code(file.path().bytes(), row, code))
                    || there.is_some_and(|n| {
                        file.range_hunk(other, n, n) != Some(hunk)
                            || offset(other, n) != Some(i)
                            || row.kind != RowKind::Context
                    })
                {
                    return ThreadLocation::Outdated;
                }
            }
        }
        *end_kind = Some(file.hunks[hunk].rows.at(end).kind);
        return ThreadLocation::Line(SourcePoint {
            snapshot: snapshot.id.clone(),
            file: file.id.clone(),
            side,
            line,
            byte_column: 0,
        });
    }
    if side != Side::Right
        || !comment.file_level.unwrap_or(comment.line.is_none())
        || comment.gitlab_refs.as_ref().is_some_and(|r| {
            r.other_line.is_some()
                || r.removed_start_line.is_some()
                || r.other_start_line.is_some()
                || r.line_code.is_some()
                || r.start_line_code.is_some()
        })
        || comment.start_line.is_some()
    {
        return ThreadLocation::Outdated;
    }
    ThreadLocation::File(crate::domain::SourcePoint {
        snapshot: snapshot.id.clone(),
        file: file.id.clone(),
        side,
        line: 0,
        byte_column: 0,
    })
}

/// Built once per comment load, including refreshes that keep the patch ID.
/// A reply cannot move its root or make an outdated thread look current.
pub struct ThreadIndex {
    by_root: HashMap<u64, usize>,
    groups: Vec<ThreadGroup>,
    bodies: Vec<std::sync::OnceLock<Vec<ThreadPart>>>,
    counts: std::sync::Arc<HashMap<String, usize>>,
}

/// Indices in the loaded comment list, never in the snapshot identity.
pub struct ThreadGroup {
    pub root: usize,
    pub messages: Vec<usize>,
    location: ThreadLocation,
    /// Patch row kind at the verified root endpoint. A missing new coordinate
    /// alone does not prove a deletion.
    end_kind: Option<RowKind>,
    /// An explicit line thread remains one even when its location is stale.
    pub line_thread: bool,
    /// Neither an orphan reply nor competing roots prove a replacement range.
    pub unique_root: bool,
    suggestions: std::sync::OnceLock<usize>,
}

impl ThreadIndex {
    pub fn new(snapshot: &Snapshot) -> Self {
        let mut validated = HashMap::new();
        let mut by_root = HashMap::new();
        let mut groups = Vec::new();
        for (i, c) in snapshot.comments.iter().enumerate() {
            let index = *by_root.entry(c.root_id).or_insert_with(|| {
                groups.push(ThreadGroup {
                    root: i,
                    messages: vec![],
                    location: ThreadLocation::Outdated,
                    end_kind: None,
                    line_thread: false,
                    unique_root: false,
                    suggestions: Default::default(),
                });
                groups.len() - 1
            });
            let group = &mut groups[index];
            group.messages.push(i);
            if c.id == c.root_id {
                group.root = i;
                group.location = resolve(snapshot, c, &mut validated, &mut group.end_kind);
            }
        }
        for group in &mut groups {
            let root = &snapshot.comments[group.root];
            group.line_thread = !root
                .file_level
                .unwrap_or(root.line.is_none() && root.start_line.is_none());
            group.unique_root = group
                .messages
                .iter()
                .filter(|&&i| snapshot.comments[i].id == root.root_id)
                .count()
                == 1;
        }
        let counts = Self::file_counts(snapshot, &groups).into();
        Self {
            by_root,
            groups,
            bodies: (0..snapshot.comments.len())
                .map(|_| Default::default())
                .collect(),
            counts,
        }
    }

    pub fn counts(&self) -> std::sync::Arc<HashMap<String, usize>> {
        self.counts.clone()
    }

    /// Count a verified old-path thread on the file it opens. Unplaced
    /// threads still count under their original path, without guessing a move.
    fn file_counts(snapshot: &Snapshot, groups: &[ThreadGroup]) -> HashMap<String, usize> {
        let mut counts = HashMap::new();
        for group in groups {
            let root = &snapshot.comments[group.root];
            if root.id != root.root_id {
                continue;
            }
            let path = match &group.location {
                ThreadLocation::File(p) | ThreadLocation::Line(p) if p.side == Side::Left => {
                    snapshot.file(&p.file).map(|f| f.display_path())
                }
                _ => None,
            };
            *counts
                .entry(path.unwrap_or_else(|| root.path.clone()))
                .or_default() += 1;
        }
        counts
    }

    pub fn groups(&self) -> &[ThreadGroup] {
        &self.groups
    }

    pub fn group(&self, root: u64) -> Option<&ThreadGroup> {
        self.by_root.get(&root).map(|i| &self.groups[*i])
    }

    pub fn location(&self, root: u64) -> ThreadLocation {
        self.group(root)
            .map(|g| g.location.clone())
            .unwrap_or(ThreadLocation::Outdated)
    }

    pub fn markers(&self, file: &FileId) -> std::collections::HashSet<(Side, u32)> {
        self.groups
            .iter()
            .filter_map(|group| match &group.location {
                ThreadLocation::Line(p) if &p.file == file => Some((p.side, p.line)),
                _ => None,
            })
            .collect()
    }

    pub fn roots_at(&self, snapshot: &Snapshot, point: &SourcePoint) -> Vec<u64> {
        if snapshot.id != point.snapshot {
            return vec![];
        }
        let Some(file) = snapshot.file(&point.file) else {
            return vec![];
        };
        let context = file
            .line(point.side, point.line)
            .filter(|r| r.kind == crate::patch::RowKind::Context);
        self.groups
            .iter()
            .filter_map(|group| {
                let c = snapshot.comments.get(group.root)?;
                let matches = match &group.location {
                    ThreadLocation::Line(p) if p.file == point.file => {
                        let n = if p.side == point.side {
                            point.line
                        } else {
                            context?.number(p.side)?
                        };
                        (c.start_line.unwrap_or(p.line)..=p.line).contains(&n)
                    }
                    ThreadLocation::File(p) => p == point,
                    _ => false,
                };
                matches.then_some(c.id)
            })
            .collect()
    }
}

pub fn thread_roots_at(snapshot: &Snapshot, point: &SourcePoint) -> Vec<u64> {
    ThreadIndex::new(snapshot).roots_at(snapshot, point)
}

#[cfg(test)]
mod tests {
    use super::short_timestamp;

    #[test]
    fn review_summary_skips_badges_and_uses_list_or_quote_prose() {
        for prefix in [
            "![logo](x)",
            "[![build](x)](y)",
            "<img src='z'>",
            "<!-- hidden -->\n![logo](x)",
        ] {
            assert_eq!(
                super::review_summary(&format!("{prefix}\n\nReal"), 100).as_deref(),
                Some("Real")
            );
        }
        assert_eq!(
            super::review_summary("## Changes\n\n- **Retry** once\n- Stop on 403", 100).as_deref(),
            Some("Retry once Stop on 403")
        );
        assert_eq!(
            super::review_summary("> See [this](url)", 100).as_deref(),
            Some("See this")
        );
        assert!(super::review_summary("![logo](x)\n\n<!-- hidden", 100).is_none());
    }

    #[test]
    fn review_summary_uses_visible_prose_and_omits_destinations() {
        let body =
            "## Why\n\n<!-- hidden -->\nUse **three** [attempts](https://example.com) for `send`.";
        assert_eq!(
            super::review_summary(body, 100).as_deref(),
            Some("Use three attempts for send.")
        );
        assert_eq!(super::review_summary("## Café", 3).as_deref(), Some("Caf…"));
        assert!(super::review_summary("<!-- internal -->", 100).is_none());
        assert!(super::review_summary(&"long".repeat(5000), 100).is_none());
    }

    #[test]
    fn short_timestamp_formats_rfc3339_and_keeps_unexpected_input_unchanged() {
        assert_eq!(short_timestamp("2026-09-04T14:22:31Z"), "2026-09-04 14:22");
        assert_eq!(
            short_timestamp("2026-11-08T10:15:00+00:00"),
            "2026-11-08 10:15"
        );
        for unchanged in [
            "2026-11-08T10:1é",
            "2026-11-08 10:15:00Z",
            "2026-1a-08T10:15:00Z",
            "not a timestamp",
            "",
        ] {
            assert_eq!(short_timestamp(unchanged), unchanged);
        }
    }
}
