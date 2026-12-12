use super::{ContextKind, PanelList};
use crate::{
    app::Workbench,
    design::{DescriptionImage, ImageMat, SPACE_8, description_text, description_video},
    media::{
        Description, ImageState, Occurrence, Part, Section, ViewerAt, project, projects_description,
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
        self.active.is_some()
            && !self.showing_home
            && self.inspector_visible
            && self.shown_kind() == ContextKind::Description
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
        if !self.description_foreground(window) {
            self.media.suspend_panel();
            // A covered panel still draws guarded prose; projection does no I/O.
            if !self.showing_description() {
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
        let services = self.services.clone();
        cx.spawn(async move |this, cx| {
            let current = snapshot.clone();
            let parts = cx
                .background_spawn(async move { project(&snapshot, &*services) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app
                    .active
                    .as_ref()
                    .is_some_and(|a| Arc::ptr_eq(&a.snapshot, &current))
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
        for (i, part) in description.parts.iter().enumerate() {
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
                                focus,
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
                                    focus,
                                    &list.scroll,
                                    skin,
                                    exposure.clone(),
                                    click,
                                )
                                .on_mouse_down(MouseButton::Left, press(focus))
                                .test_support();
                                group.child(list.item(("description-video", *offset), card))
                            }
                        };
                    }
                    column = column.child(group);
                }
                Part::Image(p) => {
                    if p.allowed() {
                        eligible.push(i);
                    }
                    let mat = self.image_mat(i, p, &list.scroll);
                    let load = matches!(mat, ImageMat::Load(..));
                    let image = DescriptionImage {
                        index: i,
                        name: p.name(),
                        dimensions: p.picture.dimensions.or(p.natural),
                        host: match &p.access {
                            Access::Load { host, .. } => Some(host),
                            _ => None,
                        },
                        mat,
                        focus: Some(&p.focus),
                        on: Ground::Surface,
                    };
                    let handle = p.focus.clone();
                    let click = cx.listener(move |app, event, window, cx| {
                        if accepted(app, event, window, &handle) {
                            app.activate_picture(i, load, window, cx);
                        }
                    });
                    let block = image
                        .draw(skin, click)
                        .on_mouse_down(MouseButton::Left, press(&p.focus));
                    column = column.child(list.item(("description-item", i), block));
                }
            }
        }
        if frame.is_none() {
            return column.into_any_element();
        }
        // The scroll clip, not the preferred panel width or an estimated row
        // count, determines demand. Query after layout on every scroll frame.
        let previous = description.visible.clone();
        let this = cx.weak_entity();
        column
            .on_key_down(cx.listener(move |app, event, window, _| {
                if current(app, window)
                    && let Some(d) = &mut app.media.description
                {
                    d.keys.arm(event, window);
                }
            }))
            .on_children_prepainted(move |bounds, window, cx| {
                let clip = window.content_mask().bounds;
                let visible: Vec<_> = eligible
                    .iter()
                    .copied()
                    .filter(|&i| bounds[i].intersects(&clip))
                    .collect();
                if previous != visible {
                    let this = this.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = this.update(cx, |app, cx| {
                            if current(app, window) {
                                let jobs = app.media.panel_jobs(visible);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            self.media.store.as_mut().unwrap().pin(Some(i));
            self.media.suspend_panel();
            self.media.viewer = Some(ViewerAt::Description(i));
            self.media.viewer_focus.focus(window, cx);
        }
        cx.notify();
    }
}
