use crate::{
    app::{Panel, Workbench},
    commands::Command,
    comment_editor::SlashMenu,
    design::{
        AnchorSlot, ButtonStyle, Modal, NoticeTone, PICKER_WIDTH, RADIUS_SM, Role as Ty, SPACE_4,
        SPACE_8, SPACE_12, Suggestions, TEXT_PANE_MAX_HEIGHT, TypeStyle as _, button, empty,
        floating, heading_path_chars, modal, notice, path_heading, path_room,
    },
    theme::{Ground, Ink},
};
use diffz_core::{
    annotation::{Anchor, Severity},
    domain::*,
    review_details::{ThreadLocation, ThreadPart, short_timestamp},
};
use gpui_kit::{prelude::*, *};

impl Workbench {
    fn thread_target(&self, root: u64) -> Option<(ThreadComment, ThreadLocation)> {
        if self.scoped() {
            return None;
        }
        let a = self.active.as_ref()?;
        let comment = a.snapshot.comments[a.threads.group(root)?.root].clone();
        let location = a.threads.location(root);
        Some((comment, location))
    }
    /// Select and highlight a thread line from the overview without opening the reader.
    pub(crate) fn jump_to_thread(
        &mut self,
        root: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((comment, location)) = self.thread_target(root) else {
            return;
        };
        match location {
            ThreadLocation::Line(point) => {
                self.focus_point(point, window, cx);
                self.thread_root = None;
                self.status = format!(
                    "{}:{} · {}'s thread · press Enter or click the line to open it",
                    comment.path,
                    comment.line.unwrap_or(0),
                    comment.author
                );
            }
            ThreadLocation::File(point) => {
                self.select_file(point.file, cx);
                self.diff_focus.focus(window, cx);
                self.thread_root = None;
                self.status = format!(
                    "{} · {}'s file thread · open it from the overview",
                    comment.path, comment.author
                );
            }
            ThreadLocation::Outdated => {
                self.status = format!(
                    "{} · Location unavailable for {}'s thread.",
                    comment.path, comment.author
                );
            }
        }
        cx.notify();
    }
    pub(crate) fn focus_point(
        &mut self,
        point: SourcePoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_file(point.file.clone(), cx);
        if let Some(v) = &self.viewport {
            let mut v = v.borrow_mut();
            v.reveal(point.clone());
            v.selection = Some(SourceSelection {
                start: point.clone(),
                end: point,
            });
            v.active_search = None;
        }
        self.diff_focus.focus(window, cx);
        self.schedule_view_save(cx);
    }
    pub(crate) fn jump_to_annotation(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scoped() {
            return;
        }
        let Some(n) = self.annotations.get(index).cloned() else {
            return;
        };
        let Some(a) = &self.active else { return };
        let Some(file) = a
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == n.anchor.path())
            .map(|f| f.id.clone())
        else {
            return;
        };
        match n.anchor {
            Anchor::Lines { side, start, .. } => {
                let point = SourcePoint {
                    snapshot: a.snapshot.id.clone(),
                    file,
                    side,
                    line: start,
                    byte_column: 0,
                };
                self.focus_point(point, window, cx);
            }
            Anchor::File { .. } => self.select_file(file, cx),
        }
        self.status = format!("{} · {}", n.source, n.title);
        cx.notify();
    }
    pub(crate) fn show_thread(&mut self, root: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, location)) = self.thread_target(root) else {
            return;
        };
        if let ThreadLocation::Line(point) | ThreadLocation::File(point) = location {
            // Open thread addresses a location rather than a draft ID.
            if self.active.as_ref().is_some_and(|a| {
                a.drafts.iter().any(|d| {
                    self.discarding(d)
                        && d.file == point.file
                        && d.side == point.side
                        && d.line == point.line
                })
            }) {
                return;
            }
            self.select_file(point.file.clone(), cx);
            if point.line > 0
                && let Some(v) = &self.viewport
            {
                v.borrow_mut().reveal(point.clone());
            }
            self.line_context = Some(SourceSelection {
                start: point.clone(),
                end: point,
            });
        } else {
            self.line_context = None;
        }
        self.selected_draft = None;
        self.thread_root = Some(root);
        self.thread_scroll
            .set_offset(gpui_kit::point(px(0.), px(0.)));
        self.remember_panel_opener(window, cx);
        self.set_panel(Panel::Line);
        self.reset_comment_editor();
        self.composer
            .draft_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.panel_focus.focus(window, cx);
        cx.notify();
    }
    pub(crate) fn line_panel(
        &mut self,
        pane: &AnchorSlot,
        row: &AnchorSlot,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.composer.sync_menu_focus(window, cx);
        let skin = self.skin();
        let on = Ground::Raised;
        let Some(active) = &self.active else {
            return div().into_any_element();
        };
        let source = self.line_context.as_ref();
        let file_comment = source
            .is_some_and(|s| s.start.side == Side::Right && s.start.line == 0 && s.end.line == 0);
        let path = source
            .and_then(|s| active.snapshot.file(&s.start.file))
            .map(|f| f.display_path());
        let roots = if let Some(root) = self.thread_root {
            vec![root]
        } else if !self.composer.reading_threads.is_empty() {
            self.composer.reading_threads.clone()
        } else {
            source.map_or_else(Vec::new, |s| {
                active.threads.roots_at(&active.snapshot, &s.end)
            })
        };
        let groups: Vec<_> = roots
            .into_iter()
            .filter_map(|id| active.threads.group(id))
            .collect();
        let comments = &active.snapshot.comments;
        // Place the card at the opener, but identify a chosen conversation by
        // its verified range. The two sides can have different line numbers.
        let together = self.composer.reading_threads.len() > 1;
        let range = if let [root] = self.composer.reading_threads.as_slice() {
            groups.first().and_then(|group| {
                let ThreadLocation::Line(p) = active.threads.location(*root) else {
                    return None;
                };
                Some((
                    p.side,
                    comments[group.root].start_line.unwrap_or(p.line),
                    p.line,
                ))
            })
        } else {
            source.map(|s| {
                (
                    s.start.side,
                    s.start.line.min(s.end.line),
                    s.start.line.max(s.end.line),
                )
            })
        };
        let notes: Vec<_> = range
            .zip(path.as_deref())
            .map(|((target, first, last), path)| {
                self.annotations
                    .iter()
                    .filter(|n| n.anchor.path() == path)
                    .filter(|n| match n.anchor {
                        Anchor::File { .. } => file_comment,
                        Anchor::Lines {
                            side, start, end, ..
                        } => side == target && start <= last && first <= end,
                    })
                    .collect()
            })
            .unwrap_or_default();
        // The release a single changed line came from, as its gutter marks it.
        let release = range
            .filter(|(_, first, last)| first == last && !file_comment)
            .and_then(|(side, line, _)| {
                let v = self.viewport.as_ref()?.borrow();
                (v.file == source?.start.file)
                    .then(|| v.release_mark(side, line))
                    .flatten()
            });
        let (path_label, detail) = match (range, path.as_deref()) {
            (Some((side, first, last)), path) => {
                let path = path.unwrap_or("Source").to_string();
                let detail = if together {
                    "Conversations".to_string()
                } else if file_comment {
                    "file comment".to_string()
                } else {
                    side.span(first, last)
                };
                (Some(path), detail)
            }
            (None, _) => match groups.first().map(|g| &comments[g.root]) {
                Some(c) => (Some(c.path.clone()), "location unavailable".to_string()),
                None => (None, String::new()),
            },
        };
        let title = path_label.as_ref().map_or_else(
            || "Line comment".to_string(),
            |path| format!("{path} · {detail}"),
        );
        let selected = self
            .selected_draft
            .as_ref()
            .and_then(|id| active.drafts.iter().find(|d| &d.id == id));
        let reading = self.thread_root.is_some() || !self.composer.reading_threads.is_empty();
        let menu = self.composer.comment_slash.filter(|_| {
            source.is_some()
                && !reading
                && !self.busy
                && !selected.is_some_and(|draft| draft.published)
                && !self.composer.comment_preview
        });
        let reader_height = (f32::from(window.viewport_size().height) - 96.).max(240.);
        let this = cx.entity().downgrade();
        // A thread opened from the overview can refer to a different revision.
        let mut frame = if self.thread_root.is_some() {
            modal("line-comment", title, Modal::Sheet, skin)
        } else {
            floating("line-comment", title, pane, row, skin)
        }
        .focus(&self.panel_focus)
        .when_some(menu, |frame, menu| {
            frame.toolbar_menu(self.comment_slash_menu(menu, window, cx))
        })
        // The workbench turns Esc into Cancel, which also puts focus back.
        .esc_handled_elsewhere()
        .on_dismiss(move |window, cx| {
            let _ = this.update(cx, |a, cx| a.command(Command::Cancel, window, cx));
        });
        if let Some(path) = &path_label {
            frame = frame.heading(path_heading(
                path,
                detail.clone(),
                if self.thread_root.is_some() {
                    heading_path_chars(window.viewport_size().width.into(), Modal::Sheet, &detail)
                } else {
                    path_room(width, &detail)
                },
                skin,
                on,
            ));
        }
        if reading {
            frame = frame.track_scroll(&self.thread_scroll);
        }
        let single_note = notes.len() == 1;
        for (ix, n) in notes.into_iter().enumerate() {
            let tone = match n.severity {
                Severity::Error => NoticeTone::Danger,
                Severity::Warning => NoticeTone::Warning,
                Severity::Info => NoticeTone::Accent,
                Severity::Note => NoticeTone::Neutral,
            };
            // Keep short findings beside the draft without nesting a notice
            // inside another frame. Longer explanations still get their full body.
            if !reading && single_note && n.body.is_none() {
                let color = match n.severity {
                    Severity::Warning => crate::theme::Tone::Warn,
                    Severity::Error => crate::theme::Tone::Danger,
                    _ => crate::theme::Tone::Accent,
                };
                frame = frame.child(
                    div()
                        .id("line-note-0")
                        .test_support()
                        .aria_label(format!("{} · {}", n.title, n.source))
                        .flex()
                        .items_center()
                        .gap(SPACE_8)
                        .ty(Ty::Control)
                        .text_color(skin.tone_ink(color, skin.ground(on)))
                        .child(
                            gpui_kit::component::Icon::new(gpui_kit::assets::IconName::CircleAlert)
                                .size(crate::design::ICON_SIZE_SMALL),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .child(n.title.clone()),
                        )
                        .child(
                            div()
                                .ty(Ty::Caption)
                                .text_color(skin.muted)
                                .child(n.source.clone()),
                        ),
                );
                continue;
            }
            // Without a body the source is the text; the title does not repeat it.
            let title = format!("{} · {}", n.title, n.source);
            let (title, text) = match n.body.clone() {
                Some(body) => (title, body),
                None => (n.title.clone(), n.source.clone()),
            };
            frame = frame.child(
                notice(
                    SharedString::from(format!("line-note-{ix}")),
                    tone,
                    text,
                    skin,
                )
                .title(title)
                .on(on),
            );
        }
        if let Some(r) = release {
            let stripe = r.release.map_or(skin.muted, |i| skin.release(i));
            frame =
                frame.child(
                    div()
                        .flex()
                        .items_stretch()
                        .gap(SPACE_4)
                        .child(
                            div()
                                .w(SPACE_4)
                                .flex_shrink_0()
                                .rounded(RADIUS_SM)
                                .bg(stripe),
                        )
                        .child(div().flex_1().min_w_0().child(
                            notice("line-release", NoticeTone::Neutral, r.label, skin).on(on),
                        )),
                );
        }
        let suggestions = Suggestions::new(&active.excerpts, &self.registry, skin);
        if !groups.is_empty() {
            let mut thread = div()
                .id("line-thread-scroll")
                .flex()
                .flex_col()
                .gap(SPACE_12)
                // The modal stops presses before they bubble to the window's
                // selection layer. Join that same selection inside the card.
                .when(self.thread_root.is_some(), |d| {
                    d.child(div().absolute().child(gpui_kit::base::TextSelectionLayer))
                })
                .when(!reading, |d| {
                    d.max_h(TEXT_PANE_MAX_HEIGHT)
                        .track_scroll(&self.thread_scroll)
                        .overflow_y_scroll()
                });
            for group in groups {
                let root = &comments[group.root];
                let location = active.threads.location(root.root_id);
                if together && let ThreadLocation::Line(p) = &location {
                    thread = thread.child(crate::design::section_label(
                        ("conversation-range", root.root_id as usize),
                        p.side.span(root.start_line.unwrap_or(p.line), p.line),
                        skin,
                        on,
                    ));
                }
                thread = thread.children(self.thread_excerpt(group));
                let target = self.thread_source(group, true);
                for &index in &group.messages {
                    let c = &comments[index];
                    let parts = active.threads.message(&active.snapshot, index);
                    let body = parts.iter().enumerate().filter_map(|(i, part)| match part {
                        ThreadPart::Markdown(text) if text.source.trim().is_empty() => None,
                        ThreadPart::Markdown(text) => Some(suggestions.paragraph(
                            format!("thread-body-{index}-{i}"),
                            &text.source,
                            on,
                        )),
                        ThreadPart::Suggestion(change) => suggestions.change(
                            format!("thread-change-{index}-{i}"),
                            target.as_ref().and_then(|src| src.replacement(change)),
                            &root.path,
                            change.text.clone(),
                        ),
                    });
                    thread = thread.child(
                        div()
                            .id(("line-thread-comment", c.id as usize))
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap(SPACE_4)
                            .flex_shrink_0()
                            .pb(SPACE_12)
                            .border_b_1()
                            .border_color(skin.border)
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap(SPACE_8)
                                    .child(
                                        div()
                                            .ty(Ty::Heading)
                                            .text_color(skin.ink(Ink::Text, skin.ground(on)))
                                            .child(c.author.clone()),
                                    )
                                    .when_some(c.created_at.as_deref(), |d, at| {
                                        d.child(
                                            div()
                                                .ty(Ty::Caption)
                                                .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                                                .child(short_timestamp(at)),
                                        )
                                    }),
                            )
                            .children(body),
                    );
                }
            }
            frame = frame.child(thread);
        }
        if source.is_some() && !reading {
            let toolbar = frame.next_body_index();
            frame = frame.track_scroll(&self.composer.body_scroll).children(
                self.comment_composer(self.busy || selected.is_some_and(|d| d.published), cx),
            );
            let error = selected.and_then(|d| self.draft_error(d));
            let warning = error.is_some();
            if let Some(message) = error {
                frame = frame.child(
                    notice(
                        "line-save-failed",
                        NoticeTone::Warning,
                        message.to_owned(),
                        skin,
                    )
                    .on(on),
                );
            }
            self.composer
                .reveal_body(toolbar, width, warning, window, cx);
            let retry = selected.is_some_and(|d| !d.is_saved() && !self.draft_pending(d));
            let discard_reason = selected.filter(|d| !d.is_saved()).map(|_| {
                if retry {
                    "Not saved. Save before discarding."
                } else {
                    "Saving… Wait to discard."
                }
            });
            let status = if selected.is_some_and(|d| d.published) {
                "Published comment"
            } else if let Some(reason) = discard_reason {
                reason
            } else if selected.is_some() {
                "Draft saved locally"
            } else {
                "Drafts remain on this device until you submit a review."
            };
            let confirming =
                selected.is_some_and(|d| self.discard_candidate.as_ref() == Some(&d.id));
            let actions = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(SPACE_8)
                .when(selected.is_some_and(|d| !d.published), |row| {
                    let discard = button(
                        "discard-line",
                        if confirming {
                            "Confirm Discard"
                        } else {
                            "Discard"
                        },
                        skin,
                    )
                    .style(if confirming {
                        ButtonStyle::Danger
                    } else {
                        ButtonStyle::Quiet
                    })
                    .on(on)
                    .on_click(cx.listener(|a, _, w, c| {
                        if a.discard_selected(c) {
                            a.command(Command::Cancel, w, c);
                        }
                    }));
                    row.child(if let Some(reason) = discard_reason {
                        discard.disabled(reason).reason_elsewhere(|_, _, _| {})
                    } else {
                        discard
                    })
                })
                .when(retry, |row| {
                    row.child(
                        button("retry-line-save", "Retry Saving", skin)
                            .focus_handle(&self.composer.retry_focus)
                            .on(on)
                            .on_click(cx.listener(|a, _, w, c| a.retry_selected(w, c))),
                    )
                })
                .child(
                    button("done-line", "Done", skin)
                        .style(ButtonStyle::Primary)
                        .on(on)
                        .tooltip(format!(
                            "Close · {}",
                            crate::commands::display_key("primary-enter")
                        ))
                        .on_click(cx.listener(|a, _, w, c| a.command(Command::Cancel, w, c))),
                );
            let stack = width < PICKER_WIDTH && (retry || confirming);
            frame = frame.footer(
                div()
                    .flex()
                    .gap(SPACE_8)
                    .when(stack, |d| d.flex_col())
                    .when(!stack, |d| d.items_center())
                    .child(
                        div()
                            .debug_selector(|| "draft-status".into())
                            .when(!stack, |d| d.flex_1().min_w_0())
                            .ty(Ty::Caption)
                            .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                            .child(status),
                    )
                    .child(actions),
            );
        } else if source.is_none() {
            frame = frame.child(empty(
                "line-outside-revision",
                "This thread’s location could not be verified in the loaded diff.",
                skin,
                on,
            ));
        }
        div()
            .id("line-comment-layer")
            // Single-line inputs also bind Tab to indentation. Only the textarea
            // enters the picker; inside it, follow the rendered, enabled tab stops.
            .when_some(menu, |layer, step| {
                let enter = move |a: &mut Self,
                                  backwards,
                                  w: &mut Window,
                                  c: &mut Context<Self>| {
                    if a.composer.menu_focus.contains_focused(w, c) {
                        crate::design::a11y::cycle_focus(&a.composer.menu_focus, backwards, w, c);
                    } else if step == SlashMenu::Table {
                        let field = if backwards {
                            &a.composer.table_rows_input
                        } else {
                            &a.composer.table_columns_input
                        };
                        field.read(c).focus_handle(c).focus(w, c);
                    } else if step == SlashMenu::Replies {
                        let count = a.settings.saved_replies.len();
                        let index = match a.composer.comment_slash_index {
                            0 if backwards => count,
                            0 => count.min(1),
                            current => current,
                        };
                        a.composer.reply_controls[index].focus(w, c);
                    } else if step == SlashMenu::Language {
                        a.composer.menu_back.focus(w, c);
                    } else {
                        a.escape_panel(w, c);
                    }
                    c.stop_propagation();
                };
                layer
                    .capture_action(cx.listener(
                        move |a, _: &gpui_kit::component::input::IndentInline, w, c| {
                            enter(a, false, w, c)
                        },
                    ))
                    .capture_action(cx.listener(
                        move |a, _: &gpui_kit::component::input::OutdentInline, w, c| {
                            enter(a, true, w, c)
                        },
                    ))
            })
            .absolute()
            .inset_0()
            .when(self.thread_root.is_some(), |d| {
                // A focused Markdown view would trim and copy before the modal.
                d.capture_action(move |_: &gpui_kit::base::input::Copy, _, cx| suggestions.copy(cx))
            })
            .when(reading, |d| {
                d.on_key_down(cx.listener(move |a, e: &KeyDownEvent, _, c| {
                    let mut offset = a.thread_scroll.offset();
                    match e.keystroke.key.as_str() {
                        "down" => offset.y -= px(40.),
                        "up" => offset.y += px(40.),
                        "pagedown" | "space" => offset.y -= px(reader_height * 0.8),
                        "pageup" => offset.y += px(reader_height * 0.8),
                        "home" => offset.y = px(0.),
                        "end" => offset.y = px(-1_000_000.),
                        _ => return,
                    }
                    a.thread_scroll.set_offset(offset);
                    c.stop_propagation();
                    c.notify();
                }))
            })
            .child(frame)
            .into_any_element()
    }
}
