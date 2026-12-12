//! A bounded slice of the diff, not a second source reader.
use super::{RADIUS_SM, Role, SPACE_2, SPACE_6, TypeStyle as _};
use crate::theme::{Ink, Skin, Tone};
use diffz_core::{
    domain::{FileId, Side, Snapshot},
    layout::DisplayText,
    patch::{ContentKind, PatchRow, RowKind},
    presentation,
    registry::Registry,
    syntax::{self, Span},
};
use gpui_kit::{Role as A11yRole, prelude::*, *};
use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Callers verify the provider's path and revision before naming a file here.
#[derive(Clone)]
pub struct Excerpt {
    snapshot: Arc<Snapshot>,
    registry: Arc<Registry>,
    file: FileId,
    side: Side,
    start: u32,
    end: u32,
}

impl Excerpt {
    pub fn new(
        snapshot: &Arc<Snapshot>,
        registry: &Arc<Registry>,
        file: &FileId,
        side: Side,
        start: u32,
        end: u32,
    ) -> Self {
        Self {
            snapshot: snapshot.clone(),
            registry: registry.clone(),
            file: file.clone(),
            side,
            start,
            end,
        }
    }

    fn lines(&self) -> Option<(usize, Vec<&PatchRow>)> {
        let file = self.snapshot.file(&self.file)?;
        let (start, end, side) = (self.start, self.end, self.side);
        if file.content != ContentKind::Text || start == 0 || start > end || end - start > 10_000 {
            return None;
        }
        let mut hunks = file
            .hunks
            .iter()
            .enumerate()
            .filter(|(_, h)| h.rows.iter().any(|r| r.number(side) == Some(end)));
        let (index, hunk) = hunks.next()?;
        if hunks.next().is_some() {
            return None;
        }
        let mut next = start..=end;
        let mut lines = Vec::new();
        // A long range gives up context before it gives up its anchor.
        let first = start.saturating_sub(1).max(end.saturating_sub(2));
        let last = end.saturating_add(1).min(first.saturating_add(2));
        for row in &hunk.rows {
            let Some(n) = row.number(side) else { continue };
            if (start..=end).contains(&n) && next.next() != Some(n) {
                return None;
            }
            if (first..=last).contains(&n) {
                lines.push(row);
            }
        }
        next.next().is_none().then_some((index, lines))
    }
}

#[derive(Default)]
struct Decoration {
    spans: Vec<Span>,
    words: Vec<Range<usize>>,
}

#[derive(Default)]
struct Highlights {
    lines: std::collections::HashMap<u32, Decoration>,
    cancel: Arc<AtomicUsize>,
}

impl Drop for Highlights {
    fn drop(&mut self) {
        self.cancel.store(1, Ordering::Relaxed);
    }
}

impl Highlights {
    fn load(source: Excerpt, index: usize, numbers: Vec<u32>, cx: &mut Context<Self>) -> Self {
        let state = Self::default();
        let cancel = state.cancel.clone();
        cx.spawn(async move |this, cx| {
            let lines = cx
                .background_spawn(async move {
                    let mut out = std::collections::HashMap::<u32, Decoration>::new();
                    let Some(file) = source.snapshot.file(&source.file) else {
                        return out;
                    };
                    let hunk = &file.hunks[index];
                    let side = source.side;
                    for (n, spans) in syntax::highlight_hunk(
                        &source.registry,
                        &file.display_path(),
                        hunk,
                        side,
                        &cancel,
                    ) {
                        if numbers.contains(&n) {
                            out.entry(n).or_default().spans = spans;
                        }
                    }
                    for (old, new) in presentation::word_pairs(hunk) {
                        if cancel.load(Ordering::Relaxed) != 0 {
                            break;
                        }
                        let row = if side == Side::Left { old } else { new };
                        if let Some(n) = row.number(side).filter(|n| numbers.contains(n)) {
                            let (left, right) = diffz_core::inline::word_diff(&old.text, &new.text);
                            out.entry(n).or_default().words =
                                if side == Side::Left { left } else { right };
                        }
                    }
                    out
                })
                .await;
            let _ = this.update(cx, |state, cx| {
                state.lines = lines;
                cx.notify();
            });
        })
        .detach();
        state
    }
}

