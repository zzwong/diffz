use gpui_kit::*;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Home,
    Open,
    PasteOpen,
    Recent,
    Find,
    Files,
    Inspector,
    ShowLenses,
    ShowArtifacts,
    OpenFindings,
    ShowNoise,
    UnfoldLines,
    JumpOtherEnd,
    Wrap,
    Split,
    Rich,
    RichInline,
    GroupByCommit,
    NextFile,
    PreviousFile,
    NextHunk,
    PreviousHunk,
    NextMarker,
    PreviousMarker,
    Copy,
    Scope,
    Comment,
    CommentFile,
    Preview,
    Refresh,
    TrailChanges,
    Palette,
    ZoomIn,
    ZoomOut,
    Theme,
    Themes,
    Export,
    OpenInEntire,
    Keys,
    Cancel,
}
const NEXT_FILE_ALIAS: &str = "shift-j";
const PREVIOUS_FILE_ALIAS: &str = "shift-k";

/// Why Show Lenses cannot run now. It is available in an open review even before any lens
/// reports exist, but not on Home or inside Everything's scope.
pub(crate) fn show_lenses_blocked(
    showing_home: bool,
    scoped: bool,
    has_review: bool,
) -> Option<&'static str> {
    if scoped {
        Some("Return to Everything first.")
    } else if showing_home {
        Some("Return to the review first.")
    } else if !has_review {
        Some("Open a review first.")
    } else {
        None
    }
}

impl crate::app::Workbench {
    pub(crate) fn show_lenses_blocked(&self) -> Option<&'static str> {
        show_lenses_blocked(self.showing_home, self.scoped(), self.active.is_some())
    }
}

