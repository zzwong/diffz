use super::{AppTheme, Panel, ThemeEntry, Workbench};
use crate::{commands::Command, design::motion};
use diffz_core::{
    domain::FileIconColor,
    palette::{Mode, Palette, Rgb},
};
use gpui_kit::component::{Theme, ThemeConfig, ThemeConfigColors, ThemeMode, ThemeRegistry};
use gpui_kit::{prelude::*, *};
use std::{
    fs,
    path::PathBuf,
    rc::Rc,
    time::{Duration, SystemTime},
};

impl Workbench {
    pub(crate) const ICON_CHOICES: [(FileIconColor, &'static str, &'static str); 3] = [
        (
            FileIconColor::Always,
            "Always",
            "Show every file icon in color.",
        ),
        (
            FileIconColor::Selected,
            "Selected",
            "Use color for the current file and the file under the pointer.",
        ),
        (
            FileIconColor::Never,
            "Never",
            "Use monochrome icons for every file.",
        ),
    ];
    pub(crate) const MOTION_START: usize = Self::ICON_CHOICES.len();
    pub(crate) const BUILTIN_START: usize = Self::MOTION_START + motion::CHOICES.len();
    pub(crate) const INSTALLED_START: usize = Self::BUILTIN_START + 2;

    pub(crate) fn show_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_panel(Panel::Themes);
        self.themes = self
            .registry
            .themes()
            .into_iter()
            .map(|entry| ThemeEntry {
                theme: AppTheme::load(&entry.path).ok(),
                name: entry.label,
                reference: entry.reference,
            })
            .collect();
        self.appearance_scroll = ScrollHandle::new();
        self.appearance_generation += 1;
        self.jump_appearance(2, window, cx);
    }

    // Each section heading is a child of the scroll body, but not a choice.
    fn appearance_item(index: usize) -> usize {
        index
            + 1
            + usize::from(index >= Self::MOTION_START)
            + usize::from(index >= Self::BUILTIN_START)
            + usize::from(index >= Self::INSTALLED_START)
    }

    pub(crate) const APPEARANCE_STARTS: [usize; 3] = [0, Self::MOTION_START, Self::BUILTIN_START];

    /// The shortcuts name the saved choices, not the moving cursor.
    pub(crate) fn appearance_sections(&self) -> [(&'static str, &str, usize); 3] {
        let icon = Self::ICON_CHOICES
            .iter()
            .position(|(mode, ..)| *mode == self.settings.file_icon_color)
            .unwrap_or(1);
        let pace = motion::CHOICES
            .iter()
            .position(|(mode, _)| *mode == self.settings.motion)
            .unwrap_or(0);
        let (theme, index) = self
            .themes
            .iter()
            .enumerate()
            .find(|(_, entry)| Some(&entry.reference) == self.settings.theme.as_ref())
            .map(|(i, entry)| (entry.name.as_str(), Self::INSTALLED_START + i))
            .unwrap_or(if self.dark {
                ("Built-in dark", Self::BUILTIN_START)
            } else {
                ("Built-in light", Self::BUILTIN_START + 1)
            });
        [
            ("File icons", Self::ICON_CHOICES[icon].1, icon),
            ("Motion", motion::CHOICES[pace].1, Self::MOTION_START + pace),
            ("Themes", theme, index),
        ]
    }

    pub(crate) fn jump_appearance(
        &mut self,
        section: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance_index = self.appearance_sections()[section].2;
        self.panel_focus.focus(window, cx);
        self.appearance_layout = Some((window.viewport_size(), true));
        if self.appearance_index >= Self::INSTALLED_START {
            self.reveal_appearance();
        } else {
            self.appearance_scroll
                .scroll_to_top_of_item(Self::appearance_item(Self::APPEARANCE_STARTS[section]) - 1);
        }
        cx.notify();
    }

    pub(crate) fn reveal_appearance(&self) {
        let scroll = &self.appearance_scroll;
        // Start at the setting heading, then let prepaint scroll it away only
        // if the new viewport is too short to show the first choice as well.
        if self.appearance_index == 0 {
            scroll.set_offset(Default::default());
        }
        scroll.scroll_to_item(Self::appearance_item(self.appearance_index));
    }

    pub(crate) fn choose_appearance(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel != Panel::Themes || index >= Self::INSTALLED_START + self.themes.len() {
            return;
        }
        self.appearance_index = index;
        self.reveal_appearance();
        if let Some(&(mode, _, _)) = Self::ICON_CHOICES.get(index) {
            self.settings.file_icon_color = mode;
            self.save_settings(cx);
        } else if index < Self::BUILTIN_START {
            self.settings.motion = motion::CHOICES[index - Self::MOTION_START].0;
            motion::choose(self.settings.motion, cx);
            self.save_settings(cx);
        } else if index < Self::INSTALLED_START {
            self.set_builtin(index == Self::BUILTIN_START, window, cx);
        } else {
            let reference = self.themes[index - Self::INSTALLED_START].reference.clone();
            self.apply_theme(Some(&reference), window, cx);
        }
        self.command(Command::Cancel, window, cx);
    }

    pub(crate) fn set_builtin(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = dark;
        self.settings.dark = dark;
        self.apply_theme(None, window, cx);
    }

    pub(crate) fn apply_theme(
        &mut self,
        reference: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(reference) = reference else {
            self.theme_task = None;
            self.theme = None;
            self.theme_path = None;
            self.theme_mtime = None;
            self.settings.theme = None;
            self.save_settings(cx);
            apply_appearance(self.dark, None, Some(window), cx);
            self.rich_cache = None;
            self.status = "Theme: built-in".into();
            cx.notify();
            return;
        };
        let Some(diffz_core::registry::ThemeEntry { label, path, .. }) =
            self.registry.resolve_theme(reference)
        else {
            self.status = format!("Theme not found: {reference}");
            cx.notify();
            return;
        };
        let theme = match AppTheme::load(&path) {
            Ok(t) => t,
            Err(e) => {
                self.status = format!("Theme {reference}: {e}");
                cx.notify();
                return;
            }
        };
        self.settings.theme = Some(reference.to_string());
        self.theme_path = Some(path);
        self.status = theme_status("Theme", &label, &theme);
        self.install_theme(&label, theme, window, cx);
        self.start_theme_watch(window, cx);
        cx.notify();
    }

    fn install_theme(
        &mut self,
        label: &str,
        theme: AppTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dark = theme.mode == Mode::Dark;
        self.settings.dark = self.dark;
        self.theme_mtime = newest_mtime(&theme.files);
        apply_appearance(
            self.dark,
            theme.palette.as_ref().map(|p| (label, p)),
            Some(window),
            cx,
        );
        self.theme = Some(theme);
        self.rich_cache = None;
        self.save_settings(cx);
    }

    fn start_theme_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let Ok(Some(files)) =
                    this.read_with(cx, |a, _| a.theme.as_ref().map(|t| t.files.clone()))
                else {
                    break;
                };
                let mtime = newest_mtime(&files);
                let changed = this
                    .update(cx, |a, _| {
                        if mtime.is_some() && mtime != a.theme_mtime {
                            a.theme_mtime = mtime;
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if changed && this.update_in(cx, |a, w, c| a.reload_theme(w, c)).is_err() {
                    break;
                }
                // The test scheduler jumps to the next timer while waiting, so rearming
                // the watch would keep it busy even when nothing else can progress.
                if cx.background_executor().is_test() {
                    break;
                }
            }
        }));
    }

    fn reload_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.theme_path.clone() else {
            cx.notify();
            return;
        };
        let reference = self.settings.theme.clone().unwrap_or_default();
        let label = self
            .registry
            .resolve_theme(&reference)
            .map_or(reference, |entry| entry.label);
        match AppTheme::load(&path) {
            Ok(theme) => {
                self.status = theme_status("Theme reloaded", &label, &theme);
                self.install_theme(&label, theme, window, cx);
            }
            Err(e) => {
                self.status = format!("Theme {label}: {e}");
            }
        }
        cx.notify();
    }
}

