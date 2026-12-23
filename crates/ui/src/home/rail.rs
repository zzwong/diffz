use super::state::{HomeNav, filter_starred, inbox_counts, local_repo_count};
use crate::app::Workbench;
use crate::design::{
    ButtonStyle, Role as Ty, SPACE_2, SPACE_4, SPACE_6, SPACE_8, SPACE_12, Status, TypeStyle,
    button, chip, empty, field, icon_button, list_row, loading, section_label, status_mark,
};
use crate::theme::{Ground, Ink, Skin, Tone};
use diffz_core::home::{HomeCache, QueueBucket, ToolStatus};
use gpui_kit::component::{Icon, IconName};
use gpui_kit::{prelude::*, *};

/// The rail's width. It holds the longest repository name Home shows without crowding the
/// list beside it.
const RAIL_WIDTH: Pixels = px(256.);

/// A group's label with its count in a Caption, and its actions at the end.
fn group_header(
    id: &'static str,
    text: &'static str,
    count: usize,
    skin: Skin,
    leading: Option<AnyElement>,
    trailing: Vec<AnyElement>,
) -> Div {
    let muted = skin.ink(Ink::Muted, skin.ground(Ground::Surface));
    div()
        .flex()
        .items_center()
        .gap(SPACE_2)
        .pr(SPACE_4)
        .children(leading)
        .child(
            section_label(id, text, skin, Ground::Surface)
                .flex()
                .items_center()
                .gap(SPACE_6)
                .child(
                    div()
                        .ty(Ty::Caption)
                        .text_color(muted)
                        .child(count.to_string()),
                ),
        )
        .child(div().flex_1())
        .children(trailing)
}

fn health_status(status: ToolStatus) -> Status {
    match status {
        ToolStatus::Ready => Status::Done,
        ToolStatus::Unauthenticated | ToolStatus::Error => Status::Failed,
        ToolStatus::Missing => Status::Skipped,
        ToolStatus::Offline => Status::Waiting,
    }
}

impl Workbench {
    pub(crate) fn home_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin().reader_rail();
        let ground = Ground::Surface;
        let (inbox_total, needs_count, mine_count) =
            inbox_counts(&self.home.cache, self.settings.home.show_gitlab);
        let continue_count = self.recent.len();
        let total_drafts: usize = self.recent.iter().map(|r| r.draft_count).sum();
        let local_count = local_repo_count(&self.settings.home);

        let nav_row = |id: &'static str,
                       label: &'static str,
                       count: usize,
                       badge: Option<String>,
                       target: HomeNav| {
            use gpui_kit::assets::IconName as Glyph;
            let icon = match target {
                HomeNav::Inbox => Glyph::Inbox,
                HomeNav::Continue => Glyph::Clock,
                HomeNav::NeedsReview => Glyph::List,
                HomeNav::MyPrs => Glyph::GitPullRequest,
                HomeNav::LocalGit | HomeNav::Repo { .. } => Glyph::GitBranch,
            };
            let mut row = list_row(id, label, skin)
                .leading(Icon::new(icon).size(crate::design::ICON_SIZE))
                .current(self.home.nav == target)
                .tail(count.to_string())
                .on_click(cx.listener(move |a, _, _, c| {
                    a.home.nav = target.clone();
                    a.home.selected = 0;
                    a.home.keyboard_cursor = false;
                    a.maybe_ensure_home_briefing(c);
                    c.notify();
                }));
            if let Some(text) = badge {
                row = row.accessory(chip(
                    SharedString::from(format!("{id}-badge")),
                    text,
                    Some(Tone::Warn),
                    skin,
                    ground,
                ));
            }
            row
        };

        let mut nav = div()
            .flex()
            .flex_col()
            .p(SPACE_8)
            .gap(SPACE_2)
            .child(nav_row(
                "home-nav-inbox",
                "Inbox",
                inbox_total,
                None,
                HomeNav::Inbox,
            ))
            .child(nav_row(
                "home-nav-continue",
                "Continue",
                continue_count,
                (total_drafts > 0).then(|| {
                    format!(
                        "{total_drafts} draft{}",
                        if total_drafts == 1 { "" } else { "s" }
                    )
                }),
                HomeNav::Continue,
            ))
            .child(nav_row(
                "home-nav-needs",
                "Needs review",
                needs_count,
                None,
                HomeNav::NeedsReview,
            ))
            .child(nav_row(
                "home-nav-mine",
                "My PRs",
                mine_count,
                None,
                HomeNav::MyPrs,
            ));

        if self.settings.home.show_local {
            nav = nav.child(nav_row(
                "home-nav-local",
                "Local Git",
                local_count,
                None,
                HomeNav::LocalGit,
            ));
        }

