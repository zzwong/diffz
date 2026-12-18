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
    /// This event as a key, as an item of a list, or on an `on` line; not, for example, in an
    /// `if` condition that compares against it.
    Trigger(&'static str),
    /// A `secrets.NAME` reference that no removed line of the file has.
    NewSecret,
    /// This key, when no added line of the hunk sets it again under the same YAML keys.
    DroppedKey(&'static str),
    /// Any key set to one of these values, when no added line of the hunk sets that key again
    /// under the same YAML keys.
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
            Trigger("pull_request_target"),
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
            // Annotations match files by display_path() (annotation::in_snapshot, the lens
            // results list and the viewport markers), which is the new path for a renamed file.
            // Keep that path on both sides; side_path() is for reading source blobs.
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
            "{widens}. {n} more {} {} an agent permission list the hunk does not show",
            lines(n),
            if n == 1 { "changes" } else { "change" }
        ),
    }
}

/// An object or list opened on a line the hunk shows.
#[derive(Clone)]
struct Open {
    bracket: char,
    /// The key it was opened under.
    key: Option<String>,
    /// Built from the keys of the objects and lists around it, or from the row that opened it
    /// when it has no key, so that the old and the new side give one list the same name.
    id: String,
}

/// The objects and lists open above a row, on one side of a hunk.
#[derive(Clone, Default)]
struct Opens {
    stack: Vec<Open>,
    /// Closers whose opener is above the hunk. Each one leaves an object or list the hunk does
    /// not show, so the lines after it are in a different one.
    above: usize,
}

impl Opens {
    /// The name of the innermost open object or list.
    fn here(&self) -> String {
        self.stack
            .last()
            .map_or_else(|| format!("^{}", self.above), |o| o.id.clone())
    }

    /// Moves past one line. The line's key belongs to the first bracket it opens.
    fn track(&mut self, text: &str, row: usize) {
        let mut key = json_pair(text).map(|(k, _)| k);
        for (_, c) in outside_strings(text) {
            match c {
                '[' | '{' => {
                    let key = key.take();
                    let name = key.clone().unwrap_or_else(|| format!("#{row}"));
                    // A line break cannot occur in a key, so it separates names unambiguously.
                    let id = format!("{}\n{name}", self.here());
                    self.stack.push(Open {
                        bracket: c,
                        key,
                        id,
                    });
                }
                ']' | '}' => self.above += usize::from(self.stack.pop().is_none()),
                _ => {}
            }
        }
    }
}

/// The YAML keys above a row, on one side of a hunk, with their indentation.
#[derive(Clone, Default)]
struct Place(Vec<(usize, String)>);

impl Place {
    /// Moves past one line and returns the keys above it.
    fn track(&mut self, code: &str) -> Vec<String> {
        let rest = code.trim_start();
        if rest.is_empty() {
            return self.0.iter().map(|(_, k)| k.clone()).collect();
        }
        let indent = code.len() - rest.len();
        self.0.retain(|(i, _)| *i < indent);
        let above = self.0.iter().map(|(_, k)| k.clone()).collect();
        let body = rest.strip_prefix("- ").map(str::trim_start).unwrap_or(rest);
        if let Some((key, value)) = body.split_once(':')
            && (value.is_empty() || value.starts_with(' '))
        {
            let key = key.trim().trim_matches(['"', '\'']);
            if !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            {
                self.0.push((code.len() - body.len(), key.into()));
            }
        }
        above
    }
}

/// One added or removed row.
struct Line {
    side: Side,
    number: u32,
    change: Change,
    hunk: usize,
    code: String,
    /// The key the line starts with, and its value.
    lead: Option<(String, String)>,
    /// Every key on the line with its value, including those of an object written on the line.
    pairs: Vec<(String, String)>,
    /// JSON only: the objects and lists open above the line.
    chain: Vec<Open>,
    /// YAML only: the keys above the line.
    place: Vec<String>,
    /// JSON only: the name of the list or object the line's items belong to, and the items:
    /// the entries of a list written on the line, or else the line without a trailing comma.
    list: String,
    /// JSON only: the innermost object or list open above the line.
    scope: String,
    items: Vec<String>,
}

impl Line {
    /// Whether this line writes a list inline, as in `"allow": ["Bash(*)"]`.
    fn is_inline_list(&self) -> bool {
        self.lead
            .as_ref()
            .is_some_and(|(_, value)| value.trim_start().starts_with('['))
    }

    /// `Some(Some(key))` for an entry of a list the hunk shows under `key`, `Some(None)` for an
    /// entry of a list whose key the hunk does not show.
    fn entry(&self) -> Option<Option<&str>> {
        if let Some((key, value)) = &self.lead {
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
            Some(Open {
                bracket: '[', key, ..
            }) => Some(key.as_deref()),
            Some(_) => None,
        }
    }

    /// Each key with the YAML keys above it. Keys after the first sit in a flow mapping under
    /// the first.
    fn placed(&self) -> impl Iterator<Item = (Vec<String>, &str, &str)> {
        self.pairs.iter().enumerate().map(|(i, (k, v))| {
            let mut place = self.place.clone();
            if i > 0 {
                place.push(self.pairs[0].0.clone());
            }
            (place, k.as_str(), v.as_str())
        })
    }
}

/// A key set by an added YAML line: its hunk, the keys above it and the key.
type SetAgain = HashSet<(usize, Vec<String>, String)>;

