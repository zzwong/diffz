use super::state::{
    HomeRow, clamp_selection, format_relative_age, needs_github_signin, now_unix_secs,
};
use crate::app::Workbench;
use diffz_core::{
    domain::ProviderId, home::ChecksState, provider::OpenRequest, review_details::ReviewDecision,
};
use gpui_kit::component::{Sizable, StyledExt, button::*};
use gpui_kit::{prelude::*, *};

impl Workbench {
    pub(crate) fn home_briefing(
        &self,
        overlay: bool,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let rows = self.home_rows(cx);
        let selected_ix = clamp_selection(self.home.selected, rows.len());
        let selected_row = rows.get(selected_ix).map(|(_, r)| r);
        let now = now_unix_secs();

        let header = div()
            .h_flex()
            .h(px(38.))
            .flex_shrink_0()
            .px_3()
            .gap_2()
            .border_b_1()
            .border_color(skin.border)
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(skin.muted)
                    .child("BRIEFING"),
            )
            .child(
                Button::new("home-briefing-close")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .label("×")
                    .tooltip("Close briefing (I)")
                    .on_click(cx.listener(|a, _, w, c| a.toggle_home_briefing(w, c))),
            );

        let mut body = div()
            .id("home-briefing-scroll")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .gap_3();

        let mut footer: Option<AnyElement> = None;

