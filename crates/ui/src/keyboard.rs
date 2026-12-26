use crate::{
    app::{Panel, Workbench},
    commands::{COMMANDS, Command},
    viewport::Motion,
};
use diffz_core::fuzzy;
use gpui_kit::*;
use std::ops::Range;

/// A command the palette lists for the current search, with the parts of its label that
/// matched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaletteHit {
    pub index: usize,
    pub ranges: Vec<Range<usize>>,
}

/// The commands whose label matches `query`, best match first. An empty query lists every
/// command in the order they are written.
pub(crate) fn palette_hits(query: &str) -> Vec<PaletteHit> {
    fuzzy::rank(query, COMMANDS.iter().map(|(_, label, _)| *label))
        .into_iter()
        .map(|(index, found)| PaletteHit {
            index,
            ranges: found.ranges,
        })
        .collect()
}

/// Where the palette cursor lands when it moves one row, skipping rows that cannot run. It
/// stays where it is when no row in that direction can.
pub(crate) fn palette_step(enabled: &[bool], from: usize, forward: bool) -> usize {
    let found = if forward {
        (from + 1..enabled.len()).find(|&ix| enabled[ix])
    } else {
        (0..from.min(enabled.len())).rev().find(|&ix| enabled[ix])
    };
    found.unwrap_or(from)
}

/// The first row that can run, or the top when none can.
pub(crate) fn palette_first(enabled: &[bool]) -> usize {
    enabled.iter().position(|&on| on).unwrap_or(0)
}

