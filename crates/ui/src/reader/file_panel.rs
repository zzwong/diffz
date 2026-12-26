use super::*;
use crate::app::PanelWidths;

const DOCK_WIDTH: f32 = 1100.;
const MIN_FILES: f32 = 180.;
const MIN_OVERVIEW: f32 = 280.;

impl PanelResizeState {
    pub(super) fn width_at(&self, x: f32) -> f32 {
        let delta = x - self.start_x;
        self.start_width + if self.left { delta } else { -delta }
    }

    fn apply_preview(&self, widths: &mut PanelWidths) {
        if self.last_x != self.start_x {
            widths.adjust(self.left, self.start_width, self.preview_width);
        }
    }
}

impl PanelWidths {
    pub(crate) fn initial_files(window: &Window, preferred: f32) -> f32 {
        // At 640 px leave two thirds for source. Share additional room
        // equally until Files reaches its normal width.
        let width = f32::from(window.viewport_size().width);
        (640. / 3. + (width - 640.) / 2.)
            .floor()
            .clamp(MIN_FILES, preferred)
    }

    fn adjust(&mut self, left: bool, start: f32, width: f32) {
        // A step against a limit must not replace a wider preference.
        if width == start {
            return;
        }
        if left {
            self.files = width;
            self.files_resized = true;
        } else {
            self.overview = width;
        }
    }
}

impl Workbench {
    /// Use the same space as the inspector while writing. The prepared
    /// review still gets the full sheet for its provider-specific disclosures.
    pub(crate) fn review_dock(&self, window: &Window) -> Option<Pixels> {
        if self.review_preview.is_some() {
            return None;
        }
        self.review_dock_space(window)
    }

    pub(crate) fn review_dock_space(&self, window: &Window) -> Option<Pixels> {
        let width = f32::from(window.viewport_size().width);
        let files = if self.files_visible {
            self.files_width
        } else {
            0.
        };
        let dock = self.overview_width;
        (self.panel == Panel::Preview
            && !self.showing_home
            && !self.scoped()
            && width >= DOCK_WIDTH
            && width - files - dock >= 410.)
            .then(|| self.inspector_width(window))
    }

    pub(crate) fn floating_inspector(&self, window: &Window) -> bool {
        !self.scoped()
            && self.inspector_visible
            && f32::from(window.viewport_size().width) < DOCK_WIDTH
    }

    pub(crate) fn inline_lenses(&self, window: &Window) -> bool {
        self.floating_inspector(window)
            && self.lenses.open
            && self.shown_kind() == crate::review_panels::ContextKind::Lenses
    }

    /// Resolve both panels before placing the diff, even on the first frame
    /// with comparison controls. A peek fits around the inspector, not vice versa.
    pub(crate) fn layout_panels(&mut self, window: &mut Window) -> bool {
        // Resolve the same preferences before and after a stationary release,
        // even if the window changed size since the last drag sample.
        let mut widths = self.preferred_widths;
        if let Some(state) = &self.resizing_panel {
            state.apply_preview(&mut widths);
        }
        if !self.scoped() {
            let sizes = self.panel_widths(window, widths, None);
            self.files_width = sizes.files;
            self.overview_width = sizes.overview;
        }
        if let Some(view) = self.displayed_viewport()
            && !self.rich_active()
            && !view.borrow().rows.is_empty()
        {
            let mut v = view.borrow_mut();
            let split = self.preferred_split()
                && f32::from(self.diff_pane_width(window))
                    >= 2. * v.minimum_lane_width(false, window) + 1.;
            if v.split != split {
                v.fit_split(split);
                drop(v);
                self.clear_marker_hint();
            }
        }
        self.floating_inspector(window)
    }

