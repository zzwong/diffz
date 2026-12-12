//! The 2-up compare shown in place of the diff rows for a changed image.
use super::*;
use crate::app::{Panel, Workbench};
use crate::design::{
    MEDIA_STACK_BELOW, MediaBody, SPACE_8, SPACE_12, SPACE_16, button, media_card, media_note,
    media_pair, note, reveal_media_bounds,
};
use crate::theme::Ground;
use diffz_core::domain::Snapshot;
use gpui_kit::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

const REDIRECT_NOTE: &str = "GitHub CLI may follow redirects to other hosts.";

fn load_images_button(path: &str, skin: crate::theme::Skin) -> crate::design::Button {
    button("load-github-images", "Load Images", skin)
        .on(Ground::Base)
        .a11y_label(format!("Load Images for {path}. {REDIRECT_NOTE}"))
}

impl Workbench {
    /// Both stacking and a late decode can move a card without changing focus.
    fn reveal_focused_card(&self, pair: Div, window: &mut Window, cx: &mut App) -> Div {
        let previous = window.use_keyed_state("image-compare-focus", cx, |_, _| Cell::new(None));
        let Some(side) = [Side::Left, Side::Right]
            .into_iter()
            .find(|side| self.media.card_focus(*side).is_focused(window))
        else {
            previous.read(cx).set(None);
            return pair;
        };
        let slot = self.media.cards[side as usize].clone();
        let scroll = self.media.compare_scroll.clone();
        pair.on_children_prepainted(move |slots, window, cx| {
            let Some(card) = slot.bounds() else { return };
            // Measure from Before. A wheel scroll moves both slots by the same amount.
            let top = window.pixel_snap(card.top() - slots[0].top());
            let layout = Some((side, top, card.size.height, scroll.bounds().size.height));
            if previous.read(cx).replace(layout) != layout {
                reveal_media_bounds(&scroll, card.dilate(SPACE_8), window);
            }
        })
    }