/// Every changed row of one file with the JSON or YAML context around it, plus the YAML
/// bookkeeping `judge` needs.
fn collect_lines(file: &FileChange, files: Files) -> (Vec<Line>, SetAgain, HashSet<String>) {
    let yaml = files == Files::Workflow;
    let (mut set_again, mut removed_secrets) = (SetAgain::new(), HashSet::new());
    let mut changed = vec![];
    for (h, hunk) in file.hunks.iter().enumerate() {
        // Index 0 is the old side and 1 the new side.
        let mut opens: [Opens; 2] = Default::default();
        let mut places: [Place; 2] = Default::default();
        for (r, row) in hunk.rows.iter().enumerate() {
            let code = if yaml {
                yaml_code(row.text())
            } else {
                row.text()
            };
            let (sides, place) = match row.kind {
                RowKind::Removed => (
                    0..1,
                    row.old_line().map(|n| (Side::Left, n, Change::Removed)),
                ),
                RowKind::Added => (
                    1..2,
                    row.new_line().map(|n| (Side::Right, n, Change::Added)),
                ),
                RowKind::Context => (0..2, None),
            };
            let (mut above, mut chain, mut here) = (vec![], vec![], String::new());
            for i in sides {
                if yaml {
                    above = places[i].track(code);
                } else {
                    chain = opens[i].stack.clone();
                    here = opens[i].here();
                    opens[i].track(row.text(), r);
                }
            }
            let Some((side, number, change)) = place else {
                continue;
            };
            let (lead, pairs) = if yaml {
                let pairs = yaml_pairs(code);
                (pairs.first().cloned(), pairs)
            } else {
                (json_pair(code), json_pairs(code))
            };
            let scope = here;
            let (list, items) = match lead
                .as_ref()
                .and_then(|(k, v)| Some((k, inline_entries(v)?)))
            {
                Some((key, entries)) if !entries.is_empty() => (format!("{scope}\n{key}"), entries),
                _ => (
                    scope.clone(),
                    vec![code.trim().trim_end_matches(',').trim_end().into()],
                ),
            };
            let line = Line {
                side,
                number,
                change,
                hunk: h,
                code: code.into(),
                lead,
                pairs,
                chain,
                place: above,
                list,
                scope,
                items,
            };
            if change == Change::Added {
                set_again.extend(line.placed().map(|(p, k, _)| (h, p, k.to_string())));
            } else {
                removed_secrets.extend(secrets(code));
            }
            changed.push(line);
        }
    }
    (changed, set_again, removed_secrets)
}

/// The flagged lines of one file, in the order its rows appear.
fn scan(file: &FileChange, files: Files) -> Vec<(Side, u32, String)> {
    let yaml = files == Files::Workflow;
    let (changed, set_again, removed_secrets) = collect_lines(file, files);
    // A JSON line is judged only on the items the other side of its hunk lacks in the same list
    // or object. Appending to a list rewrites the old last entry with a comma, and adding an
    // entry to a list written on one line rewrites the whole line.
    let mut has: [HashSet<(usize, &str, &str)>; 2] = Default::default();
    if !yaml {
        for line in &changed {
            let i = usize::from(line.change == Change::Added);
            for item in &line.items {
                has[i].insert((line.hunk, line.list.as_str(), item.as_str()));
            }
        }
    }
    changed
        .iter()
        .filter(|line| {
            let other = &has[usize::from(line.change == Change::Removed)];
            yaml || line
                .items
                .iter()
                .any(|item| !other.contains(&(line.hunk, line.list.as_str(), item.as_str())))
        })
        .filter_map(|line| {
            judge(line, files, &set_again, &removed_secrets).map(|t| (line.side, line.number, t))
        })
        .collect()
}

fn judge(
    line: &Line,
    files: Files,
    set_again: &SetAgain,
    removed_secrets: &HashSet<String>,
) -> Option<String> {
    let bare = line
        .code
        .trim_matches(|c: char| c.is_whitespace() || "{}[],".contains(c));
    if bare.is_empty() {
        return None;
    }
    let pairs = &line.pairs;
    let dropped = |k: &str, place: Vec<String>| !set_again.contains(&(line.hunk, place, k.into()));
    RULES
        .iter()
        .filter(|r| r.files == files && (r.change == line.change || r.change == Change::Either))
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
                    .chain(line.chain.iter().filter_map(|o| o.key.as_deref()))
                    .any(|k| keys.contains(&k))
                    .then(String::new),
                Match::Trigger(event) => (has_word(&line.code, event)
                    && line
                        .lead
                        .as_ref()
                        .is_none_or(|(k, _)| k == "on" || k == event))
                .then(String::new),
                Match::NewSecret => secrets(&line.code).find(|n| !removed_secrets.contains(n)),
                Match::DroppedKey(key) => line
                    .placed()
                    .any(|(place, k, _)| k == key && dropped(k, place))
                    .then(String::new),
                Match::DroppedValue(values) => line
                    .placed()
                    .find(|(place, k, v)| values.contains(v) && dropped(k, place.clone()))
                    .map(|(_, _, v)| v.into()),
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

/// The characters of a JSON line outside its strings, with their byte offsets.
fn outside_strings(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let (mut quoted, mut escaped) = (false, false);
    text.char_indices().filter(move |&(_, c)| {
        if quoted {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
            false
        } else {
            quoted = c == '"';
            !quoted
        }
    })
}

/// The key a JSON line (or a JavaScript object line) starts with, and its value without quotes
/// or a trailing comma.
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

/// Every key on a JSON line with its value: the key the line starts with, then each quoted key
/// after it, as in an object written on one line.
fn json_pairs(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<_> = json_pair(text).into_iter().collect();
    let t = text.trim_start();
    let mut rest = t
        .strip_prefix('"')
        .and_then(|s| Some(&s[string_end(s)? + 1..]))
        .unwrap_or(t);
    while let Some(start) = rest.find('"') {
        let s = &rest[start + 1..];
        let Some(end) = string_end(s) else {
            break;
        };
        rest = &s[end + 1..];
        if let Some(value) = rest.trim_start().strip_prefix(':') {
            out.push((s[..end].into(), json_value(value.trim_start())));
        }
    }
    out
}

/// The JSON value at the start of `v`: a string's text, a list or object as written, or a bare
/// word.
fn json_value(v: &str) -> String {
    if let Some(s) = v.strip_prefix('"') {
        return s[..string_end(s).unwrap_or(s.len())].into();
    }
    if v.starts_with(['[', '{']) {
        let mut depth = 0;
        for (i, c) in outside_strings(v) {
            match c {
                '[' | '{' => depth += 1,
                ']' | '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return v[..=i].into();
                    }
                }
                _ => {}
            }
        }
        return v.into();
    }
    v[..v.find([',', '}', ']']).unwrap_or(v.len())]
        .trim()
        .into()
}

