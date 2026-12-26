//! The status message. It floats over the workspace, so it never moves the layout.
use crate::app::{Panel, Workbench};
use crate::design::{SPACE_12, floating_status};
use gpui_kit::{prelude::*, *};
use std::time::Duration;

const NAVIGATION: Duration = Duration::from_millis(2500);
const MESSAGE: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(crate) struct StatusToast {
    text: String,
    panel: Panel,
    visible: bool,
    _hide_task: Option<Task<()>>,
}

impl StatusToast {
    /// Let the same message appear again.
    pub(crate) fn renew(&mut self) {
        self.text.clear();
    }
}

impl Workbench {
    /// Statuses are set in many places, so each frame compares the text with the last one.
    pub(crate) fn track_status(&mut self, cx: &mut Context<Self>) {
        // A message from before a panel opened says nothing about that panel.
        if self.status_toast.panel != self.panel {
            self.status_toast.panel = self.panel;
            if self.panel != Panel::None
                && self.status == self.status_toast.text
                && self.loading_request.is_none()
            {
                self.status.clear();
            }
        }
        if self.footer_status() == self.status_toast.text {
            return;
        }
        let text = self.footer_status().to_owned();
        // A failure derived from saved state stays until it is resolved, and a load until it ends.
        let lasting = text != self.status || self.loading_request.is_some();
        let shown_for = if crate::panels::panel_status(&text) {
            MESSAGE
        } else {
            NAVIGATION
        };
        self.status_toast = StatusToast {
            visible: !text.is_empty(),
            panel: self.panel,
            text,
            _hide_task: (!lasting).then(|| {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(shown_for).await;
                    let _ = this.update(cx, |this, cx| {
                        this.status_toast.visible = false;
                        cx.notify();
                    });
                })
            }),
        };
    }

    pub(crate) fn status_message(&self) -> Option<&str> {
        let text = self.status_toast.text.as_str();
        let elsewhere = (matches!(
            self.panel,
            Panel::Recent
                | Panel::Export
                | Panel::Findings
                | Panel::Outbox
                | Panel::Keys
                | Panel::Preview
                | Panel::Themes
        ) && text == self.status
            && crate::panels::panel_status(text))
            || self.scoped()
            || (!self.showing_home && self.open_failure.is_some())
            || (!self.showing_home && self.progress_feedback())
            || (self.panel == crate::app::Panel::None && self.can_retry_saves());
        (self.status_toast.visible
            && !elsewhere
            && text != crate::app::WELCOME
            && text != "Home synced."
            && !text.starts_with("Snapshot loaded."))
        .then_some(text)
    }

    pub(crate) fn status_overlay(&self) -> Option<impl IntoElement + use<>> {
        let text = self.status_message()?.to_owned();
        // No id or listener on the wrapper: clicks and scrolling reach the diff underneath.
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(SPACE_12)
                .px(SPACE_12)
                .flex()
                .justify_center()
                .child(floating_status("reader-status", text, self.skin())),
        )
    }
}
