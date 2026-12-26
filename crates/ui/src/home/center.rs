use super::state::{
    HomeNav, HomeRow, check_status, clamp_selection, format_relative_age, format_relative_iso,
    needs_github_signin, now_unix_secs, pending_outbox_count, progress_line, row_marks,
    session_status, short_title,
};
use crate::app::{Panel, Workbench};
use crate::design::{
    ButtonStyle, NoticeTone, RADIUS_SM, Role as Ty, SPACE_2, SPACE_4, SPACE_8, SPACE_12, Status,
    TypeStyle, button, card, chip, empty, field, icon_button, keycap, list_row, loading, notice,
    panel_empty, row, section_heading, status_mark,
};
use crate::theme::{Ground, Ink, Skin, Tone};
use diffz_core::{domain::ProviderId, provider::OpenRequest, review_details::ReviewDecision};
use gpui_kit::component::IconName;
use gpui_kit::{prelude::*, *};
use std::collections::HashMap;

/// A shell command in the code font beside the button that copies it, as Home offers
/// `gh auth login` while the user is signed out. It is drawn like inline code in Markdown,
/// with no border and no field height, so it does not read as another button.
pub(super) fn command_line(text: &'static str, skin: Skin, ground: Ground) -> Div {
    let fill = skin.control(ground);
    div()
        .flex()
        .items_center()
        .px(SPACE_4)
        .py(SPACE_2)
        .rounded(RADIUS_SM)
        .bg(fill)
        .ty(Ty::Body)
        .mono()
        .text_color(skin.ink(Ink::Text, fill))
        .child(text)
}