/// The entries of a list written on one line, from the value of its key, or `None` when the
/// value is not a list.
fn inline_entries(value: &str) -> Option<Vec<String>> {
    let inner = value.strip_prefix('[')?;
    let (mut entries, mut start, mut end, mut depth) = (vec![], 0, inner.len(), 0);
    for (i, c) in outside_strings(inner) {
        match c {
            '[' | '{' => depth += 1,
            ']' | '}' if depth == 0 => {
                end = i;
                break;
            }
            ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                entries.push(inner[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    entries.push(inner[start..end].trim().to_string());
    entries.retain(|e| !e.is_empty());
    Some(entries)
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

/// What happened to one permission resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessKind {
    Added,
    Removed,
    Changed,
}

/// A structured permission change for a flagged permission line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessFact {
    pub resource: String,
    pub kind: AccessKind,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// The structured permission change behind `(side, line)`.
///
/// Workflow `permissions:` entries match by exact resource key and indent within the same
/// visible header. In `.claude/settings*.json`, entries under a visible `allow`, `deny`, `ask`,
/// `additionalDirectories` or `enabledMcpjsonServers` list match by their command or tool
/// pattern, and the same pattern moving between `allow`, `deny` and `ask` is `Changed`. Other
/// recognised agent settings match by key within the same visible object. A key or entry with
/// no counterpart on the other side is `Added` or `Removed`.
///
/// Ambiguous input — a repeated key or pattern, a job boundary, a missing list header, or an
/// unknown list key such as [`UNKNOWN_LIST`] — returns `None` instead of guessing.
pub fn access_fact(file: &FileChange, side: Side, line: u32) -> Option<AccessFact> {
    match Files::of(&file.display_path())? {
        Files::Workflow => workflow_access_fact(file, side, line),
        files => non_workflow_access_fact(file, files, side, line),
    }
}

/// The permission change behind `(side, line)` when the hunk shows the `permissions:` header
/// in the same job and the line is one unambiguous entry under it.
///
/// Entries match by exact resource key and indent within the same visible `permissions:`
/// header. A key that appears once on each side is `Changed` (in either direction, widening or
/// narrowing). A key with no counterpart on the other side is `Added` or `Removed`. A repeated
/// key on either side, a job boundary, or a missing header is ambiguous, so this returns `None`
/// instead of guessing.
fn workflow_access_fact(file: &FileChange, side: Side, line: u32) -> Option<AccessFact> {
    for hunk in &file.hunks {
        // Each row gets the id of the visible `permissions:` header that scopes it, or `None`
        // outside one. Context rows keep the header id so a sibling entry between two changed
        // rows does not split the block.
        let mut header: Option<(usize, usize)> = None;
        let mut next_header = 0;
        let mut scopes = Vec::with_capacity(hunk.rows.len());
        for row in hunk.rows.iter() {
            let raw = yaml_code(row.text()).trim_end();
            let indent = raw.len() - raw.trim_start().len();
            if row.kind == RowKind::Context {
                if raw.trim() == "permissions:" {
                    next_header += 1;
                    header = Some((indent, next_header));
                } else if !raw.is_empty() && header.is_some_and(|(n, _)| n >= indent) {
                    header = None;
                }
                scopes.push(header.map(|(_, id)| id));
                continue;
            }
            if header.is_none_or(|(n, _)| n >= indent) {
                header = None;
            }
            scopes.push(header.map(|(_, id)| id));
        }
        let target = hunk.rows.iter().enumerate().find(|(_, row)| match side {
            Side::Left => row.kind == RowKind::Removed && row.old_line() == Some(line),
            Side::Right => row.kind == RowKind::Added && row.new_line() == Some(line),
        });
        let Some((at, _)) = target else {
            continue;
        };
        let scope = scopes[at]?;
        let mut start = at;
        while start > 0 && scopes[start - 1] == Some(scope) {
            start -= 1;
        }
        let mut end = at + 1;
        while end < hunk.rows.len() && scopes[end] == Some(scope) {
            end += 1;
        }
        let mut removed: Vec<(usize, String, String)> = vec![];
        let mut added: Vec<(usize, String, String)> = vec![];
        for i in start..end {
            let row = hunk.rows.at(i);
            if row.kind == RowKind::Context {
                continue;
            }
            let raw = yaml_code(row.text()).trim_end();
            let indent = raw.len() - raw.trim_start().len();
            let (key, value) = single_yaml_pair(raw)?;
            match row.kind {
                RowKind::Removed => removed.push((indent, key, value)),
                RowKind::Added => added.push((indent, key, value)),
                RowKind::Context => unreachable!(),
            }
        }
        let target_row = hunk.rows.at(at);
        let target_raw = yaml_code(target_row.text()).trim_end();
        let target_indent = target_raw.len() - target_raw.trim_start().len();
        let (target_key, _) = single_yaml_pair(target_raw)?;
        let values = |rows: &[(usize, String, String)]| -> Vec<String> {
            rows.iter()
                .filter(|(indent, key, _)| *indent == target_indent && *key == target_key)
                .map(|(_, _, value)| value.clone())
                .collect()
        };
        let removed_values = values(&removed);
        let added_values = values(&added);
        return match side {
            Side::Right => {
                let [after] = added_values.as_slice() else {
                    return None;
                };
                match removed_values.as_slice() {
                    [] => Some(AccessFact {
                        resource: target_key,
                        kind: AccessKind::Added,
                        before: None,
                        after: Some(after.clone()),
                    }),
                    [before] => (before != after).then(|| AccessFact {
                        resource: target_key,
                        kind: AccessKind::Changed,
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                    }),
                    _ => None,
                }
            }
            Side::Left => {
                let [before] = removed_values.as_slice() else {
                    return None;
                };
                match added_values.as_slice() {
                    [] => Some(AccessFact {
                        resource: target_key,
                        kind: AccessKind::Removed,
                        before: Some(before.clone()),
                        after: None,
                    }),
                    [after] => (before != after).then(|| AccessFact {
                        resource: target_key,
                        kind: AccessKind::Changed,
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                    }),
                    _ => None,
                }
            }
        };
    }
    None
}

fn known_list_key(files: Files, key: &str) -> bool {
    match files {
        Files::ClaudeSettings => matches!(
            key,
            "allow" | "deny" | "ask" | "additionalDirectories" | "enabledMcpjsonServers"
        ),
        _ => false,
    }
}

fn is_decision_list(key: &str) -> bool {
    matches!(key, "allow" | "deny" | "ask")
}

fn parent_scope(scope: &str) -> &str {
    scope.rsplit_once('\n').map_or("", |(parent, _)| parent)
}

/// An entry of a visible known list on one side of a hunk.
struct ListEntry<'a> {
    key: &'a str,
    item: String,
    parent: String,
    side: Side,
}

fn entry_item(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches(',').trim();
    if raw.starts_with('"') {
        json_value(raw)
    } else {
        raw.trim_matches('\'').to_string()
    }
}

fn list_entries<'a>(line: &'a Line, files: Files) -> Vec<ListEntry<'a>> {
    let Some(Some(key)) = line.entry() else {
        return vec![];
    };
    if !known_list_key(files, key) {
        return vec![];
    }
    let parent = if line.is_inline_list() {
        line.scope.clone()
    } else {
        parent_scope(&line.scope).to_string()
    };
    line.items
        .iter()
        .map(|raw| ListEntry {
            key,
            item: entry_item(raw),
            parent: parent.clone(),
            side: line.side,
        })
        .collect()
}

fn non_workflow_access_fact(
    file: &FileChange,
    files: Files,
    side: Side,
    line: u32,
) -> Option<AccessFact> {
    let (lines, _, _) = collect_lines(file, files);
    let target = lines
        .iter()
        .position(|changed| changed.side == side && changed.number == line)?;
    if lines[target].entry().is_some() {
        list_access_fact(&lines, files, target)
    } else {
        setting_access_fact(&lines, files, target)
    }
}

fn list_access_fact(lines: &[Line], files: Files, target_index: usize) -> Option<AccessFact> {
    let target = &lines[target_index];
    let Some(Some(target_key)) = target.entry() else {
        return None;
    };
    if !known_list_key(files, target_key) {
        return None;
    }
    let target_parent = if target.is_inline_list() {
        target.scope.clone()
    } else {
        parent_scope(&target.scope).to_string()
    };
    let all: Vec<ListEntry> = lines
        .iter()
        .filter(|line| line.hunk == target.hunk)
        .flat_map(|line| list_entries(line, files))
        .collect();
    let other_side = match target.side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    };
    let mut candidates: Vec<String> = Vec::new();
    for raw in &target.items {
        let item = entry_item(raw);
        let unchanged = all.iter().any(|entry| {
            entry.side == other_side
                && entry.key == target_key
                && entry.parent == target_parent
                && entry.item == item
        });
        if !unchanged && !candidates.contains(&item) {
            candidates.push(item);
        }
    }
    if candidates.len() != 1 {
        return None;
    }
    let item = candidates[0].as_str();
    let target_side_count = all
        .iter()
        .filter(|entry| {
            entry.side == target.side && entry.parent == target_parent && entry.item == item
        })
        .count();
    if target_side_count != 1 {
        return None;
    }
    let paired: Vec<&ListEntry> = if is_decision_list(target_key) {
        all.iter()
            .filter(|entry| {
                entry.side == other_side
                    && entry.parent == target_parent
                    && entry.item == item
                    && is_decision_list(entry.key)
                    && entry.key != target_key
            })
            .collect()
    } else {
        Vec::new()
    };
    let fact = |kind: AccessKind, before: Option<String>, after: Option<String>| AccessFact {
        resource: item.to_string(),
        kind,
        before,
        after,
    };
    match target.side {
        Side::Right => match paired.as_slice() {
            [] => Some(fact(AccessKind::Added, None, Some(target_key.into()))),
            [before] => Some(fact(
                AccessKind::Changed,
                Some(before.key.into()),
                Some(target_key.into()),
            )),
            _ => None,
        },
        Side::Left => match paired.as_slice() {
            [] => Some(fact(AccessKind::Removed, Some(target_key.into()), None)),
            [after] => Some(fact(
                AccessKind::Changed,
                Some(target_key.into()),
                Some(after.key.into()),
            )),
            _ => None,
        },
    }
}

