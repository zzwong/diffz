use crate::{
    app::{Panel, Workbench},
    design::{
        ButtonStyle, CONTROL_HEIGHT, FileIcon, ICON_SIZE_SMALL, ROW_HEIGHT, Role as Ty, SPACE_2,
        SPACE_4, SPACE_8, SPACE_12, TypeStyle, button, chip, field, icon_chip, row_colors, toggle,
        with_pointer_tooltip,
    },
    icons::AppIcon,
    theme::{Ground, Ink, Skin, Tone},
};
use diffz_core::{
    annotation::Severity,
    domain::FileIconColor,
    patch::{ChangeKind, ContentKind},
    review_details::is_checkpoint_annotation,
};
use gpui_kit::component::{Icon, IconName, StyledExt};
use gpui_kit::{prelude::*, *};
use std::rc::Rc;

/// The letter a changed file carries in the tree, the word its tooltip says, and the tone of
/// its colour.
fn status(kind: ChangeKind) -> (&'static str, &'static str, Tone) {
    match kind {
        ChangeKind::Added => ("A", "Added", Tone::Ok),
        ChangeKind::Deleted => ("D", "Deleted", Tone::Danger),
        ChangeKind::Modified => ("M", "Modified", Tone::Warn),
        ChangeKind::Renamed => ("R", "Renamed", Tone::Accent),
        ChangeKind::Copied => ("C", "Copied", Tone::Accent),
    }
}

/// Line counts a file shows beside its name, here and in the reader's header. A file that
/// changed no lines, whatever it is, shows none: a mode change, an empty file, a binary or a
/// submodule would only say "+0 −0".
pub(super) fn line_counts(
    content: ContentKind,
    additions: usize,
    deletions: usize,
) -> Option<(usize, usize)> {
    (content == ContentKind::Text && additions + deletions > 0).then_some((additions, deletions))
}

fn moved_jump_label(lines: usize) -> String {
    format!(
        "{}. Jump to other end",
        diffz_core::plural::count(lines, "moved line", "moved lines")
    )
}

fn severity_tone(severity: Severity) -> Option<Tone> {
    match severity {
        Severity::Error => Some(Tone::Danger),
        Severity::Warning => Some(Tone::Warn),
        Severity::Info => Some(Tone::Accent),
        Severity::Note => None,
    }
}

/// What a commit's header row shows in place of a file.
pub(super) struct CommitHead {
    pub short_sha: String,
    pub chips: Vec<String>,
    pub open: Option<FocusHandle>,
}

/// Everything one row of the file tree shows, so the row is built from data alone.
pub(super) struct FileRow {
    pub scope: SharedString,
    pub index: usize,
    pub depth: usize,
    pub label: String,
    pub prefix: String,
    pub old_name: Option<String>,
    pub full_path: String,
    pub tooltip: String,
    pub icon: Option<AppIcon>,
    pub icon_color: FileIconColor,
    pub expanded: bool,
    /// The file the main view shows.
    pub current: bool,
    /// Where the keyboard acts, set only while the tree has focus.
    pub cursor: bool,
    pub reviewed: bool,
    pub changed_since_review: bool,
    pub commit: Option<CommitHead>,
    pub release: Option<String>,
    pub comments: usize,
    pub findings: Option<(usize, Severity)>,
    pub counts: Option<(usize, usize)>,
    pub kind: Option<ChangeKind>,
    pub agent: bool,
    pub session: bool,
    pub moved_lines: usize,
    pub folded: bool,
    pub format_only: bool,
    pub noise_open: bool,
}

