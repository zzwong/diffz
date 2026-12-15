//! A provisional first screen for a large Rust hunk. Do not start in the
//! middle of a hunk or cut an item in two. The regular full pass always runs.
use super::*;
use crate::domain::Side;
use crate::patch::Hunk;
use std::sync::atomic::Ordering;

const ROWS: usize = 80;
const BYTES: usize = 8 * 1024;

/// Return complete items from the start of one hunk side. Only the built-in
/// Rust grammar may preview. Extensions always see the original input.
pub(super) fn preview(
    path: &str,
    hunk: &Hunk,
    side: Side,
    cancel: &AtomicUsize,
) -> Option<Vec<(u32, Vec<Span>)>> {
    if cancel.load(Ordering::Relaxed) != 0 || hunk.rows.len() < 256 {
        return None;
    }
    let rows = hunk
        .rows
        .iter()
        .filter_map(|r| r.number(side).map(|n| (n, r.text())));
    // Never show colors for a side excluded from the final highlight pass.
    let mut remaining = crate::registry::HIGHLIGHT_LIMIT + 1;
    for (_, text) in rows.clone() {
        remaining = remaining.checked_sub(text.len() + 1)?;
    }
    let mut source = String::new();
    for (_, text) in rows.clone().take(ROWS) {
        if source.len() + text.len() + 1 > BYTES {
            break;
        }
        source.push_str(text);
        source.push('\n');
    }
    if source.is_empty() {
        return None;
    }
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(&source, None)?;
    let root = tree.root_node();
    let mut cursor = root.walk();
    let mut end = None;
    for child in root.named_children(&mut cursor) {
        if child.has_error() || child.is_missing() {
            break;
        }
        let offset = child.end_byte();
        if child.kind().ends_with("_item") && source.as_bytes().get(offset) == Some(&b'\n') {
            end = Some(offset);
        }
    }
    let end = end?;
    let spans = enabled::run(path, &source[..=end], cancel)?;
    Some(
        rows.zip(spans)
            .filter_map(|((n, _), spans)| (!spans.is_empty()).then_some((n, spans)))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::LineEnding,
        patch::{PatchRow, RowKind},
        registry::Registry,
    };

    fn context(text: &str) -> Hunk {
        let rows = text
            .lines()
            .enumerate()
            .map(|(i, line)| {
                PatchRow::new(
                    Some(70_000 + i as u32),
                    Some(100 + i as u32),
                    line.into(),
                    LineEnding::Lf,
                    RowKind::Context,
                )
            })
            .collect::<Vec<_>>();
        Hunk {
            old_start: 70_000,
            new_start: 100,
            old_count: rows.len() as u32,
            new_count: rows.len() as u32,
            section: String::new(),
            rows: rows.into(),
        }
    }

    #[test]
    fn preview_matches_full_syntax_and_stops_before_an_incomplete_item() {
        let text = "fn café() {\n    /* a\n       b */\n    let x = r#\"a\nb\"#;\n}\n".repeat(50);
        let hunk = context(&text);
        let registry = Registry::builtin();
        let cancel = AtomicUsize::new(0);
        for side in [Side::Left, Side::Right] {
            let preview = registry
                .preview_highlights("a.rs", &hunk, side, &cancel)
                .unwrap();
            let full = highlight_hunk(&registry, "a.rs", &hunk, side, &cancel)
                .take(78)
                .filter(|(_, spans)| !spans.is_empty())
                .collect::<Vec<_>>();
            assert!(!preview.is_empty());
            assert_eq!(preview, full);
        }
        assert!(
            registry
                .preview_highlights("a.json", &hunk, Side::Right, &cancel)
                .is_none()
        );
        cancel.store(1, Ordering::Relaxed);
        assert!(
            registry
                .preview_highlights("a.rs", &hunk, Side::Right, &cancel)
                .is_none()
        );
    }

    #[test]
    fn no_preview_without_a_boundary_or_outside_the_budgets() {
        let registry = Registry::builtin();
        for text in [
            "fn f() {}\n".repeat(25),
            format!("fn f() {{\n{}}}\n", "    let x = 1;\n".repeat(300)),
            format!("// {}\n{}", "x".repeat(BYTES), "fn f() {}\n".repeat(300)),
            format!(
                "{}// {}",
                "fn f() {}\n".repeat(300),
                "x".repeat(crate::registry::HIGHLIGHT_LIMIT)
            ),
        ] {
            assert!(
                registry
                    .preview_highlights("a.rs", &context(&text), Side::Left, &AtomicUsize::new(0))
                    .is_none()
            );
        }
    }
}
