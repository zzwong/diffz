use crate::design::{ROW_HEIGHT, SPACE_2};
use crate::icons::AppIcon;
use diffz_core::{
    domain::FileId,
    file_tree::{FileTree, RowGroup, TreeRow, grouped_rows},
};
use gpui_kit::{App, Bounds, FocusHandle, ListAlignment, ListState, Pixels, Window, px};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

/// The trailing whole-file noise group's key, shared with the ungrouped tree.
pub(crate) const NOISE_GROUP_KEY: &str = "\0noise";

struct CommitTree {
    groups: Vec<RowGroup>,
    old_paths: HashMap<FileId, String>,
    open: HashMap<String, FocusHandle>,
}

pub(crate) struct FileBrowserState {
    grouped: Option<CommitTree>,
    pub rows: Arc<Vec<TreeRow>>,
    pub icons: Arc<[Option<AppIcon>]>,
    pub collapsed: HashSet<String>,
    pub hide_reviewed: bool,
    pub filter_open: bool,
    pub cursor: usize,
    pub projection: usize,
    rendered_stops: Rc<BTreeMap<usize, FocusHandle>>,
    pub commit_stops: Rc<BTreeMap<usize, FocusHandle>>,
    last_focus: Cell<Option<usize>>,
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
            icons: Arc::default(),
            collapsed: Default::default(),
            hide_reviewed: false,
            filter_open: false,
            cursor: 0,
            projection: 0,
            rendered_stops: Default::default(),
            commit_stops: Default::default(),
            last_focus: Default::default(),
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

    pub(crate) fn focused_commit(&self, handle: Option<&FocusHandle>) -> Option<usize> {
        let handle = handle?;
        self.commit_stops
            .iter()
            .find_map(|(&i, f)| (f == handle).then_some(i))
    }

    /// Filters can run inside input handlers, where with_window cannot
    /// re-enter the window. Resolve both targets before replacing its nodes.
    pub(crate) fn restore_focus(
        &mut self,
        opener: &mut Option<FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if Rc::ptr_eq(&self.rendered_stops, &self.commit_stops) {
            return;
        }
        let old = std::mem::replace(&mut self.rendered_stops, self.commit_stops.clone());
        let gone = |f: &FocusHandle| {
            old.values().any(|h| h == f) && self.focused_commit(Some(f)).is_none()
        };
        if opener.as_ref().is_some_and(gone) {
            *opener = Some(self.focus.clone());
        }
        if window.focused(cx).as_ref().is_some_and(gone) {
            self.focus.focus(window, cx);
            self.reveal_cursor();
        }
    }

    pub(crate) fn take_open_handles(&mut self) -> HashMap<String, FocusHandle> {
        self.grouped
            .take()
            .map(|tree| tree.open)
            .unwrap_or_default()
    }

    /// Tab order includes unpainted headers, not just this screenful.
    pub(crate) fn step_commit(&self, backwards: bool, window: &mut Window, cx: &mut App) {
        let stops = &self.commit_stops;
        let row = self.focused_commit(window.focused(cx).as_ref());
        let next = match (row, backwards) {
            (Some(i), true) => stops.range(..i).next_back(),
            (Some(i), false) => stops.range(i + 1..).next(),
            (None, false) => stops.first_key_value(),
            (None, true) => None,
        };
        if let Some((_, focus)) = next {
            focus.focus(window, cx);
        } else if backwards {
            // GPUI paints an offscreen focused item after the visible ones.
            // At the first commit, step past those rows to leave the list.
            for _ in 0..=stops.len() {
                window.focus_prev(cx);
                if !stops.values().any(|f| f.is_focused(window)) {
                    break;
                }
            }
        } else {
            window.focus_next(cx);
        }
    }

