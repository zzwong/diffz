//! Changed-file comparison. Only the selected pair participates in the extra modes.
use super::comparison::{Mode, PairId, eligible};
use super::*;
use crate::app::{Panel, Workbench};
use crate::design::{
    MEDIA_STACK_BELOW, MediaBody, SEGMENT_TRACK_HEIGHT, SPACE_8, SPACE_12, SPACE_16, Segment,
    SetPercent, Swipe, button, compact_pair_notices, comparison_mat, media_card, media_note,
    media_pair, note, segmented, slider, still_loading,
};
use crate::theme::Ground;
use diffz_core::domain::Snapshot;
use gpui_kit::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

const DISCLOSURE_WIDTH: Pixels = px(180.);
const REDIRECT_NOTE: &str = "GitHub CLI may follow redirects to other hosts.";

fn load_images_button(path: &str, skin: crate::theme::Skin) -> crate::design::Button {
    button("load-github-images", "Load Images", skin)
        .on(Ground::Base)
        .a11y_label(format!("Load Images for {path}. {REDIRECT_NOTE}"))
}

struct PairLayout {
    stacked: bool,
    floating: bool,
    compact: bool,
    compact_notice: bool,
    inset: Pixels,
}

impl PairLayout {
    fn compact_cards(&self) -> bool {
        self.compact || (self.stacked && self.floating)
    }

    fn caption(
        &self,
        mode_change: Option<String>,
        [before, after]: [&ImageState; 2],
        composite: bool,
        skin: crate::theme::Skin,
    ) -> Stateful<Div> {
        let mut lines = Vec::from_iter(mode_change);
        // The arrow row elides its trailing text. Keep the delta on a separate line when stacked.
        match (
            dimension_change(before, after, self.compact),
            byte_change(before, after),
        ) {
            (Some(d), Some(b)) if !self.stacked => lines.push(format!("{d} · {b}")),
            (d, b) => lines.extend(d.into_iter().chain(b)),
        }
        if composite {
            for (side, state) in [(MediaSide::Before, before), (MediaSide::After, after)] {
                if let (Some(facts), Some(kind)) = (facts_line(state), kind(state)) {
                    lines.push(format!("{}: {facts} · {kind}", side.label()));
                }
            }
        }
        div()
            .id("image-change")
            .flex()
            .flex_col()
            .min_w_0()
            .when(!lines.is_empty(), |d| {
                d.role(Role::Status).aria_label(lines.join(" · "))
            })
            // Keep the After mat in place when only one side exists.
            .when(lines.is_empty(), |d| {
                d.child(media_note(None::<String>, skin, Ground::Base))
            })
            .children(lines.into_iter().map(|line| {
                media_note(Some(line.clone()), skin, Ground::Base).debug_selector(|| line)
            }))
    }
}

impl Workbench {
    /// Reserve the comparison width before layout, independent of decode results.
    /// The separate Load Images prompt has its own disclosure minimum.
    pub(crate) fn shows_image_cards(&self) -> bool {
        let (Some(active), Some(viewport)) = (&self.active, &self.viewport) else {
            return false;
        };
        let file = &viewport.borrow().file;
        // Evidence already indexes the snapshot's image candidates by file ID.
        active.evidence_files.contains_key(file)
            && (is_local(&active.snapshot)
                || self
                    .media
                    .store
                    .as_ref()
                    .is_some_and(|store| store.allowed(file)))
    }

