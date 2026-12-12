//! The image viewer: one side of the file on screen, scaled to fit the window.
use super::*;
use crate::app::Workbench;
use crate::design::{
    NoticeTone, PlaybackAction, PreviewNote, RADIUS_MD, SPACE_12, button, image_fill,
    key_hints_without_enter, media_overlay, note, notice, playback_controls,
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
        self.media.stop_playback();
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
        self.media.stop_playback();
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
    fn viewer_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.media.viewer.clone() else {
            return;
        };
        if at.side != side && self.viewer_state(&at, side) != ImageState::Missing {
            self.media.stop_playback();
            self.media.viewer_focus.focus(window, cx);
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
            "left" => self.viewer_side(Side::Left, window, cx),
            "right" => self.viewer_side(Side::Right, window, cx),
            // A focused button handles activation on key-up. The overlay traps Tab.
            "space" | "enter" if !self.media.viewer_focus.is_focused(window) => return false,
            "enter" => self.close_viewer(window, cx),
            key @ ("space" | "." | "r") => {
                let at = self.media.viewer.as_ref().unwrap();
                if self.media.playback.refusal.is_none()
                    && matches!(self.viewer_state(at, at.side), ImageState::Ready(ready) if ready.source_digest.is_some())
                {
                    let action = match key {
                        "space" => PlaybackAction::Toggle,
                        "." => PlaybackAction::Step,
                        _ => PlaybackAction::Restart,
                    };
                    self.playback_action(action, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn image_viewer(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let at = self.media.viewer.clone()?;
        let on_screen = self.viewport.as_ref().map(|v| v.borrow().file.clone());
        let snapshot = self.active.as_ref()?.snapshot.clone();
        let Some(file) = snapshot
            .file(&at.file)
            .filter(|_| on_screen.as_ref() == Some(&at.file))
        else {
            // The file changed under the viewer, through the palette or a new revision.
            self.media.stop_playback();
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
                    self.media
                        .playback
                        .image
                        .clone()
                        .unwrap_or_else(|| ready.image.clone()),
                    ready.preview,
                    skin,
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
                !matches!(other, ImageState::Missing | ImageState::Pending)
                    && !unknown_path(file, at.side),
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
        let keys = key_hints_without_enter("viewer-keys", hints, skin, Ground::Raised);
        let mut detail = match &state {
            ImageState::Ready(ready) => ready.note(),
            _ => PreviewNote::None,
        };
        let mut label = a11y_label(shown, &path, &state);
        let footer = if let ImageState::Ready(ready) = &state
            && ready.animated
        {
            let player = &self.media.playback;
            let reason = player.refusal.clone().or_else(|| {
                media::animation::eligible(ready.facts)
                    .err()
                    .map(|e| e.to_string())
            });
            let left = if let Some(reason) = reason {
                note("playback-limits", reason, skin, Ground::Raised)
                    .test_support()
                    .into_any_element()
            } else {
                detail = PreviewNote::Animation;
                label = image_label(
                    shown,
                    &path,
                    &state,
                    &format!(", animation, {}", player.state.label()),
                );
                let action = cx.listener(|this, action: &PlaybackAction, window, cx| {
                    this.playback_action(*action, window, cx)
                });
                playback_controls(
                    player.state,
                    &self.media.playback_focus,
                    skin,
                    move |a, w, cx| action(&a, w, cx),
                )
                .into_any_element()
            };
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(SPACE_12)
                .child(left)
                .child(keys)
                .into_any_element()
        } else {
            keys.into_any_element()
        };
        Some(
            media_overlay("image-viewer", &path, shown, detail, skin, window)
                .focus(&self.media.viewer_focus)
                .esc_handled_elsewhere()
                .on_dismiss(move |window, cx| close(&(), window, cx))
                .child(
                    div()
                        .id("viewer-image")
                        .role(Role::Image)
                        .aria_label(label)
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(body),
                )
                .footer(footer)
                .into_any_element(),
        )
    }
}
