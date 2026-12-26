//! The pinned and transient file trees share one review header. File actions
//! belong to the reader and stay in the window bar when the tree goes away.
use super::*;
use crate::design::{RADIUS_LG, SPACE_2, SPACE_6, TEXT_EDGE, with_pointer_tooltip};
use crate::review_panels::ContextKind;
use diffz_core::review_details::ReviewDecision;

pub(super) fn identity(snapshot: &Snapshot) -> String {
    let Some(r) = &snapshot.remote else {
        return "Local".into();
    };
    let repo = &r.repository;
    let name = format!("{}/{}", repo.owner, repo.name);
    if r.entire.is_some() {
        format!("{name} Change #{}", r.pr)
    } else if r.pr == 0 {
        name
    } else if r.provider == diffz_core::domain::ProviderId::GITLAB {
        format!("{name} !{}", r.pr)
    } else {
        format!("{name} #{}", r.pr)
    }
}

impl Workbench {
    pub(super) fn tool(
        &self,
        id: &'static str,
        icon: IconName,
        label: &'static str,
        command: Command,
        cx: &mut Context<Self>,
    ) -> crate::design::Button {
        icon_button(id, icon, label, self.skin().reader_rail())
            .style(ButtonStyle::Quiet)
            .on(Ground::Surface)
            .tooltip(tip(label, command))
            .on_click(cx.listener(move |a, _, w, c| a.command(command, w, c)))
    }

    /// Whether Home's content can start at the top of the window. Window buttons need a bar
    /// above it, on the right or, with the sidebar hidden, on the left.
    pub(crate) fn home_raised(&self, window: &Window) -> bool {
        !draws_window_buttons(window)
            && (self.home.rail_visible || traffic_lights(window) == px(0.))
    }