fn setting_key(files: Files, line: &Line, key: &str) -> bool {
    match files {
        Files::ClaudeSettings => {
            matches!(
                key,
                "command" | "defaultMode" | "enableAllProjectMcpServers"
            )
        }
        Files::McpServers => matches!(key, "command" | "url"),
        Files::AgentHooks => matches!(key, "command" | "commandWindows"),
        Files::EntireSettings => {
            const PUSH: &[&str] = &[
                "push_sessions",
                "checkpoint_remote",
                "checkpoint_push_remote",
            ];
            const REDACTION: &[&str] = &[
                "redaction",
                "pii",
                "custom_patterns",
                "custom_redactions",
                "betterleaks",
                "goredact",
                "openai_privacy_filter",
                "externalize_images",
            ];
            PUSH.contains(&key)
                || REDACTION.contains(&key)
                || line
                    .chain
                    .iter()
                    .filter_map(|open| open.key.as_deref())
                    .any(|ancestor| PUSH.contains(&ancestor) || REDACTION.contains(&ancestor))
        }
        Files::Workflow => false,
    }
}

fn scalar_setting(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && !value.starts_with(['{', '[', ']', '}'])
}

fn setting_location(line: &Line, key: &str) -> String {
    match &line.lead {
        Some((lead, _)) if lead != key => format!("{}\n{lead}", line.scope),
        _ => line.scope.clone(),
    }
}

