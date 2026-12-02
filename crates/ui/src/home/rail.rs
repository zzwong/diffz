use super::state::{HomeNav, filter_starred, inbox_counts, local_repo_count};
use crate::app::Workbench;
use diffz_core::home::{HomeCache, QueueBucket, ToolStatus};
use gpui_kit::component::{
    IconName, Sizable, StyledExt, button::*, input::Input, spinner::Spinner,
};
use gpui_kit::{prelude::*, *};

impl Workbench {
    pub(crate) fn home_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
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
            let active = self.home.nav == target;
            Button::new(id)
                .cursor_pointer()
                .ghost()
                .small()
                .w_full()
                .justify_start()
                .when(active, |b| {
                    b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                })
                .child(
                    div()
                        .h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .child(div().flex_1().min_w_0().text_left().child(label))
                        .when_some(badge, |d, text| {
                            d.child(
                                div()
                                    .px_1p5()
                                    .rounded_sm()
                                    .text_size(px(10.))
                                    .bg(skin.warning.opacity(0.16))
                                    .text_color(skin.warning)
                                    .child(text),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(if active { skin.accent } else { skin.muted })
                                .child(count.to_string()),
                        ),
                )
                .on_click(cx.listener(move |a, _, _, c| {
                    a.home.nav = target.clone();
                    a.home.selected = 0;
                    a.maybe_ensure_home_briefing(c);
                    c.notify();
                }))
        };

        let mut nav = div()
            .v_flex()
            .p_2()
            .gap_0p5()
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
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();

        if self.settings.home.show_saved {
            let saved = &self.settings.home.saved_repos;
            scroll_col = scroll_col.child(
                div()
                    .h_flex()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .gap_1()
                    .text_size(px(10.5))
                    .text_color(skin.muted)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("SAVED")
                    .child(div().flex_1().child(saved.len().to_string()))
                    .child(
                        Button::new("home-add-repo-toggle")
                            .cursor_pointer()
                            .ghost()
                            .small()
                            .label("+")
                            .tooltip("Save a repository (owner/repo)")
                            .on_click(cx.listener(|a, _, w, c| {
                                a.home.add_repo_open = !a.home.add_repo_open;
                                if a.home.add_repo_open {
                                    a.home.add_repo_input.read(c).focus_handle(c).focus(w, c);
                                }
                                c.notify();
                            })),
                    ),
            );
            if self.home.add_repo_open {
                scroll_col = scroll_col.child(
                    div()
                        .px_2()
                        .pb_1()
                        .child(Input::new(&self.home.add_repo_input)),
                );
            }
            if saved.is_empty() {
                scroll_col = scroll_col.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_size(px(12.))
                        .text_color(skin.muted)
                        .child("Save repos with + or from Starred."),
                );
            }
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
                let has_local = repo.local_path.is_some();
                scroll_col = scroll_col.child(
                    div()
                        .h_flex()
                        .mx_2()
                        .gap_1()
                        .child(
                            Button::new(("home-saved", ix))
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .flex_1()
                                .min_w_0()
                                .justify_start()
                                .when(active, |b| {
                                    b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                                })
                                .child(
                                    div()
                                        .h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1p5()
                                        .when(has_local, |d| {
                                            d.child(
                                                div().size(px(6.)).rounded_full().bg(skin.positive),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_ellipsis()
                                                .text_size(px(12.5))
                                                .child(repo.slug.clone()),
                                        )
                                        .when(open_count > 0, |d| {
                                            d.child(
                                                div()
                                                    .px_1p5()
                                                    .rounded_sm()
                                                    .text_size(px(10.5))
                                                    .bg(skin.raised)
                                                    .text_color(skin.muted)
                                                    .child(open_count.to_string()),
                                            )
                                        }),
                                )
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.open_home_repo(provider.clone(), slug.clone(), c);
                                })),
                        )
                        .child(
                            Button::new(("home-unsave", ix))
                                .cursor_pointer()
                                .ghost()
                                .small()
                                .label("×")
                                .tooltip("Remove from Saved")
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.settings
                                        .home
                                        .remove_saved_repo(&remove_provider, &remove_slug);
                                    a.save_settings(c);
                                    a.status = format!("Removed {remove_slug} from Saved");
                                    c.notify();
                                })),
                        ),
                );
            }
        }

        if self.settings.home.show_starred {
            let star_query = self.home.starred_filter_input.read(cx).value().to_string();
            let starred = filter_starred(
                &self.home.cache.starred,
                &self.settings.home.saved_repos,
                &star_query,
                self.settings.home.show_gitlab,
            );
            scroll_col = scroll_col.child(
                div()
                    .id("home-starred-heading")
                    .h_flex()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .gap_1()
                    .text_size(px(10.5))
                    .text_color(skin.muted)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        Button::new("home-star-collapse")
                            .cursor_pointer()
                            .ghost()
                            .small()
                            .icon(if self.home.starred_collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .on_click(cx.listener(|a, _, _, c| {
                                a.home.starred_collapsed = !a.home.starred_collapsed;
                                c.notify();
                            })),
                    )
                    .child("STARRED")
                    .when(self.home.refreshing, |header| {
                        header.child(Spinner::new().xsmall().color(skin.muted))
                    })
                    .child(div().flex_1().child(starred.len().to_string()))
                    .child(
                        Button::new("home-star-hide")
                            .cursor_pointer()
                            .ghost()
                            .small()
                            .label("Hide")
                            .tooltip("Hide Starred repositories")
                            .on_click(cx.listener(|a, _, _, c| {
                                a.settings.home.show_starred = false;
                                a.save_settings(c);
                                a.status =
                                    "Starred repos hidden · re-enable in Customize Home".into();
                                c.notify();
                            })),
                    ),
            );
            if !self.home.starred_collapsed {
                scroll_col = scroll_col.child(
                    div()
                        .px_2()
                        .pb_1()
                        .child(Input::new(&self.home.starred_filter_input)),
                );
                if self.home.cache.starred.is_empty() && self.home.refreshing {
                    scroll_col = scroll_col.child(
                        div()
                            .id("home-starred-loading")
                            .h_flex()
                            .gap_2()
                            .px_3()
                            .py_1()
                            .text_size(px(11.))
                            .text_color(skin.muted)
                            .child(Spinner::new().xsmall().color(skin.muted))
                            .child("Loading starred…"),
                    );
                }
                for (ix, repo) in starred.into_iter().take(40).enumerate() {
                    let provider = repo.provider.clone();
                    let slug = repo.slug.clone();
                    let save_provider = repo.provider.clone();
                    let save_slug = repo.slug.clone();
                    let active = matches!(
                        &self.home.nav,
                        HomeNav::Repo { provider: p, slug: s } if *p == provider && s.eq_ignore_ascii_case(&slug)
                    );
                    scroll_col = scroll_col.child(
                        div()
                            .h_flex()
                            .mx_2()
                            .gap_1()
                            .child(
                                Button::new(("home-starred", ix))
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .flex_1()
                                    .min_w_0()
                                    .justify_start()
                                    .when(active, |b| {
                                        b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_ellipsis()
                                            .text_size(px(12.5))
                                            .child(repo.slug.clone()),
                                    )
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.open_home_repo(provider.clone(), slug.clone(), c);
                                    })),
                            )
                            .child(
                                Button::new(("home-promote", ix))
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .label("+")
                                    .tooltip("Save repository to Home")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.settings.home.add_saved_repo(
                                            save_provider.clone(),
                                            &save_slug,
                                            None,
                                        );
                                        a.save_settings(c);
                                        a.status = format!("Saved {save_slug} to Home");
                                        c.notify();
                                    })),
                            ),
                    );
                }
            }
        }

        let mut health_box = div()
            .v_flex()
            .px_3()
            .py_2()
            .gap_1()
            .border_t_1()
            .border_color(skin.border)
            .text_size(px(11.5));
        for h in &self.home.health {
            if h.tool == "glab" && !self.settings.home.show_gitlab {
                continue;
            }
            let dot_color = match h.status {
                ToolStatus::Ready => skin.positive,
                ToolStatus::Unauthenticated | ToolStatus::Error => skin.negative,
                ToolStatus::Missing | ToolStatus::Offline => skin.muted,
            };
            health_box = health_box.child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(div().size(px(7.)).rounded_full().bg(dot_color))
                    .child(div().flex_1().child(h.tool.clone()))
                    .child(div().text_color(skin.muted).child(h.detail.clone())),
            );
        }
        if self.home.health.is_empty() {
            health_box = health_box.child(div().text_color(skin.muted).child("Checking gh / git…"));
        }

        div()
            .v_flex()
            .w(px(256.))
            .flex_shrink_0()
            .h_full()
            .bg(skin.surface)
            .border_r_1()
            .border_color(skin.border)
            .child(nav)
            .child(scroll_col)
            .child(health_box)
            .child(
                div().px_2().pb_2().child(
                    Button::new("home-rail-customize")
                        .cursor_pointer()
                        .ghost()
                        .small()
                        .w_full()
                        .when(self.home.customize_open, |b| {
                            b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                        })
                        .label("Customize Home")
                        .on_click(cx.listener(|a, _, _, c| {
                            a.home.customize_open = !a.home.customize_open;
                            c.notify();
                        })),
                ),
            )
            .into_any_element()
    }
}
