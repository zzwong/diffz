use super::center::command_line;
use super::state::{
    HomeRow, clamp_selection, format_relative_age, needs_github_signin, now_unix_secs,
    progress_line, short_title,
};
use crate::app::Workbench;
use crate::design::{
    Button, ButtonStyle, NoticeTone, Role as Ty, SPACE_4, SPACE_8, SPACE_12, SPACE_16, TypeStyle,
    arrow_between, button, card, chip, empty, icon_button, loading, markdown, note, notice,
    panel_empty, panel_header, section_heading, sheet_shadow,
};
use crate::theme::{Ground, Ink, Skin, Tone};
use diffz_core::{
    domain::ProviderId,
    home::ChecksState,
    provider::OpenRequest,
    review_details::{ReviewDecision, visible_markdown},
};
use gpui_kit::component::IconName;
use gpui_kit::{prelude::*, *};
use std::ops::Range;

/// The briefing drawer's width. It fits a branch pair and a diffstat on one line.
const DRAWER_WIDTH: Pixels = px(390.);

/// A caption whose `figures` are drawn Semibold in the Text ink, so a count stands out of
/// the sentence around it.
fn figures_line(
    text: String,
    figures: Vec<Range<usize>>,
    skin: Skin,
    ground: Ground,
) -> impl IntoElement {
    let fill = skin.ground(ground);
    let strong = HighlightStyle {
        font_weight: Some(Ty::CaptionStrong.weight()),
        color: Some(skin.ink(Ink::Text, fill)),
        ..Default::default()
    };
    div()
        .ty(Ty::Caption)
        .text_color(skin.ink(Ink::Muted, fill))
        .child(StyledText::new(text).with_highlights(figures.into_iter().map(|r| (r, strong))))
}

/// One row of a card that holds free-form content instead of a label and a control.
fn card_cell() -> Div {
    div()
        .px(SPACE_12)
        .py(SPACE_8)
        .flex()
        .flex_col()
        .gap(SPACE_8)
}

