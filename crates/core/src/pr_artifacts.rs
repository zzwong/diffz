//! Ephemeral GitHub Pull Request Artifact models and revision comparison.
//!
//! Artifacts are read on demand from GitHub's REST API and kept in memory only,
//! never persisted with the review snapshot. Revisions are keyed by
//! `(artifact_number, version)` while `commit_oid` records which commit the
//! revision was published for.

use crate::domain::RemoteTarget;
use std::sync::Arc;

/// Maximum Markdown artifact body retained for inline rendering (matches description limit).
pub const MAX_ARTIFACT_MARKDOWN_BYTES: usize = 128 * 1024;
/// Maximum HTML artifact source excerpt retained for inert source inspection.
pub const MAX_ARTIFACT_HTML_PREVIEW_BYTES: usize = 32 * 1024;
/// Maximum number of artifacts retained from a pull request listing.
pub const MAX_ARTIFACT_LIST_ITEMS: usize = 64;
/// Maximum lines per side fed to the bounded textual revision comparison.
pub const MAX_DIFF_SIDE_LINES: usize = 400;
/// Maximum diff lines emitted by [`compare_revisions`].
pub const MAX_DIFF_OUTPUT_LINES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactKind {
    Generic,
    EmbeddedHtml,
    Unknown(String),
}

impl ArtifactKind {
    pub fn from_api(raw: &str) -> Self {
        match raw {
            "generic" => Self::Generic,
            "embedded_html" => Self::EmbeddedHtml,
            other => Self::Unknown(other.to_string()),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Generic => "Markdown",
            Self::EmbeddedHtml => "HTML",
            Self::Unknown(other) if !other.is_empty() => other.as_str(),
            Self::Unknown(_) => "Artifact",
        }
    }

    pub fn is_markdown(&self) -> bool {
        matches!(self, Self::Generic)
    }

    pub fn is_html(&self) -> bool {
        matches!(self, Self::EmbeddedHtml)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitMatch {
    Current,
    Other,
    Unassociated,
}

impl CommitMatch {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Current => "Current commit",
            Self::Other => "Other commit",
            Self::Unassociated => "Unassociated",
        }
    }
}

/// Compare an artifact's optional commit OID against the open review's head OID.
pub fn commit_match(commit_oid: Option<&str>, head_oid: &str) -> CommitMatch {
    let Some(oid) = commit_oid.filter(|s| !s.is_empty()) else {
        return CommitMatch::Unassociated;
    };
    if !head_oid.is_empty() && oid.eq_ignore_ascii_case(head_oid) {
        CommitMatch::Current
    } else {
        CommitMatch::Other
    }
}

/// Short display form of a commit OID (up to 7 ASCII hex characters).
pub fn short_oid(oid: &str) -> &str {
    let end = oid.char_indices().nth(7).map_or(oid.len(), |(idx, _)| idx);
    &oid[..end]
}