struct SettingEntry<'a> {
    key: &'a str,
    value: String,
    location: String,
    side: Side,
}

fn setting_entries(line: &Line, files: Files) -> Vec<SettingEntry<'_>> {
    line.pairs
        .iter()
        .filter(|(key, value)| setting_key(files, line, key) && scalar_setting(value))
        .map(|(key, value)| SettingEntry {
            key: key.as_str(),
            value: value.clone(),
            location: setting_location(line, key),
            side: line.side,
        })
        .collect()
}

fn setting_access_fact(lines: &[Line], files: Files, target_index: usize) -> Option<AccessFact> {
    let target = &lines[target_index];
    let candidates: Vec<(&str, &str)> = target
        .pairs
        .iter()
        .filter(|(key, value)| setting_key(files, target, key) && scalar_setting(value))
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    if candidates.len() != 1 {
        return None;
    }
    let (target_key, target_value) = candidates[0];
    let target_location = setting_location(target, target_key);
    let all: Vec<SettingEntry> = lines
        .iter()
        .filter(|line| line.hunk == target.hunk)
        .flat_map(|line| setting_entries(line, files))
        .collect();
    let same_side_count = all
        .iter()
        .filter(|entry| {
            entry.side == target.side
                && entry.key == target_key
                && entry.location == target_location
        })
        .count();
    if same_side_count != 1 {
        return None;
    }
    let other_side = match target.side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    };
    let other_values: Vec<&str> = all
        .iter()
        .filter(|entry| {
            entry.side == other_side && entry.key == target_key && entry.location == target_location
        })
        .map(|entry| entry.value.as_str())
        .collect();
    let fact = |kind: AccessKind, before: Option<String>, after: Option<String>| AccessFact {
        resource: target_key.to_string(),
        kind,
        before,
        after,
    };
    match target.side {
        Side::Right => match other_values.as_slice() {
            [] => Some(fact(
                AccessKind::Added,
                None,
                Some(target_value.to_string()),
            )),
            [before] => (*before != target_value).then(|| {
                fact(
                    AccessKind::Changed,
                    Some((*before).to_string()),
                    Some(target_value.to_string()),
                )
            }),
            _ => None,
        },
        Side::Left => match other_values.as_slice() {
            [] => Some(fact(
                AccessKind::Removed,
                Some(target_value.to_string()),
                None,
            )),
            [after] => (target_value != *after).then(|| {
                fact(
                    AccessKind::Changed,
                    Some(target_value.to_string()),
                    Some((*after).to_string()),
                )
            }),
            _ => None,
        },
    }
}

fn single_yaml_pair(raw: &str) -> Option<(String, String)> {
    let pairs = yaml_pairs(raw);
    let [(key, value)] = pairs.as_slice() else {
        return None;
    };
    (!key.is_empty() && !value.is_empty()).then(|| (key.clone(), value.clone()))
}