impl Workbench {
    pub(crate) fn palette_matches(&self, cx: &App) -> Vec<PaletteHit> {
        let mut hits = palette_hits(self.palette_input.read(cx).value().as_ref());
        if self.command_blocked(Command::ShowArtifacts).is_some() {
            hits.retain(|hit| COMMANDS[hit.index].0 != Command::ShowArtifacts);
        }
        hits
    }
    /// Whether each of `hits` can run now, in the same order.
    pub(crate) fn palette_enabled(&self, hits: &[PaletteHit]) -> Vec<bool> {
        hits.iter()
            .map(|hit| self.command_blocked(COMMANDS[hit.index].0).is_none())
            .collect()
    }
    /// Why `command` cannot run now, or `None` when it can.
    pub(crate) fn command_blocked(&self, command: Command) -> Option<&'static str> {
        if matches!(
            command,
            Command::ShowLenses | Command::ShowNoise | Command::JumpOtherEnd
        ) {
            return self.show_lenses_blocked();
        }
        const NO_REVIEW: &str = "Open a review first.";
        if command == Command::Scope {
            return self.scope_blocker();
        }
        if self.scoped()
            && !matches!(
                command,
                Command::Home
                    | Command::Open
                    | Command::Recent
                    | Command::Refresh
                    | Command::Palette
                    | Command::Keys
                    | Command::Cancel
                    | Command::Files
                    | Command::Find
                    | Command::Copy
                    | Command::NextFile
                    | Command::PreviousFile
                    | Command::NextHunk
                    | Command::PreviousHunk
                    | Command::Wrap
                    | Command::Split
                    | Command::ZoomIn
                    | Command::ZoomOut
            )
        {
            return Some("Return to Everything first.");
        }
        if self.scoped()
            && self.displayed_viewport().is_none()
            && !matches!(
                command,
                Command::Home
                    | Command::Open
                    | Command::Recent
                    | Command::Refresh
                    | Command::Palette
                    | Command::Keys
                    | Command::Cancel
            )
        {
            return Some("This comparison has no changed files.");
        }
        let selection = || {
            self.displayed_viewport()
                .as_ref()
                .is_some_and(|v| v.borrow().selection.is_some())
        };
        match command {
            Command::OpenFindings if !self.supports_reports() => {
                Some("Open a local Git comparison first.")
            }
            Command::ShowArtifacts if self.showing_home || !self.is_github_pr_review() => {
                Some("Open a GitHub pull request first.")
            }
            Command::NextMarker | Command::PreviousMarker
                if self.showing_home
                    || self.rich_active()
                    || self
                        .viewport
                        .as_ref()
                        .is_none_or(|v| v.borrow().rows.is_empty()) =>
            {
                Some("Open a source diff first.")
            }
            Command::NextFile
            | Command::PreviousFile
            | Command::NextHunk
            | Command::PreviousHunk
            | Command::Find
            | Command::Comment
            | Command::CommentFile
            | Command::Preview
                if self.active.is_none() =>
            {
                Some(NO_REVIEW)
            }
            Command::NextFile | Command::PreviousFile if self.showing_home => {
                Some("Return to the review first.")
            }
            Command::Wrap | Command::Split | Command::ZoomIn | Command::ZoomOut
                if self.displayed_viewport().is_none() =>
            {
                Some(NO_REVIEW)
            }
            Command::Copy | Command::Export if self.active.is_none() => Some(NO_REVIEW),
            Command::Copy if !selection() => Some("Select source text first."),
            Command::Export if self.export_selection().is_none() => {
                Some("Select source text first.")
            }
            Command::OpenInEntire if self.entire_change_url().is_none() => {
                Some("This review is not an Entire Change.")
            }
            Command::TrailChanges
                if !self
                    .active
                    .as_ref()
                    .and_then(|a| a.snapshot.remote.as_ref())
                    .and_then(|t| t.entire.as_ref())
                    .is_some_and(|e| e.project_trail_id.is_some()) =>
            {
                Some("This review is not a Change in an Entire Trail.")
            }
            Command::UnfoldLines => match self.displayed_viewport() {
                Some(v) if v.borrow().fold_target().is_some() => None,
                Some(_) => Some("No folded lines to show here."),
                None => Some(NO_REVIEW),
            },
            _ => None,
        }
    }
    fn has_fold_target(&self) -> bool {
        self.displayed_viewport()
            .is_some_and(|v| v.borrow().fold_target().is_some())
    }
    /// Inputs dispatch Escape, other focus stops dispatch Cancel, and unbound keys
    /// reach handle_keys. Removing a focused menu field must leave a live key target.
    pub(crate) fn escape_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Panel::Line && self.composer.comment_slash.take().is_some() {
            self.composer
                .draft_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
            cx.notify();
        } else {
            self.command(Command::Cancel, window, cx);
        }
    }

    pub(crate) fn handle_keys(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_cleared_folds();
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        // Opening a marker can move focus into a draft. Repeats still
        // belong to the control that handled the original press.
        if event.is_held && self.marker_keys_down.contains(key) {
            cx.stop_propagation();
            return;
        }
        // Appearance applies on key-down and immediately restores the opener.
        // Keep repeats with the picker, but let a fresh press reach its new target.
        if matches!(key, "enter" | "space") {
            if event.is_held && (self.panel == Panel::Themes || self.appearance_keys.contains(key))
            {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            self.appearance_keys.remove(key);
        }
        if key == "i" && mods == Modifiers::secondary_key(cx) && !event.prefer_character_input {
            if !event.is_held {
                self.command(Command::Inspector, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        // Escape first undoes a pinch magnification, and only that, like pinching back out.
        if key == "escape" && !mods.modified() && crate::magnify::reset(window) {
            cx.stop_propagation();
            return;
        }
        if key == "s"
            && !mods.modified()
            && !event.prefer_character_input
            && self.panel == Panel::None
            && self.diff_focus.is_focused(window)
            && !self.showing_home
            && self.media.viewer.is_none()
            && !self.context_menu
            && !self.files_peek.shown()
            && window
                .context_stack()
                .iter()
                .any(|ctx| ctx.contains("WorkbenchDiff"))
        {
            if !event.is_held {
                self.command(Command::Scope, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::Scope && key != "escape" {
            self.scope_keys(event, window, cx);
            return;
        }
        if self.panel == Panel::Line && self.handle_comment_menu_key(event, window, cx) {
            return;
        }
        if self.panel == Panel::None && self.media.viewer.is_some() {
            // Let focused controls receive Enter and Space, but never run reader keys.
            if self.viewer_key(event, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.panel == Panel::None
            && self.finding()
            && key == "enter"
            && (self
                .find_field()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
                || self.find_next_focus.contains_focused(window, cx))
        {
            self.navigate_hit(!mods.shift, cx);
            cx.stop_propagation();
            return;
        }
        // A held Enter can arrive on the next choice after a panel switch.
        if key == "enter"
            && event.is_held
            && !mods.modified()
            && (matches!(self.panel, Panel::Open | Panel::Palette)
                || self.panel == Panel::None && self.showing_home)
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::Open && self.source_choices.is_some() && !mods.modified() {
            if self.loading && matches!(key, "up" | "down" | "home" | "end") {
                cx.stop_propagation();
                return;
            }
            let last = self
                .source_choices
                .as_ref()
                .unwrap()
                .entries()
                .len()
                .saturating_sub(1);
            let enter_here = self.panel_focus.is_focused(window)
                || self.open_input.read(cx).focus_handle(cx).is_focused(window);
            let handled = match key {
                "up" => {
                    self.source_choice_index = self.source_choice_index.saturating_sub(1);
                    true
                }
                "down" => {
                    self.source_choice_index = self.source_choice_index.saturating_add(1).min(last);
                    true
                }
                "home" => {
                    self.source_choice_index = 0;
                    true
                }
                "end" => {
                    self.source_choice_index = last;
                    true
                }
                "enter" if enter_here => {
                    self.choose_source(self.source_choice_index, cx);
                    true
                }
                _ => false,
            };
            if handled {
                self.reveal_source_choice();
                self.panel_focus.focus(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.panel == Panel::Open
            && key == "enter"
            && [&self.open_input, &self.base_input, &self.head_input]
                .iter()
                .any(|i| i.read(cx).focus_handle(cx).is_focused(window))
        {
            self.submit_open(cx);
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::Findings
            && key == "enter"
            && self
                .report_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.load_report(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::None
            && key == "left"
            && mods == Modifiers::alt()
            && self.diff_focus.is_focused(window)
            && self.can_return_from_report()
        {
            self.return_from_report(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::Export
            && key == "enter"
            && self.export_context.is_some()
            && self
                .export_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.export(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::Line && key == "enter" && (mods.platform || mods.control) {
            self.command(Command::Cancel, window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            self.escape_panel(window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "tab" {
            for _ in 0..256 {
                if mods.shift {
                    window.focus_prev(cx)
                } else {
                    window.focus_next(cx)
                }
                if self.panel == Panel::None || self.panel_focus.contains_focused(window, cx) {
                    break;
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.panel == Panel::Palette
            && self
                .palette_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            let matches = self.palette_matches(cx);
            let enabled = self.palette_enabled(&matches);
            match key {
                "up" => self.palette_index = palette_step(&enabled, self.palette_index, false),
                "down" => self.palette_index = palette_step(&enabled, self.palette_index, true),
                "enter" => {
                    if let Some(hit) = matches.get(self.palette_index)
                        && enabled[self.palette_index]
                    {
                        self.return_focus
                            .take()
                            .unwrap_or_else(|| self.diff_focus.clone())
                            .focus(window, cx);
                        self.set_panel(Panel::None);
                        self.command(COMMANDS[hit.index].0, window, cx);
                    }
                }
                _ => return,
            }
            self.palette_scroll.scroll_to_item(self.palette_index);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.panel == Panel::Markers
            && self.panel_focus.contains_focused(window, cx)
            && (self.panel_focus.is_focused(window) || !matches!(key, "space" | "enter"))
            && !mods.modified()
            && ((event.is_held && matches!(key, "enter" | "space"))
                || self.marker_key(key, window, cx))
        {
            if let Some(button) = ["enter", "space"].into_iter().find(|&k| k == key) {
                self.marker_keys_down.insert(button);
            }
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::Themes
            && self.panel_focus.contains_focused(window, cx)
            && !mods.modified()
        {
            let last = Self::INSTALLED_START + self.themes.len() - 1;
            match key {
                "left" | "right" => {
                    let sections = Self::APPEARANCE_STARTS;
                    let current =
                        sections.partition_point(|&start| start <= self.appearance_index) - 1;
                    if let Some(section) = crate::design::segment_step(key, current, sections.len())
                    {
                        self.jump_appearance(section, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                "up" => self.appearance_index = self.appearance_index.saturating_sub(1),
                "down" => self.appearance_index = (self.appearance_index + 1).min(last),
                "home" => self.appearance_index = 0,
                "end" => self.appearance_index = last,
                "enter" | "space" if self.panel_focus.is_focused(window) => {
                    window.prevent_default();
                    self.appearance_keys.insert(key.to_owned());
                    self.choose_appearance(self.appearance_index, window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            }
            self.panel_focus.focus(window, cx);
            self.reveal_appearance();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if (matches!(self.panel, Panel::Keys | Panel::Recent | Panel::Outbox)
            || (self.panel == Panel::Export && matches!(key, "pageup" | "pagedown")))
            && !mods.modified()
            && self.dialog_list.scroll_key(key, window, cx)
        {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.panel == Panel::Keys && key == "?" {
            self.command(Command::Cancel, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.panel != Panel::None {
            return;
        }
        if self.showing_home {
            if self
                .home
                .add_repo_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            {
                if key == "enter" {
                    self.submit_add_saved_repo(window, cx);
                    cx.stop_propagation();
                }
                return;
            }
            if self
                .home
                .starred_filter_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            {
                return;
            }
            if self
                .home
                .omnibox_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
            {
                let len = self.home_rows(cx).len();
                match key {
                    "enter" => {
                        self.submit_home_omnibox(window, cx);
                        cx.stop_propagation();
                    }
                    "down" if len > 0 => {
                        self.home.selected = (self.home.selected + 1).min(len - 1);
                        self.home.keyboard_cursor = true;
                        self.maybe_ensure_home_briefing(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "up" if len > 0 => {
                        self.home.selected = self.home.selected.saturating_sub(1);
                        self.home.keyboard_cursor = true;
                        self.maybe_ensure_home_briefing(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    _ => {}
                }
                return;
            }
            if !mods.modified() {
                if self.home_customize_has_focus(window, cx) {
                    if key == "," {
                        self.toggle_home_customize(window, cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                // A focused button, switch or row activates itself on Enter. Home reads
                // Enter for the cursor row only when nothing of its own has focus.
                let own_control_focused = window
                    .focused(cx)
                    .is_some_and(|f| f != self.home.focus && f != self.root_focus);
                let len = self.home_rows(cx).len();
                match key {
                    "enter" if own_control_focused => return,
                    "/" => {
                        self.home
                            .omnibox_input
                            .read(cx)
                            .focus_handle(cx)
                            .focus(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "j" | "down" if len > 0 => {
                        self.home.selected = (self.home.selected + 1).min(len - 1);
                        self.home.keyboard_cursor = true;
                        self.ensure_home_briefing(cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    "k" | "up" if len > 0 => {
                        self.home.selected = self.home.selected.saturating_sub(1);
                        self.home.keyboard_cursor = true;
                        self.ensure_home_briefing(cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    "enter" => {
                        self.activate_home_row(self.home.selected, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "i" => {
                        self.toggle_home_briefing(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "b" => {
                        self.command(Command::Files, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "r" => {
                        self.command(Command::Refresh, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "," => {
                        self.toggle_home_customize(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    _ => {}
                }
            }
            return;
        }
        if self.diff_focus.is_focused(window) && mods.alt && matches!(key, "up" | "down") {
            self.expand_context(
                if key == "up" {
                    crate::viewport::ContextRequest::Above
                } else {
                    crate::viewport::ContextRequest::Below
                },
                cx,
            );
            cx.stop_propagation();
            return;
        }
        if !mods.modified()
            && matches!(key, "enter" | "up" | "down")
            && self
                .scope
                .display
                .as_ref()
                .map_or(&self.filter_input, |d| &d.filter)
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            // A filtered tree can start with folders or commit headings. Skip
            // those, and never use a cursor left over from the previous query.
            let rows = &self.tree().rows;
            let target = if key == "up" {
                rows.iter().rposition(|row| row.file.is_some())
            } else {
                rows.iter().position(|row| row.file.is_some())
            };
            if let Some(index) = target {
                if key != "enter" {
                    self.tree_mut().cursor = index;
                    self.tree().focus.focus(window, cx);
                    self.tree().reveal_cursor();
                    cx.notify();
                } else if !event.is_held {
                    self.activate_tree(index, window, cx, true);
                }
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.tree().focus.is_focused(window) {
            // The filter input sits inside the tree's key context, so a bound `?`
            // there would swallow the character while a filter is being typed.
            if key == "?" {
                self.command(Command::Keys, window, cx);
                cx.stop_propagation();
                return;
            }
            let cursor = self.tree().cursor;
            let last = self.tree().rows.len().saturating_sub(1);
            match key {
                "enter" | "space" if event.is_held => {
                    cx.stop_propagation();
                    return;
                }
                "down" => self.tree_mut().cursor = (cursor + 1).min(last),
                "up" => self.tree_mut().cursor = cursor.saturating_sub(1),
                "home" => self.tree_mut().cursor = 0,
                "end" => self.tree_mut().cursor = last,
                "enter" => self.activate_tree(cursor, window, cx, true),
                "right" | "left" => {
                    if let Some(row) = self.tree().rows.get(cursor).cloned() {
                        if row.file.is_none() && row.expanded == (key == "left") {
                            self.activate_tree(cursor, window, cx, false);
                        } else if key == "left" && row.depth > 0 {
                            if let Some(i) = (0..cursor)
                                .rev()
                                .find(|&i| self.tree().rows[i].depth < row.depth)
                            {
                                self.tree_mut().cursor = i;
                            }
                        } else if key == "right"
                            && self
                                .tree()
                                .rows
                                .get(cursor + 1)
                                .is_some_and(|next| next.depth > row.depth)
                        {
                            self.tree_mut().cursor = cursor + 1;
                        }
                    }
                }
                "space" if !self.scoped() => {
                    if let Some(id) = self
                        .browser
                        .rows
                        .get(self.browser.cursor)
                        .and_then(|r| r.file.clone())
                    {
                        self.select_file(id, cx);
                        self.toggle_reviewed(cx);
                    } else {
                        self.activate_tree(self.browser.cursor, window, cx, false);
                    }
                }
                _ => return,
            }
            self.tree().reveal_cursor();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.diff_focus.is_focused(window) {
            if self.rich_active() && matches!(key, "pageup" | "pagedown") {
                if let Some(cache) = &self.rich_cache {
                    crate::rich_view::scroll_page(&cache.list, key == "pagedown");
                }
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter"
                && !mods.modified()
                && !self.scoped()
                && !self.context_menu
                && !self.rich_active()
            {
                if !event.is_held && self.has_fold_target() {
                    self.command(Command::UnfoldLines, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if event.is_held || self.open_marker(window, cx) {
                    self.marker_keys_down.insert("enter");
                    cx.stop_propagation();
                    return;
                }
            }
            if key == "right"
                && !mods.modified()
                && !self.scoped()
                && !self.context_menu
                && !self.rich_active()
                && self.has_fold_target()
            {
                self.command(Command::UnfoldLines, window, cx);
                cx.stop_propagation();
                return;
            }
            let document = mods.platform || mods.control;
            let motion = match key {
                "up" => Some(Motion::Up),
                "down" => Some(Motion::Down),
                "left" => Some(Motion::Left),
                "right" => Some(Motion::Right),
                "home" => Some(if document {
                    Motion::First
                } else {
                    Motion::Home
                }),
                "end" => Some(if document { Motion::Last } else { Motion::End }),
                _ => None,
            };
            if let Some(v) = self.displayed_viewport() {
                if let Some(motion) = motion {
                    v.borrow_mut().move_selection(motion, mods.shift);
                } else if key == "pageup" || key == "pagedown" {
                    let mut v = v.borrow_mut();
                    let height = v
                        .last
                        .as_ref()
                        .map_or(500., |f| f32::from(f.bounds.size.height));
                    v.scroll(0., height * if key == "pageup" { -0.85 } else { 0.85 });
                } else {
                    return;
                }
            }
            self.schedule_view_save(cx);
            cx.stop_propagation();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{palette_first, palette_hits, palette_step};
    use crate::commands::{COMMANDS, Command};

    #[test]
    fn an_empty_search_lists_every_command_in_order_with_nothing_lit() {
        let hits = palette_hits("");
        assert_eq!(hits.len(), COMMANDS.len());
        assert!(
            hits.iter()
                .enumerate()
                .all(|(ix, hit)| hit.index == ix && hit.ranges.is_empty())
        );
    }

    #[test]
    fn a_search_reports_which_letters_of_each_label_matched() {
        let hits = palette_hits("split");
        let split = hits
            .iter()
            .find(|hit| COMMANDS[hit.index].0 == Command::Split)
            .expect("Toggle split view matches");
        let label = COMMANDS[split.index].1;
        let lit: Vec<&str> = split.ranges.iter().map(|r| &label[r.clone()]).collect();
        assert_eq!(lit, ["split"]);
    }

    #[test]
    fn scattered_letters_match_and_a_query_with_no_match_lists_nothing() {
        assert!(
            palette_hits("tsv")
                .iter()
                .any(|hit| COMMANDS[hit.index].0 == Command::Split)
        );
        assert!(palette_hits("qzqz").is_empty());
    }

    #[test]
    fn the_cursor_skips_rows_that_cannot_run() {
        let enabled = [true, false, false, true, true];
        assert_eq!(palette_step(&enabled, 0, true), 3);
        assert_eq!(palette_step(&enabled, 3, false), 0);
        assert_eq!(palette_step(&enabled, 4, true), 4, "the end stays put");
        assert_eq!(palette_step(&enabled, 0, false), 0, "the top stays put");
        assert_eq!(
            palette_step(&[true, false], 0, true),
            0,
            "nothing below can run"
        );
    }

    #[test]
    fn the_cursor_starts_on_the_first_row_that_can_run() {
        assert_eq!(palette_first(&[false, false, true, true]), 2);
        assert_eq!(palette_first(&[false, false]), 0);
        assert_eq!(palette_first(&[]), 0);
    }
}
