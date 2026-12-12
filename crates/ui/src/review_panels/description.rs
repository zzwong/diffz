use super::ContextKind;
use crate::{
    app::Workbench,
    design::{DescriptionImage, ImageMat, SPACE_8, description_text},
    media::{Description, ImageState, Occurrence, Part, ViewerAt, project},
    theme::Ground,
};
use diffz_core::review_details::description::{Access, Failure};
use gpui_kit::{prelude::*, *};
use std::sync::Arc;

impl Workbench {
    fn description_visible(&self) -> bool {
        !self.showing_home
            && self.inspector_visible
            && self.media.viewer.is_none()
            && self.shown_kind() == ContextKind::Description
    }

    pub(crate) fn prepare_description(&mut self, cx: &mut Context<Self>) {
        if !self.description_visible() {
            self.media.suspend_panel();
            return;
        }
        let Some(active) = &self.active else { return };
        let snapshot = active.snapshot.clone();
        if self.media.description.is_some()
            || snapshot.local.is_some()
            || !snapshot.remote.as_ref().is_some_and(|r| {
                r.provider.is_github()
                    && r.repository.host == "github.com"
                    && r.pr > 0
                    && r.compare.is_none()
                    && r.entire.is_none()
            })
            || snapshot
                .overview
                .description
                .as_ref()
                .is_none_or(|s| s.trim().is_empty())
        {
            return;
        }
        self.media.store_for(&snapshot);
        self.media.description = Some(Description::new(cx));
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

    pub(super) fn description_blocks(
        &self,
        description: &Description,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let generation = self
            .media
            .store
            .as_ref()
            .expect("description store")
            .generation();
        let mut column = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(SPACE_8);
        let mut eligible = Vec::new();
        for (i, part) in description.parts.iter().enumerate() {
            match part {
                Part::Text(text) => {
                    column = column.child(div().w_full().flex_shrink_0().child(description_text(
                        i,
                        text.clone(),
                        skin,
                    )))
                }
                Part::Image(p) => {
                    if p.allowed() {
                        eligible.push(i);
                    }
                    let mat = self.image_mat(i, p, &description.list.scroll);
                    let load = matches!(mat, ImageMat::Load(..));
                    let image = DescriptionImage {
                        index: i,
                        name: p.name(),
                        dimensions: p.picture.dimensions.or(p.natural),
                        mat,
                        focus: Some(&p.focus),
                        on: Ground::Surface,
                    };
                    let block = image.draw(
                        skin,
                        cx.listener(move |app, _, window, cx| {
                            if app.current_panel(generation) {
                                app.activate_picture(i, load, window, cx);
                            }
                        }),
                    );
                    column = column.child(description.list.item(("description-item", i), block));
                }
            }
        }
        if !self.description_visible() {
            return column.into_any_element();
        }
        // The scroll clip, not the preferred panel width or an estimated row
        // count, determines demand. Query after layout on every scroll frame.
        let previous = description.visible.clone();
        let this = cx.weak_entity();
        column
            .on_key_down(cx.listener(|app, event, window, _| {
                if let Some(d) = &mut app.media.description {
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
                    window.defer(cx, move |_, cx| {
                        let _ = this.update(cx, |app, cx| {
                            // A fitted viewer can open after prepaint but before delivery.
                            if app.current_panel(generation) {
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

    fn current_panel(&self, generation: u64) -> bool {
        self.description_visible()
            && self
                .media
                .store
                .as_ref()
                .is_some_and(|s| s.generation() == generation)
    }

    fn image_mat(&self, i: usize, image: &Occurrence, scroll: &ScrollHandle) -> ImageMat {
        match &image.access {
            Access::Blocked => ImageMat::Failed(Failure::Blocked.to_string()),
            Access::Load { host, .. } if !image.consent => {
                ImageMat::Load(host.clone(), scroll.clone())
            }
            _ => match self.media.image_state(i) {
                None | Some(ImageState::Pending) => ImageMat::Pending,
                Some(ImageState::Ready(r)) => {
                    ImageMat::Ready(r.image.clone(), r.facts.width, r.facts.height)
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
