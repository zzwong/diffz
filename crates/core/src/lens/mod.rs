//! Lenses: built-in readings of a change that diffz draws with its own surfaces.
//!
//! A lens reads the patch and returns marks on the diff. Lenses are built in: unlike
//! annotators, they have no third-party form, and they never run code from the repository
//! under review.
use crate::{annotation::Annotation, domain::Snapshot, provider::Cancellation};

pub mod permissions;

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
        self.marks.iter().map(|mark| match mark {
            Mark::Flag(annotation) => annotation,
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