    /// The bar above Home's sidebar, which also moves the window.
    pub(crate) fn home_sidebar_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let inset = traffic_lights(window);
        TitleBar::new()
            .pl(inset)
            .h(BAR_HEIGHT + SPACE_8)
            .bg(transparent_black())
            .border_b_0()
            .child(
                div()
                    .pt(SPACE_8)
                    .child(self.home_actions(crate::home::rail::RAIL_WIDTH - inset, cx)),
            )
            .into_any_element()
    }

    pub(super) fn home_actions(&self, width: Pixels, cx: &mut Context<Self>) -> Div {
        // A pending count makes Outbox wider than an icon.
        let pending = crate::home_state::pending_outbox_count(&self.outbox) > 0;
        let room = width - if pending { px(24.) } else { px(0.) };
        div()
            .h_flex()
            .h(BAR_HEIGHT)
            .w(width)
            .gap(SPACE_6)
            .px(SPACE_8)
            .child(self.home_rail_toggle(cx))
            .child(self.tool(
                "open",
                IconName::FolderOpen,
                "Open source",
                Command::Open,
                cx,
            ))
            .when(self.home.rail_visible, |d| d.child(div().flex_1()))
            .child(self.outbox_button(cx))
            .when(room >= px(170.), |d| {
                d.child(self.tool(
                    "themes",
                    IconName::Palette,
                    "Appearance…",
                    Command::Themes,
                    cx,
                ))
            })
            .when(room >= px(202.), |d| {
                d.child(self.tool(
                    "commands",
                    IconName::Command,
                    "Command palette",
                    Command::Palette,
                    cx,
                ))
            })
            .child(self.tool(
                "theme",
                if self.dark {
                    IconName::Sun
                } else {
                    IconName::Moon
                },
                "Toggle appearance",
                Command::Theme,
                cx,
            ))
    }

    pub(crate) fn home_rail_toggle(&self, cx: &mut Context<Self>) -> crate::design::Button {
        self.tool(
            "home-rail-toggle",
            IconName::PanelLeft,
            "Toggle sidebar",
            Command::Files,
            cx,
        )
    }

    pub(super) fn reader_bar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let pinned = self.files_visible;
        let framed = !self.floating_inspector(window);
        let inset = f32::from(traffic_lights(window));
        let rail = if pinned { self.files_width - inset } else { 0. };
        let native = if draws_window_buttons(window) {
            120.
        } else {
            0.
        };
        let width = f32::from(window.viewport_size().width) - rail - inset - native;
        let (toolbar, height) = self.toolbar(width, cx);
        let actions = div()
            .h_flex()
            .h(BAR_HEIGHT)
            .self_start()
            .gap(SPACE_6)
            .px(SPACE_8)
            .flex_shrink_0()
            .when(pinned, |d| d.w(px(rail)))
            .child(self.files_toggle(cx))
            .when(pinned, |d| {
                d.child(self.tool("reader-home", IconName::House, "Home", Command::Home, cx))
                    .when(rail >= 150., |d| {
                        d.child(self.tool(
                            "open",
                            IconName::FolderOpen,
                            "Open source",
                            Command::Open,
                            cx,
                        ))
                    })
                    .child(div().flex_1())
                    .when(rail >= 212., |d| {
                        d.child(self.tool(
                            "switch-review",
                            IconName::Clock,
                            "Recent reviews",
                            Command::Recent,
                            cx,
                        ))
                    })
                    .when(rail >= 185., |d| {
                        d.child(self.tool(
                            "themes",
                            IconName::Palette,
                            "Appearance…",
                            Command::Themes,
                            cx,
                        ))
                    })
                    .when(rail >= 116., |d| {
                        d.child(self.tool(
                            "theme",
                            if self.dark {
                                IconName::Sun
                            } else {
                                IconName::Moon
                            },
                            "Toggle appearance",
                            Command::Theme,
                            cx,
                        ))
                    })
            });
        // The kit inserts native window buttons on either edge. Paint the
        // frame behind the title bar so its sides line up with the source
        // independently of the platform's button layout.
        let titlebar = TitleBar::new()
            .pl(px(inset))
            .h(height + SPACE_8)
            .bg(transparent_black())
            .border_b_0()
            .on_close_window(cx.listener(|a, _, window, cx| {
                if a.can_close(Some(window), cx) {
                    window.remove_window();
                }
            }))
            .child(
                div().relative().flex_1().min_w_0().h_full().child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .h_flex()
                        .when(pinned, |d| d.child(actions))
                        .when(!pinned, |d| d.pl(SPACE_8))
                        .pr(SPACE_8)
                        .pt(SPACE_8)
                        .child(toolbar)
                        .when(self.review_dock(window).is_some(), |d| {
                            d.child(self.review_backdrop(cx))
                        }),
                ),
            );
        div()
            .relative()
            .flex_shrink_0()
            .bg(skin.reader_rail().surface)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .left(if pinned { px(self.files_width) } else { px(0.) })
                    .bg(skin.surface)
                    .border_color(skin.border)
                    .when(framed, |d| {
                        d.mt(SPACE_8)
                            .mr(SPACE_8)
                            .when(!pinned, |d| d.ml(SPACE_8))
                            .rounded_t(RADIUS_LG)
                            .border_color(skin.workspace_edge())
                            .border_t_1()
                            .border_l_1()
                            .border_r_1()
                            .when(!skin.is_dark(), |d| d.border_b_1())
                    })
                    .when(!framed, |d| d.border_b_1()),
            )
            .child(titlebar)
            .into_any_element()
    }

    pub(super) fn files_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("files-hover")
            .flex_shrink_0()
            .on_hover(cx.listener(|a, hovered: &bool, w, c| {
                let close = a.files_peek.hover_button(*hovered, a.files_visible);
                a.files_peek_hovered(close, w, c);
            }))
            .child(self.tool(
                "files",
                IconName::PanelLeft,
                "Toggle file tree",
                Command::Files,
                cx,
            ))
    }

    pub(super) fn review_identity(&self, in_tree: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(active) = self.active.as_ref() else {
            return div().into_any_element();
        };
        let snapshot = &active.snapshot;
        let skin = if in_tree {
            self.skin().reader_rail()
        } else {
            self.skin()
        };
        let name = if !in_tree && snapshot.remote.is_none() {
            snapshot.title.clone()
        } else {
            identity(snapshot)
        };
        let source = source_label(snapshot.remote.as_ref());
        let label = if snapshot.remote.is_some() {
            format!("{source} · {name}")
        } else {
            name.clone()
        };
        with_pointer_tooltip(
            div()
                .id(if in_tree {
                    "source-chip"
                } else {
                    "toolbar-source"
                })
                .test_support()
                .role(Role::Button)
                .aria_label(label.clone())
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .h_flex()
                .gap(SPACE_6)
                .min_w_0()
                .px(SPACE_4)
                .rounded(crate::design::RADIUS_SM)
                .focus_visible(move |s| s.shadow(crate::design::focus_ring(skin, Ground::Surface)))
                .hover(move |s| s.bg(skin.control_hover(Ground::Surface)))
                .text_color(skin.ink(Ink::Muted, skin.surface))
                .ty(Ty::Control)
                .child(
                    Icon::new(if snapshot.remote.is_some() {
                        IconName::GitPullRequest
                    } else {
                        IconName::GitBranch
                    })
                    .size(ICON_SIZE)
                    .text_color(skin.tone_ink(Tone::Ok, skin.surface)),
                )
                .child(div().truncate().min_w_0().child(name))
                .when(in_tree, |d| {
                    d.child(Icon::new(IconName::ChevronDown).size(crate::design::ICON_SIZE_SMALL))
                })
                .on_click(cx.listener(move |a, _, w, c| {
                    c.stop_propagation();
                    if in_tree {
                        a.show_recents(w, c)
                    } else {
                        a.inspector_visible = true;
                        a.choose_kind(ContextKind::Description, w, c);
                    }
                })),
            if in_tree {
                format!("{label} · Recent reviews").into()
            } else {
                snapshot.title.clone().into()
            },
            skin,
        )
        .into_any_element()
    }

    pub(super) fn review_header(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(active) = self.active.as_ref() else {
            return div().into_any_element();
        };
        let skin = self.skin().reader_rail();
        let ground = Ground::Surface;
        let snapshot = &active.snapshot;
        let state = state_chip(snapshot.remote.as_ref());
        let decision = snapshot.overview.decision;
        let author = snapshot.overview.author.as_ref();
        let scope = scope::github_pr(snapshot) || scope::local_compare(snapshot);
        let muted = skin.ink(Ink::Muted, skin.surface);
        let tip_context = gpui_kit::hash(&(
            &snapshot.id,
            author,
            window.viewport_size(),
            self.files_width.to_bits(),
            self.inspector_visible,
            self.dark,
        ));
        let summary = active
            .review_focus
            .clone()
            .filter(|_| window.viewport_size().height >= px(560.));
        let header = div()
            .v_flex()
            .flex_shrink_0()
            .gap(SPACE_6)
            .mx(SPACE_8)
            .py(SPACE_8)
            .border_b_1()
            .border_color(skin.border)
            .child(
                div()
                    .h_flex()
                    .px(SPACE_4)
                    .gap(SPACE_8)
                    .justify_between()
                    .child(self.review_identity(true, cx))
                    .when_some(self.displayed_stats(), |d, stats| {
                        let (adds, dels) = stats.totals;
                        d.child(
                            line_counts(adds, dels, skin, ground)
                                .id("review-counts")
                                .test_support(),
                        )
                    }),
            )
            .child(
                div()
                    .id("review-focus")
                    .test_support()
                    .debug_selector(|| "review-focus".into())
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(move |d| d.shadow(crate::design::focus_ring(skin, ground)))
                    .role(Role::Button)
                    .aria_label(format!(
                        "Open description · {}",
                        summary.as_deref().unwrap_or(&snapshot.title)
                    ))
                    .cursor_pointer()
                    .hover(move |s| s.bg(skin.control_hover(ground)))
                    .v_flex()
                    .rounded(crate::design::RADIUS_MD)
                    .px(SPACE_8)
                    .py(SPACE_4)
                    .gap(SPACE_2)
                    .child(
                        div()
                            .h_flex()
                            .gap(SPACE_4)
                            .text_color(muted)
                            .child(
                                review_title(
                                    "review-title",
                                    snapshot_title(snapshot),
                                    skin.ink(Ink::Text, skin.surface),
                                )
                                .test_support()
                                .flex_1(),
                            )
                            .child(
                                Icon::new(IconName::ChevronRight)
                                    .size(crate::design::ICON_SIZE_SMALL),
                            ),
                    )
                    .when_some(summary, |d, text| {
                        d.child(
                            div()
                                .ty(Ty::Body)
                                .text_color(muted)
                                .text_ellipsis()
                                .line_clamp(2)
                                .overflow_hidden()
                                .child(text),
                        )
                    })
                    .on_click(cx.listener(|a, _, w, c| {
                        a.inspector_visible = true;
                        a.choose_kind(ContextKind::Description, w, c);
                    })),
            );
        let chips = state
            .map(|(label, tone)| {
                chip("state-chip", label, tone, skin, ground)
                    .flex_shrink_0()
                    .test_support()
                    .into_any_element()
            })
            .into_iter()
            .chain(decision.map(|decision| {
                let tone = match decision {
                    ReviewDecision::Approved => Tone::Ok,
                    ReviewDecision::ChangesRequested => Tone::Danger,
                };
                chip("decision-chip", decision.label(), Some(tone), skin, ground)
                    .flex_shrink_0()
                    .test_support()
                    .into_any_element()
            }))
            .collect::<Vec<_>>();
        header
            .when(scope || author.is_some() || !chips.is_empty(), |d| {
                d.child(
                    div()
                        .id(("review-heading", tip_context))
                        .h_flex()
                        .flex_wrap()
                        .px(if scope { SPACE_8 - TEXT_EDGE } else { SPACE_8 })
                        .gap(SPACE_4)
                        .when(scope, |d| {
                            d.child(
                                bar_button(
                                    "review-scope",
                                    if self.files_width < 222. {
                                        "All…"
                                    } else {
                                        "Everything…"
                                    },
                                    skin,
                                    ground,
                                )
                                .quiet_at_text_edge()
                                .a11y_label("Review scope: Everything")
                                .when(self.panel == Panel::None, |b| {
                                    b.tooltip(tip("Review scope: Everything", Command::Scope))
                                })
                                .focus_handle(&self.scope_focus)
                                .on_click(cx.listener(|a, _, w, c| a.scope_from_title(w, c))),
                            )
                            .child(div().flex_1())
                        })
                        .children(chips)
                        .when_some(author, |d, author| {
                            let label = format!("by {author}");
                            d.child(
                                div()
                                    .id("review-author")
                                    .role(Role::Label)
                                    .aria_label(label.clone())
                                    .min_w_0()
                                    .truncate()
                                    .ty(Ty::Caption)
                                    .text_color(muted)
                                    .child(label)
                                    .when(self.allow_byline_tip(window, cx), |el| {
                                        with_title_bar_tooltip(
                                            el,
                                            author.clone().into(),
                                            skin,
                                            px(0.),
                                        )
                                    })
                                    .test_support(),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

impl Workbench {
    pub(crate) fn progress_feedback(&self) -> bool {
        let status = self.footer_status();
        status == "Saving…"
            || status.starts_with("Source unchanged")
            || self.loading_request.is_some()
    }

    fn review_progress(&self) -> impl IntoElement + use<> {
        let skin = self.skin().reader_rail();
        let (done, total) = self.active.as_ref().map_or((0, 0), |a| a.progress);
        let label = format!("{done}/{total} reviewed");
        // Small reviews have a notch per file. Large ones cost one track.
        let status = self.footer_status();
        let feedback = self.progress_feedback();
        let segments = if (1..=10).contains(&total) { total } else { 1 };
        div()
            .h_flex()
            .flex_1()
            .gap(SPACE_8)
            .min_w_0()
            .when(feedback, |d| {
                d.child(with_pointer_tooltip(
                    div()
                        .id("review-status")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Ty::Caption)
                        .text_color(skin.ink(Ink::Muted, skin.surface))
                        .child(status.to_owned()),
                    status.to_owned().into(),
                    skin,
                ))
            })
            .when(!feedback, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .gap(SPACE_2)
                        .children((0..segments).map(move |i| {
                            let fraction = if segments == 1 {
                                done as f32 / total.max(1) as f32
                            } else {
                                f32::from(i < done)
                            };
                            div()
                                .flex_1()
                                .h(SPACE_4)
                                .rounded(SPACE_2)
                                .bg(skin.border)
                                .child(
                                    div()
                                        .h_full()
                                        .rounded(SPACE_2)
                                        .bg(skin.positive)
                                        .w(relative(fraction)),
                                )
                        })),
                )
            })
            .child(
                div()
                    .id("review-progress")
                    .test_support()
                    .debug_selector(|| "review-progress".into())
                    .role(Role::Label)
                    .aria_label(label.clone())
                    .flex_shrink_0()
                    .ty(Ty::Caption)
                    .text_color(skin.ink(Ink::Muted, skin.surface))
                    .child(label),
            )
    }

    pub(super) fn outbox_button(&self, cx: &mut Context<Self>) -> crate::design::Button {
        let pending = crate::home_state::pending_outbox_count(&self.outbox);
        let label = if pending > 0 {
            format!("Outbox ({pending})")
        } else {
            "Outbox".into()
        };
        let b = if pending > 0 {
            bar_button(
                "outbox",
                pending.to_string(),
                self.skin().reader_rail(),
                Ground::Surface,
            )
            .icon(IconName::Inbox)
        } else {
            icon_button(
                "outbox",
                IconName::Inbox,
                label.clone(),
                self.skin().reader_rail(),
            )
            .style(ButtonStyle::Quiet)
            .on(Ground::Surface)
        };
        b.a11y_label(label.clone())
            .tooltip(format!("{label} · Local submission history"))
            .on_click(cx.listener(|a, _, w, c| {
                a.remember_panel_opener(w, c);
                a.set_panel(Panel::Outbox);
                a.panel_focus.focus(w, c);
                a.refresh_outbox(c);
                c.notify();
            }))
    }

    pub(super) fn review_links(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin().reader_rail();
        let labelled = self.files_width >= 240.;
        let shown = self.inspector_visible.then(|| self.shown_kind());
        let mut links = div()
            .flex()
            .gap(SPACE_4)
            .pb(SPACE_8)
            .when(labelled, |d| d.ml(TEXT_EDGE - SPACE_8));
        for (id, icon, label, command) in [
            (
                "notes",
                IconName::PanelRight,
                "Overview",
                Command::Inspector,
            ),
            ("lenses", IconName::Layers, "Lenses", Command::ShowLenses),
            (
                "artifacts",
                IconName::Box,
                "Artifacts",
                Command::ShowArtifacts,
            ),
        ] {
            if command == Command::ShowArtifacts && !self.is_github_pr_review() {
                continue;
            }
            let open = shown.is_some_and(|kind| match kind {
                ContextKind::Lenses => command == Command::ShowLenses,
                ContextKind::Artifacts => command == Command::ShowArtifacts,
                _ => command == Command::Inspector,
            });
            let link = if labelled {
                bar_button(id, label, skin, Ground::Surface)
                    .tooltip(tip(label, command))
                    .on_click(cx.listener(move |a, _, w, c| a.command(command, w, c)))
            } else {
                self.tool(id, icon, label, command, cx)
            };
            links = links.child(link.selected(open));
        }
        div()
            .v_flex()
            .flex_shrink_0()
            .px(SPACE_12)
            .pt(SPACE_4)
            .child(links)
            .child(
                div()
                    .h_flex()
                    .border_t_1()
                    .border_color(skin.border)
                    .gap(SPACE_8)
                    .py(SPACE_8)
                    .child(self.review_progress())
                    .child(self.outbox_button(cx)),
            )
            .into_any_element()
    }

    pub(super) fn file_navigation(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin().reader_rail();
        let files = &self.tree().visible_files;
        let wide = window.viewport_size().width >= px(820.);
        let threads = self
            .active
            .as_ref()
            .zip(self.viewport.as_ref())
            .and_then(|(a, v)| {
                let stats = a.stats.files.get(&v.borrow().file)?;
                let path = a.snapshot.patch.files.get(stats.index)?.display_path();
                a.threads.counts().get(&path).copied()
            });
        let index = self.viewport.as_ref().and_then(|v| {
            let v = v.borrow();
            files.iter().position(|id| *id == v.file)
        });
        let position = index.map_or_else(
            || diffz_core::plural::count(files.len(), "file", "files"),
            |i| format!("{} of {}", i + 1, files.len()),
        );
        div()
            .id("file-navigation")
            .test_support()
            .flex_shrink_0()
            .h_flex()
            .h(BAR_HEIGHT + SPACE_8)
            .px(SPACE_12)
            .gap(SPACE_8)
            .bg(skin.surface)
            .ty(Ty::Caption)
            .text_color(skin.ink(Ink::Muted, skin.surface))
            .child(
                div()
                    .id("file-picker")
                    .on_hover(cx.listener(|a, over: &bool, w, c| {
                        if !over && a.files_peek.shown() {
                            let close = a.files_peek.closing();
                            a.files_peek_hovered(close, w, c);
                        }
                    }))
                    .child(
                        bar_button("show-files", "Files", skin, Ground::Surface)
                            .icon(IconName::List)
                            .tooltip("Choose a changed file")
                            .on_click(cx.listener(|a, _, w, c| {
                                if a.files_peek.shown() {
                                    a.reset_files_peek();
                                    a.diff_focus.focus(w, c);
                                } else {
                                    a.files_peek.open = true;
                                    a.browser.focus.focus(w, c);
                                }
                                c.notify();
                            })),
                    ),
            )
            .child(div().w(px(190.)).h_flex().child(self.review_progress()))
            .child(div().flex_1())
            .child(self.tool(
                "overview",
                IconName::PanelRight,
                "Overview",
                Command::Inspector,
                cx,
            ))
            .child(
                if let Some(n) = threads.filter(|_| wide) {
                    bar_button(
                        "comments",
                        diffz_core::plural::count(n, "thread", "threads"),
                        skin,
                        Ground::Surface,
                    )
                    .icon(AppIcon::MessageSquare)
                } else {
                    icon_button("comments", AppIcon::MessageSquare, "Comments", skin)
                        .style(ButtonStyle::Quiet)
                        .on(Ground::Surface)
                }
                .tooltip("Comments")
                .on_click(cx.listener(|a, _, w, c| {
                    a.inspector_visible = true;
                    a.choose_kind(ContextKind::Comments, w, c);
                })),
            )
            .child(if wide {
                bar_button("lenses", "Lenses", skin, Ground::Surface)
                    .icon(IconName::Layers)
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::ShowLenses, w, c)))
            } else {
                self.tool(
                    "lenses",
                    IconName::Layers,
                    "Lenses",
                    Command::ShowLenses,
                    cx,
                )
            })
            .child(self.outbox_button(cx))
            .child(div().w(px(1.)).h(ICON_SIZE).bg(skin.border))
            .child(
                self.tool(
                    "previous-file",
                    IconName::ChevronLeft,
                    "Previous file",
                    Command::PreviousFile,
                    cx,
                )
                .when(files.is_empty() || index == Some(0), |b| {
                    b.disabled("No previous file").reason_in_tooltip()
                }),
            )
            .child(position)
            .child(
                self.tool(
                    "next-file",
                    IconName::ChevronRight,
                    "Next file",
                    Command::NextFile,
                    cx,
                )
                .when(
                    files.is_empty() || index == files.len().checked_sub(1),
                    |b| b.disabled("No next file").reason_in_tooltip(),
                ),
            )
            .into_any_element()
    }
}
