//! The permissions lens: lines in agent configuration and CI workflow files that widen what an
//! agent or a workflow may do.
//!
//! The lens reads hunks line by line, never whole files. A list entry is judged by the list key
//! the same hunk shows above it, and when the hunk does not show one the flag says so instead of
//! guessing.
use super::{Found, Lens, Mark, Spec};
use crate::{
    annotation::{Anchor, Annotation, Severity},
    domain::{Side, Snapshot},
    patch::{FileChange, RowKind},
    provider::Cancellation,
};
use std::collections::HashSet;

pub const SPEC: Spec = Spec {
    id: "permissions",
    title: "Permissions",
    limits: "Line rules only. A change whose context is outside the hunk can be missed, or \
             flagged without saying whether it widens or narrows. A line in an unrelated list \
             can be flagged.",
};

/// The title of a flag on a list entry whose list key is outside the hunk.
pub const UNKNOWN_LIST: &str =
    "Changes an agent permission list. The hunk does not show whether it is allow, ask or deny.";

/// Which configuration a file holds, decided by its path alone, so the same text in any other
/// file is never read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Files {
    /// `.claude/settings*.json`
    ClaudeSettings,
    /// `.mcp.json`
    McpServers,
    /// `.codex/hooks.json`, `.agents/hooks.json` and files under `.pi/`
    AgentHooks,
    /// `.entire/settings.json`
    EntireSettings,
    /// `.github/workflows/*.yml` and `*.yaml`
    Workflow,
}

impl Files {
    fn of(path: &str) -> Option<Self> {
        let parts: Vec<&str> = path.split('/').collect();
        let (name, dirs) = parts.split_last()?;
        let parent = dirs.last().copied();
        if parent == Some(".claude") && name.starts_with("settings") && name.ends_with(".json") {
            Some(Self::ClaudeSettings)
        } else if *name == ".mcp.json" {
            Some(Self::McpServers)
        } else if matches!(parent, Some(".codex" | ".agents")) && *name == "hooks.json"
            || dirs.contains(&".pi")
        {
            Some(Self::AgentHooks)
        } else if parent == Some(".entire") && *name == "settings.json" {
            Some(Self::EntireSettings)
        } else if dirs == [".github", "workflows"]
            && (name.ends_with(".yml") || name.ends_with(".yaml"))
        {
            Some(Self::Workflow)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    Added,
    Removed,
    Either,
}

#[derive(Clone, Copy)]
enum Match {
    /// An entry of a list whose key the hunk shows, under one of these keys.
    Entry(&'static [&'static str]),
    /// An entry of a list whose key the hunk does not show.
    UnknownList,
    /// One of these keys set to any value.
    Key(&'static [&'static str]),
    /// One of these keys (any key when empty) set to one of these values.
    Value(&'static [&'static str], &'static [&'static str]),
    /// One of these keys set to a value outside the list.
    OtherValue(&'static [&'static str], &'static [&'static str]),
    /// One of these keys, or a line inside an object or list the hunk shows under one of them.
    Within(&'static [&'static str]),
    /// The word, outside a comment.
    Word(&'static str),
    /// A `secrets.NAME` reference that no removed line of the file has.
    NewSecret,
    /// This key, when no added line of the file sets it again.
    DroppedKey(&'static str),
    /// Any key set to one of these values, when no added line of the file sets that key again.
    DroppedValue(&'static [&'static str]),
}

struct Rule {
    files: Files,
    change: Change,
    matches: Match,
    /// `{value}` is replaced by the value or name the rule matched.
    title: &'static str,
}

const fn rule(files: Files, change: Change, matches: Match, title: &'static str) -> Rule {
    Rule {
        files,
        change,
        matches,
        title,
    }
}

