use crate::{
    app::{Panel, PanelResizeState, Workbench},
    commands::{self, Command},
    design::{ButtonStyle, NoticeTone, PICKER_WIDTH, SPACE_8, SPACE_12, SPACE_20, button, notice},
    theme::{Ground, Skin},
    viewport::ContextRequest,
};
use diffz_core::{domain::*, lens::Mark, provider::OpenRequest};
use gpui_kit::component::StyledExt;
use gpui_kit::{prelude::*, *};

mod command_handlers;
mod file_panel;
mod files_peek;
mod inline;
mod render;

pub use files_peek::FilesPeek;

/// Shared only by the source and overlay built in one render. The overlay inspector
/// covers part of the canvas but does not change the width used for shaping text.
#[derive(Clone, Default)]
struct LinePlacement {
    pane: crate::design::AnchorSlot,
    row: crate::design::AnchorSlot,
    span: std::ops::Range<Pixels>,
}

impl LinePlacement {
    fn report_pane(&self, mut bounds: Bounds<Pixels>) {
        // Retained panel widths can push the canvas past the window on resize.
        bounds.origin.x = self.span.start;
        bounds.size.width = self.span.end - self.span.start;
        self.pane.report(bounds);
    }
}

const FILES_EDGE_X: f32 = 24.;
const FILES_COLLAPSE_WIDTH: f32 = 150.;
const FILES_COLLAPSE_VELOCITY: f32 = -900.;
/// The pointer crosses a few titlebar pixels that belong to neither region on its way
/// from the toggle to the panel, so a leave has to wait before it closes the peek.
const FILES_PEEK_GRACE_MS: u64 = 200;
const FILES_PEEK_EDGE_PX: f32 = 8.;
/// Tiled windows put another window immediately left of this edge, so the pointer
/// crosses the zone on its way out. Only a pointer that rests there means the panel.
const FILES_PEEK_DWELL_MS: u64 = 100;

fn should_collapse_files(pointer_x: f32, raw_desired_width: f32, velocity_x: f32) -> bool {
    pointer_x <= FILES_EDGE_X
        || (raw_desired_width <= FILES_COLLAPSE_WIDTH && velocity_x <= FILES_COLLAPSE_VELOCITY)
}

fn effective_resize_velocity(velocity_x: f32, sample_age: std::time::Duration) -> f32 {
    if sample_age <= std::time::Duration::from_millis(100) {
        velocity_x
    } else {
        0.
    }
}

fn take_interrupted_resize(
    resizing_panel: &mut Option<PanelResizeState>,
    pressed_button: Option<MouseButton>,
) -> Option<PanelResizeState> {
    resizing_panel.take_if(|_| pressed_button != Some(MouseButton::Left))
}

fn adjacent_file_index(index: usize, len: usize, forward: bool) -> Option<usize> {
    if index >= len {
        return None;
    }
    if forward {
        index.checked_add(1).filter(|next| *next < len)
    } else {
        index.checked_sub(1)
    }
}

impl Workbench {
    fn select_adjacent(&mut self, index: usize, forward: bool, cx: &mut Context<Self>) -> FileId {
        let files = &self.tree().visible_files;
        let file = files[index].clone();
        let neighbor = adjacent_file_index(index, files.len(), forward);
        self.select_with_lookahead(file.clone(), neighbor, forward, cx);
        file
    }

