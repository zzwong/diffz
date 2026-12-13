use super::{ContextKind, PanelList};
use crate::{
    app::Workbench,
    design::{
        DescriptionImage, ImageMat, PosterAction, PosterCard, SPACE_8, Shown, description_text,
        description_video,
    },
    media::{
        Description, ImageKey, ImageState, Occurrence, Part, Section, ViewerAt,
        projects_description,
    },
    theme::Ground,
};
use diffz_core::review_details::description::{Access, Failure};
use gpui_kit::{prelude::*, *};
use std::sync::Arc;

/// Only the active pull request can supply a destination, including offline.
struct ReviewUrl(String);

impl ReviewUrl {
    fn current(app: &Workbench) -> Option<Self> {
        let snapshot = &app.active.as_ref()?.snapshot;
        let target = snapshot.remote.as_ref()?;
        let repo = &target.repository;
        let segment = |s: &str| {
            !matches!(s, "" | "." | "..")
                && s.len() <= 100
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        if !projects_description(snapshot) || !segment(&repo.owner) || !segment(&repo.name) {
            return None;
        }
        let rules = app.services.provider(&target.provider)?;
        Some(Self(rules.reopen_address(target)))
    }

    fn open(self, cx: &mut App) {
        #[cfg(test)]
        cx.global::<crate::media::OpenedReviews>()
            .0
            .borrow_mut()
            .push(self.0);
        #[cfg(not(test))]
        cx.open_url(&self.0);
    }
}

impl Workbench {
    fn showing_description(&self) -> bool {
        !self.scoped()
            && self.active.is_some()
            && !self.showing_home
            && self.inspector_visible
            && matches!(
                self.shown_kind(),
                ContextKind::Description | ContextKind::Evidence
            )
    }

    fn description_foreground(&self, window: &Window) -> bool {
        self.showing_description()
            && self.panel == crate::app::Panel::None
            && !self.context_menu
            && self.media.viewer.is_none()
            && window.is_window_active()
            && window.is_visible()
            && !self.files_cover_overview(window)
    }