    fn panel_widths(
        &self,
        window: &mut Window,
        mut sizes: PanelWidths,
        adjustment: Option<(bool, f32)>,
    ) -> PanelWidths {
        let width = f32::from(window.viewport_size().width);
        if self.files_visible && !sizes.files_resized && sizes.files == PanelWidths::DEFAULT_FILES {
            sizes.files = PanelWidths::initial_files(window, sizes.files);
        }
        let reserve_both = width >= DOCK_WIDTH || self.shows_image_cards();
        let fit = |desired: f32, minimum: f32, other: Option<f32>| {
            let reserved = other.filter(|_| reserve_both).map_or(0., |w| w + 6.);
            let limit = (width - reserved - 326.).min(width * 0.45).max(minimum);
            desired.clamp(minimum, limit)
        };
        // Reserve the inspector minimum first, then give it what's left of
        // the shared space. Neither limit depends on the previous frame.
        if self.files_visible {
            sizes.files = fit(
                sizes.files,
                MIN_FILES,
                self.inspector_visible.then_some(MIN_OVERVIEW),
            );
        }
        if self.inspector_visible {
            sizes.overview = fit(
                sizes.overview,
                MIN_OVERVIEW,
                self.files_visible.then_some(sizes.files),
            );
        }
        if !self.files_visible && self.files_peek.shown() {
            sizes.files = fit(
                sizes.files,
                MIN_FILES,
                self.inspector_visible.then_some(sizes.overview),
            );
        }
        // A divider must stop at the other panel, even if it could shrink further.
        if let Some((left, desired)) = adjustment {
            if left {
                // Subtracting the fitted inspector can round the limit one
                // float below the Files width that already fits.
                let limit = fit(
                    width,
                    MIN_FILES,
                    self.inspector_visible.then_some(sizes.overview),
                );
                sizes.files = desired.clamp(MIN_FILES, limit.max(sizes.files));
            } else {
                sizes.overview = fit(
                    desired,
                    MIN_OVERVIEW,
                    self.files_visible.then_some(sizes.files),
                );
            }
        }
        // A floating inspector can cover the same space as a docked one.
        // Fit the source lane on adjustments too, so a step against its limit
        // cannot replace a wider preference with an unreachable width.
        if self.files_visible
            && self.inspector_visible
            && !self.rich_active()
            && let Some(view) = &self.viewport
            && !view.borrow().rows.is_empty()
        {
            let available = width - view.borrow().minimum_lane_width(true, window);
            sizes.files = sizes.files.min(available - sizes.overview).max(MIN_FILES);
            sizes.overview = sizes
                .overview
                .min(available - sizes.files)
                .max(MIN_OVERVIEW);
        }
        sizes
    }

    pub(crate) fn files_cover_overview(&self, window: &Window) -> bool {
        !self.files_visible
            && self.files_peek.shown()
            && self.files_width + self.overview_width > f32::from(window.viewport_size().width)
    }

    fn fitted_width(&self, left: bool, desired: f32, window: &mut Window) -> f32 {
        let sizes = self.panel_widths(window, self.preferred_widths, Some((left, desired)));
        if left { sizes.files } else { sizes.overview }
    }

    fn resize_panel(&mut self, left: bool, start: f32, desired: f32, window: &mut Window) {
        let width = self.fitted_width(left, desired, window);
        self.preferred_widths.adjust(left, start, width);
        self.layout_panels(window);
    }

    fn commit_preview(&mut self, state: PanelResizeState, window: &mut Window) {
        state.apply_preview(&mut self.preferred_widths);
        self.layout_panels(window);
    }