/// One row of the file tree. A row costs the same number of elements whatever it shows, bar
/// the badges it has: the list is virtual, but a large review still draws a screenful.
pub(super) fn file_row(
    row: &FileRow,
    width: f32,
    skin: Skin,
    on_activate: impl Fn(&mut Window, &mut App) + 'static,
    on_open_commit: impl Fn(&mut Window, &mut App) + 'static,
    on_jump_move: impl Fn(&mut Window, &mut App) + 'static,
    on_menu: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    // Deep folders and badges must leave room for the filename even in a 180 px tree.
    let indent = (row.depth as f32 * 12.).min((width - 168.).max(0.));
    let room = width - indent;
    let compact = room < 220.;
    // Prefer the path and actionable badges to secondary labels on crowded rows.
    let show_tags = !compact
        && (room >= 350.
            || row.current
            || row.cursor
            || (row.comments == 0 && row.findings.is_none() && room >= 280.));
    let badges = row.comments > 0
        || row.findings.is_some()
        || row.release.is_some()
        || row.agent
        || row.session
        || row.moved_lines > 0
        || row.folded
        || row.format_only
        || row.noise_open;
    let ground = Ground::Surface;
    let colors = row_colors(row.cursor, row.current, true, Ty::Body, skin, ground);
    // Inks are solved on the row's hover fill, the weaker of its two, so they read on both.
    let solved_on = colors.hover.unwrap_or(skin.ground(ground));
    let muted = colors.detail;
    let faint = if row.cursor {
        colors.detail
    } else {
        skin.ink(Ink::Faint, solved_on)
    };
    let tone_ink = |tone: Tone| {
        if row.cursor {
            colors.detail
        } else {
            skin.tone_ink(tone, solved_on)
        }
    };
    let name_ink = if row.cursor || (row.current && !row.reviewed) {
        colors.title
    } else {
        muted
    };
    let badge_tone = |tone: Option<Tone>| if row.cursor { None } else { tone };
    let index = row.index;
    let activate = Rc::new(on_activate);
    let jump_move = Rc::new(on_jump_move);
    let tooltip = row.tooltip.clone();
    let style = if row.icon.is_some() {
        FileIcon::new(row.icon_color, row.current, row.cursor)
    } else {
        FileIcon::Mask
    };
    let main = div()
        .id(("tree", index))
        .role(Role::TreeItem)
        .aria_label(if row.changed_since_review {
            format!("{} · Changed since reviewed", row.full_path)
        } else if row.reviewed {
            format!("{} · Reviewed", row.full_path)
        } else {
            row.full_path.clone()
        })
        .aria_selected(row.current)
        .flex_1()
        .min_w_0()
        .h_full()
        .px(SPACE_8)
        .h_flex()
        .items_center()
        .gap(if compact { SPACE_4 } else { SPACE_8 })
        .cursor_pointer()
        // Keep the whole row clickable, including the gap between adjacent fills.
        .relative()
        .group("file-row")
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top((ROW_HEIGHT - CONTROL_HEIGHT) * 0.5)
                .h(CONTROL_HEIGHT)
                .rounded(crate::design::RADIUS_MD)
                .when_some(colors.fill, |d, fill| d.bg(fill))
                .when_some(colors.hover, |d, hover| {
                    d.group_hover("file-row", move |s| s.bg(hover))
                }),
        )
        .on_click(move |_, window, cx| activate(window, cx))
        .child({
            let icon = match row.icon {
                Some(icon) => style.draw(icon, muted, skin).into_any_element(),
                None => Icon::new(if row.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .text_color(muted)
                .size(ICON_SIZE_SMALL)
                .into_any_element(),
            };
            let folder = row.icon.is_none() && row.commit.is_none() && !compact;
            if !folder && !row.reviewed {
                icon
            } else {
                div()
                    .h_flex()
                    .items_center()
                    .gap(SPACE_2)
                    .text_color(muted)
                    .child(icon)
                    .when(folder, |d| {
                        d.child(
                            Icon::new(if row.expanded {
                                IconName::FolderOpen
                            } else {
                                IconName::Folder
                            })
                            .size(ICON_SIZE_SMALL),
                        )
                    })
                    .when(row.reviewed, |d| {
                        d.child(
                            Icon::new(IconName::Check)
                                .size(ICON_SIZE_SMALL)
                                .text_color(tone_ink(Tone::Ok)),
                        )
                    })
                    .into_any_element()
            }
        })
        .when_some(row.commit.as_ref(), |d, commit| {
            d.child(
                div()
                    .flex_shrink_0()
                    .ty(Ty::Caption)
                    .mono()
                    .text_color(muted)
                    .child(commit.short_sha.clone()),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .flex_nowrap()
                .debug_selector(move || format!("tree-name-{index}"))
                .items_center()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .ty(if row.current { Ty::Heading } else { Ty::Body })
                .text_color(name_ink)
                .when(!row.prefix.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(faint)
                            .child(row.prefix.clone()),
                    )
                })
                // The name is never squeezed by its directories or by an old name, since those
                // shrink first. When it alone is wider than the row it is cut in the middle,
                // which keeps a file's extension. A commit's subject is prose and is cut at the
                // end.
                .child({
                    let label = div()
                        .min_w_0()
                        .flex_shrink_0()
                        .max_w_full()
                        .overflow_hidden()
                        .whitespace_nowrap();
                    if row.commit.is_some() {
                        label.text_ellipsis()
                    } else {
                        label.text_ellipsis_middle()
                    }
                    .child(row.label.clone())
                })
                .when_some(row.old_name.clone(), |d, name| {
                    // An icon, since the code font has no arrow glyph and a fallback face draws
                    // one too small and low.
                    d.child(
                        div()
                            .h_flex()
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(SPACE_2)
                            .ml(SPACE_4)
                            .text_color(faint)
                            .child(
                                Icon::from(AppIcon::ArrowLeft)
                                    .size(ICON_SIZE_SMALL)
                                    .flex_shrink_0(),
                            )
                            .child(div().min_w_0().truncate().child(name)),
                    )
                }),
        )
        .when_some(row.commit.as_ref(), |d, commit| {
            d.children(commit.chips.iter().enumerate().map(|(n, label)| {
                chip(
                    ("tree-chip", index * 8 + n),
                    label.clone(),
                    badge_tone(Some(Tone::Accent)),
                    skin,
                    ground,
                )
            }))
        })
        .when_some(row.release.clone().filter(|_| !compact), |d, badge| {
            d.child(
                chip(
                    ("tree-release", index),
                    badge,
                    badge_tone(None),
                    skin,
                    ground,
                )
                .max_w(px(96.))
                .overflow_hidden()
                .text_ellipsis()
                .mono(),
            )
        })
        .when(row.comments > 0, |d| {
            d.child(icon_chip(
                ("tree-comments", index),
                AppIcon::MessageSquare,
                row.comments.to_string(),
                diffz_core::plural::count(row.comments, "comment", "comments"),
                badge_tone(Some(Tone::Accent)),
                skin,
                ground,
            ))
        })
        .when_some(row.findings, |d, (count, severity)| {
            d.child(icon_chip(
                ("tree-findings", index),
                IconName::TriangleAlert,
                count.to_string(),
                diffz_core::plural::count(count, "finding", "findings"),
                badge_tone(severity_tone(severity)),
                skin,
                ground,
            ))
        })
        .when(show_tags && row.agent, |d| {
            d.child(
                chip(
                    ("tree-agent", index),
                    "agent",
                    badge_tone(Some(Tone::Accent)),
                    skin,
                    ground,
                )
                .test_support()
                .debug_selector(move || format!("tree-agent-{index}")),
            )
        })
        .when(!compact && row.session, |d| {
            d.child(
                chip(
                    ("tree-session", index),
                    "session",
                    badge_tone(Some(Tone::Accent)),
                    skin,
                    ground,
                )
                .test_support()
                .debug_selector(move || format!("tree-session-{index}")),
            )
        })
        .when(!compact && row.moved_lines > 0, |d| {
            let jump_move = jump_move.clone();
            let moved = chip(
                ("tree-moved", index),
                format!("{} moved", row.moved_lines),
                badge_tone(None),
                skin,
                ground,
            )
            .role(Role::Button)
            .aria_label(moved_jump_label(row.moved_lines))
            .cursor_pointer()
            .hover(move |s| s.bg(skin.control_hover(ground)))
            .on_click(move |_, window, cx| {
                jump_move(window, cx);
                cx.stop_propagation();
            })
            .test_support()
            .debug_selector(move || format!("tree-moved-{index}"));
            d.child(with_pointer_tooltip(
                moved,
                "Jump to other end of moved block".into(),
                skin,
            ))
        })
        .when(show_tags && row.folded, |d| {
            d.child(
                chip(
                    ("tree-folded", index),
                    "Folded",
                    badge_tone(None),
                    skin,
                    ground,
                )
                .test_support()
                .debug_selector(move || format!("tree-folded-{index}")),
            )
        })
        .when(show_tags && row.format_only, |d| {
            d.child(
                chip(
                    ("tree-format-only", index),
                    "format only",
                    badge_tone(None),
                    skin,
                    ground,
                )
                .test_support()
                .debug_selector(move || format!("tree-format-only-{index}")),
            )
        })
        .when(show_tags && row.noise_open, |d| {
            d.child(
                chip(
                    ("tree-noise-open", index),
                    "Open",
                    badge_tone(Some(Tone::Accent)),
                    skin,
                    ground,
                )
                .test_support()
                .debug_selector(move || format!("tree-noise-open-{index}")),
            )
        })
        .when_some(row.kind, |d, kind| {
            let (letter, word, tone) = status(kind);
            let (label, word, tone) = if row.changed_since_review {
                let full = "Changed since reviewed";
                let label = if compact && badges {
                    "!"
                } else if room < 264. || badges {
                    "Changed"
                } else {
                    full
                };
                (label, full, Tone::Warn)
            } else {
                (letter, word, tone)
            };
            let (plus, minus) = if row.reviewed || row.cursor {
                (muted, muted)
            } else {
                (tone_ink(Tone::Ok), tone_ink(Tone::Danger))
            };
            d.child(
                div()
                    .h_flex()
                    .gap(SPACE_4)
                    .ty(Ty::Caption)
                    .when_some(
                        row.counts.filter(|_| !row.changed_since_review && !compact),
                        |d, (adds, dels)| {
                            d.when(adds > 0, |d| {
                                d.child(div().text_color(plus).child(format!("+{adds}")))
                            })
                            .when(dels > 0, |d| {
                                d.child(div().text_color(minus).child(format!("−{dels}")))
                            })
                        },
                    )
                    .when(
                        kind != ChangeKind::Modified || row.changed_since_review,
                        |d| {
                            d.child(with_pointer_tooltip(
                                div()
                                    .id(("tree-status", index))
                                    .aria_label(word)
                                    .text_color(tone_ink(tone))
                                    .child(label),
                                word.into(),
                                skin,
                            ))
                        },
                    ),
            )
        });
    let main = style.row(with_pointer_tooltip(main, tooltip.into(), skin));
    let focus = row.commit.as_ref().and_then(|c| c.open.as_ref());
    let open = focus.map(|handle| {
        button(("tree-open-commit", index), "Open", skin)
            .focus_handle(handle)
            .style(ButtonStyle::Quiet)
            .on(ground)
            .tooltip("Open this commit alone as a new local review")
            .on_click(move |_, window, cx| on_open_commit(window, cx))
    });
    // Focus follows a commit, but a pending press belongs only to this
    // projection. A replacement row must not inherit the release.
    let row = div()
        .id((row.scope.clone(), index))
        .when(row.kind.is_some(), |d| {
            d.on_mouse_down(MouseButton::Right, on_menu)
        })
        .h_flex()
        .items_center()
        .h(ROW_HEIGHT)
        .w_full()
        .pl(SPACE_4 + px(indent))
        .pr(SPACE_4)
        .child(main)
        .children(open);
    match focus {
        Some(_) => crate::design::NavigationKeys(row.key_context("TreeCommit")).into_any_element(),
        None => row.into_any_element(),
    }
}

