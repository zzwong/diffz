//! Read-only comparisons over one installed review. No projection is a source or a session.
use crate::{domain::SnapshotId, patch::PatchReport};
use std::{path::PathBuf, sync::Arc};

pub type ScopeResult<T> = Result<T, Unavailable>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unavailable {
    #[error("This source does not support review scope.")]
    Unsupported,
    #[error(
        "Local review history and ranges require --no-lazy-fetch and --attr-source (Git 2.45 or later)."
    )]
    GitVersion,
    #[error("The repository or reviewer identity is missing.")]
    MissingIdentity,
    #[error("The repository or revision changed. Refresh the review.")]
    Changed,
    #[error("No earlier review of this change.")]
    NoCompletion,
    #[error("The earlier completion is unavailable. Restore its commit locally to use it.")]
    MissingCompletion,
    #[error("The commit list is incomplete.")]
    Incomplete,
    #[error("The earlier head is not an ancestor of this revision.")]
    NotAncestor,
    #[error("The comparison could not be verified.")]
    Unverified,
    #[error(
        "The saved comparison no longer matches. Restore the branch, attributes and submodule settings or reopen without replace refs or Git overrides."
    )]
    ComparisonMismatch,
    #[error(
        "Git hid a submodule pointer change. Choose Done Anyway… to review it, or check diff.ignoreSubmodules and submodule.<name>.ignore and reopen."
    )]
    HiddenSubmodule,
    #[error(
        "A reversion or move can hide a submodule pointer change since a previous completed head. Choose Done Anyway… to review hidden changes."
    )]
    HiddenSinceCompletion,
    #[error("The review history changed. Choose the range again.")]
    Stale,
    #[error("The repository or revision could not be read.")]
    Read,
    #[error("Review history is unavailable.")]
    Storage,
    #[error("The comparison exceeds a safety limit.")]
    Limit,
    #[error("Comparison cancelled.")]
    Cancelled,
}

/// A full object name, never a revision expression. Membership is checked again at use.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Oid(String);
impl Oid {
    pub fn parse(value: &str) -> ScopeResult<Self> {
        if matches!(value.len(), 40 | 64)
            && value.bytes().all(|b| b.is_ascii_hexdigit())
            && !value.bytes().all(|b| b == b'0')
        {
            Ok(Self(value.to_ascii_lowercase()))
        } else {
            Err(Unavailable::Changed)
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeCommit {
    pub oid: Oid,
    pub subject: String,
    pub parents: Vec<Oid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub sequence: i64,
    pub head: Oid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalOptions {
    pub root: PathBuf,
    /// None starts a new chain. Otherwise Done must advance this exact event.
    pub linked: Option<Completion>,
    /// Recent chain tips at this root and base. Choosing one requires an ancestry check.
    pub choices: Vec<Completion>,
}

#[derive(Debug, Clone)]
pub struct ScopeOptions {
    pub base: Oid,
    pub head: Oid,
    pub since: ScopeResult<Completion>,
    /// Commits after `base`, oldest first. A partial list is never selectable.
    pub commits: ScopeResult<Vec<ScopeCommit>>,
    pub local: Option<LocalOptions>,
}

impl ScopeOptions {
    /// A merge's previous row need not be its first parent. Do not offer an
    /// individual commit whose first parent lies outside the selectable graph.
    pub fn single_commit(&self, to: &Oid) -> ScopeResult<ReviewScope> {
        let rows = self.commits.as_ref().map_err(|reason| *reason)?;
        let row = rows
            .iter()
            .find(|row| &row.oid == to)
            .ok_or(Unavailable::Changed)?;
        let from = match row.parents.first() {
            Some(parent) if parent == &self.base || rows.iter().any(|c| &c.oid == parent) => parent,
            None if crate::commits::is_empty_tree(self.base.as_str()) => &self.base,
            _ => return Err(Unavailable::Incomplete),
        };
        Ok(ReviewScope::Range {
            from: from.clone(),
            to: to.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAction {
    Continue(Completion),
    Done { expected: Option<Completion> },
    Acknowledge(Arc<LocalDisclosure>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenPointer {
    /// None means the comparison base, not an inferred previous review.
    pub prior: Option<Completion>,
    pub path: Vec<u8>,
    pub before: Option<Oid>,
    pub after: Option<Oid>,
}

/// Transient evidence for a refused completion. No permission survives a new request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDisclosure {
    pub source: SnapshotId,
    pub root: PathBuf,
    pub base: Oid,
    pub head: Oid,
    pub expected: Option<Completion>,
    /// Includes siblings so a concurrent change in ancestry cannot escape the write check.
    pub tips: Vec<Completion>,
    /// Sequence numbers within `tips` whose commits were missing during the check.
    pub missing_tips: Vec<i64>,
    pub changes: Vec<HiddenPointer>,
}

#[derive(Debug)]
pub enum LocalOutcome {
    Saved,
    Refused(Arc<LocalDisclosure>),
}

impl LocalDisclosure {
    pub fn reason(&self) -> Unavailable {
        if self.changes.first().is_some_and(|c| c.prior.is_none()) {
            Unavailable::HiddenSubmodule
        } else {
            Unavailable::HiddenSinceCompletion
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewScope {
    Everything,
    Since(Completion),
    Range { from: Oid, to: Oid },
}

#[derive(Debug, Clone)]
pub struct ScopedComparison {
    pub source: SnapshotId,
    /// The tree before the changes, exclusive.
    pub from: Oid,
    /// The tree after the changes, inclusive.
    pub to: Oid,
    pub completion: Option<Completion>,
    pub patch: Arc<PatchReport>,
}
