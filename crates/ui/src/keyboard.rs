use crate::{
    app::{Panel, Workbench},
    commands::{COMMANDS, Command},
    viewport::Motion,
};
use gpui_kit::*;
impl Workbench {
    pub(crate) fn palette_matches(&self, cx: &App) -> Vec<usize> {
        let q = self.palette_input.read(cx).value().to_lowercase();
        COMMANDS
            .iter()
            .enumerate()
            .filter_map(|(i, (_, label, _))| label.to_lowercase().contains(&q).then_some(i))
            .collect()
    }
    pub(crate) fn handle_keys(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        // Escape first undoes a pinch magnification, and only that, like pinching back out.
        if key == "escape" && !mods.modified() && crate::magnify::reset(window) {
            cx.stop_propagation();
            return;
        }
        if self.panel == Panel::Line && self.handle_comment_menu_key(event, window, cx) {
            return;
        }
        if self.panel == Panel::None
            && self.find_visible
            && key == "enter"
            && (self.find_input.read(cx).focus_handle(cx).is_focused(window)
                || self.find_next_focus.contains_focused(window, cx))
        {
            self.navigate_hit(!mods.shift, cx);
            self.find_next_focus.focus(window, cx);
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
        if self.panel == Panel::Line && key == "enter" && (mods.platform || mods.control) {
            self.command(Command::Cancel, window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            self.command(Command::Cancel, window, cx);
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
            match key {
                "up" => self.palette_index = self.palette_index.saturating_sub(1),
                "down" => {
                    self.palette_index =
                        (self.palette_index + 1).min(matches.len().saturating_sub(1))
                }
                "enter" => {
                    if let Some(&i) = matches.get(self.palette_index) {
                        self.return_focus
                            .take()
                            .unwrap_or_else(|| self.diff_focus.clone())
                            .focus(window, cx);
                        self.set_panel(Panel::None);
                        self.command(COMMANDS[i].0, window, cx);
                    }
                }
                _ => return,
            }
            self.palette_scroll.scroll_to_item(self.palette_index);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.panel == Panel::Themes && self.panel_focus.contains_focused(window, cx) {
            let last = self.themes.len() + 1;
            match key {
                "up" => self.theme_index = self.theme_index.saturating_sub(1),
                "down" => self.theme_index = self.theme_index.saturating_add(1).min(last),
                "home" => self.theme_index = 0,
                "end" => self.theme_index = last,
                "enter" => match self.theme_index {
                    0 => {
                        self.set_builtin(true, window, cx);
                        self.command(Command::Cancel, window, cx);
                    }
                    1 => {
                        self.set_builtin(false, window, cx);
                        self.command(Command::Cancel, window, cx);
                    }
                    index => {
                        if let Some(reference) = self
                            .themes
                            .get(index.saturating_sub(2))
                            .map(|entry| entry.reference.clone())
                        {
                            self.apply_theme(Some(&reference), window, cx);
                            self.command(Command::Cancel, window, cx);
                        }
                    }
                },
                _ => return,
            }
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
                        self.maybe_ensure_home_briefing(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "up" if len > 0 => {
                        self.home.selected = self.home.selected.saturating_sub(1);
                        self.maybe_ensure_home_briefing(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    _ => {}
                }
                return;
            }
            if !mods.modified() {
                let len = self.home_rows(cx).len();
                match key {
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
                        self.ensure_home_briefing(cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    "k" | "up" if len > 0 => {
                        self.home.selected = self.home.selected.saturating_sub(1);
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
                        self.home.customize_open = !self.home.customize_open;
                        cx.stop_propagation();
                        cx.notify();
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
        if self.browser.focus.is_focused(window) {
            // The filter input sits inside the tree's key context, so a bound `?`
            // there would swallow the character while a filter is being typed.
            if key == "?" {
                self.command(Command::Keys, window, cx);
                cx.stop_propagation();
                return;
            }
            match key {
                "down" => {
                    self.browser.cursor =
                        (self.browser.cursor + 1).min(self.browser.rows.len().saturating_sub(1))
                }
                "up" => self.browser.cursor = self.browser.cursor.saturating_sub(1),
                "home" => self.browser.cursor = 0,
                "end" => self.browser.cursor = self.browser.rows.len().saturating_sub(1),
                "enter" => self.activate_tree(self.browser.cursor, window, cx, true),
                "right" | "left" => {
                    if let Some(row) = self.browser.rows.get(self.browser.cursor).cloned() {
                        if row.file.is_none() && row.expanded == (key == "left") {
                            self.activate_tree(self.browser.cursor, window, cx, false);
                        } else if key == "left" && row.depth > 0 {
                            if let Some(i) = (0..self.browser.cursor)
                                .rev()
                                .find(|&i| self.browser.rows[i].depth < row.depth)
                            {
                                self.browser.cursor = i;
                            }
                        } else if key == "right" {
                            self.browser.cursor = (self.browser.cursor + 1)
                                .min(self.browser.rows.len().saturating_sub(1));
                        }
                    }
                }
                "space" => {
                    if let Some(id) = self
                        .browser
                        .rows
                        .get(self.browser.cursor)
                        .and_then(|r| r.file.clone())
                    {
                        self.select_file(id, cx);
                        self.toggle_reviewed(cx);
                    }
                }
                _ => return,
            }
            self.browser.list.scroll_to_reveal_item(self.browser.cursor);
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
            if let Some(v) = &self.viewport {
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