fn newest_mtime(files: &[PathBuf]) -> Option<SystemTime> {
    files
        .iter()
        .filter_map(|f| fs::metadata(f).ok()?.modified().ok())
        .max()
}

fn theme_status(verb: &str, label: &str, theme: &AppTheme) -> String {
    if theme.warnings.is_empty() {
        format!("{verb}: {label}")
    } else {
        format!("{verb}: {label} · ignored {}", theme.warnings.join(", "))
    }
}

/// Flip the entire window, native title bar included, between light and dark.
/// A palette drives both the gpui-component theme and the native appearance;
/// `None` brings the built-in light and dark component themes back.
pub(crate) fn apply_appearance(
    dark: bool,
    palette: Option<(&str, &Palette)>,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    cx.set_window_appearance(Some(if dark {
        WindowAppearance::Dark
    } else {
        WindowAppearance::Light
    }));
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if let Some((name, p)) = palette {
        let mut colors = ThemeConfigColors::default();
        colors.background = hex(p.background);
        colors.foreground = hex(p.foreground);
        colors.border = hex(p.muted);
        colors.muted = hex(p.lighter_background);
        colors.muted_foreground = hex(p.dark_foreground);
        colors.accent = hex(p.selection);
        colors.accent_foreground = hex(p.foreground);
        colors.primary = hex(p.accent);
        colors.primary_foreground = hex(p.background);
        colors.primary_hover = hex(p.accent.mix(p.foreground, 0.15));
        colors.primary_active = hex(p.accent.mix(p.background, 0.15));
        colors.secondary = hex(p.lighter_background);
        colors.secondary_foreground = hex(p.foreground);
        colors.secondary_hover = hex(p.selection);
        colors.secondary_active = hex(p.muted);
        colors.input = hex(p.muted);
        colors.ring = hex(p.accent);
        colors.selection = hex(p.selection);
        colors.popover = hex(p.dark_background);
        colors.popover_foreground = hex(p.foreground);
        colors.list = hex(p.background);
        colors.list_hover = hex(p.lighter_background);
        colors.list_active = hex(p.selection);
        colors.list_active_border = hex(p.accent);
        colors.sidebar = hex(p.dark_background);
        colors.sidebar_foreground = hex(p.foreground);
        colors.sidebar_border = hex(p.muted);
        colors.sidebar_accent = hex(p.selection);
        colors.sidebar_primary = hex(p.accent);
        colors.button = hex(p.lighter_background);
        colors.button_hover = hex(p.selection);
        colors.button_active = hex(p.muted);
        colors.button_foreground = hex(p.foreground);
        colors.button_primary = hex(p.accent);
        colors.button_primary_foreground = hex(p.background);
        colors.scrollbar = hex(p.background);
        colors.scrollbar_thumb = hex(p.muted);
        colors.scrollbar_thumb_hover = hex(p.dark_foreground);
        colors.link = hex(p.blue);
        colors.caret = hex(p.bright_foreground);
        colors.success = hex(p.green);
        colors.warning = hex(p.yellow);
        colors.danger = hex(p.red);
        colors.info = hex(p.blue);
        let mut config = ThemeConfig::default();
        config.name = name.into();
        config.mode = if p.mode == Mode::Dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        config.colors = colors;
        Theme::global_mut(cx).apply_config(&Rc::new(config));
        Theme::change(mode, window, cx);
    } else {
        let (light, dark_cfg) = {
            let r = ThemeRegistry::global(cx);
            (
                r.default_light_theme().clone(),
                r.default_dark_theme().clone(),
            )
        };
        let theme = Theme::global_mut(cx);
        theme.apply_config(&light);
        theme.apply_config(&dark_cfg);
        Theme::change(mode, window, cx);
    }
}

