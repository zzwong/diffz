mod files;
use crate::commands::tip;
use crate::icons::AppIcon;
use crate::{
    app::{Panel, Workbench},
    commands::Command,
    controls::{toolbar_button, toolbar_toggle},
};
use gpui_kit::component::{Icon, IconName, Sizable, StyledExt, TitleBar, button::*};
use gpui_kit::{prelude::*, *};

fn titlebar_left_inset(is_macos: bool, is_fullscreen: bool) -> Option<f32> {
    (is_macos && is_fullscreen).then_some(0.)
}

/// The bordered key box the footer hints and the keyboard sheet share.
pub(crate) fn keycap(border: Hsla, text: String) -> Div {
    div()
        .h_flex()
        .justify_center()
        .h(px(18.))
        .min_w(px(18.))
        .flex_shrink_0()
        .px(px(4.))
        .line_height(px(14.))
        .border_1()
        .border_color(border)
        .rounded_sm()
        .text_size(px(10.))
        .child(text)
}

/// What the footer knows about the moment, so the hints can follow it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct HintContext {
    pub source_open: bool,
    pub tree_focused: bool,
    pub find_focused: bool,
    pub selection: bool,
}
pub(crate) struct Hint {
    /// Commands whose bound keys make the key text; empty when `fixed` supplies it.
    keys: &'static [Command],
    /// Key text for a hint no command owns: a modifier prefix and the key after it.
    fixed: (&'static str, &'static str),
    pub(crate) label: &'static str,
    /// What a click runs; without one the hint is a plain chip.
    command: Option<Command>,
}
impl Hint {
    fn key_text(&self) -> String {
        if self.keys.is_empty() {
            crate::commands::fixed_key(self.fixed.0, self.fixed.1)
        } else {
            self.keys
                .iter()
                .copied()
                .filter_map(crate::commands::shortcut)
                .collect::<Vec<_>>()
                .join(" ")
        }
    }
}
const fn run(keys: &'static [Command], label: &'static str, command: Command) -> Hint {
    Hint {
        keys,
        fixed: ("", ""),
        label,
        command: Some(command),
    }
}
const fn fixed(modifier: &'static str, key: &'static str, label: &'static str) -> Hint {
    Hint {
        keys: &[],
        fixed: (modifier, key),
        label,
        command: None,
    }
}
/// Pick the few hints worth the footer's width for what is on screen.
pub(crate) fn footer_hints(ctx: HintContext) -> &'static [Hint] {
    const NO_SOURCE: &[Hint] = &[
        run(&[Command::Open], "open source", Command::Open),
        run(&[Command::Recent], "recent reviews", Command::Recent),
    ];
    const TREE: &[Hint] = &[
        fixed("", "↵", "open"),
        fixed("", "Space", "reviewed"),
        fixed("", "← →", "fold"),
    ];
    const FIND: &[Hint] = &[
        fixed("", "↵", "next"),
        fixed("shift-", "↵", "previous"),
        run(&[Command::Cancel], "close", Command::Cancel),
    ];
    const SELECTION: &[Hint] = &[
        run(&[Command::Comment], "comment", Command::Comment),
        run(&[Command::Copy], "copy", Command::Copy),
        run(&[Command::Cancel], "clear", Command::Cancel),
    ];
    const READING: &[Hint] = &[
        run(&[Command::NextHunk], "next hunk", Command::NextHunk),
        run(
            &[Command::PreviousFile, Command::NextFile],
            "files",
            Command::NextFile,
        ),
        run(&[Command::Comment], "comment", Command::Comment),
    ];
    if !ctx.source_open {
        NO_SOURCE
    } else if ctx.tree_focused {
        TREE
    } else if ctx.find_focused {
        FIND
    } else if ctx.selection {
        SELECTION
    } else {
        READING
    }
}