pub const COMMANDS: &[(Command, &str, &str)] = &[
    (Command::Home, "Go to Home", ""),
    (Command::Recent, "Switch recent review", "primary-shift-o"),
    (Command::Open, "Open source", "primary-o"),
    (
        Command::PasteOpen,
        "Open address from clipboard",
        "primary-v",
    ),
    (Command::Find, "Find in loaded diff", "primary-f"),
    (Command::Files, "Toggle files", "primary-b"),
    (Command::Inspector, "Toggle review overview", "primary-i"),
    (Command::ShowLenses, "Show Lenses", ""),
    (Command::OpenFindings, "Open findings report", ""),
    (Command::ShowArtifacts, "Show Artifacts", ""),
    (Command::ShowNoise, "Show noise", ""),
    (Command::UnfoldLines, "Show folded lines", ""),
    (Command::JumpOtherEnd, "Jump to Other End", ""),
    (Command::Wrap, "Toggle soft wrap", "alt-z"),
    (Command::Split, "Toggle split view", "primary-alt-s"),
    (
        Command::Rich,
        "Toggle rich diff for prose",
        "primary-shift-r",
    ),
    (
        Command::RichInline,
        "Show or hide word-level marks within rich diff blocks",
        "primary-shift-i",
    ),
    (Command::GroupByCommit, "Group files by commit", ""),
    (Command::NextFile, "Next file", "]"),
    (Command::PreviousFile, "Previous file", "["),
    (Command::NextHunk, "Next hunk", "n"),
    (Command::PreviousHunk, "Previous hunk", "p"),
    (Command::NextMarker, "Next Marked Line", "m"),
    (Command::PreviousMarker, "Previous Marked Line", "shift-m"),
    (Command::Copy, "Copy source selection", "primary-c"),
    (Command::Scope, "Review Scope…", "s"),
    (Command::Comment, "Draft comment on source", "c"),
    (Command::CommentFile, "Comment on file", "shift-c"),
    (
        Command::Preview,
        "Preview review — never submit",
        "primary-enter",
    ),
    (Command::Refresh, "Check for new revision", "primary-r"),
    (
        Command::TrailChanges,
        "Switch to another Change in this Trail",
        "",
    ),
    (Command::Palette, "Command palette", "primary-k"),
    (Command::ZoomIn, "Larger text", "primary-="),
    (Command::ZoomOut, "Smaller text", "primary--"),
    (Command::Theme, "Toggle light/dark theme", ""),
    (
        Command::Themes,
        "Appearance: Theme, File Icons and Motion…",
        "",
    ),
    (Command::Export, "Export selected context", ""),
    (Command::OpenInEntire, "Open Change in Entire", ""),
    (Command::Keys, "Keyboard shortcuts", "f1"),
    (Command::Cancel, "Close panel / clear selection", "escape"),
];
actions!(
    workbench,
    [
        Home,
        Open,
        PasteOpen,
        Recent,
        Find,
        Files,
        Inspector,
        Wrap,
        Split,
        Rich,
        RichInline,
        NextFile,
        PreviousFile,
        NextTreeCommit,
        PreviousTreeCommit,
        NextHunk,
        PreviousHunk,
        NextMarker,
        PreviousMarker,
        CopySource,
        Scope,
        Comment,
        CommentFile,
        Preview,
        Refresh,
        Palette,
        ZoomIn,
        ZoomOut,
        Themes,
        Keys,
        Cancel,
        Quit
    ]
);
/// One row of the keyboard sheet.
pub struct SheetRow {
    pub keys: SheetKeys,
    pub label: &'static str,
    pub full_only: bool,
}
pub enum SheetKeys {
    /// Key text comes from `COMMANDS`, so the sheet cannot drift from the bindings.
    Run(&'static [Command]),
    /// Keys no command owns, each written as a modifier prefix and the key after it.
    Fixed(&'static [(&'static str, &'static str)]),
}
pub struct SheetGroup {
    pub name: &'static str,
    pub rows: &'static [SheetRow],
}
const fn run(keys: &'static [Command], label: &'static str) -> SheetRow {
    SheetRow {
        keys: SheetKeys::Run(keys),
        full_only: false,
        label,
    }
}
const fn fixed(keys: &'static [(&'static str, &'static str)], label: &'static str) -> SheetRow {
    SheetRow {
        keys: SheetKeys::Fixed(keys),
        full_only: false,
        label,
    }
}
const fn full_only(keys: &'static [(&'static str, &'static str)], label: &'static str) -> SheetRow {
    SheetRow {
        full_only: true,
        ..fixed(keys, label)
    }
}
pub const SHEET: &[SheetGroup] = &[
    SheetGroup {
        name: "Navigate",
        rows: &[
            run(
                &[Command::NextFile, Command::PreviousFile],
                "Next / previous file",
            ),
            fixed(
                &[("shift-", "J"), ("shift-", "K")],
                "Next / previous file in diff",
            ),
            run(
                &[Command::NextHunk, Command::PreviousHunk],
                "Next / previous hunk",
            ),
            run(
                &[Command::NextMarker, Command::PreviousMarker],
                "Next / previous marked line",
            ),
            fixed(&[("", "↵"), ("", "→")], "Show folded lines"),
            full_only(&[("", "↵")], "Open line marker"),
            run(&[Command::Find], "Find"),
            fixed(&[("", "↑ ↓"), ("", "← →")], "Move selection"),
            fixed(&[("shift-", "↑ ↓ ← →")], "Extend selection"),
            fixed(&[("", "PgUp"), ("", "PgDn")], "Scroll a page"),
            fixed(&[("", "Home"), ("", "End")], "Line start / end"),
            fixed(
                &[("primary-", "Home"), ("primary-", "End")],
                "First / last line",
            ),
            full_only(&[("alt-", "↑"), ("alt-", "↓")], "More context"),
        ],
    },
    SheetGroup {
        name: "Review",
        rows: &[
            run(&[Command::Scope], "Review Scope…"),
            run(&[Command::Comment], "Comment"),
            run(&[Command::CommentFile], "File comment"),
            run(&[Command::Copy], "Copy selection"),
            run(&[Command::Inspector], "Review overview"),
            run(&[Command::Preview], "Preview review"),
            run(&[Command::Refresh], "Check for new revision"),
        ],
    },
    SheetGroup {
        name: "View",
        rows: &[
            run(&[Command::Files], "File tree"),
            run(&[Command::Wrap], "Soft wrap"),
            run(&[Command::Split], "Split view"),
            run(&[Command::Rich], "Rich diff for prose"),
            run(&[Command::RichInline], "Rich word marks"),
            run(
                &[Command::ZoomIn, Command::ZoomOut],
                "Larger / smaller text",
            ),
        ],
    },
    SheetGroup {
        name: "File tree",
        rows: &[
            fixed(&[("", "↑ ↓")], "Move"),
            fixed(&[("", "↵")], "Open"),
            fixed(&[("", "← →")], "Fold / unfold folder"),
            full_only(&[("", "Space")], "Mark reviewed"),
            fixed(&[("", "Home"), ("", "End")], "First / last row"),
        ],
    },
    SheetGroup {
        name: "Images",
        rows: &[
            full_only(&[("", "↵")], "Open the image viewer"),
            full_only(&[("", "← →")], "Before / after in the viewer"),
            full_only(&[("", "Esc")], "Close the viewer"),
        ],
    },
    SheetGroup {
        name: "App",
        rows: &[
            run(&[Command::Palette], "Command palette"),
            run(&[Command::Keys], "This list of keys"),
            run(&[Command::Open], "Open a source"),
            run(&[Command::PasteOpen], "Open address from clipboard"),
            run(&[Command::Recent], "Switch recent review"),
            fixed(&[("", "Tab")], "Move focus"),
            run(&[Command::Cancel], "Close / clear selection"),
        ],
    },
];
/// Key text for a sheet row, one string per keycap.
pub fn sheet_keys(row: &SheetRow) -> Vec<String> {
    match row.keys {
        SheetKeys::Run(commands) => commands.iter().copied().filter_map(shortcut).collect(),
        SheetKeys::Fixed(keys) => keys.iter().map(|&(m, k)| fixed_key(m, k)).collect(),
    }
}
/// Key text for a key no command owns: the modifier follows the platform, the
/// rest reads as written.
pub fn fixed_key(modifier: &str, key: &str) -> String {
    format!("{}{key}", display_key(modifier))
}
/// Build the native menu. On macOS, a main menu makes the program visible to
/// the app switcher, Dock, and standard quit shortcut.
pub fn menus() -> Vec<Menu> {
    vec![
        Menu::new("diffz").items([MenuItem::action("Quit diffz", Quit)]),
        Menu::new("File").items([
            MenuItem::action("Open Source…", Open),
            MenuItem::action("Open Address from Clipboard", PasteOpen),
            MenuItem::action("Switch Recent Review…", Recent),
            MenuItem::separator(),
            MenuItem::action("Check for New Revision", Refresh),
            MenuItem::action("Preview Review", Preview),
        ]),
        Menu::new("View").items([
            MenuItem::action("Find in Diff", Find),
            MenuItem::action("Command Palette", Palette),
            MenuItem::action("Keyboard Shortcuts", Keys),
            MenuItem::separator(),
            MenuItem::action("Toggle Files", Files),
            MenuItem::action("Toggle Review Overview", Inspector),
            MenuItem::action("Toggle Soft Wrap", Wrap),
            MenuItem::action("Toggle Split View", Split),
            MenuItem::action("Toggle Rich Diff", Rich),
            MenuItem::action("Toggle Rich Diff Word Marks", RichInline),
            MenuItem::separator(),
            MenuItem::action("Larger Text", ZoomIn),
            MenuItem::action("Smaller Text", ZoomOut),
            MenuItem::separator(),
            MenuItem::action("Appearance…", Themes),
        ]),
        Menu::new("Go").items([
            MenuItem::action("Next File", NextFile),
            MenuItem::action("Previous File", PreviousFile),
            MenuItem::action("Next Hunk", NextHunk),
            MenuItem::action("Previous Hunk", PreviousHunk),
        ]),
    ]
}
pub fn bind(cx: &mut App) {
    cx.bind_keys(bindings());
}

fn bindings() -> impl IntoIterator<Item = KeyBinding> {
    macro_rules! primary {
        ($key:literal) => {
            if cfg!(target_os = "macos") {
                concat!("cmd-", $key)
            } else {
                concat!("ctrl-", $key)
            }
        };
    }
    [
        KeyBinding::new(primary!("shift-o"), Recent, Some("Workbench")),
        KeyBinding::new(primary!("o"), Open, Some("Workbench")),
        // A focused text field binds paste in its own, deeper context, so this one applies
        // only outside inputs.
        KeyBinding::new(primary!("v"), PasteOpen, Some("Workbench")),
        KeyBinding::new(primary!("f"), Find, Some("Workbench")),
        KeyBinding::new(primary!("b"), Files, Some("Workbench")),
        // Native menus read the whole keymap. No view installs this context:
        // only handle_keys should dispatch the shortcut, with its repeat flag.
        KeyBinding::new(primary!("i"), Inspector, Some("NativeMenu")),
        KeyBinding::new(primary!("k"), Palette, Some("Workbench")),
        KeyBinding::new(primary!("r"), Refresh, Some("Workbench")),
        KeyBinding::new(primary!("enter"), Preview, Some("Workbench")),
        KeyBinding::new("f1", Keys, Some("Workbench")),
        // Shift and slash arrive as the single key "?" on every platform.
        KeyBinding::new("?", Keys, Some("WorkbenchDiff")),
        KeyBinding::new("alt-z", Wrap, Some("WorkbenchDiff")),
        KeyBinding::new(primary!("alt-s"), Split, Some("WorkbenchDiff")),
        KeyBinding::new(primary!("shift-r"), Rich, Some("WorkbenchDiff")),
        KeyBinding::new(primary!("shift-i"), RichInline, Some("WorkbenchDiff")),
        KeyBinding::new("]", NextFile, Some("WorkbenchDiff")),
        KeyBinding::new("[", PreviousFile, Some("WorkbenchDiff")),
        KeyBinding::new(NEXT_FILE_ALIAS, NextFile, Some("WorkbenchDiff")),
        KeyBinding::new(PREVIOUS_FILE_ALIAS, PreviousFile, Some("WorkbenchDiff")),
        KeyBinding::new("n", NextHunk, Some("WorkbenchDiff")),
        KeyBinding::new("p", PreviousHunk, Some("WorkbenchDiff")),
        KeyBinding::new("m", NextMarker, Some("WorkbenchDiff && SourceLines")),
        KeyBinding::new(
            "shift-m",
            PreviousMarker,
            Some("WorkbenchDiff && SourceLines"),
        ),
        KeyBinding::new(primary!("c"), CopySource, Some("WorkbenchDiff")),
        KeyBinding::new("s", Scope, Some("WorkbenchDiff")),
        KeyBinding::new("c", Comment, Some("WorkbenchDiff")),
        KeyBinding::new("shift-c", CommentFile, Some("WorkbenchDiff")),
        KeyBinding::new(primary!("="), ZoomIn, Some("WorkbenchDiff")),
        KeyBinding::new(primary!("+"), ZoomIn, Some("WorkbenchDiff")),
        KeyBinding::new(primary!("-"), ZoomOut, Some("WorkbenchDiff")),
        KeyBinding::new("tab", NextTreeCommit, Some("TreeCommit")),
        KeyBinding::new("shift-tab", PreviousTreeCommit, Some("TreeCommit")),
        KeyBinding::new("escape", Cancel, Some("Workbench")),
        KeyBinding::new(primary!("q"), Quit, None),
    ]
}
/// Return the platform-specific shortcut text for `command`, when defined.
pub fn shortcut(command: Command) -> Option<String> {
    COMMANDS
        .iter()
        .find(|(c, _, key)| *c == command && !key.is_empty())
        .map(|(_, _, key)| display_key(key))
}
/// Combine a tooltip with its shortcut so controls expose their key binding.
pub fn tip(text: &str, command: Command) -> String {
    match shortcut(command) {
        Some(key) => format!("{text} · {key}"),
        None => text.to_string(),
    }
}
pub fn display_key(key: &str) -> String {
    display_key_for(key, cfg!(target_os = "macos"))
}
fn display_key_for(key: &str, mac: bool) -> String {
    key.replace("primary-", if mac { "⌘" } else { "Ctrl+" })
        .replace("shift-", if mac { "⇧" } else { "Shift+" })
        .replace("alt-", if mac { "⌥" } else { "Alt+" })
        .replace('=', "+")
        .replace("enter", "↵")
        .replace("escape", "Esc")
        .to_uppercase()
        .replace("CTRL", "Ctrl")
        .replace("SHIFT", "Shift")
        .replace("ALT", "Alt")
        .replace("ESC", "Esc")
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS, Command, display_key_for};
    #[test]
    fn show_lenses_is_found_by_its_palette_label() {
        let hits = crate::keyboard::palette_hits("lenses");
        let hit = hits
            .iter()
            .find(|hit| COMMANDS[hit.index].0 == Command::ShowLenses)
            .expect("Show Lenses matches");
        let label = COMMANDS[hit.index].1;
        assert_eq!(label, "Show Lenses");
        let lit: Vec<&str> = hit.ranges.iter().map(|r| &label[r.clone()]).collect();
        assert_eq!(lit, ["Lenses"]);
    }
    #[test]
    fn show_lenses_is_review_only_but_does_not_wait_for_reports() {
        assert_eq!(super::show_lenses_blocked(false, false, true), None);
        assert_eq!(
            super::show_lenses_blocked(true, false, true),
            Some("Return to the review first.")
        );
        assert_eq!(
            super::show_lenses_blocked(false, true, true),
            Some("Return to Everything first.")
        );
        assert_eq!(
            super::show_lenses_blocked(false, false, false),
            Some("Open a review first.")
        );
    }
    #[test]
    fn platform_shortcut_labels() {
        assert_eq!(display_key_for("primary-=", true), "⌘+");
        assert_eq!(display_key_for("primary-=", false), "Ctrl++");
        assert_eq!(display_key_for("primary-shift-o", true), "⌘⇧O");
        assert_eq!(display_key_for("primary-shift-o", false), "Ctrl+Shift+O");
        assert_eq!(display_key_for("primary-alt-s", false), "Ctrl+Alt+S");
    }
    #[test]
    fn diff_file_aliases_leave_the_other_bindings_alone() {
        let bindings = super::bindings().into_iter().collect::<Vec<_>>();
        for expected in [
            super::KeyBinding::new("shift-j", super::NextFile, Some("WorkbenchDiff")),
            super::KeyBinding::new("]", super::NextFile, Some("WorkbenchDiff")),
            super::KeyBinding::new("shift-k", super::PreviousFile, Some("WorkbenchDiff")),
            super::KeyBinding::new("[", super::PreviousFile, Some("WorkbenchDiff")),
        ] {
            let mut matches = bindings
                .iter()
                .filter(|b| b.keystrokes() == expected.keystrokes());
            let binding = matches.next().expect("file shortcut registered");
            assert_eq!(binding.action().name(), expected.action().name());
            assert_eq!(binding.predicate(), expected.predicate());
            assert!(matches.next().is_none(), "duplicate file shortcut");
        }
        for alias in [super::NEXT_FILE_ALIAS, super::PREVIOUS_FILE_ALIAS] {
            for (command, _, key) in COMMANDS {
                assert_ne!(alias, *key, "collision with {command:?}");
            }
            assert!(
                ![
                    "primary-+",
                    "?",
                    "alt-up",
                    "alt-down",
                    "j",
                    "k",
                    "primary-j"
                ]
                .contains(&alias)
            );
        }
    }
    #[test]
    fn reserved_chat_shortcut_is_not_bound() {
        assert!(COMMANDS.iter().all(|(_, _, key)| !key.ends_with("-j")));
    }
    #[test]
    fn tooltips_carry_the_bound_shortcut() {
        let files = super::tip("Toggle file tree", Command::Files);
        assert!(files.starts_with("Toggle file tree · "), "{files}");
        assert!(files.ends_with('B'), "{files}");
        assert_eq!(super::shortcut(Command::Theme), None);
        assert_eq!(
            super::tip("Toggle appearance", Command::Theme),
            "Toggle appearance"
        );
    }
    #[test]
    fn menu_bar_has_an_app_menu_first() {
        let menus = super::menus();
        assert_eq!(menus[0].name.as_ref(), "diffz");
        assert!(menus.iter().all(|m| !m.items.is_empty()));
    }
    #[test]
    fn every_bound_command_is_on_the_sheet_once() {
        for (command, label, key) in COMMANDS {
            if key.is_empty() {
                continue;
            }
            let count = sheet_commands().filter(|c| c == command).count();
            assert_eq!(count, 1, "{label} appears {count} times on the sheet");
        }
    }
    #[test]
    fn the_sheet_lists_no_unbound_command() {
        for command in sheet_commands() {
            assert!(super::shortcut(command).is_some(), "{command:?} has no key");
        }
    }
    #[test]
    fn sheet_key_text_comes_from_the_bindings() {
        for row in super::SHEET.iter().flat_map(|group| group.rows) {
            let super::SheetKeys::Run(commands) = row.keys else {
                continue;
            };
            let expected: Vec<String> = commands
                .iter()
                .map(|&c| super::shortcut(c).expect("bound"))
                .collect();
            assert_eq!(super::sheet_keys(row), expected, "{}", row.label);
        }
    }
    #[test]
    fn fixed_sheet_keys_carry_the_platform_modifier() {
        assert_eq!(super::fixed_key("", "Space"), "Space");
        assert_eq!(
            super::fixed_key("shift-", "↑"),
            if cfg!(target_os = "macos") {
                "⇧↑"
            } else {
                "Shift+↑"
            }
        );
    }
    fn sheet_commands() -> impl Iterator<Item = Command> {
        super::SHEET
            .iter()
            .flat_map(|group| group.rows)
            .filter_map(|row| match row.keys {
                super::SheetKeys::Run(commands) => Some(commands),
                super::SheetKeys::Fixed(_) => None,
            })
            .flatten()
            .copied()
    }
    #[test]
    fn action_names_are_unique() {
        let mut names = std::collections::HashSet::new();
        for (_, name, _) in COMMANDS {
            assert!(names.insert(name));
        }
    }
}
