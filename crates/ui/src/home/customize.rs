use super::state::{HomeNav, reset_home_layout_defaults};
use crate::app::Workbench;
use diffz_core::home::LaunchBehavior;
use gpui_kit::component::{Sizable, StyledExt, button::*};
use gpui_kit::{prelude::*, *};

impl Workbench {
    pub(crate) fn home_customize_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let h = &self.settings.home;

        let toggle_row = |id: &'static str,
                          label: &'static str,
                          sub: &'static str,
                          on: bool,
                          action: fn(&mut Workbench)| {
            Button::new(id)
                .cursor_pointer()
                .ghost()
                .w_full()
                .justify_start()
                .child(
                    div()
                        .h_flex()
                        .w_full()
                        .gap_3()
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_size(px(12.5)).child(label))
                                .child(div().text_size(px(11.)).text_color(skin.muted).child(sub)),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .text_size(px(10.5))
                                .bg(if on {
                                    skin.accent.opacity(0.18)
                                } else {
                                    skin.base
                                })
                                .text_color(if on { skin.accent } else { skin.muted })
                                .child(if on { "On" } else { "Off" }),
                        ),
                )
                .on_click(cx.listener(move |a, _, _, c| {
                    action(a);
                    if !a.settings.home.show_local && a.home.nav == HomeNav::LocalGit {
                        a.home.nav = HomeNav::Inbox;
                    }
                    a.save_settings(c);
                    c.notify();
                }))
        };

        let launch_btn = |id: &'static str, label: &'static str, mode: LaunchBehavior| {
            let active = h.launch == mode;
            Button::new(id)
                .cursor_pointer()
                .ghost()
                .small()
                .flex_1()
                .when(active, |b| {
                    b.bg(skin.accent.opacity(0.18)).text_color(skin.accent)
                })
                .label(label)
                .on_click(cx.listener(move |a, _, _, c| {
                    a.settings.home.launch = mode;
                    a.save_settings(c);
                    c.notify();
                }))
        };

        let launch_note = match h.launch {
            LaunchBehavior::AlwaysHome => "Launching with no arguments always opens Home.",
            LaunchBehavior::HomeAfter24h => {
                "Resume the last review if it was opened in the past 24 hours; otherwise Home."
            }
            LaunchBehavior::ResumeLast => {
                "Reopen the last review straight away. Home stays one click away."
            }
        };

        let card = div()
            .id("home-customize-card")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .v_flex()
            .w(px(340.))
            .p_3()
            .gap_1()
            .bg(skin.raised)
            .border_1()
            .border_color(skin.border)
            .rounded_lg()
            .shadow_lg()
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(skin.muted)
                    .child("SIDEBAR"),
            )
            .child(toggle_row(
                "cust-saved",
                "Saved repos",
                "Repos you keep on Home",
                h.show_saved,
                |a| a.settings.home.show_saved = !a.settings.home.show_saved,
            ))
            .child(toggle_row(
                "cust-starred",
                "Starred repos (GitHub)",
                "From gh; hide if you star a lot",
                h.show_starred,
                |a| a.settings.home.show_starred = !a.settings.home.show_starred,
            ))
            .child(toggle_row(
                "cust-local",
                "Local Git repositories",
                "Recent checkouts, quick worktree diffs",
                h.show_local,
                |a| a.settings.home.show_local = !a.settings.home.show_local,
            ))
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(skin.muted)
                    .child("WORKSPACE"),
            )
            .child(toggle_row(
                "cust-briefing",
                "PR briefing pane",
                "Preview before opening a diff (I)",
                h.show_briefing,
                |a| a.settings.home.show_briefing = !a.settings.home.show_briefing,
            ))
            .child(toggle_row(
                "cust-strip",
                "“Pick up where you left off” strip",
                "Most recent unfinished review",
                h.show_continue_strip,
                |a| a.settings.home.show_continue_strip = !a.settings.home.show_continue_strip,
            ))
            .child(toggle_row(
                "cust-gitlab",
                "GitLab merge requests",
                "Uses glab; hides MRs and glab status",
                h.show_gitlab,
                |a| a.settings.home.show_gitlab = !a.settings.home.show_gitlab,
            ))
            .child(
                div()
                    .px_2()
                    .pt_2()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(skin.muted)
                    .child("ON LAUNCH (NO ARGUMENTS)"),
            )
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .px_2()
                    .child(launch_btn(
                        "cust-launch-home",
                        "Always Home",
                        LaunchBehavior::AlwaysHome,
                    ))
                    .child(launch_btn(
                        "cust-launch-24h",
                        "After 24h",
                        LaunchBehavior::HomeAfter24h,
                    ))
                    .child(launch_btn(
                        "cust-launch-resume",
                        "Resume last",
                        LaunchBehavior::ResumeLast,
                    )),
            )
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_size(px(11.))
                    .text_color(skin.muted)
                    .child(launch_note),
            )
            .child(
                div()
                    .h_flex()
                    .px_2()
                    .pt_1()
                    .border_t_1()
                    .border_color(skin.border)
                    .child(
                        Button::new("cust-reset")
                            .cursor_pointer()
                            .ghost()
                            .small()
                            .label("Reset defaults")
                            .on_click(cx.listener(|a, _, _, c| {
                                reset_home_layout_defaults(&mut a.settings.home);
                                a.save_settings(c);
                                a.status = "Home settings reset to defaults.".into();
                                c.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("cust-done")
                            .cursor_pointer()
                            .ghost()
                            .small()
                            .label("Done")
                            .on_click(cx.listener(|a, _, _, c| {
                                a.home.customize_open = false;
                                c.notify();
                            })),
                    ),
            );

        div()
            .id("home-customize-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, _, _, c| {
                    a.home.customize_open = false;
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .child(div().absolute().top(px(52.)).right(px(16.)).child(card))
            .into_any_element()
    }
}