fn hex(rgb: Rgb) -> Option<gpui_kit::SharedString> {
    Some(rgb.hex().into())
}

#[cfg(test)]
mod tests {
    use super::{Command, FileIconColor, Panel, Workbench};
    use crate::app::rich_ownership_test::{offline_workbench, opened, rooted_workbench};
    use diffz_core::domain::Motion;
    use gpui_kit::{
        AppContext, InputEvent, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, ScrollDelta,
        TestAppContext, point, px, size, test::TestWindowExt,
    };
    use std::{fs, sync::Arc, time::Duration};

    #[gpui_kit::test]
    fn appearance_applies_one_choice_and_escape_restores_the_opener(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.update(|w, c| {
            view.update(c, |a, c| {
                a.install(opened("lib.rs", "fn example() {}"), vec![], c);
                a.browser.focus.focus(w, c);
                a.command(Command::Themes, w, c);
            });
            w.render_frame(c);
        });
        cx.simulate_keystrokes("tab");
        cx.update(|w, c| {
            let panel = &view.read(c).panel_focus;
            assert!(panel.contains_focused(w, c) && !panel.is_focused(w));
        });
        cx.simulate_keystrokes("shift-tab");
        cx.update(|w, c| assert!(view.read(c).panel_focus.is_focused(w)));
        cx.simulate_keystrokes("home escape");
        cx.update(|w, c| {
            view.update(c, |a, c| {
                assert!(a.panel == Panel::None && a.browser.focus.is_focused(w));
                assert_eq!(a.settings.file_icon_color, FileIconColor::Selected);
                a.command(Command::Themes, w, c);
            });
            w.render_frame(c);
            w.simulate_next_frame(c);
        });
        cx.simulate_keystrokes("home enter");
        let target = cx.update(|w, c| {
            view.update(c, |a, c| {
                assert!(a.panel == Panel::None && a.browser.focus.is_focused(w));
                assert_eq!(a.settings.file_icon_color, FileIconColor::Always);
                a.command(Command::Themes, w, c);
            });
            w.render_frame(c);
            w.simulate_next_frame(c);
            w.click(("appearance-section", 0usize), c);
            w.render_frame(c);
            let scroll = &view.read(c).appearance_scroll;
            scroll
                .bounds_for_item(Workbench::appearance_item(2))
                .unwrap()
                .center()
                + scroll.offset()
        });
        cx.simulate_click(target, Default::default());
        cx.update(|w, c| {
            let a = view.read(c);
            assert!(a.panel == Panel::None && a.browser.focus.is_focused(w));
            assert_eq!(a.settings.file_icon_color, FileIconColor::Never);
            assert!(a.dark);
        });
    }