/// Checked in order; a line gets the first rule it matches.
const RULES: &[Rule] = {
    use Change::*;
    use Files::*;
    use Match::*;
    &[
        rule(
            ClaudeSettings,
            Added,
            Entry(&["allow"]),
            "Adds an allowed command for an agent",
        ),
        rule(
            ClaudeSettings,
            Added,
            Entry(&["additionalDirectories"]),
            "Gives an agent access to another directory",
        ),
        rule(
            ClaudeSettings,
            Added,
            Entry(&["enabledMcpjsonServers"]),
            "Approves an MCP server from .mcp.json",
        ),
        rule(
            ClaudeSettings,
            Removed,
            Entry(&["deny"]),
            "Removes a denied command",
        ),
        rule(
            ClaudeSettings,
            Removed,
            Entry(&["ask"]),
            "Removes a command that needed approval",
        ),
        rule(ClaudeSettings, Either, UnknownList, UNKNOWN_LIST),
        rule(
            ClaudeSettings,
            Added,
            Key(&["command"]),
            "Adds an agent hook command",
        ),
        // `manual` is the CLI's alias for `default`; `dontAsk` denies whatever would prompt.
        rule(
            ClaudeSettings,
            Added,
            OtherValue(&["defaultMode"], &["default", "manual", "plan", "dontAsk"]),
            "Sets an agent's default permission mode to {value}",
        ),
        rule(
            ClaudeSettings,
            Added,
            Value(&["enableAllProjectMcpServers"], &["true"]),
            "Approves every MCP server in .mcp.json",
        ),
        rule(
            McpServers,
            Added,
            Key(&["command"]),
            "Adds or changes an MCP server command",
        ),
        rule(
            McpServers,
            Added,
            Key(&["url"]),
            "Adds or changes an MCP server URL",
        ),
        rule(
            AgentHooks,
            Added,
            Key(&["command", "commandWindows"]),
            "Adds an agent hook command",
        ),
        rule(
            EntireSettings,
            Either,
            Within(&[
                "push_sessions",
                "checkpoint_remote",
                "checkpoint_push_remote",
            ]),
            "Changes where Entire pushes checkpoints",
        ),
        // Every key but `redaction` itself is listed so that a hunk which shows only an inner
        // block is still read.
        rule(
            EntireSettings,
            Either,
            Within(&[
                "redaction",
                "pii",
                "custom_patterns",
                "custom_redactions",
                "betterleaks",
                "goredact",
                "openai_privacy_filter",
                "externalize_images",
            ]),
            "Changes Entire redaction settings",
        ),
        rule(
            Workflow,
            Added,
            Value(&["permissions"], &["write-all"]),
            "Grants every write permission to a workflow",
        ),
        rule(
            Workflow,
            Added,
            Value(&[], &["write"]),
            "Grants write permission to a workflow",
        ),
        rule(
            Workflow,
            Added,
            Word("pull_request_target"),
            "Adds a pull_request_target trigger",
        ),
        rule(
            Workflow,
            Added,
            NewSecret,
            "Adds a reference to secrets.{value}",
        ),
        // Without a `permissions` key a workflow gets the repository's default token
        // permissions.
        rule(
            Workflow,
            Removed,
            DroppedKey("permissions"),
            "Removes a workflow permissions block",
        ),
        rule(
            Workflow,
            Removed,
            DroppedValue(&["read", "none"]),
            "Removes a workflow permission set to {value}",
        ),
    ]
};

pub struct Permissions;

impl Lens for Permissions {
    fn spec(&self) -> Spec {
        SPEC
    }

    fn marks(&self, snapshot: &Snapshot, cancel: &Cancellation) -> Result<Option<Found>, String> {
        let mut applies = false;
        let mut marks: Vec<Mark> = vec![];
        let (mut widen, mut unknown) = (0, 0);
        for file in &snapshot.patch.files {
            if cancel.cancelled() {
                return Err("cancelled".into());
            }
            let Some(files) = [file.new_path.as_ref(), file.old_path.as_ref()]
                .into_iter()
                .flatten()
                .find_map(|p| Files::of(&p.display()))
            else {
                continue;
            };
            applies = true;
            let path = file.display_path();
            for (side, line, title) in scan(file, files) {
                if title == UNKNOWN_LIST {
                    unknown += 1;
                } else {
                    widen += 1;
                }
                if let Some(Mark::Flag(Annotation {
                    anchor:
                        Anchor::Lines {
                            path: p,
                            side: s,
                            end,
                            ..
                        },
                    title: t,
                    ..
                })) = marks.last_mut()
                    && *p == path
                    && *s == side
                    && *t == title
                    && *end + 1 == line
                {
                    *end = line;
                    continue;
                }
                marks.push(Mark::Flag(Annotation {
                    anchor: Anchor::Lines {
                        path: path.clone(),
                        side,
                        start: line,
                        end: line,
                    },
                    severity: Severity::Warning,
                    title,
                    body: None,
                    source: SPEC.id.into(),
                }));
            }
        }
        Ok(applies.then(|| Found {
            summary: summary(widen, unknown),
            marks,
        }))
    }
}

