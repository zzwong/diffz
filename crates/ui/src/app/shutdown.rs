use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveState {
    Ready,
    Pending,
    Failed,
}

impl Workbench {
    pub(super) fn bind_quit(view: &Entity<Self>, cx: &mut App) {
        let weak = view.downgrade();
        cx.on_action(move |_: &commands::Quit, cx| {
            // During key dispatch the current window is outside App.windows.
            // Drain the atlas once it is back, before asking the platform to quit.
            let weak = weak.clone();
            cx.defer(move |cx| {
                if weak
                    .update(cx, |app, cx| app.can_close(None, cx))
                    .unwrap_or(true)
                {
                    cx.quit();
                }
            });
        });
    }

    // A source read can queue behind ordered writes. Replacing the reader or closing
    // the window must also wait for the result of those writes.
    pub(super) fn review_saves(&self) -> SaveState {
        if self.scope.writing
            || self.busy
            || self.accepting
            || self.view_task.is_some()
            || self
                .active
                .as_ref()
                .is_some_and(|a| a.drafts.iter().any(|d| self.draft_pending(d)))
        {
            SaveState::Pending
        } else if self.unsaved() || self.install_failed() {
            SaveState::Failed
        } else {
            SaveState::Ready
        }
    }

    pub(super) fn save_state(&self) -> SaveState {
        if self.recent_write.as_ref().is_some_and(|w| !w.is_closed()) {
            SaveState::Pending
        } else {
            self.review_saves()
        }
    }

    pub(crate) fn can_retry_saves(&self) -> bool {
        self.save_state() == SaveState::Failed
    }

    pub(crate) fn can_close(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let state = self.save_state();
        if state == SaveState::Pending {
            self.failed_close = false;
            self.status = "Let pending changes finish saving before you close.".into();
            cx.notify();
            return false;
        }
        // A failed save has no completion left to wait for. Offer an explicit
        // choice rather than interpreting repeated Quit shortcuts as consent.
        if state == SaveState::Failed {
            self.failed_close = true;
            cx.notify();
            return false;
        }
        self.clear_scope();
        self.open_cancel.cancel();
        self.conversation.reset();
        self.checkpoints.reset();
        self.media.shutdown(window, cx);
        true
    }

    pub(crate) fn close_without_saving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.failed_close && self.can_retry_saves() {
            self.open_cancel.cancel();
            self.media.shutdown(Some(window), cx);
            self.discarding_on_exit = true;
            window.remove_window();
        } else {
            self.can_close(Some(window), cx);
        }
    }

    pub(crate) fn retry_saves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_retry_saves() {
            return;
        }
        self.failed_close = false;
        self.status.clear();
        if self.showing_home {
            self.home.focus.focus(window, cx);
        } else {
            self.diff_focus.focus(window, cx);
        }
        if self.install_failed() {
            self.promote_active(self.last_promotion, cx);
        }
        if let Some(active) = &self.active {
            let drafts: Vec<_> = active
                .drafts
                .iter()
                .filter(|d| !d.is_saved())
                .cloned()
                .collect();
            if active.view.revision > active.view_ack {
                self.schedule_view_save(cx);
            }
            for draft in drafts {
                self.save_draft(draft, cx);
            }
        }
        cx.notify();
    }

    // A platform shutdown cannot be vetoed. Skip debounce and give GPUI a future
    // for the latest edits and the ordered writes, independent of the window.
    pub(super) fn flush_on_shutdown(
        &mut self,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = ()> + use<> {
        self.scope.dismiss();
        let writes = self.wait_for_recent_writes();
        let flush = if self.unsaved() && !self.discarding_on_exit {
            self.remember_anchor();
            self.view_task.take();
            let active = self.active.as_ref().unwrap();
            let view = (active.view.revision > active.view_ack)
                .then(|| (active.snapshot.id.clone(), active.view.clone()));
            let drafts: Vec<_> = active
                .drafts
                .iter()
                .filter(|d| !d.is_saved())
                .cloned()
                .collect();
            self.draft_saves.clear();
            let services = self.services.clone();
            Some(cx.background_spawn(async move {
                if let Some((id, view)) = view {
                    let _ = services.save_view(&id, view);
                }
                for draft in drafts {
                    let _ = services.save_draft(draft);
                }
            }))
        } else {
            None
        };
        async move {
            writes.await;
            if let Some(flush) = flush {
                flush.await;
            }
        }
    }
}
