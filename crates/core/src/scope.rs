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
    #[error("The commit list is incomplete.")]
    Incomplete,
    #[error("The earlier head is not an ancestor of this revision.")]
    NotAncestor,
    #[error("The comparison could not be verified.")]
    Unverified,
    #[error(
        "The saved comparison no longer matches. Check the branch, Git attributes or submodule settings. Restore them or reopen the comparison."
    )]
    ComparisonMismatch,
    #[error(
        "The comparison hides a submodule pointer change. Show submodule changes and reopen the comparison."
    )]
    HiddenSubmodule,
    #[error(
        "This comparison does not show a submodule pointer change since the previous completed head. Open a separate comparison from that head."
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
