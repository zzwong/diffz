use diffz_core::{
    domain::FileId,
    file_tree::{FileTree, RowGroup, TreeRow, grouped_rows},
};
use gpui_kit::{FocusHandle, ListAlignment, ListState, px};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

struct CommitTree {
    groups: Vec<RowGroup>,
    old_paths: HashMap<FileId, String>,
}

pub(crate) struct FileBrowserState {
    grouped: Option<CommitTree>,
    pub rows: Arc<Vec<diffz_core::file_tree::TreeRow>>,
    pub collapsed: HashSet<String>,
    pub hide_reviewed: bool,
    pub cursor: usize,
    pub focus: FocusHandle,
    pub reviewed_filter_focus: FocusHandle,
    pub list: ListState,
    pub visible_files: Vec<FileId>,
}

impl FileBrowserState {
    pub(crate) fn new(focus: FocusHandle, reviewed_filter_focus: FocusHandle) -> Self {
        Self {
            grouped: None,
            rows: Arc::new(vec![]),
            collapsed: Default::default(),
            hide_reviewed: false,
            cursor: 0,
            focus,
            reviewed_filter_focus,
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            visible_files: vec![],
        }
    }

    /// Walk the filtered, deduplicated order before hiding the file just marked.
    pub(crate) fn next_unreviewed(
        &self,
        current: &FileId,
        marks: &diffz_core::domain::Preferences,
    ) -> Option<FileId> {
        let files = &self.visible_files;
        let start = files
            .iter()
            .position(|id| id == current)
            .map_or(0, |i| i + 1);
        files[start..]
            .iter()
            .chain(&files[..start])
            .find(|id| *id != current && !marks.reviewed(id))
            .cloned()
    }

    /// Navigation includes folded rows. Open just the target's ancestors so
    /// another Space acts on the file the reader now shows.
    pub(crate) fn expand_for(&mut self, file: &diffz_core::patch::FileChange) -> bool {
        if self.collapsed.is_empty() || self.rows.iter().any(|r| r.file.as_ref() == Some(&file.id))
        {
            return false;
        }
        if let Some(tree) = &self.grouped {
            return tree
                .groups
                .iter()
                .find(|group| group.files.iter().any(|(id, _)| id == &file.id))
                .is_some_and(|group| self.collapsed.remove(&group.key));
        }
        let path = file.display_path();
        let before = self.collapsed.len();
        self.collapsed.retain(|folder| {
            !path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/'))
        });
        before != self.collapsed.len()
    }

    pub(crate) fn reveal(&mut self, id: &FileId) {
        if self.rows.get(self.cursor).and_then(|r| r.file.as_ref()) == Some(id) {
            self.list.scroll_to_reveal_item(self.cursor);
        } else if let Some(i) = self
            .rows
            .iter()
            .position(|row| row.file.as_ref() == Some(id))
        {
            self.cursor = i;
            self.list.scroll_to_reveal_item(i);
        }
    }

    pub(crate) fn rebuild(
        &mut self,
        entries: Vec<(FileId, String)>,
        old_paths: HashMap<FileId, String>,
        query: &str,
    ) {
        self.grouped = None;
        let (visible_files, rows) = project(entries, old_paths, &self.collapsed, query);
        self.show(visible_files, rows);
    }

    /// Lists the files under group headers. A file in several groups is visited once, where it
    /// first appears.
    pub(crate) fn rebuild_grouped(
        &mut self,
        groups: Vec<RowGroup>,
        old_paths: HashMap<FileId, String>,
        query: &str,
    ) {
        self.grouped = Some(CommitTree { groups, old_paths });
        self.filter_grouped(query);
    }

    /// Typing changes only the projection. Reuse the snapshot's commit attribution
    /// until the source, release filter or grouping changes.
    pub(crate) fn filter_grouped(&mut self, query: &str) -> bool {
        let Some(CommitTree { groups, old_paths }) = &self.grouped else {
            return false;
        };
        let mut seen = HashSet::new();
        let visible_files = grouped_rows(groups, old_paths, &HashSet::new(), query)
            .into_iter()
            .filter_map(|row| row.file)
            .filter(|id| seen.insert(id.clone()))
            .collect();
        let rows = grouped_rows(groups, old_paths, &self.collapsed, query);
        self.show(visible_files, rows);
        true
    }

    fn show(&mut self, visible_files: Vec<FileId>, rows: Vec<TreeRow>) {
        self.visible_files = visible_files;
        self.rows = Arc::new(rows);
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.list = ListState::new(self.rows.len(), ListAlignment::Top, px(180.));
    }
}

fn project(
    entries: Vec<(FileId, String)>,
    old_paths: HashMap<FileId, String>,
    collapsed: &HashSet<String>,
    query: &str,
) -> (Vec<FileId>, Vec<TreeRow>) {
    let tree = FileTree::new(entries).with_old_paths(old_paths);
    let visible_files = tree
        .rows(&Default::default(), query)
        .into_iter()
        .filter_map(|row| row.file)
        .collect();
    (visible_files, tree.rows(collapsed, query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_tree_keeps_matching_files_in_navigation() {
        let entries = vec![
            (FileId("a".into()), "src/a.rs".into()),
            (FileId("b".into()), "src/b.rs".into()),
        ];
        let collapsed = HashSet::from(["src".to_string()]);
        let (visible, rows) = project(entries.clone(), HashMap::new(), &collapsed, "");
        assert_eq!(visible, vec![FileId("a".into()), FileId("b".into())]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "src");

        let (visible, rows) = project(entries, HashMap::new(), &collapsed, "a.rs");
        assert_eq!(visible, vec![FileId("a".into())]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].prefix, "src/");
    }
}
