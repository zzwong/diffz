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
                "Trailers link commits to agents and cannot prove who wrote a line. A truncated \
                 commit list covers only the loaded commits, so agent counts and the agent-only \
                 filter reflect only those commits.",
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
                let mut lines = 0usize;
                for (a, b, n) in moves::detect(s, cancel) {
                    lines += n as usize;
                    marks.push(Mark::Move(a, b, n))
                }
                if marks.is_empty() {
                    return Ok(None);
                }
                format!(
                    "{} in {}",
                    crate::plural::count(lines, "line", "lines"),
                    crate::plural::count(marks.len(), "block", "blocks")
                )
            }
            Self::Provenance => {
                if s.local
                    .as_ref()
                    .is_some_and(|local| local.capture != crate::domain::LocalCapture::Compare)
                {
                    return Ok(None);
                }
                let Some(list) = &s.overview.commits else {
                    return Ok(None);
                };
                if list.commits.is_empty() {
                    return Ok(None);
                }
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
                    if !hits.is_empty() {
                        marks.push(Mark::Touch(id, hits));
                    }
                }
                let agents = list
                    .commits
                    .iter()
                    .filter(|c| !c.chips().is_empty())
                    .count();
                let commits = crate::plural::count(list.commits.len(), "commit", "commits");
                format!(
                    "{}{} of {} {} agent trailers",
                    if list.truncated {
                        "Partial history · "
                    } else {
                        ""
                    },
                    agents,
                    commits,
                    if list.commits.len() == 1 {
                        "carries"
                    } else {
                        "carry"
                    },
                )
            }
        };
        Ok(Some(Found { marks, summary }))
    }
}

#[cfg(test)]
mod provenance_tests {
    use super::*;
    use crate::commits::{CommitFile, CommitInfo, CommitList, Trailer};

    fn snapshot(diff: &str) -> Snapshot {
        let patch = crate::patch::parse_patch(diff.as_bytes(), Default::default()).unwrap();
        Snapshot::new("t".into(), patch, None, vec![])
    }

    fn one_file(path: &str) -> Snapshot {
        snapshot(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n"
        ))
    }

    fn commit(
        sha: &str,
        parent: Option<&str>,
        files: &[(&str, Option<&str>)],
        trailers: &[(&str, &str)],
    ) -> CommitInfo {
        CommitInfo {
            sha: sha.into(),
            parent: parent.map(Into::into),
            other_parents: vec![],
            subject: format!("commit {sha}"),
            trailers: trailers
                .iter()
                .map(|(key, value)| Trailer {
                    key: (*key).into(),
                    value: (*value).into(),
                })
                .collect(),
            files: files
                .iter()
                .map(|(path, previous)| CommitFile {
                    path: (*path).into(),
                    previous: previous.map(Into::into),
                    added: false,
                    deleted: false,
                })
                .collect(),
        }
    }

    fn with_commits(mut s: Snapshot, commits: Vec<CommitInfo>, truncated: bool) -> Snapshot {
        s.overview.commits = Some(CommitList {
            commits,
            truncated,
            root: None,
        });
        s
    }

    fn report(s: &Snapshot) -> Report {
        run(
            &Patch::Provenance,
            s,
            rows(s),
            ROW_CAP,
            &Cancellation::default(),
        )
    }

    #[test]
    fn recognised_trailers_are_counted_and_unknown_or_missing_ones_are_not() {
        let s = with_commits(
            one_file("a.txt"),
            vec![
                commit(
                    "c1",
                    None,
                    &[("a.txt", None)],
                    &[("Entire-Checkpoint", "a1b2")],
                ),
                commit(
                    "c2",
                    Some("c1"),
                    &[("a.txt", None)],
                    &[("Amp-Thread-ID", "T-1")],
                ),
                commit(
                    "c3",
                    Some("c2"),
                    &[("a.txt", None)],
                    &[("Co-authored-by", "Someone")],
                ),
                commit("c4", Some("c3"), &[("a.txt", None)], &[]),
            ],
            false,
        );
        let report = report(&s);
        assert_eq!(report.state, State::Ready);
        assert_eq!(report.summary, "2 of 4 commits carry agent trailers");
        assert!(matches!(report.marks.as_slice(), [Mark::Touch(_, hits)] if hits == &[0, 1, 2, 3]));
    }

    #[test]
    fn a_renamed_file_is_tagged_under_its_new_path() {
        let s = snapshot(
            "diff --git a/old.rs b/new.rs\nsimilarity index 90%\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let id = s.patch.files[0].id.clone();
        assert_eq!(s.patch.files[0].display_path(), "new.rs");
        let s = with_commits(
            s,
            vec![
                commit("c1", None, &[("old.rs", None)], &[]),
                commit("c2", Some("c1"), &[("new.rs", Some("old.rs"))], &[]),
            ],
            false,
        );
        let report = report(&s);
        assert_eq!(report.marks, [Mark::Touch(id, vec![0, 1])]);
    }

    #[test]
    fn a_truncated_commit_list_marks_partial_history() {
        let s = with_commits(
            one_file("a.txt"),
            vec![commit(
                "c1",
                None,
                &[("a.txt", None)],
                &[("Entire-Checkpoint", "a1b2")],
            )],
            true,
        );
        let report = report(&s);
        assert_eq!(report.state, State::Ready);
        assert_eq!(
            report.summary,
            "Partial history · 1 of 1 commit carries agent trailers"
        );
        let limits = Patch::Provenance.spec().limits;
        assert!(limits.contains("truncated commit list"));
        assert!(limits.contains("loaded commits"));
        assert!(limits.contains("agent-only filter"));
        assert!(limits.contains("cannot prove who wrote a line"));
        assert_eq!(report.limits, [limits]);
    }

    #[test]
    fn no_commit_list_and_an_empty_commit_list_are_not_applicable() {
        let s = one_file("a.txt");
        let absent = report(&s);
        assert_eq!(absent.state, State::NotApplicable);
        assert!(absent.summary.is_empty());
        assert!(absent.marks.is_empty());
        let s = with_commits(s, vec![], false);
        let empty = report(&s);
        assert_eq!(empty.state, State::NotApplicable);
        assert!(empty.summary.is_empty());
        assert!(empty.marks.is_empty());
    }

    #[test]
    fn untouched_files_do_not_get_a_touch_mark() {
        let s = snapshot(
            "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/b.txt b/b.txt\n--- a/b.txt\n+++ b/b.txt\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let id = |path: &str| {
            s.patch
                .files
                .iter()
                .find(|f| f.display_path() == path)
                .unwrap()
                .id
                .clone()
        };
        let (a, b) = (id("a.txt"), id("b.txt"));
        let s = with_commits(s, vec![commit("c1", None, &[("a.txt", None)], &[])], false);
        let report = report(&s);
        assert_eq!(report.state, State::Ready);
        assert_eq!(report.marks, [Mark::Touch(a, vec![0])]);
        assert!(
            !report
                .marks
                .iter()
                .any(|mark| matches!(mark, Mark::Touch(id, _) if *id == b))
        );
        assert_eq!(report.summary, "0 of 1 commit carries agent trailers");
    }
}
