use diffz_core::{
    domain::FileId,
    file_tree::{FileTree, RowGroup, TreeRow, grouped_rows},
};
use gpui_kit::{App, Bounds, FocusHandle, ListAlignment, ListState, Pixels, Window, px};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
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
    painted_cursor: Rc<Cell<Option<usize>>>,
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
            painted_cursor: Default::default(),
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

    /// Measure after the list lays out. A wheel scroll changes the rows in
    /// view, but only a change in available height calls for another reveal.
    pub(crate) fn track_cursor(
        &self,
        cursor: Option<usize>,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let list = self.list.clone();
        let old = list.viewport_bounds();
        // During a live resize the next layout can arrive before the reveal
        // has painted. Use the current scroll position in the old viewport.
        let follow = old.size.height < crate::design::ROW_HEIGHT
            || cursor.is_some_and(|i| row_fits(&list, i, old));
        let painted = self.painted_cursor.clone();
        move |_, window, _| {
            let visible = cursor.filter(|&i| row_visible(&list, i, window));
            painted.set(visible);
            if let Some(i) = cursor
                && follow
                && visible.is_none()
                && old.size.height != list.viewport_bounds().size.height
                && i < list.item_count()
            {
                reveal_row(&list, i);
                window.request_animation_frame();
            }
        }
    }

    pub(crate) fn cursor_visible(&self, window: &Window) -> bool {
        // A scroll can change the logical offset before the next paint.
        self.painted_cursor.get() == Some(self.cursor)
            && row_visible(&self.list, self.cursor, window)
    }

    pub(crate) fn reveal_if_clipped(&self, index: usize, window: &Window) -> bool {
        if row_visible(&self.list, index, window) {
            return false;
        }
        reveal_row(&self.list, index);
        true
    }

    pub(crate) fn reveal_cursor(&self) {
        reveal_row(&self.list, self.cursor);
    }

    pub(crate) fn reveal(&mut self, id: &FileId) {
        if self.rows.get(self.cursor).and_then(|r| r.file.as_ref()) == Some(id) {
            self.reveal_cursor();
        } else if let Some(i) = self
            .rows
            .iter()
            .position(|row| row.file.as_ref() == Some(id))
        {
            self.cursor = i;
            self.reveal_cursor();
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
        self.painted_cursor = Default::default();
        self.list = ListState::new(self.rows.len(), ListAlignment::Top, px(180.));
    }
}

fn row_visible(list: &ListState, index: usize, window: &Window) -> bool {
    let window = Bounds::new(Default::default(), window.viewport_size());
    row_fits(list, index, list.viewport_bounds().intersect(&window))
}

fn row_fits(list: &ListState, index: usize, viewport: Bounds<Pixels>) -> bool {
    list.bounds_for_item(index)
        .is_some_and(|row| row.intersect(&viewport) == row)
}

fn reveal_row(list: &ListState, index: usize) {
    if index >= list.item_count() {
        return;
    }
    if list.bounds_for_item(index).is_some() {
        list.scroll_to_reveal_item(index);
    } else {
        // The list cannot sum the heights of unmeasured rows on a long jump.
        let mut top = list.logical_scroll_top();
        top.item_ix = index;
        top.offset_in_item = px(0.);
        list.scroll_to(top);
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
