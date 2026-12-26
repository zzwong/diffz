use super::{shutdown::SaveState, *};
use crate::file_browser::NOISE_GROUP_KEY;
use crate::media;
use diffz_core::{
    commits::group_by_commit_at_base, file_tree::RowGroup, lens::Report, review_details::Release,
};

pub(super) fn excerpt_channel(
    request: &OpenRequest,
) -> Option<(ExcerptSink, smol::channel::Receiver<SavedExcerpt>)> {
    if !matches!(request, OpenRequest::Remote { provider, .. } if provider.is_github()) {
        return None;
    }
    let (tx, rx) = smol::channel::bounded(1);
    Some((
        Box::new(move |lines| {
            let _ = tx.try_send(lines);
        }),
        rx,
    ))
}

// Summarize only text the provider supplied. Don't parse arbitrary-sized
// descriptions on the install path, or expose hidden Markdown comments.
fn review_focus(snapshot: &Snapshot) -> Option<SharedString> {
    let overview = &snapshot.overview;
    [
        overview.trail.as_ref().and_then(|t| t.intent.as_deref()),
        overview.description.as_deref(),
    ]
    .into_iter()
    .flatten()
    .find_map(|text| diffz_core::review_details::review_summary(text, 140).map(Into::into))
}

impl Active {
    // The listing can lose a file without changing the patch. Keep live row
    // handles by file ID; the handles left over belong to expired sources.
    fn evidence_files(
        snapshot: &Snapshot,
        old: &mut HashMap<FileId, FocusHandle>,
        cx: &App,
    ) -> HashMap<FileId, FocusHandle> {
        snapshot
            .patch
            .files
            .iter()
            .filter(|file| media::candidate(snapshot, file))
            .map(|file| {
                let handle = old.remove(&file.id).unwrap_or_else(|| cx.focus_handle());
                (file.id.clone(), handle)
            })
            .collect()
    }

    fn replace_snapshot(
        &mut self,
        snapshot: Arc<Snapshot>,
        blame: diffz_core::review_details::BlameRead,
    ) {
        // The same patch can return with different comments on refresh.
        self.threads = diffz_core::review_details::ThreadIndex::new(&snapshot);
        self.review_focus = review_focus(&snapshot);
        self.snapshot = snapshot;
        self.blame = Rc::new(blame);
    }
}

impl Workbench {
    /// A new snapshot retires pending presses, even when a commit keeps focus.
    /// Resolve dropped stops while the old dispatch tree still owns them.
    pub(crate) fn sync_description_commits(&mut self, window: &mut Window, cx: &mut App) {
        let Some(active) = &self.active else { return };
        let actions = &mut self.description_commits;
        let snapshot = Arc::downgrade(&active.snapshot);
        if actions.snapshot.ptr_eq(&snapshot) {
            return;
        }
        actions.snapshot = snapshot;
        actions.projection += 1;
        let mut old = std::mem::take(&mut actions.stops);
        if let Some(list) = &active.snapshot.overview.commits {
            for (i, commit) in list.commits.iter().enumerate() {
                if list.open_request(i).is_some() {
                    let focus = old.remove(&commit.sha).unwrap_or_else(|| cx.focus_handle());
                    actions.stops.insert(commit.sha.clone(), focus);
                }
            }
        }
        let gone = |f: &FocusHandle| old.values().any(|h| h == f);
        if self.return_focus.as_ref().is_some_and(gone) {
            self.return_focus = Some(self.diff_focus.clone());
        }
        if window.focused(cx).as_ref().is_some_and(gone) {
            self.diff_focus.focus(window, cx);
        }
    }