    #[gpui_kit::test]
    fn review_handoff_drops_the_appearance_tab_stop_from_recent_reviews(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.update(|w, c| {
            let review = opened("lib.rs", "fn example() {}");
            view.update(c, |a, c| {
                a.install(review.clone(), vec![], c);
                a.command(Command::Themes, w, c);
            });
            w.render_frame(c);
            assert!(view.read(c).panel_focus.is_focused(w));
            view.update(c, |a, c| a.install(review, vec![], c));
            w.render_frame(c);
            assert!(view.read(c).diff_focus.is_focused(w));
            view.update(c, |a, c| {
                a.command(Command::Recent, w, c);
                // Keep the installed row rather than the offline service's empty history.
                a.recent_read = None;
            });
            w.render_frame(c);
        });
        // Close, Open Another Review, Clear Recent History, the row and Remove.
        let mut stops = Vec::new();
        for _ in 0..5 {
            cx.simulate_keystrokes("tab");
            let focus = cx.update(|w, c| {
                let panel = &view.read(c).panel_focus;
                assert!(panel.contains_focused(w, c) && !panel.is_focused(w));
                w.focused(c).unwrap()
            });
            assert!(!stops.contains(&focus));
            stops.push(focus);
        }
        cx.simulate_keystrokes("tab");
        cx.update(|w, _| assert!(stops[0].is_focused(w)));
        for stop in stops.iter().rev() {
            cx.simulate_keystrokes("shift-tab");
            cx.update(|w, _| assert!(stop.is_focused(w)));
        }
    }

