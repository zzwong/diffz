use super::state::{HomeNav, reset_home_layout_defaults};
use crate::app::Workbench;
use crate::design::{
    ANCHORED_FORM_MAX_HEIGHT, ANCHORED_GAP, ANCHORED_MARGIN, ANCHORED_MAX_HEIGHT, ButtonStyle,
    Role as Ty, SPACE_4, SPACE_8, SPACE_12, Segment, TypeStyle, anchored_overlay, button, card,
    row, section_label, segmented, toggle,
};
use crate::theme::{Ground, Ink};
use diffz_core::home::{HomeSettings, LaunchBehavior};
use gpui_kit::{prelude::*, *};

/// Launch choices in the order the segments show them.
const LAUNCH_CHOICES: [(&str, LaunchBehavior); 3] = [
    ("Always Home", LaunchBehavior::AlwaysHome),
    ("After 24h", LaunchBehavior::HomeAfter24h),
    ("Resume Last", LaunchBehavior::ResumeLast),
];

impl Workbench {
    /// Opens Customize under the button the click came from, or closes it and gives focus
    /// back to that button. A key opens it under the toolbar button.
    pub(crate) fn toggle_home_customize(
        &mut self,
        from_rail: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.home.customize_open {
            self.close_home_customize(window, cx);
        } else {
            // A hidden rail has no button to open beside.
            self.home.customize_from_rail = from_rail && self.home.rail_visible;
            self.home.customize_open = true;
            self.home.customize_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Closes Customize and gives focus back to the button it opened from, so the next Tab
    /// continues from there.
    pub(crate) fn close_home_customize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.home.customize_open = false;
        let back = if self.home.customize_from_rail {
            &self.home.customize_rail_button
        } else {
            &self.home.customize_button
        };
        back.focus(window, cx);
        cx.notify();
    }

    /// Whether the keyboard is inside the open Customize card, whose own controls take the
    /// keys Home otherwise reads for the inbox.
    pub(crate) fn home_customize_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.home.customize_open && self.home.customize_focus.contains_focused(window, cx)
    }