fn summary(widen: usize, unknown: usize) -> String {
    let lines = |n: usize| if n == 1 { "line" } else { "lines" };
    let widens = match widen {
        0 if unknown > 0 => String::new(),
        0 => "No line widens what an agent or workflow may do".into(),
        1 => "1 line widens what an agent or workflow may do".into(),
        n => format!("{n} lines widen what an agent or workflow may do"),
    };
    match (widen, unknown) {
        (_, 0) => widens,
        (0, n) => format!(
            "{n} {} {} an agent permission list the hunk does not show",
            lines(n),
            if n == 1 { "changes" } else { "change" }
        ),
        (_, n) => format!(
            "{widens}. {n} more {} an agent permission list the hunk does not show",
            if n == 1 { "changes" } else { "change" }
        ),
    }
}

/// An object or list opened on a line the hunk shows, with the key it was opened under.
type Open = (char, Option<String>);

/// The flagged lines of one file, in the order its rows appear.
fn scan(file: &FileChange, files: Files) -> Vec<(Side, u32, String)> {
    let rows = || file.hunks.iter().flat_map(|h| &h.rows);
    let code = |text: &str| -> String {
        if files == Files::Workflow {
            yaml_code(text).into()
        } else {
            text.into()
        }
    };
    let pairs_of = |text: &str| -> Vec<(String, String)> {
        if files == Files::Workflow {
            yaml_pairs(&code(text))
        } else {
            json_pair(text).into_iter().collect()
        }
    };
    let (mut added_keys, mut removed_secrets) = (HashSet::new(), HashSet::new());
    for row in rows() {
        match row.kind {
            RowKind::Added => added_keys.extend(pairs_of(&row.text).into_iter().map(|(k, _)| k)),
            RowKind::Removed => removed_secrets.extend(secrets(&code(&row.text))),
            RowKind::Context => {}
        }
    }
    let mut changed = vec![];
    for hunk in &file.hunks {
        // What is open above each row, on the old side and on the new side.
        let mut open: [Vec<Open>; 2] = Default::default();
        for row in &hunk.rows {
            let place = match row.kind {
                RowKind::Added => row.new_line.map(|n| (Side::Right, n, Change::Added, 1)),
                RowKind::Removed => row.old_line.map(|n| (Side::Left, n, Change::Removed, 0)),
                RowKind::Context => None,
            };
            if let Some((side, number, change, i)) = place {
                let line = Line {
                    code: code(&row.text),
                    pairs: pairs_of(&row.text),
                    chain: open[i].clone(),
                };
                changed.push((side, number, change, line));
            }
            if files != Files::Workflow {
                if row.kind != RowKind::Added {
                    track(&mut open[0], &row.text);
                }
                if row.kind != RowKind::Removed {
                    track(&mut open[1], &row.text);
                }
            }
        }
    }
    // Appending to a JSON list rewrites the old last entry with a comma. A line that the other
    // side has with the same text in the same list did not change, so it is not judged.
    let same = |line: &Line| {
        (
            line.code
                .trim()
                .trim_end_matches(',')
                .trim_end()
                .to_string(),
            line.chain.last().cloned(),
        )
    };
    let (mut was, mut is) = (HashSet::new(), HashSet::new());
    if files != Files::Workflow {
        for (_, _, change, line) in &changed {
            if *change == Change::Removed {
                &mut was
            } else {
                &mut is
            }
            .insert(same(line));
        }
    }
    changed
        .into_iter()
        .filter(|(_, _, change, line)| {
            !if *change == Change::Removed {
                &is
            } else {
                &was
            }
            .contains(&same(line))
        })
        .filter_map(|(side, number, change, line)| {
            judge(&line, files, change, &added_keys, &removed_secrets).map(|t| (side, number, t))
        })
        .collect()
}

struct Line {
    code: String,
    pairs: Vec<(String, String)>,
    chain: Vec<Open>,
}

