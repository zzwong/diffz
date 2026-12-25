//! Keeps one-off text and colour styling from growing back outside `design/`.
//!
//! `design-debt.toml` records, per source file, how many times each pattern below appears.
//! A count may only go down: a higher count fails as new debt, and a lower one fails until
//! the file is lowered to match, so the file always describes the tree. A use that is meant
//! to stay goes in an `[[exception]]` with the reason. After removing debt, run
//! `DESIGN_DEBT_UPDATE=1 cargo test -p diffz-ui --test design_debt` to write the new counts.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const KINDS: [&str; 8] = [
    "text_size",
    "text_helper",
    "font_weight",
    "paint_label_size",
    "kit_variant",
    "button_new",
    "opacity_literal",
    "rem_spacing",
];

const PROSE_FILE: &str = "rich_view.rs";

type Counts = BTreeMap<String, BTreeMap<String, u32>>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Exception {
    file: String,
    kind: String,
    count: u32,
    reason: String,
}

/// Source with comments removed and string contents emptied, so that a pattern inside
/// either does not count.
fn code_only(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            out.push(' ');
        } else if c == 'r' && (i == 0 || !ident(chars[i - 1])) && matches!(next, Some('"' | '#')) {
            let mut j = i + 1;
            while chars.get(j) == Some(&'#') {
                j += 1;
            }
            if chars.get(j) != Some(&'"') {
                out.push(c);
                i += 1;
                continue;
            }
            let hashes = j - i - 1;
            j += 1;
            while j < chars.len() {
                if chars[j] == '"' && (1..=hashes).all(|k| chars.get(j + k) == Some(&'#')) {
                    j += 1 + hashes;
                    break;
                }
                j += 1;
            }
            out.push_str("\"\"");
            i = j;
        } else if c == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            out.push_str("\"\"");
        } else if c == '\'' {
            // A character literal, not a lifetime.
            let literal_end = match (next, chars.get(i + 2)) {
                (Some('\\'), _) => (i + 2..(i + 12).min(chars.len())).find(|&k| chars[k] == '\''),
                (Some(_), Some('\'')) => Some(i + 2),
                _ => None,
            };
            match literal_end {
                Some(end) => {
                    out.push_str("' '");
                    i = end + 1;
                }
                None => {
                    out.push(c);
                    i += 1;
                }
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Whitespace collapsed to one space and dropped beside punctuation, so a call that rustfmt
/// split across lines reads the same as one written on a single line.
fn normalise(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut pending_space = false;
    for c in code.chars() {
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        let tight = |c: char| matches!(c, '.' | '(' | ')' | ',' | ':');
        if pending_space && !tight(c) && !out.chars().last().is_some_and(tight) {
            out.push(' ');
        }
        pending_space = false;
        out.push(c);
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte offsets just past `name(` for each call of `name` that is not part of a longer
/// identifier.
fn calls(text: &str, name: &str) -> Vec<usize> {
    let pattern = format!("{name}(");
    text.match_indices(&pattern)
        .filter(|(at, _)| !text[..*at].chars().last().is_some_and(is_ident))
        .map(|(at, _)| at + pattern.len())
        .collect()
}

/// The comma-separated arguments of the call whose `(` just ended at `start`.
fn arguments(text: &str, start: usize) -> Vec<&str> {
    let mut depth = 1;
    let mut args = Vec::new();
    let mut from = start;
    for (offset, c) in text[start..].char_indices() {
        let at = start + offset;
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    if !text[from..at].trim().is_empty() {
                        args.push(text[from..at].trim());
                    }
                    return args;
                }
            }
            ',' if depth == 1 => {
                args.push(text[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    args
}

/// A single call into `design`, with nothing added to or taken from its result. Arithmetic
/// around the call would be a size that bypasses the token.
fn is_design_call(arg: &str) -> bool {
    let path = arg.strip_prefix("crate::").unwrap_or(arg);
    let Some(open) = path
        .strip_prefix("design::")
        .and_then(|rest| rest.find('(').map(|at| at + "design::".len()))
    else {
        return false;
    };
    let mut depth = 0;
    for (at, ch) in path[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return open + at + 1 == path.len();
                }
            }
            _ => {}
        }
    }
    false
}

fn count_patterns(source: &str) -> BTreeMap<String, u32> {
    let text = normalise(&code_only(source));
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    let mut add = |kind: &str, n: usize| {
        if n > 0 {
            *counts.entry(kind.to_string()).or_default() += n as u32;
        }
    };
    add("text_size", calls(&text, "text_size").len());
    for name in ["text_xs", "text_sm", "text_lg"] {
        add("text_helper", calls(&text, name).len());
    }
    for name in ["font_weight", "font_medium", "font_semibold", "font_bold"] {
        add("font_weight", calls(&text, name).len());
    }
    for pattern in [".xsmall()", ".small()", ".ghost()", ".outline()"] {
        add("kit_variant", text.matches(pattern).count());
    }
    add(
        "button_new",
        text.match_indices("Button::new(")
            .filter(|(at, _)| !text[..*at].chars().last().is_some_and(is_ident))
            .count(),
    );
    add(
        "opacity_literal",
        text.match_indices(".opacity(")
            .filter(|(at, pattern)| {
                let arg = arguments(&text, at + pattern.len());
                arg.first().is_some_and(|arg| {
                    let number = arg.trim_end_matches("f32").trim_end_matches('_');
                    number.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                        && number
                            .chars()
                            .all(|c| c.is_ascii_digit() || matches!(c, '.' | '_'))
                })
            })
            .count(),
    );
    // Kit's numbered helpers are rems, so they land between the pixel tokens in `design`.
    for side in [
        "p", "px", "py", "pt", "pb", "pl", "pr", "m", "mx", "my", "mt", "mb", "ml", "mr", "gap",
        "gap_x", "gap_y",
    ] {
        for step in ["0p5", "1", "1p5", "2", "3", "4", "5", "6", "8"] {
            add("rem_spacing", calls(&text, &format!("{side}_{step}")).len());
        }
    }
    let sized_by_code_font = |arg: &str| arg == "self.font_size" || is_design_call(arg);
    add(
        "paint_label_size",
        calls(&text, "paint_label")
            .into_iter()
            .filter(|end| !text[..end - "paint_label(".len()].ends_with("fn "))
            .filter(|end| {
                !arguments(&text, *end)
                    .get(3)
                    .is_some_and(|arg| sized_by_code_font(arg))
            })
            .count(),
    );
    counts
}

fn scan(dir: &Path, root: &Path, counts: &mut Counts) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            if relative != "design" {
                scan(&path, root, counts);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(&path).unwrap();
            let mut found = count_patterns(&source);
            // Rendered prose is the one place a size follows the reader's code size, so
            // `content_size` is a text_size anywhere else.
            if relative != PROSE_FILE {
                let n = calls(&normalise(&code_only(&source)), "content_size").len() as u32;
                if n > 0 {
                    *found.entry("text_size".to_string()).or_default() += n;
                }
            }
            if !found.is_empty() {
                counts.insert(relative, found);
            }
        }
    }
}

fn count_tree(root: &Path) -> Counts {
    let mut counts = Counts::new();
    scan(root, root, &mut counts);
    counts
}

fn parse_baseline(text: &str) -> (Counts, Vec<Exception>) {
    let table: toml::Table = text.parse().expect("design-debt.toml is not valid TOML");
    let mut files = Counts::new();
    if let Some(toml::Value::Table(by_file)) = table.get("files") {
        for (file, kinds) in by_file {
            let kinds = kinds
                .as_table()
                .unwrap_or_else(|| panic!("files.{file} is not a table"));
            for (kind, count) in kinds {
                assert!(
                    KINDS.contains(&kind.as_str()),
                    "unknown kind {kind:?} for {file}"
                );
                let count = count
                    .as_integer()
                    .unwrap_or_else(|| panic!("{file} {kind} is not a number"));
                files
                    .entry(file.clone())
                    .or_default()
                    .insert(kind.clone(), count as u32);
            }
        }
    }
    let exceptions = table
        .get("exception")
        .and_then(toml::Value::as_array)
        .map(|list| {
            list.iter()
                .map(|entry| {
                    let field = |key: &str| {
                        entry
                            .get(key)
                            .unwrap_or_else(|| panic!("exception without {key}"))
                    };
                    let kind = field("kind").as_str().unwrap().to_string();
                    assert!(
                        KINDS.contains(&kind.as_str()),
                        "unknown kind {kind:?} in an exception"
                    );
                    Exception {
                        file: field("file").as_str().unwrap().to_string(),
                        kind,
                        count: field("count").as_integer().unwrap() as u32,
                        reason: field("reason").as_str().unwrap().to_string(),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    (files, exceptions)
}

fn count_of(counts: &Counts, file: &str, kind: &str) -> u32 {
    counts
        .get(file)
        .and_then(|kinds| kinds.get(kind))
        .copied()
        .unwrap_or(0)
}

/// What is counted once the deliberate exceptions are taken out, or the exceptions that no
/// longer match anything.
fn debt(actual: &Counts, exceptions: &[Exception]) -> Result<Counts, Vec<String>> {
    let mut errors = Vec::new();
    let mut allowed: BTreeMap<(&str, &str), u32> = BTreeMap::new();
    for exception in exceptions {
        if exception.reason.trim().is_empty() {
            errors.push(format!(
                "the exception for {} {} has no reason",
                exception.file, exception.kind
            ));
        }
        *allowed
            .entry((&exception.file, &exception.kind))
            .or_default() += exception.count;
    }
    let mut remaining = actual.clone();
    for ((file, kind), count) in allowed {
        let found = count_of(actual, file, kind);
        if count > found {
            errors.push(format!(
                "the exception for {file} {kind} covers {count} but only {found} match; remove or lower it"
            ));
            continue;
        }
        if let Some(kinds) = remaining.get_mut(file) {
            if count == found {
                kinds.remove(kind);
            } else {
                kinds.insert(kind.to_string(), found - count);
            }
        }
    }
    remaining.retain(|_, kinds| !kinds.is_empty());
    if errors.is_empty() {
        Ok(remaining)
    } else {
        Err(errors)
    }
}

fn verify(actual: &Counts, baseline: &Counts, exceptions: &[Exception]) -> Vec<String> {
    let remaining = match debt(actual, exceptions) {
        Ok(remaining) => remaining,
        Err(errors) => return errors,
    };
    let mut errors = Vec::new();
    let files: std::collections::BTreeSet<&String> =
        remaining.keys().chain(baseline.keys()).collect();
    for file in files {
        for kind in KINDS {
            let (now, recorded) = (
                count_of(&remaining, file, kind),
                count_of(baseline, file, kind),
            );
            if now > recorded {
                errors.push(format!(
                    "{file}: {kind} went from {recorded} to {now}. Style through crate::design and crate::theme instead, or record a deliberate exception with its reason."
                ));
            } else if now < recorded {
                errors.push(format!(
                    "{file}: {kind} fell from {recorded} to {now}. Lower it in design-debt.toml (DESIGN_DEBT_UPDATE=1 rewrites the counts)."
                ));
            }
        }
    }
    errors
}

const HEADER: &str = "# Counts of one-off text and colour styling per file outside design/, checked by\n# tests/design_debt.rs. A count may only go down; DESIGN_DEBT_UPDATE=1 rewrites the file\n# after debt is removed. Kinds: text_size, text_helper, font_weight, paint_label_size,\n# kit_variant, button_new, opacity_literal, rem_spacing.\n#\n# A use that has to stay is listed below with the reason, and the test fails when an\n# exception stops matching anything:\n#\n# [[exception]]\n# file = \"viewport/paint.rs\"\n# kind = \"text_size\"\n# count = 1\n# reason = \"...\"\n";

fn render(remaining: &Counts, exceptions: &[Exception]) -> String {
    let mut out = String::from(HEADER);
    for (file, kinds) in remaining {
        out.push_str(&format!("\n[files.{file:?}]\n"));
        for kind in KINDS {
            if let Some(count) = kinds.get(kind) {
                out.push_str(&format!("{kind} = {count}\n"));
            }
        }
    }
    for exception in exceptions {
        out.push_str(&format!(
            "\n[[exception]]\nfile = {:?}\nkind = {:?}\ncount = {}\nreason = {:?}\n",
            exception.file, exception.kind, exception.count, exception.reason
        ));
    }
    out
}

fn ui_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn baseline_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("design-debt.toml")
}

#[test]
fn design_debt_only_goes_down() {
    let actual = count_tree(&ui_src());
    let path = baseline_path();
    let text = fs::read_to_string(&path).unwrap_or_default();
    let (baseline, exceptions) = parse_baseline(&text);
    if std::env::var_os("DESIGN_DEBT_UPDATE").is_some() {
        let remaining = debt(&actual, &exceptions).unwrap_or_else(|e| panic!("{}", e.join("\n")));
        let raised: Vec<String> = remaining
            .iter()
            .flat_map(|(file, kinds)| kinds.iter().map(move |(kind, now)| (file, kind, now)))
            .filter(|(file, kind, now)| !text.is_empty() && **now > count_of(&baseline, file, kind))
            .map(|(file, kind, now)| format!("{file}: {kind} is {now}"))
            .collect();
        assert!(
            raised.is_empty(),
            "debt went up, so the counts were not rewritten:\n{}",
            raised.join("\n")
        );
        fs::write(&path, render(&remaining, &exceptions)).unwrap();
        return;
    }
    let errors = verify(&actual, &baseline, &exceptions);
    assert!(errors.is_empty(), "\n{}", errors.join("\n"));
}

#[test]
fn the_checked_in_file_is_in_the_form_the_updater_writes() {
    let text = fs::read_to_string(baseline_path()).unwrap();
    let (baseline, exceptions) = parse_baseline(&text);
    assert_eq!(text, render(&baseline, &exceptions));
}

#[cfg(test)]
mod scanner {
    use super::*;

    fn counted(source: &str, kind: &str) -> u32 {
        count_patterns(source).get(kind).copied().unwrap_or(0)
    }

    #[test]
    fn a_text_size_outside_design_is_counted() {
        assert_eq!(counted("div().text_size(px(11.))", "text_size"), 1);
        assert_eq!(
            counted(
                "div()\n    .text_size(\n        px(11.),\n    )",
                "text_size"
            ),
            1
        );
        assert_eq!(counted("fn size() { text_size(px(1.)) }", "text_size"), 1);
    }

    #[test]
    fn weights_helpers_and_kit_variants_are_counted() {
        assert_eq!(
            counted(
                "d.font_semibold().font_weight(FontWeight::MEDIUM).font_medium().font_bold()",
                "font_weight"
            ),
            4
        );
        assert_eq!(counted("d.text_xs().text_sm().text_lg()", "text_helper"), 3);
        assert_eq!(
            counted("b.ghost().small().xsmall().outline()", "kit_variant"),
            4
        );
        assert_eq!(counted("Button::new(\"a\")", "button_new"), 1);
        assert_eq!(counted("IconButton::new(\"a\")", "button_new"), 0);
    }

    #[test]
    fn numbered_spacing_helpers_are_counted() {
        assert_eq!(counted("div().p_3().gap_1().px(SPACE_8)", "rem_spacing"), 2);
    }

    #[test]
    fn only_a_literal_opacity_is_counted() {
        assert_eq!(counted("skin.accent.opacity(0.13)", "opacity_literal"), 1);
        assert_eq!(
            counted(
                "skin\n    .accent\n    .opacity(0.5_f32)",
                "opacity_literal"
            ),
            1
        );
        assert_eq!(counted("skin.accent.opacity(alpha)", "opacity_literal"), 0);
        assert_eq!(
            counted("skin.accent.opacity(ALPHA * 2.)", "opacity_literal"),
            0
        );
    }

    #[test]
    fn paint_label_counts_a_size_that_is_not_the_code_font() {
        let call =
            |size: &str| format!("paint_label(text, origin, color, {size}, &family, window, cx);");
        assert_eq!(counted(&call("9.0"), "paint_label_size"), 1);
        assert_eq!(
            counted(&call("self.font_size - 1.0"), "paint_label_size"),
            1
        );
        assert_eq!(counted(&call("self.font_size"), "paint_label_size"), 0);
        assert_eq!(
            counted(
                &call("crate::design::diff_label_size(self.font_size)"),
                "paint_label_size"
            ),
            0
        );
        assert_eq!(
            counted(
                &call("crate::design::diff_label_size(self.font_size) - 3.0"),
                "paint_label_size"
            ),
            1
        );
        assert_eq!(
            counted(
                &call("design::diff_glyph_size(self.font_size)"),
                "paint_label_size"
            ),
            0
        );
        assert_eq!(
            counted(
                "pub fn paint_label(text: &str, size: f32) {}",
                "paint_label_size"
            ),
            0
        );
    }

    #[test]
    fn comments_and_strings_do_not_count() {
        let source = "// .text_size(px(1.))\n/* .font_semibold() */\nlet s = \".text_size(1)\"; let r = r#\".small()\"#; let c = '\"';\n";
        assert!(count_patterns(source).is_empty());
    }

    #[test]
    fn content_size_counts_as_a_text_size_outside_the_prose_view() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("rich_view.rs"), "d.content_size(f)").unwrap();
        fs::write(dir.path().join("panel.rs"), "d.content_size(f)").unwrap();
        let counts = count_tree(dir.path());
        assert_eq!(counts.keys().collect::<Vec<_>>(), ["panel.rs"]);
        assert_eq!(counts["panel.rs"]["text_size"], 1);
    }

    #[test]
    fn design_is_not_scanned() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("design")).unwrap();
        fs::write(dir.path().join("design/tokens.rs"), "d.text_size(px(1.))").unwrap();
        fs::write(dir.path().join("panel.rs"), "d.text_size(px(1.))").unwrap();
        let counts = count_tree(dir.path());
        assert_eq!(counts.keys().collect::<Vec<_>>(), ["panel.rs"]);
    }

    fn counts(entries: &[(&str, &str, u32)]) -> Counts {
        let mut out = Counts::new();
        for (file, kind, n) in entries {
            out.entry(file.to_string())
                .or_default()
                .insert(kind.to_string(), *n);
        }
        out
    }

    fn exception(file: &str, kind: &str, count: u32, reason: &str) -> Exception {
        Exception {
            file: file.into(),
            kind: kind.into(),
            count,
            reason: reason.into(),
        }
    }

    #[test]
    fn a_new_one_off_fails_and_a_removed_one_asks_for_the_file_to_be_lowered() {
        let baseline = counts(&[("a.rs", "text_size", 2)]);
        assert!(verify(&baseline, &baseline, &[]).is_empty());
        let up = verify(&counts(&[("a.rs", "text_size", 3)]), &baseline, &[]);
        assert_eq!(up.len(), 1);
        assert!(up[0].contains("went from 2 to 3"));
        let new_file = verify(
            &counts(&[("a.rs", "text_size", 2), ("b.rs", "font_weight", 1)]),
            &baseline,
            &[],
        );
        assert!(new_file[0].contains("b.rs: font_weight went from 0 to 1"));
        let down = verify(&counts(&[("a.rs", "text_size", 1)]), &baseline, &[]);
        assert!(down[0].contains("fell from 2 to 1"));
    }

    #[test]
    fn an_exception_takes_its_count_out_and_must_keep_matching() {
        let baseline = counts(&[("a.rs", "text_size", 1)]);
        let actual = counts(&[("a.rs", "text_size", 3)]);
        let kept = [exception(
            "a.rs",
            "text_size",
            2,
            "the splash is not themed",
        )];
        assert!(verify(&actual, &baseline, &kept).is_empty());

        let stale = [exception("a.rs", "text_size", 4, "gone")];
        assert!(verify(&actual, &baseline, &stale)[0].contains("covers 4 but only 3 match"));
        let missing_file = [exception("gone.rs", "text_size", 1, "gone")];
        assert!(verify(&actual, &baseline, &missing_file)[0].contains("covers 1 but only 0 match"));
        let no_reason = [exception("a.rs", "text_size", 1, " ")];
        assert!(verify(&actual, &baseline, &no_reason)[0].contains("no reason"));
    }

    #[test]
    fn the_file_round_trips_through_the_parser() {
        let baseline = counts(&[
            ("home/a.rs", "text_size", 2),
            ("home/a.rs", "button_new", 1),
        ]);
        let exceptions = vec![exception(
            "home/a.rs",
            "button_new",
            1,
            "a \"quoted\" reason",
        )];
        let (parsed, parsed_exceptions) = parse_baseline(&render(&baseline, &exceptions));
        assert_eq!(parsed, baseline);
        assert_eq!(parsed_exceptions, exceptions);
    }
}
