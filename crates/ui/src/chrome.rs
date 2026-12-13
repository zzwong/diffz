mod files;
#[cfg(test)]
pub(crate) mod node_count;
use crate::commands::tip;
use crate::icons::AppIcon;
use crate::{
    app::{Panel, Workbench, scope},
    commands::Command,
    design::{
        BAR_HEIGHT, ButtonStyle, ICON_SIZE, ReviewTitle, Role as Ty, SPACE_4, SPACE_8, SPACE_12,
        TypeStyle, arrow, button, chip, icon_button, key_hint, review_title,
        with_title_bar_tooltip,
    },
    theme::{Ground, Ink, Skin, Tone},
};
use diffz_core::domain::{LocalCapture, RemoteTarget, Snapshot};
use gpui_kit::component::{Icon, IconName, StyledExt, TitleBar};
use gpui_kit::{prelude::*, *};

// Saved comparisons predate LocalRepository. LocalGit also recorded both full
// object IDs in the origin, after a quoted root that can itself contain colons.
fn legacy_git_range(origin: &str, from: &str, to: &str) -> bool {
    let Some((root, ids)) = origin
        .strip_prefix("git:\"")
        .and_then(|s| s.rsplit_once("\":"))
    else {
        return false;
    };
    let Some((base, head)) = ids.split_once(':') else {
        return false;
    };
    !root.is_empty()
        && matches!(base.len(), 40 | 64)
        && head.len() == base.len()
        && base
            .bytes()
            .chain(head.bytes())
            .all(|b| b.is_ascii_hexdigit())
        && from == &base[..12]
        && to == &head[..12]
}

fn snapshot_title(snapshot: &Snapshot) -> ReviewTitle<'_> {
    let text = snapshot.title.as_str();
    // Only a local comparison appends a pair of object IDs. The path and ref
    // names before that suffix can contain the same separators.
    if let Some((left, to)) = text.rsplit_once(" → ")
        && let Some((_, from)) = left.rsplit_once(" · ")
        && !from.is_empty()
        && !to.is_empty()
        && match &snapshot.local {
            Some(repo) => repo.capture == LocalCapture::Compare,
            None => snapshot.remote.is_none() && legacy_git_range(&snapshot.origin, from, to),
        }
    {
        return ReviewTitle::Range {
            prefix: &left[..left.len() - from.len()],
            from,
            to,
        };
    }
    ReviewTitle::Text(text)
}

// A control can keep a press while the pointer moves to the byline. Moving
// the pointer also hides keyboard rings, so input modality alone is not enough.
#[derive(Default)]
pub(crate) struct BylinePress {
    enter: bool,
    space: bool,
    pointer: bool,
}

fn review_heading(
    title: ReviewTitle<'_>,
    author: Option<SharedString>,
    skin: Skin,
    toolbar_height: Pixels,
    tip_context: u64,
    allow_tip: bool,
) -> impl IntoElement {
    let fill = skin.ground(Ground::Surface);
    // Only the space left after badges, counts and actions is shared. A short
    // byline takes its natural width; a long one leaves most of it to the title.
    div()
        .id(("review-heading", tip_context))
        .h_flex()
        .flex_1()
        .min_w_0()
        .gap(SPACE_8)
        .child(
            review_title("review-title", title, skin.ink(Ink::Text, fill))
                .test_support()
                .flex_1(),
        )
        .when_some(author, |row, author| {
            let label = SharedString::from(format!("by {author}"));
            row.child(
                div()
                    .id("review-author")
                    .role(Role::Label)
                    .aria_label(label.clone())
                    .min_w_0()
                    .max_w(relative(0.4))
                    .truncate()
                    .ty(Ty::Caption)
                    .text_color(skin.ink(Ink::Muted, fill))
                    .child(label)
                    .when(allow_tip, |el| {
                        with_title_bar_tooltip(el, author, skin, toolbar_height)
                    })
                    .test_support(),
            )
        })
}

fn titlebar_left_inset(is_macos: bool, is_fullscreen: bool) -> Option<f32> {
    (is_macos && is_fullscreen).then_some(0.)
}

