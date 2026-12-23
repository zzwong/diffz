//! Where an Entire finding goes in the displayed diff. A finding names a path and
//! lines in the code version it was written against, with no old or new side.
//! A guessed position misleads reviewers, so a finding is placed only when its
//! version is the displayed head and its lines and selected text are all there.
use super::{ConversationRow, Finding};
use crate::{
    annotation::{Anchor, Annotation, Severity},
    domain::{Side, Snapshot},
    patch::FileChange,
};
use serde::{Deserialize, Serialize};

/// The source placed findings carry in the Annotations tab and line panel.
pub const SOURCE: &str = "entire";

/// The code version one review covers, from that review's detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewVersion {
    pub review_id: String,
    pub code_version_id: String,
    pub head_sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// New-side lines `start..=end` of `path`.
    Lines {
        path: String,
        start: u32,
        end: u32,
    },
    File {
        path: String,
    },
    /// A finding on the whole Change, listed with the review instead of on the diff.
    Change,
    Unplaced(Unplaced),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unplaced {
    /// The finding's review or code version could not be read or does not agree
    /// with the finding.
    UnknownVersion,
    /// Written against another head commit.
    OtherVersion(String),
    NotInDiff,
    /// The path is the old name of a file this diff renames to the given path.
    Renamed(String),
    Deleted,
    OutsideHunks,
    TextMismatch,
    NoLocation,
}

impl Unplaced {
    pub fn reason(&self) -> String {
        match self {
            Unplaced::UnknownVersion => {
                "diffz could not confirm which code version it was written against".into()
            }
            Unplaced::OtherVersion(sha) => format!(
                "written against commit {}, not the displayed head",
                sha.get(..7).unwrap_or(sha)
            ),
            Unplaced::NotInDiff => "its file is not in this diff".into(),
            Unplaced::Renamed(to) => format!("its file was renamed to {to}"),
            Unplaced::Deleted => "its file is deleted in this diff".into(),
            Unplaced::OutsideHunks => "its lines are outside the loaded hunks".into(),
            Unplaced::TextMismatch => "its selected text no longer matches those lines".into(),
            Unplaced::NoLocation => "Entire gave no location diffz can read".into(),
        }
    }
}

/// Maps Entire's free-form severity to the gutter's scale.
pub fn severity(value: Option<&str>) -> Severity {
    match value.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("critical" | "high" | "error") => Severity::Error,
        Some("medium" | "warning") => Severity::Warning,
        Some("low" | "info") => Severity::Info,
        _ => Severity::Note,
    }
}

/// Places `finding` in `snapshot`, whose head commit is `head`. Every check must
/// pass; `stale_outcome` is not read, because Entire's staleness check does not
/// say the coordinates hold in the displayed head.
pub fn place(
    finding: &Finding,
    versions: &[ReviewVersion],
    snapshot: &Snapshot,
    head: &str,
) -> Placement {
    let location = &finding.location;
    let lines = match location.granularity.as_str() {
        "whole_change" => return Placement::Change,
        "file" => false,
        "line" | "range" => true,
        _ => return Placement::Unplaced(Unplaced::NoLocation),
    };
    let Some(path) = location.file_path.as_deref().filter(|p| !p.is_empty()) else {
        return Placement::Unplaced(Unplaced::NoLocation);
    };
    if let Err(why) = version_is_head(finding, versions, head) {
        return Placement::Unplaced(why);
    }
    let file = match new_side(snapshot, path) {
        Ok(file) => file,
        Err(why) => return Placement::Unplaced(why),
    };
    let path = file.display_path();
    if !lines {
        return Placement::File { path };
    }
    let Some(start) = location.start_line else {
        return Placement::Unplaced(Unplaced::NoLocation);
    };
    let end = location.end_line.unwrap_or(start);
    let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) else {
        return Placement::Unplaced(Unplaced::OutsideHunks);
    };
    if start == 0 || end < start {
        return Placement::Unplaced(Unplaced::NoLocation);
    }
    if !file.eligible(Side::Right, start, end) {
        return Placement::Unplaced(Unplaced::OutsideHunks);
    }
    // An empty selection says nothing about the lines, so it counts as absent.
    if let Some(selected) = location.selected_text.as_deref().filter(|s| !s.is_empty())
        && !matches_rows(file, start, end, selected)
    {
        return Placement::Unplaced(Unplaced::TextMismatch);
    }
    Placement::Lines { path, start, end }
}