impl Workbench {
    fn briefing_open_button(
        &self,
        id: &'static str,
        style: ButtonStyle,
        ground: Ground,
        request: OpenRequest,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Button {
        let opening = self.is_opening(&request);
        button(id, if opening { "Opening…" } else { label }, self.skin())
            .style(style)
            .on(ground)
            .on_click(cx.listener(move |app, _, _, cx| app.open(request.clone(), false, cx)))
    }

    pub(crate) fn home_briefing(
        &self,
        overlay: bool,
        rows: &[(Option<&'static str>, HomeRow)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let ground = Ground::Surface;
        let fill = skin.ground(ground);
        let selected_ix = clamp_selection(self.home.selected, rows.len());
        let selected_row = rows.get(selected_ix).map(|(_, r)| r);
        let now = now_unix_secs();

        let header = panel_header("home-briefing-header", "Briefing", skin)
            .on(ground)
            .action(
                icon_button(
                    "home-briefing-close",
                    IconName::Close,
                    "Close briefing",
                    skin,
                )
                .style(ButtonStyle::Quiet)
                .on(ground)
                .tooltip("Close briefing · I")
                .on_click(cx.listener(|a, _, w, c| a.toggle_home_briefing(w, c))),
            );

        let mut body = div()
            .id("home-briefing-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(SPACE_16);

        let mut footer: Option<AnyElement> = None;

        if selected_row.is_none() && needs_github_signin(&self.home.health) {
            body = body
                .child(
                    section_heading("brief-connect-heading", "Connect GitHub", skin)
                        .on(ground)
                        .first(),
                )
                .child(panel_empty(
                    "brief-connect-note",
                    "Your queue, starred repos, and PR briefings appear here once gh is signed in.",
                    skin,
                    ground,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(SPACE_8)
                        .child(command_line("gh auth login", skin, ground))
                        .child(
                            button("briefing-copy-gh", "Copy", skin)
                                .on(ground)
                                .copies("gh auth login")
                                .on_click(cx.listener(|a, _, _, c| {
                                    a.status = "Copied “gh auth login”".into();
                                    c.notify();
                                })),
                        ),
                );
        } else {
            match selected_row {
                None => {
                    body = body.child(empty(
                        "brief-none",
                        "Select a row to preview its briefing. Press Enter to open the diff.",
                        skin,
                        ground,
                    ));
                }
                Some(HomeRow::Pr(pr)) => {
                    let key = (pr.provider.clone(), pr.repo_slug.clone(), pr.number);
                    let detail = self.home.briefings.get(&key);
                    let summary = detail.map_or(pr, |b| &b.summary);
                    let is_loading = self.home.briefing_loading.as_ref() == Some(&key);
                    let gitlab = summary.provider == ProviderId::GITLAB;
                    let sep = if gitlab { "!" } else { "#" };
                    let reference = format!("{}{sep}{}", summary.repo_slug, summary.number);
                    let reference_copy = reference.clone();
                    let reference_id = reference.clone();

                    let saved_session = self.recent.iter().find(|s| {
                        s.provider.as_ref() == Some(&summary.provider)
                            && s.repo_slug
                                .as_deref()
                                .is_some_and(|slug| slug.eq_ignore_ascii_case(&summary.repo_slug))
                            && s.pr_number == Some(summary.number)
                    });

                    let mut meta_row =
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(SPACE_8)
                            .child(chip(
                                "brief-source",
                                if gitlab { "GitLab" } else { "GitHub" },
                                None,
                                skin,
                                ground,
                            ));
                    if let Some(dec) = summary.decision {
                        let tone = match dec {
                            ReviewDecision::Approved => Tone::Ok,
                            ReviewDecision::ChangesRequested => Tone::Danger,
                        };
                        meta_row = meta_row.child(chip(
                            "brief-decision",
                            dec.label(),
                            Some(tone),
                            skin,
                            ground,
                        ));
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
                        let tone = match summary.checks {
                            ChecksState::Passing => Some(Tone::Ok),
                            ChecksState::Failing => Some(Tone::Danger),
                            ChecksState::Pending => Some(Tone::Warn),
                            ChecksState::Unknown => None,
                        };
                        meta_row = meta_row.child(chip(
                            "brief-checks",
                            checks_text.to_string(),
                            tone,
                            skin,
                            ground,
                        ));
                    }

                    let muted = skin.ink(Ink::Muted, fill);
                    let mut facts = div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(SPACE_8)
                        .ty(Ty::Caption)
                        .text_color(muted)
                        .child(div().mono().child(reference))
                        .child(format!("@{}", summary.author));
                    if let Some((head, base)) =
                        summary.head_ref.as_ref().zip(summary.base_ref.as_ref())
                    {
                        facts = facts.child(arrow_between(head, base, muted).mono());
                    }
                    if let Some((adds, dels)) = summary.additions.zip(summary.deletions) {
                        facts = facts.child(
                            div()
                                .flex()
                                .gap(SPACE_4)
                                .mono()
                                .child(
                                    div()
                                        .text_color(skin.tone_ink(Tone::Ok, fill))
                                        .child(format!("+{adds}")),
                                )
                                .child(
                                    div()
                                        .text_color(skin.tone_ink(Tone::Danger, fill))
                                        .child(format!("−{dels}")),
                                ),
                        );
                    }

                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(SPACE_8)
                            .child(meta_row)
                            .child(
                                div()
                                    .ty(Ty::Title)
                                    .text_color(skin.ink(Ink::Text, fill))
                                    .child(summary.title.clone()),
                            )
                            .child(facts),
                    );

                    if let Some(session) = saved_session {
                        let resume = OpenRequest::Resume(session.id.clone());
                        let fresh = self
                            .home
                            .freshness
                            .get(&session.id)
                            .filter(|f| f.newer_available);
                        let latest_req = OpenRequest::Remote {
                            provider: summary.provider.clone(),
                            address: summary.address.clone(),
                        };
                        let age = format_relative_age(session.updated_at, now);
                        let (text, figures) = progress_line(
                            session.reviewed_files,
                            session.total_files,
                            session.draft_count,
                            &age,
                        );
                        let mut actions =
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(SPACE_8)
                                .child(self.briefing_open_button(
                                    "briefing-resume-snap",
                                    ButtonStyle::Neutral,
                                    Ground::Raised,
                                    resume,
                                    "Resume Snapshot",
                                    cx,
                                ));
                        if fresh.is_some() {
                            actions = actions.child(self.briefing_open_button(
                                "briefing-open-latest",
                                ButtonStyle::Neutral,
                                Ground::Raised,
                                latest_req,
                                "Open Latest Revision",
                                cx,
                            ));
                        }
                        body = body
                            .child(
                                section_heading("brief-saved-heading", "Your saved review", skin)
                                    .on(ground),
                            )
                            .child(
                                card("brief-saved-card", "Your saved review", skin).row(
                                    card_cell()
                                        .child(figures_line(text, figures, skin, Ground::Raised))
                                        .child(actions),
                                ),
                            );
                    }

                    if let Some(b) = detail {
                        if !b.body_excerpt.is_empty() {
                            body = body
                                .child(
                                    section_heading("brief-excerpt-heading", "Description", skin)
                                        .on(ground),
                                )
                                .child(card("brief-excerpt-card", "Description", skin).row(
                                    card_cell().child(markdown(
                                        SharedString::from(format!(
                                            "brief-excerpt-{}-{}",
                                            summary.provider, reference_id
                                        )),
                                        visible_markdown(&b.body_excerpt),
                                        skin,
                                        Ground::Raised,
                                    )),
                                ));
                        }
                        if !b.files.is_empty() {
                            let raised = skin.ground(Ground::Raised);
                            let files = b.files.iter().enumerate().map(|(ix, f)| {
                                div()
                                    .px(SPACE_12)
                                    .py(SPACE_4)
                                    .flex()
                                    .items_center()
                                    .gap(SPACE_8)
                                    .ty(Ty::Caption)
                                    .mono()
                                    .child(
                                        div()
                                            .id(("brief-file", ix))
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(skin.ink(Ink::Text, raised))
                                            .child(f.path.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(skin.tone_ink(Tone::Ok, raised))
                                            .child(format!("+{}", f.additions)),
                                    )
                                    .child(
                                        div()
                                            .text_color(skin.tone_ink(Tone::Danger, raised))
                                            .child(format!("−{}", f.deletions)),
                                    )
                            });
                            body = body
                                .child(
                                    section_heading("brief-files-heading", "Changed files", skin)
                                        .on(ground)
                                        .count(
                                            summary
                                                .changed_files
                                                .unwrap_or(b.files.len())
                                                .to_string(),
                                        ),
                                )
                                .child(card("brief-files-card", "Changed files", skin).rows(files));
                        }
                    } else if is_loading {
                        body = body.child(div().mt(SPACE_12).child(loading(
                            "brief-loading",
                            "Loading briefing…",
                            skin,
                            ground,
                        )));
                    } else if self.home.briefing_failed.as_ref() == Some(&key) && !self.home.offline
                    {
                        body = body.child(
                            div().mt(SPACE_12).child(
                                notice(
                                    "brief-failed",
                                    NoticeTone::Warning,
                                    "This briefing could not be loaded.",
                                    skin,
                                )
                                .on(ground)
                                .action(
                                    button("brief-retry", "Retry", skin)
                                        .style(ButtonStyle::Quiet)
                                        .on(ground)
                                        .on_click(cx.listener(|a, _, _, c| {
                                            a.ensure_home_briefing(c);
                                            c.notify();
                                        })),
                                ),
                            ),
                        );
                    } else if self.home.offline {
                        body = body.child(div().mt(SPACE_12).child(note(
                            "brief-offline",
                            "You are offline, so this briefing is not loaded. Reconnect, then use Refresh.",
                            skin,
                            ground,
                        )));
                    }

                    let open_req = OpenRequest::Remote {
                        provider: summary.provider.clone(),
                        address: summary.address.clone(),
                    };
                    footer = Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_8)
                            .p(SPACE_12)
                            .border_t_1()
                            .border_color(skin.border)
                            .child(
                                self.briefing_open_button(
                                    "briefing-open-diff",
                                    ButtonStyle::Primary,
                                    ground,
                                    open_req,
                                    "Open Diff",
                                    cx,
                                )
                                .tooltip("Open the diff · Enter"),
                            )
                            .child(
                                button("briefing-copy-ref", "Copy Reference", skin)
                                    .on(ground)
                                    .copies(reference_copy.clone())
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.status = format!("Copied {reference_copy}");
                                        c.notify();
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                Some(HomeRow::Continue(s)) => {
                    let resume = OpenRequest::Resume(s.id.clone());
                    let age = format_relative_age(s.updated_at, now);
                    let fresh = self.home.freshness.get(&s.id).filter(|f| f.newer_available);
                    let (text, figures) =
                        progress_line(s.reviewed_files, s.total_files, s.draft_count, "");
                    let mut top = div()
                        .flex()
                        .flex_col()
                        .gap(SPACE_8)
                        .child(div().flex().child(chip(
                            "brief-saved-chip",
                            if age.is_empty() {
                                "Saved review".to_string()
                            } else {
                                format!("Saved review · {age}")
                            },
                            None,
                            skin,
                            ground,
                        )))
                        .child(
                            div()
                                .ty(Ty::Title)
                                .text_color(skin.ink(Ink::Text, fill))
                                .child(short_title(&s.title)),
                        );
                    if !text.is_empty() {
                        top = top.child(figures_line(text, figures, skin, ground));
                    }
                    body = body.child(top);
                    if let Some(f) = fresh {
                        body = body.child(
                            div().mt(SPACE_12).child(
                                notice(
                                    "brief-fresh",
                                    NoticeTone::Accent,
                                    match f.ahead_commits {
                                        Some(n) if n > 0 => {
                                            format!(
                                                "{n} new commit{} upstream",
                                                if n == 1 { "" } else { "s" }
                                            )
                                        }
                                        _ => "Newer revision available upstream".into(),
                                    },
                                    skin,
                                )
                                .on(ground),
                            ),
                        );
                    }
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
                    let mut actions = div()
                        .flex()
                        .items_center()
                        .gap(SPACE_8)
                        .p(SPACE_12)
                        .border_t_1()
                        .border_color(skin.border)
                        .child(
                            self.briefing_open_button(
                                "briefing-resume-continue",
                                ButtonStyle::Primary,
                                ground,
                                resume,
                                "Resume Where I Left Off",
                                cx,
                            )
                            .tooltip("Resume the review · Enter"),
                        );
                    if let (Some(_), Some(req)) = (fresh, latest_req) {
                        actions = actions.child(self.briefing_open_button(
                            "briefing-continue-open-latest",
                            ButtonStyle::Neutral,
                            ground,
                            req,
                            "Open Latest",
                            cx,
                        ));
                    }
                    footer = Some(actions.into_any_element());
                }
                Some(HomeRow::Local(l)) => {
                    let raised = skin.ground(Ground::Raised);
                    let files: Vec<AnyElement> = if l.changed_files.is_empty() {
                        vec![
                            card_cell()
                                .ty(Ty::Body)
                                .text_color(skin.ink(Ink::Muted, raised))
                                .child("Working tree clean.")
                                .into_any_element(),
                        ]
                    } else {
                        l.changed_files
                            .iter()
                            .map(|f| {
                                div()
                                    .px(SPACE_12)
                                    .py(SPACE_4)
                                    .ty(Ty::Caption)
                                    .mono()
                                    .text_color(skin.ink(Ink::Text, raised))
                                    .child(f.clone())
                                    .into_any_element()
                            })
                            .collect()
                    };
                    body = body
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(SPACE_8)
                                .child(
                                    div()
                                        .ty(Ty::Title)
                                        .mono()
                                        .text_color(skin.ink(Ink::Text, fill))
                                        .child(l.path.display().to_string()),
                                )
                                .child(
                                    div()
                                        .ty(Ty::Caption)
                                        .text_color(skin.ink(Ink::Muted, fill))
                                        .child(if let Some(err) = &l.error {
                                            err.clone()
                                        } else {
                                            format!(
                                                "{} · {} changed · {} staged · ↑{}",
                                                l.branch,
                                                l.dirty_count,
                                                l.staged_count,
                                                l.ahead_count
                                            )
                                        }),
                                ),
                        )
                        .child(
                            section_heading("brief-tree-heading", "Working tree", skin).on(ground),
                        )
                        .child(card("brief-tree-card", "Working tree", skin).rows(files));
                    footer = Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_8)
                            .p(SPACE_12)
                            .border_t_1()
                            .border_color(skin.border)
                            .child(self.briefing_open_button(
                                "briefing-local-wt",
                                ButtonStyle::Primary,
                                ground,
                                OpenRequest::LocalWorktree(l.path.clone()),
                                "Worktree",
                                cx,
                            ))
                            .child(self.briefing_open_button(
                                "briefing-local-st",
                                ButtonStyle::Neutral,
                                ground,
                                OpenRequest::LocalIndex(l.path.clone()),
                                "Staged",
                                cx,
                            ))
                            .child(self.briefing_open_button(
                                "briefing-local-cmp",
                                ButtonStyle::Neutral,
                                ground,
                                OpenRequest::LocalGit {
                                    root: l.path.clone(),
                                    base: "main".into(),
                                    head: "HEAD".into(),
                                },
                                "main..HEAD",
                                cx,
                            ))
                            .into_any_element(),
                    );
                }
            }
        }

        let mut panel = div()
            .flex()
            .flex_col()
            .w(DRAWER_WIDTH)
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
                .shadow(sheet_shadow())
                .child(panel)
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }
}
