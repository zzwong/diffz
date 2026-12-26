use super::*;
use crate::design::{
    ButtonStyle, FLOATING_MIN_WIDTH, NoticeTone, PICKER_WIDTH, Role as Ty, SPACE_8, SPACE_12,
    TypeStyle, button, field, floating_span, floating_width, motion, notice, step_button,
};
use crate::theme::Ground;
use gpui_kit::component::IconName;

/// What Find says at the end of its field: which match is shown out of how many, how many
/// there are before one is shown, or that there are none. A field with no query says nothing.
fn find_count(query_empty: bool, shown: usize, hits: usize) -> Option<String> {
    if query_empty {
        None
    } else if hits == 0 {
        Some("No matches".into())
    } else if shown < hits {
        Some(format!("{} of {hits}", shown + 1))
    } else {
        Some(diffz_core::plural::count(hits, "match", "matches"))
    }
}

impl Workbench {
    /// The dock's own backdrop only covers the body. Dismiss the review
    /// before a press can reach a toolbar or footer control underneath.
    pub(crate) fn review_backdrop(&self, cx: &mut Context<Self>) -> Div {
        div().absolute().inset_0().occlude().on_mouse_down(
            MouseButton::Left,
            cx.listener(|a, _, w, c| {
                a.command(Command::Cancel, w, c);
                c.stop_propagation();
            }),
        )
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        diffz_core::timing::mark_once("first render");
        let scoped = self.scoped();
        self.track_status(cx);
        if !scoped {
            self.browser
                .restore_focus(&mut self.return_focus, window, cx);
            self.sync_description_commits(window, cx);
        }
        if self.panel == Panel::Markers && self.marker_panel.is_none() {
            self.command(Command::Cancel, window, cx);
        }
        if self.lenses.page == "settings"
            || self.lenses.open
            || self.context_kind == crate::review_panels::ContextKind::Lenses
        {
            self.ensure_generated_paths_input(window, cx);
        }
        if !self.quick_menu_valid() {
            self.dismiss_quick_menu(window, cx);
        }
        let covered = self.panel != Panel::None
            || self.menu_open()
            || self.media.viewer.is_some()
            || self.home.customize_open;
        motion::covered(covered || self.files_peek.shown(), cx);
        if !self.allow_inertia(window, cx) {
            self.stop_inertia(cx);
        }
        // An offer can disappear before the next revision finishes saving.
        if (std::mem::take(&mut self.focus_diff_after_install)
            || (self.offered.is_none() && self.revision_focus.is_focused(window)))
            && self.panel == Panel::None
            && !self.showing_home
        {
            self.diff_focus.focus(window, cx);
        }
        if !scoped {
            self.media
                .restore_diff_focus(&self.diff_focus, &mut self.return_focus, window, cx);
        }
        // The description prompt must use the same panel geometry as this frame.
        let inspector_floats = !self.showing_home && self.layout_panels(window);
        if !scoped {
            self.check_marker_hint(window);
            self.reconcile_movie(window, cx);
            self.prepare_description(window, cx);
            self.prepare_artifact_media(window, cx);
        }
        for image in self.media.take_retired() {
            cx.drop_image(image, Some(window));
        }
        if let Some(store) = &mut self.media.store {
            store.reoffer_videos();
        }
        let skin = self.skin();
        // A floating inspector covers the image cards but starts below the toolbar.
        let review_dock = self.review_dock(window);
        let inline_lenses = self.inline_lenses(window);
        let reader = !self.showing_home && !scoped;
        let titlebar = self.topbar(window, cx);
        let mut source = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .when(reader, |d| d.bg(skin.base).overflow_hidden());
        if scoped {
            source = source.child(
                self.toolbar(f32::from(self.diff_pane_width(window)), false, cx)
                    .0,
            );
        }
        let page = Ground::Base;
        if reader && self.can_return_from_report() {
            source = source.child(
                div().h_flex().px(SPACE_12).py(SPACE_8).child(
                    button("report-back", "Back to selection", skin)
                        .style(ButtonStyle::Quiet)
                        .on(page)
                        .tooltip("Return to the original selection · Alt+Left")
                        .on_click(cx.listener(|app, _, w, c| app.return_from_report(w, c))),
                ),
            );
        }
        if self.finding() {
            let (index, hits) = self
                .scope
                .display
                .as_ref()
                .map_or((self.search_index, self.search_hits.len()), |d| {
                    (d.index, d.hits.len())
                });
            let empty = self.find_field().read(cx).value().is_empty();
            let count = find_count(empty, index, hits);
            let mut find = field("find-field", "Find in diff", self.find_field(), skin)
                .icon(IconName::Search)
                .on(page);
            if let Some(count) = count {
                find = find.trailing(count);
            }
            source = source.child(
                div()
                    .h_flex()
                    .px(SPACE_12)
                    .py(SPACE_8)
                    .gap(SPACE_8)
                    .child(div().flex_1().min_w_0().max_w(PICKER_WIDTH).child(find))
                    .children(
                        [
                            ("prev-match", false, "Previous match", "shift-enter"),
                            ("next-match", true, "Next match", "enter"),
                        ]
                        .map(|(id, forward, label, key)| {
                            step_button(id, forward, label, skin)
                                .on(page)
                                .when(forward, |b| b.focus_handle(&self.find_next_focus))
                                .tooltip(format!("{label} · {}", crate::commands::display_key(key)))
                                .when(hits == 0, |b| {
                                    b.disabled(if empty {
                                        "Enter text to find a match."
                                    } else {
                                        "No matches in the loaded diff."
                                    })
                                    .reason_in_tooltip()
                                })
                                .on_click(cx.listener(move |a, _, _, c| a.navigate_hit(forward, c)))
                        }),
                    ),
            );
        }
        // Find's own padding already spaces the stack from the toolbar rule when it is open.
        let mut notices = div().v_flex().gap(SPACE_8).px(SPACE_12).pb(SPACE_8);
        if !self.find_visible {
            notices = notices.pt(SPACE_8);
        }
        let mut noticed = false;
        if self.accepting {
            // A repeat click belongs to the disappearing action, not the root or
            // the code beneath it. A field focused elsewhere keeps its own handle.
            noticed = true;
            notices = notices.child(
                div().track_focus(&self.revision_focus).child(
                    notice(
                        "opening-revision",
                        NoticeTone::Accent,
                        "Opening the new revision… Editing keeps the current review open.",
                        skin,
                    )
                    .on(page),
                ),
            );
        } else if self.offered.is_some() {
            noticed = true;
            notices = notices.child(
                notice(
                    "revision-offer",
                    NoticeTone::Accent,
                    "A newer revision exists. Your reviewed snapshot is still on screen.",
                    skin,
                )
                .on(page)
                .action(
                    button("accept-revision", "Open New Revision", skin)
                        .focus_handle(&self.revision_focus)
                        .style(ButtonStyle::Accent)
                        .on(page)
                        .on_click(cx.listener(|a, _, _, c| a.accept_offer(c))),
                ),
            );
        }
        if let Some(a) = &self.active {
            // Unreadable blame is named from the attribution itself, which is never saved.
            let warnings = a.snapshot.warnings.iter().cloned();
            for (n, warning) in warnings
                .chain(diffz_core::review_details::unblamed_warning(&a.blame))
                .take(4)
                .enumerate()
            {
                noticed = true;
                notices = notices.child(
                    notice(("source-warning", n), NoticeTone::Warning, warning, skin).on(page),
                );
            }
        }
        if noticed && !scoped {
            source = source.child(notices);
        }
        let width = window.viewport_size().width;
        let beside = if inline_lenses {
            width
        } else {
            width - px(self.overview_width)
        };
        let show_inspector = !scoped
            && review_dock.is_none()
            && self.inspector_visible
            && (self.panel != Panel::Line
                || self.thread_root.is_some()
                || floating_width(beside) >= FLOATING_MIN_WIDTH);
        let overlay_inspector = show_inspector && inspector_floats;
        let placement = (self.panel == Panel::Line).then(|| LinePlacement {
            span: floating_span(
                if self.files_visible {
                    px(self.files_width)
                } else {
                    px(0.)
                },
                if show_inspector { beside } else { width },
            ),
            ..Default::default()
        });
        let exploring = show_inspector
            && self.shown_kind() == crate::review_panels::ContextKind::Lenses
            && self.lenses.open;
        if exploring && (inline_lenses || self.wide_lens()) {
            source = source.child(self.lens_body(
                f32::from(self.diff_pane_width(window)),
                inline_lenses,
                cx,
            ));
        } else if exploring {
            if let Some(link) = self.move_link(self.diff_pane_width(window), cx) {
                source = source.child(link);
            }
        } else if !scoped && let Some(bar) = self.lens_bar(cx) {
            source = source.child(bar);
        }
        // A linked line has an exact position only in the source view.
        let reviewing_lines = review_dock.is_some() && self.review_revealed_lines;
        let alternate = if scoped || self.lens_reads_source() || reviewing_lines {
            None
        } else if self.rich_active() {
            Some(self.rich_view(cx))
        } else {
            self.image_compare(overlay_inspector, window, cx)
        };
        source = source.child(match (alternate, placement.as_ref()) {
            // Rendered content has a pane but no measured source rows.
            (Some(content), Some(target)) => {
                let target = target.clone();
                div()
                    .relative()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(content)
                    .child(
                        canvas(
                            move |bounds, _, _| target.report_pane(bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .into_any_element()
            }
            (Some(content), None) => content,
            (None, _) => self.reader(placement.clone(), window, cx),
        });
        source = source.children(self.status_overlay());
        let mut body = div()
            .h_flex()
            .items_stretch()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative();
        if let Some(display) = &self.scope.display {
            if display.files && !display.snapshot.patch.files.is_empty() {
                body = body.child(self.files(window, cx));
            }
            body = body.child(source);
        } else if self.showing_home {
            body = body.child(self.home_view(window, cx));
        } else {
            if self.files_visible {
                body = body.child(self.files(window, cx));
            }
            let mut workspace = div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .relative()
                .h_flex()
                .items_stretch()
                .when(!inspector_floats, |d| {
                    d.rounded_b(crate::design::RADIUS_LG)
                        .overflow_hidden()
                        .when(!self.files_visible, |d| d.ml(SPACE_8))
                        .border_l_1()
                        .border_r_1()
                        .border_b_1()
                        .border_color(skin.workspace_edge())
                        .mr(SPACE_8)
                        .when(self.files_visible, |d| d.mb(SPACE_8))
                })
                .child(source);
            if show_inspector && !overlay_inspector {
                workspace = workspace.child(self.inspector(window, cx));
            }
            if let Some(width) = review_dock {
                workspace = workspace.child(div().flex_shrink_0().w(width));
            }
            body = body.child(workspace);
            if self.files_visible {
                body = body.child(self.panel_divider(true, cx));
            }
            if show_inspector && !overlay_inspector {
                body = body.child(self.panel_divider(false, cx));
            }
            if overlay_inspector && !inline_lenses {
                body = body.child(
                    div()
                        .debug_selector(|| "inspector-overlay".into())
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(self.overview_width))
                        .h_flex()
                        // Without this a click on the panel also reaches the diff beneath.
                        .occlude()
                        // The floating panel also occludes the root's drag listeners.
                        .on_mouse_move(cx.listener(Self::move_divider))
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::release_divider))
                        .child(self.inspector(window, cx))
                        .child(self.panel_divider(false, cx)),
                );
            }
            if !self.files_visible {
                // Neither occluding nor clickable: a click or a selection that starts on the
                // window edge still belongs to the diff underneath.
                body = body.child(
                    div()
                        .id("files-peek-edge")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(FILES_PEEK_EDGE_PX))
                        .on_hover(cx.listener(|a, hovered: &bool, window, cx| {
                            a.files_peek_edge(*hovered, window, cx);
                        }))
                        .on_mouse_move(cx.listener(|a, _: &MouseMoveEvent, window, cx| {
                            a.files_peek_edge_moved(window, cx);
                        })),
                );
            }
            if !self.files_visible && self.files_peek.shown() {
                let progress = motion::entry("files-peek".into(), !covered, window, cx);
                body = body.child(
                    div()
                        .id("files-peek")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(self.files_width))
                        .occlude()
                        .on_hover(cx.listener(|a, hovered: &bool, window, cx| {
                            let close = a.files_peek.hover_panel(*hovered);
                            a.files_peek_hovered(close, window, cx);
                        }))
                        .on_mouse_move(cx.listener(|a, _: &MouseMoveEvent, window, cx| {
                            a.files_peek_panel_moved(window, cx);
                        }))
                        // Occluding the root takes its mouse-exit with it, so the panel
                        // reports the pointer leaving the window itself.
                        .on_mouse_exit(cx.listener(|a, _: &MouseExitEvent, window, cx| {
                            a.files_peek_left(window, cx);
                        }))
                        .shadow(motion::shadows(
                            crate::design::floating_card_shadow(),
                            progress,
                        ))
                        .child(self.files(window, cx)),
                );
            }
        }
        if review_dock.is_some() {
            body = body.child(self.panel_view(window, cx));
        }
        // Keep the current editor, selection and focus live until installation.
        // This card has no review commands and cannot take a click meant for a row.
        if !covered
            && !scoped
            && (self.showing_home || self.active.is_some())
            && let Some(excerpt) = &self.saved_excerpt
        {
            body = body.child(
                div()
                    .id("opening-saved-preview")
                    .debug_selector(|| "opening-saved-preview".into())
                    .absolute()
                    .right(SPACE_12)
                    .bottom(SPACE_12)
                    .w(floating_width(width * 0.65))
                    .max_h(relative(0.55))
                    .v_flex()
                    .overflow_hidden()
                    .rounded(crate::design::RADIUS_LG)
                    .shadow(crate::design::floating_card_shadow())
                    .border_1()
                    .border_color(skin.border)
                    .bg(skin.base)
                    .occlude()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(self.saved_lines(excerpt, true)),
            );
        }
        if let Some(installed) = self.active.as_ref().and_then(|a| a.installed_paint.clone()) {
            let checks_ready = self
                .active
                .as_ref()
                .filter(|a| a.snapshot.overview.check_results().is_some())
                .and_then(|a| a.checks_paint.clone());
            body = body.child(
                canvas(
                    |_, _, _| (),
                    move |_, _, _, _| {
                        installed.call_once(|| diffz_core::timing::mark("installed review paint"));
                        if let Some(ready) = checks_ready {
                            ready
                                .call_once(|| diffz_core::timing::mark("review with checks paint"));
                        }
                        static FIRST_PAINT: std::sync::Once = std::sync::Once::new();
                        FIRST_PAINT.call_once(|| diffz_core::timing::mark("first content paint"));
                    },
                )
                .absolute()
                .size(px(1.)),
            );
        }
        let mut footer = self.footer(window, cx);
        if review_dock.is_some() && !self.files_visible {
            footer = div()
                .relative()
                .flex_shrink_0()
                .child(footer)
                .child(self.review_backdrop(cx))
                .into_any_element();
        }
        let mut root = div()
            .id("workbench")
            .capture_any_mouse_down(cx.listener(|a, _, _, cx| {
                a.scope.interrupt();
                a.track_byline_press(None, true, cx);
            }))
            .capture_any_mouse_up(cx.listener(|a, _, _, cx| a.track_byline_press(None, false, cx)))
            .on_mouse_exit(cx.listener(|a, _: &MouseExitEvent, window, cx| {
                a.files_peek_left(window, cx);
            }))
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, window, cx| {
                a.track_byline_press(None, e.pressed_button.is_some(), cx);
                a.move_divider(e, window, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_divider))
            .track_focus(&self.root_focus)
            .key_context("Workbench")
            .relative()
            .v_flex()
            .size_full()
            .bg(if reader {
                skin.reader_rail().surface
            } else {
                skin.base
            })
            .text_color(skin.text)
            .ty(Ty::Body)
            .capture_action(
                cx.listener(|a, action: &gpui_kit::component::input::Enter, w, c| {
                    // Input binds Enter as an action before raw key listeners run.
                    let opening = a.composer.from_gutter && a.marker_keys_down.contains("enter");
                    if a.panel == Panel::Line
                        && (opening || (!action.secondary && a.activate_comment_menu(w, c)))
                    {
                        c.stop_propagation();
                    } else if a.panel == Panel::Line && action.secondary {
                        a.command(Command::Cancel, w, c);
                        c.stop_propagation();
                    } else {
                        c.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|a, _: &gpui_kit::component::input::Escape, w, c| {
                    if a.panel != Panel::None || a.scoped() {
                        a.escape_panel(w, c);
                        c.stop_propagation();
                    } else {
                        c.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|a, _: &gpui_kit::component::input::MoveDown, w, c| {
                    if !a.move_comment_menu_vertical(1, w, c) {
                        c.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|a, _: &gpui_kit::component::input::MoveUp, w, c| {
                    if !a.move_comment_menu_vertical(-1, w, c) {
                        c.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|a, _: &gpui_kit::component::input::MoveRight, w, c| {
                    if !a.move_comment_menu_horizontal(1, w, c) {
                        c.propagate();
                    }
                }),
            )
            .capture_action(
                cx.listener(|a, _: &gpui_kit::component::input::MoveLeft, w, c| {
                    if !a.move_comment_menu_horizontal(-1, w, c) {
                        c.propagate();
                    }
                }),
            )
            .capture_key_down(cx.listener(|a, event: &KeyDownEvent, w, c| {
                a.track_byline_press(Some(&event.keystroke.key), true, c);
                a.media
                    .file_keys
                    .key_down(event, w, a.media.file_action_focused(w));
                if let Some(d) = &mut a.media.description {
                    d.key_down(
                        event,
                        w,
                        matches!(a.media.viewer, Some(crate::media::ViewerAt::Video(_))),
                    );
                }
                if let Some(m) = &mut a.media.artifact_media {
                    m.description.key_down(event, w, false);
                }
                if a.open_focused_movie(event, w, c) {
                    c.stop_propagation();
                } else {
                    a.handle_keys(event, w, c);
                }
            }))
            .capture_key_up(cx.listener(|a, event: &KeyUpEvent, w, c| {
                let key = &event.keystroke.key;
                a.track_byline_press(Some(key), false, c);
                a.marker_keys_down.remove(key.as_str());
                if a.panel == Panel::Scope {
                    a.release_scope_key(event, w, c);
                }
                a.media
                    .file_keys
                    .key_up(key, w, a.media.file_action_focused(w));
                if let Some(d) = &mut a.media.description {
                    d.keys.key_up(key, w, d.action_focused(w));
                }
                if let Some(m) = &mut a.media.artifact_media {
                    m.description
                        .keys
                        .key_up(key, w, m.description.action_focused(w));
                }
                // Either activation key can complete GPUI's pending click.
                // A release owned by Appearance must not click the next control.
                if a.appearance_keys.remove(key) {
                    w.prevent_default();
                    c.stop_propagation();
                }
            }))
            // Actions run before key listeners and carry no repeat bit. Let
            // handle_keys inspect the original key before opening the picker.
            .on_action(|_: &commands::Scope, _, c| c.propagate())
            .on_action(cx.listener(|a, _: &commands::Home, w, c| a.command(Command::Home, w, c)))
            .on_action(
                cx.listener(|a, _: &commands::Recent, w, c| a.command(Command::Recent, w, c)),
            )
            .on_action(
                cx.listener(|a, _: &commands::Themes, w, c| a.command(Command::Themes, w, c)),
            )
            .on_action(cx.listener(|a, _: &commands::Open, w, c| a.command(Command::Open, w, c)))
            .on_action(
                cx.listener(|a, _: &commands::PasteOpen, w, c| a.command(Command::PasteOpen, w, c)),
            )
            .on_action(cx.listener(|a, _: &commands::Find, w, c| a.command(Command::Find, w, c)))
            .on_action(cx.listener(|a, _: &commands::Files, w, c| a.command(Command::Files, w, c)))
            .on_action(
                cx.listener(|a, _: &commands::Inspector, w, c| a.command(Command::Inspector, w, c)),
            )
            .on_action(
                cx.listener(|a, _: &commands::Palette, w, c| a.command(Command::Palette, w, c)),
            )
            .on_action(cx.listener(|a, _: &commands::Wrap, w, c| a.command(Command::Wrap, w, c)))
            .on_action(cx.listener(|a, _: &commands::Split, w, c| a.command(Command::Split, w, c)))
            .on_action(cx.listener(|a, _: &commands::Rich, w, c| a.command(Command::Rich, w, c)))
            .on_action(
                cx.listener(|a, _: &commands::RichInline, w, c| {
                    a.command(Command::RichInline, w, c)
                }),
            )
            .on_action(
                cx.listener(|a, _: &commands::CopySource, w, c| a.command(Command::Copy, w, c)),
            )
            .on_action(
                cx.listener(|a, _: &commands::Comment, w, c| a.command(Command::Comment, w, c)),
            )
            .on_action(cx.listener(|a, _: &commands::CommentFile, w, c| {
                a.command(Command::CommentFile, w, c)
            }))
            .on_action(
                cx.listener(|a, _: &commands::NextHunk, w, c| a.command(Command::NextHunk, w, c)),
            )
            .on_action(cx.listener(|a, _: &commands::PreviousHunk, w, c| {
                a.command(Command::PreviousHunk, w, c)
            }))
            .on_action(
                cx.listener(|a, _: &commands::NextFile, w, c| a.command(Command::NextFile, w, c)),
            )
            .on_action(cx.listener(|a, _: &commands::PreviousFile, w, c| {
                a.command(Command::PreviousFile, w, c)
            }))
            .on_action(cx.listener(|a, _: &commands::Preview, w, c| {
                let command = if a.panel == Panel::Line {
                    Command::Cancel
                } else {
                    Command::Preview
                };
                a.command(command, w, c);
            }))
            .on_action(
                cx.listener(|a, _: &commands::Refresh, w, c| a.command(Command::Refresh, w, c)),
            )
            .on_action(
                cx.listener(|a, _: &commands::ZoomIn, w, c| a.command(Command::ZoomIn, w, c)),
            )
            .on_action(
                cx.listener(|a, _: &commands::ZoomOut, w, c| a.command(Command::ZoomOut, w, c)),
            )
            .on_action(cx.listener(|a, _: &commands::Keys, w, c| a.command(Command::Keys, w, c)))
            .on_action(cx.listener(|a, _: &commands::Cancel, w, c| a.escape_panel(w, c)))
            .child(titlebar)
            .child(body)
            .child(footer);
        if let Some(target) = placement {
            let width = floating_width(target.span.end - target.span.start);
            root = root.child(self.line_panel(&target.pane, &target.row, width, window, cx));
        } else if self.panel == Panel::Scope {
            root = root.child(self.scope_panel(window, cx));
        } else if self.panel != Panel::None && review_dock.is_none() {
            root = root.child(self.panel_view(window, cx));
        }
        root = root.children(self.quick_menu_view(cx));
        if let Some(viewer) = self.image_viewer(window, cx) {
            root = root.child(viewer);
        }
        if crate::magnify::pinch_enabled() {
            // Captured at the root: a pinch magnifies the whole window wherever it lands.
            root = root.capture_pinch(|event, window, cx| {
                crate::magnify::pinch(event, window);
                cx.stop_propagation();
            });
        }
        root
    }
}

impl Workbench {
    pub(super) fn saved_lines(
        &self,
        excerpt: &diffz_core::provider::SavedExcerpt,
        card: bool,
    ) -> AnyElement {
        use diffz_core::patch::RowKind;
        let skin = self.skin();
        let mut pane = div()
            .when(!card, |pane| pane.track_focus(&self.diff_focus).flex_1())
            .relative()
            .v_flex()
            .min_h_0()
            .overflow_hidden()
            .child(
                div().flex_none().p(SPACE_8).child(
                    notice(
                        "saved-excerpt",
                        NoticeTone::Accent,
                        "Saved preview · Read only · Checking GitHub for changes…",
                        skin,
                    )
                    .on(Ground::Base),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .h_flex()
                    .gap(SPACE_12)
                    .px(SPACE_12)
                    .py(SPACE_8)
                    .bg(skin.surface)
                    .text_color(skin.text)
                    .child(
                        div()
                            .ty(Ty::CaptionStrong)
                            .truncate()
                            .child(excerpt.revision.clone()),
                    )
                    .child(
                        div()
                            .ty(Ty::BodyMedium)
                            .mono()
                            .truncate()
                            .child(excerpt.path.clone()),
                    ),
            );
        for row in excerpt
            .rows
            .iter()
            .take(if card { 8 } else { excerpt.rows.len() })
        {
            let (sign, fill) = match row.kind {
                RowKind::Context => (" ", skin.base),
                RowKind::Added => ("+", skin.added),
                RowKind::Removed => ("-", skin.removed),
            };
            let line = row.new_line().or(row.old_line()).unwrap_or_default();
            pane = pane.child(
                div()
                    .flex_none()
                    .px(SPACE_12)
                    .ty(Ty::Body)
                    .mono()
                    .bg(fill)
                    .text_color(skin.on(fill))
                    .truncate()
                    .child(format!("{line:>5}  {sign} {}", row.text())),
            );
        }
        if diffz_core::timing::enabled() {
            pane = pane.child(
                canvas(
                    |_, _, _| (),
                    |_, _, _, _| {
                        static FIRST: std::sync::Once = std::sync::Once::new();
                        FIRST.call_once(|| diffz_core::timing::mark("saved excerpt paint"));
                    },
                )
                .absolute()
                .size(px(1.)),
            );
        }
        pane.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::find_count;
    use core::prelude::v1::test;

    #[test]
    fn find_says_nothing_until_there_is_a_query() {
        assert_eq!(find_count(true, 0, 0), None);
        assert_eq!(find_count(true, 3, 12), None);
    }

    #[test]
    fn find_counts_the_shown_match_out_of_all_of_them() {
        assert_eq!(find_count(false, 0, 12).as_deref(), Some("1 of 12"));
        assert_eq!(find_count(false, 2, 12).as_deref(), Some("3 of 12"));
        assert_eq!(find_count(false, 11, 12).as_deref(), Some("12 of 12"));
    }

    #[test]
    fn find_says_how_many_before_the_first_step_and_when_none() {
        // The index starts past the last hit, so nothing is shown yet.
        assert_eq!(find_count(false, 12, 12).as_deref(), Some("12 matches"));
        assert_eq!(find_count(false, 0, 0).as_deref(), Some("No matches"));
        assert_eq!(find_count(false, 1, 1).as_deref(), Some("1 match"));
    }
}