    pub(crate) fn home_customize_popover(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Raised;
        let h = &self.settings.home;
        let (anchor, back) = if self.home.customize_from_rail {
            (
                &self.home.customize_rail_anchor,
                &self.home.customize_rail_button,
            )
        } else {
            (&self.home.customize_anchor, &self.home.customize_button)
        };

        let setting = |id: &'static str,
                       label: &'static str,
                       sub: &'static str,
                       value: bool,
                       set: fn(&mut HomeSettings, bool)| {
            let flip = cx.listener(move |a, value: &bool, _, c| {
                set(&mut a.settings.home, *value);
                if !a.settings.home.show_local && a.home.nav == HomeNav::LocalGit {
                    a.home.nav = HomeNav::Inbox;
                }
                a.save_settings(c);
                c.notify();
            });
            row(id, label, skin).subtitle(sub).control(
                toggle(
                    SharedString::from(format!("{id}-switch")),
                    label,
                    value,
                    skin,
                )
                .on(on)
                .hide_label()
                .on_toggle(move |value, window, app| flip(&value, window, app)),
            )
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
        let pick_launch = cx.listener(|a, ix: &usize, _, c| {
            if let Some((_, mode)) = LAUNCH_CHOICES.get(*ix) {
                a.settings.home.launch = *mode;
                a.save_settings(c);
                c.notify();
            }
        });
        let close = std::rc::Rc::new(cx.listener(|a, _: &(), w, c| a.close_home_customize(w, c)));
        let reset = cx.listener(|a, _, _, c| {
            reset_home_layout_defaults(&mut a.settings.home);
            a.save_settings(c);
            a.status = "Home settings reset to defaults.".into();
            c.notify();
        });
        let done = close.clone();
        let dismiss = close;

        let chosen = LAUNCH_CHOICES
            .iter()
            .position(|(_, mode)| *mode == h.launch)
            .unwrap_or(0);
        let launch_cell = div()
            .px(SPACE_12)
            .py(SPACE_8)
            .flex()
            .flex_col()
            .gap(SPACE_8)
            .child(
                segmented("cust-launch", "On launch with no arguments", skin)
                    .on(on)
                    .segments(LAUNCH_CHOICES.map(|(label, _)| Segment::new(label)))
                    .chosen(chosen)
                    .on_pick(move |ix, window, app| pick_launch(&ix, window, app)),
            )
            .child(
                div()
                    .ty(Ty::Caption)
                    .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                    .child(launch_note),
            );

        // The popover is the card, so each section is a label over flat rows. The label takes
        // the rows' inset to line up with their text.
        let section = |id: &'static str, label: &'static str, card: crate::design::Card| {
            div()
                .flex()
                .flex_col()
                .pb(SPACE_4)
                .child(div().px(SPACE_4).child(section_label(id, label, skin, on)))
                .child(card.flat())
        };

        // The form is longer than a menu, so it takes the room the window has on the roomier
        // side of its button and scrolls only when that is not enough.
        let room = anchor.bounds().map_or(ANCHORED_MAX_HEIGHT, |bounds| {
            let height = window.viewport_size().height;
            let below = height - bounds.bottom();
            let above = bounds.top();
            below.max(above) - ANCHORED_GAP - ANCHORED_MARGIN * 2.
        });

        anchored_overlay("home-customize", "Customize Home", anchor, skin)
            .max_height(room.clamp(ANCHORED_MAX_HEIGHT, ANCHORED_FORM_MAX_HEIGHT))
            .focus(&self.home.customize_focus)
            .return_focus(Some(back.clone()))
            .on_dismiss(move |window, app| dismiss(&(), window, app))
            .child(section(
                "cust-sidebar",
                "Sidebar",
                card("cust-sidebar-card", "Sidebar", skin).rows([
                    setting(
                        "cust-saved",
                        "Saved repos",
                        "Repos you keep on Home",
                        h.show_saved,
                        |s, v| s.show_saved = v,
                    ),
                    setting(
                        "cust-starred",
                        "Starred repos (GitHub)",
                        "From gh; hide if you star a lot",
                        h.show_starred,
                        |s, v| s.show_starred = v,
                    ),
                    setting(
                        "cust-local",
                        "Local Git repositories",
                        "Recent checkouts, quick worktree diffs",
                        h.show_local,
                        |s, v| s.show_local = v,
                    ),
                ]),
            ))
            .child(section(
                "cust-workspace",
                "Workspace",
                card("cust-workspace-card", "Workspace", skin).rows([
                    setting(
                        "cust-briefing",
                        "PR briefing pane",
                        "Preview before opening a diff · I",
                        h.show_briefing,
                        |s, v| s.show_briefing = v,
                    ),
                    setting(
                        "cust-strip",
                        "“Pick up where you left off” strip",
                        "Most recent unfinished review",
                        h.show_continue_strip,
                        |s, v| s.show_continue_strip = v,
                    ),
                    setting(
                        "cust-gitlab",
                        "GitLab merge requests",
                        "Uses glab; hides MRs and glab status",
                        h.show_gitlab,
                        |s, v| s.show_gitlab = v,
                    ),
                ]),
            ))
            .child(section(
                "cust-launch-label",
                "On launch",
                card("cust-launch-card", "On launch", skin).row(launch_cell),
            ))
            .footer(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        button("cust-reset", "Reset Defaults", skin)
                            .style(ButtonStyle::Quiet)
                            .on(on)
                            .on_click(move |e, window, app| reset(e, window, app)),
                    )
                    .child(
                        button("cust-done", "Done", skin)
                            .on(on)
                            .on_click(move |_, window, app| done(&(), window, app)),
                    ),
            )
            .into_any_element()
    }
}