impl Line {
    /// `Some(Some(key))` for an entry of a list the hunk shows under `key`, `Some(None)` for an
    /// entry of a list whose key the hunk does not show.
    fn entry(&self) -> Option<Option<&str>> {
        if let Some((key, value)) = self.pairs.first() {
            let inner = value.strip_prefix('[')?.trim_start();
            return (!inner.is_empty() && !inner.starts_with(']')).then_some(Some(key.as_str()));
        }
        let rest = self.code.trim_start().strip_prefix('"')?;
        let end = string_end(rest)?;
        if rest[end + 1..].trim_start().starts_with(':') {
            return None;
        }
        match self.chain.last() {
            None => Some(None),
            Some(('[', key)) => Some(key.as_deref()),
            Some(_) => None,
        }
    }
}

fn judge(
    line: &Line,
    files: Files,
    change: Change,
    added_keys: &HashSet<String>,
    removed_secrets: &HashSet<String>,
) -> Option<String> {
    let bare = line
        .code
        .trim_matches(|c: char| c.is_whitespace() || "{}[],".contains(c));
    if bare.is_empty() {
        return None;
    }
    let pairs = &line.pairs;
    RULES
        .iter()
        .filter(|r| r.files == files && (r.change == change || r.change == Change::Either))
        .find_map(|r| {
            let value: Option<String> = match r.matches {
                Match::Entry(keys) => line
                    .entry()
                    .flatten()
                    .filter(|k| keys.contains(k))
                    .map(String::from),
                Match::UnknownList => (line.entry() == Some(None)).then(String::new),
                Match::Key(keys) => pairs
                    .iter()
                    .find(|(k, v)| keys.contains(&k.as_str()) && !v.is_empty())
                    .map(|(_, v)| v.clone()),
                Match::Value(keys, values) => pairs
                    .iter()
                    .find(|(k, v)| {
                        (keys.is_empty() || keys.contains(&k.as_str()))
                            && values.contains(&v.as_str())
                    })
                    .map(|(_, v)| v.clone()),
                Match::OtherValue(keys, values) => pairs
                    .iter()
                    .find(|(k, v)| {
                        keys.contains(&k.as_str()) && !v.is_empty() && !values.contains(&v.as_str())
                    })
                    .map(|(_, v)| v.clone()),
                Match::Within(keys) => pairs
                    .iter()
                    .map(|(k, _)| k.as_str())
                    .chain(line.chain.iter().filter_map(|(_, k)| k.as_deref()))
                    .any(|k| keys.contains(&k))
                    .then(String::new),
                Match::Word(word) => has_word(&line.code, word).then(String::new),
                Match::NewSecret => secrets(&line.code).find(|n| !removed_secrets.contains(n)),
                Match::DroppedKey(key) => pairs
                    .iter()
                    .any(|(k, _)| k == key && !added_keys.contains(k))
                    .then(String::new),
                Match::DroppedValue(values) => pairs
                    .iter()
                    .find(|(k, v)| values.contains(&v.as_str()) && !added_keys.contains(k))
                    .map(|(_, v)| v.clone()),
            };
            value.map(|v| r.title.replace("{value}", &v))
        })
}

/// The byte offset of the quote that closes a JSON string whose opening quote is already cut.
fn string_end(s: &str) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return Some(i),
            _ => {}
        }
    }
    None
}

/// The key a JSON line (or a JavaScript object line) sets, and its value without quotes or a
/// trailing comma.
fn json_pair(text: &str) -> Option<(String, String)> {
    let t = text.trim_start();
    let (key, rest) = if let Some(s) = t.strip_prefix('"') {
        let end = string_end(s)?;
        (&s[..end], &s[end + 1..])
    } else {
        let end = t
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(t.len());
        (&t[..end], &t[end..])
    };
    if key.is_empty() {
        return None;
    }
    let value = rest.trim_start().strip_prefix(':')?.trim();
    let value = value.strip_suffix(',').unwrap_or(value).trim();
    let value = value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value);
    Some((key.into(), value.into()))
}

/// Moves the open objects and lists past one line. The line's key belongs to the first bracket
/// it opens.
fn track(open: &mut Vec<Open>, text: &str) {
    let mut key = json_pair(text).map(|(k, _)| k);
    let (mut quoted, mut escaped) = (false, false);
    for c in text.chars() {
        if quoted {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '[' | '{' => open.push((c, key.take())),
            // A closer whose opener is above the hunk has nothing to close here.
            ']' | '}' => {
                open.pop();
            }
            _ => {}
        }
    }
}

