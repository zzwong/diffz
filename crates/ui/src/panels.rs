//! The dialogs the workbench opens over a review: the command palette, Open source, Recent
//! reviews, Appearance, Keyboard shortcuts, and the three review sheets in `panels/review.rs`. Each is
//! built from the shared blocks in `design` and framed by one overlay.
use crate::{
    app::{Panel, SourceMode, Workbench},
    commands::{COMMANDS, Command, SHEET, SheetGroup, SheetKeys, display_key},
    design::{
        self, ButtonStyle, Modal, NoticeTone, Role as Ty, TypeStyle, button, empty, field,
        icon_button, key_hints, list_row, modal, notice, panel_label, section_heading,
        section_label,
    },
    theme::{Ground, Ink, Skin},
};
use diffz_core::{palette::Mode, provider::OpenRequest};
use gpui_kit::component::IconName;
use gpui_kit::{prelude::*, *};
use std::path::PathBuf;

mod review;

/// Everything a dialog draws sits on the overlay's own ground.
const ON: Ground = Ground::Raised;

/// The footer of a dialog: keys and what Enter does there.
fn hints(id: &'static str, keys: &[(&str, &str)], enter: &str, skin: Skin) -> Stateful<Div> {
    key_hints(id, keys, enter, skin, ON)
}

/// A line of small muted text under a control.
fn caption(text: impl Into<SharedString>, skin: Skin) -> Div {
    div()
        .px(design::TEXT_EDGE)
        .ty(Ty::Caption)
        .text_color(skin.ink(Ink::Muted, skin.ground(ON)))
        .child(text.into())
}

/// A handler for a block that runs `f` on the workbench.
pub(super) fn act<A: 'static>(
    cx: &mut Context<Workbench>,
    f: impl Fn(&mut Workbench, A, &mut Window, &mut Context<Workbench>) + 'static,
) -> impl Fn(A, &mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |arg, window, cx| {
        let _ = this.update(cx, |app, cx| {
            f(app, arg, window, cx);
            cx.notify();
        });
    }
}

