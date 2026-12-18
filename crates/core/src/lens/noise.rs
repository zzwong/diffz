//! Patch-only noise classifiers for whole files and individual hunks.
use crate::patch::{FileChange, RowKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    Lockfile,
    Generated,
    Whitespace,
    Rewrapped,
}

impl Reason {
    /// Whether the noise lens folds this reason by default. Rewrapped hunks stay open
    /// because joining or splitting lines can change how code reads.
    pub fn default_folded(self) -> bool {
        !matches!(self, Self::Rewrapped)
    }
}

/// Whether every hunk in `file` is marked whitespace only. A file with no hunks is not
/// format-only, and any other reason on any hunk makes the file mixed.
pub fn is_format_only(
    file: &FileChange,
    hunk_reasons: impl IntoIterator<Item = (usize, Reason)>,
) -> bool {
    if file.hunks.is_empty() {
        return false;
    }
    let mut whitespace = vec![false; file.hunks.len()];
    let mut has_other = false;
    for (index, reason) in hunk_reasons {
        let Some(marked) = whitespace.get_mut(index) else {
            continue;
        };
        if reason == Reason::Whitespace {
            *marked = true;
        } else {
            has_other = true;
        }
    }
    !has_other && whitespace.into_iter().all(|marked| marked)
}

const LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "go.sum",
    "poetry.lock",
    "uv.lock",
    "Gemfile.lock",
    "composer.lock",
    "flake.lock",
];

const GENERATED_SUFFIXES: &[&str] = &[
    ".pb.go",
    ".pb.cc",
    ".pb.h",
    "_pb2.py",
    "_pb2_grpc.py",
    ".g.dart",
    ".min.js",
    ".min.css",
];

pub fn file(f: &FileChange, patterns: &[String]) -> Option<Reason> {
    let path = f.display_path();
    let name = path.rsplit('/').next().unwrap_or(path.as_str());
    if LOCKFILES.contains(&name) {
        return Some(Reason::Lockfile);
    }
    if GENERATED_SUFFIXES
        .iter()
        .any(|suffix| name.ends_with(suffix))
    {
        return Some(Reason::Generated);
    }
    if patterns.iter().any(|pattern| matches_path(pattern, &path)) {
        return Some(Reason::Generated);
    }
    if has_generated_marker(f) {
        return Some(Reason::Generated);
    }
    None
}

pub fn hunk(f: &FileChange, index: usize) -> Option<Reason> {
    let h = f.hunks.get(index)?;
    if file(f, &[]).is_some() {
        return None;
    }
    let language = language(&f.display_path())?;
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for row in h.rows.iter() {
        match row.kind {
            RowKind::Removed => removed.push(row.text()),
            RowKind::Added => added.push(row.text()),
            RowKind::Context => {}
        }
    }
    if removed.is_empty() || added.is_empty() {
        return None;
    }
    let changed = || removed.iter().chain(added.iter()).copied();
    if changed().any(|line| line.contains('"') || line.contains('\'') || line.contains('`')) {
        return None;
    }
    if matches!(language, Language::C | Language::Cpp)
        && changed().any(|line| line.trim_start().starts_with('#'))
    {
        return None;
    }
    let normalized_removed: Vec<String> = removed.iter().map(|line| normalize(line)).collect();
    let normalized_added: Vec<String> = added.iter().map(|line| normalize(line)).collect();
    if normalized_removed.len() == normalized_added.len()
        && normalized_removed
            .iter()
            .zip(&normalized_added)
            .all(|(old, new)| old == new)
    {
        return Some(Reason::Whitespace);
    }
    if normalize(&removed.join("\n")) == normalize(&added.join("\n")) {
        return Some(Reason::Rewrapped);
    }
    None
}

fn has_generated_marker(f: &FileChange) -> bool {
    f.hunks
        .iter()
        .filter(|h| h.old_start == 1 || h.new_start == 1)
        .flat_map(|h| h.rows.iter())
        .any(|row| {
            let text = row.text();
            text.contains("@generated") || go_generated_header(text)
        })
}

fn go_generated_header(line: &str) -> bool {
    let Some(comment) = line.trim_start().strip_prefix("//") else {
        return false;
    };
    let comment = comment.trim_start();
    comment.starts_with("Code generated") && comment.contains("DO NOT EDIT")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GlobToken {
    Star,
    GlobStar,
    Slash,
    Byte(u8),
}

fn matches_path(pattern: &str, path: &str) -> bool {
    if glob(pattern, path) {
        return true;
    }
    !pattern.contains('/')
        && path
            .rsplit('/')
            .next()
            .is_some_and(|name| glob(pattern, name))
}

fn glob(pattern: &str, text: &str) -> bool {
    if pattern.len() > 256 || text.len() > 1024 {
        return false;
    }
    let bytes = pattern.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'*' => {
                let start = i;
                while i < bytes.len() && bytes[i] == b'*' {
                    i += 1;
                }
                tokens.push(if i - start >= 2 {
                    GlobToken::GlobStar
                } else {
                    GlobToken::Star
                });
            }
            b'/' => {
                tokens.push(GlobToken::Slash);
                i += 1;
            }
            byte => {
                tokens.push(GlobToken::Byte(byte));
                i += 1;
            }
        }
    }
    let text = text.as_bytes();
    let width = text.len() + 1;
    let mut memo = vec![None; (tokens.len() + 1) * width];
    go(0, 0, &tokens, text, width, &mut memo)
}