        let mut scroll_col = div()
            .id("home-rail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(SPACE_8);

        if self.settings.home.show_saved {
            let saved = &self.settings.home.saved_repos;
            scroll_col = scroll_col.child(group_header(
                "home-saved-label",
                "Saved",
                saved.len(),
                skin,
                None,
                vec![
                    icon_button(
                        "home-add-repo-toggle",
                        IconName::Plus,
                        "Save a repository",
                        skin,
                    )
                    .style(ButtonStyle::Quiet)
                    .selected(self.home.add_repo_open)
                    .tooltip("Save a repository (owner/repo)")
                    .on_click(cx.listener(|a, _, w, c| {
                        a.home.add_repo_open = !a.home.add_repo_open;
                        if a.home.add_repo_open {
                            a.home.add_repo_input.read(c).focus_handle(c).focus(w, c);
                        }
                        c.notify();
                    }))
                    .into_any_element(),
                ],
            ));
            if self.home.add_repo_open {
                scroll_col = scroll_col.child(
                    div().pb(SPACE_4).child(
                        field(
                            "home-add-repo-field",
                            "Repository to save",
                            &self.home.add_repo_input,
                            skin,
                        )
                        .icon(IconName::Plus),
                    ),
                );
            }
            if saved.is_empty() {
                scroll_col = scroll_col.child(empty(
                    "home-saved-empty",
                    "Save repos with + or from Starred.",
                    skin,
                    ground,
                ));
            }
            let any_local = saved.iter().any(|r| r.local_path.is_some());
            let mut saved_rows = div().flex().flex_col().gap(SPACE_2);
            for (ix, repo) in saved.iter().enumerate() {
                let provider = repo.provider.clone();
                let slug = repo.slug.clone();
                let remove_provider = repo.provider.clone();
                let remove_slug = repo.slug.clone();
                let active = matches!(
                    &self.home.nav,
                    HomeNav::Repo { provider: p, slug: s } if *p == provider && s.eq_ignore_ascii_case(&slug)
                );
                let key = HomeCache::repo_key(&repo.provider, &repo.slug);
                let open_count = self
                    .home
                    .cache
                    .repo_prs
                    .get(&key)
                    .map(|v| v.len())
                    .unwrap_or_else(|| {
                        self.home
                            .cache
                            .inbox
                            .iter()
                            .filter(|p| {
                                p.provider == repo.provider
                                    && p.repo_slug.eq_ignore_ascii_case(&repo.slug)
                                    && p.bucket != QueueBucket::RepoOpen
                            })
                            .count()
                    });
                let mut row = list_row(("home-saved", ix), repo.slug.clone(), skin)
                    .current(active)
                    .accessory(
                        icon_button(
                            ("home-unsave", ix),
                            IconName::Close,
                            format!("Remove {} from Saved", repo.slug),
                            skin,
                        )
                        .style(ButtonStyle::Quiet)
                        .tooltip("Remove from Saved")
                        .on_click(cx.listener(move |a, _, _, c| {
                            a.settings
                                .home
                                .remove_saved_repo(&remove_provider, &remove_slug);
                            a.save_settings(c);
                            a.status = format!("Removed {remove_slug} from Saved");
                            c.notify();
                        })),
                    )
                    .on_click(cx.listener(move |a, _, _, c| {
                        a.open_home_repo(provider.clone(), slug.clone(), c);
                    }));
                if any_local {
                    // A folder marks a repository with a local checkout; the others keep the
                    // same indent so the names line up.
                    row = row.leading(if repo.local_path.is_some() {
                        Icon::new(IconName::Folder).into_any_element()
                    } else {
                        div().into_any_element()
                    });
                }
                if open_count > 0 {
                    row = row.tail(open_count.to_string());
                }
                saved_rows = saved_rows.child(row);
            }
            scroll_col = scroll_col.child(saved_rows);
        }

        if self.settings.home.show_starred {
            let star_query = self.home.starred_filter_input.read(cx).value().to_string();
            let starred = filter_starred(
                &self.home.cache.starred,
                &self.settings.home.saved_repos,
                &star_query,
                self.settings.home.show_gitlab,
            );
            let collapsed = self.home.starred_collapsed;
            let mut trailing = Vec::new();
            if self.home.refreshing {
                trailing.push(
                    loading("home-starred-syncing", "Syncing", skin, ground).into_any_element(),
                );
            }
            trailing.push(
                button("home-star-hide", "Hide", skin)
                    .style(ButtonStyle::Quiet)
                    .tooltip("Hide Starred repositories")
                    .on_click(cx.listener(|a, _, _, c| {
                        a.settings.home.show_starred = false;
                        a.save_settings(c);
                        a.status = "Starred repos hidden · re-enable in Customize Home".into();
                        c.notify();
                    }))
                    .into_any_element(),
            );
            scroll_col = scroll_col.child(group_header(
                "home-starred-label",
                "Starred",
                starred.len(),
                skin,
                Some(
                    icon_button(
                        "home-star-collapse",
                        if collapsed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        },
                        if collapsed {
                            "Expand Starred"
                        } else {
                            "Collapse Starred"
                        },
                        skin,
                    )
                    .style(ButtonStyle::Quiet)
                    .on_click(cx.listener(|a, _, _, c| {
                        a.home.starred_collapsed = !a.home.starred_collapsed;
                        c.notify();
                    }))
                    .into_any_element(),
                ),
                trailing,
            ));
            if !collapsed {
                scroll_col = scroll_col.child(
                    div().pb(SPACE_4).child(
                        field(
                            "home-starred-field",
                            "Filter starred repositories",
                            &self.home.starred_filter_input,
                            skin,
                        )
                        .icon(IconName::Search),
                    ),
                );
                if self.home.cache.starred.is_empty() && self.home.refreshing {
                    scroll_col = scroll_col.child(loading(
                        "home-starred-loading",
                        "Loading starred…",
                        skin,
                        ground,
                    ));
                }
                let mut starred_rows = div().flex().flex_col().gap(SPACE_2);
                for (ix, repo) in starred.into_iter().take(40).enumerate() {
                    let provider = repo.provider.clone();
                    let slug = repo.slug.clone();
                    let save_provider = repo.provider.clone();
                    let save_slug = repo.slug.clone();
                    let active = matches!(
                        &self.home.nav,
                        HomeNav::Repo { provider: p, slug: s } if *p == provider && s.eq_ignore_ascii_case(&slug)
                    );
                    starred_rows = starred_rows.child(
                        list_row(("home-starred", ix), repo.slug.clone(), skin)
                            .current(active)
                            .accessory(
                                icon_button(
                                    ("home-promote", ix),
                                    IconName::Plus,
                                    format!("Save {} to Home", repo.slug),
                                    skin,
                                )
                                .style(ButtonStyle::Quiet)
                                .tooltip("Save repository to Home")
                                .on_click(cx.listener(
                                    move |a, _, _, c| {
                                        a.settings.home.add_saved_repo(
                                            save_provider.clone(),
                                            &save_slug,
                                            None,
                                        );
                                        a.save_settings(c);
                                        a.status = format!("Saved {save_slug} to Home");
                                        c.notify();
                                    },
                                )),
                            )
                            .on_click(cx.listener(move |a, _, _, c| {
                                a.open_home_repo(provider.clone(), slug.clone(), c);
                            })),
                    );
                }
                scroll_col = scroll_col.child(starred_rows);
            }
        }