    fn collapse_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files_visible = false;
        self.reset_files_peek();
        self.diff_focus.focus(window, cx);
        self.schedule_view_save(cx);
    }

    pub(super) fn move_divider(
        &mut self,
        e: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let x = f32::from(e.position.x);
        self.files_peek.clear_edge_block(x);
        if let Some(state) = take_interrupted_resize(&mut self.resizing_panel, e.pressed_button) {
            // A release outside the window or over an overlay can miss us.
            // Neither the re-entry point nor the time away belongs to the drag.
            if state.left
                && should_collapse_files(
                    state.last_x,
                    state.width_at(state.last_x),
                    state.velocity_x,
                )
            {
                self.collapse_files(window, cx);
            } else {
                self.commit_preview(state, window);
            }
            cx.notify();
            return;
        }
        if let Some(mut state) = self.resizing_panel.take() {
            let now = std::time::Instant::now();
            let elapsed = now.saturating_duration_since(state.last_sample);
            state.velocity_x = if elapsed.is_zero() {
                0.
            } else {
                (x - state.last_x) / elapsed.as_secs_f32()
            };
            if x != state.last_x {
                state.preview_width = self.fitted_width(state.left, state.width_at(x), window);
                state.last_x = x;
            }
            state.last_sample = now;
            self.resizing_panel = Some(state);
            cx.notify();
        }
    }

    pub(super) fn release_divider(
        &mut self,
        e: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.resizing_panel.take() else {
            return;
        };
        let x = f32::from(e.position.x);
        let desired = state.width_at(x);
        let velocity_x = effective_resize_velocity(state.velocity_x, state.last_sample.elapsed());
        if state.left && should_collapse_files(x, desired, velocity_x) {
            self.collapse_files(window, cx);
        } else if x == state.last_x {
            self.commit_preview(state, window);
        } else if x != state.start_x {
            self.resize_panel(state.left, state.start_width, desired, window);
        }
        cx.notify();
    }

    /// The pointer entered or left the left-edge zone.
    pub(super) fn files_peek_edge(
        &mut self,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dwell, close) = self.files_peek.hover_edge(hovered);
        self.files_peek_dwell = dwell.then(|| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(FILES_PEEK_DWELL_MS))
                    .await;
                let _ = this.update(cx, Self::files_peek_dwelled);
            })
        });
        self.files_peek_hovered(close, window, cx);
    }
    pub(super) fn files_peek_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files_peek_dwell = None;
        let close = self.files_peek.pointer_left();
        self.files_peek_hovered(close, window, cx);
    }
    /// A pointer that left the window and came back gets no fresh hover from gpui: the
    /// exit leaves its last position behind, so the region still counts as hovered
    /// there. A move inside the region stands in for the entry that never arrives.
    pub(super) fn files_peek_edge_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.files_peek.edge_hovered {
            self.files_peek_edge(true, window, cx);
        }
    }
    pub(super) fn files_peek_panel_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.files_peek.panel_hovered {
            let close = self.files_peek.hover_panel(true);
            self.files_peek_hovered(close, window, cx);
        }
    }
    fn files_peek_dwelled(&mut self, cx: &mut Context<Self>) {
        self.files_peek_dwell = None;
        // A pointer holding a selection, a scrollbar, or a panel edge is on its way
        // somewhere else and only passes the zone.
        let gesturing = self.drag_start.is_some()
            || self.resizing_panel.is_some()
            || self.scrollbar_drag
            || self.horizontal_drag;
        if gesturing || !self.files_peek.dwell_elapsed(self.files_visible) {
            return;
        }
        cx.notify();
    }
    /// Called from the peek hover handlers with the "a close is due" answer.
    pub(crate) fn files_peek_hovered(
        &mut self,
        close: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files_peek_close = close.then(|| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(FILES_PEEK_GRACE_MS))
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if !this.files_peek.expire() {
                        return;
                    }
                    let filter = this.filter_input.read(cx).focus_handle(cx);
                    if this.browser.focus.contains_focused(window, cx)
                        || filter.contains_focused(window, cx)
                    {
                        this.diff_focus.focus(window, cx);
                    }
                    cx.notify();
                });
            })
        });
        cx.notify();
    }
    pub(crate) fn reset_files_peek(&mut self) {
        self.files_peek.reset();
        self.files_peek_close = None;
        self.files_peek_dwell = None;
    }
    pub(crate) fn panel_divider(&self, left: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let skin = self.skin();
        let active = self
            .resizing_panel
            .as_ref()
            .is_some_and(|state| state.left == left);
        let (id, name, focus) = if left {
            ("resize-files", "File tree width", &self.files_resize_focus)
        } else {
            (
                "resize-overview",
                "Context panel width",
                &self.overview_resize_focus,
            )
        };
        crate::design::panel_splitter(id, name, focus, skin, left)
            .absolute()
            .top_0()
            .bottom_0()
            .when(left, |s| s.left(px(self.files_width - 3.)))
            .when(!left, |s| s.right(px(self.overview_width - 3.)))
            .on_key_down(cx.listener(move |a, e: &KeyDownEvent, w, cx| {
                let Some(step) = crate::design::splitter_step(&e.keystroke.key) else {
                    return;
                };
                if let Some(state) = a.resizing_panel.take() {
                    a.commit_preview(state, w);
                }
                let start = if left {
                    a.files_width
                } else {
                    a.overview_width
                };
                let delta = f32::from(step);
                let desired = if left { start + delta } else { start - delta };
                a.resize_panel(left, start, desired, w);
                cx.stop_propagation();
                cx.notify();
            }))
            .when(active, |s| s.bg(skin.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |a, e: &MouseDownEvent, w, cx| {
                    if left {
                        a.files_resize_focus.focus(w, cx);
                    } else {
                        a.overview_resize_focus.focus(w, cx);
                    }
                    let x = f32::from(e.position.x);
                    let start_width = if left {
                        a.files_width
                    } else {
                        a.overview_width
                    };
                    a.resizing_panel = Some(PanelResizeState {
                        left,
                        start_x: x,
                        start_width,
                        last_x: x,
                        preview_width: start_width,
                        last_sample: std::time::Instant::now(),
                        velocity_x: 0.,
                    });
                    a.drag_start = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }
}