fn version_is_head(
    finding: &Finding,
    versions: &[ReviewVersion],
    head: &str,
) -> Result<(), Unplaced> {
    if finding
        .location
        .code_version_id
        .as_deref()
        .is_some_and(|v| v != finding.code_version_id)
    {
        return Err(Unplaced::UnknownVersion);
    }
    let sha = versions
        .iter()
        .find(|v| v.review_id == finding.review_id && v.code_version_id == finding.code_version_id)
        .and_then(|v| v.head_sha.as_deref())
        .filter(|sha| !sha.is_empty())
        .ok_or(Unplaced::UnknownVersion)?;
    if !crate::domain::same_object_id(sha, head) {
        return Err(Unplaced::OtherVersion(sha.into()));
    }
    Ok(())
}

/// The file whose new side is `path`. Renamed and deleted files are told apart
/// because a reviewer can act on those reasons.
fn new_side<'a>(snapshot: &'a Snapshot, path: &str) -> Result<&'a FileChange, Unplaced> {
    let files = &snapshot.patch.files;
    if let Some(file) = files
        .iter()
        .find(|f| f.new_path.as_ref().is_some_and(|p| p.display() == path))
    {
        return Ok(file);
    }
    if let Some(file) = files
        .iter()
        .find(|f| f.moved_from().is_some_and(|p| p.display() == path))
    {
        return Err(Unplaced::Renamed(file.display_path()));
    }
    if files
        .iter()
        .any(|f| f.new_path.is_none() && f.old_path.as_ref().is_some_and(|p| p.display() == path))
    {
        return Err(Unplaced::Deleted);
    }
    Err(Unplaced::NotInDiff)
}

/// Selected text names whole lines; a single trailing line ending and CRLF line
/// endings are not differences.
fn matches_rows(file: &FileChange, start: u32, end: u32, selected: &str) -> bool {
    let selected = selected.replace("\r\n", "\n");
    let selected = selected.strip_suffix('\n').unwrap_or(&selected);
    let mut rows = String::new();
    for n in start..=end {
        let Some(row) = file.line(Side::Right, n) else {
            return false;
        };
        if n > start {
            rows.push('\n');
        }
        rows.push_str(row.text());
    }
    rows == selected
}

/// Sets each finding row's placement. Discussion rows have none.
pub fn place_rows(
    rows: &mut [ConversationRow],
    versions: &[ReviewVersion],
    snapshot: &Snapshot,
    head: &str,
) {
    for row in rows {
        row.placement = row
            .finding
            .as_ref()
            .map(|f| place(f, versions, snapshot, head));
    }
}