    pub fn open(&mut self, request: OpenRequest, refresh: bool, cx: &mut Context<Self>) {
        self.open_pending(request, refresh, None, cx);
    }
    /// Opens a request from a later `diffz` invocation the way the Open panel does. Without one,
    /// the window only comes forward.
    pub fn take_handoff(
        &mut self,
        request: Option<OpenRequest>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(request) = request else {
            return Ok(());
        };
        if let Some(blocker) = self.handoff_blocker(cx) {
            return Err(blocker.into());
        }
        self.open(request, false, cx);
        Ok(())
    }
    /// Why opening another review now would lose work, if it would. Drafts are saved as they are
    /// typed, but a reply or a comment on a line that takes none lives only in the composer.
    pub(crate) fn handoff_blocker(&self, cx: &App) -> Option<&'static str> {
        self.blocker_for(self.save_state(), cx)
    }

    fn blocker_for(&self, saves: SaveState, cx: &App) -> Option<&'static str> {
        let draft = self.selected_draft.as_ref().and_then(|id| {
            let drafts = &self.active.as_ref()?.drafts;
            drafts.iter().find(|d| &d.id == id)
        });
        handoff_blocker(
            saves != SaveState::Ready,
            self.panel == Panel::Line
                && composing(
                    &self.composer.draft_input.read(cx).value(),
                    draft.map(|d| d.body.as_str()),
                ),
            self.panel == Panel::Preview
                && matches!(self.review_preview, Some(ReviewPreview::Ready(_))),
        )
    }
    /// Follows the Open panel's text: a recognized source selects its tab and is named beside the
    /// field. Text that is not recognized returns to the tab as it was chosen by hand.
    pub(crate) fn detect_source_mode(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let found = self.services.detect(text);
        let mode = mode_after_detection(&self.chosen_mode, found.as_ref().map(|f| &f.request));
        if mode != self.source_mode {
            let hint = self.mode_hint(&mode);
            self.open_input
                .update(cx, |input, cx| input.set_placeholder(hint, window, cx));
            self.source_mode = mode;
        }
        // A directory identifies a repository, not which changes to review.
        // Keep the chosen scope's help visible instead of advertising Working tree.
        self.detected = found
            .filter(|f| {
                !matches!(f.request, OpenRequest::LocalWorktree(_))
                    || self.source_mode == SourceMode::Worktree
            })
            .map(|f| f.label);
        cx.notify();
    }
    fn mode_hint(&self, mode: &SourceMode) -> String {
        match mode {
            SourceMode::Remote(provider) => self
                .services
                .provider(provider)
                .map_or(String::new(), |p| p.address_hint().to_string()),
            SourceMode::Patch => "/path/to/change.patch".into(),
            _ => "/path/to/repository".into(),
        }
    }
    /// Puts `text` in the Open field, named and selected as a detected source would be, and waits
    /// for Enter with `note` beside it.
    pub(crate) fn prefill_open(
        &mut self,
        text: String,
        note: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_panel(Panel::Open);
        self.open_input
            .update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        self.detect_source_mode(&text, window, cx);
        self.open_input.read(cx).focus_handle(cx).focus(window, cx);
        self.status = note;
        cx.notify();
    }
    pub(crate) fn is_opening(&self, request: &OpenRequest) -> bool {
        self.loading && self.loading_request.as_ref() == Some(request)
    }

    pub(crate) fn opening_status(request: &OpenRequest) -> String {
        match request {
            OpenRequest::Remote { address, .. } => format!("Opening {address}…"),
            OpenRequest::LocalGit { .. }
            | OpenRequest::LocalChanges(_)
            | OpenRequest::LocalIndex(_)
            | OpenRequest::LocalWorktree(_) => "Opening local repository…".into(),
            OpenRequest::Resume(_) => "Resuming saved review…".into(),
            OpenRequest::Patch(path) => format!(
                "Opening {}…",
                path.file_name()
                    .map_or_else(|| "patch".into(), |name| name.to_string_lossy())
            ),
            OpenRequest::Fixture(id) => format!("Opening fixture {id}…"),
        }
    }

    /// The excerpt never becomes an active reader, so it cannot acquire drafts,
    /// change recency, run lenses or supply a target to a review command.
    pub(super) fn watch_excerpt(
        &mut self,
        rx: smol::channel::Receiver<SavedExcerpt>,
        cx: &mut Context<Self>,
    ) {
        if !self.loading || self.open_cancel.cancelled() {
            return;
        }
        // The background open often wins the race with window creation.
        // Include its lines in the first frame without waiting on the UI thread.
        if let Ok(lines) = rx.try_recv() {
            self.saved_excerpt = Some(lines);
            return;
        }
        let generation = self.open_generation;
        cx.spawn(async move |this, cx| {
            if let Ok(lines) = rx.recv().await {
                let _ = this.update(cx, |app, cx| {
                    if app.loading
                        && app.open_generation == generation
                        && !app.open_cancel.cancelled()
                    {
                        app.saved_excerpt = Some(lines);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn open_pending(
        &mut self,
        request: OpenRequest,
        refresh: bool,
        pending: Option<(Cancellation, Task<Result<Opened, ServiceError>>)>,
        cx: &mut Context<Self>,
    ) {
        self.start_open(request, refresh, pending, None, cx);
    }

    fn start_open(
        &mut self,
        request: OpenRequest,
        refresh: bool,
        pending: Option<(Cancellation, Task<Result<Opened, ServiceError>>)>,
        commit_opener: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        self.clear_scope();
        if !refresh && self.is_opening(&request) {
            return;
        }
        if self.showing_home {
            self.home.briefing_cancel.cancel();
            self.home.briefing_loading = None;
        }
        // Continuing the installed review needs neither a read nor a new refresh target.
        if !refresh
            && let OpenRequest::Resume(id) = &request
            && self.active.as_ref().is_some_and(|a| a.snapshot.id == *id)
        {
            if self.showing_home || matches!(self.panel, Panel::Recent | Panel::Open) {
                self.return_to_reader(cx);
            } else if self.loading {
                self.cancel_source_selection();
            }
            // Continuing is safe, but a recency-only write cannot replace an
            // unfinished install: it still owns the new metadata and staged view.
            if self.save_state() == SaveState::Ready {
                self.promote_active(Installation::Resume, cx);
            }
            cx.notify();
            return;
        }
        if !self.can_queue_review(cx) {
            return;
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        self.cancel_allocator_trim();
        // Refresh cancels the batch, not the installed reader's request. A batch
        // may still be waiting on writes or on the previous reader's completion.
        if refresh && self.blame_demand.as_ref().is_some_and(|d| !d.cancelled()) {
            self.blame_deferred = self.active.as_ref().map(|a| a.snapshot.id.clone());
        }
        self.open_cancel.cancel();
        self.saved_excerpt = None;
        self.source_choices = None;
        self.source_choice_index = 0;
        let (cancel, pending) = match pending {
            Some((cancel, task)) => (cancel, Some(task)),
            None => (Cancellation::default(), None),
        };
        self.open_cancel = cancel;
        self.open_generation += 1;
        let generation = self.open_generation;
        let cancel = self.open_cancel.clone();
        let services = self.services.clone();
        let registry = self.registry.clone();
        let lens_cancel = cancel.clone();
        let job = request.clone();
        let previous = self
            .active
            .as_ref()
            .filter(|_| refresh)
            .map(|a| a.snapshot.clone());
        let same_request = self.last_request.as_ref() == Some(&request);
        // A local Resume only rereads the saved snapshot. It has no fresh metadata to write.
        let installation = match request {
            OpenRequest::Resume(_) => Installation::Resume,
            _ => Installation::Fresh,
        };
        let store = (installation == Installation::Fresh).then(|| services.clone());
        self.loading = true;
        self.open_failure = None;
        self.status = Self::opening_status(&request);
        self.loading_request = Some(request.clone());
        // Pending tasks own their own source read. Never start a second one
        // or bypass the ordered save wait to fetch an excerpt.
        let excerpt = if pending.is_none() && !refresh && (!same_request || self.showing_home) {
            excerpt_channel(&request).map(|(send, rx)| {
                self.watch_excerpt(rx, cx);
                send
            })
        } else {
            None
        };
        let awaiting_excerpt = excerpt.is_some();
        let writes = self.wait_for_installation();
        cx.spawn(async move |this, cx| {
            let saved = writes.await;
            if cancel.cancelled() {
                return;
            }
            let result = match (saved, pending) {
                (Err(error), _) => Err(error),
                (Ok(()), Some(task)) => task.await,
                (Ok(()), None) => {
                    cx.background_spawn(async move {
                        services.preview_with_excerpt(job, cancel, excerpt)
                    })
                    .await
                }
            };
            diffz_core::timing::mark("snapshot opened");
            // Lenses read the patch before the review is installed, so their marks are there at
            // first paint. Every way a snapshot reaches `install_review` passes through here.
            let result = match result {
                Ok(mut opened) => {
                    cx.background_spawn(async move {
                        let reports = registry.project(&opened.snapshot, &lens_cancel);
                        // Finish cancellable projection before committing. A failed save leaves
                        // the reader on the same metadata it would restore after a restart.
                        if let Some(store) = store
                            && !lens_cancel.cancelled()
                        {
                            if !refresh {
                                store.stage_source(&mut opened, &lens_cancel)?;
                            } else if let Some(old) = &previous
                                && old.id == opened.snapshot.id
                            {
                                store.save_refresh(&old.id, &opened.snapshot, &lens_cancel)?;
                            }
                        }
                        let progress = previous.and_then(|old| {
                            diffz_core::progress::RevisionProgress::compare(
                                &old,
                                &opened.snapshot,
                                same_request,
                            )
                        });
                        Ok(RevisionOffer {
                            opened,
                            reports,
                            progress,
                        })
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            diffz_core::timing::mark("lenses");
            let _ = this.update(cx, |app, cx| {
                if app.open_generation != generation {
                    return;
                }
                let result = match result {
                    Ok(offer)
                        if refresh
                            && app
                                .active
                                .as_ref()
                                .is_some_and(|a| a.snapshot.id == offer.opened.snapshot.id) =>
                    {
                        app.offered = None;
                        app.refresh_snapshot(offer.opened.snapshot, cx);
                        return;
                    }
                    other => other,
                };
                app.saved_excerpt = None;
                app.loading = false;
                app.loading_request = None;
                // The old editor stays live while the source and lenses load. A choice
                // list replaces the editor too, even though it arrives as an error.
                let replaces_editor = match &result {
                    Ok(_) => !refresh,
                    Err(error) => error.choices.is_some(),
                };
                let blocked = replaces_editor && !app.can_switch_review(cx);
                // A failure or an offer leaves the reader in place. Recompute the
                // batch from its latest selection, not the one at refresh start.
                // An install makes its own request after restoring the new view.
                if let Some(id) = app.blame_deferred.take()
                    && app.active.as_ref().is_some_and(|a| a.snapshot.id == id)
                    && app.viewport.is_some()
                    && (blocked || refresh || result.is_err())
                {
                    app.fetch_blame(cx);
                }
                if blocked {
                    return;
                }
                match result {
                    Ok(offer) if refresh => {
                        app.offered = Some(offer);
                        app.status =
                            "New revision available. The snapshot on screen has not changed."
                                .into();
                        #[cfg(all(target_os = "linux", target_env = "gnu"))]
                        if app.active.is_some() {
                            app.trim_allocator_after_switch(cx);
                        }
                    }
                    Ok(mut offer) => {
                        // An edit can finish saving while a normal reopen projects the same patch.
                        if let Some(active) = &mut app.active
                            && active.snapshot.id == offer.opened.snapshot.id
                        {
                            offer.opened.view = std::mem::take(&mut active.view);
                            offer.opened.drafts = std::mem::take(&mut active.drafts);
                        }
                        app.last_request = Some(request);
                        app.install_review(offer.opened, offer.reports, installation, cx);
                        // Both lists can lose Open on install. Follow it into
                        // the diff unless the reader moved on during the load.
                        if let Some(opener) = commit_opener {
                            cx.with_window(cx.entity_id(), |window, cx| {
                                if opener.is_focused(window) {
                                    app.diff_focus.focus(window, cx);
                                }
                            });
                        }
                    }
                    Err(e) => {
                        // With a review open the body still shows it, and the status bar
                        // carries the message alone.
                        if e.choices.is_none() && app.active.is_none() {
                            app.open_failure = Some(OpenFailure {
                                request,
                                message: e.message.clone(),
                            });
                        }
                        app.status = e.message;
                        app.source_choices = e.choices;
                        app.source_choice_index = 0;
                        if app.source_choices.is_some() {
                            app.media.suspend_panel();
                            app.replace_panel(Panel::Open);
                            cx.with_window(cx.entity_id(), |window, cx| {
                                app.panel_focus.focus(window, cx)
                            });
                            app.reveal_source_choice();
                        }
                        #[cfg(all(target_os = "linux", target_env = "gnu"))]
                        if app.active.is_some() {
                            app.trim_allocator_after_switch(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        // A loading-only frame can consume the inactive window's next paint
        // slot. Let saved lines or a quick local review use that slot. Neither
        // their arrival nor the final result waits for this fallback timer.
        let local_home = self.showing_home
            && matches!(
                self.loading_request,
                Some(
                    OpenRequest::LocalGit { .. }
                        | OpenRequest::LocalChanges(_)
                        | OpenRequest::LocalIndex(_)
                        | OpenRequest::LocalWorktree(_)
                )
            );
        if awaiting_excerpt || local_home {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let _ = this.update(cx, |app, cx| {
                    if app.loading
                        && app.open_generation == generation
                        && app.saved_excerpt.is_none()
                    {
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            cx.notify();
        }
    }
    pub(crate) fn return_to_reader(&mut self, cx: &mut Context<Self>) {
        self.set_panel(Panel::None);
        self.showing_home = false;
        self.return_focus = None;
        self.focus_diff_after_install = true;
        if matches!(self.checkpoints.load, conversation::Load::NotLoaded) {
            self.load_checkpoints(cx);
        }
        cx.notify();
    }

    fn refresh_snapshot(&mut self, mut snapshot: Snapshot, cx: &mut Context<Self>) {
        let blame = std::mem::take(&mut snapshot.overview.blame);
        let snapshot = Arc::new(snapshot);
        // An empty column would clamp the scroll offset. For identical content,
        // prepare fresh sources before replacing the measured layout.
        if self.media.description.is_some()
            && self
                .active
                .as_ref()
                .is_some_and(|a| a.snapshot.overview.description == snapshot.overview.description)
            && media::projects_description(&snapshot)
        {
            let projection =
                self.media
                    .project_description(snapshot.clone(), self.services.clone(), cx);
            let generation = self.open_generation;
            cx.spawn(async move |this, cx| {
                let parts = projection.await;
                let _ = this.update(cx, |app, cx| {
                    if app.open_generation == generation {
                        app.finish_refresh(snapshot, blame, Some(parts), cx);
                    }
                });
            })
            .detach();
        } else {
            self.finish_refresh(snapshot, blame, None, cx);
        }
    }

    fn finish_refresh(
        &mut self,
        snapshot: Arc<Snapshot>,
        blame: diffz_core::review_details::BlameRead,
        parts: Option<Vec<media::Projected>>,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        self.loading_request = None;
        self.blame_deferred = None;
        cx.notify();
        let reread = self.should_reload_conversation(&snapshot);
        // A revision offered earlier can be accepted while the projection runs.
        let Some(a) = &mut self.active else { return };
        if a.snapshot.id != snapshot.id {
            return;
        }
        let description = self.media.description.as_ref();
        let artifact_media = self.media.artifact_media.as_ref();
        let replacement = description
            .zip(parts)
            .map(|(d, parts)| d.refreshed(parts, cx));
        let files = Active::evidence_files(&snapshot, &mut a.evidence_files, cx);
        // A dialog can outlive its opener. Resolve both kinds of focus before
        // the old rows disappear, without taking the keyboard from the dialog.
        let expired = |f: &FocusHandle| {
            description.is_some_and(|d| d.owns_focus(f))
                || artifact_media.is_some_and(|m| m.description.owns_focus(f))
                || a.evidence_files.values().any(|old| old == f)
        };
        if self.return_focus.as_ref().is_some_and(expired) {
            self.return_focus = Some(self.context_selector.clone());
        }
        cx.with_window(cx.entity_id(), |window, cx| {
            if window.focused(cx).as_ref().is_some_and(expired)
                || matches!(
                    self.media.viewer,
                    Some(
                        media::ViewerAt::Description(_)
                            | media::ViewerAt::Artifact(..)
                            | media::ViewerAt::Video(_)
                    )
                )
            {
                self.context_selector.focus(window, cx);
            }
        });
        a.evidence_files = files;
        // A provider index can now name a different Details button.
        // Check focus while the old list still owns its controls.
        if a.snapshot.overview.check_results().map(|o| &o.checks)
            != snapshot.overview.check_results().map(|o| &o.checks)
        {
            cx.with_window(cx.entity_id(), |window, cx| {
                a.checks_list
                    .return_focus(&self.context_selector, window, cx);
            });
        }
        cx.with_window(cx.entity_id(), |window, cx| {
            a.comments_list
                .return_focus(&self.context_selector, window, cx);
            if self.artifacts.wanted() {
                a.artifacts_list
                    .return_focus(&self.context_selector, window, cx);
            }
        });
        if self.media.refresh(&a.snapshot, &snapshot) {
            cx.with_window(cx.entity_id(), |window, cx| {
                self.diff_focus.focus(window, cx)
            });
        }
        self.media.description = replacement;
        a.replace_snapshot(snapshot, blame);
        self.refresh_markers();
        self.protect_folds();
        self.revisions = None;
        self.read_revisions(cx);
        // Discussions can reopen without a new patch or head.
        if reread {
            self.load_conversation(cx);
        } else if self.conversation.wanted() {
            self.conversation.reset();
            self.merge_annotations();
        }
        self.refresh_comparison(cx);
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        self.trim_allocator_after_switch(cx);
        // The release list is read again, so indexes into the old one no longer hold.
        if self.release_filter.is_some() {
            cx.with_window(cx.entity_id(), |window, cx| {
                if self.release_reset_focus.is_focused(window) {
                    self.context_selector.focus(window, cx);
                }
            });
        }
        self.release_filter = None;
        self.release_notes.clear();
        self.checkpoints.reset();
        let reread_artifacts = self.artifacts.wanted();
        self.artifacts.reset();
        self.filter_files(cx);
        self.load_releases(cx);
        self.mark_releases();
        self.fetch_blame(cx);
        self.load_checkpoints(cx);
        if reread_artifacts {
            self.load_artifacts(true, cx);
        }
        self.status =
            "Source unchanged; comment list and review state refreshed without moving the view."
                .into();
    }

    /// Every user-facing panel transition invalidates an outstanding source
    /// request. Successful install and the request's own choice response bypass
    /// this helper because they are the completion being applied.
    pub(crate) fn set_panel(&mut self, panel: Panel) {
        if self.panel == Panel::Scope {
            self.scope.dismiss();
        }
        if self.loading || self.source_choices.is_some() {
            self.cancel_source_selection();
        }
        self.interrupt_acceptance();
        if panel != Panel::None {
            self.media.suspend_panel();
        }
        self.replace_panel(panel);
    }

    /// Keep the shared focus handle in sync even when a handoff replaces the
    /// panel without cancelling the request that just completed.
    pub(crate) fn replace_panel(&mut self, panel: Panel) {
        // Appearance's arrow-driven choices share the card's focus stop. Tab
        // must be able to come back from Close without visiting each row.
        if self.panel == Panel::Themes || panel == Panel::Themes {
            self.panel_focus = self.panel_focus.clone().tab_stop(panel == Panel::Themes);
        }
        if self.panel == Panel::Findings {
            self.report.cancel_load();
        }
        if self.panel == Panel::Export {
            self.export_context = None;
            self.export_error = None;
        }
        self.dialog_list.scroll.set_offset(Default::default());
        self.review_revealed_lines = false;
        self.panel = panel;
    }
    pub(crate) fn reveal_source_choice(&self) {
        if let Some(choices) = &self.source_choices {
            // Body children: title, help line, optional access notice, then the
            // current page's rows. Scroll after next prepaint.
            let offset = 2 + usize::from(choices.possibly_partial());
            self.source_choice_scroll
                .scroll_to_item(offset + self.source_choice_index % 50);
        }
    }
    /// Cancel discovery/selection and invalidate its completion before leaving
    /// the picker. Closing a panel must never install a late source response.
    pub(crate) fn cancel_source_selection(&mut self) {
        self.open_cancel.cancel();
        self.saved_excerpt = None;
        // Context and blame reads of the review still on screen take this token.
        self.open_cancel = Cancellation::default();
        self.open_generation += 1;
        if self.loading {
            self.status = "Opening cancelled.".into();
        }
        self.loading = false;
        self.loading_request = None;
        self.blame_deferred = None;
        self.source_choices = None;
        self.source_choice_index = 0;
    }
    pub(crate) fn choose_source(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.loading || !self.can_queue_review(cx) {
            return;
        }
        let Some(choices) = self.source_choices.clone() else {
            return;
        };
        let Some(entry) = choices.entries().get(index) else {
            return;
        };
        let request = entry.request.clone();
        let cancel = Cancellation::default();
        let job_cancel = cancel.clone();
        let job_choices = choices.clone();
        let writes = self.wait_for_installation();
        let task = cx.background_spawn(async move {
            writes.await?;
            job_choices.preview(index, job_cancel)
        });
        self.open_pending(request, false, Some((cancel, task)), cx);
        // Keep the choices visible but disabled during capture. Back/Esc can
        // cancel without destroying the review that remains underneath.
        self.source_choices = Some(choices);
        self.source_choice_index = index;
        cx.notify();
    }
    /// Lists the Changes of the active Change's Trail in the Open panel's picker.
    /// Choosing one opens it as its own review, so drafts stay where they were written.
    pub(crate) fn open_trail_changes(&mut self, cx: &mut Context<Self>) {
        if self.scoped() || !self.can_queue_review(cx) {
            return;
        }
        let target = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.clone())
            .filter(|t| {
                t.entire
                    .as_ref()
                    .is_some_and(|e| e.project_trail_id.is_some())
            });
        let Some((target, request)) = target.and_then(|t| {
            let request = self.services.provider(&t.provider)?.reopen(&t);
            Some((t, request))
        }) else {
            self.status = "This review is not a Change in an Entire Trail.".into();
            cx.notify();
            return;
        };
        let services = self.services.clone();
        let cancel = Cancellation::default();
        let job_cancel = cancel.clone();
        // The listing reaches the picker the way a Trail link does: as an open
        // that ends in choices instead of a snapshot.
        let task = cx.background_spawn(async move {
            let choices = services.trail_changes(&target, job_cancel)?;
            Err::<Opened, _>(ServiceError {
                message: "Choose a Change in this Trail. Drafts stay with the Change they were written on.".into(),
                choices: Some(choices),
            })
        });
        let generation = self.open_generation;
        self.open_pending(request, false, Some((cancel, task)), cx);
        if self.open_generation != generation {
            self.status = "Listing the Changes in this Trail…".into();
        }
    }
    /// Shows or hides the approval history, reading it the first time it opens
    /// and again after a failed read.
    pub(crate) fn toggle_approvals(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(a) = &self.active else { return };
        let id = a.snapshot.id.clone();
        if let Some(view) = self.approvals.as_mut().filter(|v| v.snapshot == id) {
            view.open = !view.open;
            let retry = view.open && matches!(view.read, ApprovalRead::Unavailable(_));
            if !retry {
                cx.notify();
                return;
            }
        }
        let Some(target) = a.snapshot.remote.clone() else {
            return;
        };
        if let Some(stale) = self.approvals.take() {
            stale.cancel.cancel();
        }
        let cancel = Cancellation::default();
        self.approvals = Some(ApprovalsView {
            snapshot: id.clone(),
            open: true,
            read: ApprovalRead::Loading,
            cancel: cancel.clone(),
        });
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let job_cancel = cancel.clone();
            let result = cx
                .background_spawn(async move { services.approvals(&target, job_cancel) })
                .await;
            let _ = this.update(cx, |app, cx| {
                let Some(view) = app
                    .approvals
                    .as_mut()
                    .filter(|v| v.snapshot == id && !cancel.cancelled())
                else {
                    return;
                };
                view.read = match result {
                    Ok(events) => ApprovalRead::Read(events),
                    Err(e) => ApprovalRead::Unavailable(e.message),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(crate) fn can_queue_review(&mut self, cx: &mut Context<Self>) -> bool {
        self.can_handoff(self.review_saves(), cx)
    }

    fn can_switch_review(&mut self, cx: &mut Context<Self>) -> bool {
        self.can_handoff(self.save_state(), cx)
    }

    fn can_handoff(&mut self, saves: SaveState, cx: &mut Context<Self>) -> bool {
        if self.blocker_for(saves, cx).is_some() {
            self.status = "Kept the current review. Finish saving before switching reviews.".into();
            cx.notify();
            return false;
        }
        true
    }

    fn should_reload_conversation(&self, next: &Snapshot) -> bool {
        self.conversation.wanted()
            && self
                .active
                .as_ref()
                .and_then(|a| a.snapshot.remote.as_ref())
                .zip(next.remote.as_ref())
                .is_some_and(|(a, b)| conversation::same_change(a, b))
    }

    fn should_reload_artifacts(&self, next: &Snapshot) -> bool {
        self.artifacts.wanted()
            && self
                .active
                .as_ref()
                .and_then(|a| a.snapshot.remote.as_ref())
                .and_then(super::artifacts::ArtifactPrKey::from_target)
                .zip(
                    next.remote
                        .as_ref()
                        .and_then(super::artifacts::ArtifactPrKey::from_target),
                )
                .is_some_and(|(a, b)| a.same_pr(&b))
    }

    #[cfg(test)]
    pub(super) fn install(&mut self, opened: Opened, reports: Vec<Report>, cx: &mut Context<Self>) {
        self.install_review(opened, reports, Installation::Fresh, cx);
    }

    /// Shows `opened` with `reports`, the lens reports run on its patch.
    pub(crate) fn install_review(
        &mut self,
        mut opened: Opened,
        reports: Vec<Report>,
        installation: Installation,
        cx: &mut Context<Self>,
    ) {
        // Resume never inherits a live discussion read, even for the same Change.
        let reread = installation == Installation::Fresh
            && self.should_reload_conversation(&opened.snapshot);
        let reread_artifacts =
            installation == Installation::Fresh && self.should_reload_artifacts(&opened.snapshot);
        self.open_failure = None;
        let blame = std::mem::take(&mut opened.snapshot.overview.blame);
        self.clear_scope();
        let ack = opened.view.revision;
        let selected = opened
            .view
            .selected_file
            .clone()
            .filter(|f| opened.snapshot.file(f).is_some())
            .or_else(|| opened.snapshot.patch.files.first().map(|f| f.id.clone()));
        self.verdict = opened.view.review_verdict.unwrap_or(Verdict::Comment);
        self.draft_saves.clear();
        self.browser.hide_reviewed = false;
        if let Some(active) = &self.active {
            cx.with_window(cx.entity_id(), |window, cx| {
                active
                    .comments_list
                    .return_focus(&self.context_selector, window, cx);
            });
        }
        self.active = Some(Active {
            review_focus: review_focus(&opened.snapshot),
            checks_paint: diffz_core::timing::enabled().then(|| Rc::new(std::sync::Once::new())),
            installed_paint: diffz_core::timing::enabled().then(|| Rc::new(std::sync::Once::new())),
            stats: PatchStats::new(&opened.snapshot),
            progress: Active::count_progress(&opened.snapshot, &opened.view),
            threads: diffz_core::review_details::ThreadIndex::new(&opened.snapshot),
            excerpts: Default::default(),
            evidence_files: Active::evidence_files(&opened.snapshot, &mut HashMap::new(), cx),
            snapshot: Arc::new(opened.snapshot),
            expanded_checks: Default::default(),
            description_list: crate::review_panels::PanelList::new(cx),
            evidence_list: crate::review_panels::PanelList::new(cx),
            annotations_list: crate::review_panels::PanelList::new(cx),
            checks_list: crate::review_panels::PanelList::new(cx),
            artifacts_list: crate::review_panels::PanelList::new(cx),
            sessions_list: crate::review_panels::PanelList::new(cx),
            comments_list: crate::review_panels::PanelList::comments(cx),
            blame: Rc::new(blame),
            drafts: opened.drafts,
            view: opened.view,
            view_ack: ack,
        });
        // Rich items own copied prose independently of the replaced snapshot.
        self.rich_cache = None;
        self.media.close();
        self.lens_reports = reports;
        self.revisions = None;
        self.lenses = Default::default();
        self.index_lenses();
        self.lookahead = Default::default();
        self.viewport = None;
        self.selected_draft = None;
        self.discard_candidate = None;
        self.line_context = None;
        self.thread_root = None;
        self.comment_page = 0;
        self.conversation.reset();
        self.checkpoints.reset();
        self.artifacts.reset();
        self.release_filter = None;
        self.release_notes.clear();
        if let Some(stale) = self.approvals.take() {
            stale.cancel.cancel();
        }
        self.review_preview = None;
        self.offered = None;
        // The Home and panel controls disappear with the old surface.
        self.focus_diff_after_install = self.showing_home || self.panel != Panel::None;
        self.return_focus = None;
        self.reset_comment_editor();
        self.replace_panel(Panel::None);
        self.showing_home = false;
        if let Some(
            OpenRequest::LocalGit { root, .. }
            | OpenRequest::LocalChanges(root)
            | OpenRequest::LocalIndex(root)
            | OpenRequest::LocalWorktree(root),
        ) = &self.last_request
        {
            self.settings.home.record_local_repo(root.clone());
            self.save_settings(cx);
        }
        self.source_choices = None;
        self.source_choice_index = 0;
        self.search_hits.clear();
        self.drag_start = None;
        self.report = Default::default();
        self.annotator_results = vec![];
        self.merge_annotations();
        self.protect_folds();
        self.sync_recent_progress();
        self.filter_files(cx);
        if let Some(id) = selected {
            // Restoring a selection must not increment or rewrite the saved view.
            self.show_file(id.clone(), cx);
            self.browser.reveal(&id);
        }
        self.annotate(cx);
        self.read_revisions(cx);
        // Release and attribution saves must follow the install that replaces their metadata.
        self.watch_checks(cx);
        self.promote_active(installation, cx);
        // Resume keeps the saved release list, but an earlier attribution read may not have finished.
        if installation == Installation::Resume {
            if let Some(stale) = self.releases_pending.take() {
                stale.cancel();
            }
        } else {
            self.load_releases(cx);
        }
        self.fetch_blame(cx);
        if reread {
            self.load_conversation(cx);
        }
        if reread_artifacts {
            self.load_artifacts(true, cx);
        }
        self.load_checkpoints(cx);
        self.start_profile_steps(cx);
        self.status =
            "Snapshot loaded. The source holds still until another revision is accepted on purpose."
                .into();
        self.refresh_outbox(cx);
        // Parsing and staging also leave free pages behind on the first open.
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        self.trim_allocator_after_switch(cx);
    }
    // A checks-only refresh can finish after a second open of the same ID.
    // Only the installed capture may publish it. Never queue a network wait
    // ahead of an edit, another open or window shutdown.
    fn watch_checks(&self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else { return };
        let Some(slot) = active.snapshot.overview.pending_checks.clone() else {
            return;
        };
        if slot.get().is_some() {
            return; // The initial install will already serialize the result.
        }
        let installed = Arc::downgrade(&active.snapshot);
        let generation = self.open_generation;
        cx.spawn(async move |this, cx| {
            slot.wait().await;
            let _ = this.update(cx, |app, cx| {
                let Some(snapshot) = installed.upgrade() else {
                    return;
                };
                if app.open_generation != generation
                    || app.open_cancel.cancelled()
                    || !app
                        .active
                        .as_ref()
                        .is_some_and(|a| Arc::ptr_eq(&snapshot, &a.snapshot))
                {
                    return;
                }
                let id = snapshot.id.clone();
                app.queue_write(
                    move |services| services.save_checks(&id, &slot),
                    None,
                    "Could not save checks",
                    cx,
                );
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn install_failed(&self) -> bool {
        self.promotion_failed
            .load(std::sync::atomic::Ordering::Acquire)
    }
    // Check the result before staging, not only at handoff. Restaging the same
    // snapshot would replace an unpromoted review's inherited view.
    pub(crate) fn wait_for_installation(
        &self,
    ) -> impl Future<Output = Result<(), ServiceError>> + use<> {
        let writes = self.wait_for_recent_writes();
        let failed = self.promotion_failed.clone();
        async move {
            writes.await;
            if failed.load(std::sync::atomic::Ordering::Acquire) {
                return Err("Retry saving the current review before switching reviews.".into());
            }
            Ok(())
        }
    }

    pub(super) fn promote_active(&mut self, installation: Installation, cx: &mut Context<Self>) {
        let Some(active) = &self.active else { return };
        self.failed_close = false;
        self.last_promotion = installation;
        self.promotion_failed = Default::default();
        let failed = self.promotion_failed.clone();
        let snapshot = active.snapshot.clone();
        let remote = snapshot.remote.as_ref();
        // Home can reopen before the ordered write reaches SQLite, even on a first open.
        let mut recent = self.recent.clone();
        recent.retain(|r| r.id != snapshot.id);
        recent.insert(
            0,
            RecentSession {
                id: snapshot.id.clone(),
                title: snapshot.title.clone(),
                updated_at: crate::home_state::now_unix_secs(),
                draft_count: active.drafts.iter().filter(|d| !d.published).count(),
                reviewed_files: active.progress.0,
                total_files: active.progress.1,
                provider: remote.map(|r| r.provider.clone()),
                repo_slug: remote.map(|r| format!("{}/{}", r.repository.owner, r.repository.name)),
                pr_number: remote.filter(|r| r.pr > 0).map(|r| r.pr),
                head_oid: remote.map(|r| r.head.clone()),
                local_path: snapshot.local.as_ref().map(|l| l.root.clone()),
            },
        );
        self.replace_recent(recent, cx);
        self.write_recent(
            move |services| {
                let result = match installation {
                    Installation::Resume => services.record_resume(&snapshot.id),
                    Installation::Fresh => services.record_install(&snapshot),
                };
                // Publish failure before releasing readers waiting on the write queue.
                failed.store(result.is_err(), std::sync::atomic::Ordering::Release);
                result
            },
            None,
            cx,
        );
    }

    pub fn filter_files(&mut self, cx: &mut Context<Self>) {
        // A release and the agent-only tree are mutually exclusive. The release
        // filter is applied by direct assignment in older callers, so reconcile
        // the pair here before entries are narrowed.
        if self.release_filter.is_some() {
            self.lenses.agent_only = false;
        }
        let agent_only = self.lenses.agent_only;
        let session_paths = self.checkpoints.session_filter.as_deref().and_then(|id| {
            let conversation::Load::Loaded(report) = &self.checkpoints.load else {
                return None;
            };
            report
                .rows
                .iter()
                .find(|row| row.id == id)
                .filter(|_| report.is_complete())
                .map(|row| {
                    row.files
                        .iter()
                        .cloned()
                        .collect::<std::collections::HashSet<_>>()
                })
        });
        let query = self.filter_input.read(cx).value().to_lowercase();
        let old_paths = self.active.as_ref().map_or_else(Default::default, |a| {
            a.snapshot
                .patch
                .files
                .iter()
                .filter_map(|f| Some((f.id.clone(), f.moved_from()?.display())))
                .collect()
        });
        let entries = self.active.as_ref().map_or_else(Vec::new, |a| {
            let touched =
                diffz_core::review_details::releases_by_path(&a.snapshot.overview.releases);
            a.snapshot
                .patch
                .files
                .iter()
                .filter(|f| !self.browser.hide_reviewed || !a.view.preferences.reviewed(&f.id))
                .filter(|f| !agent_only || self.agent_file(&f.id))
                .map(|f| (f.id.clone(), f.display_path(), f.kind))
                .filter(|(_, path, _)| {
                    session_paths
                        .as_ref()
                        .is_none_or(|paths| paths.contains(path))
                })
                .filter(|(_, path, _)| {
                    self.release_filter
                        .is_none_or(|i| touched.get(path.as_str()).is_some_and(|t| t.contains(&i)))
                })
                .collect()
        });
        let commits = self
            .active
            .as_ref()
            .filter(|_| self.group_by_commit)
            .and_then(|a| {
                let list = a.snapshot.overview.commits.as_ref()?;
                let base = a.snapshot.local.as_ref().and_then(|r| r.base.as_deref());
                Some((list, base))
            });
        match commits {
            Some((list, base)) => {
                let mut old = self.browser.take_open_handles();
                let (noise, commit_entries): (Vec<_>, Vec<_>) = entries
                    .into_iter()
                    .partition(|(id, _, _)| self.noise_file(id));
                let mut groups: Vec<_> =
                    group_by_commit_at_base(&list.commits, &commit_entries, base)
                        .into_iter()
                        .map(|(index, files)| match index.map(|i| &list.commits[i]) {
                            Some(c) => RowGroup {
                                key: format!("\0commit {}", c.sha),
                                label: c.subject.clone(),
                                commit: index,
                                files,
                            },
                            None => RowGroup {
                                key: "\0commit none".into(),
                                label: "Not in a listed commit".into(),
                                commit: None,
                                files,
                            },
                        })
                        .collect();
                if !noise.is_empty() {
                    groups.push(RowGroup {
                        key: NOISE_GROUP_KEY.into(),
                        label: String::new(),
                        commit: None,
                        files: noise.into_iter().map(|(id, path, _)| (id, path)).collect(),
                    });
                }
                // A group key includes the full SHA. Neither the list index
                // nor the displayed prefix identifies a commit across rebuilds.
                let open = groups
                    .iter()
                    .filter_map(|group| {
                        list.open_request(group.commit?)?;
                        let handle = old.remove(&group.key).unwrap_or_else(|| cx.focus_handle());
                        Some((group.key.clone(), handle))
                    })
                    .collect();
                self.browser
                    .rebuild_grouped(groups, old_paths, &query, open);
            }
            None => {
                let (noise, ordinary): (Vec<_>, Vec<_>) = entries
                    .into_iter()
                    .map(|(id, path, _)| (id, path))
                    .partition(|(id, _)| self.noise_file(id));
                if noise.is_empty() {
                    self.browser.rebuild(ordinary, old_paths, &query);
                } else {
                    self.browser
                        .rebuild_with_noise(ordinary, noise, old_paths, &query);
                }
            }
        }
    }
    /// Narrow the file tree to one checkpoint's files, toggling the same row off.
    pub fn filter_checkpoint(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let next = match id {
            Some(id) if self.checkpoints.session_filter.as_deref() == Some(id.as_str()) => None,
            other => other,
        };
        self.checkpoints.session_filter = next;
        self.filter_files(cx);
        let selected = self.viewport.as_ref().map(|v| v.borrow().file.clone());
        if let Some(first) = self.browser.visible_files.first().cloned()
            && selected.is_none_or(|s| !self.browser.visible_files.contains(&s))
        {
            self.select_file(first, cx);
        }
        // The pinned tree already identifies the filter and has a Clear action.
        // A second status row would move the reader each time the filter changes.
        self.status = if self.files_visible {
            String::new()
        } else {
            match &self.checkpoints.session_filter {
                Some(id) => format!("Showing files touched by checkpoint {id}."),
                None => "Checkpoint filter cleared.".into(),
            }
        };
        cx.notify();
    }
    /// The complete checkpoint report for the active review, once read.
    pub(crate) fn checkpoints_complete(
        &self,
    ) -> Option<&diffz_core::review_details::CheckpointReport> {
        match &self.checkpoints.load {
            conversation::Load::Loaded(report) if report.is_complete() => Some(report),
            _ => None,
        }
    }
    /// Whether a diff file was touched by any listed checkpoint.
    pub(crate) fn checkpoint_touches(&self, path: &str) -> bool {
        self.checkpoints_complete().is_some_and(|report| {
            report
                .rows
                .iter()
                .any(|row| row.files.iter().any(|file| file == path))
        })
    }
    /// Read checkpoint metadata for the active Entire Change in the background.
    /// It is kept in memory only and never delays or rolls back the install.
    pub(crate) fn load_checkpoints(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(active) = &self.active else { return };
        let Some(target) = active
            .snapshot
            .remote
            .clone()
            .filter(|t| t.provider == ProviderId::ENTIRE)
        else {
            return;
        };
        let ticket = self.checkpoints.begin(&active.snapshot.id, &target.head);
        let cancel = ticket.cancel.clone();
        let services = self.services.clone();
        self.merge_annotations();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    services
                        .checkpoints(&target, cancel)
                        .map_err(|e| format!("Could not read checkpoints: {}", e.message))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let shown = app.shown_source();
                let shown = shown.as_ref().map(|(id, head)| (id, head.as_str()));
                if app.checkpoints.finish(&ticket, shown, result) {
                    app.merge_annotations();
                    app.filter_files(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    /// Whether the open review lists commits to group the files by.
    pub(crate) fn has_commits(&self) -> bool {
        self.active
            .as_ref()
            .and_then(|a| a.snapshot.overview.commits.as_ref())
            .is_some_and(|list| !list.commits.is_empty())
    }
    /// Lists the tree's files under the commits that touched them, or by folder again.
    pub fn toggle_commit_groups(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        self.group_by_commit = !self.group_by_commit;
        self.filter_files(cx);
        self.status = if self.group_by_commit {
            "Files are listed under the commits that touched them.".into()
        } else {
            "Files are listed by folder.".into()
        };
        cx.notify();
    }
    /// Opens commit `index` of a local compare alone, against its first parent.
    pub fn open_commit(
        &mut self,
        index: usize,
        opener: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) {
        if self.scoped() {
            return;
        }
        let Some(request) = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.overview.commits.as_ref()?.open_request(index))
        else {
            return;
        };
        self.start_open(request, false, None, opener, cx);
    }
    /// Change only the release filter. The query and reviewed filter still apply.
    pub fn filter_release(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        self.release_filter = index;
        self.filter_files(cx);
        self.mark_releases();
        self.fetch_blame(cx);
        let selected = self.viewport.as_ref().map(|v| v.borrow().file.clone());
        if let Some(first) = self.browser.visible_files.first().cloned()
            && selected.is_none_or(|s| !self.browser.visible_files.contains(&s))
        {
            self.select_file(first, cx);
        }
        let Some(a) = &self.active else { return };
        self.status = match index.and_then(|i| a.snapshot.overview.releases.get(i)) {
            Some(r) => format!(
                "Showing the {} {} touched.",
                diffz_core::plural::count(
                    self.browser.visible_files.len(),
                    "changed file",
                    "changed files"
                ),
                r.name("the head")
            ),
            None => "Release filter cleared.".into(),
        };
        cx.notify();
    }
    /// Opens release `index` on its own, as a compare from the release before it.
    pub fn open_release_step(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(a) = &self.active else { return };
        let Some(t) = &a.snapshot.remote else { return };
        let Some(refs) = &t.compare else {
            return;
        };
        let Some(compare) =
            release_step_refs(&t.provider, refs, &a.snapshot.overview.releases, index)
        else {
            return;
        };
        let step = RemoteTarget {
            compare: Some(compare),
            ..t.clone()
        };
        let Some(provider) = self.services.provider(&t.provider) else {
            return;
        };
        self.open(provider.reopen(&step), false, cx);
    }
    pub fn remember_anchor(&mut self) {
        if self.scoped() {
            return;
        }
        if let (Some(a), Some(v)) = (&mut self.active, &self.viewport) {
            let v = v.borrow();
            if let Some(anchor) = &v.anchor {
                a.view.anchors.insert(v.file.0.clone(), anchor.clone());
            }
        }
    }
    pub fn select_file(&mut self, id: FileId, cx: &mut Context<Self>) {
        if self.scoped() {
            self.select_scoped(id, cx);
            return;
        }
        self.browser.reveal(&id);
        self.show_file(id, cx);
        self.fetch_blame(cx);
        self.schedule_view_save(cx);
    }
    fn show_file(&mut self, id: FileId, cx: &mut Context<Self>) {
        self.gesture.reset_boundary();
        self.cancel_scroll_gesture();
        self.remember_anchor();
        let Some(a) = &mut self.active else { return };
        let Some(stats) = a.stats.files.get(&id) else {
            return;
        };
        let file = &a.snapshot.patch.files[stats.index];
        self.media.select(&id);
        // Keep same-file list state, but do not retain copied prose after
        // leaving that file (including a switch to a non-rich view).
        if self
            .rich_cache
            .as_ref()
            .is_some_and(|cache| cache.snapshot != a.snapshot.id || cache.file != id)
        {
            self.rich_cache = None;
        }
        let wrap = self
            .settings
            .wrap
            .unwrap_or_else(|| presentation::default_wrap(&file.display_path()));
        let anchor = a.view.anchors.get(&id.0).cloned();
        a.view.selected_file = Some(id.clone());
        let viewport = Viewport::from_rows(
            a.snapshot.clone(),
            id.clone(),
            stats.source_rows(self.settings.split),
            wrap,
            self.settings.font_size,
            self.font_family.clone(),
            anchor,
        );
        self.viewport = Some(Rc::new(RefCell::new(viewport)));
        self.apply_folds();
        self.drag_start = None;
        self.refresh_markers();
        self.mark_releases();
        self.highlight(id, cx);
        cx.notify();
    }
    fn annotate(&mut self, cx: &mut Context<Self>) {
        self.annotate_cancel.cancel();
        self.annotate_cancel = Cancellation::default();
        let cancel = self.annotate_cancel.clone();
        let Some(a) = &self.active else { return };
        let snapshot = a.snapshot.clone();
        let registry = self.registry.clone();
        cx.spawn(async move |this, cx| {
            let id = snapshot.id.clone();
            let job_cancel = cancel.clone();
            let (found, problems) = cx
                .background_spawn(async move { registry.annotate(&snapshot, &job_cancel) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if cancel.cancelled() || app.active.as_ref().is_none_or(|a| a.snapshot.id != id) {
                    return;
                }
                app.annotator_results = found;
                app.merge_annotations();
                if !problems.is_empty() {
                    app.status = format!("Annotations: {}", problems.join("; "));
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// Reads the files the lenses claim from the review just installed. Only that review takes the
    /// result; installing another cancels the read between files.
    pub(crate) fn read_revisions(&mut self, cx: &mut Context<Self>) {
        self.revisions_cancel.cancel();
        self.revisions_cancel = Cancellation::default();
        let cached = self.revisions.clone();
        let Some(a) = &self.active else { return };
        self.lenses.comparisons.clear();
        let mut requests = self.registry.file_requests(&a.snapshot);
        requests.retain(|r| !self.settings.lenses_off.contains(&r.lens));
        self.lenses.pending = requests.iter().map(|r| r.lens.clone()).collect();
        if requests.is_empty() {
            return;
        }
        let cancel = self.revisions_cancel.clone();
        let snapshot = a.snapshot.clone();
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let id = snapshot.id.clone();
            let job_cancel = cancel.clone();
            let loaded = cx
                .background_spawn(async move {
                    let mut files = cached.as_deref().cloned().unwrap_or_default();
                    let missing = files.missing(&snapshot, &requests);
                    let fresh = if missing.is_empty() {
                        Some(Default::default())
                    } else {
                        services.load_revisions(&snapshot, &missing, &job_cancel)
                    };
                    files.combine(fresh.unwrap_or_default(), &requests);
                    let loaded = Some(files);
                    let reports = loaded
                        .as_ref()
                        .map(|files| {
                            diffz_core::lens::model::analyze(
                                &snapshot,
                                &requests,
                                files,
                                &job_cancel,
                            )
                        })
                        .unwrap_or_default();
                    (loaded, reports)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if cancel.cancelled() || app.active.as_ref().is_none_or(|a| a.snapshot.id != id) {
                    return;
                }
                app.revisions = loaded.0.map(Arc::new);
                app.lenses.comparisons = loaded.1;
                app.lenses.pending.clear();
                cx.notify();
            });
        })
        .detach();
    }
    /// Reads a compare's releases after it shows. Only the snapshot the read began for takes
    /// the result; replacing that snapshot, even with a refresh of the same one, cancels it.
    fn load_releases(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        if let Some(stale) = self.releases_pending.take() {
            stale.cancel();
        }
        let Some(a) = &self.active else { return };
        let is_compare = a
            .snapshot
            .remote
            .as_ref()
            .is_some_and(|t| t.compare.is_some());
        // A resumed compare keeps the releases it saved.
        if !is_compare || !a.snapshot.overview.releases.is_empty() {
            return;
        }
        let cancel = Cancellation::default();
        self.releases_pending = Some(cancel.clone());
        let snapshot = a.snapshot.clone();
        let services = self.services.clone();
        let writes = self.wait_for_recent_writes();
        cx.spawn(async move |this, cx| {
            writes.await;
            if cancel.cancelled() {
                return;
            }
            let id = snapshot.id.clone();
            let job_cancel = cancel.clone();
            let result = cx
                .background_spawn(async move { services.releases(&snapshot, job_cancel) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if cancel.cancelled() || app.active.as_ref().is_none_or(|a| a.snapshot.id != id) {
                    return;
                }
                app.releases_pending = None;
                match result {
                    Ok(mut snapshot) => {
                        let blame = std::mem::take(&mut snapshot.overview.blame);
                        let snapshot = Arc::new(snapshot);
                        if let Some(a) = &mut app.active {
                            a.replace_snapshot(snapshot, blame);
                            app.refresh_markers();
                        }
                        // Attribution needs the releases, so it starts once they are here.
                        app.mark_releases();
                        app.fetch_blame(cx);
                    }
                    Err(e) => app.status = e.message,
                }
                cx.notify();
            });
        })
        .detach();
    }
    /// Reads release attribution for the shown file and the few after it in the tree. One read
    /// runs at a time, and its result is shown and saved only if no reload came in between.
    fn fetch_blame(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        /// The shown file and this many after it are read together.
        const AHEAD: usize = 3;
        let Some(a) = &self.active else { return };
        // During an open the new token already belongs to the incoming review,
        // but the viewport still belongs to the outgoing one.
        if self.loading {
            self.blame_deferred = Some(a.snapshot.id.clone());
            return;
        }
        if self.open_cancel.cancelled() {
            return;
        }
        if self.blame_demand.is_some() {
            self.blame_demand = Some(self.open_cancel.clone());
            return;
        }
        let shown = self.viewport.as_ref().map(|v| v.borrow().file.clone());
        let files = &self.browser.visible_files;
        // Resume can restore a file outside the inherited filter. Count it first
        // in the same batch and prefetch only from the filtered tree.
        let start = shown
            .as_ref()
            .and_then(|id| files.iter().position(|f| f == id))
            .map_or(0, |i| i + 1);
        let paths: Vec<String> = shown
            .iter()
            .chain(&files[start..])
            .take(AHEAD + 1)
            .filter_map(|id| a.stats.files.get(id))
            .filter(|stats| stats.added > 0)
            .map(|stats| a.snapshot.patch.files[stats.index].display_path())
            .filter(|path| {
                !a.blame.contains_key(path)
                    && diffz_core::review_details::needs_blame(&a.snapshot.overview, path)
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        self.blame_demand = Some(self.open_cancel.clone());
        let from = a.snapshot.clone();
        let services = self.services.clone();
        let cancel = self.open_cancel.clone();
        let writes = self.wait_for_recent_writes();
        cx.spawn(async move |this, cx| {
            writes.await;
            let read = from.clone();
            let cancelled = cancel.clone();
            let result = cx
                .background_spawn(async move { services.blame(read, paths, cancel) })
                .await;
            let _ = this.update(cx, |app, cx| {
                // A cancelled batch may hand off to an installed replacement, but
                // its completion alone must never restart the outgoing review.
                if app.blame_demand.take().is_none_or(|d| d.cancelled()) {
                    return;
                }
                match result {
                    _ if cancelled.cancelled() => {}
                    Ok(found)
                        if app.active.as_ref().is_some_and(|a| {
                            diffz_core::review_details::blame_applies(&a.snapshot, &from)
                        }) =>
                    {
                        if let Some(a) = &mut app.active {
                            Rc::make_mut(&mut a.blame).extend(found.clone());
                        }
                        app.mark_releases();
                        let services = app.services.clone();
                        let id = from.id.clone();
                        let releases_key =
                            diffz_core::review_details::releases_key(&from.overview.releases);
                        cx.spawn(async move |this, cx| {
                            let saved = cx
                                .background_spawn(async move {
                                    services.save_blame(&id, &releases_key, &found)
                                })
                                .await;
                            if let Err(e) = saved {
                                let _ = this.update(cx, |app, cx| {
                                    app.status = e.message;
                                    cx.notify();
                                });
                            }
                        })
                        .detach();
                    }
                    Ok(_) => {}
                    Err(e) => {
                        app.status = e.message;
                        cx.notify();
                        return;
                    }
                }
                app.fetch_blame(cx);
                cx.notify();
            });
        })
        .detach();
    }
    /// Share the sorted blame ranges. Only a hovered line or the inspector
    /// needs a formatted commit label.
    fn mark_releases(&mut self) {
        use diffz_core::review_details::*;
        let (Some(a), Some(v)) = (&self.active, &self.viewport) else {
            return;
        };
        let mut v = v.borrow_mut();
        v.releases = None;
        let s = &a.snapshot;
        let releases = &s.overview.releases;
        if releases.len() < 2 {
            return;
        }
        let Some(stats) = a.stats.files.get(&v.file) else {
            return;
        };
        let path = s.patch.files[stats.index].display_path();
        let focus = self.release_filter;
        let removed = if stats.removed > 0 {
            let head = s
                .remote
                .as_ref()
                .and_then(|t| t.compare.as_ref())
                .map_or("head", |c| c.head.as_str());
            let touched = releases_by_path(releases)
                .remove(path.as_str())
                .unwrap_or_default();
            let names: Vec<_> = touched.iter().map(|&i| releases[i].name(head)).collect();
            Some(crate::viewport::ReleaseMark {
                release: (touched.len() == 1).then(|| touched[0]),
                label: removed_in(&names),
                dim: focus.is_some_and(|f| !touched.contains(&f)),
            })
        } else {
            None
        };
        v.releases = Some(crate::viewport::ReleaseMarks {
            path,
            focus,
            removed,
            blame: Rc::downgrade(&a.blame),
        });
    }
    /// Builds the one list the gutter, the file badges and the Annotations tab read: the
    /// annotators' results, the flags of each lens that is not switched off, then the Entire
    /// findings placed on this diff that the Comments tab shows. Call it again whenever an input,
    /// the switched-off setting or the findings filters change.
    pub(crate) fn merge_annotations(&mut self) {
        let off = &self.settings.lenses_off;
        let flags = self
            .lens_reports
            .iter()
            .filter(|r| !off.contains(r.spec.id))
            .flat_map(|r| r.flags().cloned());
        let checkpoint_notes = self
            .active
            .as_ref()
            .map(|a| self.checkpoints.annotations(&a.snapshot))
            .unwrap_or_default();
        let annotations: Vec<_> = self
            .annotator_results
            .iter()
            .cloned()
            .chain(flags)
            .chain(self.conversation.annotations())
            .chain(checkpoint_notes)
            // The Annotations tab renders this suffix in its own report list.
            .chain(self.report.markers.iter().cloned())
            .collect();
        if *self.annotations != annotations {
            self.annotations = Arc::new(annotations);
            self.protect_folds();
            self.refresh_markers();
        }
    }
    pub(crate) fn refresh_markers(&mut self) {
        self.clear_marker_hint();
        if let (Some(a), Some(v)) = (&self.active, &self.viewport) {
            let mut v = v.borrow_mut();
            // Thread groups index the comment vector of this exact load.
            v.snapshot = a.snapshot.clone();
            v.update_markers(&a.threads, &a.drafts, &self.annotations);
        }
        // A late result may reuse a choice's index for another report.
        self.marker_panel = None;
    }
}
/// Match the provider mode used to load the step's file list.
fn release_step_refs(
    provider: &ProviderId,
    refs: &CompareRefs,
    releases: &[Release],
    index: usize,
) -> Option<CompareRefs> {
    let release = releases.get(index)?;
    Some(CompareRefs {
        base: index
            .checked_sub(1)
            .and_then(|i| releases[i].tag.clone())
            .unwrap_or_else(|| refs.base.clone()),
        head: release.name(&refs.head).to_owned(),
        // GitHub computes every release step from its merge base, even when the parent is
        // direct. A first-parent release may precede a merge of the parent compare base.
        direct: *provider == ProviderId::GITLAB && refs.direct,
    })
}
/// Whether the composer holds text that `saved`, the body of the draft it edits, does not.
fn composing(text: &str, saved: Option<&str>) -> bool {
    !text.trim().is_empty() && saved != Some(text)
}
fn handoff_blocker(saving: bool, composing: bool, previewing: bool) -> Option<&'static str> {
    if composing {
        Some("a comment is being written in diffz; save or discard it first")
    } else if previewing {
        Some("a review is waiting to be published in diffz; publish it or close the preview first")
    } else if saving {
        Some("diffz is still saving or publishing; try again in a moment")
    } else {
        None
    }
}

/// The tab the Open panel shows: the one a detected source belongs to, otherwise the one chosen.
fn mode_after_detection(chosen: &SourceMode, found: Option<&OpenRequest>) -> SourceMode {
    match found {
        Some(OpenRequest::Remote { provider, .. }) => SourceMode::Remote(provider.clone()),
        Some(OpenRequest::LocalChanges(_)) => SourceMode::Changes,
        Some(OpenRequest::LocalWorktree(_)) => match chosen {
            SourceMode::Compare
            | SourceMode::Changes
            | SourceMode::Staged
            | SourceMode::Worktree => chosen.clone(),
            _ => SourceMode::Worktree,
        },
        Some(_) => SourceMode::Patch,
        None => chosen.clone(),
    }
}
#[cfg(test)]
mod tests {
    use super::{SourceMode, composing, handoff_blocker, mode_after_detection, release_step_refs};
    use diffz_core::{
        domain::{CompareRefs, ProviderId},
        provider::OpenRequest,
        review_details::Release,
    };

    fn releases() -> Vec<Release> {
        [Some("v1"), Some("v2"), None]
            .into_iter()
            .enumerate()
            .map(|(i, tag)| Release {
                tag: tag.map(str::to_owned),
                commit: format!("{i:040x}"),
                date: None,
                commits: 1,
                files: vec![],
                notes: None,
                url: None,
                shas: vec![],
            })
            .collect()
    }

    #[test]
    fn release_step_preserves_direct_mode_for_the_first_later_and_untagged_steps() {
        let refs = CompareRefs {
            base: "target".into(),
            head: "feature".into(),
            direct: true,
        };
        for (index, base, head) in [(0, "target", "v1"), (1, "v1", "v2"), (2, "v2", "feature")] {
            assert_eq!(
                release_step_refs(&ProviderId::GITLAB, &refs, &releases(), index),
                Some(CompareRefs {
                    base: base.into(),
                    head: head.into(),
                    direct: true,
                })
            );
        }
    }

    #[test]
    fn release_step_preserves_merge_base_mode() {
        let refs = CompareRefs {
            base: "target".into(),
            head: "feature".into(),
            direct: false,
        };
        for (index, base, head) in [(0, "target", "v1"), (1, "v1", "v2"), (2, "v2", "feature")] {
            assert_eq!(
                release_step_refs(&ProviderId::GITLAB, &refs, &releases(), index),
                Some(CompareRefs {
                    base: base.into(),
                    head: head.into(),
                    direct: false,
                })
            );
        }
    }

    #[test]
    fn github_direct_parent_uses_merge_base_for_every_release_step() {
        let refs = CompareRefs {
            base: "target".into(),
            head: "feature".into(),
            direct: true,
        };
        for (index, base, head) in [(0, "target", "v1"), (1, "v1", "v2"), (2, "v2", "feature")] {
            assert_eq!(
                release_step_refs(&ProviderId::GITHUB, &refs, &releases(), index),
                Some(CompareRefs {
                    base: base.into(),
                    head: head.into(),
                    direct: false,
                })
            );
        }
    }

    #[cfg(unix)]
    fn compare_reader(dir: &std::path::Path) -> diffz_adapters::github::GithubReader {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };

        let program = dir.join("fake-gh");
        // Write in a child process so parallel tests cannot inherit a write fd for this script.
        let mut writer = Command::new("/bin/sh")
            .args(["-c", r#"cat > "$1" && chmod 700 "$1""#, "sh"])
            .arg(&program)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writer
            .stdin
            .take()
            .unwrap()
            .write_all(include_str!("testdata/release_step_github.py").as_bytes())
            .unwrap();
        assert!(writer.wait().unwrap().success());
        diffz_adapters::github::GithubReader::new(program)
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn resuming_a_local_review_cancels_the_previous_release_read(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::app::{
            Installation,
            rich_ownership_test::{offline_workbench, opened},
        };
        use diffz_adapters::github::GithubTarget;
        use gpui_kit::AppContext;

        let dir = tempfile::tempdir().unwrap();
        let GithubTarget::Compare(target) =
            GithubTarget::parse("https://github.com/example/project/compare/base..head").unwrap()
        else {
            panic!("expected compare");
        };
        let mut prior = opened("feature.txt", "feature");
        prior.snapshot = compare_reader(dir.path())
            .compare(&target, Default::default())
            .unwrap();
        let (window, workbench) = offline_workbench(cx);
        cx.update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                app.install(prior, vec![], cx);
                let stale = app.releases_pending.clone().unwrap();
                app.install_review(opened("local.rs", "new"), vec![], Installation::Resume, cx);
                assert!(stale.cancelled());
                assert!(app.releases_pending.is_none() && app.blame_demand.is_none());
            });
        })
        .unwrap();
        cx.run_until_parked();
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn cold_resume_reads_only_missing_release_attribution(cx: &mut gpui_kit::TestAppContext) {
        check_resumed_attribution(cx, "");
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn resume_reads_only_missing_release_attribution_outside_the_inherited_filter(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        check_resumed_attribution(cx, "g");
    }

    #[cfg(unix)]
    fn saved_compare(
        dir: &std::path::Path,
    ) -> (
        std::sync::Arc<diffz_adapters::service::Services>,
        diffz_core::provider::Opened,
    ) {
        use diffz_adapters::{github::GithubProvider, service::Services};
        use diffz_core::provider::WorkbenchServices;
        use std::sync::Arc;

        let mut services = Services::new(&dir.join("state"), false).unwrap();
        let reader = Arc::new(compare_reader(dir));
        services.register(Arc::new(GithubProvider::new(Some(reader))), false);
        let request = OpenRequest::Remote {
            provider: ProviderId::GITHUB,
            address: "https://github.com/example/project/compare/base..head".into(),
        };
        let opened = services.open(request, Default::default()).unwrap();
        (Arc::new(services), opened)
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn selection_during_a_failed_refresh_gets_attribution(cx: &mut gpui_kit::TestAppContext) {
        check_refresh_selection(cx, false, Demand::During);
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn selection_during_a_revision_offer_gets_attribution(cx: &mut gpui_kit::TestAppContext) {
        check_refresh_selection(cx, true, Demand::During);
    }

    #[cfg(unix)]
    #[derive(Clone, Copy, PartialEq)]
    enum Demand {
        Cold,
        Selected,
        Queued,
        During,
        Deselected,
        Cancelled,
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn failed_refresh_preserves_pending_attribution(cx: &mut gpui_kit::TestAppContext) {
        for demand in [Demand::Cold, Demand::Selected, Demand::Queued] {
            check_refresh_selection(cx, false, demand);
        }
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn revision_offer_preserves_pending_attribution(cx: &mut gpui_kit::TestAppContext) {
        for demand in [Demand::Cold, Demand::Selected, Demand::Queued] {
            check_refresh_selection(cx, true, demand);
        }
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn refresh_does_not_revive_dropped_attribution(cx: &mut gpui_kit::TestAppContext) {
        for demand in [Demand::Deselected, Demand::Cancelled] {
            check_refresh_selection(cx, false, demand);
        }
    }

    #[cfg(unix)]
    fn check_refresh_selection(cx: &mut gpui_kit::TestAppContext, offer: bool, demand: Demand) {
        use crate::app::{
            Installation,
            rich_ownership_test::{offline_workbench, opened},
        };
        use diffz_core::provider::{ServiceError, WorkbenchServices};
        use gpui_kit::AppContext;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let (services, mut first) = saved_compare(dir.path());
        first.snapshot = services
            .releases(&first.snapshot, Default::default())
            .unwrap();
        let id = first.snapshot.id.clone();
        let file = first.snapshot.patch.files[0].id.clone();
        let next = opened("next.txt", "replacement");
        let offered = next.snapshot.id.clone();
        let calls = dir.path().join("calls");
        fs::write(&calls, "").unwrap();
        let (window, workbench) = offline_workbench(cx);
        let (send, receive) = smol::channel::bounded(1);
        cx.update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                app.services = services.clone();
                if matches!(demand, Demand::Selected | Demand::During) {
                    first
                        .snapshot
                        .overview
                        .blame
                        .insert("feature.txt".into(), Some(vec![]));
                }
                app.install_review(first, vec![], Installation::Resume, cx);
                if matches!(demand, Demand::Selected | Demand::During) {
                    assert!(app.blame_demand.is_none());
                    std::rc::Rc::make_mut(&mut app.active.as_mut().unwrap().blame).clear();
                }
                if demand == Demand::Selected {
                    // Isolate the selection read from the view save, which blocks refresh.
                    app.show_file(file.clone(), cx);
                    app.fetch_blame(cx);
                }
            });
        })
        .unwrap();
        // Hold a completed provider answer until refresh has invalidated its token.
        let started = matches!(demand, Demand::Cold | Demand::Selected | Demand::Deselected);
        if started {
            while fs::read_to_string(&calls).unwrap().is_empty() {
                assert!(cx.dispatcher.tick(false));
            }
        }
        cx.update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                assert_eq!(app.blame_demand.is_some(), demand != Demand::During);
                let task = cx.background_spawn(async move { receive.recv().await.unwrap() });
                app.open_pending(
                    OpenRequest::Remote {
                        provider: ProviderId::GITHUB,
                        address: "https://github.com/example/project/compare/base..head".into(),
                    },
                    true,
                    Some((Default::default(), task)),
                    cx,
                );
                assert!(app.loading);
                match demand {
                    Demand::During => app.select_file(file.clone(), cx),
                    Demand::Deselected => app.viewport = None,
                    Demand::Cancelled => app.cancel_source_selection(),
                    _ => {}
                }
            });
        })
        .unwrap();
        cx.run_until_parked();
        let prior = if started { "graphql\n" } else { "" };
        assert_eq!(fs::read_to_string(&calls).unwrap(), prior);
        let saved = |id| services.preview(OpenRequest::Resume(id), Default::default());
        assert!(
            saved(id.clone())
                .unwrap()
                .snapshot
                .overview
                .blame
                .is_empty()
        );
        if demand != Demand::Cancelled {
            send.try_send(if offer {
                Ok(next)
            } else {
                Err(ServiceError::from("Refresh failed."))
            })
            .unwrap();
            cx.run_until_parked();
        }
        let dropped = matches!(demand, Demand::Deselected | Demand::Cancelled);
        cx.update_window(window, |_, _, cx| {
            let app = workbench.read(cx);
            assert!(!app.loading && app.blame_deferred.is_none() && app.blame_demand.is_none());
            assert_eq!(app.active.as_ref().unwrap().snapshot.id, id);
            assert_eq!(app.offered.is_some(), offer);
            if dropped {
                assert_eq!(fs::read_to_string(&calls).unwrap(), prior);
                return;
            }
            let view = app.viewport.as_ref().unwrap().borrow();
            assert_eq!(view.file, file);
            assert_eq!(
                fs::read_to_string(&calls).unwrap(),
                format!("{prior}graphql\n")
            );
            assert!(
                view.release_mark(diffz_core::domain::Side::Right, 1)
                    .is_some()
            );
        })
        .unwrap();
        assert_eq!(
            saved(id)
                .unwrap()
                .snapshot
                .overview
                .blame
                .contains_key("feature.txt"),
            !dropped
        );
        assert!(saved(offered).is_err());
    }

    #[cfg(unix)]
    #[derive(Clone, Copy)]
    enum Switch {
        Local,
        Compare,
        AlreadyInstalled,
        Cancelled,
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn delayed_resume_discards_outgoing_attribution(cx: &mut gpui_kit::TestAppContext) {
        check_switch(cx, Switch::Local);
        check_switch(cx, Switch::Compare);
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn resume_keeps_attribution_demand_while_the_previous_read_finishes(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        check_switch(cx, Switch::AlreadyInstalled);
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn cancelled_resume_requires_fresh_attribution_demand(cx: &mut gpui_kit::TestAppContext) {
        check_switch(cx, Switch::Cancelled);
    }

    #[cfg(unix)]
    fn check_switch(cx: &mut gpui_kit::TestAppContext, switch: Switch) {
        use crate::app::{
            Installation,
            rich_ownership_test::{offline_workbench, opened},
        };
        use diffz_core::{domain::Snapshot, provider::WorkbenchServices};
        use gpui_kit::AppContext;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let (services, mut first) = saved_compare(dir.path());
        first.snapshot = services
            .releases(&first.snapshot, Default::default())
            .unwrap();
        let original = OpenRequest::Resume(first.snapshot.id.clone());
        let file = first.snapshot.patch.files[0].id.clone();
        let mut next = opened("local.rs", "new");
        if !matches!(switch, Switch::Local) {
            next.snapshot = Snapshot::with_origin(
                "Other comparison".into(),
                first.snapshot.patch.clone(),
                first.snapshot.remote.clone(),
                vec![],
                "other-compare".into(),
            );
            next.snapshot.overview = first.snapshot.overview.clone();
        }
        services.record_install(&next.snapshot).unwrap();
        let replacement = OpenRequest::Resume(next.snapshot.id.clone());
        let calls = dir.path().join("calls");
        fs::write(&calls, "").unwrap();
        let (window, workbench) = offline_workbench(cx);
        cx.update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                app.services = services.clone();
                app.install_review(first, vec![], Installation::Resume, cx);
                // A second request for the outgoing file must not survive the switch.
                app.fetch_blame(cx);
            });
        })
        .unwrap();
        // Stop between the provider returning and the foreground applying its answer.
        // In the cancelled case, interrupt even earlier, before the provider starts.
        if !matches!(switch, Switch::Cancelled) {
            while fs::read_to_string(&calls).unwrap().is_empty() {
                assert!(cx.dispatcher.tick(false));
            }
        }
        let (send, receive) = smol::channel::bounded(1);
        cx.update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                assert!(app.blame_demand.is_some());
                if matches!(switch, Switch::AlreadyInstalled) {
                    app.cancel_source_selection();
                    app.install_review(next.clone(), vec![], Installation::Resume, cx);
                } else {
                    let task =
                        cx.background_spawn(async move { Ok(receive.recv().await.unwrap()) });
                    app.open_pending(
                        replacement.clone(),
                        false,
                        Some((Default::default(), task)),
                        cx,
                    );
                    assert!(app.is_opening(&replacement));
                    // Demand from the still-visible reader belongs to neither a
                    // replacement nor a later, unrelated open after cancellation.
                    app.fetch_blame(cx);
                    if matches!(switch, Switch::Cancelled) {
                        app.cancel_source_selection();
                    }
                }
            });
        })
        .unwrap();
        cx.run_until_parked();
        let saved = |request| {
            services
                .preview(request, Default::default())
                .unwrap()
                .snapshot
                .overview
                .blame
        };
        assert!(saved(original.clone()).is_empty());
        let cancelled = matches!(switch, Switch::Cancelled);
        if !matches!(switch, Switch::AlreadyInstalled) {
            cx.update_window(window, |_, _, cx| {
                workbench.update(cx, |app, cx| {
                    assert!(app.active.as_ref().unwrap().blame.is_empty());
                    assert!(
                        app.viewport
                            .as_ref()
                            .unwrap()
                            .borrow()
                            .release_mark(diffz_core::domain::Side::Right, 1)
                            .is_none()
                    );
                    assert_eq!(app.loading, !cancelled);
                    if cancelled {
                        assert_eq!(fs::read_to_string(&calls).unwrap(), "");
                        app.select_file(file, cx);
                    } else {
                        assert_eq!(fs::read_to_string(&calls).unwrap(), "graphql\n");
                        send.try_send(next).unwrap();
                    }
                });
            })
            .unwrap();
            cx.run_until_parked();
        }
        let compare = matches!(switch, Switch::Compare | Switch::AlreadyInstalled);
        assert_eq!(
            fs::read_to_string(&calls).unwrap(),
            if compare {
                "graphql\ngraphql\n"
            } else {
                "graphql\n"
            }
        );
        assert_eq!(saved(original.clone()).len(), usize::from(cancelled));
        assert_eq!(saved(replacement.clone()).len(), usize::from(compare));
        cx.update_window(window, |_, _, cx| {
            let app = workbench.read(cx);
            assert!(!app.loading && app.blame_deferred.is_none() && app.blame_demand.is_none());
            let current = OpenRequest::Resume(app.active.as_ref().unwrap().snapshot.id.clone());
            assert_eq!(current, if cancelled { original } else { replacement });
            assert_eq!(
                app.viewport
                    .as_ref()
                    .unwrap()
                    .borrow()
                    .release_mark(diffz_core::domain::Side::Right, 1)
                    .is_none(),
                matches!(switch, Switch::Local)
            );
        })
        .unwrap();
    }

    #[cfg(unix)]
    fn check_resumed_attribution(cx: &mut gpui_kit::TestAppContext, filter: &str) {
        use crate::app::rich_ownership_test::{offline_workbench, opened};
        use diffz_core::{
            domain::{Draft, DraftId, Side},
            provider::{SavedView, WorkbenchServices},
        };
        use gpui_kit::AppContext;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let calls = dir.path().join("calls");
        let (services, compare) = saved_compare(dir.path());
        let mut snapshot = compare.snapshot;
        let resume = OpenRequest::Resume(snapshot.id.clone());
        let file = snapshot.patch.files[0].id.clone();
        let mut view = SavedView {
            revision: 7,
            selected_file: Some(file.clone()),
            ..Default::default()
        };
        view.preferences.toggle_reviewed(&file);
        services.save_view(&snapshot.id, view.clone()).unwrap();
        services
            .save_draft(Draft {
                id: DraftId("note".into()),
                snapshot: snapshot.id.clone(),
                file: file.clone(),
                side: Side::Right,
                start_line: 1,
                line: 1,
                file_level: false,
                body: "Keep this note.".into(),
                version: 1,
                saved_version: 0,
                published: false,
            })
            .unwrap();
        let saved = || {
            services
                .preview(resume.clone(), Default::default())
                .unwrap()
        };
        let drafts = serde_json::to_value(saved().drafts).unwrap();
        let view = serde_json::to_value(view).unwrap();

        // A close can interrupt either the release listing or the later attribution read.
        for (has_releases, expected_calls) in [(false, ""), (true, "graphql\n"), (true, "")] {
            if has_releases && snapshot.overview.releases.is_empty() {
                snapshot = services.releases(&snapshot, Default::default()).unwrap();
                assert_eq!(snapshot.overview.releases.len(), 2);
            }
            fs::write(&calls, "").unwrap();
            let (window, workbench) = offline_workbench(cx);
            cx.update_window(window, |_, window, cx| {
                workbench.update(cx, |app, cx| {
                    if !filter.is_empty() {
                        app.install(opened("guide.md", "guide"), vec![], cx);
                        app.filter_input
                            .update(cx, |input, cx| input.set_value(filter, window, cx));
                        app.filter_files(cx);
                        assert_eq!(app.browser.visible_files.len(), 1);
                    }
                    app.services = services.clone();
                    app.open(resume.clone(), false, cx);
                });
            })
            .unwrap();
            cx.run_until_parked();
            assert_eq!(fs::read_to_string(&calls).unwrap(), expected_calls);
            cx.update_window(window, |_, _, cx| {
                let app = workbench.read(cx);
                assert!(app.releases_pending.is_none() && app.blame_demand.is_none());
                assert_eq!(app.filter_input.read(cx).value().as_ref(), filter);
                assert_eq!(app.browser.visible_files.is_empty(), !filter.is_empty());
                let active = app.active.as_ref().unwrap();
                assert_eq!(active.progress, (1, 1));
                assert_eq!(serde_json::to_value(&active.view).unwrap(), view);
                assert_eq!(serde_json::to_value(&active.drafts).unwrap(), drafts);
                assert!(app.view_task.is_none());
                let viewport = app.viewport.as_ref().unwrap().borrow();
                assert_eq!(viewport.file, file);
                let mark = viewport.release_mark(Side::Right, 1);
                assert_eq!(mark.and_then(|m| m.release), has_releases.then_some(0));
            })
            .unwrap();
            let mut back = saved();
            assert_eq!(
                back.snapshot.overview.blame.remove("feature.txt").is_some(),
                has_releases
            );
            assert_eq!(
                serde_json::to_value(back.snapshot).unwrap(),
                serde_json::to_value(&snapshot).unwrap()
            );
            assert_eq!(serde_json::to_value(back.view).unwrap(), view);
            assert_eq!(serde_json::to_value(back.drafts).unwrap(), drafts);
        }
    }

    #[cfg(unix)]
    #[test]
    fn github_direct_parent_opens_first_step_using_its_merge_base() {
        use diffz_adapters::github::{GithubRules, GithubTarget};
        use diffz_core::provider::{Cancellation, ReviewRules};

        // The fixture is A -> v1 -> merge, with base merged as merge's second parent.
        // base is an ancestor of merge, but is not an ancestor of v1.
        let dir = tempfile::tempdir().unwrap();
        let reader = compare_reader(dir.path());
        let GithubTarget::Compare(parent) =
            GithubTarget::parse("https://github.com/example/project/compare/base..head").unwrap()
        else {
            panic!("expected compare");
        };
        let parent = reader.compare(&parent, Cancellation::default()).unwrap();
        let target = parent.remote.as_ref().unwrap();
        let (releases, _) = reader.releases(target, Cancellation::default()).unwrap();
        assert_eq!(releases[0].tag.as_deref(), Some("v1"));
        assert_eq!(releases[0].files[0].path, "feature.txt");
        let compare = release_step_refs(
            &target.provider,
            target.compare.as_ref().unwrap(),
            &releases,
            0,
        )
        .unwrap();
        let mut step = target.clone();
        step.compare = Some(compare);
        let OpenRequest::Remote { address, .. } = (&GithubRules as &dyn ReviewRules).reopen(&step)
        else {
            panic!("expected remote request");
        };
        assert_eq!(
            address,
            "https://github.com/example/project/compare/base...v1"
        );
        let GithubTarget::Compare(parsed) = GithubTarget::parse(&address).unwrap() else {
            panic!("expected compare");
        };
        let opened = reader.compare(&parsed, Cancellation::default()).unwrap();
        assert_eq!(opened.remote.unwrap().comparison_base, "a".repeat(40));
        assert_eq!(opened.patch.files.len(), releases[0].files.len());
        assert_eq!(opened.patch.files[0].path().utf8().unwrap(), "feature.txt");

        // The former unconditional direct mode rejects this otherwise valid parent step.
        let mut direct = parsed;
        direct.refs.direct = true;
        let error = reader
            .compare(&direct, Cancellation::default())
            .unwrap_err();
        assert!(error.to_string().contains("use BASE...HEAD"));
    }

    #[test]
    fn release_step_preserves_original_ref_names() {
        let refs = CompareRefs {
            base: "release/stable".into(),
            head: "feature/topic".into(),
            direct: true,
        };
        let tail = vec![releases().pop().unwrap()];
        assert_eq!(
            release_step_refs(&ProviderId::GITLAB, &refs, &tail, 0),
            Some(refs)
        );
    }

    #[test]
    fn release_step_rejects_missing_indexes() {
        let refs = CompareRefs {
            base: "target".into(),
            head: "feature".into(),
            direct: true,
        };
        assert!(release_step_refs(&ProviderId::GITLAB, &refs, &[], 0).is_none());
        assert!(release_step_refs(&ProviderId::GITLAB, &refs, &releases(), 3).is_none());
        assert!(release_step_refs(&ProviderId::GITLAB, &refs, &releases(), usize::MAX).is_none());
    }

    #[test]
    fn unsaved_comments_block_a_handoff() {
        assert!(composing("a reply", None));
        assert!(composing("edited", Some("draft")));
        assert!(!composing("draft", Some("draft")));
        assert!(!composing(" \n", None));
        let blocker = handoff_blocker(false, true, false).unwrap();
        assert!(blocker.contains("comment is being written"), "{blocker}");
        assert!(handoff_blocker(false, false, true).is_some());
        assert!(handoff_blocker(true, false, false).is_some());
        assert_eq!(handoff_blocker(false, false, false), None);
    }
    #[test]
    fn a_passing_match_does_not_replace_the_chosen_tab() {
        let chosen = SourceMode::Compare;
        let patch = OpenRequest::Patch("/Users/me/notes".into());
        assert_eq!(
            mode_after_detection(&chosen, Some(&patch)),
            SourceMode::Patch
        );
        // Typing on past the match returns to the tab picked by hand.
        assert_eq!(mode_after_detection(&chosen, None), chosen);
        let remote = OpenRequest::Remote {
            provider: ProviderId::GITLAB,
            address: "group/project!7".into(),
        };
        assert_eq!(
            mode_after_detection(&chosen, Some(&remote)),
            SourceMode::Remote(ProviderId::GITLAB)
        );
    }
    #[test]
    fn local_worktree_detection_preserves_git_tabs_and_switches_from_remote() {
        let local = OpenRequest::LocalWorktree("/tmp/repo".into());
        assert_eq!(
            mode_after_detection(&SourceMode::Remote(ProviderId::GITHUB), Some(&local)),
            SourceMode::Worktree
        );
        assert_eq!(
            mode_after_detection(&SourceMode::Compare, Some(&local)),
            SourceMode::Compare
        );
        assert_eq!(
            mode_after_detection(&SourceMode::Changes, Some(&local)),
            SourceMode::Changes
        );
        assert_eq!(
            mode_after_detection(&SourceMode::Staged, Some(&local)),
            SourceMode::Staged
        );
    }
}
