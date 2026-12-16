//! Lenses: built-in readings of a change that diffz draws with its own surfaces.
//!
//! A lens reads the patch and returns marks on the diff. Lenses are built in: unlike
//! annotators, they have no third-party form, and they never run code from the repository
//! under review.
use crate::{annotation::Annotation, domain::Snapshot, provider::Cancellation};

#[cfg(feature = "syntax")]
pub mod api;
pub mod dependencies;
pub mod model;
pub mod moves;
pub mod noise;
pub mod permissions;
pub mod schema;
#[cfg(feature = "syntax")]
pub mod workflow;
use crate::domain::{FileId, SourcePoint};

/// The most diff rows a lens reads. Above it the lens does not run, so a very large change
/// opens as fast as it did without lenses.
pub const ROW_CAP: usize = 100_000;

/// What a lens is, independent of any change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    /// Stable across releases: the switched-off setting stores it, and flags carry it as
    /// their source.
    pub id: &'static str,
    pub title: &'static str,
    /// What the lens cannot see, shown beside its summary.
    pub limits: &'static str,
}

/// A mark the patch half places on the diff. Each kind is drawn by diffz, never by the lens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// Shown wherever annotations are: the gutter, the file badge and the Annotations tab.
    Flag(Annotation),
    Fold(FileId, Option<usize>, noise::Reason),
    Move(SourcePoint, SourcePoint, u32),
    Touch(FileId, Vec<usize>),
}

/// What the patch half found in one change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// One line for the lens's row.
    pub summary: String,
    pub marks: Vec<Mark>,
}

pub trait Lens: Send + Sync {
    fn spec(&self) -> Spec;
    /// Reads the patch only. `None` means the change holds nothing this lens reads.
    fn marks(&self, snapshot: &Snapshot, cancel: &Cancellation) -> Result<Option<Found>, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Ready,
    NotApplicable,
    Failed(String),
}

/// One lens's result for the open review. It lives in memory only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub spec: Spec,
    pub state: State,
    pub summary: String,
    pub marks: Vec<Mark>,
    /// The lens's own limits, then any this change hit.
    pub limits: Vec<String>,
    pub problems: Vec<String>,
}

impl Report {
    pub fn flags(&self) -> impl Iterator<Item = &Annotation> {
        self.marks.iter().filter_map(|mark| match mark {
            Mark::Flag(annotation) => Some(annotation),
            _ => None,
        })
    }
}

pub(crate) fn rows(snapshot: &Snapshot) -> usize {
    snapshot
        .patch
        .files
        .iter()
        .flat_map(|f| &f.hunks)
        .map(|h| h.rows.len())
        .sum()
}

pub(crate) fn run(
    lens: &dyn Lens,
    snapshot: &Snapshot,
    rows: usize,
    cap: usize,
    cancel: &Cancellation,
) -> Report {
    let spec = lens.spec();
    let mut report = Report {
        spec,
        state: State::Ready,
        summary: String::new(),
        marks: vec![],
        limits: [spec.limits]
            .into_iter()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect(),
        problems: vec![],
    };
    if rows > cap {
        report.summary = "Not run on this change.".into();
        report.limits.push(format!(
            "Runs on changes of up to {cap} diff rows. This change has {rows}."
        ));
        return report;
    }
    match lens.marks(snapshot, cancel) {
        Ok(Some(found)) => {
            let total = found.marks.len();
            report.summary = found.summary;
            report.marks = found
                .marks
                .into_iter()
                .filter_map(|mark| match mark {
                    Mark::Flag(mut flag) => {
                        flag.source = spec.id.into();
                        crate::annotation::in_snapshot(snapshot, &flag.anchor)
                            .then_some(Mark::Flag(flag))
                    }
                    other => Some(other),
                })
                .collect();
            let dropped = total - report.marks.len();
            if dropped > 0 {
                report.problems.push(format!(
                    "{}: {} outside this review",
                    spec.id,
                    crate::plural::count(dropped, "flag points", "flags point")
                ));
            }
        }
        Ok(None) => report.state = State::NotApplicable,
        Err(e) => report.state = State::Failed(e),
    }
    report
}

pub(crate) enum Patch {
    Noise(Vec<String>),
    Moves,
    Provenance,
}
impl Lens for Patch {
    fn spec(&self) -> Spec {
        let (id, title, limits) = match self {
            Self::Noise(_) => (
                "noise",
                "Noise",
                "Text rules can miss meaningful spacing in multiline strings, JSX and regular expressions. Generated headers must be in the patch.",
            ),
            Self::Moves => (
                "moves",
                "Moved code",
                "Matches at least three consecutive lines. Edits can prevent a match.",
            ),
            Self::Provenance => (
                "provenance",
                "Provenance",
                "Trailers link commits to agents. They cannot establish who wrote a line.",
            ),
        };
        Spec { id, title, limits }
    }
    fn marks(&self, s: &Snapshot, cancel: &Cancellation) -> Result<Option<Found>, String> {
        let mut marks = vec![];
        let summary = match self {
            Self::Noise(patterns) => {
                for f in &s.patch.files {
                    if cancel.cancelled() {
                        return Ok(None);
                    }
                    if let Some(reason) = noise::file(f, patterns) {
                        marks.push(Mark::Fold(f.id.clone(), None, reason));
                    } else {
                        for i in 0..f.hunks.len() {
                            if let Some(reason) = noise::hunk(f, i) {
                                marks.push(Mark::Fold(f.id.clone(), Some(i), reason));
                            }
                        }
                    }
                }
                if marks.is_empty() {
                    return Ok(None);
                }
                crate::plural::count(
                    marks.len(),
                    "formatting or generated change",
                    "formatting or generated changes",
                )
            }
            Self::Moves => {
                let mut lines = 0;
                for (a, b, n) in moves::detect(s, cancel) {
                    lines += n;
                    marks.push(Mark::Move(a, b, n))
                }
                if marks.is_empty() {
                    return Ok(None);
                }
                format!(
                    "{lines} lines in {}",
                    crate::plural::count(marks.len(), "block", "blocks")
                )
            }
            Self::Provenance => {
                let Some(list) = &s.overview.commits else {
                    return Ok(None);
                };
                let entries: Vec<_> = s
                    .patch
                    .files
                    .iter()
                    .map(|f| (f.id.clone(), f.display_path(), f.kind))
                    .collect();
                let base = s.local.as_ref().and_then(|l| l.base.as_deref());
                let groups = crate::commits::group_by_commit_at_base(&list.commits, &entries, base);
                let mut touches = std::collections::HashMap::<FileId, Vec<usize>>::new();
                for (i, files) in groups {
                    if let Some(i) = i {
                        for (id, _) in files {
                            touches.entry(id).or_default().push(i);
                        }
                    }
                }
                for (id, _, _) in entries {
                    let hits = touches.remove(&id).unwrap_or_default();
                    marks.push(Mark::Touch(id, hits));
                }
                let agents = list
                    .commits
                    .iter()
                    .filter(|c| !c.chips().is_empty())
                    .count();
                format!(
                    "{}{} of {} commits carry agent trailers",
                    if list.truncated {
                        "Partial history · "
                    } else {
                        ""
                    },
                    agents,
                    list.commits.len()
                )
            }
        };
        Ok(Some(Found { marks, summary }))
    }
}