impl Workbench {
    /// Use the active viewport only. Visiting Home must never open a
    /// repository or fetch a pull request to populate the resume strip.
    fn resume_excerpt(&self, id: &diffz_core::domain::SnapshotId) -> Option<AnyElement> {
        let active = self.active.as_ref().filter(|a| &a.snapshot.id == id)?;
        let view = self.viewport.as_ref()?.borrow();
        let point = view
            .selection
            .as_ref()
            .map(|range| &range.end)
            .or_else(|| view.anchor.as_ref().map(|anchor| &anchor.point))?;
        if point.snapshot != *id || point.file != view.file || point.line == 0 {
            return None;
        }
        let file = active.snapshot.file(&point.file)?;
        let hunk = &file.hunks[file.range_hunk(point.side, point.line, point.line)?];
        let target = hunk
            .rows
            .iter()
            .position(|row| row.number(point.side) == Some(point.line))?;
        let skin = self.skin();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(SPACE_4)
                .min_w_0()
                .child(
                    div()
                        .ty(Ty::Caption)
                        .text_color(skin.muted)
                        .truncate()
                        .child(format!(
                            "{} · {}",
                            file.display_path(),
                            point.side.span(point.line, point.line)
                        )),
                )
                .child(crate::design::patch_excerpt(
                    "resume-excerpt",
                    hunk,
                    target,
                    skin,
                ))
                .into_any_element(),
        )
    }

    pub(crate) fn home_center(
        &self,
        rows: &[(Option<&'static str>, HomeRow)],
        briefing: Option<bool>,
        raised: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let ground = Ground::Base;
        let query = self.home.omnibox_input.read(cx).value().to_string();
        let detected = self.services.detect(query.trim());
        let now = now_unix_secs();
        let toprow = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(SPACE_8)
            .when(raised && !self.home.rail_visible, |d| {
                d.child(self.home_rail_toggle(cx).on(ground))
            })
            .when(!self.home.rail_visible && self.active.is_some(), |d| {
                d.child(
                    icon_button(
                        "home-return-reader",
                        crate::icons::AppIcon::ArrowLeft,
                        "Return to active review",
                        skin,
                    )
                    .style(ButtonStyle::Quiet)
                    .on(ground)
                    .tooltip("Return to active review")
                    .on_click(cx.listener(|a, _, _, c| a.return_to_reader(c))),
                )
            })
            .child(
                div().flex_1().min_w_0().child(
                    field(
                        "home-omnibox",
                        "Open a pull request, repository or patch, or filter the list",
                        &self.home.omnibox_input,
                        skin,
                    )
                    .on(ground)
                    .icon(IconName::Search),
                ),
            )
            .when_some(detected, |d, det| {
                d.child(chip(
                    "home-detected",
                    det.label.clone(),
                    Some(Tone::Accent),
                    skin,
                    ground,
                ))
                .child(keycap("↵", skin, ground))
            })
            .child({
                let busy = self.home.refreshing;
                let label = if busy {
                    "Refreshing…"
                } else {
                    "Refresh Home"
                };
                icon_button(
                    "home-refresh",
                    if busy {
                        IconName::LoaderCircle
                    } else {
                        IconName::RotateCw
                    },
                    label,
                    skin,
                )
                .style(ButtonStyle::Quiet)
                .on(ground)
                .tooltip(crate::commands::tip(
                    label,
                    crate::commands::Command::Refresh,
                ))
                .on_click(
                    cx.listener(|a, _, w, c| a.command(crate::commands::Command::Refresh, w, c)),
                )
            })
            .child(
                div()
                    .relative()
                    .child(
                        button("home-top-customize", "Customize", skin)
                            .style(ButtonStyle::Quiet)
                            .on(ground)
                            .selected(self.home.customize_open)
                            .focus_handle(&self.home.customize_button)
                            .tooltip("Customize Home · ,")
                            .on_click(cx.listener(|a, _, w, c| a.toggle_home_customize(w, c))),
                    )
                    .child(self.home.customize_anchor.probe()),
            )
            .when_some(briefing, |d, brief_on| {
                d.child(
                    button("home-top-briefing", "Briefing", skin)
                        .style(ButtonStyle::Quiet)
                        .on(ground)
                        .selected(brief_on)
                        .tooltip("Show or hide the briefing · I")
                        .on_click(cx.listener(|a, _, w, c| a.toggle_home_briefing(w, c))),
                )
            });

        let fresh_of = |id: &diffz_core::domain::SnapshotId| {
            self.home.freshness.get(id).filter(|f| f.newer_available)
        };
        let mut notices: Vec<AnyElement> = Vec::new();
        let mut signed_out: Option<Div> = None;

        if self.home.nav == HomeNav::Inbox {
            let pending_outbox = pending_outbox_count(&self.outbox);
            if pending_outbox > 0 {
                notices.push(
                    notice(
                        "home-outbox",
                        NoticeTone::Warning,
                        format!(
                            "{pending_outbox} review{} may need reconciling before sending again.",
                            if pending_outbox == 1 { "" } else { "s" }
                        ),
                        skin,
                    )
                    .title("Outbox")
                    .on(ground)
                    .action(
                        button("home-outbox-open", "Review", skin)
                            .on(ground)
                            .on_click(cx.listener(|a, _, w, c| {
                                a.remember_panel_opener(w, c);
                                a.set_panel(Panel::Outbox);
                                a.panel_focus.focus(w, c);
                                a.refresh_outbox(c);
                                c.notify();
                            })),
                    )
                    .into_any_element(),
                );
            }

            if self.home.offline && !needs_github_signin(&self.home.health) {
                notices.push(
                    notice(
                        "home-offline",
                        NoticeTone::Neutral,
                        "You are offline, so Home shows saved reviews and local repositories. Retry when the connection is back.",
                        skin,
                    )
                    .on(ground)
                    .action(
                        button("home-offline-retry", "Retry", skin)
                            .on(ground)
                            .on_click(cx.listener(|a, _, _, c| {
                                a.refresh_home_data(true, c);
                            })),
                    )
                    .into_any_element(),
                );
            }

            // A filter asks for something else than the last review.
            if self.settings.home.show_continue_strip
                && query.trim().is_empty()
                && let Some(top) = self.recent.first().cloned()
            {
                let top_id = top.id.clone();
                let fresh = fresh_of(&top.id);
                let age = format_relative_age(top.updated_at, now);
                let mut details = vec![
                    progress_line(top.reviewed_files, top.total_files, top.draft_count, &age).0,
                ];
                details.retain(|text| !text.is_empty());
                if let Some(f) = fresh {
                    details.push(match f.ahead_commits {
                        Some(n) if n > 0 => format!("+{n} new"),
                        _ => "new revision".into(),
                    });
                }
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
                let total = self.recent.len();
                let mut actions = div().flex().items_center().gap(SPACE_8).child(
                    button("home-resume-top", "Resume", skin)
                        .style(if fresh.is_none() {
                            ButtonStyle::Primary
                        } else {
                            ButtonStyle::Neutral
                        })
                        .on(Ground::Surface)
                        .on_click(cx.listener(move |a, _, _, c| {
                            a.open(OpenRequest::Resume(top_id.clone()), false, c);
                        })),
                );
                if let (Some(_), Some(req)) = (fresh, latest_req) {
                    actions = actions.child(
                        button("home-open-latest-top", "Open Latest", skin)
                            .style(ButtonStyle::Primary)
                            .on(Ground::Surface)
                            .on_click(cx.listener(move |a, _, _, c| {
                                a.open(req.clone(), false, c);
                            })),
                    );
                }
                if total > 1 {
                    actions = actions.child(
                        button("home-continue-all", format!("See All {total}"), skin)
                            .style(ButtonStyle::Quiet)
                            .on(Ground::Surface)
                            .on_click(cx.listener(|a, _, _, c| {
                                a.home.nav = HomeNav::Continue;
                                a.home.selected = 0;
                                a.home.keyboard_cursor = false;
                                c.notify();
                            })),
                    );
                }
                notices.push(
                    div()
                        .id("home-continue-strip")
                        .flex()
                        .flex_col()
                        .gap(SPACE_8)
                        .p(SPACE_12)
                        .bg(skin.surface)
                        .rounded(crate::design::RADIUS_LG)
                        .border_1()
                        .border_color(skin.border)
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(SPACE_8)
                                .flex_wrap()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .ty(Ty::Heading)
                                                .truncate()
                                                .child(short_title(&top.title)),
                                        )
                                        .child(
                                            div()
                                                .ty(Ty::Caption)
                                                .text_color(skin.muted)
                                                .truncate()
                                                .child(details.join(" · ")),
                                        ),
                                )
                                .child(actions),
                        )
                        .children(self.resume_excerpt(&top.id))
                        .into_any_element(),
                );
            }

            if needs_github_signin(&self.home.health) {
                signed_out = Some(
                    div()
                        .flex()
                        .flex_col()
                        .child(section_heading("home-signin-heading", "Connect GitHub", skin).on(ground).first())
                        .child(panel_empty(
                            "home-signin-note",
                            "Run this command in a terminal to see pull requests and starred repositories, then check again.",
                            skin,
                            ground,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(SPACE_8)
                                .child(command_line("gh auth login", skin, ground))
                                .child(
                                    button("home-copy-gh-login", "Copy", skin)
                                        .on(ground)
                                        .copies("gh auth login")
                                        .on_click(cx.listener(|a, _, _, c| {
                                            a.status = "Copied “gh auth login”".into();
                                            c.notify();
                                        })),
                                )
                                .child(
                                    button("home-recheck-health", "Check Again", skin)
                                        .style(if self.recent.is_empty() { ButtonStyle::Primary } else { ButtonStyle::Neutral })
                                        .on(ground)
                                        .on_click(cx.listener(|a, _, _, c| {
                                            a.refresh_home_health(c);
                                            a.refresh_home_data(true, c);
                                        })),
                                ),
                        )
                        .child(section_heading("home-samples-heading", "Try a sample", skin).on(ground))
                        .child(panel_empty(
                            "home-samples-note",
                            "Samples, local repositories and patch files work offline.",
                            skin,
                            ground,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(SPACE_8)
                                .children(
                                    [
                                        ("home-sample-f01", "Markdown", "F01"),
                                        ("home-sample-f07", "Split Diff", "F07"),
                                        ("home-sample-f18", "Review Flow", "F18"),
                                    ]
                                    .map(|(id, label, fixture)| {
                                        button(id, label, skin).on(ground).on_click(cx.listener(
                                            move |a, _, _, c| {
                                                a.open(OpenRequest::Fixture(fixture.into()), false, c);
                                            },
                                        ))
                                    }),
                                ),
                        ),
                );
            } else if self.recent.is_empty() && !self.home.welcome_dismissed {
                notices.push(
                    notice(
                        "home-welcome",
                        NoticeTone::Neutral,
                        "Welcome to diffz. Read-only by default; nothing is written without a preview.",
                        skin,
                    )
                    .on(ground)
                    .action(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_4)
                            .child(
                                button("home-welcome-f01", "Try Sample", skin)
                                    .on(ground)
                                    .on_click(cx.listener(|a, _, _, c| {
                                        a.open(OpenRequest::Fixture("F01".into()), false, c);
                                    })),
                            )
                            .child(
                                icon_button(
                                    "home-welcome-dismiss",
                                    IconName::Close,
                                    "Dismiss welcome",
                                    skin,
                                )
                                .style(ButtonStyle::Quiet)
                                .on(ground)
                                .on_click(cx.listener(|a, _, _, c| {
                                    a.home.welcome_dismissed = true;
                                    c.notify();
                                })),
                            ),
                    )
                    .into_any_element(),
                );
            }
        }

        let mut repo_card: Option<AnyElement> = None;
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

            let on = Ground::Raised;
            let mut actions = div().flex().flex_wrap().items_center().gap(SPACE_8).child(
                button(
                    "home-repo-save-toggle",
                    if is_saved { "Saved" } else { "Save Repo" },
                    skin,
                )
                .on(on)
                .selected(is_saved)
                .on_click(cx.listener(move |a, _, _, c| {
                    if is_saved {
                        a.settings
                            .home
                            .remove_saved_repo(&toggle_provider, &toggle_slug);
                    } else {
                        a.settings
                            .home
                            .add_saved_repo(toggle_provider.clone(), &toggle_slug, None);
                    }
                    a.save_settings(c);
                    c.notify();
                })),
            );
            if let Some(root) = local_path {
                let root_w = root.clone();
                let root_s = root.clone();
                let root_c = root.clone();
                let base = default_branch.clone();
                actions =
                    actions
                        .child(
                            button("home-repo-worktree", "Worktree", skin)
                                .on(on)
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.open(OpenRequest::LocalWorktree(root_w.clone()), false, c);
                                })),
                        )
                        .child(button("home-repo-staged", "Staged", skin).on(on).on_click(
                            cx.listener(move |a, _, _, c| {
                                a.open(OpenRequest::LocalIndex(root_s.clone()), false, c);
                            }),
                        ))
                        .child(
                            button("home-repo-compare", format!("{default_branch}..HEAD"), skin)
                                .on(on)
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
                        );
            }
            let mut header = row("home-repo-row", slug.clone(), skin).control(actions);
            if let Some(meta) = starred_meta.filter(|m| !m.description.is_empty()) {
                header = header.subtitle(meta.description.clone());
            }
            repo_card = Some(
                card("home-repo-card", slug.clone(), skin)
                    .row(header)
                    .into_any_element(),
            );
        }

        let selected_ix = clamp_selection(self.home.selected, rows.len());
        let mut section_counts: HashMap<&'static str, usize> = HashMap::new();
        for (section, _) in rows {
            if let Some(section) = section {
                *section_counts.entry(*section).or_default() += 1;
            }
        }
        // A list leads with a mark only when some row has one, so the titles of the rest line
        // up with it instead of leaving a gap.
        let any_status = rows.iter().any(|(_, r)| match r {
            HomeRow::Pr(pr) => check_status(pr.checks).is_some(),
            HomeRow::Continue(s) => {
                session_status(s.reviewed_files, s.total_files, fresh_of(&s.id).is_some()).is_some()
            }
            HomeRow::Local(_) => false,
        });
        let mark = |ix: usize, status: Option<Status>| {
            status.map(|status| {
                status_mark(("home-row-status", ix), status, skin, ground).into_any_element()
            })
        };
        let leading = |ix: usize, status: Option<Status>| {
            mark(ix, status).or_else(|| any_status.then(|| div().into_any_element()))
        };

        let leads_content = notices.is_empty() && signed_out.is_none() && repo_card.is_none();
        let mut list = div().flex().flex_col().gap(SPACE_2);
        let mut last_section: Option<&'static str> = None;
        for (ix, (section, hrow)) in rows.iter().enumerate() {
            if let Some(sec) = section
                && last_section != Some(*sec)
            {
                last_section = Some(*sec);
                let mut heading = section_heading(("home-section", ix), *sec, skin)
                    .on(ground)
                    .count(section_counts.get(sec).copied().unwrap_or(0).to_string());
                if ix == 0 && leads_content {
                    heading = heading.first();
                }
                list = list.child(heading);
            }
            let (cursor, current) = row_marks(ix == selected_ix, self.home.keyboard_cursor);
            let opening = self.loading && self.is_opening(&hrow.open_request());
            let on_click = cx.listener(move |a, e: &ClickEvent, w, c| {
                a.select_home_row(ix, e.click_count(), w, c);
            });
            let el = match hrow {
                HomeRow::Pr(pr) => {
                    let sep = if pr.provider == ProviderId::GITLAB {
                        "!"
                    } else {
                        "#"
                    };
                    let age = format_relative_iso(&pr.updated_at, now);
                    let mut r = list_row(("home-row", ix), pr.title.clone(), skin)
                        .on(ground)
                        .cursor(cursor)
                        .current(current)
                        .detail(format!(
                            "{}{sep}{} · @{}{}",
                            pr.repo_slug,
                            pr.number,
                            pr.author,
                            if pr.provider == ProviderId::GITLAB {
                                " · GitLab"
                            } else {
                                ""
                            }
                        ))
                        .on_click(on_click);
                    if let Some(lead) = leading(ix, check_status(pr.checks)) {
                        r = r.leading(lead);
                    }
                    if opening {
                        r = r.tail("Opening…");
                    } else if !age.is_empty() {
                        r = r.tail(age);
                    }
                    if let Some(decision) = pr.decision {
                        let tone = match decision {
                            ReviewDecision::Approved => Tone::Ok,
                            ReviewDecision::ChangesRequested => Tone::Danger,
                        };
                        r = r.badge(chip(
                            ("home-row-decision", ix),
                            decision.label(),
                            Some(tone),
                            skin,
                            ground,
                        ));
                    }
                    r
                }
                HomeRow::Continue(s) => {
                    let age = format_relative_age(s.updated_at, now);
                    let fresh = fresh_of(&s.id);
                    let kind = if s.local_path.is_some() {
                        "Local Git"
                    } else {
                        "Pull request"
                    };
                    let mut r = list_row(("home-row", ix), short_title(&s.title), skin)
                        .on(ground)
                        .cursor(cursor)
                        .current(current)
                        .detail(if age.is_empty() {
                            format!("{kind} · saved review")
                        } else {
                            format!("{kind} · last opened {age}")
                        })
                        .on_click(on_click);
                    if let Some(lead) = leading(
                        ix,
                        session_status(s.reviewed_files, s.total_files, fresh.is_some()),
                    ) {
                        r = r.leading(lead);
                    }
                    if opening {
                        r = r.tail("Opening…");
                    } else if s.total_files > 0 {
                        r = r.tail(format!("{}/{}", s.reviewed_files, s.total_files));
                    }
                    if s.draft_count > 0 {
                        r = r.badge(chip(
                            ("home-row-drafts", ix),
                            diffz_core::plural::count(s.draft_count, "draft", "drafts"),
                            Some(Tone::Warn),
                            skin,
                            ground,
                        ));
                    }
                    if fresh.is_some() {
                        r = r.badge(chip(
                            ("home-row-fresh", ix),
                            "New commits",
                            Some(Tone::Accent),
                            skin,
                            ground,
                        ));
                    }
                    r
                }
                HomeRow::Local(l) => {
                    let root_w = l.path.clone();
                    let root_s = l.path.clone();
                    let mut r = list_row(("home-row", ix), l.path.display().to_string(), skin)
                        .on(ground)
                        .cursor(cursor)
                        .current(current)
                        .detail(if let Some(err) = &l.error {
                            err.clone()
                        } else if l.branch.is_empty() {
                            "local repository".into()
                        } else {
                            format!(
                                "{} · {} changed · {} staged",
                                l.branch, l.dirty_count, l.staged_count
                            )
                        })
                        .on_click(on_click)
                        .accessory(
                            div()
                                .flex()
                                .items_center()
                                .gap(SPACE_4)
                                .child(
                                    button(("home-local-wt", ix), "Worktree", skin)
                                        .on(ground)
                                        .on_click(cx.listener(move |a, _, _, c| {
                                            a.open(
                                                OpenRequest::LocalWorktree(root_w.clone()),
                                                false,
                                                c,
                                            );
                                        })),
                                )
                                .child(
                                    button(("home-local-st", ix), "Staged", skin)
                                        .on(ground)
                                        .on_click(cx.listener(move |a, _, _, c| {
                                            a.open(
                                                OpenRequest::LocalIndex(root_s.clone()),
                                                false,
                                                c,
                                            );
                                        })),
                                ),
                        );
                    if opening {
                        r = r.tail("Opening…");
                    }
                    r
                }
            };
            list = list.child(el);
        }

        if rows.is_empty()
            && let Some(label) = self.home.empty_loading_label()
        {
            list = list.child(loading("home-list-loading", label, skin, ground));
        } else if rows.is_empty() && !needs_github_signin(&self.home.health) {
            let empty_msg = match self.home.nav {
                HomeNav::Continue => "No saved reviews yet. Anything you open waits for you here.",
                HomeNav::LocalGit => "No recent local repositories yet. Paste a repo path above.",
                _ if !query.trim().is_empty() => "No matches. Press Enter to open an address.",
                _ => "You are all caught up.",
            };
            list = list.child(empty("home-list-empty", empty_msg, skin, ground));
        }

        let content = div()
            .id("home-center-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .gap(SPACE_8)
            .when(!notices.is_empty(), |d| {
                d.child(div().flex().flex_col().gap(SPACE_8).children(notices))
            })
            .children(signed_out)
            .children(repo_card)
            .child(list);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(SPACE_12)
            .gap(SPACE_12)
            .child(toprow)
            .when(self.loading, |center| {
                let status = self
                    .loading_request
                    .as_ref()
                    .map_or_else(|| "Opening…".into(), Self::opening_status);
                center.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(SPACE_8)
                        .child(div().flex_1().min_w_0().child(loading(
                            "home-opening",
                            status,
                            skin,
                            ground,
                        )))
                        .child(
                            button("home-cancel-open", "Cancel", skin)
                                .style(ButtonStyle::Quiet)
                                .on(ground)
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