        if selected_row.is_none() && needs_github_signin(&self.home.health) {
            body = body
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Connect GitHub"),
                )
                .child(div().text_size(px(12.5)).text_color(skin.muted).child(
                    "Your queue, starred repos, and PR briefings appear here once gh is signed in.",
                ))
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .px_2()
                        .py_1p5()
                        .rounded_md()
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
                            Button::new("briefing-copy-gh")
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
                );
        } else {
            match selected_row {
                None => {
                    body =
                        body.child(div().py_6().text_center().text_color(skin.muted).child(
                            "Select a row to preview its briefing. Press ↵ to open the diff.",
                        ));
                }
                Some(HomeRow::Pr(pr)) => {
                    let key = (pr.provider.clone(), pr.repo_slug.clone(), pr.number);
                    let detail = self.home.briefings.get(&key);
                    let summary = detail.map_or(pr, |b| &b.summary);
                    let is_loading = self.home.briefing_loading.as_ref() == Some(&key);
                    let badge = if summary.provider == ProviderId::GITLAB {
                        "MR"
                    } else {
                        "PR"
                    };
                    let sep = if summary.provider == ProviderId::GITLAB {
                        "!"
                    } else {
                        "#"
                    };
                    let reference = format!("{}{sep}{}", summary.repo_slug, summary.number);
                    let reference_copy = reference.clone();

                    let saved_session = self.recent.iter().find(|s| {
                        s.provider.as_ref() == Some(&summary.provider)
                            && s.repo_slug
                                .as_deref()
                                .is_some_and(|slug| slug.eq_ignore_ascii_case(&summary.repo_slug))
                            && s.pr_number == Some(summary.number)
                    });

                    let mut meta_row = div()
                        .h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .border_1()
                                .border_color(skin.border)
                                .text_size(px(10.5))
                                .text_color(if summary.provider == ProviderId::GITLAB {
                                    skin.warning
                                } else {
                                    skin.muted
                                })
                                .child(badge),
                        )
                        .child(
                            div()
                                .font_family(crate::theme::code_font())
                                .text_size(px(12.))
                                .text_color(skin.muted)
                                .child(reference),
                        );

                    if let Some(dec) = summary.decision {
                        let fg = match dec {
                            ReviewDecision::Approved => skin.positive,
                            ReviewDecision::ChangesRequested => skin.negative,
                        };
                        meta_row = meta_row.child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .text_size(px(10.5))
                                .bg(fg.opacity(0.14))
                                .text_color(fg)
                                .child(dec.label()),
                        );
                    }

                    let checks_text = detail
                        .map(|b| b.checks_summary.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(match summary.checks {
                            ChecksState::Passing => "checks passing",
                            ChecksState::Failing => "checks failing",
                            ChecksState::Pending => "checks running",
                            ChecksState::Unknown => "",
                        });
                    if !checks_text.is_empty() {
                        let fg = match summary.checks {
                            ChecksState::Passing => skin.positive,
                            ChecksState::Failing => skin.negative,
                            ChecksState::Pending => skin.warning,
                            ChecksState::Unknown => skin.muted,
                        };
                        meta_row = meta_row.child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .text_size(px(10.5))
                                .bg(fg.opacity(0.12))
                                .text_color(fg)
                                .child(checks_text.to_string()),
                        );
                    }

                    body = body
                        .child(meta_row)
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(summary.title.clone()),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .flex_wrap()
                                .text_size(px(12.))
                                .text_color(skin.muted)
                                .child(format!("@{}", summary.author))
                                .when_some(
                                    summary.head_ref.as_ref().zip(summary.base_ref.as_ref()),
                                    |d, (head, base)| {
                                        d.child(
                                            div()
                                                .px_1p5()
                                                .rounded_sm()
                                                .bg(skin.base)
                                                .border_1()
                                                .border_color(skin.border)
                                                .font_family(crate::theme::code_font())
                                                .text_size(px(11.))
                                                .child(format!("{head} → {base}")),
                                        )
                                    },
                                )
                                .when_some(
                                    summary.additions.zip(summary.deletions),
                                    |d, (adds, dels)| {
                                        d.child(
                                            div()
                                                .h_flex()
                                                .gap_1()
                                                .font_family(crate::theme::code_font())
                                                .text_size(px(11.))
                                                .child(
                                                    div()
                                                        .text_color(skin.positive)
                                                        .child(format!("+{adds}")),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(skin.negative)
                                                        .child(format!("−{dels}")),
                                                ),
                                        )
                                    },
                                ),
                        );

                    if let Some(session) = saved_session {
                        let sid = session.id.clone();
                        let fresh = self
                            .home
                            .freshness
                            .get(&session.id)
                            .filter(|f| f.newer_available);
                        let latest_req = OpenRequest::Remote {
                            provider: summary.provider.clone(),
                            address: summary.address.clone(),
                        };
                        body = body.child(
                            div()
                                .v_flex()
                                .gap_2()
                                .p_3()
                                .rounded_md()
                                .border_1()
                                .border_color(skin.warning.opacity(0.45))
                                .bg(skin.warning.opacity(0.08))
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(skin.warning)
                                        .child("Your saved review"),
                                )
                                .child(div().text_size(px(12.)).child(format!(
                                    "{}/{} files reviewed · {} unsent draft{} · {}",
                                    session.reviewed_files,
                                    session.total_files,
                                    session.draft_count,
                                    if session.draft_count == 1 { "" } else { "s" },
                                    format_relative_age(session.updated_at, now)
                                )))
                                .child(
                                    div()
                                        .h_flex()
                                        .gap_2()
                                        .child(
                                            Button::new("briefing-resume-snap")
                                                .cursor_pointer()
                                                .ghost()
                                                .small()
                                                .label("Resume snapshot")
                                                .on_click(cx.listener(move |a, _, _, c| {
                                                    a.open(
                                                        OpenRequest::Resume(sid.clone()),
                                                        false,
                                                        c,
                                                    );
                                                })),
                                        )
                                        .when(fresh.is_some(), |d| {
                                            d.child(
                                                Button::new("briefing-open-latest")
                                                    .cursor_pointer()
                                                    .ghost()
                                                    .small()
                                                    .label("Open latest revision")
                                                    .on_click(cx.listener(move |a, _, _, c| {
                                                        a.open(latest_req.clone(), false, c);
                                                    })),
                                            )
                                        }),
                                ),
                        );
                    }

                    if let Some(b) = detail {
                        if !b.body_excerpt.is_empty() {
                            body =
                                body.child(div().text_size(px(12.5)).child(b.body_excerpt.clone()));
                        }
                        if !b.files.is_empty() {
                            let mut files_box = div()
                                .v_flex()
                                .rounded_md()
                                .border_1()
                                .border_color(skin.border)
                                .bg(skin.base);
                            for (ix, f) in b.files.iter().enumerate() {
                                let last = ix + 1 == b.files.len();
                                files_box = files_box.child(
                                    div()
                                        .h_flex()
                                        .gap_2()
                                        .px_2p5()
                                        .py_1()
                                        .when(!last, |d| d.border_b_1().border_color(skin.border))
                                        .font_family(crate::theme::code_font())
                                        .text_size(px(11.5))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_ellipsis()
                                                .child(f.path.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_color(skin.positive)
                                                .child(format!("+{}", f.additions)),
                                        )
                                        .child(
                                            div()
                                                .text_color(skin.negative)
                                                .child(format!("−{}", f.deletions)),
                                        ),
                                );
                            }
                            body = body
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(skin.muted)
                                        .child(format!(
                                            "CHANGED FILES {}",
                                            summary.changed_files.unwrap_or(b.files.len())
                                        )),
                                )
                                .child(files_box);
                        }
                    } else if is_loading {
                        body = body.child(
                            div()
                                .text_size(px(12.))
                                .text_color(skin.muted)
                                .child("Loading briefing…"),
                        );
                    }

                    let open_req = OpenRequest::Remote {
                        provider: summary.provider.clone(),
                        address: summary.address.clone(),
                    };
                    footer = Some(
                        div()
                            .h_flex()
                            .gap_2()
                            .p_3()
                            .border_t_1()
                            .border_color(skin.border)
                            .child(
                                Button::new("briefing-open-diff")
                                    .cursor_pointer()
                                    .primary()
                                    .small()
                                    .label("Open diff ↵")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.open(open_req.clone(), false, c);
                                    })),
                            )
                            .child(
                                Button::new("briefing-copy-ref")
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .label("Copy reference")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        c.write_to_clipboard(ClipboardItem::new_string(
                                            reference_copy.clone(),
                                        ));
                                        a.status = format!("Copied {reference_copy}");
                                        c.notify();
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                Some(HomeRow::Continue(s)) => {
                    let sid = s.id.clone();
                    let age = format_relative_age(s.updated_at, now);
                    let fresh = self.home.freshness.get(&s.id).filter(|f| f.newer_available);
                    body = body
                        .child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .bg(skin.warning.opacity(0.15))
                                .text_color(skin.warning)
                                .text_size(px(10.5))
                                .child(if age.is_empty() {
                                    "Saved review".into()
                                } else {
                                    format!("Saved review · {age}")
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(s.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .text_color(skin.muted)
                                .child(format!(
                                    "{}/{} files viewed · {} unsent draft{}",
                                    s.reviewed_files,
                                    s.total_files,
                                    s.draft_count,
                                    if s.draft_count == 1 { "" } else { "s" }
                                )),
                        )
                        .when_some(fresh, |d, f| {
                            d.child(
                                div()
                                    .p_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(skin.accent.opacity(0.35))
                                    .bg(skin.accent.opacity(0.08))
                                    .text_size(px(12.))
                                    .text_color(skin.accent)
                                    .child(match f.ahead_commits {
                                        Some(n) if n > 0 => {
                                            format!(
                                                "{n} new commit{} upstream",
                                                if n == 1 { "" } else { "s" }
                                            )
                                        }
                                        _ => "Newer revision available upstream".into(),
                                    }),
                            )
                        });
                    let latest_req = s
                        .provider
                        .as_ref()
                        .zip(s.repo_slug.as_ref())
                        .zip(s.pr_number)
                        .map(|((p, slug), num)| OpenRequest::Remote {
                            provider: p.clone(),
                            address: if *p == ProviderId::GITLAB {
                                format!("{slug}!{num}")
                            } else {
                                format!("{slug}#{num}")
                            },
                        });
                    footer = Some(
                        div()
                            .h_flex()
                            .gap_2()
                            .p_3()
                            .border_t_1()
                            .border_color(skin.border)
                            .child(
                                Button::new("briefing-resume-continue")
                                    .cursor_pointer()
                                    .primary()
                                    .small()
                                    .label("Resume where I left off ↵")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.open(OpenRequest::Resume(sid.clone()), false, c);
                                    })),
                            )
                            .when(fresh.is_some() && latest_req.is_some(), |d| {
                                let req = latest_req.unwrap();
                                d.child(
                                    Button::new("briefing-continue-open-latest")
                                        .cursor_pointer()
                                        .ghost()
                                        .small()
                                        .label("Open latest")
                                        .on_click(cx.listener(move |a, _, _, c| {
                                            a.open(req.clone(), false, c);
                                        })),
                                )
                            })
                            .into_any_element(),
                    );
                }
                Some(HomeRow::Local(l)) => {
                    let root_w = l.path.clone();
                    let root_s = l.path.clone();
                    let root_c = l.path.clone();
                    let mut files_box = div()
                        .v_flex()
                        .rounded_md()
                        .border_1()
                        .border_color(skin.border)
                        .bg(skin.base);
                    if l.changed_files.is_empty() {
                        files_box = files_box.child(
                            div()
                                .px_2p5()
                                .py_1p5()
                                .text_size(px(12.))
                                .text_color(skin.muted)
                                .child("Working tree clean."),
                        );
                    } else {
                        for (ix, f) in l.changed_files.iter().enumerate() {
                            let last = ix + 1 == l.changed_files.len();
                            files_box = files_box.child(
                                div()
                                    .px_2p5()
                                    .py_1()
                                    .when(!last, |d| d.border_b_1().border_color(skin.border))
                                    .font_family(crate::theme::code_font())
                                    .text_size(px(11.5))
                                    .child(f.clone()),
                            );
                        }
                    }
                    body = body
                        .child(
                            div()
                                .font_family(crate::theme::code_font())
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(l.path.display().to_string()),
                        )
                        .child(div().text_size(px(12.)).text_color(skin.muted).child(
                            if let Some(err) = &l.error {
                                err.clone()
                            } else {
                                format!(
                                    "{} · {} changed · {} staged · ↑{}",
                                    l.branch, l.dirty_count, l.staged_count, l.ahead_count
                                )
                            },
                        ))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(skin.muted)
                                .child("WORKING TREE"),
                        )
                        .child(files_box);
                    footer = Some(
                        div()
                            .h_flex()
                            .gap_2()
                            .p_3()
                            .border_t_1()
                            .border_color(skin.border)
                            .child(
                                Button::new("briefing-local-wt")
                                    .cursor_pointer()
                                    .primary()
                                    .small()
                                    .label("Worktree")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.open(
                                            OpenRequest::LocalWorktree(root_w.clone()),
                                            false,
                                            c,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("briefing-local-st")
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .label("Staged")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.open(OpenRequest::LocalIndex(root_s.clone()), false, c);
                                    })),
                            )
                            .child(
                                Button::new("briefing-local-cmp")
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .label("main..HEAD")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.open(
                                            OpenRequest::LocalGit {
                                                root: root_c.clone(),
                                                base: "main".into(),
                                                head: "HEAD".into(),
                                            },
                                            false,
                                            c,
                                        );
                                    })),
                            )
                            .into_any_element(),
                    );
                }
            }
        }

        let mut panel = div()
            .v_flex()
            .w(px(390.))
            .flex_shrink_0()
            .h_full()
            .bg(skin.surface)
            .border_l_1()
            .border_color(skin.border)
            .child(header)
            .child(body);
        if let Some(foot) = footer {
            panel = panel.child(foot);
        }
        if overlay {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .occlude()
                .shadow_lg()
                .child(panel)
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }
}