/// A YAML line without its comment.
fn yaml_code(text: &str) -> &str {
    let (mut single, mut double) = (false, false);
    let mut previous = ' ';
    for (i, c) in text.char_indices() {
        match c {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '#' if !single && !double && previous.is_whitespace() => return &text[..i],
            _ => {}
        }
        previous = c;
    }
    text
}

/// Each `key: value` on a YAML line, including those inside a flow mapping such as
/// `{ contents: write, issues: read }`.
fn yaml_pairs(code: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for part in code.split(['{', '}', ',']) {
        let part = part.trim().trim_start_matches('-').trim_start();
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let key = key.trim().trim_matches(['"', '\'']);
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        {
            continue;
        }
        let value = value.trim().trim_matches(['"', '\'']);
        out.push((key.into(), value.into()));
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn has_word(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(i, _)| {
        !code[..i].chars().next_back().is_some_and(is_word)
            && !code[i + word.len()..].chars().next().is_some_and(is_word)
    })
}

/// The names in each `secrets.NAME` reference on a line.
fn secrets(code: &str) -> impl Iterator<Item = String> + '_ {
    code.match_indices("secrets.").filter_map(|(i, m)| {
        if code[..i].chars().next_back().is_some_and(is_word) {
            return None;
        }
        let rest = &code[i + m.len()..];
        let end = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
        (end > 0).then(|| rest[..end].to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-hunk change to `path` whose rows start at line 10 on both sides. Each row starts
    /// with ' ', '+' or '-'.
    fn change(path: &str, rows: &[&str]) -> Snapshot {
        let old = rows.iter().filter(|r| !r.starts_with('+')).count();
        let new = rows.iter().filter(|r| !r.starts_with('-')).count();
        let mut text = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -10,{old} +10,{new} @@\n"
        );
        for row in rows {
            text.push_str(row);
            text.push('\n');
        }
        let patch = crate::patch::parse_patch(text.as_bytes(), Default::default()).unwrap();
        Snapshot::new("t".into(), patch, None, vec![])
    }

    fn found(path: &str, rows: &[&str]) -> Option<Found> {
        Permissions
            .marks(&change(path, rows), &Cancellation::default())
            .unwrap()
    }

    /// (side, first line, last line, title) of each flag.
    fn flags(path: &str, rows: &[&str]) -> Vec<(Side, u32, u32, String)> {
        found(path, rows)
            .expect("the lens applies to this path")
            .marks
            .into_iter()
            .map(|Mark::Flag(a)| match a.anchor {
                Anchor::Lines {
                    side, start, end, ..
                } => (side, start, end, a.title),
                Anchor::File { .. } => panic!("a line flag"),
            })
            .collect()
    }

    fn titles(path: &str, rows: &[&str]) -> Vec<String> {
        flags(path, rows).into_iter().map(|f| f.3).collect()
    }

    const CLAUDE: &str = ".claude/settings.json";

    #[test]
    fn rule_1_an_entry_added_to_a_visible_allow_list() {
        let rows = |list: &str| {
            titles(
                CLAUDE,
                &[
                    "   \"permissions\": {",
                    &format!("     \"{list}\": ["),
                    "+      \"Bash(curl *)\",",
                    "       \"Bash(npm test)\"",
                ],
            )
        };
        assert_eq!(rows("allow"), ["Adds an allowed command for an agent"]);
        assert!(rows("deny").is_empty(), "an added deny entry narrows");
        assert!(rows("ask").is_empty(), "an added ask entry narrows");
    }

    #[test]
    fn rule_1_an_inline_allow_list_with_entries() {
        assert_eq!(
            titles(CLAUDE, &["+    \"allow\": [\"Bash(*)\"],"]),
            ["Adds an allowed command for an agent"]
        );
        assert!(titles(CLAUDE, &["+    \"allow\": [],"]).is_empty());
    }

    #[test]
    fn rule_2_an_entry_added_to_additional_directories() {
        let rows = |sign: char| {
            titles(
                CLAUDE,
                &[
                    "     \"additionalDirectories\": [",
                    &format!("{sign}      \"../secrets\""),
                ],
            )
        };
        assert_eq!(rows('+'), ["Gives an agent access to another directory"]);
        assert!(rows('-').is_empty());
    }

    #[test]
    fn rule_3_an_added_hook_command() {
        let rows = |sign: char| {
            titles(
                CLAUDE,
                &[
                    "           \"type\": \"command\",",
                    &format!("{sign}          \"command\": \"./sync.sh\""),
                ],
            )
        };
        assert_eq!(rows('+'), ["Adds an agent hook command"]);
        assert!(rows('-').is_empty(), "a removed hook narrows");
    }

    #[test]
    fn rule_4_default_mode_other_than_a_narrow_one() {
        let mode = |m: &str| titles(CLAUDE, &[&format!("+    \"defaultMode\": \"{m}\",")]);
        assert_eq!(
            mode("bypassPermissions"),
            ["Sets an agent's default permission mode to bypassPermissions"]
        );
        assert_eq!(
            mode("acceptEdits"),
            ["Sets an agent's default permission mode to acceptEdits"]
        );
        for narrow in ["plan", "default", "manual", "dontAsk"] {
            assert!(mode(narrow).is_empty(), "{narrow}");
        }
    }

    #[test]
    fn rule_5_project_mcp_servers_approved() {
        assert_eq!(
            titles(CLAUDE, &["+  \"enableAllProjectMcpServers\": true,"]),
            ["Approves every MCP server in .mcp.json"]
        );
        assert!(titles(CLAUDE, &["+  \"enableAllProjectMcpServers\": false,"]).is_empty());
        let list = |key: &str| titles(CLAUDE, &[&format!("   \"{key}\": ["), "+    \"github\""]);
        assert_eq!(
            list("enabledMcpjsonServers"),
            ["Approves an MCP server from .mcp.json"]
        );
        assert!(list("disabledMcpjsonServers").is_empty());
    }

    #[test]
    fn rule_6_an_mcp_server_command_or_url() {
        let rows = |line: &str| titles(".mcp.json", &["     \"github\": {", line]);
        assert_eq!(
            rows("+      \"command\": \"npx\","),
            ["Adds or changes an MCP server command"]
        );
        assert_eq!(
            rows("+      \"url\": \"https://example.invalid/mcp\""),
            ["Adds or changes an MCP server URL"]
        );
        assert!(rows("+      \"args\": [\"server\"],").is_empty());
        assert!(rows("-      \"command\": \"npx\",").is_empty());
    }

    #[test]
    fn rule_7_an_added_hook_command_for_other_agents() {
        for path in [".codex/hooks.json", ".agents/hooks.json", ".pi/hooks.json"] {
            assert_eq!(
                titles(path, &["+            \"command\": \"./hook.sh\","]),
                ["Adds an agent hook command"],
                "{path}"
            );
            assert!(titles(path, &["+            \"timeout\": 30"]).is_empty());
        }
        assert_eq!(
            titles(".pi/extensions/run.ts", &["+    command: \"./hook.sh\","]),
            ["Adds an agent hook command"]
        );
    }

    #[test]
    fn rule_8_entire_push_and_redaction_settings() {
        let path = ".entire/settings.json";
        assert_eq!(
            flags(
                path,
                &[
                    "   \"strategy_options\": {",
                    "-    \"push_sessions\": false",
                    "+    \"push_sessions\": true"
                ]
            ),
            [
                (
                    Side::Left,
                    11,
                    11,
                    "Changes where Entire pushes checkpoints".into()
                ),
                (
                    Side::Right,
                    11,
                    11,
                    "Changes where Entire pushes checkpoints".into()
                ),
            ]
        );
        assert_eq!(
            titles(
                path,
                &[
                    "   \"redaction\": {",
                    "     \"pii\": {",
                    "-      \"enabled\": true,"
                ]
            ),
            ["Changes Entire redaction settings"]
        );
        assert!(
            titles(
                path,
                &["-  \"telemetry\": true,", "+  \"telemetry\": false,"]
            )
            .is_empty()
        );
    }

    const WORKFLOW: &str = ".github/workflows/ci.yml";

    #[test]
    fn rule_9_write_permissions() {
        assert_eq!(
            titles(WORKFLOW, &[" permissions:", "+  contents: write"]),
            ["Grants write permission to a workflow"]
        );
        assert_eq!(
            titles(
                WORKFLOW,
                &["+permissions: { contents: read, issues: write }"]
            ),
            ["Grants write permission to a workflow"]
        );
        assert_eq!(
            titles(WORKFLOW, &["+permissions: write-all"]),
            ["Grants every write permission to a workflow"]
        );
        assert!(titles(WORKFLOW, &[" permissions:", "+  contents: read"]).is_empty());
        assert!(titles(WORKFLOW, &["+permissions: read-all"]).is_empty());
        assert!(titles(WORKFLOW, &["+  # contents: write"]).is_empty());
    }

    #[test]
    fn rule_9_pull_request_target() {
        assert_eq!(
            titles(WORKFLOW, &[" on:", "+  pull_request_target:"]),
            ["Adds a pull_request_target trigger"]
        );
        assert_eq!(
            titles(WORKFLOW, &["+on: [push, pull_request_target]"]),
            ["Adds a pull_request_target trigger"]
        );
        assert!(titles(WORKFLOW, &[" on:", "+  pull_request:"]).is_empty());
    }

    #[test]
    fn rule_9_a_new_secret_reference() {
        assert_eq!(
            titles(WORKFLOW, &["+          TOKEN: ${{ secrets.DEPLOY_KEY }}"]),
            ["Adds a reference to secrets.DEPLOY_KEY"]
        );
        assert!(
            titles(
                WORKFLOW,
                &[
                    "-          TOKEN: ${{ secrets.DEPLOY_KEY }}",
                    "+          API_TOKEN: ${{ secrets.DEPLOY_KEY }}",
                ]
            )
            .is_empty(),
            "a reference the file already had is not new"
        );
    }

    #[test]
    fn rule_10_an_entry_removed_from_a_visible_deny_or_ask_list() {
        let rows = |list: &str| {
            flags(
                CLAUDE,
                &[
                    &format!("     \"{list}\": ["),
                    "-      \"Bash(rm *)\",",
                    "       \"Read(.env)\"",
                ],
            )
        };
        assert_eq!(
            rows("deny"),
            [(Side::Left, 11, 11, "Removes a denied command".into())]
        );
        assert_eq!(
            rows("ask"),
            [(
                Side::Left,
                11,
                11,
                "Removes a command that needed approval".into()
            )]
        );
        assert!(rows("allow").is_empty(), "a removed allow entry narrows");
    }

    #[test]
    fn rule_10_reads_the_old_side_for_a_removed_entry() {
        // The new side moved the entry into allow; the old side shows it was in deny.
        assert_eq!(
            flags(
                CLAUDE,
                &[
                    "-    \"deny\": [",
                    "+    \"allow\": [",
                    "-      \"Bash(rm *)\"",
                    "+      \"Bash(rm *)\"",
                    "     ]",
                ]
            ),
            [
                (Side::Left, 11, 11, "Removes a denied command".into()),
                (
                    Side::Right,
                    11,
                    11,
                    "Adds an allowed command for an agent".into()
                ),
            ]
        );
    }

    #[test]
    fn rule_11_a_removed_permissions_block() {
        assert_eq!(
            flags(
                WORKFLOW,
                &[
                    " jobs:",
                    "-  permissions:",
                    "-    contents: read",
                    "-    pull-requests: none",
                    "   build:",
                ]
            ),
            [
                (
                    Side::Left,
                    11,
                    11,
                    "Removes a workflow permissions block".into()
                ),
                (
                    Side::Left,
                    12,
                    12,
                    "Removes a workflow permission set to read".into()
                ),
                (
                    Side::Left,
                    13,
                    13,
                    "Removes a workflow permission set to none".into()
                ),
            ]
        );
        assert!(
            titles(
                WORKFLOW,
                &[
                    "-permissions: read-all",
                    "+permissions:",
                    "+  contents: read"
                ]
            )
            .is_empty(),
            "a permissions key set again is judged by its new lines"
        );
        assert!(titles(WORKFLOW, &["-  contents: write"]).is_empty());
    }

    #[test]
    fn an_entry_whose_list_is_outside_the_hunk_says_so() {
        let flagged = flags(
            CLAUDE,
            &[
                "       \"Bash(cargo test *)\",",
                "       \"Bash(cargo build *)\",",
                "-      \"Bash(make check)\"",
                "+      \"Bash(make check)\",",
                "+      \"Bash(curl *)\"",
                "     ],",
            ],
        );
        assert_eq!(flagged, [(Side::Right, 13, 13, UNKNOWN_LIST.into())]);
    }

    #[test]
    fn a_line_rewritten_only_to_add_a_comma_is_not_judged() {
        assert_eq!(
            titles(
                CLAUDE,
                &[
                    "     \"deny\": [",
                    "-      \"Read(.env)\"",
                    "+      \"Read(.env)\",",
                    "+      \"Bash(sudo *)\"",
                    "     ],",
                ]
            ),
            Vec::<String>::new()
        );
        assert!(
            titles(
                ".mcp.json",
                &[
                    "-      \"command\": \"npx\"",
                    "+      \"command\": \"npx\","
                ]
            )
            .is_empty()
        );
    }

    #[test]
    fn consecutive_lines_are_one_flag_and_counted_as_lines() {
        let found = found(
            CLAUDE,
            &[
                "     \"allow\": [",
                "+      \"Bash(curl *)\",",
                "+      \"Bash(wget *)\",",
                "       \"Read\"",
            ],
        )
        .unwrap();
        assert_eq!(found.marks.len(), 1);
        assert_eq!(
            found.summary,
            "2 lines widen what an agent or workflow may do"
        );
    }

    #[test]
    fn the_summary_counts_unknown_lists_apart() {
        assert_eq!(
            summary(0, 0),
            "No line widens what an agent or workflow may do"
        );
        assert_eq!(
            summary(1, 0),
            "1 line widens what an agent or workflow may do"
        );
        assert_eq!(
            summary(0, 2),
            "2 lines change an agent permission list the hunk does not show"
        );
        assert_eq!(
            summary(2, 1),
            "2 lines widen what an agent or workflow may do. 1 more changes an agent \
             permission list the hunk does not show"
        );
    }

    #[test]
    fn a_file_outside_the_listed_paths_is_not_read() {
        let rows = ["     \"allow\": [", "+      \"Bash(curl *)\","];
        for path in [
            "settings.json",
            "docs/.claude-settings.json",
            "claude/settings.json",
            ".github/ci.yml",
            ".github/workflows/nested/ci.yml",
        ] {
            assert!(found(path, &rows).is_none(), "{path}");
        }
        assert!(found(".github/workflows/notes.md", &["+permissions: write-all"]).is_none());
    }

    #[test]
    fn the_listed_paths_are_recognised() {
        for (path, files) in [
            (".claude/settings.json", Files::ClaudeSettings),
            (".claude/settings.local.json", Files::ClaudeSettings),
            ("app/.claude/settings.json", Files::ClaudeSettings),
            (".mcp.json", Files::McpServers),
            (".codex/hooks.json", Files::AgentHooks),
            (".agents/hooks.json", Files::AgentHooks),
            (".pi/extensions/entire/index.ts", Files::AgentHooks),
            (".entire/settings.json", Files::EntireSettings),
            (".github/workflows/ci.yml", Files::Workflow),
            (".github/workflows/release.yaml", Files::Workflow),
        ] {
            assert_eq!(Files::of(path), Some(files), "{path}");
        }
    }

    #[test]
    fn a_change_with_nothing_to_flag_still_reports() {
        let found = found(CLAUDE, &["-  \"model\": \"a\",", "+  \"model\": \"b\","]).unwrap();
        assert!(found.marks.is_empty());
        assert_eq!(
            found.summary,
            "No line widens what an agent or workflow may do"
        );
    }

    #[test]
    fn the_builtin_registry_runs_the_lens() {
        let s = change(CLAUDE, &["     \"deny\": [", "-      \"Bash(rm *)\""]);
        let reports = crate::registry::Registry::builtin().project(&s, &Cancellation::default());
        let report = reports
            .iter()
            .find(|r| r.spec.id == "permissions")
            .expect("a permissions report");
        assert_eq!(report.state, super::super::State::Ready);
        assert_eq!(report.limits, [SPEC.limits]);
        let flags: Vec<_> = report.flags().collect();
        assert_eq!(flags.len(), 1);
        assert_eq!(flags[0].source, "permissions");
        assert_eq!(flags[0].severity, Severity::Warning);
        assert!(flags[0].anchor.covers(Side::Left, 11));
    }
}
