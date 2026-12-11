//! A small directory tree where filters keep ancestors and file identity unchanged.
use crate::domain::FileId;
use std::collections::{BTreeMap, HashMap, HashSet};
#[derive(Debug, Clone)]
pub struct TreeRow {
    pub path: String,
    pub label: String,
    /// Dimmed folder path shown before `label` when a single-file folder is folded into its file row.
    pub prefix: String,
    pub depth: usize,
    pub file: Option<FileId>,
    pub expanded: bool,
    /// Full path a renamed or copied file came from.
    pub old_path: Option<String>,
    /// For a group header in [`grouped_rows`], the index of the commit the group holds.
    pub commit: Option<usize>,
}
#[derive(Default, Debug)]
struct Directory {
    dirs: BTreeMap<String, Directory>,
    // Display names can collide for distinct Git paths; keep file identity in the key.
    files: BTreeMap<(String, FileId), String>,
}
#[derive(Default, Debug)]
pub struct FileTree {
    entries: Vec<(FileId, String)>,
    old_paths: HashMap<FileId, String>,
}
impl FileTree {
    pub fn new(entries: Vec<(FileId, String)>) -> Self {
        Self {
            entries,
            old_paths: HashMap::new(),
        }
    }
    /// Where renamed or copied files came from; a filter also matches these paths.
    pub fn with_old_paths(mut self, old_paths: HashMap<FileId, String>) -> Self {
        self.old_paths = old_paths;
        self
    }
    pub fn rows(&self, collapsed: &HashSet<String>, query: &str) -> Vec<TreeRow> {
        let query = query.to_lowercase();
        let mut root = Directory::default();
        for (id, path) in &self.entries {
            let old = self.old_paths.get(id);
            if !path.to_lowercase().contains(&query)
                && !old.is_some_and(|o| o.to_lowercase().contains(&query))
            {
                continue;
            }
            let mut parts = path.split('/').peekable();
            let mut dir = &mut root;
            while let Some(part) = parts.next() {
                if parts.peek().is_none() {
                    dir.files.insert((part.into(), id.clone()), path.clone());
                    break;
                }
                dir = dir.dirs.entry(part.into()).or_default();
            }
        }
        let mut rows = vec![];
        flatten(
            &root,
            "",
            0,
            collapsed,
            !query.is_empty(),
            &self.old_paths,
            &mut rows,
        );
        rows
    }
}
fn flatten(
    dir: &Directory,
    parent: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    filtering: bool,
    old: &HashMap<FileId, String>,
    rows: &mut Vec<TreeRow>,
) {
    for (name, child) in &dir.dirs {
        let mut label = name.clone();
        let mut path = if parent.is_empty() {
            name.clone()
        } else {
            format!("{parent}/{name}")
        };
        let mut node = child;
        while node.files.is_empty() && node.dirs.len() == 1 {
            let (name, child) = node.dirs.first_key_value().unwrap();
            label.push('/');
            label.push_str(name);
            path.push('/');
            path.push_str(name);
            node = child;
        }
        if node.dirs.is_empty() && node.files.len() == 1 {
            let ((name, id), file_path) = node.files.first_key_value().unwrap();
            rows.push(TreeRow {
                path: file_path.clone(),
                label: name.clone(),
                prefix: format!("{label}/"),
                depth,
                file: Some(id.clone()),
                expanded: false,
                old_path: old.get(id).cloned(),
                commit: None,
            });
            continue;
        }
        let expanded = filtering || !collapsed.contains(&path);
        rows.push(TreeRow {
            path: path.clone(),
            label,
            prefix: String::new(),
            depth,
            file: None,
            expanded,
            old_path: None,
            commit: None,
        });
        if expanded {
            flatten(node, &path, depth + 1, collapsed, filtering, old, rows);
        }
    }
    for ((name, id), path) in &dir.files {
        rows.push(TreeRow {
            path: path.clone(),
            label: name.clone(),
            prefix: String::new(),
            depth,
            file: Some(id.clone()),
            expanded: false,
            old_path: old.get(id).cloned(),
            commit: None,
        });
    }
}

/// Files gathered under one header row, such as the commit that touched them.
#[derive(Debug, Clone)]
pub struct RowGroup {
    /// Collapses the group. It starts with NUL, which no repository path contains, so it cannot
    /// name a folder.
    pub key: String,
    pub label: String,
    pub commit: Option<usize>,
    pub files: Vec<(FileId, String)>,
}

/// A header row per group, then the group's files one level in, each with its folder as a
/// dimmed prefix. A query keeps the matching files and drops the groups left empty.
pub fn grouped_rows(
    groups: &[RowGroup],
    old_paths: &HashMap<FileId, String>,
    collapsed: &HashSet<String>,
    query: &str,
) -> Vec<TreeRow> {
    let query = query.to_lowercase();
    let mut rows = vec![];
    for group in groups {
        let files: Vec<_> = group
            .files
            .iter()
            .filter(|(id, path)| {
                path.to_lowercase().contains(&query)
                    || old_paths
                        .get(id)
                        .is_some_and(|o| o.to_lowercase().contains(&query))
            })
            .collect();
        if files.is_empty() {
            continue;
        }
        let expanded = !query.is_empty() || !collapsed.contains(&group.key);
        rows.push(TreeRow {
            path: group.key.clone(),
            label: group.label.clone(),
            prefix: String::new(),
            depth: 0,
            file: None,
            expanded,
            old_path: None,
            commit: group.commit,
        });
        if !expanded {
            continue;
        }
        for (id, path) in files {
            let (prefix, label) = match path.rsplit_once('/') {
                Some((dir, name)) => (format!("{dir}/"), name.to_owned()),
                None => (String::new(), path.clone()),
            };
            rows.push(TreeRow {
                path: path.clone(),
                label,
                prefix,
                depth: 1,
                file: Some(id.clone()),
                expanded: false,
                old_path: old_paths.get(id).cloned(),
                commit: None,
            });
        }
    }
    rows
}