fn go(
    pi: usize,
    ti: usize,
    tokens: &[GlobToken],
    text: &[u8],
    width: usize,
    memo: &mut [Option<bool>],
) -> bool {
    if pi == tokens.len() {
        return ti == text.len();
    }
    let key = pi * width + ti;
    if let Some(result) = memo[key] {
        return result;
    }
    let result = match tokens[pi] {
        GlobToken::Star => {
            go(pi + 1, ti, tokens, text, width, memo)
                || (ti < text.len()
                    && text[ti] != b'/'
                    && go(pi, ti + 1, tokens, text, width, memo))
        }
        GlobToken::GlobStar => {
            let skip_directory = matches!(tokens.get(pi + 1), Some(GlobToken::Slash))
                && go(pi + 2, ti, tokens, text, width, memo);
            skip_directory
                || go(pi + 1, ti, tokens, text, width, memo)
                || (ti < text.len() && go(pi, ti + 1, tokens, text, width, memo))
        }
        GlobToken::Slash => {
            ti < text.len() && text[ti] == b'/' && go(pi + 1, ti + 1, tokens, text, width, memo)
        }
        GlobToken::Byte(byte) => {
            ti < text.len() && text[ti] == byte && go(pi + 1, ti + 1, tokens, text, width, memo)
        }
    };
    memo[key] = Some(result);
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Rust,
    C,
    Cpp,
    Go,
    Java,
    JavaScript,
    TypeScript,
    Css,
}

fn language(path: &str) -> Option<Language> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (_, extension) = name.rsplit_once('.')?;
    match extension.to_ascii_lowercase().as_str() {
        "rs" => Some(Language::Rust),
        "c" | "h" => Some(Language::C),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => Some(Language::Cpp),
        "go" => Some(Language::Go),
        "java" => Some(Language::Java),
        "js" | "jsx" | "mjs" | "cjs" => Some(Language::JavaScript),
        "ts" | "tsx" | "mts" | "cts" => Some(Language::TypeScript),
        "css" => Some(Language::Css),
        _ => None,
    }
}

fn normalize(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut pending_space = false;
    let mut has_output = false;
    let mut last_tight = false;
    for c in line.chars() {
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        let tight = is_tight(c);
        if pending_space && !tight && has_output && !last_tight {
            out.push(' ');
        }
        pending_space = false;
        out.push(c);
        has_output = true;
        last_tight = tight;
    }
    out
}

