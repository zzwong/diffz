//! The commits of a local compare, with the agent provenance their trailers record.
use crate::{domain::FileId, patch::ChangeKind, provider::OpenRequest};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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
    /// A first-parent diff can repeat changes made on another branch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merge: bool,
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

/// Indexes of listed commits touching each range path, oldest first, once per commit.
/// A deleted path names the file at the base. Every other path names the file at the head.
pub fn commits_by_path<'a>(
    commits: &'a [CommitInfo],
    files: &'a [(FileId, String, ChangeKind)],
) -> HashMap<&'a str, Vec<usize>> {
    let linear = !commits.iter().any(|c| c.merge)
        && commits
            .windows(2)
            .all(|pair| pair[1].parent.as_ref() == Some(&pair[0].sha));
    let mut paths = if linear {
        linear_touches(commits, files)
    } else {
        branch_touches(commits, files)
    };
    for indexes in paths.values_mut() {
        indexes.sort_unstable();
        indexes.dedup();
    }
    paths
}

/// Walk from both endpoints: a temporary replacement can itself end in a deletion.
fn linear_touches<'a>(
    commits: &[CommitInfo],
    files: &'a [(FileId, String, ChangeKind)],
) -> HashMap<&'a str, Vec<usize>> {
    let mut paths: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut originals = HashMap::new();
    let mut heads = HashMap::new();
    for (_, path, kind) in files {
        let active = if *kind == ChangeKind::Deleted {
            &mut originals
        } else {
            &mut heads
        };
        active.insert(path.as_str(), path.as_str());
    }
    for (i, c) in commits.iter().enumerate() {
        if originals.is_empty() {
            break;
        }
        for f in &c.files {
            // A truncated log may start after the original left this path.
            if f.added || f.previous.is_some() {
                originals.remove(f.path.as_str());
            }
            let source = f.previous.as_deref().unwrap_or(&f.path);
            if let Some(original) = originals.remove(source) {
                paths.entry(original).or_default().push(i);
                if !f.deleted {
                    originals.insert(&f.path, original);
                }
            }
        }
    }
    for (i, c) in commits.iter().enumerate().rev() {
        for f in &c.files {
            if let Some(head) = heads.remove(f.path.as_str()) {
                paths.entry(head).or_default().push(i);
                if !f.added {
                    heads.insert(f.previous.as_deref().unwrap_or(&f.path), head);
                }
            }
        }
    }
    paths
}

/// Sibling order is not ancestry. Keep all touches of each possible name, even if that
/// includes a reuse: a merge can repeat a branch's addition or deletion in its own diff.
fn branch_touches<'a>(
    commits: &'a [CommitInfo],
    files: &'a [(FileId, String, ChangeKind)],
) -> HashMap<&'a str, Vec<usize>> {
    let mut by_name: HashMap<&str, Vec<(usize, &CommitFile)>> = HashMap::new();
    for (i, c) in commits.iter().enumerate() {
        for f in &c.files {
            by_name.entry(&f.path).or_default().push((i, f));
            if let Some(previous) = &f.previous {
                by_name.entry(previous).or_default().push((i, f));
            }
        }
    }
    let mut paths: HashMap<&str, Vec<usize>> = HashMap::new();
    for (_, path, kind) in files {
        let mut pending = vec![path.as_str()];
        let mut seen = HashSet::new();
        while let Some(name) = pending.pop() {
            if !seen.insert(name) {
                continue;
            }
            for &(i, f) in by_name.get(name).into_iter().flatten() {
                let old = f.previous.as_deref().unwrap_or(&f.path);
                let (from, to) = if *kind == ChangeKind::Deleted {
                    (old, f.path.as_str())
                } else {
                    (f.path.as_str(), old)
                };
                if name == from {
                    paths.entry(path).or_default().push(i);
                    if to != from {
                        pending.push(to);
                    }
                }
            }
        }
    }
    paths
}

/// The index of a commit, or `None` for files no listed commit touched, with the files under it.
pub type CommitGroup = (Option<usize>, Vec<(FileId, String)>);

/// `files` grouped under the commits that touched them, oldest commit first, then the files no
/// listed commit touched under `None`. A file several commits touched is in each of their groups;
/// a commit that touched none of `files` has no group.
pub fn group_by_commit(
    commits: &[CommitInfo],
    files: &[(FileId, String, ChangeKind)],
) -> Vec<CommitGroup> {
    let touched = commits_by_path(commits, files);
    let mut groups: Vec<Vec<(FileId, String)>> = vec![Vec::new(); commits.len()];
    let mut other = Vec::new();
    for (id, path, _) in files {
        match touched.get(path.as_str()) {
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

    fn commit(sha: &str, parent: Option<&str>, files: &[(&str, Option<&str>)]) -> CommitInfo {
        CommitInfo {
            sha: sha.into(),
            parent: parent.map(Into::into),
            merge: false,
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
        assert!(!c.merge);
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
        assert_eq!(commits_by_path(&commits, &files)["gone.rs"], [0, 1]);
    }

    #[test]
    fn sibling_deletion_does_not_hide_the_edit_before_a_rename() {
        let edit = commit("edit", None, &[("old", None)]);
        let rename = commit("move", Some("edit"), &[("new", Some("old"))]);
        let mut remove = commit("drop", Some("edit"), &[("old", None)]);
        remove.files[0].deleted = true;
        let mut commits = [edit, remove, rename];
        let files = [(FileId("n".into()), "new".into(), ChangeKind::Renamed)];
        for _ in 0..2 {
            assert_eq!(commits_by_path(&commits, &files)["new"], [0, 1, 2]);
            commits.swap(1, 2);
        }
    }

    #[test]
    fn only_a_continuous_history_proves_an_introduction_before_a_rename() {
        let old = commit("old", Some("unlisted"), &[("a", None)]);
        let mut remove = commit("drop", Some("old"), &[("a", None)]);
        remove.files[0].deleted = true;
        let mut add = commit("add", Some("drop"), &[("a", None)]);
        add.files[0].added = true;
        let rename = commit("move", Some("add"), &[("b", Some("a"))]);
        let mut commits = [old, remove, add, rename];
        let files = [(FileId("b".into()), "b".into(), ChangeKind::Added)];
        assert_eq!(commits_by_path(&commits, &files)["b"], [2, 3]);
        commits[2].merge = true;
        assert_eq!(commits_by_path(&commits, &files)["b"], [0, 1, 2, 3]);
        commits[2].merge = false;
        commits[2].parent = Some("other".into());
        assert_eq!(commits_by_path(&commits, &files)["b"], [0, 1, 2, 3]);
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
        assert_eq!(commits_by_path(&commits, &files)["a"], [0, 1, 2]);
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