    /// Select the next or previous visible file at its first hunk, as `]` and `[` do.
    /// Returns false when there is no current file or no file in that direction.
    pub(crate) fn step_file(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(viewport) = self.displayed_viewport() else {
            return false;
        };
        let files = &self.tree().visible_files;
        let current = viewport.borrow().file.clone();
        // Filtering can leave the reader outside the list. Re-enter only on a navigation key.
        let next = match files.iter().position(|id| id == &current) {
            Some(at) => adjacent_file_index(at, files.len(), forward),
            None if forward => (!files.is_empty()).then_some(0),
            None => files.len().checked_sub(1),
        };
        let Some(index) = next else {
            return false;
        };
        let next = self.select_adjacent(index, forward, cx);
        self.tree_mut().reveal(&next);
        if let Some(v) = self.displayed_viewport() {
            v.borrow_mut().jump_first_hunk();
        }
        true
    }
    /// Jump from a clicked moved line to the other end of its block. Matching the clicked
    /// side and line keeps an intra-file move going to the opposite end instead of toggling
    /// whichever end the lens last showed.
    fn jump_move_end_from(
        &mut self,
        file: &FileId,
        side: Side,
        line: u32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((index, reverse)) = self
            .lens_reports
            .iter()
            .find(|r| r.spec.id == "moves")
            .and_then(|r| {
                r.marks.iter().enumerate().find_map(|(i, mark)| {
                    let Mark::Move(from, to, len) = mark else {
                        return None;
                    };
                    let covers = |p: &SourcePoint| {
                        p.file == *file
                            && p.side == side
                            && line >= p.line
                            && line < p.line.saturating_add(*len)
                    };
                    if covers(from) {
                        Some((i, false))
                    } else if covers(to) {
                        Some((i, true))
                    } else {
                        None
                    }
                })
            })
        else {
            return false;
        };
        self.lenses.page = "moves";
        self.lenses.reverse = reverse;
        self.select_result(index, false, None, cx);
        self.sync_fold_info();
        true
    }
    /// Move between changed files after scrolling reaches an edge; both rich and source
    /// views use this helper. Positive `direction` advances.
    pub(crate) fn turn_file(&mut self, direction: i8, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.displayed_viewport().map(|v| v.borrow().file.clone());
        let Some(at) = self
            .tree()
            .visible_files
            .iter()
            .position(|id| Some(id) == current.as_ref())
        else {
            return;
        };
        let next = adjacent_file_index(at, self.tree().visible_files.len(), direction > 0);
        let Some(next) = next else {
            self.reader_status("End of the changed-file list".into());
            return;
        };
        self.select_adjacent(next, direction > 0, cx);
        if let Some(v) = self.displayed_viewport() {
            v.borrow_mut().jump_edge(direction < 0);
        }
        self.diff_focus.focus(window, cx);
        self.reader_status(format!(
            "File {} of {}",
            next + 1,
            self.tree().visible_files.len()
        ));
    }
    /// Supply the wheel movement and whether the view is at a content boundary
    /// before deciding whether edge scrolling should begin.
    pub(crate) fn edge_of(delta_y: f32, at_start: bool, at_end: bool) -> i8 {
        if delta_y < 0. && at_start {
            -1
        } else if delta_y > 0. && at_end {
            1
        } else {
            0
        }
    }