impl Workbench {
    /// Open the selected source from either Enter or the panel button.
    pub(crate) fn submit_open(&mut self, cx: &mut Context<Self>) {
        let text = self.open_input.read(cx).value().trim().to_string();
        if self.loading || self.source_choices.is_some() || text.is_empty() {
            return;
        }
        let request = match self.source_mode.clone() {
            SourceMode::Remote(provider) => OpenRequest::Remote {
                provider,
                address: text,
            },
            SourceMode::Patch => OpenRequest::Patch(PathBuf::from(text)),
            SourceMode::Compare => OpenRequest::LocalGit {
                root: PathBuf::from(text),
                base: self.base_input.read(cx).value().to_string(),
                head: self.head_input.read(cx).value().to_string(),
            },
            SourceMode::Changes => OpenRequest::LocalChanges(PathBuf::from(text)),
            SourceMode::Staged => OpenRequest::LocalIndex(PathBuf::from(text)),
            SourceMode::Worktree => OpenRequest::LocalWorktree(PathBuf::from(text)),
        };
        self.open(request, false, cx);
    }
    pub fn panel_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = if self.review_dock(window).is_some() {
            self.skin().docked()
        } else {
            self.skin()
        };
        let title = match self.panel {
            Panel::Markers => return self.marker_panel_view(window, cx),
            Panel::Scope => unreachable!("scope owns its picker"),
            Panel::Keys => "Keyboard shortcuts",
            Panel::Open => "Open source",
            Panel::Recent => "Recent reviews",
            Panel::Themes => "Appearance",
            Panel::Palette => "Commands",
            Panel::Preview => "Review preview",
            Panel::Findings => "Open findings report",
            Panel::Export => "Export context",
            Panel::Outbox => "Review outbox",
            Panel::None => "",
            Panel::Line => "Line comment",
        };
        let mut body: Vec<AnyElement> = Vec::new();
        let mut shortcuts = None;
        let footer = match self.panel {
            Panel::Recent => self.recent_panel(&mut body, skin, cx),
            Panel::Themes => {
                // Reveal on resize and on return from Close, not on wheel scroll.
                let focused = self.panel_focus.is_focused(window);
                let layout = (window.viewport_size(), focused);
                if self.appearance_layout.replace(layout) != Some(layout) && focused {
                    self.reveal_appearance();
                }
                self.appearance_panel(&mut body, focused, skin, cx)
            }
            Panel::Open if self.source_choices.is_some() => {
                self.source_choices_panel(&mut body, skin, cx)
            }
            Panel::Open => self.open_panel(&mut body, skin, cx),
            Panel::Palette => self.palette_panel(&mut body, skin, cx),
            Panel::Preview => self.preview_panel(&mut body, window, skin, cx),
            Panel::Findings => {
                body.push(
                    caption(
                        "Choose a local JSON report to check against this comparison.",
                        skin,
                    )
                    .into_any_element(),
                );
                body.push(
                    field("report-path", "Report path", &self.report_input, skin)
                        .on(ON)
                        .into_any_element(),
                );
                if let Some(error) = &self.report.error {
                    body.push(
                        notice("report-error", NoticeTone::Warning, error.clone(), skin)
                            .on(ON)
                            .into_any_element(),
                    );
                }
                let action = button(
                    "load-report",
                    if self.report.task.is_some() {
                        "Checking…"
                    } else {
                        "Open report"
                    },
                    skin,
                )
                .style(ButtonStyle::Primary)
                .on(ON)
                .on_click(cx.listener(|app, _, w, c| app.load_report(w, c)));
                body.push(div().flex().justify_end().child(action).into_any_element());
                None
            }
            Panel::Export => self.export_panel(&mut body, skin, cx),
            Panel::Outbox => self.outbox_panel(&mut body, skin, cx),
            Panel::Keys => {
                let state =
                    window.use_keyed_state("shortcut-scroll", cx, |_, _| ScrollHandle::new());
                let scroll = shortcuts.insert(state.read(cx).clone());
                self.keys_panel(&mut body, scroll, window, skin, cx)
            }
            Panel::Scope | Panel::None | Panel::Line | Panel::Markers => None,
        };
        if panel_status(&self.status) {
            let status = notice(
                "panel-status",
                NoticeTone::Neutral,
                self.status.clone(),
                skin,
            )
            .on(ON);
            body.push(if self.panel == Panel::Themes {
                div().mt(design::SPACE_6).child(status).into_any_element()
            } else {
                status.into_any_element()
            });
        }
        let width = match self.panel {
            Panel::Palette | Panel::Open | Panel::Findings | Panel::Recent => Modal::Picker,
            _ => Modal::Sheet,
        };
        let this = cx.entity().downgrade();
        // GPUI keeps a pending pointer press by element ID. A reopened picker
        // can have a different theme at the same row before the next frame.
        let id = if self.panel == Panel::Themes {
            ElementId::from(("appearance-panel", self.appearance_generation))
        } else {
            ElementId::from(("panel", self.panel as usize))
        };
        let mut frame = modal(id, title, width, skin)
            .focus(&self.panel_focus)
            // The workbench turns Esc into Cancel, which also puts focus back.
            .esc_handled_elsewhere()
            .on_dismiss(move |window, cx| {
                let _ = this.update(cx, |a, cx| a.command(Command::Cancel, window, cx));
            });
        if let Some(width) = self.review_dock(window) {
            frame = frame.docked(
                width,
                if self.files_visible {
                    design::SPACE_8
                } else {
                    px(0.)
                },
            );
        }
        if let Some(scroll) = shortcuts {
            frame = frame.track_scroll(&scroll);
        } else if self.panel == Panel::Open && self.source_choices.is_some() {
            frame = frame.track_scroll(&self.source_choice_scroll);
        }
        if self.panel == Panel::Themes {
            frame = frame
                .shortcuts(self.appearance_shortcuts(skin, cx))
                .list_body()
                .track_scroll(&self.appearance_scroll);
        }
        if self.panel == Panel::Recent {
            frame = frame.at_start();
        }
        if let Some(footer) = footer {
            frame = frame.footer(footer);
        }
        frame.children(body).into_any_element()
    }

    fn palette_panel(
        &self,
        body: &mut Vec<AnyElement>,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        body.push(
            field(
                "palette-field",
                "Search commands",
                &self.palette_input,
                skin,
            )
            .icon(IconName::Search)
            .on(ON)
            .into_any_element(),
        );
        let hits = self.palette_matches(cx);
        if hits.is_empty() {
            body.push(empty("palette-empty", "No matching commands", skin, ON).into_any_element());
        } else {
            let mut choices = div()
                .id("palette-choices")
                .flex()
                .flex_col()
                .gap(design::SPACE_2)
                .max_h(design::PICKER_LIST_HEIGHT)
                .overflow_y_scroll()
                .track_scroll(&self.palette_scroll);
            for (position, hit) in hits.iter().enumerate() {
                let (command, label, key) = COMMANDS[hit.index];
                let mut row = list_row(("command", hit.index), label, skin)
                    .on(ON)
                    .pickable()
                    .arrow_driven()
                    .matches(hit.ranges.clone())
                    .cursor(position == self.palette_index);
                if !key.is_empty() {
                    row = row.key(display_key(key));
                }
                row = match self.command_blocked(command) {
                    Some(reason) => row.disabled(reason),
                    None => row.on_click(cx.listener(move |a, _, w, c| {
                        a.return_focus
                            .take()
                            .unwrap_or_else(|| a.diff_focus.clone())
                            .focus(w, c);
                        a.set_panel(Panel::None);
                        a.command(command, w, c);
                    })),
                };
                choices = choices.child(row);
            }
            body.push(choices.into_any_element());
        }
        let count = match hits.len() {
            1 => "1 command".to_string(),
            n => format!("{n} commands"),
        };
        Some(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(design::SPACE_12)
                .child(hints(
                    "palette-keys",
                    &[("↑ ↓", "Move"), ("Esc", "Close")],
                    "Run command",
                    skin,
                ))
                .child(caption(count, skin))
                .into_any_element(),
        )
    }

    fn recent_panel(
        &self,
        body: &mut Vec<AnyElement>,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        body.push(
            div()
                .flex()
                .items_center()
                .gap(design::SPACE_8)
                .child(
                    button("recent-open", "Open Another Review", skin)
                        .on(ON)
                        .tooltip(crate::commands::tip("Open source", Command::Open))
                        .on_click(cx.listener(|a, _, w, c| a.command(Command::Open, w, c))),
                )
                .child({
                    let clear = button("clear-recents", "Clear Recent History", skin)
                        .style(ButtonStyle::Quiet)
                        .on(ON)
                        .reason_beside();
                    if self.recent.is_empty() {
                        clear.disabled("There is no history to clear.")
                    } else {
                        clear.on_click(cx.listener(|a, _, _, c| a.hide_recent(None, c)))
                    }
                })
                .into_any_element(),
        );
        body.push(
            caption(
                "Saved reviews and drafts remain after recent history is removed.",
                skin,
            )
            .into_any_element(),
        );
        if self.recent.is_empty() {
            body.push(
                empty(
                    "recent-empty",
                    "There are no recent reviews. Open a pull request, merge request, Trail, or local diff first.",
                    skin,
                    ON,
                )
                .into_any_element(),
            );
        }
        let now = crate::home_state::now_unix_secs();
        let mut list = div().flex().flex_col().gap(design::SPACE_2);
        for (ix, recent) in self.recent.iter().enumerate() {
            let id = recent.id.clone();
            let remove = id.clone();
            let active = self.active.as_ref().is_some_and(|a| a.snapshot.id == id);
            list = list.child(
                list_row(
                    ("switch-recent", ix),
                    crate::home_state::short_title(&recent.title),
                    skin,
                )
                .on(ON)
                .detail(recent_detail(recent, now))
                .tooltip(recent.title.clone())
                .pickable()
                .current(active)
                .on_click(cx.listener(move |a, _, w, c| {
                    a.diff_focus.focus(w, c);
                    a.open(OpenRequest::Resume(id.clone()), false, c)
                }))
                .accessory(
                    icon_button(
                        ("remove-recent", ix),
                        IconName::Close,
                        format!("Remove {} from history", recent.title),
                        skin,
                    )
                    .style(ButtonStyle::Quiet)
                    .on(ON)
                    .tooltip("Remove from recent history")
                    .on_click(
                        cx.listener(move |a, _, _, c| a.hide_recent(Some(remove.clone()), c)),
                    ),
                ),
            );
        }
        body.push(list.into_any_element());
        Some(
            hints(
                "recent-keys",
                &[("Tab", "Move"), ("Esc", "Close")],
                "Open",
                skin,
            )
            .into_any_element(),
        )
    }

    fn appearance_shortcuts(&self, skin: Skin, cx: &mut Context<Self>) -> Div {
        div().flex().gap(design::SPACE_8).children(
            self.appearance_sections()
                .into_iter()
                .enumerate()
                .map(|(i, (label, value, _))| {
                    design::summary_cell(
                        ("appearance-section", i),
                        label,
                        value,
                        skin,
                        ON,
                        cx.listener(move |app, _, w, c| app.jump_appearance(i, w, c)),
                    )
                    .test_support()
                }),
        )
    }

    fn appearance_panel(
        &self,
        body: &mut Vec<AnyElement>,
        focused: bool,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The swatch shows the theme's own ground with its accent on it.
        let swatch = |theme: Skin| {
            div()
                .size(design::ICON_SIZE)
                .rounded(design::RADIUS_SM)
                .border_1()
                .border_color(theme.border)
                .bg(theme.base)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(design::SPACE_8)
                        .rounded(design::RADIUS_SM)
                        .bg(theme.accent),
                )
        };
        let generation = self.appearance_generation;
        let choice = |index: usize, label: SharedString, active: bool| {
            list_row(("appearance", index), label, skin)
                .on(ON)
                .pickable()
                .arrow_driven()
                .cursor(focused && self.appearance_index == index)
                .current(active)
                .checked(active)
                .on_click(cx.listener(move |a, _, w, c| {
                    if a.appearance_generation == generation {
                        a.choose_appearance(index, w, c);
                    }
                }))
        };
        // Keep the modal's full gap around headings, not between adjacent choices.
        body.push(
            section_label("file-icon-color", "Use color for file icons", skin, ON)
                .mb(design::SPACE_6)
                .into_any_element(),
        );
        for (index, (mode, label, detail)) in Self::ICON_CHOICES.into_iter().enumerate() {
            body.push(
                choice(index, label.into(), self.settings.file_icon_color == mode)
                    .detail(detail)
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .flex()
                .flex_shrink_0()
                .items_start()
                .my(design::SPACE_6)
                .child(section_label("motion", "Motion", skin, ON))
                .when(design::motion::system_override(cx), |d| {
                    d.child(
                        design::note(
                            "motion-override",
                            "The system is reducing motion.",
                            skin,
                            ON,
                        )
                        .pt(design::SPACE_8)
                        .debug_selector(|| "motion-override".into()),
                    )
                })
                .into_any_element(),
        );
        for (index, (mode, label)) in design::motion::CHOICES.into_iter().enumerate() {
            body.push(
                choice(
                    Self::MOTION_START + index,
                    label.into(),
                    self.settings.motion == mode,
                )
                .detail(design::motion::detail(mode))
                .into_any_element(),
            );
        }
        body.push(
            section_label("themes-builtin", "Built-in themes", skin, ON)
                .my(design::SPACE_6)
                .into_any_element(),
        );
        for (dark, label) in [(true, "Built-in dark"), (false, "Built-in light")] {
            let active = self.settings.theme.is_none() && self.dark == dark;
            body.push(
                choice(
                    Self::BUILTIN_START + usize::from(!dark),
                    label.into(),
                    active,
                )
                .leading(swatch(Skin::new(dark)))
                .tail(if dark { "Dark" } else { "Light" })
                .into_any_element(),
            );
        }
        body.push(
            section_label("themes-installed", "Installed themes", skin, ON)
                .my(design::SPACE_6)
                .into_any_element(),
        );
        if self.themes.is_empty() {
            body.push(
                empty(
                    "themes-empty",
                    "No themes here. Drop a folder holding theme.toml or colors.toml into one of the theme directories.",
                    skin,
                    ON,
                )
                .into_any_element(),
            );
        }
        for (ix, entry) in self.themes.iter().enumerate() {
            let active = self.settings.theme.as_deref() == Some(entry.reference.as_str());
            let tag = match &entry.theme {
                Some(t) if t.mode == Mode::Dark => "Dark",
                Some(_) => "Light",
                None => "Unreadable",
            };
            let mut row = choice(
                Self::INSTALLED_START + ix,
                entry.name.clone().into(),
                active,
            )
            .tail(tag);
            if let Some(t) = &entry.theme {
                row = row.leading(swatch(Skin::from_theme(t)));
            }
            body.push(row.into_any_element());
        }
        Some(
            hints(
                "themes-keys",
                &[("← →", "Section"), ("↑ ↓", "Move"), ("Esc", "Close")],
                "Apply",
                skin,
            )
            .into_any_element(),
        )
    }

    fn source_choices_panel(
        &self,
        body: &mut Vec<AnyElement>,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let choices = self.source_choices.as_ref()?;
        let ink = skin.ink(Ink::Text, skin.ground(ON));
        body.push(
            div()
                .ty(Ty::Heading)
                .text_color(ink)
                .child(source_choice_text(choices.title()))
                .into_any_element(),
        );
        body.push(caption("Choose a repository Change.", skin).into_any_element());
        if choices.possibly_partial() {
            body.push(
                notice(
                    "source-partial",
                    NoticeTone::Neutral,
                    "Access may hide other Changes. These are readable choices, not the complete Trail membership.",
                    skin,
                )
                .on(ON)
                .into_any_element(),
            );
        }
        let entries = choices.entries();
        if entries.is_empty() {
            body.push(
                empty(
                    "source-choices-empty",
                    "No readable Changes were returned. Check access or open an explicit Change URL.",
                    skin,
                    ON,
                )
                .into_any_element(),
            );
        }
        let page = self.source_choice_index / 50;
        for (index, entry) in entries.iter().enumerate().skip(page * 50).take(50) {
            let mut row = list_row(
                ("source-choice", index),
                source_choice_text(&entry.label),
                skin,
            )
            .on(ON)
            .pickable()
            .arrow_driven()
            .cursor(index == self.source_choice_index);
            if !self.loading {
                row = row.on_click(cx.listener(move |a, _, _, c| a.choose_source(index, c)));
            }
            body.push(row.into_any_element());
        }
        let mut pager = div().flex().items_center().gap(design::SPACE_8).child(
            button("source-choice-back", "Back", skin)
                .on(ON)
                .on_click(cx.listener(|a, _, w, c| {
                    a.cancel_source_selection();
                    a.open_input.read(c).focus_handle(c).focus(w, c);
                    c.notify();
                })),
        );
        pager = pager.child(div().flex_1().child(caption(
            format!("{} readable Changes · page {}", entries.len(), page + 1),
            skin,
        )));
        if !self.loading && page > 0 {
            pager = pager.child(
                button("source-choice-prev", "Previous Page", skin)
                    .on(ON)
                    .on_click(cx.listener(|a, _, _, c| {
                        a.source_choice_index = (a.source_choice_index / 50).saturating_sub(1) * 50;
                        a.reveal_source_choice();
                        c.notify();
                    })),
            );
        }
        if !self.loading && (page + 1) * 50 < entries.len() {
            pager = pager.child(
                button("source-choice-next", "Next Page", skin)
                    .on(ON)
                    .on_click(cx.listener(|a, _, _, c| {
                        if let Some(choices) = &a.source_choices {
                            a.source_choice_index = ((a.source_choice_index / 50 + 1) * 50)
                                .min(choices.entries().len().saturating_sub(1));
                        }
                        a.reveal_source_choice();
                        c.notify();
                    })),
            );
        }
        body.push(pager.into_any_element());
        Some(
            hints(
                "source-choice-keys",
                &[("↑ ↓", "Move"), ("Esc", "Close")],
                "Open",
                skin,
            )
            .into_any_element(),
        )
    }

    fn open_panel(
        &self,
        body: &mut Vec<AnyElement>,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let providers = self.services.providers();
        let modes: Vec<(SourceMode, String, String)> = providers
            .iter()
            .map(|p| {
                (
                    SourceMode::Remote(p.id()),
                    p.open_label().to_string(),
                    p.address_hint().to_string(),
                )
            })
            .chain(
                [
                    (SourceMode::Patch, "Patch file", "/path/to/change.patch"),
                    (SourceMode::Compare, "Branches", "/path/to/repository"),
                    (SourceMode::Changes, "All changes", "/path/to/repository"),
                    (SourceMode::Staged, "Staged", "/path/to/repository"),
                    (SourceMode::Worktree, "Working tree", "/path/to/repository"),
                ]
                .map(|(mode, label, hint)| (mode, label.to_string(), hint.to_string())),
            )
            .collect();
        use gpui_kit::assets::IconName as Glyph;
        let mut local = div().flex().flex_wrap().gap(design::SPACE_8);
        let mut remote = div().flex().flex_wrap().gap(design::SPACE_4);
        for (index, (mode, label, placeholder)) in modes.into_iter().enumerate() {
            let tile = match mode {
                SourceMode::Remote(_) => None,
                SourceMode::Changes => Some(Glyph::GitCompare),
                SourceMode::Worktree => Some(Glyph::FolderGit),
                SourceMode::Compare => Some(Glyph::GitBranch),
                SourceMode::Staged => Some(Glyph::Layers),
                SourceMode::Patch => Some(Glyph::FileDiff),
            };
            let choice = button(("open-mode", index), label, skin)
                .on(ON)
                .style(ButtonStyle::Quiet)
                .selected(self.source_mode == mode)
                .on_click(cx.listener(move |a, _, w, c| {
                    a.source_mode = mode.clone();
                    a.chosen_mode = mode.clone();
                    a.detected = None;
                    a.open_input.update(c, |input, c| {
                        input.set_placeholder(placeholder.clone(), w, c)
                    });
                    a.open_input.read(c).focus_handle(c).focus(w, c);
                    c.notify();
                }));
            if let Some(icon) = tile {
                local = local.child(choice.style(ButtonStyle::Neutral).source_tile(icon));
            } else {
                remote = remote.child(choice);
            }
        }
        let (label, help) = match &self.source_mode {
            SourceMode::Remote(id) => providers
                .iter()
                .find(|p| p.id() == *id)
                .map_or((String::new(), String::new()), |p| {
                    (p.address_label().to_string(), p.address_help().to_string())
                }),
            SourceMode::Patch => (
                "Patch file".into(),
                "Open a unified diff stored on this computer.".into(),
            ),
            SourceMode::Compare => (
                "Repository".into(),
                "Compare two revisions from a local repository.".into(),
            ),
            SourceMode::Changes => (
                "Repository".into(),
                "Review staged, unstaged and untracked changes together against HEAD.".into(),
            ),
            SourceMode::Staged => (
                "Repository".into(),
                "Review changes currently staged for the next commit.".into(),
            ),
            SourceMode::Worktree => (
                "Repository".into(),
                "Review unstaged changes together with new files.".into(),
            ),
        };
        if !providers.is_empty() {
            body.push(remote.into_any_element());
        }
        body.push(
            div()
                .flex()
                .flex_col()
                .child(panel_label("open-address-label", label.clone(), skin, ON).pt(px(0.)))
                .child(field("open-address", label, &self.open_input, skin).on(ON))
                .into_any_element(),
        );
        if self.source_mode == SourceMode::Compare {
            let labelled = |id: &'static str, name: &'static str, input| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(panel_label(format!("{id}-label"), name, skin, ON))
                    .child(field(id, name, input, skin).on(ON))
            };
            body.push(
                div()
                    .flex()
                    .gap(design::SPACE_8)
                    .child(labelled("open-base", "Base", &self.base_input))
                    .child(labelled("open-head", "Head", &self.head_input))
                    .into_any_element(),
            );
        }
        let open = button(
            "do-open",
            if self.loading {
                "Opening…"
            } else {
                "Open Review"
            },
            skin,
        )
        .style(ButtonStyle::Primary)
        .on(ON)
        .reason_in_tooltip();
        let open = if self.loading {
            open.disabled("Press Esc to cancel.")
        } else if self.open_input.read(cx).value().trim().is_empty() {
            open.disabled("Enter a source first.")
        } else {
            open.on_click(cx.listener(|a, _, _, cx| a.submit_open(cx)))
        };
        let hint = match &self.detected {
            Some(found) => notice(
                "open-detected",
                NoticeTone::Accent,
                format!("Detected: {found}"),
                skin,
            )
            .on(ON)
            .into_any_element(),
            None => caption(help, skin).into_any_element(),
        };
        body.push(
            div()
                .flex()
                .items_center()
                .gap(design::SPACE_12)
                .child(div().flex_1().min_w_0().child(hint))
                .child(open)
                .into_any_element(),
        );
        body.push(panel_label("local-sources", "On this computer", skin, ON).into_any_element());
        body.push(local.into_any_element());
        body.push(panel_label("open-samples", "Try a sample", skin, ON).into_any_element());
        let mut samples = div().flex().flex_wrap().gap(design::SPACE_8);
        for (id, label) in [
            ("F01", "Markdown"),
            ("F02", "Long URL"),
            ("F03", "Unicode"),
            ("F07", "Split Diff"),
            ("F18", "Review Flow"),
        ] {
            samples = samples.child(
                button(format!("fixture-{id}"), label, skin)
                    .style(ButtonStyle::Quiet)
                    .on(ON)
                    .on_click(cx.listener(move |a, _, w, c| {
                        a.diff_focus.focus(w, c);
                        a.open(OpenRequest::Fixture(id.into()), false, c)
                    })),
            );
        }
        body.push(samples.into_any_element());
        if !self.recent.is_empty() {
            body.push(
                panel_label(
                    "open-recent",
                    "Recent reviews · stored on this device",
                    skin,
                    ON,
                )
                .into_any_element(),
            );
        }
        let now = crate::home_state::now_unix_secs();
        let mut recents = div().flex().flex_col().gap(design::SPACE_2);
        for (ix, recent) in self.recent.iter().take(6).enumerate() {
            let id = recent.id.clone();
            recents = recents.child(
                list_row(
                    ("recent", ix),
                    crate::home_state::short_title(&recent.title),
                    skin,
                )
                .tooltip(recent.title.clone())
                .on(ON)
                .detail(recent_detail(recent, now))
                .pickable()
                .on_click(cx.listener(move |a, _, w, c| {
                    a.diff_focus.focus(w, c);
                    a.open(OpenRequest::Resume(id.clone()), false, c)
                })),
            );
        }
        body.push(recents.into_any_element());
        Some(
            hints(
                "open-keys",
                &[("Tab", "Next field"), ("Esc", "Close")],
                "Open",
                skin,
            )
            .into_any_element(),
        )
    }

    fn keys_panel(
        &self,
        body: &mut Vec<AnyElement>,
        scroll: &ScrollHandle,
        window: &mut Window,
        skin: Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let single = f32::from(window.viewport_size().width) < 620.;
        let split = if single {
            SHEET.len()
        } else {
            sheet_split(SHEET)
        };
        let mut columns = div().flex().items_start().gap(design::SPACE_20).w_full();
        let mut next_row = 0usize;
        let mut next_group = 0usize;
        for groups in [&SHEET[..split], &SHEET[split..]] {
            if groups.is_empty() {
                continue;
            }
            let mut column = div().flex().flex_col().flex_1().min_w_0();
            for (at, group) in groups.iter().enumerate() {
                let mut heading =
                    section_heading(("keys-group", next_group), group.name, skin).on(ON);
                if at == 0 {
                    heading = heading.first();
                }
                next_group += 1;
                let mut rows = div().flex().flex_col().gap(design::SPACE_2);
                for (index, row) in group.rows.iter().enumerate() {
                    let keys = crate::commands::sheet_keys(row);
                    let ix = next_row;
                    next_row += 1;
                    let line = list_row(("sheet-row", ix), row.label, skin)
                        .on(ON)
                        .keys(keys);
                    let line = match row.keys {
                        SheetKeys::Run(commands) => {
                            let command = commands[0];
                            if (self.scoped() || command == Command::Scope)
                                && let Some(reason) = self.command_blocked(command)
                            {
                                rows = rows.child(line.disabled(reason));
                                continue;
                            }
                            // Follow Tab and reflow without undoing wheel scrolling.
                            let state =
                                window.use_keyed_state(("shortcut-focus", ix), cx, |_, cx| {
                                    (cx.focus_handle(), std::cell::Cell::new(None))
                                });
                            let (focus, previous) = state.read(cx);
                            if focus.is_focused(window) {
                                let scroll = scroll.clone();
                                let state = state.clone();
                                rows = rows.on_children_prepainted(move |bounds, w, c| {
                                    let row = bounds[index];
                                    let layout =
                                        Some((scroll.bounds().size, row.top() - scroll.offset().y));
                                    if state.read(c).1.replace(layout) != layout {
                                        design::reveal_media_bounds(
                                            &scroll,
                                            row.dilate(design::SPACE_4),
                                            w,
                                        );
                                    }
                                });
                            } else {
                                previous.set(None);
                            }
                            line.focus_handle(focus)
                                .on_click(cx.listener(move |a, _, w, c| {
                                    a.return_focus
                                        .take()
                                        .unwrap_or_else(|| a.diff_focus.clone())
                                        .focus(w, c);
                                    a.set_panel(Panel::None);
                                    a.command(command, w, c);
                                }))
                        }
                        SheetKeys::Fixed(_) if self.scoped() && row.full_only => {
                            line.disabled("Return to Everything first.")
                        }
                        SheetKeys::Fixed(_) => line,
                    };
                    rows = rows.child(line);
                }
                column = column.child(heading).child(rows);
            }
            columns = columns.child(column);
        }
        body.push(columns.into_any_element());
        Some(
            hints(
                "keys-keys",
                &[("Tab", "Move"), ("Esc", "Close")],
                "Run",
                skin,
            )
            .into_any_element(),
        )
    }
}
/// How far a saved review got and when it was last open, as Home says it.
fn recent_detail(recent: &diffz_core::provider::RecentSession, now: i64) -> String {
    let age = crate::home_state::format_relative_age(recent.updated_at, now);
    let (text, _) = crate::home_state::progress_line(
        recent.reviewed_files,
        recent.total_files,
        recent.draft_count,
        &age,
    );
    if text.is_empty() {
        "Saved review".into()
    } else {
        text
    }
}