impl Workbench {
    pub(crate) fn activate_tree(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
        focus_source: bool,
    ) {
        if self.panel != Panel::None || self.scope.display.as_ref().is_some_and(|d| !d.files) {
            return;
        }
        let Some(row) = self.tree().rows.get(index).cloned() else {
            return;
        };
        self.tree_mut().cursor = index;
        if let Some(id) = row.file {
            self.select_file(id, cx);
            self.sync_fold_info();
            if focus_source {
                if self.files_peek.shown() {
                    self.reset_files_peek();
                }
                self.diff_focus.focus(window, cx);
            }
        } else {
            if !self.tree_mut().collapsed.remove(&row.path) {
                self.tree_mut().collapsed.insert(row.path);
            }
            if let Some(display) = &mut self.scope.display {
                display.rebuild(cx);
            } else {
                self.filter_files(cx);
            }
            self.tree().focus.focus(window, cx);
        }
        self.tree().reveal_cursor();
        cx.notify();
    }
    pub(crate) fn files(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.active.is_none() && !self.scoped() {
            // Loading or failed: there are no files to list, count or mark yet.
            return div()
                .w(px(self.files_width))
                .h_full()
                .flex_shrink_0()
                .bg(self.skin().reader_rail().surface)
                .into_any_element();
        }
        let tree = self.tree();
        let rows = tree.rows.clone();
        let stats = self.displayed_stats().cloned();
        let icons = tree.icons.clone();
        let icon_color = self.settings.file_icon_color;
        // Retire the row's pending path and badge tips before they can
        // paint over the menu, even when the pointer hasn't moved yet.
        let scope: SharedString = if self.quick_menu.is_some() {
            "covered-tree".into()
        } else if let Some(d) = &self.scope.display {
            format!("scope-tree-{}-{}", d.snapshot.id.0, tree.projection)
        } else {
            format!("tree-{}", tree.projection)
        }
        .into();
        let selected = self.displayed_viewport().map(|v| v.borrow().file.clone());
        let entity = cx.entity();
        let skin = if self.scoped() {
            self.skin()
        } else {
            self.skin().reader_rail()
        };
        let ground = Ground::Surface;
        let muted = skin.ink(Ink::Muted, skin.ground(ground));
        // The cursor is where the keys act, so it shows only while the tree has them.
        let cursor = tree.focus.is_focused(window).then_some(tree.cursor);
        let display = self.scope.display.as_ref();
        let full = self.active.as_ref().filter(|_| display.is_none());
        let snapshot = display
            .map(|d| d.snapshot.clone())
            .or_else(|| full.map(|a| a.snapshot.clone()));
        let preferences = full.map(|a| a.view.preferences.clone()).unwrap_or_default();
        let counts = full.map(|a| a.threads.counts()).unwrap_or_default();
        let mut marks: std::collections::HashMap<
            String,
            (usize, diffz_core::annotation::Severity),
        > = Default::default();
        let annotations = if display.is_some() {
            &[][..]
        } else {
            self.annotations.as_slice()
        };
        for n in annotations {
            // Checkpoint notes mark a session touch, not a review finding. The
            // tree draws its own subtle session chip instead of an alert count.
            if is_checkpoint_annotation(n) {
                continue;
            }
            let slot = marks
                .entry(n.anchor.path().to_string())
                .or_insert((0, n.severity));
            *slot = (slot.0 + 1, slot.1.max(n.severity));
        }
        // A compare's releases per path: the latest one's name, and every name for the tooltip.
        let released: std::collections::HashMap<String, (String, String)> = snapshot
            .as_ref()
            .map(|s| {
                let head = s
                    .remote
                    .as_ref()
                    .and_then(|t| t.compare.as_ref())
                    .map_or("head", |c| c.head.as_str());
                let releases = &s.overview.releases;
                diffz_core::review_details::releases_by_path(releases)
                    .into_iter()
                    .map(|(path, touched)| {
                        let names: Vec<&str> =
                            touched.iter().map(|&i| releases[i].name(head)).collect();
                        let latest = names.last().copied().unwrap_or_default();
                        let badge = match names.len() {
                            1 => latest.to_owned(),
                            n => format!("{latest} +{}", n - 1),
                        };
                        (path.to_owned(), (badge, names.join(", ")))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let release_filter = snapshot.as_ref().and_then(|s| {
            let r = s.overview.releases.get(self.release_filter?)?;
            let head = s.remote.as_ref()?.compare.as_ref()?.head.as_str();
            Some(r.name(head).to_owned())
        });
        let show_tags = display.is_none();
        let agent_filter = self.lenses.agent_only && release_filter.is_none();
        let session_filter = if display.is_none() {
            self.checkpoints.session_filter.clone().and_then(|id| {
                let report = self.checkpoints_complete()?;
                let row = report.rows.iter().find(|row| row.id == id)?;
                let agent = row.agent.as_deref().unwrap_or("Unknown agent");
                let sha = row.commit.chars().take(7).collect::<String>();
                Some(format!("{agent} · {sha}"))
            })
        } else {
            None
        };
        let (done, total) = full.map_or_else(
            || (0, display.map_or(0, |d| d.snapshot.patch.files.len())),
            |a| a.progress,
        );
        let hidden = tree.hide_reviewed;
        let width = if display.is_some() {
            crate::app::scope::files_width(window)
        } else {
            self.files_width
        };
        let narrow = width < 232.;
        let shown = diffz_core::plural::count(tree.visible_files.len(), "file", "files");
        let summary = if hidden {
            "Reviewed files hidden".to_string()
        } else {
            format!("{shown} shown")
        };
        let has_commits = snapshot
            .as_ref()
            .and_then(|s| s.overview.commits.as_ref())
            .is_some_and(|list| !list.commits.is_empty());
        let stops = tree.commit_stops.clone();
        let focused = window.focused(cx);
        let opener = if self.panel == Panel::None {
            focused.as_ref()
        } else {
            self.return_focus.as_ref()
        };
        let grouped = self.group_by_commit;
        div()
            .on_children_prepainted(tree.track_focus(opener, window))
            .capture_key_down(cx.listener(|a, event: &KeyDownEvent, w, c| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.modified()
                    && let Some(row) = a.tree().focused_commit(w.focused(c).as_ref())
                {
                    if event.is_held {
                        w.prevent_default();
                        c.stop_propagation();
                    } else {
                        a.tree().reveal_commit(row);
                        c.notify();
                    }
                }
            }))
            .on_action(cx.listener(|a, _: &crate::commands::NextTreeCommit, w, c| {
                a.tree().step_commit(false, w, c)
            }))
            .on_action(
                cx.listener(|a, _: &crate::commands::PreviousTreeCommit, w, c| {
                    a.tree().step_commit(true, w, c)
                }),
            )
            .id("file-tree")
            .when(icon_color == FileIconColor::Selected, |tree| {
                tree.children(FileIcon::prepare_hover(&icons, skin, window, cx))
            })
            .track_focus(&tree.focus)
            .tab_stop(true)
            .key_context("WorkbenchTree")
            .aria_label(
                "Changed files. Move with Up and Down; Enter opens, Left collapses, Right expands.",
            )
            .v_flex()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .bg(skin.surface)
            // A pinned tree shares the reader's rounded edge whenever it has a frame.
            .when(
                display.is_some() || !self.files_visible || self.floating_inspector(window),
                |d| d.border_r_1().border_color(skin.border),
            )
            .when(display.is_none(), |d| {
                d.child(self.review_header(window, cx))
            })
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .px(SPACE_12)
                    .py(SPACE_4)
                    .gap(SPACE_4)
                    .ty(Ty::Caption)
                    .text_color(muted)
                    .child(
                        div()
                            .id("filter-summary")
                            .role(Role::Label)
                            .aria_label(summary.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .h_flex()
                            .gap(crate::design::SPACE_6)
                            .child(
                                div()
                                    .ty(Ty::Control)
                                    .text_color(skin.ink(Ink::Text, skin.surface))
                                    .child(if hidden { "Unreviewed" } else { "Files" }),
                            )
                            .child(tree.visible_files.len().to_string()),
                    )
                    .when(display.is_none(), |d| {
                        d.child(
                            crate::design::icon_button(
                                "search-files",
                                IconName::Search,
                                "Filter changed files",
                                skin,
                            )
                            .style(ButtonStyle::Quiet)
                            .on(ground)
                            .tooltip("Filter changed files")
                            .on_click(cx.listener(|a, _, w, c| {
                                let filter = a.filter_input.read(c);
                                if a.browser.filter_open && filter.value().is_empty() {
                                    a.browser.filter_open = false;
                                    a.browser.focus.focus(w, c);
                                } else {
                                    a.browser.filter_open = true;
                                    filter.focus_handle(c).focus(w, c);
                                }
                                c.notify();
                            })),
                        )
                        .child(
                            crate::design::icon_button(
                                if hidden {
                                    "show-all-files"
                                } else {
                                    "filter-reviewed"
                                },
                                if hidden {
                                    IconName::EyeOff
                                } else {
                                    IconName::Eye
                                },
                                if hidden { "Show All" } else { "Hide Reviewed" },
                                skin,
                            )
                            .selected(hidden)
                            .focus_handle(&self.browser.reviewed_filter_focus)
                            .style(ButtonStyle::Quiet)
                            .on(ground)
                            .tooltip(if hidden {
                                "Include reviewed files in this list"
                            } else {
                                "Hide reviewed files from this list"
                            })
                            .on_click(cx.listener(|a, _, _, c| a.toggle_hide_reviewed(c))),
                        )
                    }),
            )
            .when(
                // Losing focus on mouse-down must not shift rows before mouse-up.
                display.is_some()
                    || self.browser.filter_open
                    || self
                        .filter_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                    || !self.filter_input.read(cx).value().is_empty(),
                |d| {
                    d.child(
                        div().px(SPACE_8).py(SPACE_8).child(
                            field(
                                "filter-files",
                                "Filter changed files",
                                display.map_or(&self.filter_input, |d| &d.filter),
                                skin,
                            )
                            .icon(IconName::Search)
                            .on(ground),
                        ),
                    )
                },
            )
            .when(has_commits, |d| {
                let e = entity.clone();
                d.child(
                    div()
                        .when(
                            !stops.is_empty()
                                && release_filter.is_none()
                                && !self.lenses.agent_only,
                            |d| d.key_context("TreeCommit"),
                        )
                        .h_flex()
                        .px(SPACE_12)
                        .pb(SPACE_8)
                        .child(
                            toggle(
                                "group-by-commit",
                                if narrow {
                                    "Group by commit"
                                } else {
                                    "Group files by commit"
                                },
                                grouped,
                                skin,
                            )
                            .on(ground)
                            .on_toggle(move |_, _, cx| {
                                e.update(cx, |a, c| a.toggle_commit_groups(c))
                            }),
                        ),
                )
            })
            .when_some(release_filter, |d, name| {
                d.child(
                    div()
                        .when(!stops.is_empty(), |d| d.key_context("TreeCommit"))
                        .h_flex()
                        .items_center()
                        .gap(SPACE_4)
                        .px(SPACE_12)
                        .pb(SPACE_8)
                        .ty(Ty::Caption)
                        .text_color(skin.tone_ink(Tone::Accent, skin.ground(ground)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .child(format!("Only files {name} touched")),
                        )
                        .child(
                            button("release-filter-clear", "Clear", skin)
                                .a11y_label("Clear release filter")
                                .style(ButtonStyle::Quiet)
                                .on(ground)
                                .tooltip("Clear the release filter")
                                .on_click(cx.listener(|a, _, _, c| a.filter_release(None, c))),
                        ),
                )
            })
            .when(agent_filter, |d| {
                d.child(
                    div()
                        .when(!stops.is_empty(), |d| d.key_context("TreeCommit"))
                        .h_flex()
                        .items_center()
                        .gap(SPACE_4)
                        .px(SPACE_12)
                        .pb(SPACE_8)
                        .ty(Ty::Caption)
                        .text_color(skin.tone_ink(Tone::Accent, skin.ground(ground)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .child("Agent commits"),
                        )
                        .child(
                            button("agent-filter-clear", "Show All", skin)
                                .a11y_label("Show all files")
                                .style(ButtonStyle::Quiet)
                                .on(ground)
                                .tooltip("Stop showing only files touched by agent commits")
                                .on_click(cx.listener(|a, _, _, c| {
                                    a.lenses.agent_only = false;
                                    a.filter_files(c);
                                    c.notify();
                                })),
                        ),
                )
            })
            .when_some(session_filter, |d, agent| {
                d.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(SPACE_4)
                        .px(SPACE_12)
                        .pb(SPACE_8)
                        .ty(Ty::Caption)
                        .text_color(skin.tone_ink(Tone::Accent, skin.ground(ground)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .child(format!("Checkpoint · {agent}")),
                        )
                        .child(
                            button("session-filter-clear", "Clear", skin)
                                .a11y_label("Clear checkpoint session filter")
                                .style(ButtonStyle::Quiet)
                                .on(ground)
                                .tooltip(
                                    "Stop showing only files touched by this checkpoint session",
                                )
                                .on_click(cx.listener(|a, _, _, c| a.filter_checkpoint(None, c))),
                        ),
                )
            })
            .when(rows.is_empty(), |d| {
                d.child(crate::design::empty(
                    "no-files",
                    if total > 0 && hidden && done == total {
                        "All files reviewed."
                    } else if total == 0 {
                        "No changed files."
                    } else if display.is_none() && self.checkpoints.session_filter.is_some() {
                        "No diff files match this checkpoint session."
                    } else if self.lenses.agent_only {
                        "No files touched by agent-tagged commits match."
                    } else {
                        "No files match these filters."
                    },
                    skin,
                    ground,
                ))
            })
            .child(
                list(tree.list.clone(), move |index, _, cx| {
                    let Some(row) = rows.get(index) else {
                        return div().into_any_element();
                    };
                    let stat = row
                        .file
                        .as_ref()
                        .and_then(|id| stats.as_ref()?.files.get(id));
                    let file = stat.and_then(|s| snapshot.as_ref()?.patch.files.get(s.index));
                    let current = row
                        .file
                        .as_ref()
                        .is_some_and(|id| Some(id) == selected.as_ref());
                    let reviewed = row.file.as_ref().is_some_and(|id| preferences.reviewed(id));
                    let changed_since_review = row
                        .file
                        .as_ref()
                        .is_some_and(|id| preferences.changed_since_review.contains(id));
                    // Old and new full paths, for a file that moved; the tooltip and label show both.
                    let moved = row.old_path.clone().filter(|old| *old != row.path);
                    let old_name = moved
                        .as_deref()
                        .and_then(|old| old.rsplit('/').next())
                        .filter(|name| *name != row.label)
                        .map(str::to_owned);
                    let full_path = match &moved {
                        Some(old) => format!("{old} → {}", row.path),
                        // A commit group's key is no path to show.
                        None if row.path.starts_with('\0') => row.label.clone(),
                        None => row.path.clone(),
                    };
                    let release = row
                        .file
                        .as_ref()
                        .and_then(|_| released.get(&row.path))
                        .cloned();
                    let commit = row
                        .commit
                        .and_then(|i| snapshot.as_ref()?.overview.commits.as_ref()?.commits.get(i));
                    let mut tooltip = match (commit, &release) {
                        (Some(c), _) => {
                            let mut text = format!("{}\n{}", c.sha, c.subject);
                            for t in &c.trailers {
                                text.push_str(&format!("\n{}: {}", t.key, t.value));
                            }
                            text
                        }
                        (None, Some((_, names))) => format!("{full_path}\nReleases: {names}"),
                        (None, None) => full_path.clone(),
                    };
                    if changed_since_review {
                        tooltip.push_str("\nChanged since reviewed");
                    }
                    let (agent, session, moved_lines, folded, format_only, noise_open) = row
                        .file
                        .as_ref()
                        .filter(|_| show_tags)
                        .map(|id| {
                            let app = entity.read(cx);
                            let folded = app.folded(id, None);
                            (
                                app.agent_file(id),
                                file.is_some_and(|f| app.checkpoint_touches(&f.display_path())),
                                app.moved_lines(id),
                                folded,
                                file.is_some_and(|f| app.format_only_file(f)),
                                app.noise_file(id) && !folded,
                            )
                        })
                        .unwrap_or((false, false, 0, false, false, false));
                    for (present, label) in [
                        (agent, "Agent"),
                        (session, "Session"),
                        (folded, "Folded"),
                        (format_only, "Format only"),
                        (noise_open, "Open noise"),
                    ] {
                        if present {
                            tooltip.push('\n');
                            tooltip.push_str(label);
                        }
                    }
                    let spec = FileRow {
                        scope: scope.clone(),
                        index,
                        depth: row.depth,
                        label: row.label.clone(),
                        prefix: row.prefix.clone(),
                        old_name,
                        full_path,
                        tooltip,
                        icon: icons[index],
                        icon_color,
                        expanded: row.expanded,
                        current,
                        cursor: cursor == Some(index),
                        reviewed,
                        changed_since_review,
                        commit: commit.map(|c| CommitHead {
                            short_sha: c.short_sha().to_owned(),
                            chips: c.chips().into_iter().map(|chip| chip.to_string()).collect(),
                            open: stops.get(&index).cloned(),
                        }),
                        release: release.map(|(badge, _)| badge),
                        comments: file
                            .map(|f| counts.get(&f.display_path()).copied().unwrap_or(0))
                            .unwrap_or(0),
                        findings: file.and_then(|f| marks.get(&f.display_path()).copied()),
                        counts: file
                            .zip(stat)
                            .and_then(|(f, s)| line_counts(f.content, s.added, s.removed)),
                        kind: file.map(|f| f.kind),
                        agent,
                        session,
                        moved_lines,
                        folded,
                        format_only,
                        noise_open,
                    };
                    let activate = |commit_index| {
                        let entity = entity.clone();
                        let projection = rows.clone();
                        move |w: &mut Window, c: &mut App| {
                            entity.update(c, |a, c| {
                                // The floating line editor can hold an unsaved reply.
                                if a.panel != Panel::None
                                    || a.media.viewer.is_some()
                                    || a.showing_home
                                    || !std::sync::Arc::ptr_eq(&projection, &a.tree().rows)
                                {
                                    return;
                                }
                                if let Some(i) = commit_index {
                                    a.browser.reveal_commit(index);
                                    a.open_commit(i, w.focused(c), c);
                                } else {
                                    a.activate_tree(index, w, c, true);
                                }
                            });
                        }
                    };
                    let jump_move = {
                        let entity = entity.clone();
                        let projection = rows.clone();
                        let file = row.file.clone();
                        move |w: &mut Window, c: &mut App| {
                            let Some(id) = file.clone() else {
                                return;
                            };
                            entity.update(c, |a, c| {
                                if a.panel != Panel::None
                                    || a.media.viewer.is_some()
                                    || a.showing_home
                                    || !std::sync::Arc::ptr_eq(&projection, &a.tree().rows)
                                {
                                    return;
                                }
                                let selected = a.viewport.as_ref().map(|v| v.borrow().file.clone());
                                if selected.as_ref() != Some(&id) {
                                    a.select_file(id.clone(), c);
                                }
                                // A stale moves result belongs to another file; resolve this
                                // file's own move instead of toggling the old row.
                                if a.lenses.page == "moves"
                                    && !a
                                        .results()
                                        .get(a.lenses.selected)
                                        .is_some_and(|r| r.file == id)
                                {
                                    a.lenses.page = "";
                                }
                                if a.jump_other_move_end(c) {
                                    a.sync_fold_info();
                                    a.diff_focus.focus(w, c);
                                } else {
                                    a.status = "No moved block in this file.".into();
                                }
                                c.notify();
                            });
                        }
                    };
                    let on_menu = {
                        let entity = entity.clone();
                        let projection = rows.clone();
                        move |event: &MouseDownEvent, w: &mut Window, c: &mut App| {
                            entity.update(c, |a, c| {
                                if std::sync::Arc::ptr_eq(&projection, &a.tree().rows) {
                                    a.file_menu(index, event.position, w, c);
                                }
                            });
                        }
                    };
                    file_row(
                        &spec,
                        width,
                        skin,
                        activate(None),
                        activate(row.commit),
                        jump_move,
                        on_menu,
                    )
                })
                .flex_1()
                .min_h_0(),
            )
            .when(display.is_none() && self.files_visible, |d| {
                d.child(self.review_links(cx))
            })
            .into_any_element()
    }
    pub(crate) fn toggle_hide_reviewed(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        self.browser.hide_reviewed = !self.browser.hide_reviewed;
        self.filter_files(cx);
        if let Some(v) = &self.viewport {
            let mut id = v.borrow().file.clone();
            if self.browser.hide_reviewed
                && !self.browser.visible_files.contains(&id)
                && let Some(first) = self.browser.visible_files.first().cloned()
            {
                if self
                    .active
                    .as_ref()
                    .and_then(|a| a.snapshot.file(&first))
                    .is_some_and(|f| self.browser.expand_for(f))
                {
                    self.filter_files(cx);
                }
                self.select_file(first.clone(), cx);
                id = first;
            }
            self.browser.reveal(&id);
        }
        cx.notify();
    }

    pub(crate) fn toggle_reviewed(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let (Some(a), Some(v)) = (&mut self.active, &self.viewport) else {
            return;
        };
        let id = v.borrow().file.clone();
        let marked = a.view.preferences.toggle_reviewed(&id);
        a.progress = crate::app::Active::count_progress(&a.snapshot, &a.view);
        let next = if marked {
            self.browser.next_unreviewed(&id, &a.view.preferences)
        } else {
            None
        };
        let expanded = next
            .as_ref()
            .and_then(|id| a.snapshot.file(id))
            .is_some_and(|f| self.browser.expand_for(f));
        self.sync_recent_progress();
        if expanded || self.browser.hide_reviewed {
            self.filter_files(cx);
        }
        if let Some(next) = next {
            self.select_file(next.clone(), cx);
            self.browser.reveal(&next);
        } else {
            self.browser.reveal(&id);
            self.schedule_view_save(cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::node_count::{counted, take};
    use core::prelude::v1::test;
    use gpui_kit::{TestAppContext, test::TestWindowExt};

    fn plain_row() -> FileRow {
        FileRow {
            scope: "test".into(),
            index: 0,
            depth: 0,
            label: "a.rs".into(),
            prefix: String::new(),
            old_name: None,
            full_path: "a.rs".into(),
            tooltip: "a.rs".into(),
            icon: Some(AppIcon::File),
            icon_color: FileIconColor::default(),
            expanded: false,
            current: false,
            cursor: false,
            reviewed: false,
            changed_since_review: false,
            commit: None,
            release: None,
            comments: 0,
            findings: None,
            counts: Some((1, 1)),
            kind: Some(ChangeKind::Modified),
            agent: false,
            session: false,
            moved_lines: 0,
            folded: false,
            format_only: false,
            noise_open: false,
        }
    }

    struct Probe(FileRow);

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            counted(file_row(
                &self.0,
                282.,
                Skin::new(true),
                |_, _| {},
                |_, _| {},
                |_, _| {},
                |_, _, _| {},
            ))
        }
    }

    /// The layout nodes one row asks for in the first frame of a fresh window.
    fn nodes(cx: &mut TestAppContext, row: FileRow) -> usize {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Probe(row));
        cx.run_until_parked();
        take().first().copied().expect("the row was laid out")
    }

    /// A large review draws a screenful of these, so an added wrapper shows up here first.
    const PLAIN_ROW_NODES: usize = 12;

    #[gpui_kit::test]
    fn a_plain_file_row_keeps_its_element_count(cx: &mut TestAppContext) {
        assert_eq!(nodes(cx, plain_row()), PLAIN_ROW_NODES);
        assert!(
            nodes(
                cx,
                FileRow {
                    changed_since_review: true,
                    ..plain_row()
                }
            ) <= PLAIN_ROW_NODES + 2
        );
    }

    #[gpui_kit::test]
    fn agent_moved_and_folded_labels_render_without_a_stripe(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| {
            Probe(FileRow {
                agent: true,
                moved_lines: 12,
                folded: true,
                ..plain_row()
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("tree-agent-0").is_some());
        assert!(cx.debug_bounds("tree-moved-0").is_some());
        assert!(cx.debug_bounds("tree-folded-0").is_some());
        cx.update(|window, cx| {
            use gpui_kit::test::TestWindowExt;
            window.render_frame(cx);
            for (id, label) in [
                ("tree-agent", "agent"),
                ("tree-moved", "12 moved lines. Jump to other end"),
                ("tree-folded", "Folded"),
            ] {
                assert_eq!(window.find((id, 0usize)).label(), Some(label));
            }
            assert_eq!(
                window.find(("tree-moved", 0usize)).role(),
                Some(Role::Button)
            );
        });
    }

    #[gpui_kit::test]
    fn moved_chip_invokes_jump_without_activating_the_row(cx: &mut TestAppContext) {
        use std::cell::Cell;

        struct ActionProbe {
            activated: Rc<Cell<usize>>,
            jumped: Rc<Cell<usize>>,
        }

        impl Render for ActionProbe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let activated = self.activated.clone();
                let jumped = self.jumped.clone();
                let row = FileRow {
                    moved_lines: 6,
                    ..plain_row()
                };
                div().w(px(282.)).child(counted(file_row(
                    &row,
                    282.,
                    Skin::new(true),
                    move |_, _| activated.set(activated.get() + 1),
                    |_, _| {},
                    move |_, _| jumped.set(jumped.get() + 1),
                    |_, _, _| {},
                )))
            }
        }

        let activated = Rc::new(Cell::new(0));
        let jumped = Rc::new(Cell::new(0));
        let a = activated.clone();
        let j = jumped.clone();
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(move |_, _| ActionProbe {
            activated: a,
            jumped: j,
        });
        cx.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(
                window.find(("tree-moved", 0usize)).label(),
                Some("6 moved lines. Jump to other end")
            );
            window.click(("tree-moved", 0usize), cx);
            window.render_frame(cx);
        });
        assert_eq!(jumped.get(), 1);
        assert_eq!(activated.get(), 0);
    }

    #[gpui_kit::test]
    fn format_only_and_open_noise_labels_render(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| {
            Probe(FileRow {
                format_only: true,
                noise_open: true,
                ..plain_row()
            })
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("tree-format-only-0").is_some());
        assert!(cx.debug_bounds("tree-noise-open-0").is_some());
        cx.update(|window, cx| {
            use gpui_kit::test::TestWindowExt;
            window.render_frame(cx);
            for (id, label) in [
                ("tree-format-only", "format only"),
                ("tree-noise-open", "Open"),
            ] {
                assert_eq!(window.find((id, 0usize)).label(), Some(label));
            }
        });
    }

    #[gpui_kit::test]
    fn narrow_rows_keep_the_name_slot_when_labels_are_present(cx: &mut TestAppContext) {
        struct NarrowLabeled;
        impl Render for NarrowLabeled {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let row = FileRow {
                    index: 0,
                    depth: 1,
                    agent: true,
                    moved_lines: 12,
                    folded: true,
                    ..plain_row()
                };
                div().w(px(180.)).child(counted(file_row(
                    &row,
                    180.,
                    Skin::new(true),
                    |_, _| {},
                    |_, _| {},
                    |_, _| {},
                    |_, _, _| {},
                )))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| NarrowLabeled);
        cx.run_until_parked();
        assert!(cx.debug_bounds("tree-name-0").unwrap().size.width >= px(72.));
        assert!(cx.debug_bounds("tree-agent-0").is_none());
        assert!(cx.debug_bounds("tree-moved-0").is_none());
        assert!(cx.debug_bounds("tree-folded-0").is_none());
    }

    #[gpui_kit::test]
    fn a_changed_file_keeps_its_name_slot_at_minimum_tree_width(cx: &mut TestAppContext) {
        struct Narrow;
        impl Render for Narrow {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let row = FileRow {
                    index: 0,
                    depth: 1,
                    changed_since_review: true,
                    label: "download_limits_for_delayed_background_requests.rs".into(),
                    prefix: "src/config/long/directories/".into(),
                    ..plain_row()
                };
                div().w(px(180.)).child(counted(file_row(
                    &row,
                    180.,
                    Skin::new(true),
                    |_, _| {},
                    |_, _| {},
                    |_, _| {},
                    |_, _, _| {},
                )))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Narrow);
        cx.run_until_parked();
        assert!(cx.debug_bounds("tree-name-0").unwrap().size.width >= px(72.));
        assert!(take()[0] <= PLAIN_ROW_NODES);
    }

    #[gpui_kit::test]
    fn marking_a_row_current_or_under_the_cursor_adds_no_element(cx: &mut TestAppContext) {
        let plain = nodes(cx, plain_row());
        let current = nodes(
            cx,
            FileRow {
                current: true,
                ..plain_row()
            },
        );
        let cursor = nodes(
            cx,
            FileRow {
                cursor: true,
                ..plain_row()
            },
        );
        let both = nodes(
            cx,
            FileRow {
                current: true,
                cursor: true,
                ..plain_row()
            },
        );
        assert_eq!([current, cursor, both], [plain; 3]);
    }

    #[test]
    fn moved_chip_label_keeps_the_line_count() {
        assert_eq!(moved_jump_label(1), "1 moved line. Jump to other end");
        assert_eq!(moved_jump_label(6), "6 moved lines. Jump to other end");
    }

    #[test]
    fn a_file_shows_counts_only_when_text_lines_changed() {
        assert_eq!(line_counts(ContentKind::Text, 3, 1), Some((3, 1)));
        assert_eq!(line_counts(ContentKind::Text, 2, 0), Some((2, 0)));
        assert_eq!(line_counts(ContentKind::Text, 0, 4), Some((0, 4)));
        assert_eq!(line_counts(ContentKind::Binary, 0, 0), None);
        assert_eq!(line_counts(ContentKind::Submodule, 0, 0), None);
        // A mode change or an empty file: no line changed.
        assert_eq!(line_counts(ContentKind::Text, 0, 0), None);
    }

    #[test]
    fn each_status_letter_says_its_word_on_hover() {
        let words: Vec<_> = [
            ChangeKind::Modified,
            ChangeKind::Added,
            ChangeKind::Renamed,
            ChangeKind::Deleted,
        ]
        .into_iter()
        .map(|kind| (status(kind).0, status(kind).1))
        .collect();
        assert_eq!(
            words,
            [
                ("M", "Modified"),
                ("A", "Added"),
                ("R", "Renamed"),
                ("D", "Deleted")
            ]
        );
    }

    #[test]
    fn the_current_row_differs_from_a_hovered_row_and_keeps_its_look_under_the_pointer() {
        use crate::design::row_colors;
        let skin = Skin::new(true);
        let ground = Ground::Surface;
        let current = row_colors(false, true, true, Ty::Body, skin, ground);
        let rest = row_colors(false, false, true, Ty::Body, skin, ground);
        assert_eq!(current.fill, Some(skin.tint(Tone::Accent, ground)));
        assert_eq!(current.weight, gpui_kit::FontWeight::SEMIBOLD);
        // file_row sets the name's weight through this role, not through the colours.
        assert_eq!(Ty::Heading.weight(), current.weight);
        assert_eq!(rest.fill, None);
        assert_eq!(rest.hover, Some(skin.control_hover(ground)));
        assert_ne!(current.hover, rest.hover);
        assert!(
            current.hover.is_some(),
            "the current row still answers the pointer"
        );
        let cursor = row_colors(true, true, true, Ty::Body, skin, ground);
        assert_eq!(cursor.fill, Some(skin.accent));
        assert_ne!(cursor.fill, current.fill);
    }
}