    pub(crate) fn prepare_description(&mut self, window: &Window, cx: &mut Context<Self>) {
        let foreground = self.description_foreground(window);
        if (!foreground || self.shown_kind() != ContextKind::Description)
            && let Some(active) = &self.active
        {
            active.description_list.reveal.take();
        }
        if !foreground {
            self.media.suspend_description();
            // Projection supplies the menu count without scheduling a read.
            if !self.showing_description() && !self.context_menu {
                return;
            }
        }
        let Some(active) = &self.active else { return };
        let snapshot = active.snapshot.clone();
        if self.media.description.is_some() || !projects_description(&snapshot) {
            return;
        }
        self.media.store_for(&snapshot);
        self.media.description = Some(Description::new());
        let projection =
            self.media
                .project_description(snapshot.clone(), self.services.clone(), cx);
        let epoch = self.media.description_epoch;
        cx.spawn(async move |this, cx| {
            let parts = projection.await;
            let _ = this.update(cx, |app, cx| {
                if app
                    .active
                    .as_ref()
                    .is_some_and(|a| Arc::ptr_eq(&a.snapshot, &snapshot))
                    && app.media.description_epoch == epoch
                    && let Some(d) = &mut app.media.description
                {
                    d.install(parts, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The epoch identifies the projection. Exposure distinguishes visits to the
    /// same panel, including a modal opened and closed between two frames.
    fn description_frame(&self, window: &Window) -> Option<(u64, u64)> {
        if !self.description_foreground(window) {
            return None;
        }
        Some((
            self.media.description_epoch,
            self.media.description.as_ref()?.exposure,
        ))
    }

    pub(super) fn description_blocks(
        &self,
        description: &Description,
        list: &PanelList,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        // A dismissal can run earlier in the same event. Check what was
        // painted as well as what is in front when the event arrives.
        let frame = self.description_frame(window);
        // Earlier pictures can finish after the jump. Follow only this visit
        // to the linked occurrence, until the reader takes over scrolling.
        let reveal = list.reveal.take().filter(|(focus, exposure)| {
            frame.is_some()
                && *exposure == description.exposure
                && window.focused(cx).is_some_and(|current| *focus == current)
        });
        let shown = |focus: &FocusHandle| {
            if frame.is_some() && list.keyboard_focus(focus, window) {
                Shown::Focus
            } else {
                Shown::Live
            }
        };
        let current = move |app: &Self, window: &Window| {
            frame.is_some() && app.description_frame(window) == frame
        };
        let press = |focus: &FocusHandle| {
            let handle = focus.clone();
            cx.listener(move |app, _: &MouseDownEvent, window, _| {
                if current(app, window)
                    && let Some(d) = &mut app.media.description
                {
                    d.press(&handle);
                }
            })
        };
        let accepted =
            move |app: &mut Self, event: &ClickEvent, window: &Window, focus: &FocusHandle| {
                current(app, window)
                    && app
                        .media
                        .description
                        .as_mut()
                        .is_some_and(|d| d.accepts(event, focus))
            };
        let mut column = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(SPACE_8);
        let mut eligible = Vec::new();
        let mut videos = Vec::new();
        let evidence = self.shown_kind() == ContextKind::Evidence;
        let indices = description.pictures.as_deref().unwrap_or_default();
        let parts = description
            .parts
            .iter()
            .enumerate()
            .filter(|(i, _)| !evidence || indices.contains(i));
        for (i, part) in parts {
            match part {
                Part::Prose(sections) => {
                    let mut group = div()
                        .id(("description-group", i))
                        .w_full()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(SPACE_8);
                    for (index, section) in sections.iter().enumerate() {
                        group = match section {
                            Section::Text(text) => {
                                group.child(div().w_full().flex_shrink_0().child(description_text(
                                    index,
                                    text.clone(),
                                    skin,
                                )))
                            }
                            Section::Video {
                                offset,
                                name,
                                poster: Some(offer),
                                ..
                            } => {
                                let epoch = self.media.description_epoch;
                                let key = ImageKey::Video(epoch, *offset);
                                let anchor = crate::design::AnchorSlot::new();
                                videos.push((anchor.clone(), key));
                                let card = self
                                    .poster_card(name, offer, list, frame, cx)
                                    .relative()
                                    .child(anchor.probe())
                                    .test_support();
                                group.child(
                                    list.item(("description-video", *offset), card)
                                        .guarded_by_child(),
                                )
                            }
                            Section::Video {
                                offset,
                                name,
                                focus,
                                poster: None,
                                press: exposure,
                            } => {
                                let handle = focus.clone();
                                let click = cx.listener(move |app, event, window, cx| {
                                    if accepted(app, event, window, &handle)
                                        && let Some(url) = ReviewUrl::current(app)
                                    {
                                        handle.focus(window, cx);
                                        url.open(cx);
                                    }
                                });
                                let card = description_video(
                                    *offset,
                                    name,
                                    (focus, shown(focus)),
                                    &list.scroll,
                                    skin,
                                    exposure.clone(),
                                    click,
                                )
                                .on_mouse_down(MouseButton::Left, press(focus))
                                .test_support();
                                group.child(
                                    list.item(("description-video", *offset), card)
                                        .guarded_by_child(),
                                )
                            }
                        };
                    }
                    column = column.child(group);
                }
                Part::Image(p) => {
                    let mat = self.image_mat(i, p, &list.scroll);
                    let number = description.number(i, evidence);
                    let title = number
                        .map(|n| p.title(n))
                        .unwrap_or_else(|| p.name().to_owned());
                    let identity = number.map(|n| match p.picture.caption {
                        Some(side) => format!("{n}. {side}"),
                        None => format!("Image {n}"),
                    });
                    let texture = match &mat {
                        ImageMat::Ready(picture) => Some(picture.image.id),
                        _ => None,
                    };
                    let ready = texture.is_some();
                    let pair = if evidence && ready {
                        self.media.approved_pair(i)
                    } else {
                        None
                    };
                    let paired = pair.map(|_| format!("Before and After · {title}"));
                    let load = matches!(mat, ImageMat::Load(..));
                    let image = DescriptionImage {
                        index: i,
                        name: paired.as_deref().unwrap_or(&title),
                        identity: identity.as_deref(),
                        dimensions: p.picture.dimensions.or(p.natural),
                        host: match &p.access {
                            Access::Load { host, .. } => Some(host),
                            _ => None,
                        },
                        mat,
                        focus: Some(&p.focus),
                        shown: shown(&p.focus),
                        on: if evidence {
                            Ground::Raised
                        } else {
                            Ground::Surface
                        },
                    };
                    let handle = p.focus.clone();
                    let click = cx.listener(move |app, event, window, cx| {
                        if accepted(app, event, window, &handle)
                            && texture.is_none_or(|id| {
                                matches!(app.media.image_state(i), Some(ImageState::Ready(r)) if r.image.id == id)
                            })
                        {
                            app.activate_picture(i, load, pair, window, cx);
                        }
                    });
                    let mut block = image
                        .draw(skin, click)
                        .on_mouse_down(MouseButton::Left, press(&p.focus));
                    if p.allowed() {
                        let mat = crate::design::AnchorSlot::new();
                        block = block.relative().child(mat.probe());
                        eligible.push((mat, i));
                    }
                    let requested = reveal.as_ref().is_some_and(|(f, _)| f == &p.focus);
                    // A new texture at the same occurrence must not inherit a
                    // pending click from the previous one.
                    let block = match texture {
                        Some(id) => block.id(("picture-texture", id.0)).into_any_element(),
                        None => block.into_any_element(),
                    };
                    let item = list
                        .item(("description-item", i), block)
                        .destination(&p.focus, requested);
                    // An Evidence pair can read its partner. Keep the guard even
                    // while approval is pending. An unpaired opener only pins memory.
                    let item = if ready && evidence && description.pair(i).is_some() {
                        item.focus_list_when_hidden()
                    } else {
                        item.guarded_by_child()
                    };
                    column = if evidence {
                        column.child(self.evidence_card(description, i, title, list, item, cx))
                    } else {
                        column.child(item)
                    };
                }
            }
        }
        list.reveal.set(reveal);
        if frame.is_none() {
            return column.into_any_element();
        }
        // The scroll clip, not the preferred panel width or an estimated row
        // count, determines demand. Query after layout on every scroll frame.
        // Space can free up without moving a single mat.
        let previous = description.visible.clone();
        let retry = self.media.store.as_ref().is_some_and(|store| {
            previous.iter().any(|&i| {
                let key = ImageKey::Description(i);
                store.state(&key).is_none() || store.can_retry(&key)
            })
        });
        let previous_videos = description.visible_videos.clone();
        // Resuming onto an empty viewport still replaces the covered contents.
        let resuming = self
            .media
            .store
            .as_ref()
            .is_some_and(|s| s.has_suspended_media());
        let scroll = list.scroll.clone();
        let this = cx.weak_entity();
        column
            .on_key_down(cx.listener(move |app, event, window, _| {
                if current(app, window)
                    && let Some(d) = &mut app.media.description
                    && d.action_focused(window)
                {
                    d.keys.arm(event, window);
                }
            }))
            .on_children_prepainted(move |_, window, cx| {
                let clip = window.content_mask().bounds;
                let visible: Vec<_> = eligible
                    .iter()
                    .filter_map(|(mat, i)| mat.bounds()?.intersects(&clip).then_some(*i))
                    .collect();
                let visible_videos: Vec<_> = videos
                    .iter()
                    .filter(|(anchor, _)| anchor.bounds().is_some_and(|b| b.intersects(&clip)))
                    .map(|(_, key)| key.clone())
                    .collect();
                let pictures_changed = previous != visible || retry;
                let videos_changed = resuming || previous_videos != visible_videos;
                if pictures_changed || videos_changed {
                    let this = this.clone();
                    let scroll = scroll.clone();
                    let offset = scroll.offset();
                    window.defer(cx, move |window, cx| {
                        let _ = this.update(cx, |app, cx| {
                            if current(app, window) {
                                // A clipped activation can reveal a card before an older
                                // scroll measurement runs. Keep the newer exposure.
                                if videos_changed && scroll.offset() == offset {
                                    app.media.description.as_mut().unwrap().visible_videos =
                                        visible_videos.clone();
                                    app.media
                                        .store
                                        .as_mut()
                                        .unwrap()
                                        .visible_videos(visible_videos);
                                }
                                let jobs = if pictures_changed {
                                    app.media.panel_jobs(visible)
                                } else {
                                    vec![]
                                };
                                let snapshot = app.active.as_ref().unwrap().snapshot.clone();
                                app.run_media_jobs(&snapshot, jobs, cx);
                                cx.notify();
                            }
                        });
                    });
                }
            })
            .into_any_element()
    }

    // A local opener needs its own focus identity, not the previous paint's
    // disclosure geometry. Esc and the next press can precede panel repaint.
    pub(crate) fn open_focused_movie(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(event.keystroke.key.as_str(), "enter" | "space")
            || event.keystroke.modifiers.modified()
            || !self.description_foreground(w)
            || self.shown_kind() != ContextKind::Description
        {
            return false;
        }
        let Some(offer) = self
            .media
            .description
            .as_ref()
            .and_then(|d| d.posters().find(|o| o.actions.view.is_focused(w)))
        else {
            return false;
        };
        let source = offer.prompt.source.clone();
        let key = ImageKey::Video(self.media.description_epoch, source.offset());
        if !event.is_held
            && !w.default_prevented()
            && let Some(ImageState::Poster(p)) =
                self.media.store.as_ref().and_then(|s| s.state(&key))
        {
            self.open_movie(&source, p.image.id, w, cx);
        }
        w.prevent_default();
        true
    }

    fn poster_card(
        &self,
        name: &str,
        offer: &crate::media::PosterOffer,
        list: &PanelList,
        frame: Option<(u64, u64)>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let current = move |app: &Self, window: &Window| {
            frame.is_some()
                && app.description_frame(window) == frame
                && app.shown_kind() == ContextKind::Description
        };
        let press = cx.listener(move |app, handle: &FocusHandle, w, _| {
            if current(app, w)
                && let Some(d) = &mut app.media.description
            {
                d.press(handle);
            }
        });
        let prompt = offer.prompt.clone();
        let load = offer.actions.load.clone();
        let open = offer.actions.open.clone();
        let view = offer.actions.view.clone();
        let mat = self
            .media
            .store
            .as_ref()
            .unwrap()
            .poster(self.media.description_epoch, &offer.prompt);
        let poster = match &mat {
            crate::design::PosterMat::Ready {
                image,
                duration: Some(_),
                ..
            } => Some(image.id),
            _ => None,
        };
        let click = cx.listener(
            move |app, (action, event): &(PosterAction, ClickEvent), w, cx| {
                let handle = match action {
                    PosterAction::Load => &load,
                    PosterAction::Open => &open,
                    PosterAction::View => &view,
                };
                if !current(app, w)
                    || !app
                        .media
                        .description
                        .as_mut()
                        .is_some_and(|d| d.accepts(event, handle))
                {
                    return;
                }
                let Some(url) = ReviewUrl::current(app) else {
                    return;
                };
                match action {
                    PosterAction::View => {
                        if let Some(id) = poster {
                            app.open_movie(&prompt.source, id, w, cx);
                        }
                    }
                    PosterAction::Open => {
                        open.focus(w, cx);
                        url.open(cx);
                    }
                    PosterAction::Load => {
                        open.focus(w, cx);
                        app.load_poster(&prompt, cx);
                    }
                }
            },
        );
        PosterCard {
            offset: offer.prompt.source.offset(),
            number: offer.prompt.source.number(),
            name,
            actions: &offer.actions,
            mat,
        }
        .draw(
            &list.scroll,
            self.skin(),
            press,
            move |action, event, w, cx| click(&(action, event.clone()), w, cx),
        )
    }

    fn load_poster(
        &mut self,
        prompt: &diffz_core::review_details::description::VideoPrompt,
        cx: &mut Context<Self>,
    ) {
        let Some(snapshot) = self.active.as_ref().map(|a| a.snapshot.clone()) else {
            return;
        };
        let epoch = self.media.description_epoch;
        let Some(description) = &self.media.description else {
            return;
        };
        let Some(offer) = description.posters().find(|o| &o.prompt == prompt) else {
            return;
        };
        let source = &offer.prompt.source;
        if source.address(&snapshot).is_none()
            || !description
                .visible_videos
                .contains(&ImageKey::Video(epoch, source.offset()))
        {
            return;
        }
        let jobs = self
            .media
            .store
            .as_mut()
            .unwrap()
            .approve_video(epoch, source, prompt.clone());
        self.run_media_jobs(&snapshot, jobs, cx);
        cx.notify();
    }

    fn image_mat(&self, i: usize, image: &Occurrence, scroll: &ScrollHandle) -> ImageMat {
        match &image.access {
            Access::Blocked => ImageMat::Failed(Failure::Blocked.to_string()),
            Access::Load { .. } if !image.consent => {
                ImageMat::Load(scroll.clone(), image.press.clone())
            }
            _ => match self.media.image_state(i) {
                None | Some(ImageState::Pending) => ImageMat::Pending,
                Some(ImageState::Ready(_)) => {
                    ImageMat::Ready(self.media.picture_preview(i).expect("ready occurrence"))
                }
                Some(ImageState::Failed(reason)) => ImageMat::Failed(reason.to_string()),
                _ => ImageMat::Failed("Couldn’t decode this image.".into()),
            },
        }
    }

    fn activate_picture(
        &mut self,
        i: usize,
        load: bool,
        painted_pair: Option<[usize; 2]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scoped() {
            return;
        }
        if load {
            if let Some(Part::Image(p)) = self
                .media
                .description
                .as_mut()
                .and_then(|d| d.parts.get_mut(i))
                && matches!(p.access, Access::Load { .. })
            {
                p.consent = true;
                p.focus.focus(window, cx);
            }
        } else if matches!(self.media.image_state(i), Some(ImageState::Ready(_))) {
            let pair = self
                .media
                .approved_pair(i)
                .filter(|_| self.shown_kind() == ContextKind::Evidence);
            // Never turn a single-picture press into a partner request on release.
            if pair != painted_pair {
                return;
            }
            let store = self.media.store.as_mut().unwrap();
            if let Some(pair) = pair {
                let jobs = store.pin_pair(pair);
                let snapshot = self.active.as_ref().unwrap().snapshot.clone();
                self.run_media_jobs(&snapshot, jobs, cx);
            } else {
                store.pin(Some(i));
            }
            self.media.suspend_panel();
            self.media.viewer = Some(ViewerAt::Description(i));
            self.media.viewer_focus.focus(window, cx);
        }
        cx.notify();
    }
}