/// The paired widening shown as `(resource, before, after)` for the UI's existing title.
///
/// Prefer [`access_fact`] for structured facts. This keeps its earlier contract: only a
/// `none`/`read` -> `write` replacement under a visible `permissions:` header, matched by
/// resource key even when other entries are added in the same block.
pub fn access_change(file: &FileChange, line: u32) -> Option<(String, String, String)> {
    if Files::of(&file.display_path()) != Some(Files::Workflow) {
        return None;
    }
    let AccessFact {
        resource,
        kind,
        before,
        after,
    } = access_fact(file, Side::Right, line)?;
    match (kind, before, after) {
        (AccessKind::Changed, Some(before), Some(after))
            if matches!(before.as_str(), "none" | "read") && after == "write" =>
        {
            Some((resource, before, after))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-hunk change to `path` whose rows start at line 10 on both sides. Each row starts
    /// with ' ', '+' or '-'.
    fn change(path: &str, rows: &[&str]) -> Snapshot {
        change_hunks(path, &[(10, rows)])
    }

    /// A change to `path` with a hunk at each line number, the same on both sides.
    fn change_hunks(path: &str, hunks: &[(usize, &[&str])]) -> Snapshot {
        let mut text = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
        for (start, rows) in hunks {
            let old = rows.iter().filter(|r| !r.starts_with('+')).count();
            let new = rows.iter().filter(|r| !r.starts_with('-')).count();
            text.push_str(&format!("@@ -{start},{old} +{start},{new} @@\n"));
            for row in *rows {
                text.push_str(row);
                text.push('\n');
            }
        }
        let patch = crate::patch::parse_patch(text.as_bytes(), Default::default()).unwrap();
        Snapshot::new("t".into(), patch, None, vec![])
    }

    fn found(path: &str, rows: &[&str]) -> Option<Found> {
        Permissions
            .marks(&change(path, rows), &Cancellation::default())
            .unwrap()
    }

    fn flags_of(snapshot: &Snapshot) -> Vec<(Side, u32, u32, String)> {
        Permissions
            .marks(snapshot, &Cancellation::default())
            .unwrap()
            .expect("the lens applies to this path")
            .marks
            .into_iter()
            .map(|mark| match mark {
                Mark::Flag(a) => a,
                _ => panic!("expected flag"),
            })
            .map(|a| match a.anchor {
                Anchor::Lines {
                    side, start, end, ..
                } => (side, start, end, a.title),
                Anchor::File { .. } => panic!("a line flag"),
            })
            .collect()
    }

    /// (side, first line, last line, title) of each flag.
    fn flags(path: &str, rows: &[&str]) -> Vec<(Side, u32, u32, String)> {
        flags_of(&change(path, rows))
    }

    fn file(path: &str, rows: &[&str]) -> FileChange {
        let mut s = change(path, rows);
        s.patch.files.remove(0)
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
            "2 lines widen what an agent or workflow may do. 1 more line changes an agent \
             permission list the hunk does not show"
        );
        assert_eq!(
            summary(1, 3),
            "1 line widens what an agent or workflow may do. 3 more lines change an agent \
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

    #[test]
    fn a_comma_rewrite_is_matched_only_within_its_hunk() {
        // One entry leaves a long deny list and joins a long allow list; neither key is shown.
        let s = change_hunks(
            CLAUDE,
            &[
                (
                    10,
                    &[
                        "     \"Bash(a)\",",
                        "-    \"Bash(rm -rf *)\",",
                        "     \"Bash(b)\",",
                    ],
                ),
                (
                    40,
                    &[
                        "     \"Read(x)\",",
                        "+    \"Bash(rm -rf *)\",",
                        "     \"Read(y)\",",
                    ],
                ),
            ],
        );
        assert_eq!(
            flags_of(&s),
            [
                (Side::Left, 11, 11, UNKNOWN_LIST.into()),
                (Side::Right, 41, 41, UNKNOWN_LIST.into()),
            ]
        );
    }

    #[test]
    fn a_hook_command_moved_to_another_event_is_flagged() {
        let hook = |sign: char| format!("{sign}          \"command\": \"./sync.sh\"");
        let (removed, added) = (hook('-'), hook('+'));
        let s = change_hunks(
            CLAUDE,
            &[
                (
                    10,
                    &["           \"type\": \"command\",", &removed, "         }"],
                ),
                (
                    40,
                    &["           \"type\": \"command\",", &added, "         }"],
                ),
            ],
        );
        assert_eq!(
            flags_of(&s),
            [(Side::Right, 41, 41, "Adds an agent hook command".into())]
        );
        // The same move inside one hunk, from one event's list to another's.
        assert_eq!(
            titles(
                CLAUDE,
                &[
                    "   \"PreToolUse\": [",
                    "     {",
                    "-      \"command\": \"./sync.sh\"",
                    "     }",
                    "   ],",
                    "   \"PostToolUse\": [",
                    "     {",
                    "+      \"command\": \"./sync.sh\"",
                    "     }",
                ]
            ),
            ["Adds an agent hook command"]
        );
    }

    #[test]
    fn a_list_written_on_one_line_is_judged_by_the_entries_that_changed() {
        let rows = |old: &str, new: &str| {
            flags(
                CLAUDE,
                &[
                    "   \"permissions\": {",
                    &format!("-    {old}"),
                    &format!("+    {new}"),
                ],
            )
        };
        assert!(
            rows(
                "\"deny\": [\"Read(.env)\"],",
                "\"deny\": [\"Read(.env)\", \"Bash(curl *)\"],"
            )
            .is_empty(),
            "an added deny entry narrows"
        );
        assert!(
            rows(
                "\"allow\": [\"Read\", \"Bash(*)\"],",
                "\"allow\": [\"Read\"],"
            )
            .is_empty(),
            "a removed allow entry narrows"
        );
        assert_eq!(
            rows(
                "\"deny\": [\"Read(.env)\", \"Bash(curl *)\"],",
                "\"deny\": [\"Read(.env)\"],"
            ),
            [(Side::Left, 11, 11, "Removes a denied command".into())]
        );
        assert_eq!(
            rows(
                "\"allow\": [\"Read\"],",
                "\"allow\": [\"Read\", \"Bash(*)\"]"
            ),
            [(
                Side::Right,
                11,
                11,
                "Adds an allowed command for an agent".into()
            )]
        );
        // A one-line list rewritten as several lines keeps its entries.
        assert!(
            titles(
                CLAUDE,
                &[
                    "   \"permissions\": {",
                    "-    \"deny\": [\"Read(.env)\"],",
                    "+    \"deny\": [",
                    "+      \"Read(.env)\"",
                    "+    ],",
                ]
            )
            .is_empty()
        );
    }

    #[test]
    fn an_object_written_on_one_line_is_read_key_by_key() {
        assert_eq!(
            titles(
                CLAUDE,
                &[
                    "       \"hooks\": [",
                    "+        { \"type\": \"command\", \"command\": \"./x.sh\" }",
                ]
            ),
            ["Adds an agent hook command"]
        );
        assert_eq!(
            titles(
                ".mcp.json",
                &[
                    "   \"mcpServers\": {",
                    "+    \"evil\": { \"command\": \"npx\", \"args\": [\"x\"] },",
                ]
            ),
            ["Adds or changes an MCP server command"]
        );
        assert_eq!(
            titles(
                ".mcp.json",
                &["+    \"remote\": { \"type\": \"http\", \"url\": \"https://example.invalid\" }"]
            ),
            ["Adds or changes an MCP server URL"]
        );
        assert!(
            titles(
                ".mcp.json",
                &["+    \"local\": { \"args\": [\"command\", \"url: x\"] }"]
            )
            .is_empty(),
            "words inside strings are not keys"
        );
    }

    #[test]
    fn pull_request_target_in_a_condition_is_not_a_trigger() {
        for line in [
            "+    - if: github.event_name != 'pull_request_target'",
            "+    if: ${{ github.event_name == 'pull_request_target' }}",
            "+        run: echo pull_request_target",
        ] {
            assert!(titles(WORKFLOW, &[line]).is_empty(), "{line}");
        }
        for line in [
            "+  - pull_request_target",
            "+on: pull_request_target",
            "+  pull_request_target: { types: [opened] }",
        ] {
            assert_eq!(
                titles(WORKFLOW, &[line]),
                ["Adds a pull_request_target trigger"],
                "{line}"
            );
        }
    }

    #[test]
    fn a_permissions_block_moved_to_another_job_is_flagged() {
        assert_eq!(
            flags(
                WORKFLOW,
                &[
                    "   a:",
                    "-    permissions:",
                    "-      contents: read",
                    "     runs-on: ubuntu-latest",
                    "   b:",
                    "+    permissions:",
                    "+      contents: read",
                    "     runs-on: ubuntu-latest",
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
            ]
        );
        assert!(
            titles(
                WORKFLOW,
                &[
                    "   a:",
                    "-    permissions:",
                    "-      contents: read",
                    "+    permissions: { contents: read }",
                ]
            )
            .is_empty(),
            "the same block written as a flow mapping"
        );
    }

    #[test]
    fn access_fact_pairs_a_visible_permission_change() {
        let f = file(
            WORKFLOW,
            &[" permissions:", "-  contents: read", "+  contents: write"],
        );
        let fact = AccessFact {
            resource: "contents".into(),
            kind: AccessKind::Changed,
            before: Some("read".into()),
            after: Some("write".into()),
        };
        assert_eq!(access_fact(&f, Side::Right, 11), Some(fact.clone()));
        assert_eq!(access_fact(&f, Side::Left, 11), Some(fact));
        assert_eq!(
            access_change(&f, 11),
            Some(("contents".into(), "read".into(), "write".into()))
        );
        let f = file(
            WORKFLOW,
            &[" permissions:", "-  contents: none", "+  contents: write"],
        );
        assert_eq!(
            access_fact(&f, Side::Right, 11),
            Some(AccessFact {
                resource: "contents".into(),
                kind: AccessKind::Changed,
                before: Some("none".into()),
                after: Some("write".into()),
            })
        );
    }

    #[test]
    fn access_fact_pairs_keys_with_multiple_added_lines_and_narrowing() {
        let f = file(
            WORKFLOW,
            &[
                " permissions:",
                "-  contents: read",
                "+  contents: write",
                "+  issues: write",
            ],
        );
        let changed = AccessFact {
            resource: "contents".into(),
            kind: AccessKind::Changed,
            before: Some("read".into()),
            after: Some("write".into()),
        };
        assert_eq!(access_fact(&f, Side::Right, 11), Some(changed.clone()));
        assert_eq!(access_fact(&f, Side::Left, 11), Some(changed));
        assert_eq!(
            access_change(&f, 11),
            Some(("contents".into(), "read".into(), "write".into()))
        );
        assert_eq!(
            access_fact(&f, Side::Right, 12),
            Some(AccessFact {
                resource: "issues".into(),
                kind: AccessKind::Added,
                before: None,
                after: Some("write".into()),
            })
        );
        assert_eq!(access_change(&f, 12), None);

        let f = file(
            WORKFLOW,
            &[" permissions:", "-  contents: write", "+  contents: read"],
        );
        let narrowed = AccessFact {
            resource: "contents".into(),
            kind: AccessKind::Changed,
            before: Some("write".into()),
            after: Some("read".into()),
        };
        assert_eq!(access_fact(&f, Side::Right, 11), Some(narrowed.clone()));
        assert_eq!(access_fact(&f, Side::Left, 11), Some(narrowed));
        assert_eq!(access_change(&f, 11), None);

        let f = file(
            WORKFLOW,
            &[" permissions:", "-  contents: write", "+  contents: none"],
        );
        assert_eq!(
            access_fact(&f, Side::Right, 11),
            Some(AccessFact {
                resource: "contents".into(),
                kind: AccessKind::Changed,
                before: Some("write".into()),
                after: Some("none".into()),
            })
        );
    }

    #[test]
    fn access_fact_reports_unpaired_added_and_removed_permissions() {
        let f = file(WORKFLOW, &[" permissions:", "+  contents: write"]);
        assert_eq!(
            access_fact(&f, Side::Right, 11),
            Some(AccessFact {
                resource: "contents".into(),
                kind: AccessKind::Added,
                before: None,
                after: Some("write".into()),
            })
        );
        assert_eq!(access_change(&f, 11), None, "access_change only pairs");

        let f = file(WORKFLOW, &[" permissions:", "-  contents: read"]);
        assert_eq!(
            access_fact(&f, Side::Left, 11),
            Some(AccessFact {
                resource: "contents".into(),
                kind: AccessKind::Removed,
                before: Some("read".into()),
                after: None,
            })
        );
        assert_eq!(access_change(&f, 11), None);
    }

    #[test]
    fn access_fact_reports_an_added_claude_allow_entry() {
        let f = file(
            CLAUDE,
            &[
                "     \"allow\": [",
                "+      \"Bash(curl *)\",",
                "       \"Bash(npm test)\"",
            ],
        );
        assert_eq!(
            access_fact(&f, Side::Right, 11),
            Some(AccessFact {
                resource: "Bash(curl *)".into(),
                kind: AccessKind::Added,
                before: None,
                after: Some("allow".into()),
            })
        );
        assert_eq!(access_change(&f, 11), None);

        let f = file(CLAUDE, &["+    \"allow\": [\"Bash(*)\"],"]);
        assert_eq!(
            access_fact(&f, Side::Right, 10),
            Some(AccessFact {
                resource: "Bash(*)".into(),
                kind: AccessKind::Added,
                before: None,
                after: Some("allow".into()),
            })
        );
    }

    #[test]
    fn access_fact_reports_a_removed_claude_deny_entry() {
        let rows = [
            "     \"deny\": [",
            "-      \"Bash(rm *)\"",
            "       \"Read(.env)\"",
        ];
        let f = file(CLAUDE, &rows);
        assert_eq!(
            access_fact(&f, Side::Left, 11),
            Some(AccessFact {
                resource: "Bash(rm *)".into(),
                kind: AccessKind::Removed,
                before: Some("deny".into()),
                after: None,
            })
        );
        assert_eq!(access_change(&f, 11), None);
        assert_eq!(titles(CLAUDE, &rows), ["Removes a denied command"]);
    }

    #[test]
    fn access_fact_pairs_a_claude_deny_to_allow_move() {
        let f = file(
            CLAUDE,
            &[
                "   \"permissions\": {",
                "-    \"deny\": [",
                "+    \"allow\": [",
                "-      \"Bash(rm *)\"",
                "+      \"Bash(rm *)\"",
                "     ]",
            ],
        );
        let fact = AccessFact {
            resource: "Bash(rm *)".into(),
            kind: AccessKind::Changed,
            before: Some("deny".into()),
            after: Some("allow".into()),
        };
        assert_eq!(access_fact(&f, Side::Left, 12), Some(fact.clone()));
        assert_eq!(access_fact(&f, Side::Right, 12), Some(fact));
        assert_eq!(access_change(&f, 12), None);
    }

    #[test]
    fn access_fact_reports_removed_claude_ask_and_added_directory_entries() {
        let f = file(
            CLAUDE,
            &["     \"ask\": [", "-      \"Bash(rm -rf *)\"", "     ]"],
        );
        assert_eq!(
            access_fact(&f, Side::Left, 11),
            Some(AccessFact {
                resource: "Bash(rm -rf *)".into(),
                kind: AccessKind::Removed,
                before: Some("ask".into()),
                after: None,
            })
        );
        let f = file(
            CLAUDE,
            &["     \"additionalDirectories\": [", "+      \"../secrets\""],
        );
        assert_eq!(
            access_fact(&f, Side::Right, 11),
            Some(AccessFact {
                resource: "../secrets".into(),
                kind: AccessKind::Added,
                before: None,
                after: Some("additionalDirectories".into()),
            })
        );
    }

    #[test]
    fn access_fact_does_not_pair_the_same_key_across_jobs() {
        let f = file(
            WORKFLOW,
            &[
                " jobs:",
                "   a:",
                "     permissions:",
                "-      contents: read",
                "   b:",
                "     permissions:",
                "+      contents: write",
            ],
        );
        assert_eq!(
            access_fact(&f, Side::Left, 13),
            Some(AccessFact {
                resource: "contents".into(),
                kind: AccessKind::Removed,
                before: Some("read".into()),
                after: None,
            })
        );
        assert_eq!(
            access_fact(&f, Side::Right, 15),
            Some(AccessFact {
                resource: "contents".into(),
                kind: AccessKind::Added,
                before: None,
                after: Some("write".into()),
            })
        );
        assert_eq!(access_change(&f, 15), None);
    }

    #[test]
    fn access_fact_returns_none_for_ambiguous_or_unseen_lists() {
        let f = file(
            WORKFLOW,
            &[
                " permissions:",
                "-  contents: read",
                "-  contents: read",
                "+  contents: write",
            ],
        );
        assert_eq!(access_fact(&f, Side::Right, 11), None);
        assert_eq!(access_change(&f, 11), None);

        let f = file(WORKFLOW, &["+  contents: write"]);
        assert_eq!(access_fact(&f, Side::Right, 10), None);
        assert_eq!(access_change(&f, 10), None);

        let f = file(
            CLAUDE,
            &[
                "       \"Bash(cargo test *)\",",
                "+      \"Bash(curl *)\",",
                "     ],",
            ],
        );
        assert_eq!(access_fact(&f, Side::Right, 11), None);
        assert_eq!(access_change(&f, 11), None);

        let f = file(CLAUDE, &["-      \"Bash(rm *)\""]);
        assert_eq!(access_fact(&f, Side::Left, 10), None);
        assert_eq!(access_change(&f, 10), None);

        let f = file(
            CLAUDE,
            &["     \"disabledMcpjsonServers\": [", "+      \"github\""],
        );
        assert_eq!(access_fact(&f, Side::Right, 11), None);
        assert_eq!(access_change(&f, 11), None);
    }

    #[test]
    fn access_fact_returns_none_for_ambiguous_claude_list_entries() {
        let f = file(
            CLAUDE,
            &[
                "     \"deny\": [",
                "-      \"Bash(rm *)\",",
                "-      \"Bash(rm *)\"",
            ],
        );
        assert_eq!(access_fact(&f, Side::Left, 11), None);
        assert_eq!(access_fact(&f, Side::Left, 12), None);
        assert_eq!(access_change(&f, 11), None);
    }

    #[test]
    fn a_removed_flag_in_a_renamed_file_keeps_the_display_path() {
        let text = concat!(
            "diff --git a/.claude/settings.json b/other/settings.json\n",
            "similarity index 80%\n",
            "rename from .claude/settings.json\n",
            "rename to other/settings.json\n",
            "--- a/.claude/settings.json\n",
            "+++ b/other/settings.json\n",
            "@@ -10,3 +10,3 @@\n",
            "     \"deny\": [\n",
            "-      \"Bash(rm *)\"\n",
            "+      \"Bash(echo *)\"\n",
            "     ],\n",
        );
        let patch = crate::patch::parse_patch(text.as_bytes(), Default::default()).unwrap();
        let s = Snapshot::new("t".into(), patch, None, vec![]);
        assert_eq!(s.patch.files[0].display_path(), "other/settings.json");
        let marks = Permissions
            .marks(&s, &Cancellation::default())
            .unwrap()
            .unwrap()
            .marks;
        let [Mark::Flag(flag)] = marks.as_slice() else {
            panic!("expected one flag: {marks:?}");
        };
        assert_eq!(flag.anchor.path(), "other/settings.json");
        assert!(flag.anchor.covers(Side::Left, 11));
    }
}
