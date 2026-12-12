//! The image viewer: one side of the file on screen, scaled to fit the window.
use super::*;
use crate::app::Workbench;
use crate::design::{
    NoticeTone, RADIUS_MD, SPACE_12, button, fill_overlay, image_fill, key_hints_without_enter,
    notice,
};
use crate::theme::Ground;
use gpui_kit::{prelude::*, *};

impl Workbench {
    pub(crate) fn open_viewer(
        &mut self,
        file: FileId,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.media.viewer = Some(ViewerAt {
            file,
            side,
            from: side,
        });
        self.media.viewer_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the viewer and gives focus back to the card it was opened from.
    pub(crate) fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.media.viewer.take() {
            self.media.card_focus(at.from).clone().focus(window, cx);
        }
        cx.notify();
    }

    /// The state of one side of the file the viewer shows.
    fn viewer_state(&self, at: &ViewerAt, side: Side) -> ImageState {
        self.media
            .store
            .as_ref()
            .and_then(|store| {
                store.state(&ImageKey {
                    file: at.file.clone(),
                    side,
                })
            })
            .cloned()
            .unwrap_or(ImageState::Pending)
    }

    /// Shows `side` when the file has a version there.
    fn viewer_side(&mut self, side: Side, cx: &mut Context<Self>) {
        let Some(at) = self.media.viewer.clone() else {
            return;
        };
        if at.side != side && self.viewer_state(&at, side) != ImageState::Missing {
            self.media.viewer = Some(ViewerAt { side, ..at });
            cx.notify();
        }
    }

    /// Keys while the viewer is open. Esc is bound to Cancel, and bindings run before key
    /// listeners, so Cancel closes the viewer instead of this.
    pub(crate) fn viewer_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.media.viewer.is_none() || event.keystroke.modifiers.modified() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "enter" => self.close_viewer(window, cx),
            "left" => self.viewer_side(Side::Left, cx),
            "right" => self.viewer_side(Side::Right, cx),
            // The viewer holds the only stops while it is open.
            "tab" => self.media.viewer_focus.focus(window, cx),
            _ => return false,
        }
        true
    }

    pub(crate) fn image_viewer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.media.viewer.clone()?;
        let on_screen = self.viewport.as_ref().map(|v| v.borrow().file.clone());
        let snapshot = self.active.as_ref()?.snapshot.clone();
        let Some(file) = snapshot
            .file(&at.file)
            .filter(|_| on_screen.as_ref() == Some(&at.file))
        else {
            // The file changed under the viewer, through the palette or a new revision.
            self.media.viewer = None;
            return None;
        };
        let path = side_path(file, at.side);
        let skin = self.skin();
        let shown = media_side(at.side);
        let state = self.viewer_state(&at, at.side);
        let other = match at.side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        let both = self.viewer_state(&at, other) != ImageState::Missing;
        let body = match &state {
            ImageState::Ready(ready) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .p(SPACE_12)
                .rounded(RADIUS_MD)
                .bg(skin.ground(Ground::Base))
                .border_1()
                .border_color(skin.border)
                .child(image_fill(
                    ready.image.clone(),
                    ready.facts.width,
                    ready.facts.height,
                ))
                .into_any_element(),
            other => notice(
                "viewer-notice",
                NoticeTone::Neutral,
                sentence(other, shown, &path).unwrap_or_else(|| "Loading…".into()),
                skin,
            )
            .on(Ground::Raised)
            .when(
                !matches!(other, ImageState::Missing | ImageState::Pending),
                |n| {
                    n.action(
                        button("viewer-copy-path", "Copy Path", skin)
                            .on(Ground::Raised)
                            .copies(path.clone()),
                    )
                },
            )
            .into_any_element(),
        };
        let hints: &[(&str, &str)] = if both {
            &[("← →", "Before or after"), ("Esc", "Close")]
        } else {
            &[("Esc", "Close")]
        };
        let close = cx.listener(|this, _: &(), window, cx| this.close_viewer(window, cx));
        let mut title = format!("{path} · {}", shown.label());
        if matches!(&state, ImageState::Ready(ready) if ready.animated) {
            title.push_str(" · ");
            title.push_str(crate::design::FIRST_FRAME);
        }
        Some(
            fill_overlay("image-viewer", title, skin)
                .focus(&self.media.viewer_focus)
                .esc_handled_elsewhere()
                .on_dismiss(move |window, cx| close(&(), window, cx))
                .child(
                    div()
                        .id("viewer-image")
                        .role(Role::Image)
                        .aria_label(a11y_label(shown, &path, &state))
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(body),
                )
                .footer(key_hints_without_enter(
                    "viewer-keys",
                    hints,
                    skin,
                    Ground::Raised,
                ))
                .into_any_element(),
        )
    }
}
