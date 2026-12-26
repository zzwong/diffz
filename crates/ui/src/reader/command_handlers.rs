use super::*;

impl Workbench {
    /// A viewport that cleared folds to reveal a hidden line records it so the lens
    /// state can be expanded permanently on the next command or key.
    pub(crate) fn sync_cleared_folds(&mut self) {
        if self.scoped() {
            return;
        }
        let Some(v) = self.displayed_viewport() else {
            return;
        };
        if !v.borrow_mut().take_folds_cleared() {
            return;
        }
        let id = v.borrow().file.clone();
        self.expand_all_in_file(&id);
        self.sync_fold_info();
    }
    /// Pass the noise lens's fold reasons to the viewport so hidden lines explain
    /// why they folded and open re-wrapped hunks say so.
    pub(crate) fn sync_fold_info(&mut self) {
        if self.scoped() {
            return;
        }
        let Some(v) = self.displayed_viewport() else {
            return;
        };
        let file = v.borrow().file.clone();
        let (whole, hunks) = self.fold_info(&file);
        v.borrow_mut().set_fold_info(whole, &hunks);
    }
    pub fn command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if self.quick_menu.is_some() {
            if command == Command::Cancel {
                self.dismiss_quick_menu(window, cx);
            }
            return;
        }
        self.sync_cleared_folds();
        if self.panel == Panel::Scope
            || (self.scoped() && self.panel != Panel::None && command == Command::Cancel)
        {
            if command == Command::Cancel {
                self.set_panel(Panel::None);
                self.return_focus
                    .take()
                    .unwrap_or_else(|| self.diff_focus.clone())
                    .focus(window, cx);
                cx.notify();
            }
            return;
        }
        if self.scoped() {
            if self.panel != Panel::None && !matches!(command, Command::Cancel | Command::Keys) {
                return;
            }
            if self.command_blocked(command).is_some() {
                return;
            }
            if self.panel == Panel::None && command == Command::Cancel {
                if self.finding() {
                    self.scope.display.as_mut().unwrap().finding = false;
                    if let Some(v) = self.displayed_viewport() {
                        v.borrow_mut().active_search = None;
                    }
                    self.diff_focus.focus(window, cx);
                    cx.notify();
                } else {
                    self.everything(window, cx);
                }
                return;
            }
            if matches!(
                command,
                Command::Open | Command::Recent | Command::Refresh | Command::Home
            ) {
                self.everything(window, cx);
            }
        }
        // Workbench bindings can run even when a field owns the keyboard.
        if matches!(self.panel, Panel::Line | Panel::Markers) && command != Command::Cancel {
            return;
        }
        // Key listeners, native menu actions and toolbar clicks all arrive here.
        // A palette selection dismisses the palette before running the command.
        if self.panel != Panel::None
            && matches!(command, Command::Inspector | Command::Files | Command::Find)
        {
            return;
        }
        // The viewer covers the window, so whatever a command opens would sit hidden under it.
        if command == Command::Scope && self.media.viewer.is_some() {
            return;
        }
        if command != Command::Cancel && self.media.viewer.is_some() {
            self.close_viewer(window, cx);
        }
        // Replacing one dialog with another removes the first one's controls.
        // Keep the original opener rather than a handle that is about to vanish.
        if self.panel == Panel::None
            && matches!(
                command,
                Command::Open
                    | Command::Palette
                    | Command::Preview
                    | Command::OpenFindings
                    | Command::Export
                    | Command::Keys
                    | Command::Themes
            )
        {
            self.remember_panel_opener(window, cx);
        }
        match command {
            Command::Scope => self.open_scope(window, cx),
            Command::Home => self.enter_home(window, cx),
            Command::Recent => self.show_recents(window, cx),
            Command::Themes => self.show_themes(window, cx),
            Command::Open => {
                self.set_panel(Panel::Open);
                self.open_input.read(cx).focus_handle(cx).focus(window, cx);
            }
            Command::PasteOpen => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .map(|text| text.trim().to_string());
                match text.and_then(|text| Some((self.services.detect(&text)?, text))) {
                    // Clipboard text is not the user's own request: a patch path or an address
                    // on a host they have not signed in to waits for Enter.
                    Some((found, text)) => match found.request {
                        request @ OpenRequest::Remote { .. } => {
                            let services = self.services.clone();
                            let job = request.clone();
                            cx.spawn_in(window, async move |this, cx| {
                                let host = cx
                                    .background_spawn(async move { services.unconfirmed_host(&job) })
                                    .await;
                                let _ = this.update_in(cx, |this, window, cx| match host {
                                    Some(host) => {
                                        let note = format!("Press Enter to open {host}");
                                        this.prefill_open(text, note, window, cx)
                                    }
                                    None => {
                                        if let Err(refused) = this.take_handoff(Some(request), cx) {
                                            this.status = refused;
                                        }
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }
                        OpenRequest::LocalWorktree(path) => self.prefill_open(
                            path.display().to_string(),
                            "Press Enter to open this local repository".into(),
                            window,
                            cx,
                        ),
                        _ => self.prefill_open(
                            text,
                            "Press Enter to open this patch file".into(),
                            window,
                            cx,
                        ),
                    },
                    None => {
                        self.status = "The clipboard holds no pull request, merge request, compare address, or patch file.".into()
                    }
                }
                cx.notify();
            }
            Command::Palette => {
                self.set_panel(Panel::Palette);
                self.palette_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.palette_index = 0;
                self.palette_scroll.scroll_to_item(0);
                self.palette_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            Command::Find => {
                if let Some(display) = &mut self.scope.display {
                    display.finding = true;
                } else {
                    self.find_visible = true;
                }
                self.find_field()
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            Command::Files => {
                if let Some(display) = &mut self.scope.display {
                    display.files = !display.files;
                    if display.files && window.last_input_was_keyboard() {
                        display.browser.focus.focus(window, cx);
                    } else {
                        self.diff_focus.focus(window, cx);
                    }
                } else if self.showing_home {
                    self.home.rail_visible = !self.home.rail_visible;
                } else {
                    self.files_visible = !self.files_visible;
                    self.reset_files_peek();
                    if !self.files_visible {
                        self.diff_focus.focus(window, cx);
                    } else if window.last_input_was_keyboard() {
                        self.browser.focus.focus(window, cx);
                    }
                    self.schedule_view_save(cx);
                }
            }
            Command::ShowLenses => {
                if self.show_lenses_blocked().is_none() {
                    self.show_lenses(window, cx);
                }
            }
            Command::ShowArtifacts => {
                if self.command_blocked(command).is_none() {
                    self.inspector_visible = true;
                    self.choose_kind(crate::review_panels::ContextKind::Artifacts, window, cx);
                }
            }
            Command::ShowNoise => {
                if self.show_lenses_blocked().is_none() {
                    self.toggle_lens("noise", cx);
                    self.sync_fold_info();
                }
            }
            Command::JumpOtherEnd => {
                if self.command_blocked(command).is_none() && !self.jump_other_move_end(cx) {
                    self.status = "No moved block in this file.".into();
                }
            }
            Command::UnfoldLines => {
                let target = self.displayed_viewport().and_then(|v| {
                    let v = v.borrow();
                    v.fold_target().map(|h| (v.file.clone(), h))
                });
                if let Some((id, h)) = target {
                    match h {
                        Some(h) => self.expand(&id, Some(h)),
                        None => self.expand_all_in_file(&id),
                    }
                    self.sync_fold_info();
                }
            }
            Command::Inspector => {
                if self.showing_home {
                    self.toggle_home_briefing(window, cx);
                    return;
                }
                self.inspector_visible = !self.inspector_visible;
                if self.inspector_visible {
                    self.overview_focus.focus(window, cx);
                }
                if !self.inspector_visible {
                    self.media.leave_panel();
                    self.overview_hovered = false;
                    self.context_menu = false;
                    self.diff_focus.focus(window, cx);
                }
                self.schedule_view_save(cx);
            }
            Command::Wrap | Command::Split | Command::ZoomIn | Command::ZoomOut => {
                if let Some(view) = self.displayed_viewport() {
                    let mut v = view.borrow_mut();
                    let mut split = v.split;
                    let mut wrap = v.wrap;
                    let mut font = v.font_size;
                    match command {
                        Command::Wrap => wrap = !wrap,
                        Command::Split => {
                            split = !self.preferred_split();
                            if let Some(display) = &mut self.scope.display {
                                display.split = split;
                            } else {
                                self.settings.split = split;
                            }
                        }
                        Command::ZoomIn => font += 1.0,
                        Command::ZoomOut => font -= 1.0,
                        _ => {}
                    }
                    v.configure(split, wrap, font);
                    if self.scoped() {
                        cx.notify();
                        return;
                    }
                    self.settings.font_size = v.font_size;
                    if matches!(command, Command::Wrap) {
                        self.settings.wrap = Some(wrap);
                    }
                }
                self.save_settings(cx);
            }
            Command::Rich => {
                self.settings.rich = !self.settings.rich;
                self.save_settings(cx);
            }
            Command::RichInline => {
                self.settings.rich_inline = !self.settings.rich_inline;
                self.save_settings(cx);
            }
            Command::GroupByCommit if self.has_commits() => self.toggle_commit_groups(cx),
            Command::GroupByCommit => {
                self.status = "This review lists no commits to group files by.".into();
            }
            Command::Theme => {
                if self.theme.is_some() {
                    // Clearing the selected theme keeps the palette's light or dark choice.
                    self.apply_theme(None, window, cx);
                    self.status = "Theme removed; built-in colours are back".into();
                } else {
                    self.dark = !self.dark;
                    self.settings.dark = self.dark;
                    crate::app::apply_appearance(self.dark, None, Some(window), cx);
                    self.save_settings(cx);
                }
            }
            Command::Copy => {
                if let Some(v) = self.displayed_viewport()
                    && let Some(s) = &v.borrow().selection
                {
                    match v.borrow().snapshot.copy_selection(s) {
                        Ok(text) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            self.reader_status("Copied the original source bytes without wrap breaks or gutter text.".into());
                        }
                        Err(e) => self.reader_status(e),
                    }
                }
            }
            Command::Comment => self.new_draft(window, cx),
            Command::CommentFile => self.new_draft_file(window, cx),
            Command::Preview => {
                self.set_panel(Panel::Preview);
                self.summary_input
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
                let summary = self
                    .active
                    .as_ref()
                    .map_or_else(String::new, |a| a.view.review_summary.clone());
                self.summary_input
                    .update(cx, |s, cx| s.set_value(summary, window, cx));
            }
            Command::Refresh => {
                if self.showing_home {
                    self.refresh_home_data(true, cx);
                    cx.notify();
                    return;
                }
                // A refresh of a review resumed from Recents must query the provider,
                // rather than reuse the local store.
                let remote = self
                    .active
                    .as_ref()
                    .and_then(|a| a.snapshot.remote.as_ref())
                    .and_then(|t| Some(self.services.provider(&t.provider)?.reopen(t)));
                let request = match (self.last_request.clone(), remote) {
                    (Some(OpenRequest::Resume(_)) | None, Some(remote)) => Some(remote),
                    (Some(request), _) => Some(request),
                    (None, None) => None,
                };
                if let Some(request) = request {
                    self.open(request, true, cx)
                } else {
                    self.status = "Nothing can refresh until a source is open.".into();
                }
            }
            Command::NextMarker | Command::PreviousMarker => {
                if self.command_blocked(command).is_none() {
                    self.step_marker(command == Command::NextMarker, window, cx);
                }
            }
            Command::NextHunk | Command::PreviousHunk => {
                let forward = command == Command::NextHunk;
                let target = self
                    .displayed_viewport()
                    .and_then(|v| v.borrow_mut().next_hunk(forward));
                self.reader_status(if let Some((index, total)) = target {
                    format!("Hunk {index} of {total}")
                } else if forward {
                    "This file has no later hunk. Press ] to move to the next file.".into()
                } else {
                    "This file has no earlier hunk. Press [ to move to the previous file.".into()
                });
                self.diff_focus.focus(window, cx);
            }
            Command::NextFile | Command::PreviousFile => {
                if self.command_blocked(command).is_none() {
                    self.step_file(command == Command::NextFile, cx);
                    self.sync_fold_info();
                }
            }
            Command::Keys => {
                if self.panel == Panel::Keys {
                    self.command(Command::Cancel, window, cx);
                } else {
                    self.set_panel(Panel::Keys);
                    self.panel_focus.focus(window, cx);
                }
            }
            Command::OpenFindings => {
                if self.supports_reports() {
                    self.set_panel(Panel::Findings);
                    self.report_input
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                }
            }
            Command::Export => {
                self.begin_export(cx);
                // The path is the one thing the panel asks for, so typing starts there.
                if self.panel == Panel::Export {
                    self.export_input
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                }
            }
            Command::OpenInEntire => match self.entire_change_url() {
                Some(url) => self.open_external_url(&url, cx),
                None => self.status = "This review is not an Entire Change.".into(),
            },
            Command::TrailChanges => self.open_trail_changes(cx),
            Command::Cancel => {
                if self.panel == Panel::None && self.media.viewer.is_some() {
                    self.close_viewer(window, cx);
                } else if self.panel != Panel::None {
                    // Reflow behind a reader can carry its opener off screen.
                    if (self.panel == Panel::Markers
                        || (self.panel == Panel::Line && self.composer.from_gutter))
                        && let Some(v) = &self.viewport
                    {
                        v.borrow_mut().reveal_marker_opener();
                    }
                    self.marker_panel = None;
                    self.set_panel(Panel::None);
                    self.line_context = None;
                    self.selected_draft = None;
                    self.discard_candidate = None;
                    self.composer.comment_slash = None;
                    self.thread_root = None;
                    self.return_focus
                        .take()
                        .unwrap_or_else(|| {
                            if self.showing_home {
                                self.home.focus.clone()
                            } else {
                                self.diff_focus.clone()
                            }
                        })
                        .focus(window, cx);
                } else if !self.showing_home && self.files_peek.shown() {
                    self.reset_files_peek();
                    self.diff_focus.focus(window, cx);
                } else if self.showing_home {
                    if self.home.customize_open {
                        self.close_home_customize(window, cx);
                    } else if self.home.add_repo_open
                        || self
                            .home
                            .add_repo_input
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window)
                    {
                        self.home.add_repo_open = false;
                        self.home.focus.focus(window, cx);
                    } else if self
                        .home
                        .starred_filter_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                    {
                        self.home
                            .starred_filter_input
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        self.home.focus.focus(window, cx);
                    } else if self
                        .home
                        .omnibox_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                    {
                        if !self.home.omnibox_input.read(cx).value().is_empty() {
                            self.home
                                .omnibox_input
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            self.home.selected = 0;
                        } else {
                            self.home.focus.focus(window, cx);
                        }
                    } else if self.home.briefing_overlay_open {
                        self.home.briefing_overlay_open = false;
                        self.home.focus.focus(window, cx);
                    } else if self.active.is_some() {
                        self.return_to_reader(cx);
                    } else {
                        self.home.focus.focus(window, cx);
                    }
                } else {
                    // Esc closes what is open on top first: the kind menu, then the panel.
                    if self.inspector_visible && self.context_menu {
                        self.context_menu = false;
                        self.context_selector.focus(window, cx);
                        cx.notify();
                        return;
                    }
                    if self
                        .filter_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                    {
                        self.browser.filter_open = false;
                        self.browser.focus.focus(window, cx);
                        cx.notify();
                        return;
                    }
                    if self.inspector_visible
                        && (self.overview_hovered
                            || self.overview_focus.contains_focused(window, cx))
                    {
                        self.media.leave_panel();
                        self.inspector_visible = false;
                        self.context_menu = false;
                        self.overview_hovered = false;
                    } else if self.find_visible {
                        self.find_visible = false;
                        if let Some(v) = &self.viewport {
                            v.borrow_mut().active_search = None;
                        }
                    } else if let Some(v) = &self.viewport {
                        v.borrow_mut().selection = None;
                    }
                    self.return_focus
                        .take()
                        .unwrap_or_else(|| self.diff_focus.clone())
                        .focus(window, cx);
                }
            }
        }
        cx.notify();
    }
    pub fn navigate_hit(&mut self, forward: bool, cx: &mut Context<Self>) {
        let (hits, index) = match &mut self.scope.display {
            Some(display) => (&display.hits, &mut display.index),
            None => (&self.search_hits, &mut self.search_index),
        };
        if hits.is_empty() {
            return;
        }
        *index = if *index >= hits.len() {
            if forward { 0 } else { hits.len() - 1 }
        } else if forward {
            (*index + 1) % hits.len()
        } else {
            (*index + hits.len() - 1) % hits.len()
        };
        let h = hits[*index].clone();
        self.select_file(h.file.clone(), cx);
        self.sync_fold_info();
        if let Some(v) = self.displayed_viewport() {
            let p = SourcePoint {
                snapshot: v.borrow().snapshot.id.clone(),
                file: h.file.clone(),
                side: h.side,
                line: h.line,
                byte_column: h.bytes.start,
            };
            let q = SourcePoint {
                byte_column: h.bytes.end,
                ..p.clone()
            };
            let cleared = {
                let mut v = v.borrow_mut();
                v.reveal_range(p.clone(), h.bytes.end);
                v.select_search_match(SourceSelection { start: p, end: q });
                v.take_folds_cleared()
            };
            if cleared {
                self.expand_all_in_file(&h.file);
            }
        }
        self.schedule_view_save(cx);
        cx.notify();
    }
    pub fn accept_offer(&mut self, cx: &mut Context<Self>) {
        if self.scoped() || self.accepting {
            return;
        }
        if self.loading {
            self.status = "Wait for the current operation before changing revisions.".into();
            cx.notify();
            return;
        }
        if !self.can_queue_review(cx) {
            return;
        }
        if let Some(mut offer) = self.offered.take() {
            let mut initial = Default::default();
            if let (Some(progress), Some(active)) = (&offer.progress, &self.active) {
                progress.apply(&active.snapshot.id, &active.view.preferences, &mut initial);
            }
            let services = self.services.clone();
            // The old reader remains editable. Even an edit that finishes saving
            // before SQLite returns invalidates this handoff and its inherited marks.
            self.accepting = true;
            self.status = "Opening the new revision…".into();
            let generation = self.open_generation;
            let writes = self.wait_for_installation();
            cx.spawn(async move |this, cx| {
                let saved = writes.await;
                let (result, offer) = cx.background_spawn(async move {
                    let result = saved.and_then(|()| services.accept_revision(&mut offer.opened, initial));
                    (result, offer)
                }).await;
                let _ = this.update(cx, |app, cx| {
                    app.accepting = false;
                    match result {
                        Err(e) => {
                            app.status = e.message;
                            app.offered = Some(offer);
                        }
                        Ok(()) if app.open_generation != generation || app.handoff_blocker(cx).is_some() => {
                            app.status = "Kept the current review. Open the new revision when you’re ready.".into();
                            app.offered = Some(offer);
                        }
                        Ok(()) => {
                            app.install_review(offer.opened, offer.reports, crate::app::Installation::Fresh, cx);
                            app.status = "The new revision is active. Older drafts stay in their session; comments were not remapped.".into();
                        }
                    }
                    cx.notify();
                });
            }).detach();
            cx.notify();
        }
    }
}
