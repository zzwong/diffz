//! The image viewer: one side of the file on screen, scaled to fit the window.
use super::*;
use crate::app::Workbench;
use crate::design::{
    NoticeTone, RADIUS_MD, SPACE_12, button, image_fill, key_hints_without_enter, media_overlay,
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
        self.media.viewer = Some(ViewerAt::File {
            file,
            side,
            from: side,
        });
        self.media.viewer_focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the viewer and gives focus back to the card it was opened from.
    pub(crate) fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.media.viewer.take() {
            Some(ViewerAt::File { from, .. }) => self.media.card_focus(from).focus(window, cx),
            Some(ViewerAt::Description(i)) => {
                if let Some(p) = self.media.description.as_ref().and_then(|d| d.image(i)) {
                    p.focus.focus(window, cx);
                }
                if let Some(store) = &mut self.media.store {
                    store.pin(None);
                }
            }
            None => {}
        }
        cx.notify();
    }

    /// The state of one side of the file the viewer shows.
    fn viewer_state(&self, file: &FileId, side: Side) -> ImageState {
        self.media
            .store
            .as_ref()
            .and_then(|store| {
                store.state(&ImageKey::File {
                    file: file.clone(),
                    side,
                })
            })
            .cloned()
            .unwrap_or(ImageState::Pending)
    }

    /// Shows `side` when the file has a version there.
    fn viewer_side(&mut self, side: Side, cx: &mut Context<Self>) {
        let Some(ViewerAt::File {
            file,
            side: shown,
            from,
        }) = self.media.viewer.clone()
        else {
            return;
        };
        if shown != side && self.viewer_state(&file, side) != ImageState::Missing {
            self.media.viewer = Some(ViewerAt::File { file, side, from });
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

    pub(crate) fn image_viewer(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let close = cx.listener(|this, _: &(), window, cx| this.close_viewer(window, cx));
        let (id, side) = match self.media.viewer.as_ref()? {
            ViewerAt::File { file, side, .. } => (file, *side),
            ViewerAt::Description(i) => {
                let p = self.media.description.as_ref()?.image(*i)?;
                let ImageState::Ready(r) = self.media.image_state(*i)? else {
                    return None;
                };
                return Some(
                    crate::design::picture_overlay(
                        p.name(),
                        r.image.clone(),
                        r.facts.width,
                        r.facts.height,
                        self.skin(),
                    )
                    .focus(&self.media.viewer_focus)
                    .esc_handled_elsewhere()
                    .on_dismiss(move |w, c| close(&(), w, c))
                    .into_any_element(),
                );
            }
        };
        let on_screen = self.viewport.as_ref().map(|v| v.borrow().file.clone());
        let snapshot = self.active.as_ref()?.snapshot.clone();
        let Some(file) = snapshot.file(id).filter(|_| on_screen.as_ref() == Some(id)) else {
            // The file changed under the viewer, through the palette or a new revision.
            self.media.viewer = None;
            return None;
        };
        let path = side_path(file, side);
        let skin = self.skin();
        let shown = media_side(side);
        let state = self.viewer_state(id, side);
        let other = match side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        let both = self.viewer_state(id, other) != ImageState::Missing;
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
        let animated = matches!(&state, ImageState::Ready(ready) if ready.animated);
        Some(
            media_overlay("image-viewer", &path, shown, animated, skin, window)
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