    fn sample_themes(count: usize) -> Vec<super::ThemeEntry> {
        (1..=count)
            .map(|n| super::ThemeEntry {
                name: format!("Example-{n:02}"),
                reference: format!("example-{n:02}"),
                theme: None,
            })
            .collect()
    }

    #[gpui_kit::test]
    fn appearance_keeps_list_spacing_and_reveals_the_live_choice(cx: &mut TestAppContext) {
        use diffz_core::{palette::ThemeDirectories, registry::Registry};

        let dir = tempfile::tempdir().unwrap();
        for n in 1..=26 {
            let path = dir.path().join(format!("Sample {n:02}"));
            fs::create_dir(&path).unwrap();
            fs::write(path.join("theme.toml"), "mode = \"dark\"").unwrap();
        }
        let mut registry = Registry::default();
        registry.add_theme_source(Arc::new(ThemeDirectories(vec![dir.path().into()])));
        let (view, cx) = rooted_workbench(cx);
        cx.update(|_, c| view.update(c, |a, _| a.registry = Arc::new(registry)));
        let last = Workbench::INSTALLED_START + 25;
        for (width, height) in [(1360., 900.), (900., 620.)] {
            cx.simulate_resize(size(px(width), px(height)));
            cx.update(|w, c| {
                view.update(c, |a, c| {
                    a.diff_focus.focus(w, c);
                    a.command(Command::Themes, w, c);
                });
                w.render_frame(c);
                w.press("home", c);
                let scroll = &view.read(c).appearance_scroll;
                let item = |i| scroll.bounds_for_item(i).unwrap() + scroll.offset();
                assert!(item(0).top() >= scroll.bounds().top());
                for i in 0..=last {
                    let row = w.find(("appearance", i)).bounds();
                    let index = Workbench::appearance_item(i);
                    assert_eq!(item(index), row);
                    let first = matches!(
                        i,
                        0 | Workbench::MOTION_START
                            | Workbench::BUILTIN_START
                            | Workbench::INSTALLED_START
                    );
                    let gap = row.top() - item(index - 1).bottom();
                    assert_eq!(gap, if first { px(8.) } else { px(2.) }, "row {i}");
                    if first && i != 0 {
                        assert_eq!(item(index - 1).top() - item(index - 2).bottom(), px(8.));
                    }
                }
            });
            for (key, index) in [("end", last), ("up", last - 1)] {
                cx.simulate_keystrokes(key);
                cx.update(|w, c| {
                    let a = view.read(c);
                    assert_eq!(a.appearance_index, index);
                    let row = w.find(("appearance", index));
                    assert_eq!(row.selected(), Some(true));
                    assert_eq!(
                        row.bounds().intersect(&a.appearance_scroll.bounds()),
                        row.bounds()
                    );
                    if key == "end" {
                        // Move the list away so Up must reveal its own target.
                        a.appearance_scroll.set_offset(Default::default());
                        w.render_frame(c);
                        assert!(!w.find(("appearance", last - 1)).visible());
                    }
                });
            }
            cx.simulate_keystrokes("enter");
            let target = cx.update(|w, c| {
                view.update(c, |a, c| {
                    assert_eq!(a.settings.theme.as_deref(), Some("Sample 25"));
                    assert!(a.diff_focus.is_focused(w));
                    a.command(Command::Themes, w, c);
                });
                w.render_frame(c);
                w.press("end", c);
                w.find(("appearance", last)).bounds().center()
            });
            cx.simulate_click(target, Default::default());
            cx.update(|w, c| {
                let a = view.read(c);
                assert_eq!(a.settings.theme.as_deref(), Some("Sample 26"));
                assert!(a.diff_focus.is_focused(w));
            });
        }
    }