    fn comparison_foreground(&self) -> bool {
        !self.scoped()
            && self.panel == Panel::None
            && self.media.viewer.is_none()
            && !self.showing_home
            && !self.menu_open()
            && !self.files_peek.shown()
    }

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
            let layout = Some((side, top, card.size, scroll.bounds().size));
            if previous.read(cx).replace(layout) != layout {
                crate::design::reveal_media_bounds(&scroll, card.dilate(SPACE_8), window);
            }
        })
    }

    /// The compare for the file on screen when it is a supported image, and
    /// `None` for every other file. Only local comparisons start without an action.
    pub(crate) fn image_compare(
        &mut self,
        floating: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.scoped() {
            return None;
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
            let disclosed_snapshot = snapshot.clone();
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
            if width < DISCLOSURE_WIDTH || self.files_peek.shown() {
                self.media.interrupt_file_press();
                return Some(
                    consent
                        .px(SPACE_8)
                        .child(
                            note(
                                "image-room",
                                "Close a panel to load images.",
                                skin,
                                Ground::Base,
                            )
                            .debug_selector(|| "image-room".into()),
                        )
                        .into_any_element(),
                );
            }
            let visible = Rc::new(Cell::new(None::<Bounds<Pixels>>));
            let measured = visible.clone();
            let tip = crate::design::watch_tip(window, cx);
            let size = window.viewport_size();
            let painted = self.comparison_foreground();
            let press = self.media.file_press.clone();
            let cover = tip.clone();
            let disclosed = move |app: &Self, window: &Window| {
                painted
                    && app.comparison_foreground()
                    && window.viewport_size() == size
                    && visible
                        .get()
                        .is_some_and(|bounds| !tip.get().is_some_and(|t| t.intersects(&bounds)))
            };
            let keyboard = disclosed.clone();
            let pointer = disclosed.clone();
            let load = load_images_button(&file.display_path(), skin)
                .focus_handle(&self.media.load_focus)
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if this.media.file_press.accepts(event)
                        && disclosed(this, window)
                        && this
                            .active
                            .as_ref()
                            .is_some_and(|a| Arc::ptr_eq(&a.snapshot, &disclosed_snapshot))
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
                        let prompt = bounds
                            .iter()
                            .copied()
                            .reduce(|a, b| a.union(&b))
                            .filter(|b| b.intersect(&mask) == *b);
                        if !painted
                            || prompt.is_none_or(|b| cover.get().is_some_and(|t| t.intersects(&b)))
                        {
                            press.interrupt();
                        }
                        measured.set(prompt);
                    })
                    .id("image-consent")
                    .test_support()
                    .role(Role::Group)
                    .aria_label(format!("Image previews for {}", file.display_path()))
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
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |a, _, w, _| {
                                    if pointer(a, w) {
                                        a.media.file_press.pointer_down();
                                    } else {
                                        a.media.file_press.interrupt();
                                    }
                                }),
                            )
                            .on_key_down(cx.listener(move |a, event, w, _| {
                                if keyboard(a, w) {
                                    a.media.file_keys.arm(event, w);
                                    a.media.file_press.key_down(event);
                                }
                            }))
                            .flex_shrink_0()
                            .debug_selector(|| "load-images".into())
                            .child(load),
                    )
                    .into_any_element(),
            );
        }
        let jobs = store.show(&file_id);
        self.run_media_jobs(&snapshot, jobs, cx);
        let state = |side: Side| {
            self.media
                .store
                .as_ref()
                .and_then(|store| {
                    store.state(&ImageKey::File {
                        file: file_id.clone(),
                        side,
                    })
                })
                .cloned()
                .unwrap_or(ImageState::Pending)
        };
        let (before, after) = (state(Side::Left), state(Side::Right));
        let sides = [&before, &after];
        let tight = compact
            && sides.iter().any(|state| {
                matches!(
                    state,
                    ImageState::Failed(_)
                        | ImageState::Refused { .. }
                        | ImageState::DeviceRejected { .. }
                )
            });
        let inset = if tight { SPACE_8 } else { SPACE_16 };
        let stacked = width < MEDIA_STACK_BELOW;
        let layout = PairLayout {
            stacked,
            floating,
            compact,
            compact_notice: !stacked && compact_pair_notices(width - inset * 2.),
            inset,
        };
        let skin = self.skin();
        let availability = eligible(&before, &after);
        let store = self.media.store.as_mut()?;
        let pair = availability
            .is_ok()
            .then(|| PairId::current(store, &file_id))
            .flatten();
        let compare = &mut self.media.compare;
        if compare.pair != pair {
            compare.reset(store, pair);
        }
        let compare = &self.media.compare;
        // The dimension line explains unequal sizes when a floating panel leaves little room.
        // Missing and refused sides already have specific notices.
        let reason = match (sides, availability) {
            ([ImageState::Ready(a), ImageState::Ready(b)], Err(why))
                if !layout.compact_cards() || a.facts.full_size() == b.facts.full_size() =>
            {
                Some(why)
            }
            _ => None,
        };
        let reserve_picker = is_local(&snapshot)
            && sides
                .iter()
                .any(|s| matches!(s, ImageState::Pending | ImageState::Missing));
        let header = div()
            .flex()
            .flex_col()
            .px(layout.inset)
            .pt(layout.inset)
            .gap(SPACE_8)
            .flex_shrink_0()
            .when(availability.is_ok() || reserve_picker, |d| {
                // Reserve the picker row while decoding and for one-sided local files.
                d.child(
                    div()
                        .flex()
                        .items_start()
                        .min_h(SEGMENT_TRACK_HEIGHT)
                        .when(availability.is_ok(), |d| d.child(self.mode_picker(cx))),
                )
            })
            .when_some(reason, |d, why| {
                d.child(note("compare-why", why, skin, Ground::Base).debug_selector(|| why.into()))
            })
            .child(layout.caption(mode, sides, compare.mode != Mode::Pair, skin));
        let body = if let [ImageState::Ready(a), ImageState::Ready(b)] = sides
            && compare.mode != Mode::Pair
        {
            // Scope both pressed surfaces to this visit to the mode and pair.
            self.composite(a, b, file, cx)
                .id(("comparison-control", compare.epoch))
                .into_any_element()
        } else {
            self.side_by_side(file, sides, layout, window, cx)
                .into_any_element()
        };
        let pane = div()
            .id("image-compare")
            .test_support()
            .role(Role::Group)
            .aria_label(format!("Image comparison for {}", file.display_path()))
            .track_focus(&self.diff_focus)
            .key_context("WorkbenchDiff")
            .size_full()
            .min_w_0()
            .min_h_0()
            .max_w(width)
            .bg(skin.base)
            .flex()
            .flex_col()
            .child(header)
            .child(body);
        Some(pane.into_any_element())
    }

    fn side_by_side(
        &self,
        file: &FileChange,
        [before, after]: [&ImageState; 2],
        layout: PairLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let skin = self.skin();
        let painted = self.comparison_foreground();
        let visit = self.media.compare.epoch;
        let exposure = self.media.file_exposure;
        let selected = file.id.clone();
        let current = move |app: &Self, window: &Window| {
            painted
                && window.is_window_active()
                && app.comparison_foreground()
                && app.media.compare.epoch == visit
                && app.media.file_exposure == exposure
                && app
                    .viewport
                    .as_ref()
                    .is_some_and(|v| v.borrow().file == selected)
        };
        let card = |side: Side, state: &ImageState, cx: &mut Context<Self>| {
            let shown = media_side(side);
            let path = side_path(file, side);
            let body = match state {
                ImageState::Ready(ready) => MediaBody::Image {
                    image: ready.image.clone(),
                    preview: ready.preview,
                    note: ready.note(),
                },
                ImageState::Pending => MediaBody::Loading,
                other => MediaBody::Notice {
                    text: sentence(other, shown, &path).unwrap_or_default().into(),
                    copy_path: (!matches!(other, ImageState::Missing) && !unknown_path(file, side))
                        .then(|| SharedString::from(path.clone())),
                },
            };
            let copy = matches!(
                &body,
                MediaBody::Notice {
                    copy_path: Some(_),
                    ..
                }
            );
            let current = current.clone();
            let card = media_card(("image-side", side as usize), shown, body, skin)
                .when(
                    layout.compact_cards() || (copy && layout.compact_notice),
                    |card| card.compact(),
                )
                .a11y_label(a11y_label(shown, &path, state))
                .focus_handle(self.media.card_focus(side))
                .measured_by(&self.media.cards[side as usize])
                .in_scroll(&self.media.compare_scroll)
                .when_some(facts_line(state), |c, facts| c.facts(facts))
                .when_some(kind(state), |c, kind| c.kind(kind));
            let press = &self.media.copy_press[side as usize];
            if !painted || !copy {
                press.interrupt();
            }
            if let ImageState::Ready(ready) = state {
                let file = file.id.clone();
                let key = ImageKey::File {
                    file: file.clone(),
                    side,
                };
                let id = ready.image.id;
                let presentation = self.media.store.as_ref().unwrap().presentation(&key);
                card.presentation(presentation)
                    .on_open(cx.listener(move |this, _, window, cx| {
                        if current(this, window)
                            && this.media.store.as_ref().is_some_and(|store| {
                                store.ready(&key).is_some_and(|r| r.image.id == id)
                            })
                        {
                            this.open_viewer(file.clone(), side, window, cx)
                        }
                    }))
            } else if copy {
                let view = cx.weak_entity();
                card.guard_copy(press.clone(), move |window, cx| {
                    view.upgrade()
                        .is_some_and(|view| current(view.read(cx), window))
                })
            } else {
                card
            }
        };
        let pair = media_pair(
            card(Side::Left, before, cx),
            card(Side::Right, after, cx),
            layout.stacked,
        )
        .when(layout.stacked && layout.floating, |pair| {
            pair.max_w(MEDIA_STACK_BELOW / 2. - SPACE_16 * 2.)
                .self_center()
        });
        div()
            .id("comparison-cards")
            .debug_selector(|| "comparison-cards".into())
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.media.compare_scroll)
            .on_key_down(cx.listener(move |app, event, window, _| {
                if current(app, window) {
                    app.media.file_keys.arm(event, window);
                }
            }))
            .child(
                div()
                    // GPUI keeps a pending pointer click by ID. Even a brief
                    // modal must end the press on the old card.
                    .id(format!("comparison-visit-{visit}-{exposure}"))
                    .flex()
                    .flex_col()
                    .px(layout.inset)
                    .pt(SPACE_12)
                    .pb(layout.inset)
                    .child(self.reveal_focused_card(pair, window, cx)),
            )
    }

    fn mode_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let compare = &self.media.compare;
        let pick = cx.listener(|view, ix: &usize, window, cx| {
            view.media.compare.mode_focus.focus(window, cx);
            if view.media.compare.mode != Mode::ALL[*ix] {
                view.change_comparison(Mode::ALL[*ix], 50, cx);
            }
        });
        segmented("compare-modes", "Image comparison", self.skin())
            .on(Ground::Base)
            .wrap()
            .segments(Mode::ALL.map(|m| Segment::new(m.label())))
            .chosen(compare.mode as usize)
            .focus_handle(&compare.mode_focus)
            .on_pick(move |ix, w, c| pick(&ix, w, c))
    }

    fn composite(&self, a: &Ready, b: &Ready, file: &FileChange, cx: &mut Context<Self>) -> Div {
        let skin = self.skin();
        let state = &self.media.compare;
        let mode = state.mode;
        let t = state.percent;
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(SPACE_8)
            .p(SPACE_16);
        let mut swipe = None;
        if matches!(mode, Mode::Swipe | Mode::Onion) {
            let epoch = state.epoch;
            let update = cx.listener(move |view, percent: &u8, _, cx| {
                // Events can still arrive from the previous frame before a redraw.
                if view.media.compare.epoch == epoch {
                    view.change_comparison(mode, *percent, cx);
                }
            });
            let set: SetPercent = Rc::new(move |v, w, c| update(&v, w, c));
            let label = if mode == Mode::Swipe {
                swipe = Some(Swipe {
                    after: b.image.clone(),
                    divider: t,
                    focus: state.range_focus.clone(),
                    set: set.clone(),
                });
                "Before"
            } else {
                "After"
            };
            body = body.child(slider(
                "compare-percent",
                label,
                t,
                &state.range_focus,
                skin,
                Ground::Base,
                set,
            ));
        }
        if state.presentation.failed() {
            return body.child(crate::design::paint_notice(skin));
        }
        let mut label = format!(
            "{}: Before: {}, After: {}",
            mode.label(),
            side_path(file, Side::Left),
            side_path(file, Side::Right)
        );
        let image = match (mode, t) {
            (Mode::Swipe, _) | (Mode::Onion, 0) => a.image.clone(),
            (Mode::Onion, 100) => b.image.clone(),
            (Mode::Onion, _) => state
                .output()
                .map_or_else(|| a.image.clone(), |o| o.image.clone()),
            _ => {
                let Some(output) = state.output() else {
                    return if state.pending() {
                        body.child(still_loading(
                            "comparing",
                            "Comparing images…",
                            skin,
                            Ground::Base,
                        ))
                    } else {
                        body.child(note(
                            "compare-limit",
                            if state.memory_limited {
                                "The comparison exceeds the image memory limit."
                            } else {
                                "Comparison unavailable."
                            },
                            skin,
                            Ground::Base,
                        ))
                    };
                };
                if mode == Mode::Difference {
                    let count = pixels::summary(output.changed, a.facts.pixels());
                    label.push_str(&format!(", {count}"));
                    body = body.child(note(
                        "changed-pixels",
                        format!("{count} · White marks changes."),
                        skin,
                        Ground::Base,
                    ));
                }
                output.image.clone()
            }
        };
        if mode == Mode::Onion {
            // Keep the mat and slider still as each replacement arrives.
            let status = state.onion_status();
            label.push_str(&format!(". {status}"));
            body = body.child(
                media_note(Some(status.clone()), skin, Ground::Base)
                    .flex_shrink_0()
                    .debug_selector(|| status),
            );
        }
        body.child(comparison_mat(
            image,
            a.preview,
            label,
            swipe,
            skin,
            state.presentation.clone(),
        ))
    }

    pub(crate) fn has_disclosure_room(&self, window: &Window) -> bool {
        self.diff_pane_width(window) >= DISCLOSURE_WIDTH
    }

    /// The width the diff pane gets beside the panels that are open.
    pub(crate) fn diff_pane_width(&self, window: &Window) -> Pixels {
        if let Some(display) = &self.scope.display {
            let files = if display.files {
                crate::app::scope::files_width(window)
            } else {
                0.
            };
            return (window.viewport_size().width - px(files)).max(px(0.));
        }
        // A floating panel covers just as much of the picture as a docked one.
        let files = if self.files_visible {
            self.files_width
        } else {
            0.
        };
        let inset = if self.floating_inspector(window) {
            px(0.)
        } else {
            crate::design::reader_inset(self.files_visible)
        };
        let panel = if let Some(width) = self.review_dock(window) {
            width
        } else if self.inspector_visible && !self.inline_lenses(window) {
            self.inspector_width(window)
        } else {
            px(0.)
        };
        (window.viewport_size().width - px(files) - inset - panel).max(px(0.))
    }

    pub(crate) fn run_media_jobs(
        &mut self,
        snapshot: &Arc<Snapshot>,
        jobs: Vec<Job>,
        cx: &mut Context<Self>,
    ) {
        // A hidden window might not paint again. Drain its retired atlas keys
        // outside the window update, then check the original approval once per tick.
        if let Some(key) = self.media.store.as_mut().and_then(MediaStore::video_check) {
            let epoch = self.media.description_epoch;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(RETIRE_INTERVAL).await;
                let _ = this.update(cx, |app, cx| {
                    if app.media.description_epoch != epoch {
                        return;
                    }
                    let Some(active) = &app.active else { return };
                    let snapshot = active.snapshot.clone();
                    for image in app.media.take_retired() {
                        cx.drop_image(image, None);
                    }
                    let Some(store) = &mut app.media.store else {
                        return;
                    };
                    let jobs = store.resume_video(&key);
                    app.run_media_jobs(&snapshot, jobs, cx);
                    cx.notify();
                });
            })
            .detach();
        }
        for job in jobs {
            let slots = self.media.slots.clone();
            let read = self.media.read(&job.key);
            let video = self
                .media
                .store
                .as_mut()
                .and_then(|store| store.take_video(&job.key));
            let services = self.services.clone();
            let snapshot = snapshot.clone();
            cx.spawn(async move |this, cx| {
                let work = job.clone();
                let outcome = cx
                    .background_spawn(async move {
                        slots
                            .run(|| match &work.key {
                                ImageKey::File { .. } => load(&*services, &snapshot, &work),
                                ImageKey::Video(..) => match video {
                                    Some(load) => load.run(&*services, &snapshot, &work),
                                    None => Outcome::Cancelled,
                                },
                                ImageKey::Description(_) | ImageKey::Artifact(..) => match read {
                                    Some(read) => read.run(&*services, &snapshot, &work),
                                    None => Outcome::Failed("Image unavailable.".into()),
                                },
                            })
                            .await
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
            // A cancelled poster can release the last charge blocking a
            // displaced picture in the replacement review.
            if matches!(job.key, ImageKey::Video(..)) {
                drop(outcome);
                cx.notify();
            }
            return;
        };
        let compare = &mut self.media.compare;
        let next = store.finish_with_reclaim(job.generation, &job.key, outcome, |store, bytes| {
            if compare.pending() {
                compare.make_room(store, bytes);
            }
        });
        if let ImageKey::Description(i) = job.key
            && let Some(ImageState::Ready(ready)) = store.state(&job.key)
            && let Some(Part::Image(image)) = self
                .media
                .description
                .as_mut()
                .and_then(|d| d.parts.get_mut(i))
        {
            image
                .natural
                .get_or_insert((ready.facts.width, ready.facts.height));
        }
        if let ImageKey::Artifact(epoch, i) = job.key
            && let Some(ImageState::Ready(ready)) = store.state(&job.key)
            && let Some(artifact) = self
                .media
                .artifact_media
                .as_mut()
                .filter(|a| a.epoch == epoch)
            && let Some(Part::Image(image)) = artifact.description.parts.get_mut(i)
        {
            image
                .natural
                .get_or_insert((ready.facts.width, ready.facts.height));
        }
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
