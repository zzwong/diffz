use super::state::{
    HomeNav, HomeRow, briefing_visible, build_home_rows, clamp_selection, format_relative_age,
    needs_github_signin, now_unix_secs, pending_outbox_count,
};
use crate::app::{Panel, Workbench};
use diffz_core::{domain::ProviderId, provider::OpenRequest, review_details::ReviewDecision};
use gpui_kit::component::{Sizable, StyledExt, button::*, input::Input, spinner::Spinner};
use gpui_kit::{prelude::*, *};

impl Workbench {
    pub(crate) fn home_center(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let query = self.home.omnibox_input.read(cx).value().to_string();
        let detected = self.services.detect(query.trim());
        let rows = build_home_rows(
            &self.home.nav,
            &query,
            &self.settings.home,
            &self.home.cache,
            &self.recent,
            &self.home.local_summaries,
        );
        let now = now_unix_secs();
        let (brief_on, _) = briefing_visible(
            self.settings.home.show_briefing,
            self.home.briefing_overlay_open,
            f32::from(window.viewport_size().width),
        );

        let toprow = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.home.omnibox_input)),
            )
            .when_some(detected, |d, det| {
                d.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .text_size(px(11.))
                        .bg(skin.accent.opacity(0.14))
                        .text_color(skin.accent)
                        .child(format!("{} · ↵", det.label)),
                )
            })
            .child(
                Button::new("home-top-customize")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .when(self.home.customize_open, |b| {
                        b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                    })
                    .label("Customize")
                    .tooltip("Customize Home (,)")
                    .on_click(cx.listener(|a, _, _, c| {
                        a.home.customize_open = !a.home.customize_open;
                        c.notify();
                    })),
            )
            .child(
                Button::new("home-top-briefing")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .when(brief_on, |b| {
                        b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                    })
                    .label("Briefing (I)")
                    .tooltip("Toggle PR briefing pane (I)")
                    .on_click(cx.listener(|a, _, w, c| a.toggle_home_briefing(w, c))),
            );

        let mut content = div()
            .id("home-center-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2();

        if self.home.nav == HomeNav::Inbox {
            let pending_outbox = pending_outbox_count(&self.outbox);
            if pending_outbox > 0 {
                content = content.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(skin.warning.opacity(0.45))
                        .bg(skin.warning.opacity(0.09))
                        .child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .text_size(px(10.5))
                                .bg(skin.warning.opacity(0.18))
                                .text_color(skin.warning)
                                .child("Outbox"),
                        )
                        .child(div().flex_1().min_w_0().text_size(px(12.5)).child(format!(
                            "{pending_outbox} review{} may need reconciling before sending again.",
                            if pending_outbox == 1 { "" } else { "s" }
                        )))
                        .child(
                            Button::new("home-outbox-open")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Review")
                                .on_click(cx.listener(|a, _, w, c| {
                                    a.return_focus = w.focused(c);
                                    a.set_panel(Panel::Outbox);
                                    a.panel_focus.focus(w, c);
                                    a.refresh_outbox(c);
                                    c.notify();
                                })),
                        ),
                );
            }

            if self.home.offline && !needs_github_signin(&self.home.health) {
                content = content.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(skin.border)
                        .bg(skin.surface)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .text_color(skin.muted)
                                .child("Offline — showing cached reviews and local repositories."),
                        )
                        .child(
                            Button::new("home-offline-retry")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Retry")
                                .on_click(cx.listener(|a, _, _, c| {
                                    a.refresh_home_data(true, c);
                                })),
                        ),
                );
            }

            if self.settings.home.show_continue_strip
                && let Some(top) = self.recent.first().cloned()
            {
                let top_id = top.id.clone();
                let fresh = self
                    .home
                    .freshness
                    .get(&top.id)
                    .filter(|f| f.newer_available);
                let age = format_relative_age(top.updated_at, now);
                let progress = if top.total_files > 0 {
                    format!("{}/{} files", top.reviewed_files, top.total_files)
                } else {
                    String::new()
                };
                let drafts_text = if top.draft_count > 0 {
                    format!(
                        "{} draft{}",
                        top.draft_count,
                        if top.draft_count == 1 { "" } else { "s" }
                    )
                } else {
                    String::new()
                };
                let details: Vec<String> = [progress, drafts_text, age]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                let latest_req = top
                    .provider
                    .as_ref()
                    .zip(top.repo_slug.as_ref())
                    .zip(top.pr_number)
                    .map(|((p, slug), num)| OpenRequest::Remote {
                        provider: p.clone(),
                        address: if *p == ProviderId::GITLAB {
                            format!("{slug}!{num}")
                        } else {
                            format!("{slug}#{num}")
                        },
                    });
                content = content.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(skin.accent.opacity(0.35))
                        .bg(skin.accent.opacity(0.08))
                        .child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .text_size(px(10.5))
                                .bg(skin.accent.opacity(0.15))
                                .text_color(skin.accent)
                                .child("Pick up where you left off"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .text_size(px(12.5))
                                .child(if details.is_empty() {
                                    top.title.clone()
                                } else {
                                    format!("{} · {}", top.title, details.join(" · "))
                                }),
                        )
                        .when_some(fresh, |d, f| {
                            d.child(div().text_size(px(11.)).text_color(skin.accent).child(
                                match f.ahead_commits {
                                    Some(n) if n > 0 => format!("+{n} new"),
                                    _ => "new revision".into(),
                                },
                            ))
                        })
                        .child(
                            Button::new("home-resume-top")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Resume")
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.open(OpenRequest::Resume(top_id.clone()), false, c);
                                })),
                        )
                        .when(fresh.is_some() && latest_req.is_some(), |d| {
                            let req = latest_req.unwrap();
                            d.child(
                                Button::new("home-open-latest-top")
                                    .cursor_pointer()
                                    .primary()
                                    .small()
                                    .label("Open latest")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.open(req.clone(), false, c);
                                    })),
                            )
                        })
                        .child(
                            Button::new("home-continue-all")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label(format!("All {} →", self.recent.len()))
                                .on_click(cx.listener(|a, _, _, c| {
                                    a.home.nav = HomeNav::Continue;
                                    a.home.selected = 0;
                                    c.notify();
                                })),
                        ),
                );
            }

            if needs_github_signin(&self.home.health) {
                content = content.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .items_stretch()
                        .gap_3()
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w(px(240.))
                                .gap_2()
                                .p_3()
                                .rounded_md()
                                .border_1()
                                .border_color(skin.border)
                                .bg(skin.surface)
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(skin.muted)
                                        .child("GITHUB · NEEDS SIGN-IN"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(skin.muted)
                                        .child("diffz reads PRs through the gh CLI. Nothing is written without a preview."),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_2()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(skin.border)
                                        .bg(skin.base)
                                        .child(
                                            div()
                                                .flex_1()
                                                .font_family(crate::theme::code_font())
                                                .text_size(px(12.))
                                                .child("gh auth login"),
                                        )
                                        .child(
                                            Button::new("home-copy-gh-login")
                                                .cursor_pointer()
                                                .ghost()
                                                .small()
                                                .label("Copy")
                                                .on_click(cx.listener(|a, _, _, c| {
                                                    c.write_to_clipboard(ClipboardItem::new_string(
                                                        "gh auth login".into(),
                                                    ));
                                                    a.status = "Copied “gh auth login”".into();
                                                    c.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    Button::new("home-recheck-health")
                                        .cursor_pointer()
                                        .ghost()
                                        .small()
                                        .label("Re-check")
                                        .on_click(cx.listener(|a, _, _, c| {
                                            a.refresh_home_health(c);
                                            a.refresh_home_data(true, c);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w(px(240.))
                                .gap_2()
                                .p_3()
                                .rounded_md()
                                .border_1()
                                .border_color(skin.border)
                                .bg(skin.surface)
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(skin.muted)
                                        .child("WORKS RIGHT NOW"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(skin.muted)
                                        .child("Local repositories, patch files, and offline sample diffs need no account."),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            Button::new("home-sample-f01")
                                                .cursor_pointer()
                                                .ghost()
                                                .small()
                                                .label("Markdown")
                                                .on_click(cx.listener(|a, _, _, c| {
                                                    a.open(OpenRequest::Fixture("F01".into()), false, c);
                                                })),
                                        )
                                        .child(
                                            Button::new("home-sample-f07")
                                                .cursor_pointer()
                                                .ghost()
                                                .small()
                                                .label("Split diff")
                                                .on_click(cx.listener(|a, _, _, c| {
                                                    a.open(OpenRequest::Fixture("F07".into()), false, c);
                                                })),
                                        )
                                        .child(
                                            Button::new("home-sample-f18")
                                                .cursor_pointer()
                                                .ghost()
                                                .small()
                                                .label("Review flow")
                                                .on_click(cx.listener(|a, _, _, c| {
                                                    a.open(OpenRequest::Fixture("F18".into()), false, c);
                                                })),
                                        ),
                                ),
                        ),
                );
            } else if self.recent.is_empty() && !self.home.welcome_dismissed {
                content = content.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(skin.border)
                        .bg(skin.surface)
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.))
                                .child("Welcome to diffz. Read-only by default; nothing is written without a preview."),
                        )
                        .child(
                            Button::new("home-welcome-f01")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Try sample")
                                .on_click(cx.listener(|a, _, _, c| {
                                    a.open(OpenRequest::Fixture("F01".into()), false, c);
                                })),
                        )
                        .child(
                            Button::new("home-welcome-dismiss")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("×")
                                .on_click(cx.listener(|a, _, _, c| {
                                    a.home.welcome_dismissed = true;
                                    c.notify();
                                })),
                        ),
                );
            }
        }

        if let HomeNav::Repo { provider, slug } = &self.home.nav {
            let saved = self
                .settings
                .home
                .saved_repos
                .iter()
                .find(|r| r.provider == *provider && r.slug.eq_ignore_ascii_case(slug));
            let is_saved = saved.is_some();
            let local_path = saved.and_then(|r| r.local_path.clone());
            let toggle_provider = provider.clone();
            let toggle_slug = slug.clone();
            let starred_meta = self
                .home
                .cache
                .starred
                .iter()
                .find(|r| r.provider == *provider && r.slug.eq_ignore_ascii_case(slug));
            let default_branch = starred_meta
                .map_or("main", |r| r.default_branch.as_str())
                .to_string();

            content = content.child(
                div()
                    .h_flex()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(skin.border)
                    .bg(skin.surface)
                    .child(
                        div()
                            .font_family(crate::theme::code_font())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(slug.clone()),
                    )
                    .when_some(starred_meta, |d, meta| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .text_size(px(12.))
                                .text_color(skin.muted)
                                .child(meta.description.clone()),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("home-repo-save-toggle")
                            .cursor_pointer()
                            .ghost()
                            .small()
                            .when(is_saved, |b| {
                                b.bg(skin.accent.opacity(0.14)).text_color(skin.accent)
                            })
                            .label(if is_saved { "Saved" } else { "Save repo" })
                            .on_click(cx.listener(move |a, _, _, c| {
                                if is_saved {
                                    a.settings
                                        .home
                                        .remove_saved_repo(&toggle_provider, &toggle_slug);
                                } else {
                                    a.settings.home.add_saved_repo(
                                        toggle_provider.clone(),
                                        &toggle_slug,
                                        None,
                                    );
                                }
                                a.save_settings(c);
                                c.notify();
                            })),
                    )
                    .when_some(local_path, |d, root| {
                        let root_w = root.clone();
                        let root_s = root.clone();
                        let root_c = root.clone();
                        let base = default_branch.clone();
                        d.child(
                            Button::new("home-repo-worktree")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Worktree")
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.open(OpenRequest::LocalWorktree(root_w.clone()), false, c);
                                })),
                        )
                        .child(
                            Button::new("home-repo-staged")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Staged")
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.open(OpenRequest::LocalIndex(root_s.clone()), false, c);
                                })),
                        )
                        .child(
                            Button::new("home-repo-compare")
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label(format!("{default_branch}..HEAD"))
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.open(
                                        OpenRequest::LocalGit {
                                            root: root_c.clone(),
                                            base: base.clone(),
                                            head: "HEAD".into(),
                                        },
                                        false,
                                        c,
                                    );
                                })),
                        )
                    }),
            );
        }

        let selected_ix = clamp_selection(self.home.selected, rows.len());
        let mut last_section: Option<&'static str> = None;
        for (ix, (section, row)) in rows.iter().enumerate() {
            if let Some(sec) = section
                && last_section != Some(*sec)
            {
                last_section = Some(*sec);
                content = content.child(
                    div()
                        .px_1()
                        .pt_2()
                        .pb_0p5()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(skin.muted)
                        .child(sec.to_ascii_uppercase()),
                );
            }
            let selected = ix == selected_ix;
            let row_el = match row {
                HomeRow::Pr(pr) => {
                    let badge = if pr.provider == ProviderId::GITLAB {
                        "MR"
                    } else {
                        "PR"
                    };
                    let sep = if pr.provider == ProviderId::GITLAB {
                        "!"
                    } else {
                        "#"
                    };
                    let decision = pr.decision;
                    div()
                        .id(("home-row", ix))
                        .h_flex()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if selected {
                            skin.accent.opacity(0.4)
                        } else {
                            skin.base.opacity(0.)
                        })
                        .when(selected, |d| d.bg(skin.accent.opacity(0.12)))
                        .on_click(cx.listener(move |a, e: &ClickEvent, w, c| {
                            a.select_home_row(ix, e.click_count(), w, c);
                        }))
                        .child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(skin.border)
                                .text_size(px(10.))
                                .text_color(if pr.provider == ProviderId::GITLAB {
                                    skin.warning
                                } else {
                                    skin.muted
                                })
                                .child(badge),
                        )
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_ellipsis().child(pr.title.clone()))
                                .child(
                                    div()
                                        .text_ellipsis()
                                        .text_size(px(11.))
                                        .text_color(skin.muted)
                                        .child(format!(
                                            "{} {sep}{} · @{}",
                                            pr.repo_slug, pr.number, pr.author
                                        )),
                                ),
                        )
                        .when_some(decision, |d, dec| {
                            let fg = match dec {
                                ReviewDecision::Approved => skin.positive,
                                ReviewDecision::ChangesRequested => skin.negative,
                            };
                            d.child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .text_size(px(10.5))
                                    .bg(fg.opacity(0.12))
                                    .text_color(fg)
                                    .child(dec.label()),
                            )
                        })
                }
                HomeRow::Continue(s) => {
                    let age = format_relative_age(s.updated_at, now);
                    let fresh = self.home.freshness.get(&s.id).filter(|f| f.newer_available);
                    div()
                        .id(("home-row", ix))
                        .h_flex()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if selected {
                            skin.accent.opacity(0.4)
                        } else {
                            skin.base.opacity(0.)
                        })
                        .when(selected, |d| d.bg(skin.accent.opacity(0.12)))
                        .on_click(cx.listener(move |a, e: &ClickEvent, w, c| {
                            a.select_home_row(ix, e.click_count(), w, c);
                        }))
                        .child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(skin.border)
                                .text_size(px(10.))
                                .text_color(skin.muted)
                                .child(if s.local_path.is_some() { "GIT" } else { "PR" }),
                        )
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_ellipsis().child(s.title.clone()))
                                .child(div().text_size(px(11.)).text_color(skin.muted).child(
                                    if age.is_empty() {
                                        "saved review".into()
                                    } else {
                                        format!("last opened {age}")
                                    },
                                )),
                        )
                        .when(s.total_files > 0, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(skin.muted)
                                    .child(format!("{}/{}", s.reviewed_files, s.total_files)),
                            )
                        })
                        .when(s.draft_count > 0, |d| {
                            d.child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .text_size(px(10.5))
                                    .bg(skin.warning.opacity(0.15))
                                    .text_color(skin.warning)
                                    .child(format!(
                                        "{} draft{}",
                                        s.draft_count,
                                        if s.draft_count == 1 { "" } else { "s" }
                                    )),
                            )
                        })
                        .when(fresh.is_some(), |d| {
                            d.child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .text_size(px(10.5))
                                    .bg(skin.accent.opacity(0.14))
                                    .text_color(skin.accent)
                                    .child("new commits"),
                            )
                        })
                }
                HomeRow::Local(l) => {
                    let root_w = l.path.clone();
                    let root_s = l.path.clone();
                    div()
                        .id(("home-row", ix))
                        .h_flex()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .border_1()
                        .border_color(if selected {
                            skin.accent.opacity(0.4)
                        } else {
                            skin.base.opacity(0.)
                        })
                        .when(selected, |d| d.bg(skin.accent.opacity(0.12)))
                        .on_click(cx.listener(move |a, e: &ClickEvent, w, c| {
                            a.select_home_row(ix, e.click_count(), w, c);
                        }))
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .font_family(crate::theme::code_font())
                                        .text_ellipsis()
                                        .child(l.path.display().to_string()),
                                )
                                .child(div().text_size(px(11.)).text_color(skin.muted).child(
                                    if let Some(err) = &l.error {
                                        err.clone()
                                    } else if l.branch.is_empty() {
                                        "local repository".into()
                                    } else {
                                        format!(
                                            "{} · {} changed · {} staged",
                                            l.branch, l.dirty_count, l.staged_count
                                        )
                                    },
                                )),
                        )
                        .child(
                            Button::new(("home-local-wt", ix))
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Worktree")
                                .on_click(cx.listener(move |a, _, _, c| {
                                    c.stop_propagation();
                                    a.open(OpenRequest::LocalWorktree(root_w.clone()), false, c);
                                })),
                        )
                        .child(
                            Button::new(("home-local-st", ix))
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("Staged")
                                .on_click(cx.listener(move |a, _, _, c| {
                                    c.stop_propagation();
                                    a.open(OpenRequest::LocalIndex(root_s.clone()), false, c);
                                })),
                        )
                }
            };
            content = content.child(row_el.when(
                self.loading && self.is_opening(&row.open_request()),
                |row| {
                    row.child(
                        div()
                            .h_flex()
                            .flex_shrink_0()
                            .gap_1()
                            .px_1p5()
                            .rounded_md()
                            .bg(skin.accent.opacity(0.10))
                            .text_size(px(11.))
                            .text_color(skin.accent)
                            .child(Spinner::new().xsmall().color(skin.accent))
                            .child("Opening…"),
                    )
                },
            ));
        }

        if rows.is_empty()
            && let Some(label) = self.home.empty_loading_label()
        {
            content = content.child(
                div()
                    .h_flex()
                    .justify_center()
                    .gap_2()
                    .py_6()
                    .text_size(px(12.))
                    .text_color(skin.muted)
                    .child(Spinner::new().xsmall().color(skin.muted))
                    .child(label),
            );
        } else if rows.is_empty() && !needs_github_signin(&self.home.health) {
            let empty_msg = match self.home.nav {
                HomeNav::Continue => "No saved reviews yet — anything you open waits for you here.",
                HomeNav::LocalGit => "No recent local repositories yet. Paste a repo path above.",
                _ => "Nothing here.",
            };
            content = content.child(
                div()
                    .py_6()
                    .text_center()
                    .text_color(skin.muted)
                    .child(empty_msg),
            );
        }

        div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_3()
            .gap_3()
            .child(toprow)
            .when(self.loading, |center| {
                let status = self
                    .loading_request
                    .as_ref()
                    .map_or_else(|| "Opening…".into(), Self::opening_status);
                center.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(skin.border)
                        .bg(skin.accent.opacity(0.06))
                        .text_size(px(12.))
                        .text_color(skin.muted)
                        .child(Spinner::new().xsmall().color(skin.accent))
                        .child(div().flex_1().min_w_0().text_ellipsis().child(status))
                        .child(
                            Button::new("home-cancel-open")
                                .flex_shrink_0()
                                .cursor_pointer()
                                .ghost()
                                .xsmall()
                                .label("Cancel")
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.cancel_source_selection();
                                    app.maybe_ensure_home_briefing(cx);
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(content)
            .into_any_element()
    }
}
