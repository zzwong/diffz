//! The commits of a local compare, with the agent provenance their trailers record.
use crate::{domain::FileId, patch::ChangeKind, provider::OpenRequest};
use serde::{Deserialize, Serialize};

/// The most commits a local compare lists. A longer range keeps its newest commits.
pub const COMMIT_LIMIT: usize = 500;

/// Trailer keys that identify agent provenance, each with the chip it shows. Git matches trailer
/// keys without regard to case, and so does [`agent_trailer`].
pub const AGENT_TRAILERS: &[(&str, &str)] = &[
    ("Entire-Checkpoint", "Entire checkpoint"),
    ("Amp-Thread-ID", "Amp thread"),
];

/// The tree with no entries, for SHA-1 and SHA-256 repositories. Git knows it without storing it,
/// so a root commit can be compared against it.
pub const EMPTY_TREE_SHA1: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
pub const EMPTY_TREE_SHA256: &str =
    "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321";

/// The empty tree of the repository whose object IDs are `len` hex digits long.
pub fn empty_tree(len: usize) -> Option<&'static str> {
    match len {
        40 => Some(EMPTY_TREE_SHA1),
        64 => Some(EMPTY_TREE_SHA256),
        _ => None,
    }
}

pub fn is_empty_tree(oid: &str) -> bool {
    oid.eq_ignore_ascii_case(EMPTY_TREE_SHA1) || oid.eq_ignore_ascii_case(EMPTY_TREE_SHA256)
}

/// The recognized spelling of trailer `key`, if it is an agent trailer.
pub fn agent_trailer(key: &str) -> Option<&'static str> {
    AGENT_TRAILERS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(key.trim()))
        .map(|(known, _)| *known)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitList {
    /// Oldest first.
    pub commits: Vec<CommitInfo>,
    /// The range holds more than [`COMMIT_LIMIT`] commits, and the older ones are left out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// The repository, so one commit can open on its own. `None` when its path is not UTF-8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub sha: String,
    /// The first parent, or `None` for a root commit.
    pub parent: Option<String>,
    /// Other parents contribute history but do not change the base for opening a commit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_parents: Vec<String>,
    pub subject: String,
    /// Only the trailers named in [`AGENT_TRAILERS`], keyed by that spelling. Values are opaque:
    /// Entire checkpoint IDs have had more than one shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trailers: Vec<Trailer>,
    /// What the commit changed against its first parent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<CommitFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trailer {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitFile {
    pub path: String,
    /// The path this commit renamed or copied the file from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// Only an explicit Git addition proves where a surviving file starts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

impl CommitInfo {
    pub fn short_sha(&self) -> &str {
        self.sha.get(..7).unwrap_or(&self.sha)
    }
    /// Chip labels for the agent trailers this commit carries, in [`AGENT_TRAILERS`] order.
    pub fn chips(&self) -> Vec<&'static str> {
        AGENT_TRAILERS
            .iter()
            .filter(|(key, _)| self.trailers.iter().any(|t| t.key == *key))
            .map(|(_, label)| *label)
            .collect()
    }
    /// What opening this commit alone compares it against: its first parent, or the empty tree.
    pub fn base(&self) -> Option<&str> {
        match &self.parent {
            Some(parent) => Some(parent),
            None => empty_tree(self.sha.len()),
        }
    }
}

impl CommitList {
    /// The local review of commit `index` alone: from its first parent, or the empty tree for a
    /// root commit, to the commit.
    pub fn open_request(&self, index: usize) -> Option<OpenRequest> {
        let commit = self.commits.get(index)?;
        Some(OpenRequest::LocalGit {
            root: self.root.as_ref()?.into(),
            base: commit.base()?.to_owned(),
            head: commit.sha.clone(),
        })
    }
}

mod lineage;
pub use lineage::commits_by_path;

/// The index of a commit, or `None` for files no listed commit touched, with the files under it.
pub type CommitGroup = (Option<usize>, Vec<(FileId, String)>);