    /// Follow the exact occurrence on keyboard entry. While a panel borrows
    /// focus its opener remains the target, so dismissal preserves wheel scroll.
    pub(crate) fn track_focus(
        &self,
        opener: Option<&FocusHandle>,
        window: &Window,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let open = self.focused_commit(opener);
        let target = open.or_else(|| (opener == Some(&self.focus)).then_some(self.cursor));
        let list = self.list.clone();
        // A pointer press can focus the tree before the click sets its cursor.
        // Moving the old cursor into view then would move the pressed row away.
        let entered = self.last_focus.replace(target) != target && window.last_input_was_keyboard();
        if entered && let Some(i) = target {
            reveal_row(&list, i, open.is_some());
        }
        let old = list.viewport_bounds();
        // During a live resize the next layout can arrive before the reveal
        // has painted. Use the current scroll position in the old viewport.
        let follow = entered
            || old.size.height < ROW_HEIGHT
            || target.is_some_and(|i| row_fits(&list, i, old));
        move |_, window, _| {
            if let Some(i) = target
                && !row_visible(&list, i, window)
                && follow
                && old.size.height != list.viewport_bounds().size.height
                && i < list.item_count()
            {
                reveal_row(&list, i, open.is_some());
                window.request_animation_frame();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn cursor_visible(&self, window: &Window) -> bool {
        row_visible(&self.list, self.cursor, window)
    }

    pub(crate) fn reveal_commit(&self, index: usize) {
        reveal_row(&self.list, index, true);
    }

    pub(crate) fn reveal_cursor(&self) {
        reveal_row(&self.list, self.cursor, false);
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

    pub(crate) fn rebuild_with_noise(
        &mut self,
        entries: Vec<(FileId, String)>,
        noise: Vec<(FileId, String)>,
        old_paths: HashMap<FileId, String>,
        query: &str,
    ) {
        self.grouped = None;
        let (mut visible, mut rows) = project(entries, old_paths.clone(), &self.collapsed, query);
        let mut group = [RowGroup {
            key: NOISE_GROUP_KEY.into(),
            label: String::new(),
            commit: None,
            files: noise,
        }];
        let shown = grouped_rows(&group, &old_paths, &HashSet::new(), query);
        let matched = shown.iter().filter(|row| row.file.is_some()).count();
        group[0].label = format!("Noise · {matched}");
        visible.extend(shown.into_iter().filter_map(|row| row.file));
        rows.extend(grouped_rows(&group, &old_paths, &self.collapsed, query));
        self.show(visible, rows);
    }

    /// Lists the files under group headers. A file in several groups is visited once, where it
    /// first appears.
    pub(crate) fn rebuild_grouped(
        &mut self,
        groups: Vec<RowGroup>,
        old_paths: HashMap<FileId, String>,
        query: &str,
        open: HashMap<String, FocusHandle>,
    ) {
        self.grouped = Some(CommitTree {
            groups,
            old_paths,
            open,
        });
        self.filter_grouped(query);
    }

    /// Typing changes only the projection. Reuse the snapshot's commit attribution
    /// until the source, release filter or grouping changes.
    pub(crate) fn filter_grouped(&mut self, query: &str) -> bool {
        let Some(CommitTree {
            groups, old_paths, ..
        }) = &mut self.grouped
        else {
            return false;
        };
        for group in groups.iter_mut() {
            if group.key == NOISE_GROUP_KEY {
                let matched = grouped_rows(
                    std::slice::from_ref(group),
                    old_paths,
                    &HashSet::new(),
                    query,
                )
                .into_iter()
                .filter(|row| row.file.is_some())
                .count();
                group.label = format!("Noise · {matched}");
            }
        }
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
        // Resolve paths once per projection, not on every scroll or hover frame.
        self.icons = rows
            .iter()
            .map(|row| row.file.as_ref().map(|_| AppIcon::for_path(&row.path)))
            .collect();
        self.rows = Arc::new(rows);
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
        self.projection += 1;
        self.last_focus.set(None);
        let mut stops = BTreeMap::new();
        self.list = ListState::new(0, ListAlignment::Top, px(180.));
        if let Some(tree) = &self.grouped {
            // Focus belongs to the commit, not its current position. Sharing
            // the handles with the list keeps offscreen key events routable.
            self.list.splice_focusable(
                0..0,
                self.rows.iter().enumerate().map(|(i, row)| {
                    row.commit?;
                    let focus = tree.open.get(&row.path)?;
                    stops.insert(i, focus.clone());
                    Some(focus.clone())
                }),
            );
        } else {
            self.list.splice(0..0, self.rows.len());
        }
        self.commit_stops = Rc::new(stops);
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

fn reveal_row(list: &ListState, index: usize, button: bool) {
    if index >= list.item_count() {
        return;
    }
    // Even a measured destination can have unmeasured rows before it. Anchor
    // by index using the fixed height of both file rows and commit headers.
    let mut top = list.logical_scroll_top();
    let y = ROW_HEIGHT * (index as f32 - top.item_ix as f32) - top.offset_in_item;
    // The Open ring extends outside the row.
    let margin = if button { SPACE_2 } else { px(0.) };
    let bottom = (list.viewport_bounds().size.height - ROW_HEIGHT - margin).max(px(0.));
    let goal = y.clamp(margin.min(bottom), bottom);
    if goal != y {
        let preceding = (goal / ROW_HEIGHT).ceil() as usize;
        top.item_ix = index.saturating_sub(preceding);
        top.offset_in_item = (ROW_HEIGHT * (index - top.item_ix) as f32 - goal).max(px(0.));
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
