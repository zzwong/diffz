use super::*;
use crate::design::{
    ButtonStyle, FLOATING_MIN_WIDTH, NoticeTone, PICKER_WIDTH, Role as Ty, SPACE_8, SPACE_12,
    TypeStyle, button, field, floating_span, floating_width, notice,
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

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        diffz_core::timing::mark_once("first render");
        // An offer can disappear before the next revision finishes saving.
        if (std::mem::take(&mut self.focus_diff_after_install)
            || (self.offered.is_none() && self.revision_focus.is_focused(window)))
            && self.panel == Panel::None
            && !self.showing_home
        {
            self.diff_focus.focus(window, cx);
        }
        self.media
            .restore_diff_focus(&self.diff_focus, &mut self.return_focus, window, cx);
        // The description prompt must use the same panel geometry as this frame.
        let inspector_floats = !self.showing_home && self.layout_panels(window);
        self.prepare_description(window, cx);
        for image in self.media.take_retired() {
            cx.drop_image(image, Some(window));
        }
        let skin = self.skin();
        let titlebar = self.topbar(window, cx);
        // A floating inspector covers the image cards but starts below the toolbar.
        let mut toolbar_width = f32::from(self.diff_pane_width(window));
        if inspector_floats {
            toolbar_width += self.overview_width;
        }
        let (toolbar, toolbar_height) = self.toolbar(toolbar_width, cx);
        let mut source = div().v_flex().flex_1().min_w_0().min_h_0().child(toolbar);
        let page = Ground::Base;
        if self.find_visible {
            let count = find_count(
                self.find_input.read(cx).value().is_empty(),
                self.search_index,
                self.search_hits.len(),
            );
            let mut find = field("find-field", "Find in diff", &self.find_input, skin)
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
                    .child(
                        button("prev-match", "Previous", skin)
                            .style(ButtonStyle::Quiet)
                            .on(page)
                            .tooltip(format!(
                                "Previous match · {}",
                                crate::commands::display_key("shift-enter")
                            ))
                            .on_click(cx.listener(|a, _, _, c| a.navigate_hit(false, c))),
                    )
                    .child(
                        button("next-match", "Next", skin)
                            .style(ButtonStyle::Quiet)
                            .on(page)
                            .focus_handle(&self.find_next_focus)
                            .tooltip(format!(
                                "Next match · {}",
                                crate::commands::display_key("enter")
                            ))
                            .on_click(cx.listener(|a, _, _, c| a.navigate_hit(true, c))),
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
        if noticed {
            source = source.child(notices);
        }
        let width = window.viewport_size().width;
        let beside = width - px(self.overview_width);
        let show_inspector = self.inspector_visible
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
        let alternate = if self.rich_active() {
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
        let mut body = div()
            .h_flex()
            .items_stretch()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative();
        if self.showing_home {
            body = body.child(self.home_view(window, cx));
        } else {
            if self.files_visible {
                body = body.child(self.files(window, cx));
            }
            body = body.child(source);
            if show_inspector && !overlay_inspector {
                body = body.child(self.inspector(window, cx));
            }
            if self.files_visible {
                body = body.child(self.panel_divider(true, cx));
            }
            if show_inspector && !overlay_inspector {
                body = body.child(self.panel_divider(false, cx));
            }
            if overlay_inspector {
                body = body.child(
                    div()
                        .debug_selector(|| "inspector-overlay".into())
                        .absolute()
                        // Below the toolbar, so the toolbar's buttons, which include the
                        // one that closes this panel, stay in reach at the narrowest window.
                        .top(toolbar_height)
                        .bottom_0()
                        .right_0()
                        .w(px(self.overview_width))
                        .h_flex()
                        // Without this a click on the panel also reaches the diff beneath.
                        .occlude()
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
                // The hover region keeps the settled bounds; only the panel inside moves.
                let (offset, opacity) = self.files_peek.frame();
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
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(offset))
                                .w(px(self.files_width))
                                .opacity(opacity)
                                .shadow_lg()
                                .child(self.files(window, cx)),
                        ),
                );
            }
        }
        if diffz_core::timing::enabled() && self.active.is_some() {
            body = body.child(
                canvas(
                    |_, _, _| (),
                    |_, _, _, _| {
                        static FIRST_PAINT: std::sync::Once = std::sync::Once::new();
                        FIRST_PAINT.call_once(|| diffz_core::timing::mark("first content paint"));
                    },
                )
                .absolute()
                .size(px(1.)),
            );
        }
        let footer = self.footer(window, cx);
        let mut root = div()
            .id("workbench")
            .on_mouse_exit(cx.listener(|a, _: &MouseExitEvent, window, cx| {
                a.files_peek_left(window, cx);
            }))
            .on_mouse_move(cx.listener(|a, e: &MouseMoveEvent, window, cx| {
                a.files_peek.clear_edge_block(f32::from(e.position.x));
                if cancel_resize_on_unpressed_mouse(&mut a.resizing_panel, e.pressed_button) {
                    cx.notify();
                    return;
                }
                if let Some(state) = a.resizing_panel.as_mut() {
                    let x = f32::from(e.position.x);
                    let now = std::time::Instant::now();
                    let elapsed = now.saturating_duration_since(state.last_sample);
                    if elapsed.is_zero() {
                        state.velocity_x = 0.;
                    } else {
                        state.velocity_x = (x - state.last_x) / elapsed.as_secs_f32();
                    }
                    state.last_x = x;
                    state.last_sample = now;
                    let left = state.left;
                    let desired = state.start_width
                        + if left {
                            x - state.start_x
                        } else {
                            state.start_x - x
                        };
                    a.resize_panel(left, desired, window);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|a, e: &MouseUpEvent, window, cx| {
                    let Some(state) = a.resizing_panel.take() else {
                        return;
                    };
                    let x = f32::from(e.position.x);
                    let desired = state.start_width
                        + if state.left {
                            x - state.start_x
                        } else {
                            state.start_x - x
                        };
                    let velocity_x = effective_resize_velocity(
                        state.velocity_x,
                        std::time::Instant::now().saturating_duration_since(state.last_sample),
                    );
                    a.resize_panel(state.left, desired, window);
                    if state.left && should_collapse_files(x, desired, velocity_x) {
                        a.files_width = state.start_width;
                        a.files_visible = false;
                        a.reset_files_peek();
                        a.diff_focus.focus(window, cx);
                        a.schedule_view_save(cx);
                    }
                    cx.notify();
                }),
            )
            .track_focus(&self.root_focus)
            .key_context("Workbench")
            .relative()
            .v_flex()
            .size_full()
            .bg(skin.base)
            .text_color(skin.text)
            .ty(Ty::Body)
            .capture_action(
                cx.listener(|a, action: &gpui_kit::component::input::Enter, w, c| {
                    if a.panel == Panel::Line && !action.secondary && a.activate_comment_menu(w, c)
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
                    if a.panel != Panel::None {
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
                a.media
                    .file_keys
                    .key_down(event, w, a.media.load_focus.is_focused(w));
                if let Some(d) = &mut a.media.description {
                    d.keys.key_down(event, w, d.picture_focused(w));
                }
                a.handle_keys(event, w, c);
            }))
            .capture_key_up(cx.listener(|a, event: &KeyUpEvent, w, _| {
                let key = &event.keystroke.key;
                a.media
                    .file_keys
                    .key_up(key, w, a.media.load_focus.is_focused(w));
                if let Some(d) = &mut a.media.description {
                    d.keys.key_up(key, w, d.picture_focused(w));
                }
            }))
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
        } else if self.panel != Panel::None {
            root = root.child(self.panel_view(window, cx));
        }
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
