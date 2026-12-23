mod field_changes;
mod graph;
mod layers;
mod movement;
mod results;
mod tables;
use crate::{
    app::Workbench,
    commands::Command,
    design::{
        ButtonStyle, Role as Ty, SPACE_2, SPACE_4, SPACE_8, TypeStyle, arrow, button, chip, field,
        icon_button, list_row,
    },
    review_panels::ContextKind,
    theme::{Ground, Ink, Skin},
};
use diffz_core::{
    annotation::Anchor,
    domain::*,
    lens::{
        Mark,
        model::{CLAIMS, Comparison},
        noise::Reason,
    },
    provider::Cancellation,
    revisions::FileClaim,
};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    IconName,
    input::{InputEvent, InputState},
};
use gpui_kit::{component::StyledExt, prelude::*, *};
use std::collections::{HashMap, HashSet};

#[cfg(feature = "syntax")]
type ApiImpacts = HashMap<(Option<String>, Option<String>), (&'static str, String)>;

const LENS_KEY_PAGE: usize = 10;

type SignatureSegments = Vec<(String, bool)>;

/// Identifies the selected result row across a trip to the diff.
type RowKey = (FileId, Option<(Side, u32, u32)>, String);

#[derive(Default)]
pub(crate) struct State {
    pub open: bool,
    pub agent_only: bool,
    pub comparisons: Vec<Comparison>,
    pub pending: Vec<String>,
    pub(crate) page: &'static str,
    pub(crate) dep_file: usize,
    pub(crate) selected_col: Option<usize>,
    pub(crate) workflow_file: usize,
    pub(crate) schema_file: usize,
    pub(crate) workflow_target: Option<(Side, u32, u32, String)>,
    pub(crate) schema_target: Option<(Side, u32, u32, String)>,
    pub(crate) list: std::cell::OnceCell<ListState>,
    pub(crate) tables: HashSet<&'static str>,
    pub(crate) selected: usize,
    pub(crate) reverse: bool,
    pub(crate) content_scroll: ScrollHandle,
    pub(crate) small_scroll: ScrollHandle,
    pub(crate) matrix_scroll: ScrollHandle,
    pub(crate) generated_paths_input: Option<Entity<InputState>>,
    generated_paths_subscription: Option<Subscription>,
    content_focus: std::cell::OnceCell<FocusHandle>,
    saved_scroll: Option<Point<Pixels>>,
    saved_small_scroll: Option<Point<Pixels>>,
    pub(crate) saved_list_scroll: Option<(usize, Pixels)>,
    saved_page: Option<&'static str>,
    saved_row: Option<RowKey>,
    saved_row_count: Option<usize>,
    restore_focus: bool,
    expanded: HashSet<(FileId, Option<usize>)>,
    moves: HashMap<FileId, usize>,
    agents: HashSet<FileId>,
    folds: HashMap<FileId, Vec<(Option<usize>, Reason)>>,
    format_only: HashSet<FileId>,
    access_facts: HashMap<(FileId, Side, u32), diffz_core::lens::permissions::AccessFact>,
    #[cfg(feature = "syntax")]
    api_impacts: std::cell::RefCell<ApiImpacts>,
}

impl State {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.content_focus.get_or_init(|| cx.focus_handle()).clone()
    }
    fn save_for_return(&mut self, rows: &[Row]) {
        self.saved_scroll = Some(self.content_scroll.offset());
        self.saved_small_scroll = Some(self.small_scroll.offset());
        self.saved_list_scroll = self.list.get().map(|list| {
            let top = list.logical_scroll_top();
            (top.item_ix, top.offset_in_item)
        });
        self.saved_page = Some(self.page);
        self.saved_row = rows.get(self.selected).map(Row::key);
        self.saved_row_count = Some(rows.len());
        self.restore_focus = true;
    }
    fn clear_return(&mut self) {
        self.saved_scroll = None;
        self.saved_small_scroll = None;
        self.saved_list_scroll = None;
        self.saved_page = None;
        self.saved_row = None;
        self.saved_row_count = None;
        self.restore_focus = false;
    }
    /// Restores the lens scroll state saved when the reader took over. Returns true when the
    /// same lens row is still selected. The saved state is consumed either way.
    fn restore_return(&mut self, rows: &[Row]) -> bool {
        if !self.restore_focus {
            return false;
        }
        self.restore_focus = false;
        let page = self.saved_page.take();
        let saved_row = self.saved_row.take();
        let saved_row_count = self.saved_row_count.take();
        let scroll = self.saved_scroll.take();
        let small_scroll = self.saved_small_scroll.take();
        let list_scroll = self.saved_list_scroll.take();
        let same = page == Some(self.page)
            && saved_row_count == Some(rows.len())
            && saved_row == rows.get(self.selected).map(Row::key);
        if !same {
            return false;
        }
        if let Some(offset) = scroll {
            self.content_scroll.set_offset(offset);
        }
        if let Some(offset) = small_scroll {
            self.small_scroll.set_offset(offset);
        }
        if let Some(list) = self.list.get() {
            if list.item_count() != rows.len() {
                list.reset(rows.len());
            }
            if let Some((item_ix, offset_in_item)) = list_scroll {
                let mut top = list.logical_scroll_top();
                top.item_ix = item_ix;
                top.offset_in_item = offset_in_item;
                list.scroll_to(top);
            } else {
                list.scroll_to_reveal_item(self.selected);
            }
        }
        true
    }
}
const NAMES: &[(&str, &str, &str)] = &[
    (
        "permissions",
        "Permissions",
        "Only changed lines are checked. Repository settings may restrict access.",
    ),
    (
        "dependencies",
        "Dependencies",
        "Cargo.lock only. Version requirements and features are outside this view.",
    ),
    (
        "moves",
        "Moved code",
        "At least three consecutive matching lines.",
    ),
    (
        "noise",
        "Noise",
        "Generated files, lockfiles and whitespace changes. Text rules can miss meaningful spacing.",
    ),
    (
        "provenance",
        "Provenance",
        "Trailers describe commits. They cannot establish authorship. A truncated history covers only the loaded commits.",
    ),
    (
        "api",
        "Public API",
        "Top-level public functions in lib.rs and src/**/*.rs, excluding main.rs, build.rs, src/bin, tests.rs, tests, benches and examples. Impl methods, nested mod functions, conditional compilation (#[cfg]), re-exports, macros and downstream callers are outside this view.",
    ),
    (
        "workflow",
        "CI workflows",
        "Declared job prerequisites only. Conditions and runtime results are outside this view.",
    ),
    (
        "schema",
        "Database schema",
        "One Prisma schema at a time. Missing, outside or ambiguous models are not followed. No migration or database is inspected.",
    ),
];
fn signature_row(
    id: &'static str,
    label: String,
    segments: SignatureSegments,
    changed_fill: gpui_kit::Hsla,
    skin: Skin,
) -> AnyElement {
    let changed_ink = skin.ink(Ink::Text, changed_fill);
    div()
        .id(id)
        .test_support()
        .aria_label(label)
        .h_flex()
        .flex_wrap()
        .items_center()
        .mono()
        .ty(Ty::Body)
        .text_color(skin.text)
        .children(segments.into_iter().map(move |(text, changed)| {
            let recorded = text.clone();
            div()
                .whitespace_nowrap()
                .when(changed, |d| {
                    d.bg(changed_fill)
                        .text_color(changed_ink)
                        .rounded_md()
                        .px(SPACE_2)
                })
                .child(text)
                .test_text(recorded)
        }))
        .into_any_element()
}