    pub(crate) fn expand_context(&mut self, request: ContextRequest, cx: &mut Context<Self>) {
        if self.scoped() || self.context_busy {
            return;
        }
        let Some(viewport) = self.viewport.clone() else {
            return;
        };
        let v = viewport.borrow();
        let Some((hunk, old, new, count)) = v.context_plan(request) else {
            self.status = "There is no additional hidden context in that direction".into();
            cx.notify();
            return;
        };
        let Some(target) = v.snapshot.remote.clone() else {
            self.status = "Context expansion needs a saved hosted review; standalone patches have no omitted source".into();
            cx.notify();
            return;
        };
        let Some(file) = v.snapshot.file(&v.file) else {
            return;
        };
        let Some((old_path, new_path)) = file
            .old_path
            .as_ref()
            .zip(file.new_path.as_ref())
            .and_then(|(a, b)| Some((a.utf8().ok()?.to_owned(), b.utf8().ok()?.to_owned())))
        else {
            return;
        };
        drop(v);
        self.context_busy = true;
        self.status = format!(
            "Fetching {} of context pinned to the revision…",
            diffz_core::plural::count(count as usize, "line", "lines")
        );
        let services = self.services.clone();
        // A new load, or cancelling one, cancels this token and stops the reads.
        let cancel = self.open_cancel.clone();
        let stopped = cancel.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let left = services.source_lines(
                        &target,
                        &old_path,
                        &target.comparison_base,
                        old,
                        count,
                        cancel.clone(),
                    )?;
                    let right = services.source_lines(
                        &target,
                        &new_path,
                        &target.head,
                        new,
                        count,
                        cancel,
                    )?;
                    if left != right {
                        return Err(diffz_core::provider::ServiceError::from(
                            "The skipped source text differs between revisions, so no context lines were inserted.",
                        ));
                    }
                    Ok(right)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.context_busy = false;
                // The load or cancellation that stopped the reads has its own status.
                if stopped.cancelled()
                    || !this
                        .viewport
                        .as_ref()
                        .is_some_and(|v| std::rc::Rc::ptr_eq(v, &viewport))
                {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(lines) => {
                        let count = lines.len();
                        viewport.borrow_mut().insert_context(
                            hunk,
                            request.above(),
                            old,
                            new,
                            lines,
                        );
                        this.status = format!(
                            "Added {} · the extra context does not accept comments or draft selections",
                            diffz_core::plural::count(count, "unchanged line", "unchanged lines")
                        );
                    }
                    Err(e) => this.status = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn source_control(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.scoped() {
            return div()
                .id("scope-viewport")
                .role(Role::Document)
                .track_focus(&self.diff_focus)
                .key_context("WorkbenchDiff")
                .tab_stop(true)
                .aria_label("Read-only comparison. Use arrows to navigate and Shift to extend.");
        }
        let marker = self
            .viewport
            .as_ref()
            .filter(|v| v.borrow().marker_visible() && !self.files_peek.shown())
            .and_then(|v| v.borrow().marker_label());
        let owner = cx.entity().downgrade();
        let control = div().id("source-viewport")
            .role(Role::Document)
            .track_focus(&self.diff_focus)
            .key_context("WorkbenchDiff SourceLines")
            .tab_stop(true)
            .on_action(cx.listener(|a, _: &commands::NextMarker, w, c| a.command(Command::NextMarker,w,c)))
            .on_action(cx.listener(|a, _: &commands::PreviousMarker, w, c| a.command(Command::PreviousMarker,w,c)))
            .aria_label("Diff viewer. Use arrows to navigate, Shift to extend, and C to comment on a selected line. M and Shift+M move between marked lines.")
            .aria_keyshortcuts("M Shift+M");
        if self.panel != Panel::None || self.context_menu || self.media.viewer.is_some() {
            return control;
        }
        control.when_some(marker, |d, label| {
            d.aria_description(format!("{label} Press Enter to open."))
                .aria_keyshortcuts("M Shift+M Enter")
                .on_a11y_action(accesskit::Action::Click, move |_, w, c| {
                    let _ = owner.update(c, |a, c| {
                        if a.panel == Panel::None
                            && !a.context_menu
                            && !a.showing_home
                            && a.media.viewer.is_none()
                            && !a.rich_active()
                        {
                            a.diff_focus.focus(w, c);
                            a.open_marker(w, c);
                        }
                    });
                })
        })
    }

    fn reader(
        &mut self,
        placement: Option<LinePlacement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(v) = self.displayed_viewport() else {
            if self.active.is_none()
                && !self.showing_home
                && let Some(excerpt) = &self.saved_excerpt
            {
                return self.saved_lines(excerpt, false);
            }
            let empty = match &self.scope.display {
                Some(display)
                    if display.from == display.to
                        && matches!(display.choice, diffz_core::scope::ReviewScope::Since(_)) =>
                {
                    Some("No changes since your last review.")
                }
                Some(_) => Some(
                    "These trees have the same contents. Choose another range or return to Everything.",
                ),
                // An empty patch does not establish equal trees or an empty history.
                None if self.open_failure.is_none() => self.active.as_ref().and_then(|a| {
                    let snapshot = &a.snapshot;
                    if !snapshot.patch.files.is_empty() {
                        None
                    } else if crate::app::scope::github_pr(snapshot) {
                        Some("This pull request shows no changed files. Open Review Scope to check its history.")
                    } else if crate::app::scope::local_compare(snapshot) {
                        Some("Git showed no changed files. Open Review Scope to check local history.")
                    } else {
                        None
                    }
                }),
                None => None,
            };
            if let Some(text) = empty {
                return div()
                    .track_focus(&self.diff_focus)
                    .tab_stop(true)
                    .key_context("WorkbenchDiff")
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::design::empty(
                        "scope-empty",
                        text,
                        self.skin(),
                        Ground::Base,
                    ))
                    .into_any_element();
            }
            if let Some(failure) = &self.open_failure {
                return self.open_failure_body(
                    failure.request.clone(),
                    failure.message.clone(),
                    cx,
                );
            }
            return div()
                .track_focus(&self.diff_focus)
                .v_flex()
                .size_full()
                .p(SPACE_20)
                .gap(SPACE_12)
                .child("diffz")
                .child("Open a source, or begin with the long Markdown fixture.")
                .child(
                    div().h_flex().child(
                        button("demo", "Open Markdown Fixture", self.skin())
                            .style(ButtonStyle::Primary)
                            .on(Ground::Base)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open(OpenRequest::Fixture("F01".into()), false, cx)
                            })),
                    ),
                )
                .into_any_element();
        };
        {
            let mut view = v.borrow_mut();
            view.pull = self.gesture.pull();
            view.marker_focus = self.diff_focus.is_focused(window) && self.panel == Panel::None;
            view.marker_width = Some(self.diff_pane_width(window));
        }
        let source = self.line_context.as_ref().map(|s| s.end.clone());
        let owner = cx.entity().downgrade();
        let annotations = self.annotations.clone();
        let measure = v.clone();
        let paint = v.clone();
        let skin = self.skin();
        let note = {
            let v = v.borrow();
            v.snapshot.file(&v.file).and_then(|file| {
                if v.scoped {
                    let text = file.empty_note_with_binary(
                        "Binary file changed. Previews are off in read-only comparisons.",
                    )?;
                    return Some((text, None));
                }
                let text = crate::media::note_for(&v.snapshot, file)?;
                let width = crate::media::github_image_path(&v.snapshot, file)
                    .then(|| self.diff_pane_width(window));
                Some((text, width))
            })
        };
        // A first draft or a late report must not change where source wraps.
        let source_width =
            (!self.scoped() && self.inspector_visible && !v.borrow().rows.is_empty())
                .then(|| self.diff_pane_width(window));
        self.source_control(cx)
            .cursor(v.borrow().hover_cursor)
            .relative()
            .size_full()
            .when_some(source_width, |d, width| d.max_w(width))
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    if let Some(v) = this.displayed_viewport() {
                        let mut v = v.borrow_mut();
                        v.hovered = None;
                        v.hover_cursor = CursorStyle::Arrow;
                    }
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.wheel(event, crate::scrolling::ScrollTarget::Source, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if this.panel != Panel::None || this.context_menu || this.media.viewer.is_some()
                    {
                        return;
                    }
                    this.clear_marker_hint();
                    this.diff_focus.focus(window, cx);
                    let expansion = this
                        .displayed_viewport()
                        .and_then(|v| v.borrow_mut().context_hit(event.position));
                    if let Some(request) = expansion {
                        this.expand_context(request, cx);
                        return;
                    }
                    if let Some(v) = this.displayed_viewport() {
                        let mut v = v.borrow_mut();
                        let plus = v.comment_plus_hit(event.position);
                        let moved = v.moved_at(event.position);
                        let comment = plus.or_else(|| {
                            moved
                                .is_none()
                                .then(|| v.comment_hit(event.position))
                                .flatten()
                        });
                        if let Some(point) = comment {
                            if !this.keep_marker_selection(&v, &point) {
                                v.selection = Some(SourceSelection {
                                    start: point.clone(),
                                    end: point,
                                });
                            }
                            // The plus is a draft action even inside a conversation range.
                            let marker = v.selected_marker();
                            drop(v);
                            if marker {
                                this.open_marker(window, cx);
                            } else {
                                this.new_draft(window, cx);
                                // Esc returns to the clicked line even before typing
                                // creates a draft marker.
                                if this.panel == Panel::Line {
                                    this.composer.from_gutter = true;
                                }
                            }
                        } else if let Some((side, line)) = moved {
                            let file = v.file.clone();
                            drop(v);
                            if !this.jump_move_end_from(&file, side, line, cx)
                                && let Some(v) = this.displayed_viewport()
                            {
                                v.borrow_mut().select_at(event.position);
                            }
                        } else if let Some(point) = v.line_number_hit(event.position, window) {
                            v.select_source_line(point);
                            this.drag_start = None;
                        } else if let Some(f) = v.hit_horizontal_scrollbar(event.position) {
                            this.horizontal_drag = true;
                            v.horizontal = f * v.max_horizontal;
                        } else if let Some(f) = v.hit_scrollbar(event.position) {
                            this.scrollbar_drag = true;
                            v.jump_fraction(f);
                        } else {
                            this.drag_start = v.select_at(event.position);
                        }
                    }
                    this.sync_cleared_folds();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if this.scoped() {
                        return;
                    }
                    let Some(v) = &this.viewport else {
                        return;
                    };
                    let mut v = v.borrow_mut();
                    let Some(point) = v.line_number_hit(event.position, window) else {
                        return;
                    };
                    let rules = v
                        .snapshot
                        .remote
                        .as_ref()
                        .and_then(|t| this.services.provider(&t.provider));
                    match diffz_core::source_link::source_link(
                        &v.snapshot,
                        &point,
                        rules.as_deref(),
                    ) {
                        Ok(link) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(link));
                            this.status = format!(
                                "Copied source link · {}",
                                point.side.span(point.line, point.line)
                            );
                        }
                        Err(e) => this.status = e,
                    }
                    v.select_source_line(point);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some(v) = this.displayed_viewport() {
                    let mut v = v.borrow_mut();
                    let hovered = v.hit(event.position);
                    let cursor = if v.comment_plus_hit(event.position).is_some()
                        || v.moved_at(event.position).is_some()
                        || v.comment_hit(event.position).is_some()
                        || v.context_hover(event.position)
                        || v.line_number_hit(event.position, window).is_some()
                    {
                        CursorStyle::PointingHand
                    } else if v.hit_scrollbar(event.position).is_some()
                        || v.hit_horizontal_scrollbar(event.position).is_some()
                    {
                        if event.pressed_button == Some(MouseButton::Left) {
                            CursorStyle::ClosedHand
                        } else {
                            CursorStyle::OpenHand
                        }
                    } else if hovered.is_some() {
                        CursorStyle::IBeam
                    } else {
                        CursorStyle::Arrow
                    };
                    if hovered != v.hovered || cursor != v.hover_cursor {
                        v.hovered = hovered;
                        v.hover_cursor = cursor;
                        cx.notify();
                    }
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    this.drag_start = None;
                    this.scrollbar_drag = false;
                    this.horizontal_drag = false;
                    return;
                }

                if let Some(v) = this.displayed_viewport() {
                    let mut v = v.borrow_mut();
                    if this.horizontal_drag {
                        if let Some(f) = v.hit_horizontal_scrollbar(event.position) {
                            v.horizontal = f * v.max_horizontal;
                        }
                    } else if this.scrollbar_drag {
                        if let Some(f) = v.hit_scrollbar(event.position) {
                            v.jump_fraction(f);
                        }
                    } else if let Some(start) = &this.drag_start {
                        if let Some(end) = v.hit(event.position) {
                            if end.side == start.side {
                                v.selection = Some(SourceSelection {
                                    start: start.clone(),
                                    end,
                                });
                            }
                        } else if let Some(frame) = &v.last {
                            let delta = if event.position.y < frame.bounds.top() {
                                -25.0
                            } else if event.position.y > frame.bounds.bottom() {
                                25.0
                            } else {
                                0.0
                            };
                            v.scroll(0.0, delta);
                        }
                    }
                }
                if this.drag_start.is_some() || this.scrollbar_drag || this.horizontal_drag {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.drag_start = None;
                    this.scrollbar_drag = false;
                    this.horizontal_drag = false;
                    this.schedule_view_save(cx);
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let mut view = measure.borrow_mut();
                        let visible = view.marker_visible();
                        let frame = view.frame(bounds, window);
                        // The document's accessible action is built before prepaint.
                        if visible != view.marker_visible() {
                            window.on_next_frame(|window, _| window.refresh());
                        }
                        if let Some(target) = placement {
                            target.report_pane(frame.bounds);
                            if let Some(source) = &source
                                && let Some(bounds) = view.source_row_bounds(&frame, source)
                            {
                                target.row.report(bounds);
                            }
                        }
                        let cards = view.inline_reviews(&frame, &annotations);
                        drop(view);
                        let elements =
                            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                                cards
                                    .into_iter()
                                    .map(|card| {
                                        let bounds = card.bounds;
                                        let mut element = inline::card(card, owner.clone(), skin);
                                        element.layout_as_root(
                                            size(
                                                bounds.size.width.into(),
                                                bounds.size.height.into(),
                                            ),
                                            window,
                                            cx,
                                        );
                                        element.prepaint_at(bounds.origin, window, cx);
                                        element
                                    })
                                    .collect::<Vec<_>>()
                            });
                        (frame, elements)
                    },
                    move |_, (frame, elements), window, cx| {
                        // Color changes do not affect the geometry measured above.
                        paint.borrow_mut().install_highlight();
                        window.with_content_mask(
                            Some(ContentMask {
                                bounds: frame.bounds,
                            }),
                            |window| {
                                paint.borrow().paint(&frame, skin, window, cx);
                                for mut element in elements {
                                    element.paint(window, cx);
                                }
                            },
                        );
                    },
                )
                .size_full(),
            )
            .when_some(note, |d, (note, width)| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .when_some(width, |d, width| d.max_w(width))
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(SPACE_20)
                        .child(file_note("source-note", note, skin)),
                )
            })
            .into_any_element()
    }
}