    #[gpui_kit::test]
    fn appearance_shortcuts_reveal_each_section_without_applying_it(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(640.), px(560.)));
        cx.update(|w, c| {
            view.update(c, |a, c| {
                a.command(Command::Themes, w, c);
                a.themes = sample_themes(20);
            });
            w.render_frame(c);
            w.press("end", c);
            w.click(("appearance-section", 1usize), c);
        });
        for (keys, section) in [
            (None, 1),
            (Some("left"), 0),
            (Some("left"), 2),
            (Some("right"), 0),
        ] {
            if let Some(keys) = keys {
                cx.simulate_keystrokes(keys);
            }
            cx.update(|w, c| {
                w.render_frame(c);
                let a = view.read(c);
                assert!(a.panel_focus.is_focused(w));
                assert_eq!(a.appearance_index, a.appearance_sections()[section].2);
                assert!(w.find(("appearance", a.appearance_index)).visible());
                let heading = a
                    .appearance_scroll
                    .bounds_for_item(
                        Workbench::appearance_item(Workbench::APPEARANCE_STARTS[section]) - 1,
                    )
                    .unwrap()
                    + a.appearance_scroll.offset();
                assert_eq!(heading.intersect(&a.appearance_scroll.bounds()), heading);
                assert_eq!(a.settings.file_icon_color, FileIconColor::Selected);
            });
        }
    }

    #[gpui_kit::test]
    fn home_reveals_the_icon_heading_with_the_first_choice(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(780.), px(520.)));
        cx.update(|w, c| {
            view.update(c, |a, c| {
                a.command(Command::Themes, w, c);
                a.themes = sample_themes(18);
            });
            w.render_frame(c);
        });
        cx.simulate_keystrokes("end");
        cx.update(|w, c| {
            w.simulate_next_frame(c);
            assert!(view.read(c).appearance_scroll.offset().y < px(0.));
        });
        cx.simulate_keystrokes("home");
        cx.update(|_, c| {
            let a = view.read(c);
            assert_eq!(a.panel, Panel::Themes);
            let scroll = &a.appearance_scroll;
            assert_eq!(a.appearance_index, 0);
            assert_eq!(a.settings.file_icon_color, FileIconColor::Selected);
            let heading = scroll.bounds_for_item(0).unwrap();
            let first = scroll
                .bounds_for_item(Workbench::appearance_item(0))
                .unwrap();
            assert!(heading.top() + scroll.offset().y >= scroll.bounds().top());
            assert!(first.bottom() + scroll.offset().y <= scroll.bounds().bottom());
        });
    }

    fn down(key: &'static str, is_held: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held,
            prefer_character_input: false,
        }
    }

    #[gpui_kit::test]
    fn down_and_enter_apply_the_live_choice_without_a_frame(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.update(|w, c| {
            view.update(c, |a, c| {
                a.command(Command::Themes, w, c);
                assert_eq!(a.appearance_index, Workbench::BUILTIN_START);
                a.themes = sample_themes(23);
            });
            w.render_frame(c);
            w.press("end", c);
            assert!(view.read(c).appearance_scroll.offset().y < px(0.));
            // Dispatch can redraw a dirty window. Keep the cursor moves and
            // activation in one update so no layout can run between them.
            view.update(c, |a, c| {
                for key in ["home", "down", "down", "enter"] {
                    a.handle_keys(&down(key, false), w, c);
                }
                assert_eq!(a.settings.file_icon_color, FileIconColor::Never);
                assert_eq!(a.panel, Panel::None);
            });
        });
    }

    #[gpui_kit::test]
    fn motion_applies_before_the_first_appearance_frame(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.update(|w, c| {
            view.update(c, |a, c| {
                a.install(opened("lib.rs", "fn example() {}"), vec![], c);
                a.diff_focus.focus(w, c);
                for (steps, key, expected) in [
                    (1, "enter", Motion::Off),
                    (2, "space", Motion::Natural),
                    (3, "enter", Motion::Snappy),
                ] {
                    a.command(Command::Themes, w, c);
                    for _ in 0..steps {
                        a.handle_keys(&down("up", false), w, c);
                    }
                    a.handle_keys(&down(key, false), w, c);
                    assert_eq!(a.settings.motion, expected);
                    assert_eq!(a.panel, Panel::None);
                    assert!(a.diff_focus.is_focused(w));
                }
            });
        });
    }

    #[gpui_kit::test]
    fn hidden_choice_applies_once_and_its_release_cannot_press_close(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        for (first, second) in [("enter", "space"), ("space", "enter")] {
            cx.update(|w, c| {
                view.update(c, |a, c| {
                    a.install(opened("lib.rs", "fn example() {}"), vec![], c);
                    a.settings.file_icon_color = FileIconColor::Selected;
                    a.diff_focus.focus(w, c);
                    a.command(Command::Themes, w, c);
                    a.themes = sample_themes(23);
                });
                w.render_frame(c);
                for _ in 2..Workbench::BUILTIN_START {
                    w.press("up", c);
                }
                w.scroll(
                    ("appearance", 2usize),
                    ScrollDelta::Pixels(point(px(0.), px(-400.))),
                    c,
                );
                w.simulate_next_frame(c);
                let a = view.read(c);
                assert_eq!(a.appearance_index, 2);
                let scroll = &a.appearance_scroll;
                let row = scroll
                    .bounds_for_item(Workbench::appearance_item(2))
                    .unwrap();
                assert!(row.bottom() + scroll.offset().y < scroll.bounds().top());
                assert_eq!(a.settings.file_icon_color, FileIconColor::Selected);
                w.dispatch_event(down(first, false).to_platform_input(), c);
                let a = view.read(c);
                assert_eq!(a.settings.file_icon_color, FileIconColor::Never);
                assert_eq!(a.panel, Panel::None);
                assert!(a.diff_focus.is_focused(w));
                assert!(
                    w.dispatch_event(down(first, true).to_platform_input(), c)
                        .default_prevented
                );
                view.update(c, |a, c| a.command(Command::Themes, w, c));
                w.render_frame(c);
                w.press("home", c);
                w.dispatch_event(down(first, true).to_platform_input(), c);
                w.press("tab", c);
                w.dispatch_event(down(second, false).to_platform_input(), c);
                let release = |key| {
                    KeyUpEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                    }
                    .to_platform_input()
                };
                w.dispatch_event(release(first), c);
                assert_eq!(view.read(c).panel, Panel::Themes);
                w.dispatch_event(release(second), c);
                assert_eq!(view.read(c).panel, Panel::None);
                assert_eq!(view.read(c).settings.file_icon_color, FileIconColor::Never);
            });
        }
    }

    #[gpui_kit::test]
    fn clipped_click_applies_but_a_reopened_picker_rejects_the_old_press(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        let open = |w: &mut gpui_kit::Window, c: &mut gpui_kit::App, index| {
            view.update(c, |a, c| {
                a.command(Command::Themes, w, c);
                a.themes = sample_themes(23);
            });
            w.render_frame(c);
            let scroll = view.read(c).appearance_scroll.clone();
            let row = scroll
                .bounds_for_item(Workbench::appearance_item(index))
                .unwrap();
            scroll.set_offset(point(px(0.), scroll.bounds().top() - row.center().y));
            w.render_frame(c);
            assert!(row.top() + scroll.offset().y < scroll.bounds().top());
            point(row.center().x, scroll.bounds().top() + px(8.))
        };
        let target = cx.update(|w, c| open(w, c, 0));
        cx.simulate_mouse_down(target, MouseButton::Left, Default::default());
        cx.update(|w, c| {
            view.update(c, |a, c| a.command(Command::Cancel, w, c));
            assert_eq!(open(w, c, 0), target);
        });
        cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
        cx.update(|_, c| {
            assert_eq!(view.read(c).panel, Panel::Themes);
            assert_eq!(
                view.read(c).settings.file_icon_color,
                FileIconColor::Selected
            );
        });
        cx.simulate_click(target, Default::default());
        cx.update(|_, c| {
            assert_eq!(view.read(c).panel, Panel::None);
            assert_eq!(view.read(c).settings.file_icon_color, FileIconColor::Always);
        });
        let target = cx.update(|w, c| open(w, c, Workbench::MOTION_START + 1));
        cx.simulate_click(target, Default::default());
        cx.update(|_, c| {
            assert_eq!(view.read(c).panel, Panel::None);
            assert_eq!(view.read(c).settings.motion, Motion::Natural);
        });
    }

    #[gpui_kit::test]
    fn appearance_reveals_after_resize_and_enter_applies_a_hidden_theme(cx: &mut TestAppContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.update(|w, c| {
            view.update(c, |a, c| a.command(Command::Themes, w, c));
            w.render_frame(c);
        });
        cx.simulate_keystrokes("end");
        cx.simulate_resize(size(px(900.), px(400.)));
        cx.update(|w, c| {
            w.render_frame(c);
            let a = view.read(c);
            let scroll = &a.appearance_scroll;
            assert!(scroll.offset().y < px(0.));
            let last = scroll
                .bounds_for_item(Workbench::appearance_item(a.appearance_index))
                .unwrap();
            assert!(last.bottom() + scroll.offset().y <= scroll.bounds().bottom());
            scroll.set_offset(Default::default());
            w.render_frame(c);
            w.simulate_next_frame(c);
        });
        cx.update(|_, c| assert!(view.read(c).dark));
        cx.simulate_keystrokes("enter");
        cx.update(|_, c| {
            let a = view.read(c);
            assert!(a.panel == Panel::None && !a.dark);
            assert_eq!(a.settings.file_icon_color, FileIconColor::Selected);
        });
    }

    #[gpui_kit::test]
    async fn a_custom_theme_reloads_once_then_leaves_the_scheduler_idle(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.toml");
        fs::write(&path, "mode = \"dark\"").unwrap();
        let (window, workbench) = offline_workbench(cx);
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.apply_theme(Some(path.to_str().unwrap()), window, cx);
                assert!(app.theme.is_some() && app.dark);
            });
        })
        .unwrap();

        fs::write(&path, "mode = \"light\"").unwrap();
        // The two writes can fall in the same filesystem clock tick.
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        cx.executor().timer(Duration::from_secs(3)).await;
        cx.run_until_parked();
        workbench.read_with(cx, |app, _| {
            assert!(!app.dark);
            assert!(app.status.starts_with("Theme reloaded:"));
        });
        // The status message fades on its own timer.
        cx.executor().timer(Duration::from_secs(9)).await;
        cx.run_until_parked();
        assert!(!cx.dispatcher.scheduler().has_pending_tasks());
    }

    #[gpui_kit::test]
    fn switching_to_a_builtin_drops_the_watch_before_it_polls(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.toml");
        fs::write(&path, "mode = \"dark\"").unwrap();
        let (window, workbench) = offline_workbench(cx);
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.apply_theme(Some(path.to_str().unwrap()), window, cx);
                assert!(app.theme_task.is_some());
                app.set_builtin(false, window, cx);
                assert!(app.theme_task.is_none());
            });
        })
        .unwrap();
    }
}