#[derive(Clone)]
pub(crate) struct Row {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) file: FileId,
    pub(crate) range: Option<(Side, u32, u32)>,
    pub(crate) fold: Option<usize>,
    pub(crate) access: Option<diffz_core::lens::permissions::AccessFact>,
    pub(crate) api: Option<(Option<String>, Option<String>)>,
    pub(crate) path: bool,
    pub(crate) tooltip: Option<String>,
    /// The comparison failed or its file could not be read, so only the raw patch is available.
    pub(crate) error: bool,
}
impl Row {
    fn key(&self) -> RowKey {
        (self.file.clone(), self.range, self.title.clone())
    }
}
impl Workbench {
    fn enabled(&self, key: &str) -> bool {
        !self.settings.lenses_off.contains(key)
    }
    pub(crate) fn lens_catalog(&self) -> Vec<(&'static str, &'static str, &'static str)> {
        let mut out: Vec<_> = NAMES.to_vec();
        for report in &self.lens_reports {
            if !out.iter().any(|&(key, _, _)| key == report.spec.id) {
                out.push((report.spec.id, report.spec.title, report.spec.limits));
            }
        }
        for entry in &mut out {
            if let Some(report) = self.lens_reports.iter().find(|r| r.spec.id == entry.0)
                && !report.spec.limits.is_empty()
            {
                entry.2 = report.spec.limits;
            }
        }
        out
    }
    fn fold_summary(&self, marks: &[Mark]) -> String {
        let (mut files, mut hunks) = (0usize, 0usize);
        for mark in marks {
            if let Mark::Fold(id, h, _) = mark
                && self.folded(id, *h)
            {
                if h.is_none() {
                    files += 1;
                } else {
                    hunks += 1;
                }
            }
        }
        match (files, hunks) {
            (0, 0) => "0 folded".into(),
            (files, 0) => format!(
                "{} folded",
                diffz_core::plural::count(files, "file", "files")
            ),
            (0, hunks) => format!(
                "{} folded",
                diffz_core::plural::count(hunks, "hunk", "hunks")
            ),
            (files, hunks) => format!(
                "{}, {} folded",
                diffz_core::plural::count(files, "file", "files"),
                diffz_core::plural::count(hunks, "hunk", "hunks")
            ),
        }
    }
    fn comparison_error(&self, key: &str) -> Option<String> {
        if let Some(error) = self
            .lenses
            .comparisons
            .iter()
            .filter(|c| c.lens == key)
            .find_map(|c| c.result.as_ref().err())
        {
            return Some(error.clone());
        }
        let active = self.active.as_ref()?;
        let revisions = self.revisions.as_ref()?;
        let requests = self.registry.file_requests(&active.snapshot);
        let request = requests.iter().find(|r| r.lens == key)?;
        revisions.problem(&active.snapshot, request)
    }
    pub(crate) fn index_lenses(&mut self) {
        self.lenses.moves.clear();
        self.lenses.folds.clear();
        self.lenses.agents.clear();
        self.lenses.format_only.clear();
        self.lenses.access_facts.clear();
        let Some(a) = &self.active else { return };
        let mut access_facts = HashMap::new();
        for m in self.lens_reports.iter().flat_map(|r| &r.marks) {
            match m {
                Mark::Move(x, y, n) => {
                    for p in [x, y] {
                        *self.lenses.moves.entry(p.file.clone()).or_default() += *n as usize
                    }
                }
                Mark::Fold(id, h, k) => self
                    .lenses
                    .folds
                    .entry(id.clone())
                    .or_default()
                    .push((*h, *k)),
                Mark::Touch(id, hits)
                    if a.snapshot.overview.commits.as_ref().is_some_and(|l| {
                        hits.iter().any(|&i| !l.commits[i].chips().is_empty())
                    }) =>
                {
                    self.lenses.agents.insert(id.clone());
                }
                Mark::Flag(flag) => {
                    if let Anchor::Lines { side, start, .. } = &flag.anchor
                        && let Some(file) = a
                            .snapshot
                            .patch
                            .files
                            .iter()
                            .find(|f| f.display_path() == flag.anchor.path())
                        && let Some(fact) =
                            diffz_core::lens::permissions::access_fact(file, *side, *start)
                    {
                        access_facts.insert((file.id.clone(), *side, *start), fact);
                    }
                }
                _ => {}
            }
        }
        let mut format_only = HashSet::new();
        for file in &a.snapshot.patch.files {
            let Some(marks) = self.lenses.folds.get(&file.id) else {
                continue;
            };
            if marks.iter().any(|(h, _)| h.is_none()) {
                continue;
            }
            if diffz_core::lens::noise::is_format_only(
                file,
                marks.iter().filter_map(|(h, r)| h.map(|i| (i, *r))),
            ) {
                format_only.insert(file.id.clone());
            }
        }
        self.lenses.format_only = format_only;
        self.lenses.access_facts = access_facts;
    }
    fn mark_row_count(&self, key: &str) -> usize {
        let Some(a) = &self.active else { return 0 };
        let Some(report) = self.lens_reports.iter().find(|r| r.spec.id == key) else {
            return 0;
        };
        let commits = a.snapshot.overview.commits.as_ref();
        report
            .marks
            .iter()
            .filter(|mark| match mark {
                Mark::Flag(flag) => a
                    .snapshot
                    .patch
                    .files
                    .iter()
                    .any(|f| f.display_path() == flag.anchor.path()),
                Mark::Fold(id, _, _) => a.snapshot.file(id).is_some(),
                Mark::Move(..) => true,
                Mark::Touch(_, _) => commits.is_some(),
            })
            .count()
    }
    pub(super) fn comparison_row_offset(&self, key: &str, comparison_index: usize) -> usize {
        let mut offset = self.mark_row_count(key);
        for (i, report) in self.lenses.comparisons.iter().enumerate() {
            if i >= comparison_index {
                break;
            }
            if report.lens != key {
                continue;
            }
            offset += match &report.result {
                Ok(changes) => changes.len(),
                Err(_) => 1,
            };
        }
        offset
    }
    fn dependency_lockfiles(&self) -> Vec<(usize, String)> {
        let Some(a) = &self.active else { return vec![] };
        self.lenses
            .comparisons
            .iter()
            .enumerate()
            .filter(|(_, c)| c.lens == "dependencies")
            .map(|(i, c)| {
                let path = a
                    .snapshot
                    .file(&c.file)
                    .map(|f| f.display_path())
                    .unwrap_or_default();
                (i, path)
            })
            .collect()
    }
    fn dependency_first_crate_row(&self, comparison_index: usize) -> Option<usize> {
        let report = self.lenses.comparisons.get(comparison_index)?;
        let changes = report.result.as_ref().ok()?;
        let order = results::comparison_order("dependencies", changes);
        let position = order
            .iter()
            .position(|&i| {
                let change = &changes[i];
                change.old.is_some() && change.new.is_some() && change.item().kind == "crate"
            })
            .or_else(|| (!order.is_empty()).then_some(0))?;
        Some(self.comparison_row_offset("dependencies", comparison_index) + position)
    }
    fn dependency_selection_row(&self, comparison_index: usize) -> Option<usize> {
        let report = self.lenses.comparisons.get(comparison_index)?;
        if report.result.is_err() {
            return Some(self.comparison_row_offset("dependencies", comparison_index));
        }
        self.dependency_first_crate_row(comparison_index)
    }
    /// Finds the lockfile switcher entry that owns `selected`, so keyboard selection and the
    /// active Map/Table stay in sync across changed lockfiles.
    fn active_dependency_lockfile(&self, rows: &[Row], selected: usize) -> Option<usize> {
        let lockfiles = self.dependency_lockfiles();
        if lockfiles.is_empty() {
            return None;
        }
        for (position, &(comparison_index, _)) in lockfiles.iter().enumerate() {
            let Some(report) = self.lenses.comparisons.get(comparison_index) else {
                continue;
            };
            let offset = self.comparison_row_offset("dependencies", comparison_index);
            let count = match &report.result {
                Ok(changes) => changes.len(),
                Err(_) => 1,
            };
            if selected >= offset && selected < offset + count {
                return Some(position);
            }
        }
        let file = &rows.get(selected)?.file;
        lockfiles.iter().position(|&(comparison_index, _)| {
            self.lenses
                .comparisons
                .get(comparison_index)
                .is_some_and(|c| c.file == *file)
        })
    }
    fn sync_dependency_lockfile(&mut self, rows: &[Row], selected: usize) {
        if self.lenses.page != "dependencies" {
            return;
        }
        if let Some(index) = self.active_dependency_lockfile(rows, selected) {
            self.lenses.dep_file = index;
        }
    }
    /// Finds the workflow/schema file switcher entry that owns `selected`, so keyboard
    /// selection and navigation stay in sync across changed files.
    fn active_comparison_file(&self, key: &str, rows: &[Row], selected: usize) -> Option<usize> {
        let files = self.comparison_files(key);
        if files.is_empty() {
            return None;
        }
        for (position, &(comparison_index, _)) in files.iter().enumerate() {
            let Some(report) = self.lenses.comparisons.get(comparison_index) else {
                continue;
            };
            let offset = self.comparison_row_offset(key, comparison_index);
            let count = match &report.result {
                Ok(changes) => changes.len(),
                Err(_) => 1,
            };
            if selected >= offset && selected < offset + count {
                return Some(position);
            }
        }
        let file = &rows.get(selected)?.file;
        files.iter().position(|&(comparison_index, _)| {
            self.lenses
                .comparisons
                .get(comparison_index)
                .is_some_and(|c| c.file == *file)
        })
    }
    fn sync_comparison_files(&mut self, rows: &[Row], selected: usize) {
        match self.lenses.page {
            "dependencies" => self.sync_dependency_lockfile(rows, selected),
            "workflow" => {
                if let Some(index) = self.active_comparison_file("workflow", rows, selected) {
                    self.lenses.workflow_file = index;
                }
            }
            "schema" => {
                if let Some(index) = self.active_comparison_file("schema", rows, selected) {
                    self.lenses.schema_file = index;
                }
            }
            _ => {}
        }
    }
    fn provenance_columns(&self, rows: usize) -> Option<usize> {
        if self.lenses.page != "provenance" || rows == 0 || rows > 16 {
            return None;
        }
        let columns = self
            .active
            .as_ref()?
            .snapshot
            .overview
            .commits
            .as_ref()?
            .commits
            .len();
        (columns > 0 && columns <= 6).then_some(columns)
    }
    fn provenance_matrix_exceeded(&self, rows: usize) -> bool {
        if rows > 16 {
            return true;
        }
        self.active
            .as_ref()
            .and_then(|a| a.snapshot.overview.commits.as_ref())
            .is_some_and(|list| list.commits.len() > 6)
    }
    fn provenance_cell_status(&self, row: usize, col: usize) -> Option<String> {
        let a = self.active.as_ref()?;
        let commit = a.snapshot.overview.commits.as_ref()?.commits.get(col)?;
        let touched = self
            .lens_reports
            .iter()
            .find(|r| r.spec.id == "provenance")
            .and_then(|r| match r.marks.get(row) {
                Some(Mark::Touch(_, hits)) => Some(hits.contains(&col)),
                _ => None,
            })
            .unwrap_or(false);
        let trailer = if commit.chips().is_empty() {
            "No trailer".to_owned()
        } else {
            commit.chips().join(", ")
        };
        Some(if touched {
            format!("{} · {} · {trailer}", commit.short_sha(), commit.subject)
        } else {
            format!("{} · {} · Not touched", commit.short_sha(), commit.subject)
        })
    }
    pub(crate) fn agent_file(&self, id: &FileId) -> bool {
        self.enabled("provenance") && self.lenses.agents.contains(id)
    }
    pub(crate) fn moved_lines(&self, id: &FileId) -> usize {
        if self.enabled("moves") {
            self.lenses.moves.get(id).copied().unwrap_or_default()
        } else {
            0
        }
    }
    pub(crate) fn noise_file(&self, id: &FileId) -> bool {
        self.enabled("noise")
            && self
                .lenses
                .folds
                .get(id)
                .is_some_and(|v| v.iter().any(|(h, _)| h.is_none()))
    }
    fn selected_id(&self) -> Option<&FileId> {
        self.active.as_ref()?.view.selected_file.as_ref()
    }
    pub(crate) fn protect_folds(&mut self) {
        let Some(a) = &self.active else { return };
        let selected = a.view.selected_file.clone();
        let mut plan: Vec<(FileId, Option<usize>, &'static str)> = Vec::new();
        for (id, folds) in &self.lenses.folds {
            let Some(file) = a
                .stats
                .files
                .get(id)
                .map(|stats| &a.snapshot.patch.files[stats.index])
            else {
                continue;
            };
            let path = file.display_path();
            let whole_file = folds.iter().any(|(h, _)| h.is_none());
            let mut specific: Vec<(usize, &'static str)> = Vec::new();
            let mut all_reasons: Vec<&'static str> = Vec::new();
            for draft in &a.drafts {
                if draft.file != *id {
                    continue;
                }
                if draft.is_file_level() {
                    all_reasons.push("draft");
                } else if let Some(hunk) = file.range_hunk(draft.side, draft.start_line, draft.line)
                {
                    specific.push((hunk, "draft"));
                } else {
                    all_reasons.push("draft");
                }
            }
            for annotation in self.annotations.iter() {
                if annotation.anchor.path() != path {
                    continue;
                }
                match &annotation.anchor {
                    Anchor::Lines {
                        side, start, end, ..
                    } => {
                        if let Some(hunk) = file.range_hunk(*side, *start, *end) {
                            specific.push((hunk, "annotation"));
                        } else {
                            all_reasons.push("annotation");
                        }
                    }
                    Anchor::File { .. } => all_reasons.push("annotation"),
                }
            }
            for comment in &a.snapshot.comments {
                if comment.path != path {
                    continue;
                }
                let line = comment.line.filter(|_| comment.file_level != Some(true));
                match (comment.side, line) {
                    (Some(side), Some(end)) => {
                        let start = comment.start_line.unwrap_or(end);
                        if let Some(hunk) = file.range_hunk(side, start, end) {
                            specific.push((hunk, "comment"));
                        } else {
                            all_reasons.push("comment");
                        }
                    }
                    _ => all_reasons.push("comment"),
                }
            }
            if specific.is_empty() && all_reasons.is_empty() {
                continue;
            }
            if whole_file {
                let reason = specific
                    .first()
                    .map(|(_, reason)| *reason)
                    .or_else(|| all_reasons.first().copied())
                    .unwrap_or("annotation");
                for (h, _) in folds.iter().filter(|(h, _)| h.is_none()) {
                    plan.push((id.clone(), *h, reason));
                }
            } else if !all_reasons.is_empty() {
                let reason = all_reasons[0];
                for (h, _) in folds {
                    plan.push((id.clone(), *h, reason));
                }
            } else {
                for (h, _) in folds {
                    let Some(h) = *h else { continue };
                    if let Some((_, reason)) = specific.iter().find(|(i, _)| *i == h) {
                        plan.push((id.clone(), Some(h), *reason));
                    }
                }
            }
        }
        let mut opened = false;
        let mut reasons: Vec<&'static str> = Vec::new();
        for (id, h, reason) in plan {
            if self.lenses.expanded.insert((id.clone(), h)) && selected.as_ref() == Some(&id) {
                opened = true;
                if !reasons.contains(&reason) {
                    reasons.push(reason);
                }
            }
        }
        if opened {
            self.apply_folds();
            let message = match reasons.as_slice() {
                [] => "Lines shown for a comment, draft or annotation.".into(),
                [one] => format!("Lines shown for the {one}."),
                [first, second] => format!("Lines shown for the {first} and {second}."),
                many => {
                    let (last, rest) = many.split_last().unwrap();
                    format!("Lines shown for the {} and {last}.", rest.join(", "))
                }
            };
            self.status = message;
        }
    }
    #[cfg(test)]
    pub(crate) fn expanded(&self, id: &FileId, h: Option<usize>) -> bool {
        self.lenses.expanded.contains(&(id.clone(), h))
    }
    pub(crate) fn folded(&self, id: &FileId, h: Option<usize>) -> bool {
        self.enabled("noise")
            && !self.lenses.expanded.contains(&(id.clone(), h))
            && self
                .lenses
                .folds
                .get(id)
                .is_some_and(|v| v.iter().any(|(i, k)| *i == h && k.default_folded()))
    }
    pub(crate) fn format_only_file(&self, file: &diffz_core::patch::FileChange) -> bool {
        self.enabled("noise") && self.lenses.format_only.contains(&file.id)
    }
    pub(crate) fn fold_reason(&self, id: &FileId, h: Option<usize>) -> Option<Reason> {
        self.lenses
            .folds
            .get(id)?
            .iter()
            .find_map(|(i, r)| (*i == h).then_some(*r))
    }
    /// The noise lens's reasons for the whole file and its hunks. They are cleared along
    /// with the folds when the lens is switched off.
    pub(crate) fn fold_info(&self, id: &FileId) -> (Option<Reason>, Vec<(usize, Reason)>) {
        if !self.enabled("noise") {
            return (None, Vec::new());
        }
        let whole = self.fold_reason(id, None);
        let hunks = self
            .lenses
            .folds
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|(h, reason)| h.map(|i| (i, *reason)))
            .collect();
        (whole, hunks)
    }
    pub(crate) fn apply_folds(&self) {
        let (Some(v), Some(id)) = (&self.viewport, self.selected_id()) else {
            return;
        };
        let hunks: Vec<_> = self
            .lenses
            .folds
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|(h, _)| h.filter(|i| self.folded(id, Some(*i))))
            .collect();
        let (whole_reason, hunk_reasons) = self.fold_info(id);
        let mut v = v.borrow_mut();
        v.set_folds(self.folded(id, None), &hunks);
        v.set_fold_info(whole_reason, &hunk_reasons);
        v.moved.clear();
        if self.moved_lines(id) > 0 {
            for m in self
                .lens_reports
                .iter()
                .filter(|r| r.spec.id == "moves")
                .flat_map(|r| &r.marks)
            {
                if let Mark::Move(from, to, n) = m {
                    for p in [from, to] {
                        if p.file == *id {
                            v.moved
                                .extend((0..*n).map(|offset| (p.side, p.line + offset)));
                        }
                    }
                }
            }
        }
    }
    pub(crate) fn expand(&mut self, id: &FileId, h: Option<usize>) {
        self.lenses.expanded.insert((id.clone(), h));
        self.apply_folds();
    }
    pub(crate) fn expand_all_in_file(&mut self, id: &FileId) {
        let keys: Vec<_> = self
            .lenses
            .folds
            .get(id)
            .into_iter()
            .flatten()
            .map(|(h, _)| (id.clone(), *h))
            .collect();
        self.lenses.expanded.extend(keys);
        self.lenses.expanded.insert((id.clone(), None));
        self.apply_folds();
    }
    pub(crate) fn show_lenses(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.ensure_generated_paths_input(w, cx);
        self.inspector_visible = true;
        let focus = self.lenses.focus_handle(cx);
        self.lenses.open = true;
        self.choose_kind(ContextKind::Lenses, w, cx);
        let rows = self.results();
        self.lenses.restore_return(&rows);
        focus.focus(w, cx);
    }
    pub(crate) fn ensure_generated_paths_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lenses.generated_paths_input.is_some() {
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Glob pattern, e.g. vendor/**"));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _state, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.submit_generated_path(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        self.lenses.generated_paths_input = Some(input);
        self.lenses.generated_paths_subscription = Some(subscription);
    }
    fn submit_generated_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.lenses.generated_paths_input.clone() else {
            return;
        };
        let pattern = input.read(cx).value().trim().to_string();
        if pattern.is_empty() {
            input.update(cx, |input, cx| input.set_value("", window, cx));
            cx.notify();
            return;
        }
        if self.settings.generated_paths.iter().any(|p| p == &pattern) {
            self.status = "Pattern already listed.".into();
            input.update(cx, |input, cx| input.set_value("", window, cx));
            cx.notify();
            return;
        }
        self.settings.generated_paths.push(pattern);
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.save_settings(cx);
        self.reproject_noise_lens(cx);
    }
    fn remove_generated_path(&mut self, pattern: String, cx: &mut Context<Self>) {
        self.settings.generated_paths.retain(|p| p != &pattern);
        self.save_settings(cx);
        self.reproject_noise_lens(cx);
    }
    /// Re-runs only the noise lens after a generated-path edit. Other lens reports are
    /// unaffected, so there is no need to project every lens on the UI thread.
    fn reproject_noise_lens(&mut self, cx: &mut Context<Self>) {
        std::sync::Arc::make_mut(&mut self.registry)
            .set_generated_paths(self.settings.generated_paths.clone());
        if let Some(snapshot) = self.active.as_ref().map(|a| a.snapshot.clone())
            && let Some(report) =
                self.registry
                    .project_lens("noise", &snapshot, &Cancellation::default())
        {
            if let Some(existing) = self.lens_reports.iter_mut().find(|r| r.spec.id == "noise") {
                *existing = report;
            } else {
                self.lens_reports.push(report);
            }
        }
        self.index_lenses();
        self.merge_annotations();
        self.filter_files(cx);
        self.apply_folds();
        cx.notify();
    }
    fn generated_paths_editor(&self, skin: Skin, cx: &mut Context<Self>) -> AnyElement {
        let ground = Ground::Surface;
        let mut chips = div().flex().flex_wrap().items_center().gap(SPACE_2);
        for (index, pattern) in self.settings.generated_paths.iter().enumerate() {
            let remove = pattern.clone();
            chips = chips.child(
                div()
                    .h_flex()
                    .items_center()
                    .child(chip(
                        ("generated-path", index),
                        pattern.clone(),
                        None,
                        skin,
                        ground,
                    ))
                    .child(
                        icon_button(
                            ("generated-path-remove", index),
                            IconName::Close,
                            format!("Remove {remove}"),
                            skin,
                        )
                        .style(ButtonStyle::Quiet)
                        .on(ground)
                        .tooltip(format!("Remove {remove}"))
                        .on_click(cx.listener(move |a, _, _, cx| {
                            a.remove_generated_path(remove.clone(), cx)
                        })),
                    ),
            );
        }
        let add_row = match &self.lenses.generated_paths_input {
            Some(input) => div()
                .h_flex()
                .items_center()
                .gap(SPACE_4)
                .child(
                    div().flex_1().min_w_0().child(
                        field(
                            "generated-path-input",
                            "Generated path pattern",
                            input,
                            skin,
                        )
                        .on(ground),
                    ),
                )
                .child(
                    button("generated-path-add", "Add", skin)
                        .on(ground)
                        .on_click(
                            cx.listener(|a, _, window, cx| a.submit_generated_path(window, cx)),
                        ),
                ),
            None => div(),
        };
        div()
            .id("lens-generated-paths")
            .test_support()
            .v_flex()
            .gap(SPACE_4)
            .px(SPACE_8)
            .pb(SPACE_8)
            .child(
                div()
                    .h_flex()
                    .items_baseline()
                    .gap(SPACE_4)
                    .child(div().ty(Ty::CaptionStrong).child("Generated paths"))
                    .child(
                        div()
                            .ty(Ty::Caption)
                            .text_color(skin.muted)
                            .child("Glob patterns for whole-file noise."),
                    ),
            )
            .when(!self.settings.generated_paths.is_empty(), |d| {
                d.child(chips)
            })
            .child(add_row)
            .into_any_element()
    }
    pub(crate) fn navigate_lens(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let returning = self.lenses.page == key;
        let was_open = self.lenses.open;
        if !returning {
            self.lenses.selected = if key == "dependencies" {
                let mut selected = 0;
                let mut offset = self.mark_row_count(key);
                for report in self.lenses.comparisons.iter().filter(|r| r.lens == key) {
                    match &report.result {
                        Err(_) => offset += 1,
                        Ok(changes) => {
                            let order = results::comparison_order(key, changes);
                            if let Some(position) = order.iter().position(|&i| {
                                let change = &changes[i];
                                change.old.is_some()
                                    && change.new.is_some()
                                    && change.item().kind == "crate"
                            }) {
                                selected = offset + position;
                                break;
                            }
                            offset += changes.len();
                        }
                    }
                }
                selected
            } else {
                0
            };
            self.lenses.reverse = false;
            self.lenses.selected_col = None;
            self.lenses.list.take();
            self.lenses.small_scroll.set_offset(Point::default());
            self.lenses.clear_return();
        } else if !was_open {
            let rows = self.results();
            self.lenses.restore_return(&rows);
        }
        if self.lenses.page != key {
            self.lenses.workflow_target = None;
            self.lenses.schema_target = None;
        }
        if !returning {
            self.lenses.content_scroll.set_offset(Point::default());
        }
        self.lenses.page = key;
        self.lenses.open = true;
        if matches!(key, "dependencies" | "workflow" | "schema") {
            let rows = self.results();
            self.sync_comparison_files(&rows, self.lenses.selected);
        }
        if !returning && !key.is_empty() && key != "settings" {
            self.select_result(self.lenses.selected, false, None, cx);
        }
        cx.notify();
    }
    pub(crate) fn toggle_lens(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.settings.lenses_off.remove(key) {
            self.settings.lenses_off.insert(key.to_owned());
        }
        if key == "provenance" {
            self.lenses.agent_only = false;
        }
        self.merge_annotations();
        self.apply_folds();
        self.filter_files(cx);
        let has_claim = self.active.as_ref().is_some_and(|a| {
            CLAIMS.iter().any(|c| c.id() == key)
                || self
                    .registry
                    .file_requests(&a.snapshot)
                    .iter()
                    .any(|r| r.lens == key)
        });
        if has_claim {
            self.read_revisions(cx)
        }
        self.save_settings(cx);
        cx.notify();
    }
    pub(crate) fn summary(&self, key: &str) -> Option<String> {
        if !self.enabled(key) {
            return None;
        }
        if let Some(r) = self.lens_reports.iter().find(|r| r.spec.id == key) {
            if r.state == diffz_core::lens::State::NotApplicable {
                return None;
            }
            if let diffz_core::lens::State::Failed(e) = &r.state {
                return Some(e.clone());
            }
            if key == "noise" && !r.marks.is_empty() {
                return Some(self.fold_summary(&r.marks));
            }
            if key == "provenance" {
                return Some(format!(
                    "{} · {}",
                    r.summary,
                    diffz_core::plural::count(self.lenses.agents.len(), "file", "files")
                ));
            }
            return Some(r.summary.clone());
        }
        if self.lenses.pending.iter().any(|p| p == key) {
            return Some("Reading both revisions…".into());
        }
        let mut counts = [0usize; 3];
        let mut paths = 0usize;
        let mut found = false;
        let mut ok = false;
        let mut errors = false;
        for c in self.lenses.comparisons.iter().filter(|c| c.lens == key) {
            found = true;
            if let Ok(changes) = &c.result {
                ok = true;
                for change in changes {
                    if key == "dependencies" && change.item().kind == "path" {
                        paths += 1;
                        continue;
                    }
                    counts[if change.old.is_none() {
                        0
                    } else if change.new.is_none() {
                        2
                    } else {
                        1
                    }] += 1;
                }
            } else {
                errors = true;
            }
        }
        let [a, b, c] = counts;
        found.then(|| {
            if errors && !ok {
                self.comparison_error(key)
                    .unwrap_or_else(|| "Incomplete comparison".into())
            } else {
                let partial = if errors { " · partial" } else { "" };
                if key == "dependencies" && paths > 0 {
                    format!(
                        "{} external · {}{partial}",
                        a + b + c,
                        diffz_core::plural::count(paths, "path package", "path packages")
                    )
                } else {
                    format!("{a} added, {b} changed, {c} removed{partial}")
                }
            }
        })
    }
    /// Relationship diagrams need the wider canvas for their columns.
    pub(crate) fn wide_lens(&self) -> bool {
        matches!(
            self.lenses.page,
            "schema" | "workflow" | "dependencies" | "provenance"
        )
    }

    pub(crate) fn lens_navigation(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let catalog = self.lens_catalog();
        let mut out = vec![];
        for (key, label, detail) in std::iter::once(("", "Review overview", String::new()))
            .chain(
                catalog
                    .iter()
                    .filter_map(|&(k, l, _)| Some((k, l, self.summary(k)?))),
            )
            .chain(std::iter::once((
                "settings",
                "Manage Lenses",
                String::new(),
            )))
        {
            let mut el = list_row(format!("lens-nav-{key}"), label, skin)
                .current(self.lenses.open && self.lenses.page == key);
            if !detail.is_empty() {
                el = el.tooltip(detail.clone());
            }
            if detail.chars().count() > 24 {
                el = el.detail(detail);
            } else if !detail.is_empty() {
                el = el.tail(detail)
            }
            out.push(
                el.on_click(cx.listener(move |a, _, _, cx| a.navigate_lens(key, cx)))
                    .into_any_element(),
            );
        }
        out
    }
    /// The source link follows the selected move, including moves within a file.
    pub(crate) fn move_link(&self, width: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.lenses.page != "moves" {
            return None;
        }
        let report = self.lens_reports.iter().find(|r| r.spec.id == "moves")?;
        let Mark::Move(from, to, len) = report.marks.get(self.lenses.selected)? else {
            return None;
        };
        let (here, there, label) = if self.lenses.reverse {
            (from, to, "Moved to")
        } else {
            (to, from, "Moved from")
        };
        if self.selected_id()? != &here.file {
            return None;
        }
        let file = self.active.as_ref()?.snapshot.file(&there.file)?;
        let path = file.display_path();
        let end = there.line.saturating_add(len.saturating_sub(1));
        let label = format!("{label} {path}:{}–{end}", there.line);
        let skin = self.skin();
        Some(
            div()
                .h_flex()
                .px(SPACE_8)
                .bg(skin.surface)
                .overflow_hidden()
                .child(
                    button("move-source", label.clone(), skin)
                        .max_width((width - SPACE_8 * 2.).max(px(0.)))
                        .on(Ground::Surface)
                        .style(ButtonStyle::Quiet)
                        .tooltip(label)
                        .on_click(cx.listener(|a, _, _, cx| {
                            a.jump_other_move_end(cx);
                        })),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn lens_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.selected_id()?.clone();
        let skin = self.skin();
        let mut bar = div().h_flex().gap_2().px_3().py_1().bg(skin.surface);
        let mut visible = false;
        if let Some((h, k)) = self
            .lenses
            .folds
            .get(&id)
            .and_then(|fs| fs.iter().find(|(h, _)| self.folded(&id, *h)))
            .copied()
        {
            visible = true;
            let file = id.clone();
            bar = bar
                .child(match k {
                    Reason::Generated => "Generated file",
                    Reason::Lockfile => "Lockfile",
                    _ => "Whitespace only",
                })
                .child(button("unfold", "Show Lines", skin).on_click(cx.listener(
                    move |a, _, _, cx| {
                        a.expand(&file, h);
                        cx.notify()
                    },
                )));
        }
        if self.moved_lines(&id) > 0 && self.move_end_target(&id).is_some() {
            visible = true;
            bar = bar
                .child(diffz_core::plural::count(
                    self.moved_lines(&id),
                    "moved line",
                    "moved lines",
                ))
                .child(
                    button("other-end", "Jump to Other End", skin).on_click(cx.listener(
                        move |a, _, w, cx| {
                            a.jump_other_move_end_in(true, Some(w), cx);
                        },
                    )),
                );
        }
        visible.then(|| bar.into_any_element())
    }
    fn move_end_target(&self, id: &FileId) -> Option<(usize, bool)> {
        self.lens_reports
            .iter()
            .find(|r| r.spec.id == "moves")
            .and_then(|r| {
                r.marks.iter().enumerate().find_map(|(i, m)| match m {
                    Mark::Move(x, y, _) if x.file == *id || y.file == *id => {
                        let reverse = if x.file == y.file && y.file == *id {
                            !self.lenses.reverse
                        } else {
                            y.file == *id
                        };
                        Some((i, reverse))
                    }
                    _ => None,
                })
            })
    }
    pub(crate) fn jump_other_move_end(&mut self, cx: &mut Context<Self>) -> bool {
        self.jump_other_move_end_in(false, None, cx)
    }
    fn jump_other_move_end_in(
        &mut self,
        show: bool,
        w: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.lenses.page == "moves" && !self.results().is_empty() {
            self.lenses.reverse = !self.lenses.reverse;
            self.select_result(self.lenses.selected, show, w, cx);
            return true;
        }
        let Some(id) = self.selected_id().cloned() else {
            return false;
        };
        if self.moved_lines(&id) == 0 {
            return false;
        }
        let Some((i, reverse)) = self.move_end_target(&id) else {
            return false;
        };
        self.lenses.page = "moves";
        self.lenses.reverse = reverse;
        self.select_result(i, show, w, cx);
        true
    }
    /// Keeps the selected result row visible in whichever list renders it.
    fn reveal_lens_row(&mut self, i: usize, count: usize) {
        if self.lenses.page == "provenance" && self.provenance_columns(count).is_some() {
            self.lenses
                .matrix_scroll
                .scroll_to_item(self.lenses.selected);
        } else if count > 16 {
            if let Some(list) = self.lenses.list.get()
                && i < list.item_count()
            {
                list.scroll_to_reveal_item(i);
            }
        } else {
            self.lenses.small_scroll.scroll_to_item(i);
        }
    }
    fn permission_excerpt(&self, row: &Row, skin: Skin) -> Option<AnyElement> {
        let active = self.active.as_ref()?;
        let file = active.snapshot.file(&row.file)?;
        let (side, start, end) = row.range?;
        let hunk = file
            .hunks
            .iter()
            .find(|hunk| {
                hunk.rows.iter().any(|r| match side {
                    Side::Left => {
                        r.kind == diffz_core::patch::RowKind::Removed && r.old_line() == Some(start)
                    }
                    Side::Right => {
                        r.kind == diffz_core::patch::RowKind::Added && r.new_line() == Some(start)
                    }
                })
            })
            .or_else(|| file.range_hunk(side, start, end).map(|i| &file.hunks[i]))?;
        let rows = &hunk.rows;
        let target = rows
            .iter()
            .position(|r| match side {
                Side::Left => {
                    r.kind == diffz_core::patch::RowKind::Removed && r.old_line() == Some(start)
                }
                Side::Right => {
                    r.kind == diffz_core::patch::RowKind::Added && r.new_line() == Some(start)
                }
            })
            .or_else(|| rows.iter().position(|r| r.number(side) == Some(start)))?;
        Some(crate::design::patch_excerpt(
            "permission-excerpt",
            hunk,
            target,
            skin,
        ))
    }

    pub(crate) fn lens_body(
        &self,
        width: f32,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let key = self.lenses.page;
        let settings = key == "settings";
        let catalog = self.lens_catalog();
        let (heading, limits) = catalog
            .iter()
            .find(|&&(k, _, _)| k == key)
            .map(|&(_, title, note)| (title, note))
            .unwrap_or(if settings {
                ("Manage Lenses", "Changes apply across reviews.")
            } else {
                ("Review overview", "Choose a change to see its source.")
            });
        let mut head = div().h_flex().gap_2().flex_wrap();
        if compact {
            head = head
                .child(self.context_selector(ContextKind::Lenses, cx))
                .children(self.context_menu(ContextKind::Lenses, cx));
            if !key.is_empty() && !settings {
                head = head.child(
                    button("lens-back", "All Lenses", skin)
                        .on_click(cx.listener(|a, _, _, cx| a.navigate_lens("", cx))),
                );
            }
        }
        head = head.child(div().flex_1().ty(Ty::Title).child(heading));
        let content_focus = self.lenses.focus_handle(cx).tab_stop(true);
        let mut content = div()
            .id("lens-content")
            .test_support()
            .v_flex()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .gap_1()
            .track_scroll(&self.lenses.content_scroll)
            .track_focus(&content_focus)
            .on_key_down(cx.listener(move |a, event: &KeyDownEvent, w, c| {
                if a.panel != crate::app::Panel::None
                    || a.media.viewer.is_some()
                    || a.context_menu
                    || event.keystroke.modifiers.modified()
                {
                    return;
                }
                let count = a.results().len();
                if count == 0 {
                    return;
                }
                let selected = a.lenses.selected.min(count - 1);
                if let Some(columns) = a.provenance_columns(count) {
                    let key = event.keystroke.key.as_str();
                    if matches!(key, "left" | "right" | "up" | "down") {
                        let col = a.lenses.selected_col.unwrap_or(0).min(columns - 1);
                        let (row, col) = match key {
                            "left" => (selected, col.saturating_sub(1)),
                            "right" => (selected, (col + 1).min(columns - 1)),
                            "up" => (selected.saturating_sub(1), col),
                            "down" => ((selected + 1).min(count - 1), col),
                            _ => (selected, col),
                        };
                        a.lenses.selected_col = Some(col);
                        if row != selected {
                            a.select_result(row, false, None, c);
                        }
                        if let Some(status) = a.provenance_cell_status(row, col) {
                            a.status = status;
                        }
                        w.prevent_default();
                        c.stop_propagation();
                        c.notify();
                        return;
                    }
                }
                let next = match event.keystroke.key.as_str() {
                    "down" => Some((selected + 1).min(count - 1)),
                    "up" => Some(selected.saturating_sub(1)),
                    "pagedown" => Some((selected + LENS_KEY_PAGE).min(count - 1)),
                    "pageup" => Some(selected.saturating_sub(LENS_KEY_PAGE)),
                    "home" => Some(0),
                    "end" => Some(count - 1),
                    "enter" => {
                        a.activate_result(selected, true, Some(w), c);
                        if compact {
                            a.inspector_visible = false;
                        }
                        w.prevent_default();
                        c.stop_propagation();
                        c.notify();
                        return;
                    }
                    _ => None,
                };
                let Some(next) = next else { return };
                if next != selected {
                    a.select_result(next, false, None, c);
                } else {
                    a.reveal_lens_row(next, count);
                }
                w.prevent_default();
                c.stop_propagation();
                c.notify();
            }));
        let mut footer = div().h_flex().gap_2().flex_wrap();
        if key.is_empty() || settings {
            let present = |k: &str| {
                self.lens_reports.iter().any(|r| r.spec.id == k)
                    || CLAIMS.iter().any(|c| c.id() == k)
            };
            let mut found = false;
            for &(k, name, note) in &catalog {
                if !present(k) {
                    continue;
                }
                let enabled = self.enabled(k);
                let mut row = list_row(format!("overview-{k}"), name, skin);
                if settings {
                    row =
                        row.detail(note)
                            .checked(enabled)
                            .tail(if enabled { "On" } else { "Off" });
                } else if let Some(summary) = self.summary(k) {
                    let (title, detail) = self.lens_finding(k, summary);
                    row = list_row(format!("overview-{k}"), title, skin)
                        .detail(detail)
                        .tail(name)
                        .opens();
                } else {
                    continue;
                }
                found = true;
                content = content.child(row.on_click(cx.listener(move |a, _, _, cx| {
                    if settings {
                        a.toggle_lens(k, cx)
                    } else {
                        a.navigate_lens(k, cx)
                    }
                })));
                if settings && k == "noise" {
                    content = content.child(self.generated_paths_editor(skin, cx));
                }
            }
            if !found {
                let any_enabled = catalog
                    .iter()
                    .any(|&(k, _, _)| present(k) && self.enabled(k));
                let message = if any_enabled {
                    "No lens applies to this change."
                } else {
                    "All lenses are off."
                };
                content = content.child(
                    div()
                        .id("lens-overview-empty")
                        .aria_label(message)
                        .test_support()
                        .child(message),
                );
            }
            head = head.child(
                button(
                    "lens-settings",
                    if settings { "Done" } else { "Manage Lenses" },
                    skin,
                )
                .on_click(cx.listener(move |a, _, _, cx| {
                    a.navigate_lens(if settings { "" } else { "settings" }, cx)
                })),
            );
        } else {
            if matches!(key, "dependencies" | "workflow" | "schema") {
                for (name, table) in [("Map", false), ("Table", true)] {
                    head = head.child(
                        button(name, name, skin)
                            .selected(self.lenses.tables.contains(key) == table)
                            .on_click(cx.listener(move |a, _, _, cx| {
                                if table {
                                    a.lenses.tables.insert(key);
                                } else {
                                    a.lenses.tables.remove(key);
                                }
                                cx.notify()
                            })),
                    );
                }
            }
            if key == "provenance" {
                head = head.child(
                    button("agent-only", "Agent Commits Only", skin)
                        .selected(self.lenses.agent_only)
                        .on_click(cx.listener(|a, _, _, cx| {
                            a.release_filter = None;
                            a.lenses.agent_only = !a.lenses.agent_only;
                            a.files_visible = true;
                            a.filter_files(cx);
                            let selected = a.viewport.as_ref().map(|v| v.borrow().file.clone());
                            if let Some(first) = a.browser.visible_files.first().cloned()
                                && selected.is_none_or(|s| !a.browser.visible_files.contains(&s))
                            {
                                a.select_file(first, cx);
                            }
                            cx.notify()
                        })),
                );
                content = content.child(
                    div()
                        .ty(Ty::Caption)
                        .text_color(skin.muted)
                        .child("■ Agent trailer      ○ No trailer"),
                );
            }
            if key == "noise" {
                head = head.child(button("show-all-lines", "Show All Lines", skin).on_click(
                    cx.listener(|a, _, _, cx| {
                        for (id, list) in &a.lenses.folds {
                            for (h, _) in list {
                                a.lenses.expanded.insert((id.clone(), *h));
                            }
                        }
                        a.apply_folds();
                        cx.notify()
                    }),
                ));
            }
            if key == "moves" {
                head = head.child(button("switch-end", "Jump to Other End", skin).on_click(
                    cx.listener(|a, _, _, cx| {
                        a.jump_other_move_end(cx);
                        cx.notify()
                    }),
                ));
            }
            if let Some(limit) = self.revisions.as_ref().and_then(|r| r.limit(key)) {
                content = content.child(limit);
            }
            if let Some(r) = self.lens_reports.iter().find(|r| r.spec.id == key) {
                for limit in r
                    .limits
                    .iter()
                    .filter(|limit| limit.as_str() != limits)
                    .chain(&r.problems)
                {
                    content = content.child(limit.clone());
                }
            }
            let rows = self.results();
            if key == "dependencies" {
                let lockfiles = self.dependency_lockfiles();
                if lockfiles.len() > 1 {
                    let active = self.lenses.dep_file.min(lockfiles.len() - 1);
                    let mut switcher = div()
                        .id("dep-lockfiles")
                        .test_support()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .flex_wrap();
                    for (index, (comparison_index, path)) in lockfiles.into_iter().enumerate() {
                        let failed = self
                            .lenses
                            .comparisons
                            .get(comparison_index)
                            .is_some_and(|c| c.result.is_err());
                        let label = if failed {
                            format!("{path} (error)")
                        } else {
                            path
                        };
                        switcher = switcher.child(
                            button(("dep-lockfile", index), label, skin)
                                .style(ButtonStyle::Quiet)
                                .selected(index == active)
                                .on_click(cx.listener(move |a, _, _, cx| {
                                    a.lenses.dep_file = index;
                                    if let Some(row) = a.dependency_selection_row(comparison_index)
                                    {
                                        a.select_result(row, false, None, cx);
                                    } else {
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    content = content.child(switcher);
                }
            }
            for (switcher_key, container_id, button_prefix) in [
                ("workflow", "workflow-files", "workflow-file"),
                ("schema", "schema-files", "schema-file"),
            ] {
                if key != switcher_key {
                    continue;
                }
                let files = self.comparison_files(switcher_key);
                if files.len() > 1 {
                    let selected_file = if switcher_key == "workflow" {
                        self.lenses.workflow_file
                    } else {
                        self.lenses.schema_file
                    };
                    let active = selected_file.min(files.len() - 1);
                    let mut switcher = div()
                        .id(container_id)
                        .test_support()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .flex_wrap();
                    for (index, (comparison_index, path)) in files.into_iter().enumerate() {
                        let is_workflow = switcher_key == "workflow";
                        let failed = self
                            .lenses
                            .comparisons
                            .get(comparison_index)
                            .is_some_and(|c| c.result.is_err());
                        let label = if failed {
                            format!("{path} (error)")
                        } else {
                            path
                        };
                        switcher = switcher.child(
                            button((button_prefix, index), label, skin)
                                .style(ButtonStyle::Quiet)
                                .selected(index == active)
                                .on_click(cx.listener(move |a, _, _, cx| {
                                    a.lenses.workflow_target = None;
                                    a.lenses.schema_target = None;
                                    if is_workflow {
                                        a.lenses.workflow_file = index;
                                    } else {
                                        a.lenses.schema_file = index;
                                    }
                                    if let Some(row) =
                                        a.comparison_first_row(switcher_key, comparison_index)
                                    {
                                        a.select_result(row, false, None, cx);
                                    } else {
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    content = content.child(switcher);
                }
            }
            for (warning_key, warning_id, warning_prefix) in [
                ("workflow", "workflow-warnings", "workflow-warning"),
                ("schema", "schema-warnings", "schema-warning"),
            ] {
                if key != warning_key {
                    continue;
                }
                let has_ok = self
                    .lenses
                    .comparisons
                    .iter()
                    .any(|c| c.lens == warning_key && c.result.is_ok());
                let warnings: Vec<String> = if has_ok {
                    self.lenses
                        .comparisons
                        .iter()
                        .filter(|c| c.lens == warning_key)
                        .filter_map(|c| c.result.as_ref().err().cloned())
                        .collect()
                } else {
                    Vec::new()
                };
                if !warnings.is_empty() {
                    let mut banner = div().id(warning_id).test_support().v_flex().gap_1();
                    for (index, warning) in warnings.into_iter().enumerate() {
                        banner = banner.child(
                            div()
                                .id((warning_prefix, index))
                                .test_support()
                                .aria_label(warning.clone())
                                .rounded_md()
                                .border_1()
                                .border_color(skin.warning)
                                .px(SPACE_4)
                                .py(SPACE_2)
                                .ty(Ty::Caption)
                                .text_color(skin.warning)
                                .child(warning),
                        );
                    }
                    content = content.child(banner);
                }
            }
            if key == "provenance"
                && !rows.is_empty()
                && self.provenance_matrix_exceeded(rows.len())
            {
                content = content.child(
                    div()
                        .id("provenance-matrix-caption")
                        .test_support()
                        .aria_label("Showing list view (matrix fits up to 16 files and 6 commits).")
                        .ty(Ty::Caption)
                        .text_color(skin.muted)
                        .child("Showing list view (matrix fits up to 16 files and 6 commits)."),
                );
            }
            if rows.is_empty() {
                content = content.child(
                    self.summary(key)
                        .unwrap_or_else(|| "No changes found.".into()),
                );
            }
            let selected = self.lenses.selected;
            let count = rows.len();
            if count > 1 {
                for (label, next) in [
                    ("Previous", (selected + count - 1) % count),
                    ("Next", (selected + 1) % count),
                ] {
                    footer = footer.child(button(label, label, skin).on_click(
                        cx.listener(move |a, _, _, cx| a.select_result(next, false, None, cx)),
                    ));
                }
            }
            let mut api_detail = false;
            if let Some(row) = rows.get(selected) {
                if key == "permissions" {
                    if let Some(fact) = row.access.as_ref() {
                        let state = match fact.kind {
                            diffz_core::lens::permissions::AccessKind::Added => "Added",
                            diffz_core::lens::permissions::AccessKind::Removed => "Removed",
                            diffz_core::lens::permissions::AccessKind::Changed => "Changed",
                        };
                        let side = row
                            .range
                            .map(|(side, _, _)| if side == Side::Left { "Old" } else { "New" });
                        let heading = match side {
                            Some(side) => format!("{} · {side} · {state}", fact.resource),
                            None => format!("{} · {state}", fact.resource),
                        };
                        let card = |id: &'static str, label: &'static str, value: &str, fill| {
                            let level = ["none", "read", "write"].iter().position(|&s| s == value);
                            let fill = if level.is_some() {
                                skin.control(Ground::Surface)
                            } else {
                                fill
                            };
                            div()
                                .id(id)
                                .test_support()
                                .aria_label(format!("{label}: {value}"))
                                .flex_1()
                                .min_w_0()
                                .bg(fill)
                                .p_2()
                                .rounded_md()
                                .v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .ty(Ty::Caption)
                                        .text_color(skin.ink(Ink::Muted, fill))
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .ty(Ty::Body)
                                        .text_color(skin.ink(Ink::Text, fill))
                                        .child(value.to_owned()),
                                )
                                .when_some(level, |d, level| {
                                    d.child(div().h_flex().gap(SPACE_4).children((0..2).map(
                                        |index| {
                                            let color = if index >= level {
                                                skin.border
                                            } else if level == 2 {
                                                skin.warning
                                            } else {
                                                skin.accent
                                            };
                                            div()
                                                .flex_1()
                                                .h(SPACE_4)
                                                .rounded(crate::design::RADIUS_SM)
                                                .bg(color)
                                        },
                                    )))
                                })
                        };
                        let heading_label = heading.clone();
                        let mut block = div()
                            .id("permission-detail")
                            .test_support()
                            .v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("permission-heading")
                                    .test_support()
                                    .aria_label(heading_label)
                                    .ty(Ty::Heading)
                                    .child(heading),
                            );
                        let before = fact.before.as_deref();
                        let after = fact.after.as_deref();
                        match fact.kind {
                            diffz_core::lens::permissions::AccessKind::Changed => {
                                let mut pair = div().h_flex().items_center().gap_2();
                                if let Some(before) = before {
                                    pair = pair.child(card(
                                        "permission-before",
                                        "Before",
                                        before,
                                        skin.removed,
                                    ));
                                }
                                pair = pair
                                    .child(arrow(skin.muted).flex_shrink_0().test_alt_text("→"));
                                if let Some(after) = after {
                                    pair = pair.child(card(
                                        "permission-requested",
                                        "Requested",
                                        after,
                                        skin.added,
                                    ));
                                }
                                block = block.child(pair);
                            }
                            diffz_core::lens::permissions::AccessKind::Added => {
                                if let Some(after) = after {
                                    block = block.child(card(
                                        "permission-requested",
                                        "Requested",
                                        after,
                                        skin.added,
                                    ));
                                }
                            }
                            diffz_core::lens::permissions::AccessKind::Removed => {
                                if let Some(before) = before {
                                    block = block.child(card(
                                        "permission-before",
                                        "Before",
                                        before,
                                        skin.removed,
                                    ));
                                }
                            }
                        }
                        content = content.child(block);
                    }
                    if let Some(excerpt) = self.permission_excerpt(row, skin) {
                        content = content.child(excerpt);
                    }
                }
                if key == "api"
                    && let Some((old_sig, new_sig)) = row.api.as_ref()
                {
                    #[cfg(feature = "syntax")]
                    let (label, reason) = {
                        let key = (old_sig.clone(), new_sig.clone());
                        let mut cache = self.lenses.api_impacts.borrow_mut();
                        cache
                            .entry(key)
                            .or_insert_with(|| {
                                let impact = diffz_core::lens::api::impact(
                                    old_sig.as_deref(),
                                    new_sig.as_deref(),
                                );
                                (impact.label, impact.reason)
                            })
                            .clone()
                    };
                    #[cfg(not(feature = "syntax"))]
                    let (label, reason) = ("Changed", String::new());
                    let message = if reason.is_empty() {
                        label.to_owned()
                    } else {
                        format!("{label} · {reason}")
                    };
                    let before = old_sig.as_deref().unwrap_or("—");
                    let after = new_sig.as_deref().unwrap_or("—");
                    let (old_segments, new_segments): (SignatureSegments, SignatureSegments) = {
                        #[cfg(feature = "syntax")]
                        {
                            match (old_sig.as_deref(), new_sig.as_deref()) {
                                (Some(old), Some(new)) => {
                                    diffz_core::lens::api::signature_tokens_diff(old, new)
                                }
                                (Some(old), None) => (
                                    vec![(old.to_string(), true)],
                                    vec![("—".to_string(), false)],
                                ),
                                (None, Some(new)) => (
                                    vec![("—".to_string(), false)],
                                    vec![(new.to_string(), true)],
                                ),
                                (None, None) => (
                                    vec![("—".to_string(), false)],
                                    vec![("—".to_string(), false)],
                                ),
                            }
                        }
                        #[cfg(not(feature = "syntax"))]
                        {
                            (
                                vec![(before.to_string(), false)],
                                vec![(after.to_string(), false)],
                            )
                        }
                    };
                    content = content
                        .child(div().ty(Ty::Caption).child(message))
                        .child(
                            div()
                                .rounded_md()
                                .border_1()
                                .border_color(skin.border)
                                .p_2()
                                .child(signature_row(
                                    "api-old-signature",
                                    format!("Old signature: {before}"),
                                    old_segments,
                                    skin.removed,
                                    skin,
                                )),
                        )
                        .child(
                            div()
                                .rounded_md()
                                .border_1()
                                .border_color(skin.border)
                                .p_2()
                                .child(signature_row(
                                    "api-new-signature",
                                    format!("New signature: {after}"),
                                    new_segments,
                                    skin.added,
                                    skin,
                                )),
                        );
                    api_detail = true;
                }
                if key == "moves"
                    && let Some(pair) = self.movement(cx)
                {
                    content = content.child(pair);
                }
                let p = row.file.clone();
                let h = row.fold;
                if key == "noise" && self.folded(&p, h) {
                    footer = footer.child(button("lens-unfold", "Show Lines", skin).on_click(
                        cx.listener(move |a, _, _, cx| {
                            a.expand(&p, h);
                            a.select_result(selected, false, None, cx)
                        }),
                    ));
                }
                if key == "noise"
                    && self.summary("dependencies").is_some()
                    && self
                        .active
                        .as_ref()
                        .and_then(|a| a.snapshot.file(&row.file))
                        .is_some_and(|f| f.display_path().ends_with("Cargo.lock"))
                {
                    footer =
                        footer.child(button("lens-deps", "Dependencies", skin).on_click(
                            cx.listener(|a, _, _, cx| a.navigate_lens("dependencies", cx)),
                        ));
                }
                if let Some((side, line, end)) = self.active_target_range().or(row.range)
                    && self
                        .active
                        .as_ref()
                        .and_then(|a| a.snapshot.file(&row.file))
                        .is_some_and(|f| f.eligible(side, line, end))
                    && !self.folded(&row.file, row.fold)
                {
                    footer = footer
                        .child(format!(
                            "{} {line}",
                            if side == Side::Left { "Old" } else { "New" }
                        ))
                        .child(
                            button("lens-comment", "Comment", skin).on_click(cx.listener(
                                move |a, _, w, cx| {
                                    a.activate_result(selected, false, Some(w), cx);
                                    a.command(Command::Comment, w, cx)
                                },
                            )),
                        );
                }
                if row.error {
                    footer = footer.child(button("lens-view-patch", "View Patch", skin).on_click(
                        cx.listener(move |a, _, w, cx| {
                            a.activate_result(selected, true, Some(w), cx);
                            if compact {
                                a.inspector_visible = false;
                            }
                        }),
                    ));
                } else {
                    footer = footer.child(button("lens-open", "Open File", skin).on_click(
                        cx.listener(move |a, _, w, cx| {
                            a.activate_result(selected, true, Some(w), cx);
                            if compact {
                                a.inspector_visible = false;
                            }
                        }),
                    ));
                }
            }
            if key == "workflow"
                && let Some(links) = self.workflow_links(skin, cx)
            {
                content = content.child(links);
            }
            let show_schema_detail = key == "schema" && !self.lenses.tables.contains(key);
            if let Some(table) = self.lens_table(&rows, cx) {
                content = content.child(table);
            } else if !self.lenses.tables.contains(key)
                && let Some(map) = self.draw_relationships(width, cx)
            {
                content = content.child(map);
                if show_schema_detail && let Some(detail) = self.schema_detail(skin, cx) {
                    content = content.child(detail);
                }
            } else {
                if rows.len() == 1
                    && (key == "moves"
                        || (key == "api" && api_detail)
                        || (key == "permissions" && rows[0].access.is_some()))
                {
                } else if rows.len() > 16 {
                    let state = self
                        .lenses
                        .list
                        .get_or_init(|| ListState::new(rows.len(), ListAlignment::Top, px(160.)));
                    if state.item_count() != rows.len() {
                        state.reset(rows.len())
                    }
                    let app = cx.entity().downgrade();
                    content = content.child(
                        list(state.clone(), move |i, _, _| {
                            let app = app.clone();
                            let Some(row) = rows.get(i) else {
                                return div().into_any_element();
                            };
                            let mut el = list_row(("lens-result", i), row.title.clone(), skin)
                                .detail(row.detail.clone())
                                .current(i == selected)
                                .cursor(i == selected);
                            if row.path {
                                el = el.path();
                            }
                            if let Some(tooltip) = row.tooltip.clone() {
                                el = el.tooltip(tooltip);
                            }
                            el.on_click(move |_, _, cx| {
                                let _ = app.update(cx, |a, cx| a.select_result(i, false, None, cx));
                            })
                            .into_any_element()
                        })
                        .flex_1()
                        .min_h(px(125.)),
                    );
                } else {
                    let mut list_body = div()
                        .id("lens-small-results")
                        .v_flex()
                        .gap_1()
                        .flex_1()
                        .min_h(px(125.))
                        .overflow_y_scroll()
                        .track_scroll(&self.lenses.small_scroll);
                    for (i, row) in rows.into_iter().enumerate() {
                        let mut el = list_row(("lens-result", i), row.title, skin)
                            .detail(row.detail)
                            .current(selected == i)
                            .cursor(selected == i);
                        if row.path {
                            el = el.path();
                        }
                        if let Some(tooltip) = row.tooltip {
                            el = el.tooltip(tooltip);
                        }
                        list_body = list_body.child(el.on_click(
                            cx.listener(move |a, _, _, cx| a.select_result(i, false, None, cx)),
                        ));
                    }
                    content = content.child(list_body);
                }
                if show_schema_detail && let Some(detail) = self.schema_detail(skin, cx) {
                    content = content.child(detail);
                }
            }
        }
        div()
            .v_flex()
            .debug_selector(|| "lens-body".into())
            .when(compact || self.wide_lens(), |d| {
                d.h(px(320.)).max_h(relative(0.55)).border_b_1()
            })
            .when(!compact && !self.wide_lens(), |d| {
                d.flex_1().min_h_0().border_t_1()
            })
            .p_3()
            .gap_2()
            .bg(skin.surface)
            .text_color(skin.text)
            .border_color(skin.border)
            .child(head)
            .child(content)
            .child(div().ty(Ty::Caption).text_color(skin.muted).child(limits))
            .child(footer)
            .into_any_element()
    }
}