impl Workbench {
    /// What the body says when an open failed and no review is on screen: the source's own
    /// message, and the two things the user can do about it.
    fn open_failure_body(
        &self,
        request: OpenRequest,
        message: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let ground = Ground::Base;
        let actions = div()
            .h_flex()
            .gap(SPACE_8)
            .child(
                button("open-failure-retry", "Try Again", skin)
                    .on(ground)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.open(request.clone(), false, cx)),
                    ),
            )
            .child(
                button("open-failure-open", "Open Another Source…", skin)
                    .style(ButtonStyle::Quiet)
                    .on(ground)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.command(commands::Command::Open, window, cx)
                    })),
            );
        div()
            .track_focus(&self.diff_focus)
            .size_full()
            .p(SPACE_20)
            .child(
                div().max_w(PICKER_WIDTH).child(
                    notice("open-failure", NoticeTone::Danger, message, skin)
                        .title("Could not open this source")
                        .on(ground)
                        .action(actions),
                ),
            )
            .into_any_element()
    }
}

/// The one message a file with nothing to draw gets, centred in the view: a neutral notice
/// with a sentence of what happened to the file, whatever the file is.
pub(crate) fn file_note(id: &'static str, note: String, skin: Skin) -> AnyElement {
    div()
        .debug_selector(|| note.clone())
        .min_w_0()
        .max_w(PICKER_WIDTH)
        .child(notice(id, NoticeTone::Neutral, note, skin).on(Ground::Base))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn files_collapse_at_the_pointer_edge() {
        assert!(should_collapse_files(24., 180., 0.));
        assert!(!should_collapse_files(24.1, 180., 0.));
    }

    #[::core::prelude::v1::test]
    fn files_collapse_at_the_fast_raw_width_boundary() {
        assert!(should_collapse_files(100., 150., -900.));
        assert!(!should_collapse_files(100., 150., -899.9));
        assert!(!should_collapse_files(100., 150.1, -1_000.));
    }

    #[::core::prelude::v1::test]
    fn slow_drag_below_minimum_does_not_collapse_files() {
        assert!(!should_collapse_files(100., 170., -100.));
    }

    #[::core::prelude::v1::test]
    fn resize_velocity_expires_after_100_milliseconds() {
        assert_eq!(
            effective_resize_velocity(-1_000., std::time::Duration::from_millis(100)),
            -1_000.
        );
        assert_eq!(
            effective_resize_velocity(-1_000., std::time::Duration::from_millis(101)),
            0.
        );
    }

    #[::core::prelude::v1::test]
    fn unpressed_mouse_move_cancels_active_resize() {
        let now = std::time::Instant::now();
        let mut resizing = Some(PanelResizeState {
            left: true,
            start_x: 300.,
            start_width: 282.,
            last_x: 300.,
            preview_width: 282.,
            last_sample: now,
            velocity_x: 0.,
        });

        assert!(take_interrupted_resize(&mut resizing, None).is_some());
        assert!(resizing.is_none());
    }

    #[::core::prelude::v1::test]
    fn peek_opens_on_button_entry_only_while_the_panel_is_collapsed() {
        let mut peek = FilesPeek::default();
        assert!(!peek.hover_button(true, true));
        assert!(!peek.open);

        peek.reset();
        assert!(!peek.hover_button(true, false));
        assert!(peek.open);
    }

    #[::core::prelude::v1::test]
    fn peek_survives_the_move_from_the_button_to_the_panel() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        assert!(!peek.hover_panel(true));
        assert!(!peek.hover_button(false, false));
        assert!(!peek.expire());
        assert!(peek.open);
    }

    #[::core::prelude::v1::test]
    fn leaving_both_regions_closes_the_peek_when_the_delay_expires() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        assert!(peek.hover_button(false, false));
        assert!(peek.expire());
        assert!(!peek.open);
        assert!(!peek.expire());
    }

    #[::core::prelude::v1::test]
    fn hovering_again_before_the_delay_expires_keeps_the_peek_open() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        assert!(peek.hover_button(false, false));
        assert!(!peek.hover_panel(true));
        assert!(!peek.expire());
        assert!(peek.open);
    }

    #[::core::prelude::v1::test]
    fn the_peek_owns_the_whole_region_only_until_grace_expires() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        assert!(peek.shown());
        assert!(peek.hover_button(false, false));
        assert!(peek.shown());
        assert!(peek.expire());
        assert!(!peek.shown());
        peek.hover_panel(true);
        assert!(!peek.shown());
    }

    #[::core::prelude::v1::test]
    fn pinning_or_collapsing_the_panel_snaps_the_peek_away() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        peek.reset();
        assert!(!peek.shown());
    }

    #[::core::prelude::v1::test]
    fn a_reset_under_the_pointer_waits_for_a_fresh_button_entry() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        peek.reset();
        assert!(!peek.open);
        assert!(!peek.hover_panel(false));
        assert!(!peek.open);

        assert!(!peek.hover_button(true, false));
        assert!(peek.open);
    }

    #[::core::prelude::v1::test]
    fn resting_on_the_left_edge_opens_the_peek_unless_the_panel_is_pinned() {
        let mut peek = FilesPeek::default();
        let (dwell, close) = peek.hover_edge(true);
        assert!(dwell);
        assert!(!close);
        assert!(!peek.open);
        assert!(peek.dwell_elapsed(false));
        assert!(peek.open);

        let mut pinned = FilesPeek::default();
        pinned.hover_edge(true);
        assert!(!pinned.dwell_elapsed(true));
        assert!(!pinned.open);
    }

    #[::core::prelude::v1::test]
    fn a_pointer_crossing_the_edge_leaves_before_the_dwell_is_up() {
        let mut peek = FilesPeek::default();
        peek.hover_edge(true);
        let (dwell, close) = peek.hover_edge(false);
        assert!(!dwell);
        assert!(!close);
        assert!(!peek.dwell_elapsed(false));
        assert!(!peek.open);
    }

    #[::core::prelude::v1::test]
    fn the_edge_holds_an_open_peek_the_way_the_panel_does() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        peek.hover_edge(true);
        assert!(!peek.hover_button(false, false));
        assert!(!peek.expire());
        assert!(peek.open);

        let (_, close) = peek.hover_edge(false);
        assert!(close);
        assert!(peek.expire());
    }

    #[::core::prelude::v1::test]
    fn the_edge_under_a_just_collapsed_panel_does_not_hand_it_back() {
        let mut peek = FilesPeek::default();
        peek.reset();
        // A pointer resting where the gesture left it keeps the block.
        peek.clear_edge_block(FILES_PEEK_EDGE_PX);
        let (dwell, _) = peek.hover_edge(true);
        assert!(!dwell);
        assert!(!peek.dwell_elapsed(false));
        assert!(!peek.open);
    }

    #[::core::prelude::v1::test]
    fn the_edge_arms_again_once_the_pointer_is_seen_away_from_it() {
        let mut peek = FilesPeek::default();
        peek.reset();
        peek.clear_edge_block(FILES_PEEK_EDGE_PX + 1.);

        let (dwell, _) = peek.hover_edge(true);
        assert!(dwell);
        assert!(peek.dwell_elapsed(false));
        assert!(peek.open);
    }

    #[::core::prelude::v1::test]
    fn leaving_the_edge_clears_the_block_for_the_next_visit() {
        let mut peek = FilesPeek::default();
        peek.reset();
        peek.hover_edge(true);
        let (dwell, _) = peek.hover_edge(false);
        assert!(!dwell);

        let (dwell, _) = peek.hover_edge(true);
        assert!(dwell);
        assert!(peek.dwell_elapsed(false));
        assert!(peek.open);
    }

    #[::core::prelude::v1::test]
    fn a_pointer_that_leaves_the_window_lets_the_open_peek_go() {
        let mut peek = FilesPeek::default();
        peek.hover_button(true, false);
        peek.hover_panel(true);

        assert!(peek.pointer_left());
        assert!(peek.open);
        assert!(peek.expire());
        assert!(!peek.open);
    }

    #[::core::prelude::v1::test]
    fn a_pointer_that_leaves_the_window_never_completes_a_dwell() {
        let mut peek = FilesPeek::default();
        peek.hover_edge(true);

        assert!(!peek.pointer_left());
        assert!(!peek.dwell_elapsed(false));
        assert!(!peek.open);
    }

    #[::core::prelude::v1::test]
    fn leaving_the_window_keeps_the_block_a_collapse_left_behind() {
        let mut peek = FilesPeek::default();
        peek.reset();
        peek.hover_edge(true);
        peek.pointer_left();

        let (dwell, _) = peek.hover_edge(true);
        assert!(!dwell);
        assert!(!peek.dwell_elapsed(false));
    }

    #[::core::prelude::v1::test]
    fn returns_only_existing_forward_and_backward_neighbors() {
        for (index, len, direction, expected) in [
            (0, 3, true, Some(1)),
            (1, 3, true, Some(2)),
            (2, 3, true, None),
            (2, 3, false, Some(1)),
            (1, 3, false, Some(0)),
            (0, 3, false, None),
        ] {
            assert_eq!(adjacent_file_index(index, len, direction), expected);
        }
    }

    #[::core::prelude::v1::test]
    fn rejects_empty_and_out_of_range_file_lists() {
        for (index, len, direction) in [
            (0, 0, true),
            (0, 0, false),
            (3, 3, true),
            (3, 3, false),
            (usize::MAX, 3, true),
            (usize::MAX, 3, false),
        ] {
            assert_eq!(adjacent_file_index(index, len, direction), None);
        }
    }
}