        let mut health_box = div()
            .flex()
            .flex_col()
            .px(SPACE_12)
            .py(SPACE_8)
            .gap(SPACE_4)
            .border_t_1()
            .border_color(skin.border);
        let fill = skin.ground(ground);
        for h in &self.home.health {
            if h.tool == "glab" && !self.settings.home.show_gitlab {
                continue;
            }
            health_box = health_box.child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_8)
                    .ty(Ty::Caption)
                    .child(status_mark(
                        SharedString::from(format!("home-health-{}", h.tool)),
                        health_status(h.status),
                        skin,
                        ground,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_color(skin.ink(Ink::Text, fill))
                            .child(h.tool.clone()),
                    )
                    .child(
                        div()
                            .text_color(skin.ink(Ink::Muted, fill))
                            .child(h.detail.clone()),
                    ),
            );
        }
        if self.home.health.is_empty() {
            // Plain text: a spinner here would keep the idle window redrawing while the
            // tool check has not answered.
            health_box = health_box.child(
                div()
                    .ty(Ty::Caption)
                    .text_color(skin.ink(Ink::Muted, fill))
                    .child("Checking gh / git…"),
            );
        }

        let customize = list_row("home-rail-customize", "Customize Home", skin)
            .role(Role::Button)
            .leading(Icon::new(IconName::Settings))
            .current(self.home.customize_open && self.home.customize_from_rail)
            .focus_handle(&self.home.customize_rail_button)
            .on_click(cx.listener(|a, _, w, c| a.toggle_home_customize(true, w, c)));

        div()
            .flex()
            .flex_col()
            .w(RAIL_WIDTH)
            .flex_shrink_0()
            .h_full()
            .bg(skin.surface)
            .child(nav)
            .child(scroll_col)
            .child(health_box)
            .child(
                div().p(SPACE_8).child(
                    div()
                        .relative()
                        .child(customize)
                        .child(self.home.customize_rail_anchor.probe()),
                ),
            )
            .into_any_element()
    }
}