/// Split the sheet's groups between two columns of about the same height, in
/// the order they are written.
fn sheet_split(groups: &[SheetGroup]) -> usize {
    let total: usize = groups.iter().map(|g| g.rows.len()).sum();
    let mut before = 0;
    let mut best = (usize::MAX, groups.len());
    for (ix, group) in groups.iter().enumerate() {
        before += group.rows.len();
        let gap = before.abs_diff(total - before);
        if gap < best.0 {
            best = (gap, ix + 1);
        }
    }
    best.1
}
/// Decide whether a status message belongs in a panel; navigation updates from
/// file changes and edge scrolling remain in the main view.
pub(crate) fn panel_status(status: &str) -> bool {
    !(status.is_empty()
        || status == "Home synced."
        || status.starts_with("Snapshot loaded.")
        || status.starts_with("Start of file")
        || status.starts_with("End of file")
        || status.starts_with("Keep pulling")
        || status.starts_with("End of the changed-file list")
        || status.starts_with("File "))
}

/// Remote labels are display-only plain text, never markup or command material.
fn source_choice_text(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(240).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn remote_choice_labels_are_bounded_plain_text() {
        assert_eq!(super::source_choice_text("a\n\r\t\u{1b}b"), "ab");
        assert_eq!(
            super::source_choice_text(&"é".repeat(300)).chars().count(),
            240
        );
    }
    #[test]
    fn navigation_statuses_stay_out_of_panels() {
        assert!(!super::panel_status(
            "End of file · scroll again to pull the next file in"
        ));
        assert!(!super::panel_status("Keep pulling for the next file"));
        assert!(!super::panel_status("File 3 of 42"));
        assert!(!super::panel_status("Home synced."));
        assert!(super::panel_status("Could not save settings: disk full"));
    }
    #[test]
    fn the_sheet_columns_come_out_about_even() {
        let split = super::sheet_split(crate::commands::SHEET);
        let rows = |groups: &[crate::commands::SheetGroup]| -> usize {
            groups.iter().map(|g| g.rows.len()).sum()
        };
        let left = rows(&crate::commands::SHEET[..split]);
        let right = rows(&crate::commands::SHEET[split..]);
        assert!(split > 0 && split < crate::commands::SHEET.len());
        assert!(left.abs_diff(right) * 3 <= left + right, "{left} / {right}");
    }
}