/// The annotation a placed finding shows as: a gutter mark on new-side lines, or
/// a mark on the file.
pub fn annotation(row: &ConversationRow) -> Option<Annotation> {
    let finding = row.finding.as_ref()?;
    let anchor = match row.placement.as_ref()? {
        Placement::Lines { path, start, end } => Anchor::Lines {
            path: path.clone(),
            side: Side::Right,
            start: *start,
            end: *end,
        },
        Placement::File { path } => Anchor::File { path: path.clone() },
        Placement::Change | Placement::Unplaced(_) => return None,
    };
    Some(Annotation {
        anchor,
        severity: severity(finding.severity.as_deref()),
        title: row.title.clone(),
        body: finding.body.clone().filter(|b| !b.trim().is_empty()),
        source: SOURCE.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::{ParseLimits, parse_patch};
    use serde_json::json;

    const HEAD: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const OLD: &str = "dddddddddddddddddddddddddddddddddddddddd";

    fn snapshot() -> Snapshot {
        let patch = concat!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n",
            "@@ -1,3 +1,4 @@\n one\n-two\n+TWO\n+three\n four\n",
            "@@ -10 +11 @@\n-x\n+y\n",
            "diff --git a/old.rs b/new.rs\nsimilarity index 90%\nrename from old.rs\nrename to new.rs\n",
            "--- a/old.rs\n+++ b/new.rs\n@@ -1 +1 @@\n-old\n+new\n",
            "diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n",
            "@@ -1 +0,0 @@\n-gone\n",
        );
        Snapshot::new(
            "t".into(),
            parse_patch(patch.as_bytes(), ParseLimits::default()).unwrap(),
            None,
            vec![],
        )
    }
    fn versions() -> Vec<ReviewVersion> {
        vec![
            ReviewVersion {
                review_id: "review_head".into(),
                code_version_id: "version_head".into(),
                head_sha: Some(HEAD.into()),
            },
            ReviewVersion {
                review_id: "review_old".into(),
                code_version_id: "version_old".into(),
                head_sha: Some(OLD.into()),
            },
        ]
    }
    fn finding(review: &str, location: serde_json::Value) -> Finding {
        let version = review.replace("review", "version");
        serde_json::from_value(json!({
            "id": "f", "trail_id": "change", "review_id": review, "code_version_id": version,
            "title": "Check", "body": "Body", "severity": "high", "status": "open",
            "stale_outcome": "current", "location": location,
            "created_at": "2026-11-08T00:00:00Z", "updated_at": "2026-11-08T00:00:00Z"
        }))
        .unwrap()
    }
    fn lines(path: &str, start: u64, end: u64, text: Option<&str>) -> serde_json::Value {
        json!({"granularity": if start == end { "line" } else { "range" }, "file_path": path,
            "start_line": start, "end_line": end, "selected_text": text})
    }
    fn at(review: &str, location: serde_json::Value) -> Placement {
        place(&finding(review, location), &versions(), &snapshot(), HEAD)
    }

    #[test]
    fn a_finding_whose_version_lines_and_text_match_is_placed() {
        assert_eq!(
            at("review_head", lines("a.rs", 2, 3, Some("TWO\nthree\n"))),
            Placement::Lines {
                path: "a.rs".into(),
                start: 2,
                end: 3
            }
        );
        assert_eq!(
            at("review_head", lines("a.rs", 11, 11, None)),
            Placement::Lines {
                path: "a.rs".into(),
                start: 11,
                end: 11
            }
        );
        // CRLF in the selected text is not a difference.
        assert!(matches!(
            at("review_head", lines("a.rs", 1, 2, Some("one\r\nTWO"))),
            Placement::Lines { .. }
        ));
    }

    #[test]
    fn an_older_or_unknown_code_version_stays_unplaced() {
        assert_eq!(
            at("review_old", lines("a.rs", 2, 2, Some("TWO"))),
            Placement::Unplaced(Unplaced::OtherVersion(OLD.into()))
        );
        assert_eq!(
            at("review_missing", lines("a.rs", 2, 2, Some("TWO"))),
            Placement::Unplaced(Unplaced::UnknownVersion)
        );
        // A finding whose code version differs from its review's is not resolved.
        let mut f = finding("review_head", lines("a.rs", 2, 2, Some("TWO")));
        f.code_version_id = "version_other".into();
        assert_eq!(
            place(&f, &versions(), &snapshot(), HEAD),
            Placement::Unplaced(Unplaced::UnknownVersion)
        );
        let mut f = finding("review_head", lines("a.rs", 2, 2, Some("TWO")));
        f.location.code_version_id = Some("version_old".into());
        assert_eq!(
            place(&f, &versions(), &snapshot(), HEAD),
            Placement::Unplaced(Unplaced::UnknownVersion)
        );
        let mut unknown_head = versions();
        unknown_head[0].head_sha = None;
        assert_eq!(
            place(
                &finding("review_head", lines("a.rs", 2, 2, None)),
                &unknown_head,
                &snapshot(),
                HEAD
            ),
            Placement::Unplaced(Unplaced::UnknownVersion)
        );
    }

    #[test]
    fn stale_outcome_neither_places_nor_unplaces_a_finding() {
        let mut current = finding("review_old", lines("a.rs", 2, 2, Some("TWO")));
        current.stale_outcome = "current".into();
        assert_eq!(
            place(&current, &versions(), &snapshot(), HEAD),
            Placement::Unplaced(Unplaced::OtherVersion(OLD.into()))
        );
        let mut stale = finding("review_head", lines("a.rs", 2, 2, Some("TWO")));
        stale.stale_outcome = "stale".into();
        assert!(matches!(
            place(&stale, &versions(), &snapshot(), HEAD),
            Placement::Lines { .. }
        ));
    }

    #[test]
    fn renamed_deleted_and_absent_paths_stay_unplaced() {
        assert_eq!(
            at("review_head", lines("old.rs", 1, 1, Some("old"))),
            Placement::Unplaced(Unplaced::Renamed("new.rs".into()))
        );
        assert_eq!(
            at("review_head", lines("gone.rs", 1, 1, Some("gone"))),
            Placement::Unplaced(Unplaced::Deleted)
        );
        assert_eq!(
            at("review_head", lines("other.rs", 1, 1, None)),
            Placement::Unplaced(Unplaced::NotInDiff)
        );
        assert!(matches!(
            at("review_head", lines("new.rs", 1, 1, Some("new"))),
            Placement::Lines { .. }
        ));
    }

    #[test]
    fn ranges_outside_the_hunks_stay_unplaced() {
        for (start, end) in [(4, 11), (5, 5), (20, 21), (0, 1)] {
            let placed = at("review_head", lines("a.rs", start, end, None));
            assert!(
                matches!(
                    placed,
                    Placement::Unplaced(Unplaced::OutsideHunks | Unplaced::NoLocation)
                ),
                "{start}-{end}: {placed:?}"
            );
        }
        assert_eq!(
            at("review_head", lines("a.rs", 3, 2, None)),
            Placement::Unplaced(Unplaced::NoLocation)
        );
    }

    #[test]
    fn a_selected_text_mismatch_stays_unplaced() {
        for text in ["two", "TWO\nthree\nfour", "TWO \nthree", " "] {
            assert_eq!(
                at("review_head", lines("a.rs", 2, 3, Some(text))),
                Placement::Unplaced(Unplaced::TextMismatch),
                "{text:?}"
            );
        }
    }

    #[test]
    fn an_empty_selected_text_counts_as_absent() {
        assert_eq!(
            at("review_head", lines("a.rs", 2, 3, Some(""))),
            at("review_head", lines("a.rs", 2, 3, None))
        );
        assert!(matches!(
            at("review_head", lines("a.rs", 2, 3, Some(""))),
            Placement::Lines { .. }
        ));
    }

    #[test]
    fn file_and_whole_change_findings() {
        let file = json!({"granularity": "file", "file_path": "a.rs"});
        assert_eq!(
            at("review_head", file.clone()),
            Placement::File {
                path: "a.rs".into()
            }
        );
        assert_eq!(
            at("review_old", file),
            Placement::Unplaced(Unplaced::OtherVersion(OLD.into()))
        );
        assert_eq!(
            at(
                "review_head",
                json!({"granularity": "file", "file_path": "old.rs"})
            ),
            Placement::Unplaced(Unplaced::Renamed("new.rs".into()))
        );
        let whole = json!({"granularity": "whole_change", "file_path": null});
        assert_eq!(at("review_old", whole.clone()), Placement::Change);
        assert_eq!(at("review_head", whole), Placement::Change);
        assert_eq!(
            at(
                "review_head",
                json!({"granularity": "symbol", "file_path": "a.rs"})
            ),
            Placement::Unplaced(Unplaced::NoLocation)
        );
    }

    #[test]
    fn annotations_carry_the_placement_and_severity_on_the_new_side() {
        let row = |location, severity: &str| {
            let mut f = finding("review_head", location);
            f.severity = Some(severity.into());
            ConversationRow {
                kind: super::super::ConversationKind::Finding,
                group: super::super::ConversationGroup::Change,
                title: "Check".into(),
                author: "a".into(),
                author_kind: super::super::AuthorKind::Agent,
                message_count: 0,
                last_activity: String::new(),
                placement: Some(place(&f, &versions(), &snapshot(), HEAD)),
                finding: Some(f),
                discussion_id: None,
                discussion_owner: "change".into(),
                discussion_updated_at: None,
                resolved: false,
            }
        };
        let placed = annotation(&row(lines("a.rs", 2, 3, None), "medium")).unwrap();
        assert_eq!(
            placed.anchor,
            Anchor::Lines {
                path: "a.rs".into(),
                side: Side::Right,
                start: 2,
                end: 3
            }
        );
        assert_eq!(
            (placed.severity, placed.source.as_str()),
            (Severity::Warning, SOURCE)
        );
        let file = annotation(&row(
            json!({"granularity": "file", "file_path": "a.rs"}),
            "high",
        ));
        assert_eq!(
            file.map(|a| (a.anchor, a.severity)),
            Some((
                Anchor::File {
                    path: "a.rs".into()
                },
                Severity::Error
            ))
        );
        assert!(annotation(&row(json!({"granularity": "whole_change"}), "high")).is_none());
        assert!(annotation(&row(lines("a.rs", 5, 5, None), "high")).is_none());
    }

    /// Every combination of the four checks: a finding is placed only when all of
    /// them pass, and then only on new-side rows whose text is the selected text.
    #[test]
    fn no_finding_is_attached_to_a_line_that_fails_a_check() {
        let snapshot = snapshot();
        let reviews = ["review_head", "review_old", "review_missing"];
        let paths = ["a.rs", "new.rs", "old.rs", "gone.rs", "other.rs"];
        let ranges = [
            (1, 1),
            (2, 3),
            (1, 4),
            (4, 11),
            (11, 11),
            (0, 0),
            (3, 2),
            (12, 12),
        ];
        let texts = [
            None,
            Some("TWO\nthree"),
            Some("new"),
            Some("y"),
            Some("one"),
            Some("x"),
        ];
        let mut placed = 0;
        for review in reviews {
            for path in paths {
                for (start, end) in ranges {
                    for text in texts {
                        let f = finding(review, lines(path, start, end, text));
                        let result = place(&f, &versions(), &snapshot, HEAD);
                        let file = snapshot
                            .patch
                            .files
                            .iter()
                            .find(|c| c.new_path.as_ref().is_some_and(|p| p.display() == path));
                        let rows: Option<Vec<&str>> = file.and_then(|file| {
                            (start.max(1)..=end)
                                .map(|n| file.line(Side::Right, n as u32).map(|r| r.text()))
                                .collect()
                        });
                        let all_pass = review == "review_head"
                            && file.is_some()
                            && start >= 1
                            && start <= end
                            && file
                                .unwrap()
                                .eligible(Side::Right, start as u32, end as u32)
                            && text
                                .is_none_or(|t| rows.as_ref().is_some_and(|r| r.join("\n") == t));
                        let case = format!("{review} {path}:{start}-{end} {text:?}");
                        match &result {
                            Placement::Lines {
                                path: p,
                                start: s,
                                end: e,
                            } => {
                                placed += 1;
                                assert!(all_pass, "placed although a check failed: {case}");
                                assert_eq!(
                                    (p.as_str(), *s as u64, *e as u64),
                                    (path, start, end),
                                    "{case}"
                                );
                                let anchor = Anchor::Lines {
                                    path: p.clone(),
                                    side: Side::Right,
                                    start: *s,
                                    end: *e,
                                };
                                assert!(
                                    crate::annotation::in_snapshot(&snapshot, &anchor),
                                    "{case}"
                                );
                            }
                            other => assert!(!all_pass, "{case} unplaced as {other:?}"),
                        }
                    }
                }
            }
        }
        assert!(placed > 0);
    }
}