/// A bar button that turns a setting on and off; when on it wears the chosen look.
fn bar_toggle(
    id: &'static str,
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
    on: bool,
    skin: Skin,
    ground: Ground,
) -> crate::design::Button {
    icon_button(id, icon, label, skin)
        .style(ButtonStyle::Quiet)
        .selected(on)
        .on(ground)
}

fn bar_button(
    id: &'static str,
    label: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> crate::design::Button {
    button(id, label, skin).style(ButtonStyle::Quiet).on(ground)
}

/// Where the review came from, which is what the chip beside the title names.
fn source_label(remote: Option<&RemoteTarget>) -> String {
    remote.map_or_else(|| "Local".to_owned(), |r| r.provider.to_string())
}

/// The state of a hosted review, when it is not simply open. The label and its tone.
fn state_chip(remote: Option<&RemoteTarget>) -> Option<(&'static str, Option<Tone>)> {
    let r = remote?;
    if r.compare.is_some() {
        Some(("Compare", None))
    } else if r.merged {
        Some(("Merged", None))
    } else if r.draft {
        Some(("Draft", Some(Tone::Accent)))
    } else if !r.open {
        Some(("Closed", None))
    } else {
        None
    }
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
    pub(crate) fn track_byline_press(
        &mut self,
        key: Option<&str>,
        down: bool,
        cx: &mut Context<Self>,
    ) {
        let held = match key {
            Some("enter") => &mut self.byline_press.enter,
            Some("space") => &mut self.byline_press.space,
            Some(_) => return,
            None => &mut self.byline_press.pointer,
        };
        if std::mem::replace(held, down) != down
            && !self.showing_home
            && self
                .active
                .as_ref()
                .is_some_and(|a| a.snapshot.overview.author.is_some())
        {
            cx.notify();
        }
    }

    fn allow_byline_tip(&self, window: &Window, cx: &App) -> bool {
        window.is_window_active()
            && self.panel == Panel::None
            && !self.context_menu
            && !self.byline_press.enter
            && !self.byline_press.space
            && !self.byline_press.pointer
            && (self.diff_focus.is_focused(window)
                || self.root_focus.is_focused(window)
                || window.focused(cx).is_none())
    }

    pub(crate) fn topbar(
        &self,
        window: &Window,
        toolbar_height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let bar = Ground::Surface;
        let title = self
            .active
            .as_ref()
            .map_or(ReviewTitle::Text("diffz"), |a| snapshot_title(&a.snapshot));
        let remote = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref());
        let source = source_label(remote);
        let state = state_chip(remote);
        let author = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.overview.author.clone())
            .map(SharedString::from);
        let decision = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.overview.decision);
        let scope = self.scope.display.as_ref();
        let totals = self.active.as_ref().map(|a| {
            let snapshot = scope.map_or(&a.snapshot, |d| &d.snapshot);
            (
                snapshot
                    .patch
                    .files
                    .iter()
                    .map(|f| f.additions())
                    .sum::<usize>(),
                snapshot
                    .patch
                    .files
                    .iter()
                    .map(|f| f.deletions())
                    .sum::<usize>(),
            )
        });
        // GPUI retains the hover timer and the positioned card by element ID.
        // A new layout or review must not reuse either one.
        let tip_context = gpui_kit::hash(&(
            self.active.as_ref().map(|a| &a.snapshot.id),
            &author,
            window.viewport_size(),
            toolbar_height,
            self.inspector_visible,
            self.dark,
        ));
        let mut titlebar = TitleBar::new();
        if let Some(inset) = titlebar_left_inset(cfg!(target_os = "macos"), window.is_fullscreen())
        {
            titlebar = titlebar.pl(px(inset));
        }
        titlebar
            .on_close_window(cx.listener(|a, _, window, cx| {
                if a.can_close(Some(window), cx) {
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
                    .child(if let Some(d) = scope {
                        let ink = |ink| skin.ink(ink, skin.ground(bar));
                        let place = self
                            .active
                            .as_ref()
                            .map_or_else(String::new, |a| scope::source(&a.snapshot));
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .h_flex()
                            .gap(SPACE_8)
                            .pr(SPACE_8)
                            .child(
                                button("scope-everything", "Everything", skin)
                                    .style(ButtonStyle::Neutral)
                                    .on(bar)
                                    .icon(AppIcon::ArrowLeft)
                                    .tooltip("Return to the full review · Esc")
                                    .on_click(cx.listener(|a, _, w, c| a.everything(w, c))),
                            )
                            .child(
                                review_title(
                                    "review-title",
                                    ReviewTitle::Text(&place),
                                    ink(Ink::Text),
                                )
                                .flex_1(),
                            )
                            .child(
                                bar_button("review-scope", format!("{}…", d.label()), skin, bar)
                                    .when(self.panel == Panel::None, |b| {
                                        b.tooltip(tip("Review scope", Command::Scope))
                                    })
                                    .focus_handle(&self.scope_focus)
                                    .on_click(cx.listener(|a, _, w, c| a.scope_from_title(w, c))),
                            )
                            .child(chip("read-only", "Read-only", None, skin, bar))
                            .child(
                                div()
                                    .h_flex()
                                    .flex_shrink_0()
                                    .gap(SPACE_4)
                                    .ty(Ty::CaptionStrong)
                                    .mono()
                                    .text_color(ink(Ink::Text))
                                    .child(scope::short(&d.from).to_owned())
                                    .child(arrow(ink(Ink::Muted)))
                                    .child(scope::short(&d.to).to_owned()),
                            )
                            .when_some(totals, |el, (adds, dels)| {
                                el.child(line_counts(adds, dels, skin, bar))
                            })
                    } else if self.showing_home {
                        let last_title = self.active.as_ref().map(|a| a.snapshot.title.clone());
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .h_flex()
                            .gap(SPACE_8)
                            .pr(SPACE_8)
                            .child(
                                bar_toggle(
                                    "home-rail-toggle",
                                    IconName::PanelLeft,
                                    "Toggle Home sidebar",
                                    self.home.rail_visible,
                                    skin,
                                    bar,
                                )
                                .tooltip(tip("Toggle sidebar", Command::Files))
                                .on_click(
                                    cx.listener(|a, _, w, c| a.command(Command::Files, w, c)),
                                ),
                            )
                            .child(chip("home-chip", "Home", Some(Tone::Accent), skin, bar))
                            .when_some(last_title, |d, last| {
                                d.child(
                                    bar_button("home-return-reader", last, skin, bar)
                                        .icon(AppIcon::ArrowLeft)
                                        .max_width(px(260.))
                                        .a11y_label("Return to active review")
                                        .tooltip("Return to active review")
                                        .on_click(cx.listener(|a, _, _, c| a.return_to_reader(c))),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                bar_button("open", "Open", skin, bar)
                                    .tooltip(tip("Open source", Command::Open))
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Open, w, c)),
                                    ),
                            )
                            .child(
                                bar_button(
                                    "home-refresh",
                                    if self.home.refreshing {
                                        "Refreshing…"
                                    } else {
                                        "Refresh"
                                    },
                                    skin,
                                    bar,
                                )
                                .icon(IconName::RotateCw)
                                .tooltip(tip("Refresh Home", Command::Refresh))
                                .on_click(
                                    cx.listener(|a, _, w, c| a.command(Command::Refresh, w, c)),
                                ),
                            )
                    } else {
                        let has_scope = self.active.as_ref().is_some_and(|a| {
                            scope::github_pr(&a.snapshot) || scope::local_compare(&a.snapshot)
                        });
                        // Budget for the full actions, source and totals, plus 120 px
                        // each for window controls and the heading. Include badge gaps.
                        let mut needed = 450. + 120. + 120. + totals.map_or(0., extra_digits);
                        if state.is_some() {
                            needed += 70.;
                        }
                        if decision.is_some() {
                            needed += 140.;
                        }
                        let compact = has_scope && f32::from(window.viewport_size().width) < needed;
                        let home = if compact {
                            icon_button("reader-home", AppIcon::ArrowLeft, "Home", skin)
                                .style(ButtonStyle::Quiet)
                                .on(bar)
                        } else {
                            bar_button("reader-home", "Home", skin, bar).icon(AppIcon::ArrowLeft)
                        };
                        let open = if compact {
                            icon_button("open", IconName::FolderOpen, "Open", skin)
                                .style(ButtonStyle::Quiet)
                                .on(bar)
                        } else {
                            bar_button("open", "Open", skin, bar)
                        };
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .h_flex()
                            .gap(SPACE_8)
                            .pr(SPACE_8)
                            .child(
                                home.tooltip("Back to Home")
                                    .tooltip_below_next_bar()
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
                                        bar_toggle(
                                            "files",
                                            IconName::PanelLeft,
                                            "Toggle file tree",
                                            self.files_visible,
                                            skin,
                                            bar,
                                        )
                                        .tooltip(tip("Toggle file tree", Command::Files))
                                        .tooltip_below_next_bar()
                                        .on_click(
                                            cx.listener(|a, _, w, c| {
                                                a.command(Command::Files, w, c)
                                            }),
                                        ),
                                    ),
                            )
                            .when(has_scope, |d| {
                                let label = if compact { "All…" } else { "Everything…" };
                                let name = "Review scope: Everything";
                                d.child(
                                    bar_button("review-scope", label, skin, bar)
                                        .a11y_label(name)
                                        // A pending hover can otherwise cover the picker title.
                                        .when(self.panel == Panel::None, |b| {
                                            b.tooltip(tip(name, Command::Scope))
                                                .tooltip_below_next_bar()
                                        })
                                        .focus_handle(&self.scope_focus)
                                        .on_click(
                                            cx.listener(|a, _, w, c| a.scope_from_title(w, c)),
                                        ),
                                )
                            })
                            .child(chip("source-chip", source, None, skin, bar).test_support())
                            .when_some(state, |d, (label, tone)| {
                                d.child(chip("state-chip", label, tone, skin, bar).test_support())
                            })
                            .child(review_heading(
                                title,
                                author,
                                skin,
                                toolbar_height,
                                tip_context,
                                self.allow_byline_tip(window, cx),
                            ))
                            .when_some(decision, |d, decision| {
                                use diffz_core::review_details::ReviewDecision;
                                let tone = match decision {
                                    ReviewDecision::Approved => Tone::Ok,
                                    ReviewDecision::ChangesRequested => Tone::Danger,
                                };
                                d.child(
                                    chip("decision-chip", decision.label(), Some(tone), skin, bar)
                                        .test_support(),
                                )
                            })
                            .when_some(totals, |d, (adds, dels)| {
                                d.child(
                                    line_counts(adds, dels, skin, bar)
                                        .id("review-counts")
                                        .test_support(),
                                )
                            })
                            .child(
                                open.tooltip(tip("Open source", Command::Open))
                                    .tooltip_below_next_bar()
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Open, w, c)),
                                    ),
                            )
                            .child(
                                button("preview", "Review", skin)
                                    .style(ButtonStyle::Primary)
                                    .on(bar)
                                    .tooltip(tip(
                                        "Review summary and local drafts",
                                        Command::Preview,
                                    ))
                                    .tooltip_below_next_bar()
                                    .on_click(
                                        cx.listener(|a, _, w, c| a.command(Command::Preview, w, c)),
                                    ),
                            )
                    }),
            )
            .into_any_element()
    }
    pub(crate) fn toolbar(&self, width: f32, cx: &mut Context<Self>) -> (AnyElement, Pixels) {
        let display = self.scope.display.as_ref();
        if display.is_some() && self.displayed_viewport().is_none() {
            return (div().into_any_element(), px(0.));
        }
        let skin = self.skin();
        let bar = Ground::Base;
        let ink = |ink: Ink| skin.ink(ink, skin.ground(bar));
        let (wrap, split, font, path, moved, counts) = self
            .displayed_viewport()
            .map(|v| {
                let v = v.borrow();
                let file = v.snapshot.file(&v.file);
                (
                    v.wrap,
                    self.preferred_split(),
                    v.font_size,
                    file.as_ref().map_or(String::new(), |f| f.display_path()),
                    file.as_ref().and_then(|f| f.move_label()),
                    file.as_ref()
                        .and_then(|f| files::line_counts(f.content, f.additions(), f.deletions())),
                )
            })
            .unwrap_or((true, false, 14., String::new(), None, None));
        let prose = display.is_none()
            && self.viewport.is_some()
            && diffz_core::presentation::default_wrap(&path);
        let rich = self.settings.rich;
        let rich_inline = self.settings.rich_inline;
        let reviewed = self
            .active
            .as_ref()
            .zip(self.viewport.as_ref())
            .is_some_and(|(a, v)| a.view.preferences.reviewed(&v.borrow().file));
        let kinds = self
            .available_kinds()
            .iter()
            .map(|kind| kind.label().to_lowercase())
            .collect::<Vec<_>>();
        let context_tip = format!("Toggle context panel: {}", kinds.join(", "));
        // Reserve a readable filename beside the non-shrinking controls. Prose adds up to
        // two buttons, and wide counts can otherwise consume the remaining path slot.
        let extra = if prose {
            if rich { 60. } else { 30. }
        } else {
            0.
        };
        let controls_width = 360. + extra + counts.map_or(0., extra_digits);
        let full = self.active.as_ref().filter(|_| display.is_none());
        let progress_extra = full.map_or(0., |a| extra_digits(a.progress));
        let stacked = width < controls_width + 220. + progress_extra;
        let height = if stacked { BAR_HEIGHT * 2. } else { BAR_HEIGHT };
        let (directory, filename) = path.split_at(path.rfind('/').map_or(0, |i| i + 1));
        let details = div()
            .h_flex()
            .gap(SPACE_4)
            .min_w_0()
            .flex_1()
            .when(stacked, |d| d.w_full())
            .when_some(display, |d, display| {
                d.child(
                    bar_toggle(
                        "scope-files",
                        IconName::PanelLeft,
                        "Toggle files",
                        display.files,
                        skin,
                        bar,
                    )
                    .tooltip(tip("Toggle files", Command::Files))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Files, w, c))),
                )
            })
            .child(match moved.as_ref().filter(|_| !stacked) {
                Some(m) => {
                    let dim = ink(Ink::Faint);
                    div()
                        .id("toolbar-path")
                        .debug_selector(|| "toolbar-path".into())
                        .aria_label(m.plain())
                        .h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .ty(Ty::Body)
                        .mono()
                        .text_color(ink(Ink::Text))
                        .child(div().flex_shrink_0().child(m.prefix.clone()))
                        .child(
                            div()
                                .flex_shrink_0()
                                .h_flex()
                                .gap(SPACE_4)
                                .mr(SPACE_4)
                                .text_color(dim)
                                .child(format!("{}{}", if m.folded() { "{" } else { "" }, m.old))
                                .child(arrow(dim)),
                        )
                        .child(div().child(m.new.clone()))
                        .when(m.folded(), |d| d.child(div().text_color(dim).child("}")))
                        .child(div().flex_shrink_0().child(m.suffix.clone()))
                        .into_any_element()
                }
                None => div()
                    .id("toolbar-path")
                    .debug_selector(|| "toolbar-path".into())
                    .role(Role::Label)
                    .aria_label(moved.map_or_else(|| path.clone(), |m| m.plain()))
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .ty(Ty::Body)
                    .mono()
                    .text_color(ink(Ink::Text))
                    // As in the tree, shed the directory before shortening the filename.
                    .when(!directory.is_empty(), |d| {
                        d.child(div().min_w_0().truncate().child(directory.to_owned()))
                    })
                    .child(
                        div()
                            .debug_selector(|| "toolbar-name".into())
                            .flex_shrink_0()
                            .max_w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis_middle()
                            .child(filename.to_owned()),
                    )
                    .into_any_element(),
            })
            .when_some(full, |d, active| {
                let (done, total) = active.progress;
                let label = format!("{done}/{total} reviewed");
                d.child(
                    div()
                        .id("review-progress")
                        .debug_selector(|| "review-progress".into())
                        .role(Role::Label)
                        .aria_label(label.clone())
                        .flex_shrink_0()
                        .ty(Ty::Caption)
                        .text_color(ink(Ink::Muted))
                        .child(label),
                )
            })
            .when(display.is_none(), |d| {
                d.child(
                    bar_button(
                        // GPUI keeps a pending or visible tooltip for the lifetime of its element ID.
                        if reviewed {
                            "unmark-reviewed"
                        } else {
                            "mark-reviewed"
                        },
                        if reviewed {
                            "Reviewed"
                        } else {
                            "Mark Reviewed"
                        },
                        skin,
                        bar,
                    )
                    .focus_handle(&self.reviewed_focus)
                    .selected(reviewed)
                    .when(reviewed, |b| b.icon(IconName::Check))
                    .a11y_label(if reviewed {
                        "Mark file unreviewed"
                    } else {
                        "Mark file reviewed"
                    })
                    .tooltip(if reviewed {
                        "Mark this file unreviewed · Space in the file tree"
                    } else {
                        "Mark reviewed and go to the next unreviewed file · Space in the file tree"
                    })
                    .on_click(cx.listener(|a, _, _, c| a.toggle_reviewed(c))),
                )
            });
        let controls = div()
            .h_flex()
            .gap(SPACE_4)
            .flex_shrink_0()
            .when(stacked, |d| d.w_full().h(BAR_HEIGHT).justify_end())
            .when_some(
                counts.filter(|_| width >= controls_width),
                |b, (adds, dels)| b.child(line_counts(adds, dels, skin, bar)),
            )
            .child(
                bar_toggle(
                    "wrap",
                    Icon::new(AppIcon::WrapText),
                    if wrap {
                        "Soft wrap: on"
                    } else {
                        "Soft wrap: off"
                    },
                    wrap,
                    skin,
                    bar,
                )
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
                bar_toggle(
                    "split",
                    Icon::new(if split {
                        AppIcon::Columns2
                    } else {
                        AppIcon::Rows2
                    }),
                    if split {
                        "Switch to unified layout"
                    } else {
                        "Switch to split layout"
                    },
                    split,
                    skin,
                    bar,
                )
                .tooltip(tip(
                    if split && self.displayed_viewport().is_some_and(|v| !v.borrow().split) {
                        "Split view resumes when the diff is wider."
                    } else if split {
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
                    bar_toggle(
                        "rich",
                        IconName::BookOpen,
                        if rich {
                            "Show source diff"
                        } else {
                            "Show rendered prose diff"
                        },
                        rich,
                        skin,
                        bar,
                    )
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
                        bar_toggle(
                            "rich-inline",
                            IconName::ALargeSmall,
                            if rich_inline {
                                "Turn off word marks in rich diff"
                            } else {
                                "Turn on word marks in rich diff"
                            },
                            rich_inline,
                            skin,
                            bar,
                        )
                        .tooltip(tip(
                            if rich_inline {
                                "Word marks: on (prototype)"
                            } else {
                                "Word marks: off (prototype)"
                            },
                            Command::RichInline,
                        ))
                        .on_click(cx.listener(|a, _, w, c| a.command(Command::RichInline, w, c))),
                    )
                })
            })
            .when(width >= 360., |d| {
                d.child(div().w(px(1.)).h(ICON_SIZE).mx(SPACE_8).bg(skin.border))
            })
            .child(
                bar_button("smaller", "−", skin, bar)
                    .a11y_label("Smaller code text")
                    .tooltip(tip("Smaller code text", Command::ZoomOut))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::ZoomOut, w, c))),
            )
            .child(
                div()
                    .ty(Ty::Caption)
                    .text_color(ink(Ink::Muted))
                    .child(format!("{font:.0}")),
            )
            .child(
                bar_button("larger", "+", skin, bar)
                    .a11y_label("Larger code text")
                    .tooltip(tip("Larger code text", Command::ZoomIn))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::ZoomIn, w, c))),
            )
            .child(
                icon_button("find", IconName::Search, "Find in diff", skin)
                    .style(ButtonStyle::Quiet)
                    .on(bar)
                    .tooltip(tip("Find in diff", Command::Find))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Find, w, c))),
            )
            .when(display.is_none(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "toolbar-overview".into())
                        .flex_shrink_0()
                        .child(
                            bar_button("notes", "Overview", skin, bar)
                                .tooltip(tip(&context_tip, Command::Inspector))
                                .on_click(
                                    cx.listener(|a, _, w, c| a.command(Command::Inspector, w, c)),
                                ),
                        ),
                )
            });
        let bar = div()
            .debug_selector(|| "toolbar".into())
            .flex()
            .items_center()
            .h(height)
            .flex_shrink_0()
            .px(SPACE_12)
            .when(stacked, |d| d.flex_col())
            .when(!stacked, |d| d.gap(SPACE_4))
            .border_b_1()
            .border_color(skin.border)
            .child(details)
            .child(controls);
        (bar.into_any_element(), height)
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
        if let Some(d) = &self.scope.display {
            let skin = self.skin();
            let bar = Ground::Surface;
            let total = diffz_core::plural::count(d.snapshot.patch.files.len(), "file", "files");
            return div()
                .h_flex()
                .px(SPACE_12)
                .gap(SPACE_12)
                .h(BAR_HEIGHT)
                .flex_shrink_0()
                .bg(skin.surface)
                .border_t_1()
                .border_color(skin.border)
                .child(crate::design::note(
                    "scope-count",
                    format!("{total} in this comparison"),
                    skin,
                    bar,
                ))
                .child(div().flex_1())
                .child(crate::design::note(
                    "scope-note",
                    d.status.clone(),
                    skin,
                    bar,
                ))
                .child(
                    bar_button("scope-refresh", "Refresh Full Review", skin, bar)
                        .tooltip(tip("Leave this comparison and refresh", Command::Refresh))
                        .on_click(cx.listener(|a, _, w, c| a.command(Command::Refresh, w, c))),
                )
                .into_any_element();
        }
        let skin = self.skin();
        let bar = Ground::Surface;
        let mut strip = div()
            .h_flex()
            .gap(SPACE_4)
            .px(SPACE_8)
            .h(BAR_HEIGHT)
            .flex_shrink_0()
            .border_t_1()
            .border_color(skin.border)
            .bg(skin.surface)
            .ty(Ty::Caption)
            .text_color(skin.ink(Ink::Muted, skin.surface));
        if self.panel == Panel::None && self.can_retry_saves() {
            strip = strip
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .child(self.footer_status().to_owned()),
                )
                .child(
                    button("retry-saves", "Retry Saving", skin)
                        .on(bar)
                        .on_click(cx.listener(|a, _, w, c| a.retry_saves(w, c))),
                );
            if self.failed_close {
                strip = strip.child(
                    button("discard-on-exit", "Close Without Saving", skin)
                        .on(bar)
                        .style(ButtonStyle::Danger)
                        .on_click(cx.listener(|a, _, w, c| a.close_without_saving(w, c))),
                );
            }
            return strip.into_any_element();
        }
        let hints: &[Hint] = if f32::from(window.viewport_size().width) < 600. {
            &[]
        } else {
            footer_hints(self.hint_context(window, cx))
        };
        for (ix, hint) in hints.iter().enumerate() {
            let hint_view = key_hint(("hint", ix), hint.key_text(), hint.label, skin).on(bar);
            strip = strip.child(match hint.command {
                Some(command) => hint_view
                    .on_click(cx.listener(move |a, _, w, c| a.command(command, w, c)))
                    .into_any_element(),
                None => hint_view.into_any_element(),
            });
        }
        let pending = crate::home_state::pending_outbox_count(&self.outbox);
        strip
            .child(
                key_hint("hint-keys", "?", "keys", skin)
                    .on(bar)
                    .tooltip(tip("Keyboard shortcuts", Command::Keys))
                    .on_click(cx.listener(|a, _, w, c| a.command(Command::Keys, w, c))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis()
                    .child(self.footer_status().to_owned()),
            )
            .child(
                bar_button(
                    "outbox",
                    if pending > 0 {
                        format!("Outbox ({pending})")
                    } else {
                        "Outbox".into()
                    },
                    skin,
                    bar,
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
                icon_button(
                    "theme",
                    if self.dark {
                        IconName::Sun
                    } else {
                        IconName::Moon
                    },
                    "Toggle light or dark appearance",
                    skin,
                )
                .style(ButtonStyle::Quiet)
                .on(bar)
                .tooltip("Toggle appearance")
                .on_click(cx.listener(|a, _, w, c| a.command(Command::Theme, w, c))),
            )
            .child(
                icon_button("themes", IconName::Palette, "Appearance…", skin)
                    .style(ButtonStyle::Quiet)
                    .on(bar)
                    .tooltip("Appearance…")
                    .focus_handle(&self.appearance_button)
                    .on_click(cx.listener(|a, _, w, c| {
                        a.appearance_button.focus(w, c);
                        a.command(Command::Themes, w, c);
                    })),
            )
            .into_any_element()
    }
}