impl Workbench {
    pub(crate) fn topbar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let title = self
            .active
            .as_ref()
            .map_or("diffz", |a| a.snapshot.title.as_str());
        let remote = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref());
        let (pill_label, pill_fg, pill_bg) = match remote {
            None => ("Local", skin.accent, skin.accent.opacity(0.1)),
            Some(r) if r.compare.is_some() => ("Compare", skin.muted, skin.muted.opacity(0.12)),
            Some(r) if r.merged => ("Merged", skin.function, skin.function.opacity(0.12)),
            Some(r) if r.draft => ("Draft", skin.warning, skin.warning.opacity(0.12)),
            Some(r) if !r.open => ("Closed", skin.muted, skin.muted.opacity(0.12)),
            Some(_) => ("Review", skin.accent, skin.accent.opacity(0.1)),
        };
        let author = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.overview.author.clone());
        let decision = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.overview.decision);
        let totals = self.active.as_ref().map(|a| {
            (
                a.snapshot
                    .patch
                    .files
                    .iter()
                    .map(|f| f.additions())
                    .sum::<usize>(),
                a.snapshot
                    .patch
                    .files
                    .iter()
                    .map(|f| f.deletions())
                    .sum::<usize>(),
            )
        });
        let mut titlebar = TitleBar::new();
        if let Some(inset) = titlebar_left_inset(cfg!(target_os = "macos"), window.is_fullscreen())
        {
            titlebar = titlebar.pl(px(inset));
        }
        titlebar
            .on_close_window(cx.listener(|a, _, window, cx| {
                if a.unsaved() || a.busy {
                    a.status = "Let pending changes finish saving before you close.".into();
                    cx.notify();
                } else {
                    window.remove_window();
                }
            }))
            .bg(skin.surface)
            .border_color(skin.border)
            // gpui-component puts children into a flex_shrink_0 bar, so an in-flow row always
            // matches its content width. The absolute inner row uses the wrapper's definite
            // width, and the title can then truncate.
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(if self.showing_home {
                        let last_title = self.active.as_ref().map(|a| a.snapshot.title.clone());
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .h_flex()
                            .gap_2()
                            .pr_2()
                            .child(
                                toolbar_toggle(
                                    Button::new("home-rail-toggle"),
                                    self.home.rail_visible,
                                    skin,
                                )
                                .icon(IconName::PanelLeft)
                                .toggled(self.home.rail_visible)
                                .accessibility_label("Toggle Home sidebar")
                                .tooltip(tip("Toggle sidebar", Command::Files))
                                .on_click(
                                    cx.listener(|a, _, w, c| a.command(Command::Files, w, c)),
                                ),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(skin.accent)
                                    .bg(skin.accent.opacity(0.14))
                                    .child("Home"),
                            )
                            .when_some(last_title, |d, last| {
                                d.child(
                                    Button::new("home-return-reader")
                                        .cursor_pointer()
                                        .ghost()
                                        .small()
                                        .max_w(px(260.))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_ellipsis()
                                                .child(format!("↩ {last}")),
                                        )
                                        .tooltip("Return to active review")
                                        .on_click(cx.listener(|a, _, w, c| {
                                            a.showing_home = false;
                                            a.diff_focus.focus(w, c);
                                            c.notify();
                                        })),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                Button::new("open")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .label("Open")
                                    .tooltip(tip("Open source", Command::Open))
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Open, w, c)),
                                    ),
                            )
                            .child(
                                Button::new("home-refresh")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .icon(IconName::RotateCw)
                                    .loading(self.home.refreshing)
                                    .label(if self.home.refreshing {
                                        "Refreshing…"
                                    } else {
                                        "Refresh"
                                    })
                                    .tooltip(tip("Refresh Home", Command::Refresh))
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Refresh, w, c)),
                                    ),
                            )
                    } else {
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .h_flex()
                            .gap_2()
                            .pr_2()
                            .child(
                                Button::new("reader-home")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .label("← Home")
                                    .tooltip("Back to Home")
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Home, w, c)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("files-hover")
                                    .flex_shrink_0()
                                    .on_hover(cx.listener(|a, hovered: &bool, w, c| {
                                        let close =
                                            a.files_peek.hover_button(*hovered, a.files_visible);
                                        a.files_peek_hovered(close, w, c);
                                    }))
                                    .child(
                                        // Active only while pinned open: a hover peek
                                        // is transient, and a click there pins it.
                                        toolbar_toggle(
                                            Button::new("files"),
                                            self.files_visible,
                                            skin,
                                        )
                                        .icon(IconName::PanelLeft)
                                        .toggled(self.files_visible)
                                        .accessibility_label("Toggle file tree")
                                        .tooltip(tip("Toggle file tree", Command::Files))
                                        .on_click(
                                            cx.listener(|a, _, w, c| {
                                                a.command(Command::Files, w, c)
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .text_size(px(10.))
                                    .text_color(pill_fg)
                                    .bg(pill_bg)
                                    .child(pill_label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title.to_owned()),
                            )
                            .when_some(author, |d, author| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.))
                                        .text_color(skin.muted)
                                        .child(format!("by {author}")),
                                )
                            })
                            .when_some(decision, |d, decision| {
                                use diffz_core::review_details::ReviewDecision;
                                let fg = match decision {
                                    ReviewDecision::Approved => skin.positive,
                                    ReviewDecision::ChangesRequested => skin.negative,
                                };
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(fg.opacity(0.5))
                                        .bg(fg.opacity(0.1))
                                        .text_size(px(10.))
                                        .text_color(fg)
                                        .child(decision.label()),
                                )
                            })
                            .when_some(totals, |d, (adds, dels)| {
                                d.child(
                                    div()
                                        .h_flex()
                                        .flex_shrink_0()
                                        .gap_2()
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
                            })
                            .child(
                                Button::new("open")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .ghost()
                                    .small()
                                    .label("Open")
                                    .tooltip(tip("Open source", Command::Open))
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Open, w, c)),
                                    ),
                            )
                            .child(
                                Button::new("preview")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .primary()
                                    .small()
                                    .label("Review")
                                    .tooltip(tip(
                                        "Review summary and local drafts",
                                        Command::Preview,
                                    ))
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Preview, w, c)),
                                    ),
                            )
                    }),
            )
            .into_any_element()
    }
    pub(crate) fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let (wrap, split, font, path, moved, adds, dels) = self
            .viewport
            .as_ref()
            .map(|v| {
                let v = v.borrow();
                let file = v.snapshot.file(&v.file);
                (
                    v.wrap,
                    v.split,
                    v.font_size,
                    file.as_ref().map_or(String::new(), |f| f.display_path()),
                    file.as_ref().and_then(|f| f.move_label()),
                    file.as_ref().map_or(0, |f| f.additions()),
                    file.as_ref().map_or(0, |f| f.deletions()),
                )
            })
            .unwrap_or((true, false, 14., String::new(), None, 0, 0));
        let prose = self.viewport.is_some() && diffz_core::presentation::default_wrap(&path);
        let rich = self.settings.rich;
        let rich_inline = self.settings.rich_inline;
        let reviewed = self
            .active
            .as_ref()
            .zip(self.viewport.as_ref())
            .is_some_and(|(a, v)| {
                a.view
                    .preferences
                    .viewed
                    .get(&v.borrow().file.0)
                    .copied()
                    .unwrap_or(false)
            });
        div()
            .h_flex()
            .h(px(38.))
            .flex_shrink_0()
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(skin.border)
            .child(match moved {
                Some(m) => {
                    let dim = skin.muted.opacity(0.7);
                    div()
                        .id("toolbar-path")
                        .aria_label(m.plain())
                        .h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .font_family(crate::theme::code_font())
                        .child(div().flex_shrink_0().child(m.prefix.clone()))
                        .child(div().flex_shrink_0().text_color(dim).child(format!(
                            "{}{} → ",
                            if m.folded() { "{" } else { "" },
                            m.old
                        )))
                        .child(div().child(m.new.clone()))
                        .when(m.folded(), |d| d.child(div().text_color(dim).child("}")))
                        .child(div().flex_shrink_0().child(m.suffix.clone()))
                        .into_any_element()
                }
                None => div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis_middle()
                    .text_size(px(12.))
                    .font_family(crate::theme::code_font())
                    .child(path)
                    .into_any_element(),
            })
            .child(
                Button::new("reviewed")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .label(if reviewed {
                        "✓ Reviewed"
                    } else {
                        "Mark reviewed"
                    })
                    .accessibility_label(if reviewed {
                        "Mark file unreviewed"
                    } else {
                        "Mark file reviewed"
                    })
                    .when(reviewed, |b| {
                        b.text_color(skin.positive).bg(skin.positive.opacity(0.1))
                    })
                    .tooltip("Mark this file reviewed or unreviewed · Space in the file tree")
                    .on_click(cx.listener(|a, _, _, c| a.toggle_reviewed(c))),
            )
            .when(self.viewport.is_some(), |b| {
                b.child(
                    div()
                        .h_flex()
                        .gap_1()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .child(div().text_color(skin.positive).child(format!("+{adds}")))
                        .child(div().text_color(skin.negative).child(format!("−{dels}"))),
                )
            })
            .child(
                toolbar_toggle(Button::new("wrap"), wrap, skin)
                    .icon(Icon::new(AppIcon::WrapText))
                    .accessibility_label(if wrap {
                        "Soft wrap: on"
                    } else {
                        "Soft wrap: off"
                    })
                    .tooltip(tip(
                        if wrap {
                            "Soft wrap: on"
                        } else {
                            "Soft wrap: off"
                        },
                        Command::Wrap,
                    ))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Wrap, w, c))),
            )
            .child(
                toolbar_toggle(Button::new("split"), split, skin)
                    .icon(Icon::new(if split {
                        AppIcon::Columns2
                    } else {
                        AppIcon::Rows2
                    }))
                    .accessibility_label(if split {
                        "Switch to unified layout"
                    } else {
                        "Switch to split layout"
                    })
                    .tooltip(tip(
                        if split {
                            "Switch to unified layout"
                        } else {
                            "Switch to split layout"
                        },
                        Command::Split,
                    ))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Split, w, c))),
            )
            .when(prose, |b| {
                b.child(
                    toolbar_toggle(Button::new("rich"), rich, skin)
                        .icon(IconName::BookOpen)
                        .accessibility_label(if rich {
                            "Show source diff"
                        } else {
                            "Show rendered prose diff"
                        })
                        .tooltip(tip(
                            if rich {
                                "Rich diff: on"
                            } else {
                                "Rich diff: off"
                            },
                            Command::Rich,
                        ))
                        .on_click(cx.listener(|a, _, w, c| a.command(Command::Rich, w, c))),
                )
                .when(rich, |b| {
                    b.child(
                        toolbar_toggle(Button::new("rich-inline"), rich_inline, skin)
                            .icon(IconName::ALargeSmall)
                            .accessibility_label(if rich_inline {
                                "Turn off word marks in rich diff"
                            } else {
                                "Turn on word marks in rich diff"
                            })
                            .tooltip(tip(
                                if rich_inline {
                                    "Word marks: on (prototype)"
                                } else {
                                    "Word marks: off (prototype)"
                                },
                                Command::RichInline,
                            ))
                            .on_click(
                                cx.listener(|a, _, w, c| a.command(Command::RichInline, w, c)),
                            ),
                    )
                })
            })
            .child(div().w(px(1.)).h(px(16.)).mx_2().bg(skin.border))
            .child(
                toolbar_button(Button::new("smaller"))
                    .label("−")
                    .tooltip(tip("Smaller code text", Command::ZoomOut))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::ZoomOut, w, c))),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(skin.muted)
                    .child(format!("{font:.0}")),
            )
            .child(
                toolbar_button(Button::new("larger"))
                    .label("+")
                    .tooltip(tip("Larger code text", Command::ZoomIn))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::ZoomIn, w, c))),
            )
            .child(
                toolbar_button(Button::new("find"))
                    .icon(IconName::Search)
                    .accessibility_label("Find in diff")
                    .tooltip(tip("Find in diff", Command::Find))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Find, w, c))),
            )
            .child(
                toolbar_button(Button::new("notes"))
                    .label("Overview")
                    .tooltip(tip("Description, comments and checks", Command::Inspector))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Inspector, w, c))),
            )
            .into_any_element()
    }
    pub(crate) fn hint_context(&self, window: &Window, cx: &App) -> HintContext {
        HintContext {
            // A review stays loaded while Home is on screen, so the loaded review is not what
            // the window shows.
            source_open: !self.showing_home && self.active.is_some(),
            tree_focused: self.browser.focus.is_focused(window),
            find_focused: self.find_visible
                && (self.find_input.read(cx).focus_handle(cx).is_focused(window)
                    || self.find_next_focus.contains_focused(window, cx)),
            selection: self
                .viewport
                .as_ref()
                .is_some_and(|v| v.borrow().selection.is_some()),
        }
    }
    pub(crate) fn footer(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        // Every ghost button paints its own foreground, so the tone goes on per button.
        let tone = skin.muted.opacity(0.75);
        let mut strip = div()
            .h_flex()
            .gap_1()
            .px_2()
            .h(px(30.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(skin.border)
            .bg(skin.surface)
            .text_size(px(11.))
            .text_color(tone);
        let hints: &[Hint] = if f32::from(window.viewport_size().width) < 600. {
            &[]
        } else {
            footer_hints(self.hint_context(window, cx))
        };
        for (ix, hint) in hints.iter().enumerate() {
            let key = hint.key_text();
            let label = hint.label;
            strip = strip.child(match hint.command {
                Some(command) => Button::new(("hint", ix))
                    .accessibility_label(format!("{label} ({key})"))
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .text_color(tone)
                    .child(keycap(skin.border, key))
                    .child(div().text_size(px(11.)).line_height(px(16.)).child(label))
                    .on_click(cx.listener(move |a, _, w, c| a.command(command, w, c)))
                    .into_any_element(),
                None => div()
                    .h_flex()
                    .gap_1()
                    .px_1()
                    .child(keycap(skin.border, key))
                    .child(div().text_size(px(11.)).line_height(px(16.)).child(label))
                    .into_any_element(),
            });
        }
        strip
            .child(
                Button::new("hint-keys")
                    .accessibility_label("Keyboard shortcuts (?)")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .text_color(tone)
                    .tooltip(tip("Keyboard shortcuts", Command::Keys))
                    .child(keycap(skin.border, "?".into()))
                    .child(div().text_size(px(11.)).line_height(px(16.)).child("keys"))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Keys, w, c))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .child(if self.unsaved() {
                        "Saving…".into()
                    } else {
                        self.status.clone()
                    }),
            )
            .child(
                Button::new("outbox")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .label({
                        let pending = crate::home_state::pending_outbox_count(&self.outbox);
                        if pending > 0 {
                            format!("Outbox ({pending})")
                        } else {
                            "Outbox".into()
                        }
                    })
                    .when(
                        crate::home_state::pending_outbox_count(&self.outbox) > 0,
                        |b| b.text_color(skin.warning),
                    )
                    .tooltip("Local submission history")
                    .on_click(cx.listener(|a, _, w, c| {
                        a.return_focus = w.focused(c);
                        a.set_panel(Panel::Outbox);
                        a.panel_focus.focus(w, c);
                        a.refresh_outbox(c);
                        c.notify();
                    })),
            )
            .child(
                Button::new("theme")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(if self.dark {
                        IconName::Sun
                    } else {
                        IconName::Moon
                    })
                    .tooltip("Toggle appearance")
                    .accessibility_label("Toggle light or dark appearance")
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Theme, w, c))),
            )
            .child(
                Button::new("themes")
                    .cursor_pointer()
                    .ghost()
                    .small()
                    .icon(IconName::Palette)
                    .tooltip("Choose theme")
                    .accessibility_label("Choose theme")
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Themes, w, c))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn fullscreen_macos_titlebar_drops_the_dependency_left_inset() {
        assert_eq!(titlebar_left_inset(true, true), Some(0.));
    }

    #[::core::prelude::v1::test]
    fn titlebar_keeps_the_dependency_inset_outside_macos_fullscreen() {
        assert_eq!(titlebar_left_inset(true, false), None);
        assert_eq!(titlebar_left_inset(false, true), None);
    }

    const READING: HintContext = HintContext {
        source_open: true,
        tree_focused: false,
        find_focused: false,
        selection: false,
    };

    fn labels(ctx: HintContext) -> Vec<&'static str> {
        footer_hints(ctx).iter().map(|h| h.label).collect()
    }

    #[::core::prelude::v1::test]
    fn an_empty_workbench_offers_a_source() {
        assert_eq!(
            labels(HintContext {
                source_open: false,
                tree_focused: true,
                selection: true,
                ..READING
            }),
            ["open source", "recent reviews"]
        );
    }

    #[::core::prelude::v1::test]
    fn the_focused_pane_decides_the_hints() {
        assert_eq!(
            labels(HintContext {
                tree_focused: true,
                find_focused: true,
                selection: true,
                ..READING
            }),
            ["open", "reviewed", "fold"]
        );
        assert_eq!(
            labels(HintContext {
                find_focused: true,
                selection: true,
                ..READING
            }),
            ["next", "previous", "close"]
        );
        assert_eq!(
            labels(HintContext {
                selection: true,
                ..READING
            }),
            ["comment", "copy", "clear"]
        );
        assert_eq!(labels(READING), ["next hunk", "files", "comment"]);
    }

    #[::core::prelude::v1::test]
    fn no_context_crowds_the_status_text() {
        for source_open in [false, true] {
            for tree_focused in [false, true] {
                for find_focused in [false, true] {
                    for selection in [false, true] {
                        let ctx = HintContext {
                            source_open,
                            tree_focused,
                            find_focused,
                            selection,
                        };
                        assert!(footer_hints(ctx).len() <= 3, "{ctx:?}");
                    }
                }
            }
        }
    }

    #[::core::prelude::v1::test]
    fn command_hints_take_their_key_text_from_the_bindings() {
        for hint in footer_hints(READING) {
            let Some(command) = hint.command else {
                continue;
            };
            if hint.keys.len() == 1 {
                assert_eq!(Some(hint.key_text()), crate::commands::shortcut(command));
            }
        }
        let files = &footer_hints(READING)[1];
        assert_eq!(
            files.key_text(),
            format!(
                "{} {}",
                crate::commands::shortcut(Command::PreviousFile).expect("bound"),
                crate::commands::shortcut(Command::NextFile).expect("bound")
            )
        );
    }

    #[::core::prelude::v1::test]
    fn hints_without_a_command_are_not_clickable() {
        assert!(
            footer_hints(HintContext {
                tree_focused: true,
                ..READING
            })
            .iter()
            .all(|h| h.command.is_none())
        );
    }
}
