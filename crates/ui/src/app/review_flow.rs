use super::*;
use crate::viewport::Target;

#[derive(Default)]
pub(super) struct DraftSave {
    // Retrying a failed write starts a new attempt at the same draft version.
    pub(super) generation: u64,
    pending: Option<Task<()>>,
    error: Option<String>,
}

impl Workbench {
    pub fn new_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(v) = self.viewport.clone() else {
            self.status = "Open a file before adding a comment.".into();
            return;
        };
        let v = v.borrow();
        let selection = v.draft_selection();
        drop(v);
        let Some(s) = selection else {
            if self.active.is_some() && self.viewport.is_some() {
                self.new_draft_file(window, cx);
            } else {
                self.status = "Open a file before adding a comment.".into();
            }
            return;
        };
        if s.start.side != s.end.side || s.start.file != s.end.file {
            self.status = "Comments are limited to a single side of a single file.".into();
            return;
        }
        let (start_line, line) = (s.start.line.min(s.end.line), s.start.line.max(s.end.line));
        let Some(a) = &mut self.active else { return };
        if !a
            .snapshot
            .file(&s.start.file)
            .is_some_and(|f| f.eligible(s.start.side, start_line, line))
        {
            self.status =
                "The selection reaches into unloaded context or across a hunk boundary.".into();
            return;
        }
        self.open_draft_panel(s, None, window, cx);
    }
    /// Attach the comment to the entire open file, not to one line.
    pub fn new_draft_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(a) = &mut self.active else { return };
        let id = self
            .viewport
            .as_ref()
            .map(|v| v.borrow().file.clone())
            .or_else(|| a.view.selected_file.clone());
        let Some(id) = id else {
            self.status = "Nothing to comment on until a file is open.".into();
            return;
        };
        if a.snapshot.file(&id).is_none() {
            return;
        }
        let snapshot = a.snapshot.id.clone();
        // File-level comments sit on the right at line 0 (see domain::Draft::file_level).
        let zero = SourcePoint {
            snapshot,
            file: id,
            side: Side::Right,
            line: 0,
            byte_column: 0,
        };
        let selection = SourceSelection {
            start: zero.clone(),
            end: zero,
        };
        self.open_draft_panel(selection, None, window, cx);
    }
    pub(super) fn open_draft_panel(
        &mut self,
        mut selection: SourceSelection,
        target: Option<Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scoped() {
            return;
        }
        let (start_line, line) = (
            selection.start.line.min(selection.end.line),
            selection.start.line.max(selection.end.line),
        );
        let Some(a) = &self.active else { return };
        // A chosen draft has an identity even when several ranges end on
        // the same line. C still addresses the exact selected range.
        let existing = a
            .drafts
            .iter()
            .find(|d| {
                d.snapshot == selection.start.snapshot
                    && d.file == selection.start.file
                    && !d.published
                    && match &target {
                        Some(Target::Draft(id)) => &d.id == id,
                        None => {
                            d.start_line == start_line
                                && d.side == selection.start.side
                                && d.line == line
                        }
                        _ => false,
                    }
            })
            .cloned();
        if existing.as_ref().is_some_and(|d| self.discarding(d))
            || (matches!(target, Some(Target::Draft(_))) && existing.is_none())
        {
            return;
        }
        if target.is_some()
            && let Some(d) = &existing
        {
            selection.start.side = d.side;
            selection.start.line = d.start_line;
            selection.start.byte_column = 0;
            selection.end.side = d.side;
            selection.end.line = d.line;
            selection.end.byte_column = 0;
            // After Escape, C must still address the stored range rather
            // than creating a second draft at just the painted endpoint.
            if let Some(view) = &self.viewport {
                let mut view = view.borrow_mut();
                // Drafts store lines, not byte columns. Keep the exact source
                // selection if it already addresses this draft.
                if let Some(s) = &view.selection
                    && s.start.file == d.file
                    && s.end.file == d.file
                    && s.start.snapshot == d.snapshot
                    && s.end.snapshot == d.snapshot
                    && s.start.side == d.side
                    && s.end.side == d.side
                    && s.start.line == d.start_line
                    && s.end.line == d.line
                {
                    selection = s.clone();
                } else {
                    view.selection = Some(selection.clone());
                }
            }
        }
        // The excerpt follows the chosen root, but the reader belongs beside
        // the line that opened it, even inside a longer conversation range.
        let from_gutter = target.is_some();
        let roots = match target {
            Some(Target::Thread(root)) => vec![root],
            Some(Target::Together(roots)) => roots,
            Some(Target::Report(_)) => return,
            _ => vec![],
        };
        self.selected_draft = existing.as_ref().map(|d| d.id.clone());
        self.thread_root = None;
        self.line_context = Some(selection);
        // Home has no source pane to measure and its focus stops disappear on return.
        if self.showing_home {
            self.showing_home = false;
            self.diff_focus.focus(window, cx);
            if matches!(
                self.checkpoints.load,
                crate::app::conversation::Load::NotLoaded
            ) {
                self.load_checkpoints(cx);
            }
        }
        self.return_focus = window.focused(cx);
        self.set_panel(Panel::Line);
        self.reset_comment_editor();
        self.composer.draft_input.update(cx, |input, cx| {
            input.set_value(existing.map_or_else(String::new, |d| d.body), window, cx)
        });
        self.composer.from_gutter = from_gutter;
        self.composer.reading_threads = roots;
        let focus = if !self.composer.reading_threads.is_empty() {
            self.thread_scroll.set_offset(point(px(0.), px(0.)));
            self.panel_focus.clone()
        } else {
            self.composer.draft_input.read(cx).focus_handle(cx)
        };
        focus.focus(window, cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        cx.notify();
    }
    pub fn select_draft(&mut self, id: DraftId, window: &mut Window, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(d) = self
            .active
            .as_ref()
            .and_then(|a| a.drafts.iter().find(|d| d.id == id))
            .cloned()
        else {
            return;
        };
        if self.discarding(&d) {
            return;
        }
        self.select_file(d.file.clone(), cx);
        let start = SourcePoint {
            snapshot: d.snapshot.clone(),
            file: d.file.clone(),
            side: d.side,
            line: d.start_line,
            byte_column: 0,
        };
        let mut end = start.clone();
        end.line = d.line;
        self.line_context = Some(SourceSelection {
            start,
            end: end.clone(),
        });
        if let Some(v) = &self.viewport {
            v.borrow_mut().reveal(end);
        }
        self.thread_root = None;
        self.selected_draft = Some(id);
        self.return_focus = window.focused(cx);
        self.set_panel(Panel::Line);
        self.reset_comment_editor();
        self.composer
            .draft_input
            .update(cx, |input, cx| input.set_value(d.body, window, cx));
        self.composer
            .draft_input
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        cx.notify();
    }
    pub(super) fn edit_draft(&mut self, body: String, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        if self.selected_draft.is_none()
            && !body.trim().is_empty()
            && let (Some(selection), Some(a)) = (&self.line_context, &mut self.active)
        {
            let (start_line, line) = (
                selection.start.line.min(selection.end.line),
                selection.start.line.max(selection.end.line),
            );
            // Selecting line 0 on the right side means a file-level comment (see domain::Draft::file_level).
            let file_level = selection.start.side == Side::Right && start_line == 0 && line == 0;
            let ok = if file_level {
                a.snapshot.file(&selection.start.file).is_some()
            } else {
                a.snapshot
                    .file(&selection.start.file)
                    .is_some_and(|f| f.eligible(selection.start.side, start_line, line))
            };
            if ok {
                let id = DraftId(self.services.fresh_id());
                a.drafts.push(Draft {
                    id: id.clone(),
                    snapshot: a.snapshot.id.clone(),
                    file: selection.start.file.clone(),
                    side: selection.start.side,
                    start_line,
                    line,
                    file_level,
                    body: String::new(),
                    version: 0,
                    saved_version: 0,
                    published: false,
                });
                self.selected_draft = Some(id);
                self.refresh_markers();
            }
        }
        let Some(d) = self.active.as_mut().and_then(|a| {
            a.drafts
                .iter_mut()
                .find(|d| Some(&d.id) == self.selected_draft.as_ref())
        }) else {
            return;
        };
        if d.published || body == d.body {
            return;
        }
        if body.len() > 64 * 1024 {
            self.status="Draft is over the 64 KiB limit for publication; it stays editable and is saved locally.".into();
        }
        match diffz_core::session::edit_draft(d, body) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                self.status = e;
                return;
            }
        }
        let draft = d.clone();
        self.discard_candidate = None;
        self.review_preview = None;
        self.save_draft(draft, cx);
        cx.notify();
    }
    pub fn save_draft(&mut self, draft: Draft, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        self.failed_close = false;
        self.interrupt_acceptance();
        let id = draft.id.clone();
        let save = self.draft_saves.entry(id.clone()).or_default();
        save.generation += 1;
        let generation = save.generation;
        let version = draft.version;
        let services = self.services.clone();
        let snapshot = draft.snapshot.clone();
        save.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let result = cx
                .background_spawn(async move { services.save_draft(draft) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.finish_draft_save(&snapshot, &id, version, generation, result);
                cx.notify();
            });
        }));
    }

    pub(super) fn finish_draft_save(
        &mut self,
        snapshot: &SnapshotId,
        id: &DraftId,
        version: u64,
        generation: u64,
        result: Result<u64, ServiceError>,
    ) {
        let Some(save) = self.draft_saves.get_mut(id) else {
            return;
        };
        let Some(draft) = self
            .active
            .as_mut()
            .filter(|a| &a.snapshot.id == snapshot)
            .and_then(|a| a.drafts.iter_mut().find(|d| &d.id == id))
        else {
            return;
        };
        if draft.version != version || save.generation != generation || save.pending.is_none() {
            return;
        }
        save.pending = None;
        match result {
            Ok(saved) => {
                diffz_core::session::acknowledge_save(draft, saved);
                if draft.is_saved() {
                    save.error = None;
                }
            }
            Err(e) => {
                save.error = Some(format!(
                    "Draft not saved: {}. The text is still in memory.",
                    e.message
                ))
            }
        }
    }

    pub(crate) fn draft_error(&self, draft: &Draft) -> Option<&str> {
        self.draft_saves.get(&draft.id)?.error.as_deref()
    }

    pub(crate) fn draft_pending(&self, draft: &Draft) -> bool {
        self.draft_saves
            .get(&draft.id)
            .is_some_and(|save| save.pending.is_some())
    }

    pub(crate) fn footer_status(&self) -> &str {
        if self.failed_close {
            if self.panel == Panel::None {
                "Could not save your changes."
            } else {
                "Save failed. Close the panel to retry or exit without saving."
            }
        } else if let Some(error) = self
            .active
            .as_ref()
            .and_then(|a| a.drafts.iter().find_map(|d| self.draft_error(d)))
        {
            error
        } else if self.active.as_ref().is_some_and(|a| {
            a.drafts
                .iter()
                .any(|d| !d.is_saved() && !self.draft_pending(d))
        }) {
            "Draft not saved."
        } else if let Some(error) = &self.view_error {
            error
        } else if self.unsaved() {
            "Saving…"
        } else if self.install_failed() {
            if self.panel == Panel::None {
                "Could not save the recent review."
            } else {
                "Could not save the recent review. Close the panel to retry."
            }
        } else {
            &self.status
        }
    }
    pub(crate) fn discarding(&self, draft: &Draft) -> bool {
        self.pending_discard
            .as_ref()
            .is_some_and(|(snapshot, id)| snapshot == &draft.snapshot && id == &draft.id)
    }

    pub(super) fn begin_discard(&mut self, cx: &mut Context<Self>) -> Option<Draft> {
        if self.scoped() {
            return None;
        }
        let id = self.selected_draft.as_ref()?;
        let d = self.active.as_ref()?.drafts.iter().find(|d| &d.id == id)?;
        if self.busy || d.published || !d.is_saved() {
            return None;
        }
        if self.discard_candidate.as_ref() != Some(id) {
            self.discard_candidate = Some(id.clone());
            cx.notify();
            return None;
        }
        // Closing the form clears confirmation, but the write still owns this draft.
        self.pending_discard = Some((d.snapshot.clone(), id.clone()));
        self.busy = true;
        Some(d.clone())
    }

    /// Close the editor only when this press actually started a discard.
    pub fn discard_selected(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.begin_discard(cx) else {
            return false;
        };
        let services = self.services.clone();
        let job = d.id.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { services.discard_draft(job, d.version) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.finish_discard(&d, result);
                cx.notify();
            });
        })
        .detach();
        true
    }

    pub(super) fn finish_discard(&mut self, discarded: &Draft, result: Result<(), ServiceError>) {
        self.pending_discard = None;
        self.busy = false;
        // The form closes before the write finishes. A different draft can already be open.
        let Some(active) = self
            .active
            .as_mut()
            .filter(|a| a.snapshot.id == discarded.snapshot)
        else {
            return;
        };
        let Some(index) = active.drafts.iter().position(|d| {
            d.id == discarded.id
                && d.snapshot == discarded.snapshot
                && d.version == discarded.version
        }) else {
            return;
        };
        if let Err(e) = result {
            self.status = e.message;
            return;
        }
        active.drafts.remove(index);
        self.refresh_markers();
        self.draft_saves.remove(&discarded.id);
        if self.selected_draft.as_ref() == Some(&discarded.id) {
            self.selected_draft = None;
        }
        if self.discard_candidate.as_ref() == Some(&discarded.id) {
            self.discard_candidate = None;
        }
        self.review_preview = None;
        self.status = "Discarded the local draft; nothing was published.".into();
    }

    pub fn retry_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(draft) = self
            .active
            .as_ref()
            .and_then(|a| {
                a.drafts
                    .iter()
                    .find(|d| Some(&d.id) == self.selected_draft.as_ref() && !d.is_saved())
            })
            .cloned()
        else {
            return;
        };
        // Retry leaves the focus tree while the write is pending.
        if self.composer.comment_preview {
            self.panel_focus.focus(window, cx);
        } else {
            self.composer
                .draft_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
        self.discard_candidate = None;
        self.save_draft(draft, cx);
        self.schedule_view_save(cx);
        cx.notify();
    }
    pub fn prepare(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        if self.busy {
            return;
        }
        let Some(a) = &self.active else { return };
        let services = self.services.clone();
        let id = a.snapshot.id.clone();
        let verdict = self.verdict_in_force();
        let standalone = verdict == Verdict::Approve
            && a.snapshot
                .remote
                .as_ref()
                .is_some_and(|t| t.provider == ProviderId::ENTIRE);
        let drafts = a
            .drafts
            .iter()
            .filter(|d| !standalone && !d.published)
            .cloned()
            .collect();
        let summary = self.summary_input.read(cx).value().to_string();
        self.review_preview = None;
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let (id, summary, result) = cx
                .background_spawn(async move {
                    let result = services.prepare_preview(&id, drafts, verdict, summary.clone());
                    (id, summary, result)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                match result {
                    Ok(preview)
                        if app.panel == Panel::Preview
                            && app.active.as_ref().is_some_and(|a| a.snapshot.id == id)
                            && app.verdict_in_force() == verdict
                            && app.summary_input.read(cx).value().as_str() == summary =>
                    {
                        app.status = match &preview {
                            ReviewPreview::Ready(_) => {
                                "Payload frozen. Review each item before sending."
                            }
                            ReviewPreview::LocalOnly(_) => {
                                "All drafts stay local. Nothing can be sent yet."
                            }
                        }
                        .into();
                        app.review_preview = Some(preview);
                    }
                    Ok(_) => app.status = "The review changed. Prepare another preview.".into(),
                    Err(e) => app.status = e.message,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn mark_confirmed_drafts_published(&mut self, entry: &OutboxEntry) {
        if entry.state == OutboxState::Confirmed
            && let Some(a) = self
                .active
                .as_mut()
                .filter(|a| a.snapshot.id == entry.prepared.snapshot)
        {
            for c in &entry.prepared.comments {
                if let Some(d) = a
                    .drafts
                    .iter_mut()
                    .find(|d| d.id == c.draft && d.version == c.version)
                {
                    d.published = true;
                }
            }
            self.refresh_markers();
        }
    }
    pub fn publish(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        if self.busy {
            return;
        }
        let Some(ReviewPreview::Ready(p)) = &self.review_preview else {
            return;
        };
        if self.panel != Panel::Preview
            || !self.services.writes_enabled_for(&p.target.provider)
            || self
                .active
                .as_ref()
                .is_none_or(|a| a.snapshot.id != p.snapshot)
            || self.verdict_in_force() != p.verdict
            || self.summary_input.read(cx).value().as_str() != p.summary
        {
            return;
        }
        let p = p.as_ref().clone();
        let services = self.services.clone();
        self.busy = true;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { services.publish(p) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                match result {
                    Ok(entry) => {
                        app.status = format!(
                            "Review outcome: {:?}. {}",
                            entry.state,
                            entry.diagnostic.clone().unwrap_or_default()
                        );
                        app.mark_confirmed_drafts_published(&entry);
                        app.review_preview = None;
                        app.set_panel(Panel::Outbox);
                    }
                    Err(e) => app.status = e.message,
                }
                app.refresh_outbox(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub fn reconcile(&mut self, id: OperationId, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        if self.busy {
            return;
        }
        self.busy = true;
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move { services.reconcile(id) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                match r {
                    Ok(entry) => {
                        app.status = if entry.state == OutboxState::UnknownOutcome {
                            format!(
                                "Result unknown. {}",
                                entry
                                    .diagnostic
                                    .as_deref()
                                    .unwrap_or("No resend was attempted.")
                            )
                        } else {
                            format!(
                                "Reconciliation: {:?}. No resend was attempted.",
                                entry.state
                            )
                        };
                        app.mark_confirmed_drafts_published(&entry);
                    }
                    Err(e) => app.status = e.message,
                }
                app.refresh_outbox(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(all(test, unix))]
mod entire_tests;