fn extra_digits((a, b): (usize, usize)) -> f32 {
    (a.checked_ilog10().unwrap_or(0) + b.checked_ilog10().unwrap_or(0)) as f32 * 7.
}

fn line_counts(adds: usize, dels: usize, skin: Skin, ground: Ground) -> Div {
    let fill = skin.ground(ground);
    div()
        .h_flex()
        .flex_shrink_0()
        .gap(SPACE_4)
        .ty(Ty::Caption)
        .child(
            div()
                .text_color(skin.tone_ink(Tone::Ok, fill))
                .child(format!("+{adds}")),
        )
        .child(
            div()
                .text_color(skin.tone_ink(Tone::Danger, fill))
                .child(format!("−{dels}")),
        )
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

    fn remote(provider: diffz_core::domain::ProviderId) -> RemoteTarget {
        RemoteTarget {
            provider,
            repository: diffz_core::domain::RepositoryKey {
                host: "example.com".into(),
                id: 0,
                owner: "acme".into(),
                name: "widget".into(),
            },
            account: "account_1".into(),
            pr: 7,
            target_tip: "a".repeat(40),
            comparison_base: "c".repeat(40),
            head: "b".repeat(40),
            open: true,
            draft: false,
            merged: false,
            pending_review: false,
            compare: None,
            entire: None,
        }
    }

    #[::core::prelude::v1::test]
    fn the_chip_names_where_the_review_came_from() {
        use diffz_core::domain::ProviderId;
        assert_eq!(source_label(None), "Local");
        for (id, name) in [
            (ProviderId::GITHUB, "GitHub"),
            (ProviderId::GITLAB, "GitLab"),
            (ProviderId::ENTIRE, "Entire"),
        ] {
            assert_eq!(source_label(Some(&remote(id))), name);
        }
    }

    #[::core::prelude::v1::test]
    fn no_chip_repeats_the_review_button() {
        use diffz_core::domain::ProviderId;
        let open = remote(ProviderId::GITHUB);
        assert_eq!(state_chip(Some(&open)), None);
        assert_eq!(state_chip(None), None);
        let mut draft = open.clone();
        draft.draft = true;
        let mut merged = open.clone();
        merged.merged = true;
        let mut closed = open.clone();
        closed.open = false;
        for (target, label) in [(draft, "Draft"), (merged, "Merged"), (closed, "Closed")] {
            assert_eq!(state_chip(Some(&target)).map(|c| c.0), Some(label));
        }
        for provider in [ProviderId::GITHUB, ProviderId::GITLAB, ProviderId::ENTIRE] {
            let state = state_chip(Some(&remote(provider)));
            assert!(state.is_none_or(|c| c.0 != "Review"));
        }
    }
}