/// Primary key for an artifact revision. Never key revisions by commit SHA alone
/// because multiple versions can be published against the same commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArtifactRevisionKey {
    pub number: u64,
    pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactSummary {
    pub id: u64,
    pub number: u64,
    pub kind: ArtifactKind,
    pub name: String,
    /// Bounded body text: full Markdown up to [`MAX_ARTIFACT_MARKDOWN_BYTES`] for
    /// `Generic` (`None` when over budget), or a bounded inert UTF-8 excerpt up
    /// to [`MAX_ARTIFACT_HTML_PREVIEW_BYTES`] for `EmbeddedHtml`.
    pub body: Option<Arc<str>>,
    pub body_bytes: usize,
    pub body_truncated: bool,
    pub commit_oid: Option<String>,
    pub creator: Option<String>,
    pub updated_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactVersion {
    pub version: u64,
    pub name: String,
    pub body: Option<Arc<str>>,
    pub body_bytes: usize,
    pub body_truncated: bool,
    pub commit_oid: Option<String>,
    pub actor: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactList {
    pub items: Vec<ArtifactSummary>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactDetailPage {
    pub artifact: ArtifactSummary,
    pub versions: Vec<ArtifactVersion>,
    pub page: u32,
    pub has_next_page: bool,
}

/// Whether `target` is a GitHub pull request eligible for PR artifacts.
pub fn is_github_pr(target: &RemoteTarget) -> bool {
    target.provider.is_github()
        && target.pr > 0
        && target.compare.is_none()
        && target.entire.is_none()
}

fn valid_segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Construct the canonical HTTPS web URL for a pull request artifact from the
/// validated PR identity. Never trust URL fields returned by the API.
pub fn github_artifact_url(target: &RemoteTarget, number: u64) -> Option<String> {
    if !is_github_pr(target) || number == 0 {
        return None;
    }
    let repo = &target.repository;
    if !valid_host(&repo.host) || !valid_segment(&repo.owner) || !valid_segment(&repo.name) {
        return None;
    }
    Some(format!(
        "https://{}/{}/{}/pull/{}/artifacts/{number}",
        repo.host, repo.owner, repo.name, target.pr
    ))
}

/// Pick the default revision to display for an artifact: newest revision whose
/// `commit_oid` matches `head_oid`, falling back to the newest revision overall.
pub fn default_version(versions: &[ArtifactVersion], head_oid: &str) -> Option<u64> {
    versions
        .iter()
        .filter(|v| commit_match(v.commit_oid.as_deref(), head_oid) == CommitMatch::Current)
        .max_by_key(|v| v.version)
        .or_else(|| versions.iter().max_by_key(|v| v.version))
        .map(|v| v.version)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionDiff {
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<DiffLine>,
    /// True when either input exceeded [`MAX_DIFF_SIDE_LINES`] so later lines were not compared.
    pub prefix_truncated: bool,
    pub truncated: bool,
}

/// Compute a bounded line-level textual comparison between two artifact revisions.
pub fn compare_revisions(old: &str, new: &str) -> RevisionDiff {
    let old_all: Vec<&str> = old.lines().collect();
    let new_all: Vec<&str> = new.lines().collect();
    let input_truncated =
        old_all.len() > MAX_DIFF_SIDE_LINES || new_all.len() > MAX_DIFF_SIDE_LINES;
    let a = &old_all[..old_all.len().min(MAX_DIFF_SIDE_LINES)];
    let b = &new_all[..new_all.len().min(MAX_DIFF_SIDE_LINES)];

    let (m, n) = (a.len(), b.len());
    let mut dp = vec![vec![0u16; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut raw = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < m && j < n {
        if a[i] == b[j] {
            raw.push((DiffLineKind::Context, a[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            raw.push((DiffLineKind::Removed, a[i]));
            i += 1;
        } else {
            raw.push((DiffLineKind::Added, b[j]));
            j += 1;
        }
    }
    while i < m {
        raw.push((DiffLineKind::Removed, a[i]));
        i += 1;
    }
    while j < n {
        raw.push((DiffLineKind::Added, b[j]));
        j += 1;
    }

    let mut added = 0;
    let mut removed = 0;
    for &(kind, _) in &raw {
        match kind {
            DiffLineKind::Added => added += 1,
            DiffLineKind::Removed => removed += 1,
            DiffLineKind::Context => {}
        }
    }

    // Keep changed lines and up to 2 lines of surrounding context.
    let mut keep = vec![false; raw.len()];
    for (idx, &(kind, _)) in raw.iter().enumerate() {
        if kind != DiffLineKind::Context {
            let start = idx.saturating_sub(2);
            let end = (idx + 3).min(raw.len());
            for slot in &mut keep[start..end] {
                *slot = true;
            }
        }
    }

    let mut lines = Vec::new();
    let mut output_truncated = false;
    for (idx, (kind, text)) in raw.into_iter().enumerate() {
        if !keep[idx] {
            continue;
        }
        if lines.len() >= MAX_DIFF_OUTPUT_LINES {
            output_truncated = true;
            break;
        }
        lines.push(DiffLine {
            kind,
            text: text.to_string(),
        });
    }

    RevisionDiff {
        added,
        removed,
        lines,
        prefix_truncated: input_truncated,
        truncated: input_truncated || output_truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ProviderId, RepositoryKey};

    fn github_target(host: &str, owner: &str, name: &str, pr: u64) -> RemoteTarget {
        RemoteTarget {
            provider: ProviderId::GITHUB,
            repository: RepositoryKey {
                host: host.into(),
                id: 1,
                owner: owner.into(),
                name: name.into(),
            },
            account: "reviewer".into(),
            pr,
            target_tip: "base".into(),
            comparison_base: "base".into(),
            head: "268cf8f341b0240054f124680bfa29ac6a8a3ada".into(),
            compare: None,
            entire: None,
            open: true,
            draft: false,
            merged: false,
            pending_review: false,
        }
    }

    #[test]
    fn commit_match_classifies_current_other_and_unassociated() {
        let head = "268cf8f341b0240054f124680bfa29ac6a8a3ada";
        assert_eq!(
            commit_match(Some("268CF8F341B0240054F124680BFA29AC6A8A3ADA"), head),
            CommitMatch::Current
        );
        assert_eq!(
            commit_match(Some("1260f2262b53d0c72dfe1689c294a8dcbf1c0984"), head),
            CommitMatch::Other
        );
        assert_eq!(commit_match(None, head), CommitMatch::Unassociated);
        assert_eq!(commit_match(Some(""), head), CommitMatch::Unassociated);
    }

    #[test]
    fn canonical_github_artifact_url_validates_target_segments() {
        let target = github_target("github.com", "org", "repo", 402);
        assert_eq!(
            github_artifact_url(&target, 1).as_deref(),
            Some("https://github.com/org/repo/pull/402/artifacts/1")
        );
        assert!(github_artifact_url(&target, 0).is_none());

        let bad_owner = github_target("github.com", "../evil", "repo", 402);
        assert!(github_artifact_url(&bad_owner, 1).is_none());

        let bad_host = github_target("github.com/evil", "org", "repo", 402);
        assert!(github_artifact_url(&bad_host, 1).is_none());
    }

    #[test]
    fn default_version_prefers_newest_matching_head_even_with_shared_sha() {
        let make = |version: u64, sha: Option<&str>| ArtifactVersion {
            version,
            name: "walkthrough.md".into(),
            body: None,
            body_bytes: 0,
            body_truncated: false,
            commit_oid: sha.map(str::to_string),
            actor: None,
            created_at: String::new(),
        };
        let versions = vec![
            make(4, Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")),
            make(3, Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")),
            make(2, Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")),
            make(1, None),
        ];
        assert_eq!(
            default_version(&versions, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            Some(3)
        );
        assert_eq!(
            default_version(&versions, "cccccccccccccccccccccccccccccccccccccccc"),
            Some(4)
        );
    }

    #[test]
    fn compare_revisions_reports_added_removed_and_context() {
        let diff = compare_revisions("alpha\nbeta\ngamma\n", "alpha\nbeta-2\ngamma\ndelta\n");
        assert_eq!(diff.added, 2);
        assert_eq!(diff.removed, 1);
        assert!(!diff.truncated);
        assert!(
            diff.lines
                .iter()
                .any(|l| l.kind == DiffLineKind::Removed && l.text == "beta")
        );
        assert!(
            diff.lines
                .iter()
                .any(|l| l.kind == DiffLineKind::Added && l.text == "beta-2")
        );
        assert!(
            diff.lines
                .iter()
                .any(|l| l.kind == DiffLineKind::Added && l.text == "delta")
        );
    }

    #[test]
    fn compare_revisions_marks_prefix_truncation_when_change_is_past_limit() {
        let shared: String = (0..MAX_DIFF_SIDE_LINES)
            .map(|i| format!("line-{i}\n"))
            .collect();
        let old = format!("{shared}tail-old\n");
        let new = format!("{shared}tail-new\n");
        let diff = compare_revisions(&old, &new);
        assert!(diff.lines.is_empty());
        assert!(diff.prefix_truncated);
        assert!(diff.truncated);
    }
}