    /// The compare for the file on screen when it is a supported image, and
    /// `None` for every other file. Only local comparisons start without an action.
    pub(crate) fn image_compare(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // A reused tab stop can regain focus when a pending side finishes loading.
        // Keep that old focus from scrolling a different file to its After card.
        if std::mem::take(&mut self.media.reset_card_focus)
            && (self.media.before_focus.is_focused(window)
                || self.media.after_focus.is_focused(window))
        {
            self.diff_focus.focus(window, cx);
        }
        let (snapshot, file_id) = {
            let v = self.viewport.as_ref()?.borrow();
            (v.snapshot.clone(), v.file.clone())
        };
        let file = snapshot.file(&file_id)?;
        if !candidate(&snapshot, file) {
            return None;
        }
        let width = self.diff_pane_width(window);
        let compact = width < MEDIA_STACK_BELOW / 2.;
        let mode = if compact {
            file.mode_change()
                .map(|(old, new)| format!("Mode: {old} → {new}"))
        } else {
            file.mode_change_note()
        };
        let store = self.media.store_for(&snapshot);
        if snapshot.remote.is_some() && !store.allowed(&file_id) {
            store.select(&file_id);
            let generation = store.generation();
            let skin = self.skin();
            let consent = div()
                .size_full()
                .max_w(width)
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_start()
                .p(SPACE_16)
                .gap(SPACE_12)
                .bg(skin.base);
            // Two wide panels can leave less than a button's width. Do not
            // leave a tab stop behind a panel, even during a file-tree peek.
            if width < px(180.) || self.files_peek.shown() {
                return Some(
                    consent
                        .child(note(
                            "image-room",
                            "Close a panel to load images.",
                            skin,
                            Ground::Base,
                        ))
                        .into_any_element(),
                );
            }
            let visible = Rc::new(Cell::new(false));
            let disclosed = visible.clone();
            let load = load_images_button(&file.display_path(), skin)
                .focus_handle(&self.media.load_focus)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if disclosed.get()
                        && this.panel == Panel::None
                        && !this.files_peek.shown()
                        && let Some(store) = &mut this.media.store
                        && store.allow(generation, &file_id)
                    {
                        this.diff_focus.focus(window, cx);
                        cx.notify();
                    }
                }));
            return Some(
                consent
                    // A stack of source warnings can clip even a focused button.
                    // Keyboard activation and clicks require the same painted disclosure.
                    .on_children_prepainted(move |bounds, window, _| {
                        let mask = window.content_mask().bounds;
                        visible.set(bounds.iter().all(|b| b.intersect(&mask) == *b));
                    })
                    .id("image-consent")
                    .track_focus(&self.diff_focus)
                    .key_context("WorkbenchDiff")
                    .when_some(mode, |d, mode| {
                        d.child(media_note(Some(mode), skin, Ground::Base).flex_shrink_0())
                    })
                    .child(
                        note("image-redirects", REDIRECT_NOTE, skin, Ground::Base)
                            .debug_selector(|| "image-redirects".into())
                            .w_full()
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .id("image-load-action")
                            .flex_shrink_0()
                            .debug_selector(|| "load-images".into())
                            .child(load),
                    )
                    .into_any_element(),
            );
        }
        let paths = [side_path(file, Side::Left), side_path(file, Side::Right)];
        let jobs = store.show(&file_id);
        self.run_media_jobs(&snapshot, jobs, cx);
        let state = |side: Side| {
            self.media
                .store
                .as_ref()
                .and_then(|store| {
                    store.state(&ImageKey {
                        file: file_id.clone(),
                        side,
                    })
                })
                .cloned()
                .unwrap_or(ImageState::Pending)
        };
        let (before, after) = (state(Side::Left), state(Side::Right));
        let stacked = width < MEDIA_STACK_BELOW;
        let floating = self.inspector_visible && f32::from(window.viewport_size().width) < 1100.;
        // A floating panel also caps the pair at single-card width below.
        let compact_cards = snapshot.remote.is_some() && (compact || (stacked && floating));
        let tight = compact_cards
            && compact
            && [&before, &after]
                .iter()
                .any(|state| matches!(state, ImageState::Failed(_) | ImageState::Refused { .. }));
        let skin = self.skin();
        let card = |side: Side, state: &ImageState, cx: &mut Context<Self>| {
            let shown = media_side(side);
            let path = match side {
                Side::Left => &paths[0],
                Side::Right => &paths[1],
            };
            let body = match state {
                ImageState::Ready(ready) => MediaBody::Image {
                    image: ready.image.clone(),
                    preview: ready.preview,
                    note: ready.note(),
                },
                ImageState::Pending => MediaBody::Loading,
                other => MediaBody::Notice {
                    text: sentence(other, shown, path).unwrap_or_default().into(),
                    copy_path: (!matches!(other, ImageState::Missing) && !unknown_path(file, side))
                        .then(|| SharedString::from(path.clone())),
                },
            };
            let file = file_id.clone();
            media_card(("image-side", side as usize), shown, body, skin)
                .when(compact_cards, |card| card.compact())
                .a11y_label(a11y_label(shown, path, state))
                .focus_handle(self.media.card_focus(side))
                .measured_by(&self.media.cards[side as usize])
                .when_some(facts_line(state), |c, facts| c.facts(facts))
                .when_some(kind(state), |c, kind| c.kind(kind))
                .when(matches!(state, ImageState::Ready(_)), |c| {
                    c.on_open(cx.listener(move |this, _, window, cx| {
                        this.open_viewer(file.clone(), side, window, cx)
                    }))
                })
        };
        let mut lines = Vec::new();
        lines.extend(mode);
        let dimensions = dimension_change(&before, &after, compact);
        let bytes = byte_change(&before, &after);
        // The arrow row elides its trailing text. Keep the byte count out of
        // that row when the pane is too narrow to place the cards side by side.
        match (dimensions, bytes) {
            (Some(d), Some(b)) if !stacked => lines.push(format!("{d} · {b}")),
            (d, b) => lines.extend(d.into_iter().chain(b)),
        }
        let label = lines.join(" · ");
        let caption = div()
            .id("image-change")
            .flex()
            .flex_col()
            .when(!lines.is_empty(), |d| {
                d.role(Role::Status).aria_label(label)
            })
            // Reserve the caption even when only one side exists.
            .when(lines.is_empty(), |d| {
                d.child(media_note(None::<String>, skin, Ground::Base))
            })
            .children(lines.into_iter().map(|line| {
                media_note(Some(line.clone()), skin, Ground::Base).debug_selector(|| line)
            }));
        let before_card = card(Side::Left, &before, cx);
        let after_card = card(Side::Right, &after, cx);
        // With the context panel floating, keep stacked previews at single-card
        // width so widening the column doesn't push the second landscape below it.
        let pair = media_pair(before_card, after_card, stacked).when(stacked && floating, |pair| {
            pair.max_w(MEDIA_STACK_BELOW / 2. - SPACE_16 * 2.)
                .self_center()
        });
        Some(
            div()
                .id("image-compare")
                .track_focus(&self.diff_focus)
                .key_context("WorkbenchDiff")
                .size_full()
                .max_w(width)
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.media.compare_scroll)
                .bg(skin.base)
                .child(
                    div()
                        .p(if tight { SPACE_8 } else { SPACE_16 })
                        .flex()
                        .flex_col()
                        .gap(SPACE_12)
                        .child(caption)
                        .child(self.reveal_focused_card(pair, window, cx)),
                )
                .into_any_element(),
        )
    }

    /// The width the diff pane gets beside the panels that are open.
    pub(crate) fn diff_pane_width(&self, window: &Window) -> Pixels {
        // A floating panel covers just as much of the picture as a docked one.
        let files = if self.files_visible {
            self.files_width
        } else {
            0.
        };
        let inspector = if self.inspector_visible {
            self.overview_width
        } else {
            0.
        };
        (window.viewport_size().width - px(files + inspector)).max(px(0.))
    }

    pub(crate) fn run_media_jobs(
        &mut self,
        snapshot: &Arc<Snapshot>,
        jobs: Vec<Job>,
        cx: &mut Context<Self>,
    ) {
        for job in jobs {
            let slots = self.media.slots.clone();
            let services = self.services.clone();
            let snapshot = snapshot.clone();
            cx.spawn(async move |this, cx| {
                let work = job.clone();
                let outcome = cx
                    .background_spawn(async move {
                        slots.run(|| load(&*services, &snapshot, &work)).await
                    })
                    .await;
                let _ = this.update(cx, |app, cx| app.media_finished(job, outcome, cx));
            })
            .detach();
        }
    }

    fn media_finished(&mut self, job: Job, outcome: Outcome, cx: &mut Context<Self>) {
        let Some(snapshot) = self.active.as_ref().map(|a| a.snapshot.clone()) else {
            return;
        };
        let Some(store) = self
            .media
            .store
            .as_mut()
            .filter(|store| store.generation() == job.generation)
        else {
            return;
        };
        let next = store.finish(job.generation, &job.key, outcome);
        self.run_media_jobs(&snapshot, next, cx);
        cx.notify();
    }
}

#[core::prelude::v1::test]
fn load_action_names_the_file_and_discloses_redirects() {
    let button = load_images_button("portrait.png", crate::theme::Skin::new(true)).control(false);
    assert_eq!(button.a11y_role(), Some(Role::Button));
    let mut node = accesskit::Node::new(Role::Button);
    button.write_a11y_info(&mut node);
    assert_eq!(
        node.label(),
        Some("Load Images for portrait.png. GitHub CLI may follow redirects to other hosts.")
    );
}
