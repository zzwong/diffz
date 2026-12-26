//! Fitted file sides, description pictures and two-up Evidence pairs.
use super::*;
use crate::app::Workbench;
use crate::design::{
    NoticeTone, PlaybackAction, PreviewNote, RADIUS_MD, SPACE_12, button, key_hints_without_enter,
    media_overlay, note, notice, playback_controls,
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
        if self.scoped()
            || self.media.viewer.is_some()
            || !matches!(self.viewer_state(&file, side), ImageState::Ready(_))
        {
            return;
        }
        self.media.stop_playback();
        self.media.suspend_panel();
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
        self.media.stop_playback();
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
            Some(ViewerAt::Artifact(epoch, i)) => {
                if let Some(p) = self
                    .media
                    .artifact_media
                    .as_ref()
                    .filter(|m| m.epoch == epoch)
                    .and_then(|m| m.description.image(i))
                {
                    p.focus.focus(window, cx);
                }
                if let Some(store) = &mut self.media.store {
                    store.pin_artifact(None);
                }
            }
            Some(ViewerAt::Video(key)) => {
                if let Some(d) = &self.media.description
                    && let Some(offer) = d.posters().find(|p| {
                        key == ImageKey::Video(
                            self.media.description_epoch,
                            p.prompt.source.offset(),
                        )
                    })
                {
                    let view = self.media.store.as_ref().is_some_and(|s| {
                        matches!(s.state(&key), Some(ImageState::Poster(_)))
                            && !s.presentation(&key).failed()
                    });
                    if view {
                        &offer.actions.view
                    } else {
                        &offer.actions.open
                    }
                    .focus(window, cx);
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
    fn viewer_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ViewerAt::File {
            file,
            side: shown,
            from,
        }) = self.media.viewer.clone()
        else {
            return;
        };
        if shown != side && self.viewer_state(&file, side) != ImageState::Missing {
            self.media.stop_playback();
            self.media.viewer_focus.focus(window, cx);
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
        if matches!(self.media.viewer, Some(ViewerAt::Video(_))) {
            return self.movie_key(event, window, cx);
        }
        match event.keystroke.key.as_str() {
            "left" => self.viewer_side(Side::Left, window, cx),
            "right" => self.viewer_side(Side::Right, window, cx),
            // A focused button handles activation on key-up. The overlay traps Tab.
            "space" | "enter" if !self.media.viewer_focus.is_focused(window) => return false,
            "enter" => {
                if !event.is_held {
                    self.close_viewer(window, cx);
                }
            }
            "space" => self.playback_action(PlaybackAction::Toggle, window, cx),
            "." => self.playback_action(PlaybackAction::Step, window, cx),
            "r" => self.playback_action(PlaybackAction::Restart, window, cx),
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
        let configure = |overlay: crate::design::Overlay| {
            overlay
                .focus(&self.media.viewer_focus)
                .esc_handled_elsewhere()
                .on_dismiss(move |window, cx| close(&(), window, cx))
        };
        let (id, side) = match self.media.viewer.as_ref()? {
            ViewerAt::File { file, side, .. } => (file, *side),
            ViewerAt::Video(_) => return self.movie_viewer(window, cx),
            ViewerAt::Description(i) => {
                if let Some(pair) = self.media.store.as_ref()?.viewer_pair() {
                    let description = self.media.description.as_ref()?;
                    let pictures = pair.map(|index| {
                        let p = description.image(index).expect("pinned occurrence");
                        let image = self.media.picture_preview(index).ok_or_else(|| {
                            match self.media.image_state(index) {
                                Some(ImageState::Failed(why)) => why.to_string(),
                                Some(ImageState::Pending) => "Loading image…".into(),
                                _ => "Couldn’t decode this image.".into(),
                            }
                        });
                        (p.name(), image)
                    });
                    return Some(
                        configure(crate::design::picture_pair_overlay(pictures, self.skin()))
                            .into_any_element(),
                    );
                }
                let (Some(p), Some(picture)) = (
                    self.media.description.as_ref().and_then(|d| d.image(*i)),
                    self.media.picture_preview(*i),
                ) else {
                    self.media.viewer = None;
                    if let Some(store) = &mut self.media.store {
                        store.pin(None);
                    }
                    cx.notify();
                    return None;
                };
                let evidence = self.shown_kind() == crate::review_panels::ContextKind::Evidence;
                let title = self
                    .media
                    .description
                    .as_ref()?
                    .number(*i, evidence)
                    .map(|n| p.title(n));
                return Some(
                    crate::design::picture_overlay(
                        title.as_deref().unwrap_or_else(|| p.name()),
                        picture,
                        self.skin(),
                        configure,
                    )
                    .into_any_element(),
                );
            }
            ViewerAt::Artifact(epoch, i) => {
                let (epoch, i) = (*epoch, *i);
                let (Some(p), Some(picture)) = (
                    self.media
                        .artifact_media
                        .as_ref()
                        .filter(|m| m.epoch == epoch)
                        .and_then(|m| m.description.image(i)),
                    self.media.artifact_picture_preview(epoch, i),
                ) else {
                    self.media.viewer = None;
                    if let Some(store) = &mut self.media.store {
                        store.pin_artifact(None);
                    }
                    cx.notify();
                    return None;
                };
                return Some(
                    crate::design::picture_overlay(p.name(), picture, self.skin(), configure)
                        .into_any_element(),
                );
            }
        };
        let on_screen = self.viewport.as_ref().map(|v| v.borrow().file.clone());
        let snapshot = self.active.as_ref()?.snapshot.clone();
        let Some(file) = snapshot.file(id).filter(|file| {
            on_screen.as_ref() == Some(id)
                && candidate(&snapshot, file)
                && (is_local(&snapshot) || self.media.store.as_ref().is_some_and(|s| s.allowed(id)))
        }) else {
            // The file changed under the viewer, through the palette or a new revision.
            self.media.stop_playback();
            self.media.viewer = None;
            // The panel was still covered when this frame measured demand.
            cx.notify();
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
        let hints: &[(&str, &str)] = if both {
            &[("← →", "Before or after"), ("Esc", "Close")]
        } else {
            &[("Esc", "Close")]
        };
        let keys = key_hints_without_enter("viewer-keys", hints, skin, Ground::Raised);
        let mut label = a11y_label(shown, &path, &state);
        let body = match &state {
            ImageState::Ready(ready) if !matches!(ready.note(), PreviewNote::FirstFrame) => {
                return Some(
                    crate::design::StillViewer {
                        overlay: configure(media_overlay(
                            "image-viewer",
                            &path,
                            shown,
                            ready.note(),
                            skin,
                            window,
                        )),
                        surface: self.viewer_surface(ready, cx),
                        label,
                        footer: keys.into_any_element(),
                    }
                    .into_any_element(),
                );
            }
            ImageState::Ready(ready) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .p(SPACE_12)
                .rounded(RADIUS_MD)
                .bg(skin.ground(Ground::Base))
                .border_1()
                .border_color(skin.border)
                .child(self.viewer_surface(ready, cx))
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
                    && !unknown_path(file, side),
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
        let mut detail = match &state {
            ImageState::Ready(ready) => ready.note(),
            _ => PreviewNote::None,
        };
        let footer = if let ImageState::Ready(ready) = &state
            && is_local(&snapshot)
            && matches!(detail, PreviewNote::FirstFrame)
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
            } else if player.painted_still != Some(ready.image.id) {
                div().into_any_element()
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
            configure(media_overlay(
                "image-viewer",
                &path,
                shown,
                detail,
                skin,
                window,
            ))
            .child(
                div()
                    .id("viewer-image")
                    .role(Role::Image)
                    .aria_label(label)
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    .test_support(),
            )
            .footer(footer)
            .into_any_element(),
        )
    }
}