/// `files` grouped under the commits that touched them, oldest commit first, then the files no
/// listed commit touched under `None`. A file several commits touched is in each of their groups;
/// a commit that touched none of `files` has no group.
pub fn group_by_commit(
    commits: &[CommitInfo],
    files: &[(FileId, String, ChangeKind)],
) -> Vec<CommitGroup> {
    group_by_commit_at_base(commits, files, None)
}

/// Like [`group_by_commit`], with the captured comparison SHA so merges from
/// that revision can identify deleted files even in a truncated list.
pub fn group_by_commit_at_base(
    commits: &[CommitInfo],
    files: &[(FileId, String, ChangeKind)],
    range_base: Option<&str>,
) -> Vec<CommitGroup> {
    let touched = lineage::commits_by_path_at_base(commits, files, range_base);
    let mut groups: Vec<Vec<(FileId, String)>> = vec![Vec::new(); commits.len()];
    let mut other = Vec::new();
    for (id, path, _) in files {
        match touched.get(id) {
            Some(indexes) => {
                for &i in indexes {
                    groups[i].push((id.clone(), path.clone()));
                }
            }
            None => other.push((id.clone(), path.clone())),
        }
    }
    let mut out: Vec<_> = groups
        .into_iter()
        .enumerate()
        .filter(|(_, files)| !files.is_empty())
        .map(|(i, files)| (Some(i), files))
        .collect();
    if !other.is_empty() {
        out.push((None, other));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lineage::commits_by_path_at_base;

    fn commit(sha: &str, parent: Option<&str>, files: &[(&str, Option<&str>)]) -> CommitInfo {
        CommitInfo {
            sha: sha.into(),
            parent: parent.map(Into::into),
            other_parents: vec![],
            subject: format!("commit {sha}"),
            trailers: vec![],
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

    #[test]
    fn chips_follow_known_keys_only() {
        let mut c = commit(&"a".repeat(40), None, &[]);
        assert!(c.chips().is_empty());
        c.trailers.push(Trailer {
            key: "Amp-Thread-ID".into(),
            value: "T-1".into(),
        });
        c.trailers.push(Trailer {
            key: "Entire-Checkpoint".into(),
            value: "a1b2".into(),
        });
        assert_eq!(c.chips(), ["Entire checkpoint", "Amp thread"]);
        assert_eq!(
            agent_trailer("entire-checkpoint"),
            Some("Entire-Checkpoint")
        );
        assert_eq!(agent_trailer("Co-authored-by"), None);
    }

    #[test]
    fn root_commit_opens_against_the_empty_tree() {
        assert_eq!(
            commit(&"a".repeat(40), None, &[]).base(),
            Some(EMPTY_TREE_SHA1)
        );
        assert_eq!(
            commit(&"a".repeat(64), None, &[]).base(),
            Some(EMPTY_TREE_SHA256)
        );
        let parent = "b".repeat(40);
        assert_eq!(
            commit(&"a".repeat(40), Some(&parent), &[]).base(),
            Some(parent.as_str())
        );
        assert!(is_empty_tree(&EMPTY_TREE_SHA1.to_uppercase()));
        assert!(!is_empty_tree(&parent));
    }

    #[test]
    fn one_commit_opens_from_its_parent_in_the_same_repository() {
        let parent = "b".repeat(40);
        let mut list = CommitList {
            commits: vec![
                commit(&"a".repeat(40), None, &[]),
                commit(&"c".repeat(40), Some(&parent), &[]),
            ],
            truncated: false,
            root: Some("/repo".into()),
        };
        assert_eq!(
            list.open_request(0),
            Some(OpenRequest::LocalGit {
                root: "/repo".into(),
                base: EMPTY_TREE_SHA1.into(),
                head: "a".repeat(40),
            })
        );
        assert_eq!(
            list.open_request(1),
            Some(OpenRequest::LocalGit {
                root: "/repo".into(),
                base: parent,
                head: "c".repeat(40),
            })
        );
        assert_eq!(list.open_request(2), None);
        list.root = None;
        assert_eq!(list.open_request(1), None);
    }

    #[test]
    fn saved_commit_files_without_deletion_status_still_load() {
        let c: CommitInfo = serde_json::from_str(
            r#"{
            "sha":"c1", "parent":null, "subject":"rename",
            "files":[{"path":"new.rs","previous":"old.rs"},{"path":"gone.rs","deleted":true}]
        }"#,
        )
        .unwrap();
        assert!(c.other_parents.is_empty());
        assert!(!c.files[0].added && !c.files[0].deleted);
        assert_eq!(c.files[0].previous.as_deref(), Some("old.rs"));
        assert!(c.files[1].deleted && !c.files[1].added);
    }

    #[test]
    fn final_deletion_keeps_earlier_edits() {
        let mut deletion = commit("c2", Some("c1"), &[("gone.rs", None)]);
        deletion.files[0].deleted = true;
        let commits = [commit("c1", None, &[("gone.rs", None)]), deletion];
        let files = [(FileId("g".into()), "gone.rs".into(), ChangeKind::Deleted)];
        assert_eq!(commits_by_path(&commits, &files)[&files[0].0], [0, 1]);
    }

    #[test]
    fn sibling_deletion_does_not_hide_the_edit_before_a_rename() {
        let edit = commit("edit", None, &[("old", None)]);
        let rename = commit("move", Some("edit"), &[("new", Some("old"))]);
        let mut remove = commit("drop", Some("edit"), &[("old", None)]);
        remove.files[0].deleted = true;
        let mut join = commit("join", Some("move"), &[]);
        join.other_parents.push("drop".into());
        let mut commits = [edit, remove, rename, join];
        let files = [(FileId("n".into()), "new".into(), ChangeKind::Renamed)];
        for _ in 0..2 {
            for count in [3, 4] {
                assert_eq!(
                    commits_by_path(&commits[..count], &files)[&files[0].0],
                    [0, 1, 2]
                );
            }
            commits.swap(1, 2);
        }
    }

    #[test]
    fn merge_rename_keeps_edits_on_both_sides_of_an_unlisted_fork() {
        let main = commit("main", Some("advance"), &[("old", None)]);
        let side = commit("side", Some("fork"), &[("new", Some("old"))]);
        let mut join = commit("join", Some("main"), &[("new", Some("old"))]);
        join.other_parents.push("side".into());
        let files = [(FileId("n".into()), "new".into(), ChangeKind::Renamed)];
        let commits = [main, side, join];
        assert_eq!(commits_by_path(&commits, &files)[&files[0].0], [0, 1, 2]);
    }

    #[test]
    fn deleted_base_names_follow_a_merge_and_later_moves_but_not_replacements() {
        let work = commit("work", Some("fork"), &[("g", None)]);
        let mut merge = commit("merge", Some("work"), &[("h", Some("g")), ("n", None)]);
        merge.files[1].added = true;
        merge.other_parents.push("base".into());
        let moved = commit("move", Some("merge"), &[("next", Some("h"))]);
        // A type change has two records and two range IDs at the same path.
        let mut replace = commit("replace", Some("move"), &[("n", None), ("n", None)]);
        replace.files[0].deleted = true;
        replace.files[1].added = true;
        let mut end = commit("end", Some("replace"), &[("next", None), ("n", None)]);
        end.files[0].deleted = true;
        let commits = [work, merge, moved, replace, end];
        let files = [
            (FileId("guide".into()), "h".into(), ChangeKind::Deleted),
            (FileId("old".into()), "n".into(), ChangeKind::Deleted),
            (FileId("new".into()), "n".into(), ChangeKind::Added),
        ];
        let groups = commits_by_path_at_base(&commits, &files, Some("base"));
        assert_eq!(groups[&files[0].0], [0, 1, 2, 4]);
        assert_eq!(groups[&files[1].0], [1, 3]);
        assert_eq!(groups[&files[2].0], [3, 4]);
    }

    #[test]
    fn an_unlisted_parent_does_not_override_a_listed_side_or_a_known_deletion() {
        let mut first = commit("first", Some("fork"), &[("notes", None)]);
        first.files[0].deleted = true;
        let mut side = commit("side", Some("fork"), &[("draft", None)]);
        side.files[0].added = true;
        let mut merge = commit("merge", Some("first"), &[("notes", None), ("draft", None)]);
        merge.files.iter_mut().for_each(|f| f.added = true);
        merge.other_parents = vec!["outside".into(), "side".into()];
        let mut drop = commit("drop", Some("merge"), &[("notes", None)]);
        drop.files[0].deleted = true;
        let files = [
            (FileId("notes".into()), "notes".into(), ChangeKind::Deleted),
            (FileId("draft".into()), "draft".into(), ChangeKind::Added),
        ];
        let groups = commits_by_path_at_base(&[first, side, merge, drop], &files, Some("outside"));
        assert_eq!(groups[&files[0].0], [0]);
        assert_eq!(groups[&files[1].0], [1, 2]);
    }

    #[test]
    fn an_omitted_side_addition_cannot_claim_a_deleted_original() {
        let work = commit("work", Some("omitted deletion"), &[]);
        let mut merge = commit("merge", Some("work"), &[("n", None)]);
        merge.other_parents.push("replacement".into());
        merge.files[0].added = true;
        let mut drop = commit("drop", Some("merge"), &[("n", None)]);
        drop.files[0].deleted = true;
        let files = [(FileId("original".into()), "n".into(), ChangeKind::Deleted)];
        let mut commits = [work, merge, drop];
        assert!(commits_by_path_at_base(&commits, &files, Some("base")).is_empty());
        assert!(commits_by_path(&commits, &files).is_empty());
        commits[1].other_parents.push("base".into());
        assert!(commits_by_path_at_base(&commits, &files, Some("base")).is_empty());
    }

    #[test]
    fn parallel_imports_of_the_same_base_share_deleted_destinations() {
        let import = |sha| {
            let mut c = commit(sha, Some("fork"), &[("h", Some("g")), ("n", None)]);
            c.files[1].added = true;
            c.other_parents.push("base".into());
            c
        };
        let mut join = commit("join", Some("left"), &[]);
        join.other_parents.push("right".into());
        let mut drop = commit("drop", Some("join"), &[("h", None), ("n", None)]);
        drop.files.iter_mut().for_each(|f| f.deleted = true);
        let mut commits = [import("left"), import("right"), join, drop];
        let files = [
            (FileId("guide".into()), "h".into(), ChangeKind::Deleted),
            (FileId("notes".into()), "n".into(), ChangeKind::Deleted),
        ];
        for _ in 0..2 {
            let groups = commits_by_path_at_base(&commits, &files, Some("base"));
            for (id, ..) in &files {
                assert_eq!(groups[id], [0, 1, 3]);
            }
            commits.swap(0, 1);
        }
    }

    #[test]
    fn sibling_edits_of_the_base_keep_the_import_and_deletion() {
        let names = [("h", None), ("n", None)];
        let mut import = commit("import", Some("fork"), &[("h", Some("g")), ("n", None)]);
        import.files[1].added = true;
        import.other_parents.push("base".into());
        let mut drop = commit("drop", Some("import"), &names);
        drop.files.iter_mut().for_each(|f| f.deleted = true);
        let edit = commit("edit", Some("base"), &names);
        let restore = commit("restore", Some("edit"), &names);
        let mut join = commit("join", Some("drop"), &[]);
        join.other_parents.push("restore".into());
        let files = [
            (FileId("guide".into()), "h".into(), ChangeKind::Deleted),
            (FileId("notes".into()), "n".into(), ChangeKind::Deleted),
        ];
        let mut reuse = commit("reuse", Some("join"), &names);
        reuse.files.iter_mut().for_each(|f| f.added = true);
        reuse.other_parents.push("other".into());
        let mut remove = commit("remove", Some("reuse"), &names);
        remove.files.iter_mut().for_each(|f| f.deleted = true);
        let mut commits = [import, drop, edit, restore, join, reuse, remove];
        for _ in 0..2 {
            for count in [5, 7] {
                let groups = commits_by_path_at_base(&commits[..count], &files, Some("base"));
                for (id, ..) in &files {
                    assert_eq!(groups[id], [0, 1, 2, 3]);
                }
            }
            commits[..4].rotate_left(2);
        }
    }

    #[test]
    fn merging_an_already_inherited_base_cannot_revive_a_deleted_original() {
        let mut first = commit("first", Some("base"), &[("n", None)]);
        first.files[0].deleted = true;
        let mut replace = commit("replace", Some("first"), &[("n", None)]);
        replace.files[0].added = true;
        replace.other_parents.push("base".into());
        let mut drop = commit("drop", Some("replace"), &[("n", None)]);
        drop.files[0].deleted = true;
        let files = [(FileId("original".into()), "n".into(), ChangeKind::Deleted)];
        let groups = commits_by_path_at_base(&[first, replace, drop], &files, Some("base"));
        assert_eq!(groups[&files[0].0], [0]);
    }

    #[test]
    fn a_partial_history_cannot_identify_competing_imports_by_name_alone() {
        let mut commits = Vec::new();
        for i in 1..=COMMIT_LIMIT {
            let mut c = commit(&i.to_string(), Some(&(i - 1).to_string()), &[("n", None)]);
            if i % 2 == 1 {
                c.other_parents.push(format!("outside-{i}"));
                c.files[0].added = true;
            } else {
                c.files[0].deleted = true;
            }
            commits.push(c);
        }
        let files = [(FileId("n".into()), "n".into(), ChangeKind::Deleted)];
        assert!(commits_by_path(&commits, &files).is_empty());
        assert!(commits_by_path_at_base(&commits, &files, Some("base")).is_empty());
    }

    #[test]
    fn a_merge_or_gap_does_not_undo_a_proven_introduction() {
        let old = commit("old", Some("unlisted"), &[("a", None)]);
        let mut remove = commit("drop", Some("old"), &[("a", None)]);
        remove.files[0].deleted = true;
        let mut add = commit("add", Some("drop"), &[("a", None)]);
        add.files[0].added = true;
        let rename = commit("move", Some("add"), &[("b", Some("a"))]);
        let mut commits = [old, remove, add, rename];
        let files = [(FileId("b".into()), "b".into(), ChangeKind::Added)];
        let id = &files[0].0;
        assert_eq!(commits_by_path(&commits, &files)[id], [2, 3]);
        commits[2].other_parents.push("unlisted".into());
        assert_eq!(commits_by_path(&commits, &files)[id], [2, 3]);
        assert_eq!(
            commits_by_path_at_base(&commits, &files, Some("unlisted"))[id],
            [2, 3]
        );
        commits[2].other_parents.clear();
        commits[2].parent = Some("other".into());
        assert_eq!(commits_by_path(&commits, &files)[id], [2, 3]);
    }

    #[test]
    fn a_merge_addition_cannot_import_an_unchanged_name_from_before_the_fork() {
        let edit = commit("edit", Some("base"), &[("a", None)]);
        let mut drop = commit("drop", Some("edit"), &[("a", None)]);
        drop.files[0].deleted = true;
        let side = commit("side", Some("edit"), &[("other", None)]);
        let mut join = commit("join", Some("drop"), &[("a", None)]);
        join.files[0].added = true;
        join.other_parents.push("side".into());
        let mut commits = [edit, drop, side, join];
        let files = [(FileId("a".into()), "a".into(), ChangeKind::Modified)];
        for _ in 0..2 {
            assert_eq!(commits_by_path(&commits, &files)[&files[0].0], [3]);
            commits.swap(1, 2);
        }
    }

    #[test]
    fn shifting_names_keeps_only_distinct_memberships_even_with_a_merge() {
        for n in [250, 500, 1000, 9999] {
            check_shift(n);
        }
    }

    fn check_shift(n: usize) {
        let mut out = commit("out", Some("base"), &[]);
        let mut back = commit("back", Some("out"), &[]);
        let mut files = Vec::new();
        for i in 0..n {
            let name = i.to_string();
            let temp = format!("tmp{i}");
            let next = (i + 1).to_string();
            out.files.push(CommitFile {
                path: temp.clone(),
                previous: Some(name),
                added: false,
                deleted: false,
            });
            back.files.push(CommitFile {
                path: next.clone(),
                previous: Some(temp),
                added: false,
                deleted: false,
            });
            files.push((FileId(next.clone()), next, ChangeKind::Modified));
        }
        let mut reuse = commit("reuse", Some("back"), &[("0", None)]);
        reuse.files[0].added = true;
        files.push((FileId("zero".into()), "0".into(), ChangeKind::Added));
        let mut join = commit("join", Some("reuse"), &[]);
        join.other_parents.push("base".into());
        let commits = [out, back, reuse, join];
        for count in [3, 4] {
            let groups = commits_by_path(&commits[..count], &files);
            let capacity: usize = groups.values().map(Vec::capacity).sum();
            assert!(capacity <= 4 * files.len(), "{capacity} retained indexes");
            assert_eq!(groups.values().map(Vec::len).sum::<usize>(), 2 * n + 1);
            assert_eq!(groups[&files[n].0], [2]);
            for (id, _, _) in &files[..n] {
                assert_eq!(groups[id], [0, 1]);
            }
        }
    }

    #[test]
    fn deleted_original_follows_two_moves_but_not_a_later_reuse() {
        let mut drop = commit("drop", Some("second"), &[("c", None)]);
        drop.files[0].deleted = true;
        let mut reuse = commit("reuse", Some("drop"), &[("a", None)]);
        reuse.files[0].added = true;
        let mut end = commit("end", Some("reuse"), &[("a", None)]);
        end.files[0].deleted = true;
        let commits = [
            commit("first", Some("base"), &[("b", Some("a"))]),
            commit("second", Some("first"), &[("c", Some("b"))]),
            drop,
            reuse,
            end,
        ];
        let files = [(FileId("a".into()), "a".into(), ChangeKind::Deleted)];
        assert_eq!(commits_by_path(&commits, &files)[&files[0].0], [0, 1, 2]);
        // The listed suffix has only the replacement, not the deleted original.
        assert_eq!(
            group_by_commit(&commits[3..], &files),
            [(None, vec![(FileId("a".into()), "a".into())])]
        );
    }

    #[test]
    fn grouping_follows_renames_to_the_head_path() {
        let commits = [
            commit("c1", None, &[("old.rs", None), ("lib.rs", None)]),
            commit("c2", Some("c1"), &[("new.rs", Some("old.rs"))]),
            commit("c3", Some("c2"), &[]),
        ];
        let files = [
            (
                FileId("n".into()),
                "new.rs".to_string(),
                ChangeKind::Renamed,
            ),
            (
                FileId("l".into()),
                "lib.rs".to_string(),
                ChangeKind::Modified,
            ),
            (
                FileId("x".into()),
                "untouched.rs".to_string(),
                ChangeKind::Deleted,
            ),
        ];
        let groups = group_by_commit(&commits, &files);
        let shape: Vec<(Option<usize>, Vec<&str>)> = groups
            .iter()
            .map(|(c, f)| (*c, f.iter().map(|(_, p)| p.as_str()).collect()))
            .collect();
        assert_eq!(
            shape,
            [
                (Some(0), vec!["new.rs", "lib.rs"]),
                (Some(1), vec!["new.rs"]),
                (None, vec!["untouched.rs"]),
            ]
        );
    }
}