fn is_tight(c: char) -> bool {
    matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{FileId, LineEnding, RepoPath},
        patch::{ChangeKind, ContentKind, FileChange, Hunk, RowBuilder},
    };

    fn make_hunk(old_start: u32, new_start: u32, rows: &[(RowKind, &str)]) -> Hunk {
        let mut old = old_start;
        let mut new = new_start;
        let mut old_count = 0;
        let mut new_count = 0;
        let mut builder = RowBuilder::default();
        for &(kind, text) in rows {
            let old_line = matches!(kind, RowKind::Removed | RowKind::Context).then(|| {
                let line = old;
                old += 1;
                old_count += 1;
                line
            });
            let new_line = matches!(kind, RowKind::Added | RowKind::Context).then(|| {
                let line = new;
                new += 1;
                new_count += 1;
                line
            });
            builder.push(old_line, new_line, text, LineEnding::Lf, kind);
        }
        Hunk {
            old_start,
            old_count,
            new_start,
            new_count,
            section: String::new(),
            rows: builder.finish(),
        }
    }

    fn change(path: &str, hunks: Vec<Hunk>) -> FileChange {
        let path = RepoPath::new(path.as_bytes().to_vec()).unwrap();
        FileChange {
            id: FileId::default(),
            old_path: Some(path.clone()),
            new_path: Some(path),
            kind: ChangeKind::Modified,
            content: ContentKind::Text,
            old_mode: None,
            new_mode: None,
            old_oid: None,
            new_oid: None,
            hunks,
            metadata: Vec::new(),
            image_proof: None,
        }
    }

    fn diff_hunk(path: &str, removed: &[&str], added: &[&str]) -> Option<Reason> {
        let mut rows: Vec<(RowKind, &str)> = removed
            .iter()
            .map(|line| (RowKind::Removed, *line))
            .collect();
        rows.extend(added.iter().map(|line| (RowKind::Added, *line)));
        hunk(&change(path, vec![make_hunk(10, 10, &rows)]), 0)
    }

    #[test]
    fn every_listed_lockfile_is_classified() {
        for name in [
            "Cargo.lock",
            "package-lock.json",
            "pnpm-lock.yaml",
            "yarn.lock",
            "bun.lock",
            "go.sum",
            "poetry.lock",
            "uv.lock",
            "Gemfile.lock",
            "composer.lock",
            "flake.lock",
        ] {
            assert_eq!(
                file(&change(&format!("dir/{name}"), Vec::new()), &[]),
                Some(Reason::Lockfile)
            );
            assert_eq!(file(&change(name, Vec::new()), &[]), Some(Reason::Lockfile));
        }
    }

    #[test]
    fn every_generated_suffix_is_classified() {
        for suffix in [
            ".pb.go",
            ".pb.cc",
            ".pb.h",
            "_pb2.py",
            "_pb2_grpc.py",
            ".g.dart",
            ".min.js",
            ".min.css",
        ] {
            assert_eq!(
                file(&change(&format!("gen/file{suffix}"), Vec::new()), &[]),
                Some(Reason::Generated)
            );
        }
    }

    #[test]
    fn markers_in_a_top_hunk_mark_generated() {
        let direct = change(
            "src/model.rs",
            vec![make_hunk(
                0,
                1,
                &[(RowKind::Added, "// @generated by tool")],
            )],
        );
        assert_eq!(file(&direct, &[]), Some(Reason::Generated));

        let go = change(
            "internal/model.go",
            vec![make_hunk(
                1,
                1,
                &[
                    (RowKind::Context, "package model"),
                    (
                        RowKind::Added,
                        "// Code generated by protoc-gen-go. DO NOT EDIT.",
                    ),
                ],
            )],
        );
        assert_eq!(file(&go, &[]), Some(Reason::Generated));
    }

    #[test]
    fn lockfile_precedes_its_generated_marker() {
        let lock = change(
            "Cargo.lock",
            vec![make_hunk(
                0,
                1,
                &[(
                    RowKind::Added,
                    "# This file is automatically @generated by Cargo.",
                )],
            )],
        );
        assert_eq!(file(&lock, &[]), Some(Reason::Lockfile));
    }

    #[test]
    fn marker_below_line_one_does_not_mark_an_unlisted_name() {
        let later = change(
            "src/model.rs",
            vec![make_hunk(200, 200, &[(RowKind::Added, "// @generated")])],
        );
        assert_eq!(file(&later, &[]), None);
        let header_later = change(
            "src/model.go",
            vec![make_hunk(
                200,
                200,
                &[(RowKind::Added, "// Code generated by tool. DO NOT EDIT.")],
            )],
        );
        assert_eq!(file(&header_later, &[]), None);
    }

    #[test]
    fn generated_suffix_folds_even_when_the_change_is_far_down() {
        let generated = change(
            "api/model.pb.go",
            vec![make_hunk(200, 200, &[(RowKind::Added, "var x = 1")])],
        );
        assert_eq!(file(&generated, &[]), Some(Reason::Generated));
    }

    #[test]
    fn user_patterns_match_single_and_double_stars() {
        assert_eq!(
            file(
                &change("generated/a/b.rs", Vec::new()),
                &["generated/**".into()]
            ),
            Some(Reason::Generated)
        );
        assert_eq!(
            file(
                &change("src/nested/file.gen.rs", Vec::new()),
                &["**/*.gen.rs".into()]
            ),
            Some(Reason::Generated)
        );
        assert_eq!(
            file(&change("file.gen.rs", Vec::new()), &["**/*.gen.rs".into()]),
            Some(Reason::Generated)
        );
        assert_eq!(
            file(
                &change("src/nested/file.gen.rs", Vec::new()),
                &["*.gen.rs".into()]
            ),
            Some(Reason::Generated)
        );
        assert_eq!(
            file(
                &change("src/deep/file.rs", Vec::new()),
                &["src/*.rs".into()]
            ),
            None
        );
    }

    #[test]
    fn ordinary_files_stay_open() {
        assert_eq!(
            file(&change("src/main.rs", Vec::new()), &["generated/**".into()]),
            None
        );
    }

    #[test]
    fn reindented_lines_are_whitespace_only() {
        assert_eq!(
            diff_hunk(
                "src/lib.rs",
                &["fn f() {", "    let x = 1;", "}"],
                &["fn f() {", "  let x = 1;", "}"]
            ),
            Some(Reason::Whitespace)
        );
    }

    #[test]
    fn rewrapped_call_arguments_stay_open_as_rewrapped() {
        assert_eq!(
            diff_hunk(
                "src/lib.rs",
                &["print(", "    label(p)", ");"],
                &["print(label(p));"]
            ),
            Some(Reason::Rewrapped)
        );
    }

    #[test]
    fn changed_string_literals_are_not_noise() {
        assert_eq!(
            diff_hunk("src/lib.rs", &["let s = \"a  b\";"], &["let s = \"a b\";"]),
            None
        );
        assert_eq!(
            diff_hunk("src/lib.rs", &["let s = 'a  b';"], &["let s = 'a b';"]),
            None
        );
        assert_eq!(
            diff_hunk("src/app.js", &["let s = `a  b`;"], &["let s = `a b`;"]),
            None
        );
    }

    #[test]
    fn ambiguous_token_and_operator_changes_stay_open() {
        assert!(diff_hunk("src/lib.rs", &["int x;"], &["intx;"]).is_none());
        assert_eq!(diff_hunk("src/lib.rs", &["a + +b;"], &["a++b;"]), None);
        assert_eq!(diff_hunk("src/lib.go", &["a < -b"], &["a <-b"]), None);
    }

    #[test]
    fn c_preprocessor_changes_stay_open() {
        assert_eq!(
            diff_hunk("src/lib.c", &["#define F (x)"], &["#define F(x)"]),
            None
        );
        assert_eq!(
            diff_hunk("src/lib.cpp", &["  #define F (x)"], &["  #define F(x)"]),
            None
        );
    }

    #[test]
    fn unsupported_file_types_and_mixed_hunks_stay_open() {
        assert_eq!(diff_hunk("src/app.py", &["    x = 1"], &["  x = 1"]), None);
        assert_eq!(
            diff_hunk("data/app.json", &["    \"x\": 1"], &["  \"x\": 1"]),
            None
        );
        assert_eq!(
            diff_hunk("src/lib.rs", &["foo(  a  );"], &["foo( b );"]),
            None
        );
    }

    #[test]
    fn listed_languages_are_classified() {
        for path in [
            "src/lib.rs",
            "src/lib.c",
            "src/lib.h",
            "src/lib.cpp",
            "src/lib.hpp",
            "src/lib.go",
            "src/App.java",
            "src/app.js",
            "src/app.tsx",
            "src/app.css",
        ] {
            assert_eq!(
                diff_hunk(path, &["  foo()"], &["foo()"]),
                Some(Reason::Whitespace),
                "{path}"
            );
        }
    }

    #[test]
    fn file_level_folds_do_not_also_produce_hunk_folds() {
        let generated = change(
            "api/model.pb.go",
            vec![make_hunk(
                200,
                200,
                &[
                    (RowKind::Removed, "  var x = 1"),
                    (RowKind::Added, "var x = 1"),
                ],
            )],
        );
        assert_eq!(file(&generated, &[]), Some(Reason::Generated));
        assert_eq!(hunk(&generated, 0), None);
    }

    #[test]
    fn missing_hunks_and_empty_changes_have_no_classification() {
        let ordinary = change("src/lib.rs", Vec::new());
        assert_eq!(hunk(&ordinary, 0), None);
        let context_only = change(
            "src/lib.rs",
            vec![make_hunk(10, 10, &[(RowKind::Context, "let x = 1;")])],
        );
        assert_eq!(hunk(&context_only, 0), None);
    }

    #[test]
    fn only_rewrapped_hunks_stay_open_by_default() {
        assert!(!Reason::Rewrapped.default_folded());
        assert!(Reason::Whitespace.default_folded());
        assert!(Reason::Lockfile.default_folded());
        assert!(Reason::Generated.default_folded());
    }

    #[test]
    fn format_only_requires_hunks_all_marked_whitespace() {
        let empty = change("src/lib.rs", Vec::new());
        assert!(!is_format_only(&empty, []));

        let two = change(
            "src/lib.rs",
            vec![
                make_hunk(10, 10, &[(RowKind::Removed, "  let x = 1;")]),
                make_hunk(20, 20, &[(RowKind::Added, "let y = 2;")]),
            ],
        );
        assert!(is_format_only(
            &two,
            [(0, Reason::Whitespace), (1, Reason::Whitespace)]
        ));
        assert!(!is_format_only(
            &two,
            [(0, Reason::Whitespace), (1, Reason::Rewrapped)]
        ));
        assert!(!is_format_only(
            &two,
            [(0, Reason::Whitespace), (1, Reason::Lockfile)]
        ));
        assert!(!is_format_only(&two, [(0, Reason::Whitespace)]));
        assert!(!is_format_only(&two, []));
    }
}