/// Bound shaping independently of the size of an individual patch line.
const MAX_BYTES: usize = 512;
fn code(row: &PatchRow, decoration: &Decoration, fill: Hsla, skin: Skin) -> StyledText {
    let display = display_line(&row.text);
    let end = display.source_byte(display.text.len());
    let Decoration { spans, words } = decoration;
    let mut edges = vec![0, end];
    // Split overlaps before expanding tabs: GPUI needs disjoint display ranges
    // and the token's ink depends on whether the word beneath it changed.
    for range in spans.iter().map(|s| &s.bytes).chain(words) {
        if range.start < end && row.text.get(range.clone()).is_some() {
            edges.extend([range.start, range.end.min(end)]);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut styles = Vec::new();
    for pair in edges.windows(2) {
        let at = pair[0];
        let changed = words
            .get(words.partition_point(|w| w.end <= at))
            .is_some_and(|w| w.contains(&at));
        let bg = changed.then_some(if row.kind == RowKind::Removed {
            skin.removed_word
        } else {
            skin.added_word
        });
        let ground = bg.unwrap_or(fill);
        let color = spans
            .get(spans.partition_point(|s| s.bytes.end <= at))
            .filter(|s| s.bytes.contains(&at))
            .map_or_else(
                || skin.ink(Ink::Text, ground),
                |s| skin.token_ink(s.token, ground),
            );
        styles.push((
            display.display_byte(at)..display.display_byte(pair[1]),
            HighlightStyle {
                color: Some(color),
                background_color: bg,
                ..Default::default()
            },
        ));
    }
    let mut text = display.text;
    if end < row.text.len() {
        text.push('…');
    }
    StyledText::new(text).with_highlights(styles)
}

fn display_line(text: &str) -> DisplayText {
    let end = text.floor_char_boundary(text.len().min(MAX_BYTES));
    DisplayText::new(&text[..end], 4)
}

#[derive(IntoElement)]
pub struct CodeExcerpt {
    id: ElementId,
    source: Option<Excerpt>,
    skin: Skin,
}

pub fn excerpt(id: impl Into<ElementId>, source: Option<Excerpt>, skin: Skin) -> CodeExcerpt {
    CodeExcerpt {
        id: id.into(),
        source,
        skin,
    }
}

impl RenderOnce for CodeExcerpt {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let skin = self.skin;
        let frame = div()
            .id(self.id.clone())
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .rounded(RADIUS_SM)
            .bg(skin.base)
            .ty(Role::Caption);
        let Some((src, (index, lines))) = self.source.as_ref().and_then(|s| Some((s, s.lines()?)))
        else {
            let message = "Line excerpt unavailable.";
            return frame
                .role(A11yRole::Label)
                .aria_label(message)
                .px(SPACE_6)
                .py(SPACE_2)
                .text_color(skin.ink(Ink::Muted, skin.base))
                .child(message);
        };
        let side = src.side;
        let numbers: Vec<_> = lines.iter().filter_map(|row| row.number(side)).collect();
        let digits = numbers.last().unwrap().to_string().len();
        let key = format!(
            "excerpt-{}-{}-{side:?}-{}-{}",
            src.snapshot.id.0, src.file.0, src.start, src.end
        );
        let key = ElementId::NamedChild(Arc::new(self.id), key.into());
        let state = window.use_keyed_state(key, cx, |_, cx| {
            Highlights::load(src.clone(), index, numbers, cx)
        });
        let mut block = frame
            .role(A11yRole::Group)
            .aria_label(format!("Code excerpt, {}", side.span(src.start, src.end)));
        for row in lines {
            let n = row.number(side).unwrap();
            let (fill, sign, color) = match row.kind {
                RowKind::Added => (skin.added, "+", skin.tone_ink(Tone::Ok, skin.added)),
                RowKind::Removed => (skin.removed, "−", skin.tone_ink(Tone::Danger, skin.removed)),
                RowKind::Context => (skin.base, " ", skin.ink(Ink::Muted, skin.base)),
            };
            let target = (src.start..=src.end).contains(&n);
            let text = skin.ink(Ink::Text, fill);
            let decoration = state.read(cx).lines.get(&n);
            block = block.child(
                div()
                    .flex()
                    .items_start()
                    .gap(SPACE_6)
                    .px(SPACE_6)
                    .py(SPACE_2)
                    .bg(fill)
                    .child(
                        div()
                            .flex_shrink_0()
                            .ty(if target {
                                Role::CaptionStrong
                            } else {
                                Role::Caption
                            })
                            .mono()
                            .text_color(if target {
                                text
                            } else {
                                skin.ink(Ink::Muted, fill)
                            })
                            .child(format!("{n:>digits$}")),
                    )
                    .child(div().flex_shrink_0().mono().text_color(color).child(sign))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .mono()
                            .text_color(text)
                            .overflow_hidden()
                            .line_clamp(2)
                            .child(code(
                                row,
                                decoration.unwrap_or(&Decoration::default()),
                                fill,
                                skin,
                            )),
                    ),
            );
        }
        block
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn excerpt_context_stops_at_the_hunk_and_stays_on_one_side() {
        let patch = diffz_core::patch::parse_patch(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -4,4 +4,5 @@\n one\n-\told\n+\tnew\n+more\n next\n last\n@@ -9 +10 @@\n other\n", Default::default()).unwrap();
        let snapshot = Arc::new(Snapshot::new("test".into(), patch, None, vec![]));
        let registry = Arc::new(Registry::default());
        let lines = |side, start, end| {
            let source = Excerpt::new(
                &snapshot,
                &registry,
                &snapshot.patch.files[0].id,
                side,
                start,
                end,
            );
            source.lines().map(|(_, rows)| {
                rows.into_iter()
                    .map(|row| row.text.to_string())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(lines(Side::Left, 5, 5).unwrap(), ["one", "\told", "next"]);
        assert_eq!(lines(Side::Right, 5, 5).unwrap(), ["one", "\tnew", "more"]);
        assert_eq!(lines(Side::Right, 4, 8).unwrap(), ["more", "next", "last"]);
        assert_eq!(lines(Side::Right, 10, 10).unwrap(), ["other"]);
        for (start, end) in [(0, 5), (6, 5), (9, 9), (8, 10), (1, u32::MAX)] {
            assert!(lines(Side::Right, start, end).is_none());
        }
        assert!(lines(Side::Left, 8, 8).is_none());
    }

    #[test]
    fn excerpt_preserves_columns_and_bounds_shaping_at_a_character_boundary() {
        let display = display_line("\ta  b\t界 ");
        assert_eq!(display.text, "    a  b    界 ");
        assert_eq!(display.display_byte(1), 4);
        assert_eq!(display.display_byte(6), 12);
        assert_eq!(
            display_line(&"界".repeat(MAX_BYTES)).text.len(),
            MAX_BYTES / 3 * 3
        );
    }
}
