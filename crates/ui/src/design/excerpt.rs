//! A bounded slice of the diff, not a second source reader.
use super::{RADIUS_MD, RADIUS_SM, Role, SPACE_2, SPACE_4, SPACE_6, SPACE_8, TypeStyle as _};
use crate::theme::{Ink, Skin, Tone};
use diffz_core::{
    domain::{FileId, Side, Snapshot},
    layout::DisplayText,
    patch::{RowKind, RowRef, SideRows},
    presentation,
    registry::Registry,
    syntax::{self, Span},
};
use gpui_kit::IntoElement;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::{Role as A11yRole, base::ElementExt as _, prelude::*, *};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

mod suggestion;
pub use suggestion::*;

/// A change can be the entire signature, not just a word. Wrap inside
/// those runs as well as between the changed and unchanged parts.
pub(crate) fn signature_card(
    id: &'static str,
    label: String,
    segments: Vec<(String, bool)>,
    changed_fill: Hsla,
    skin: Skin,
) -> Div {
    let changed_ink = skin.ink(Ink::Text, changed_fill);
    div()
        .min_w_0()
        .flex_shrink_0()
        .rounded(RADIUS_MD)
        .border_1()
        .border_color(skin.border)
        .p(SPACE_8)
        .child(
            div()
                .id(id)
                .test_support()
                .aria_label(label)
                .flex()
                .flex_wrap()
                .items_start()
                .ty(Role::Body)
                .mono()
                .text_color(skin.ink(Ink::Text, skin.surface))
                .children(segments.into_iter().map(move |(text, changed)| {
                    div()
                        .min_w_0()
                        .max_w_full()
                        .whitespace_normal()
                        .when(changed, |d| {
                            d.bg(changed_fill)
                                .text_color(changed_ink)
                                .rounded(RADIUS_SM)
                        })
                        .child(text.clone())
                        .test_text(text)
                })),
        )
}

/// Callers verify the provider's path and revision before naming a file here.
#[derive(Clone)]
pub struct Excerpt {
    cache: ExcerptCache,
    snapshot: Arc<Snapshot>,
    registry: Arc<Registry>,
    file: FileId,
    side: Side,
    start: u32,
    end: u32,
}

impl Excerpt {
    pub fn new(
        cache: &ExcerptCache,
        snapshot: &Arc<Snapshot>,
        registry: &Arc<Registry>,
        file: &FileId,
        side: Side,
        start: u32,
        end: u32,
    ) -> Self {
        Self {
            cache: cache.clone(),
            snapshot: snapshot.clone(),
            registry: registry.clone(),
            file: file.clone(),
            side,
            start,
            end,
        }
    }

    pub fn replacement(&self, change: &diffz_core::review_details::Replacement) -> Option<Self> {
        let (start, end) = change.range(self.start, self.end)?;
        Some(Self {
            start,
            end,
            ..self.clone()
        })
    }

    fn locate(&self) -> Option<Located> {
        // A long range gives up context before it gives up its anchor.
        let first = self.start.saturating_sub(1).max(self.end.saturating_sub(2));
        let last = self.end.saturating_add(1).min(first.saturating_add(2));
        self.lines(first, last)
    }

    fn lines(&self, first: u32, last: u32) -> Option<Located> {
        let file = self
            .snapshot
            .patch
            .files
            .iter()
            .position(|f| f.id == self.file)?;
        let change = &self.snapshot.patch.files[file];
        let hunk = change.range_hunk(self.side, self.start, self.end)?;
        let key = (file, hunk, self.side);
        let mut cache = self.cache.sides.borrow_mut();
        let entry = if let Some(i) = cache
            .iter()
            .position(|e| e.snapshot == self.snapshot.id && e.key == key)
        {
            cache.remove(i)?
        } else {
            let rows = SideRows::index(&change.hunks[hunk], self.side)?;
            if cache.len() == MAX_SIDES {
                cache.pop_front();
            }
            CachedSide {
                snapshot: self.snapshot.id.clone(),
                key,
                rows,
                highlights: None,
                cost: None,
            }
        };
        let offsets = (first..=last)
            .filter_map(|n| entry.rows.offset(n))
            .collect();
        cache.push_back(entry);
        Some(Located {
            key,
            offsets,
            demand: RefCell::default(),
        })
    }

    fn location(
        &self,
        id: ElementId,
        exact: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Rc<Located>> {
        let key = format!(
            "excerpt-{}-{}-{:?}-{}-{}-{exact}",
            self.snapshot.id.0, self.file.0, self.side, self.start, self.end
        );
        let key = ElementId::NamedChild(Arc::new(id), key.into());
        let locate = || {
            let lines = if exact {
                self.lines(self.start, self.end)
            } else {
                self.locate()
            };
            (Rc::downgrade(&self.cache.sides), lines.map(Rc::new))
        };
        let state = window.use_keyed_state(key, cx, |_, _| locate());
        if state.read(cx).0.upgrade().is_none() {
            state.update(cx, |v, _| *v = locate());
        }
        state.read(cx).1.clone()
    }

    fn highlights(&self, located: &Located) -> Option<Entity<Highlights>> {
        self.cache
            .sides
            .borrow()
            .iter()
            .find(|e| e.snapshot == self.snapshot.id && e.key == located.key)
            .and_then(|e| e.highlights.clone())
    }

    fn observe(
        &self,
        located: &Located,
        requested: bool,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if bounds.intersect(&window.content_mask().bounds).is_empty() {
            located.demand.take();
        } else if self.cache.request(self, located, cx).is_some() && !requested {
            window.request_animation_frame();
        }
    }
}

type Key = (usize, usize, Side);
struct Located {
    key: Key,
    offsets: Vec<usize>,
    demand: RefCell<Option<Rc<Demand>>>,
}

/// The worker has the flag, not a vote in whether its result is still needed.
#[derive(Default)]
struct Demand(Arc<AtomicUsize>);

impl Drop for Demand {
    fn drop(&mut self) {
        self.0.store(1, Ordering::Relaxed);
    }
}

impl Located {
    fn rows<'a>(&'a self, snapshot: &'a Snapshot) -> impl Iterator<Item = RowRef<'a>> {
        let (file, hunk, _) = self.key;
        let rows = &snapshot.patch.files[file].hunks[hunk].rows;
        self.offsets.iter().map(|&i| rows.at(i))
    }
}

// One review owns the cache, not the cards. Keep a page plus a few reader
// hunks warm. Evicted cards keep their verified offsets and render plain.
const MAX_SIDES: usize = 24;
const MAX_LINES: usize = 96;
const MAX_JOBS: usize = 2;
#[derive(Clone, Default)]
pub struct ExcerptCache {
    sides: Rc<RefCell<VecDeque<CachedSide>>>,
    spent: Rc<Cell<usize>>,
    jobs: Rc<Cell<usize>>,
    waiting: Rc<RefCell<HashSet<AnyWeakEntity>>>,
}

// A cancelled or evicted reader still occupies a slot until its worker returns.
struct Job {
    jobs: Rc<Cell<usize>>,
    waiting: Weak<RefCell<HashSet<AnyWeakEntity>>>,
}

impl Job {
    // The initiating view can disappear before the worker returns. Wake the
    // readers directly; prepaint checks demand again before spending work.
    fn finish(self, cx: &AsyncApp) {
        let Some(waiting) = self.waiting.upgrade() else {
            return;
        };
        drop(self);
        if !waiting.borrow().is_empty() {
            let readers = waiting.take();
            cx.update(|cx| {
                for reader in readers {
                    if reader.is_upgradable() {
                        cx.notify(reader.entity_id());
                    }
                }
            });
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.jobs.set(self.jobs.get() - 1);
    }
}

// One parser input allowance across the lifetime of the review. Charge
// both sides for word pairing and a minimum per row for line allocations.
const WORK_BUDGET: usize = 256 * 1024;
struct CachedSide {
    snapshot: diffz_core::domain::SnapshotId,
    key: Key,
    rows: SideRows,
    highlights: Option<Entity<Highlights>>,
    cost: Option<usize>,
}

impl ExcerptCache {
    fn reserve<T: 'static>(&self, cost: usize, cx: &Context<T>) -> Option<Job> {
        if cost > WORK_BUDGET - self.spent.get() {
            return None;
        }
        if self.jobs.get() >= MAX_JOBS {
            let mut waiting = self.waiting.borrow_mut();
            waiting.retain(AnyWeakEntity::is_upgradable);
            waiting.insert(cx.weak_entity().into());
            return None;
        }
        self.spent.set(self.spent.get() + cost);
        self.jobs.set(self.jobs.get() + 1);
        Some(Job {
            jobs: self.jobs.clone(),
            waiting: Rc::downgrade(&self.waiting),
        })
    }

    fn request(
        &self,
        source: &Excerpt,
        located: &Located,
        cx: &mut App,
    ) -> Option<Entity<Highlights>> {
        let mut cache = self.sides.borrow_mut();
        let side = cache
            .iter_mut()
            .find(|e| e.snapshot == source.snapshot.id && e.key == located.key)?;
        let state = side
            .highlights
            .get_or_insert_with(|| cx.new(|_| Highlights::default()));
        let numbers = located
            .rows(&source.snapshot)
            .filter_map(|r| r.number(source.side));
        state.update(cx, |state, cx| {
            let demand = state.demand.upgrade().unwrap_or_else(|| {
                state.pending.clear();
                Rc::default()
            });
            state.demand = Rc::downgrade(&demand);
            located.demand.replace(Some(demand.clone()));
            for n in numbers {
                if state.lines.len() + state.pending.len() < MAX_LINES
                    && !state.lines.contains_key(&n)
                {
                    state.pending.insert(n);
                }
            }
            if !state.running && !state.pending.is_empty() {
                let cost = *side.cost.get_or_insert_with(|| {
                    let (file, hunk, _) = located.key;
                    source.snapshot.patch.files[file].hunks[hunk]
                        .rows
                        .iter()
                        .map(|row| row.text().len() + 4)
                        .sum()
                });
                if let Some(slot) = self.reserve(cost, cx) {
                    state.load(source, located.key, demand.0.clone(), slot, cx);
                }
            }
        });
        Some(state.clone())
    }
}

#[derive(Default)]
struct Decoration {
    spans: Vec<Span>,
    words: Vec<Range<usize>>,
}

#[derive(Default)]
struct Highlights {
    lines: HashMap<u32, Decoration>,
    pending: HashSet<u32>,
    running: bool,
    demand: Weak<Demand>,
}

impl Drop for Highlights {
    fn drop(&mut self) {
        if let Some(demand) = self.demand.upgrade() {
            demand.0.store(1, Ordering::Relaxed);
        }
    }
}

impl Highlights {
    fn load(
        &mut self,
        source: &Excerpt,
        (file, index, side): Key,
        cancel: Arc<AtomicUsize>,
        slot: Job,
        cx: &mut Context<Self>,
    ) {
        self.running = true;
        let snapshot = source.snapshot.clone();
        let registry = source.registry.clone();
        cx.spawn(async move |this, cx| {
            // Collect the whole frame's requests before starting the parser.
            let Ok(numbers) = this.update(cx, |state, _| {
                let requested = std::mem::take(&mut state.pending);
                for &n in &requested {
                    state.lines.insert(n, Decoration::default());
                }
                requested
            }) else {
                slot.finish(cx);
                return;
            };
            let job = cancel.clone();
            let lines = cx
                .background_spawn(async move {
                    let mut out: HashMap<_, _> = numbers
                        .into_iter()
                        .map(|n| (n, Decoration::default()))
                        .collect();
                    if cancel.load(Ordering::Relaxed) != 0 {
                        return out;
                    }
                    let file = &snapshot.patch.files[file];
                    let hunk = &file.hunks[index];
                    for (n, spans) in
                        syntax::highlight_hunk(&registry, &file.display_path(), hunk, side, &cancel)
                    {
                        if let Some(line) = out.get_mut(&n) {
                            line.spans = spans
                                .into_iter()
                                .take_while(|s| s.bytes.start < MAX_BYTES)
                                .take(MAX_BYTES)
                                .collect();
                        }
                    }
                    for (old, new) in presentation::word_pairs(hunk) {
                        if cancel.load(Ordering::Relaxed) != 0 {
                            break;
                        }
                        let row = if side == Side::Left { old } else { new };
                        if let Some(line) = row.number(side).and_then(|n| out.get_mut(&n)) {
                            let (left, right) =
                                diffz_core::inline::word_diff(old.text(), new.text());
                            line.words = if side == Side::Left { left } else { right };
                        }
                    }
                    out
                })
                .await;
            slot.finish(cx);
            let _ = this.update(cx, |state, cx| {
                state.running = false;
                if job.load(Ordering::Relaxed) == 0 {
                    state.lines.extend(lines);
                } else {
                    for n in lines.keys() {
                        state.lines.remove(n);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Bound shaping independently of the size of an individual patch line.
const MAX_BYTES: usize = 512;
fn code(row: RowRef<'_>, decoration: &Decoration, fill: Hsla, skin: Skin) -> StyledText {
    let display = display_line(row.text());
    let styles = code_styles(
        row.text(),
        &display,
        &decoration.spans,
        &decoration.words,
        if row.kind == RowKind::Removed {
            skin.removed_word
        } else {
            skin.added_word
        },
        fill,
        skin,
    );
    let mut text = display.text;
    if row.text().len() > MAX_BYTES {
        text.push('…');
    }
    StyledText::new(text).with_highlights(styles)
}

fn code_styles(
    source: &str,
    display: &DisplayText,
    spans: &[Span],
    highlights: &[Range<usize>],
    highlight_fill: Hsla,
    fill: Hsla,
    skin: Skin,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let end = display.source_byte(display.text.len());
    let mut edges = vec![0, end];
    // Split overlaps before expanding tabs: GPUI needs disjoint display ranges
    // and a selection or word change can cut through a token.
    for range in spans.iter().map(|s| &s.bytes).chain(highlights) {
        if range.start < end && source.get(range.clone()).is_some() {
            edges.extend([range.start, range.end.min(end)]);
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut styles = Vec::new();
    for pair in edges.windows(2) {
        let at = pair[0];
        let bg = highlights
            .get(highlights.partition_point(|w| w.end <= at))
            .filter(|w| w.contains(&at))
            .map(|_| highlight_fill);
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
    styles
}

fn line_colors(kind: RowKind, skin: Skin) -> (Hsla, &'static str, Hsla) {
    match kind {
        RowKind::Added => (skin.added, "+", skin.tone_ink(Tone::Ok, skin.added)),
        RowKind::Removed => (skin.removed, "−", skin.tone_ink(Tone::Danger, skin.removed)),
        RowKind::Context => (skin.base, " ", skin.ink(Ink::Muted, skin.base)),
    }
}

fn display_line(text: &str) -> DisplayText {
    let end = text.floor_char_boundary(text.len().min(MAX_BYTES));
    DisplayText::new(&text[..end], 4)
}

/// Show both sides together when a review needs the signed change around a line.
pub(crate) fn patch_excerpt(
    id: &'static str,
    hunk: &diffz_core::patch::Hunk,
    target: usize,
    skin: Skin,
) -> AnyElement {
    let rows = &hunk.rows;
    const WINDOW: usize = 4;
    let first = target
        .saturating_sub(2)
        .min(rows.len().saturating_sub(WINDOW));
    let last = (first + WINDOW).min(rows.len());
    let mut block = div()
        .id(id)
        .test_support()
        .v_flex()
        .flex_shrink_0()
        .rounded(RADIUS_SM)
        .border_1()
        .border_color(skin.border)
        .overflow_hidden();
    for index in first..last {
        let line = rows.at(index);
        let text = display_line(line.text()).text;
        let fill = match line.kind {
            RowKind::Added => skin.added,
            RowKind::Removed => skin.removed,
            RowKind::Context => skin.surface,
        };
        let ink = skin.ink(Ink::Text, fill);
        let muted = skin.ink(Ink::Muted, fill);
        let sign = match line.kind {
            RowKind::Added => "+",
            RowKind::Removed => "-",
            RowKind::Context => " ",
        };
        let old = line.old_line().map(|n| n.to_string()).unwrap_or_default();
        let new = line.new_line().map(|n| n.to_string()).unwrap_or_default();
        let is_target = index == target;
        let old_label = if old.is_empty() { "—" } else { old.as_str() };
        let new_label = if new.is_empty() { "—" } else { new.as_str() };
        let mut el = div()
            .id(("patch-excerpt-row", index))
            .test_support()
            .aria_label(format!(
                "Old {old_label} · New {new_label} · {sign} {}",
                text
            ))
            .h_flex()
            .items_start()
            .gap(SPACE_4)
            .px(SPACE_4)
            .py(SPACE_2)
            .bg(fill)
            .when(is_target, |d| d.border_l_1().border_color(skin.accent));
        el = el
            .child(
                div()
                    .w(px(32.))
                    .flex_shrink_0()
                    .ty(Role::Body)
                    .mono()
                    .text_color(muted)
                    .child(old),
            )
            .child(
                div()
                    .w(px(32.))
                    .flex_shrink_0()
                    .ty(Role::Body)
                    .mono()
                    .text_color(muted)
                    .child(new),
            )
            .child(
                div()
                    .w(SPACE_8)
                    .flex_shrink_0()
                    .ty(Role::Body)
                    .mono()
                    .text_color(ink)
                    .child(sign),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .ty(Role::Body)
                    .mono()
                    .text_color(ink)
                    .child(text),
            );
        block = block.child(el);
    }
    block.into_any_element()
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
        let location = self
            .source
            .as_ref()
            .and_then(|src| src.location(self.id, false, window, cx));
        let Some((src, located)) = self.source.as_ref().zip(location) else {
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
        let digits = located
            .rows(&src.snapshot)
            .last()
            .and_then(|r| r.number(side))
            .unwrap()
            .to_string()
            .len();
        let state = src.highlights(&located);
        let mut block = frame
            .role(A11yRole::Group)
            .aria_label(format!("Code excerpt, {}", side.span(src.start, src.end)));
        for row in located.rows(&src.snapshot) {
            let n = row.number(side).unwrap();
            let (fill, sign, color) = line_colors(row.kind, skin);
            let target = (src.start..=src.end).contains(&n);
            let text = skin.ink(Ink::Text, fill);
            let decoration = state.as_ref().and_then(|v| v.read(cx).lines.get(&n));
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
                            .text_ellipsis()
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
        let src = src.clone();
        block.on_prepaint(move |bounds, window, cx| {
            src.observe(&located, state.is_some(), bounds, window, cx);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use gpui_kit::test::TestWindowExt;

    #[gpui_kit::test]
    fn shared_hunk_is_indexed_and_decorated_once_across_cards_and_reopens(cx: &mut TestAppContext) {
        struct Counter(Arc<AtomicUsize>);
        impl diffz_core::registry::LanguageProvider for Counter {
            fn claim(&self, _: &str) -> Option<(&str, u8)> {
                Some(("test", 1))
            }
            fn highlight(&self, _: &str, source: &str, _: &AtomicUsize) -> Option<Vec<Vec<Span>>> {
                assert_eq!(source.lines().count(), 12_500);
                self.0.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
        let patch = format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -0,0 +1,12500 @@\n{}@@ -0,0 +12502 @@\n+not requested\n",
            "+let x = 12345;\n".repeat(12_500)
        );
        let patch = diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
        let snapshot = Arc::new(Snapshot::new("test".into(), patch, None, vec![]));
        let calls = Arc::new(AtomicUsize::default());
        let mut registry = Registry::default();
        registry.add_language(Arc::new(Counter(calls.clone())));
        let cache = ExcerptCache::default();
        let src = Excerpt::new(
            &cache,
            &snapshot,
            &Arc::new(registry),
            &snapshot.patch.files[0].id,
            Side::Right,
            12_499,
            12_499,
        );
        let locations: Vec<_> = (0..20).map(|_| src.locate().unwrap()).collect();
        for _ in 0..2 {
            cx.update(|cx| {
                for location in &locations {
                    assert_eq!(location.offsets, [12_497, 12_498, 12_499]);
                    cache.request(&src, location, cx).unwrap();
                }
            });
            cx.run_until_parked();
            assert_eq!(cache.sides.borrow().len(), 1);
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        }
        let cancel = cx.update(|cx| {
            let cache = cache.sides.borrow();
            let h = cache[0].highlights.as_ref().unwrap().read(cx);
            assert_eq!(h.lines.len(), 3);
            h.demand.upgrade().unwrap().0.clone()
        });
        drop(src);
        drop(cache);
        cx.update(|_| {});
        assert_ne!(cancel.load(Ordering::Relaxed), 0);
    }

    #[gpui_kit::test]
    fn evicting_both_holders_before_dispatch_wakes_the_waiting_hunk(cx: &mut TestAppContext) {
        let patch = diffz_core::patch::parse_patch(
            b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n a\n@@ -3 +3 @@\n b\n@@ -5 +5 @@\n c\n",
            Default::default(),
        ).unwrap();
        let snapshot = Arc::new(Snapshot::new("test".into(), patch, None, vec![]));
        let cache = ExcerptCache::default();
        let source = |n| {
            Excerpt::new(
                &cache,
                &snapshot,
                &Arc::new(Registry::default()),
                &snapshot.patch.files[0].id,
                Side::Right,
                n,
                n,
            )
        };
        let (waiting, _observe) = cx.update(|cx| {
            for n in [1, 3] {
                let src = source(n);
                cache.request(&src, &src.locate().unwrap(), cx).unwrap();
            }
            let src = source(5);
            let located = src.locate().unwrap();
            let waiting = cache.request(&src, &located, cx).unwrap();
            assert!(!waiting.read(cx).running);
            cache.sides.borrow_mut().drain(..2);
            assert_eq!(cache.jobs.get(), MAX_JOBS);
            let observe = cx.observe(&waiting, move |_, cx| {
                src.cache.request(&src, &located, cx);
            });
            (waiting, observe)
        });
        cx.run_until_parked();
        assert!(waiting.read_with(cx, |s, _| !s.running && s.lines.contains_key(&5)));
        assert_eq!(cache.jobs.get(), 0);
        assert_eq!(cache.spent.get(), 3 * 5);
    }

    #[gpui_kit::test]
    fn only_visible_cards_request_work_and_distinct_hunks_share_one_budget(
        cx: &mut TestAppContext,
    ) {
        struct Cards(Vec<Excerpt>, ScrollHandle);
        impl Render for Cards {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .id("list")
                    .w(px(280.))
                    .h(px(80.))
                    .overflow_y_scroll()
                    .track_scroll(&self.1)
                    .children(self.0.iter().enumerate().map(|(i, src)| {
                        div().h(px(100.)).child(excerpt(
                            ("example", i),
                            Some(src.clone()),
                            Skin::new(true),
                        ))
                    }))
            }
        }
        let mut patch = String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n");
        let mut lines = Vec::new();
        for i in 0..20 {
            let n = 1 + i * 12501;
            lines.push(n);
            patch.push_str(&format!(
                "@@ -0,0 +{n},12500 @@\n{}",
                "+let x = 12345;\n".repeat(12500)
            ));
        }
        let patch = diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
        let snapshot = Arc::new(Snapshot::new("test".into(), patch, None, vec![]));
        let registry = Arc::new(Registry::default());
        let cache = ExcerptCache::default();
        let sources = lines
            .into_iter()
            .map(|n| {
                Excerpt::new(
                    &cache,
                    &snapshot,
                    &registry,
                    &snapshot.patch.files[0].id,
                    Side::Right,
                    n,
                    n,
                )
            })
            .collect();
        let scroll = ScrollHandle::new();
        let (cards, visual) = cx.add_window_view(|_, _| Cards(Vec::new(), scroll.clone()));
        let (first, cost) = visual.update(|w, cx| {
            cards.update(cx, |cards, cx| {
                cards.0 = sources;
                cx.notify();
            });
            w.render_frame(cx);
            let first = {
                let sides = cache.sides.borrow();
                assert_eq!(sides.len(), 20);
                assert!(sides.iter().skip(1).all(|s| s.highlights.is_none()));
                sides[0].highlights.clone().unwrap()
            };
            let cost = cache.spent.get();
            assert!(cost > WORK_BUDGET / 2 && cost <= WORK_BUDGET);
            assert!(first.read(cx).running);
            let cancel = first.read(cx).demand.upgrade().unwrap().0.clone();
            assert_eq!(cancel.load(Ordering::Relaxed), 0);
            // Scroll away before the worker completes. A mounted but clipped
            // card must release its demand, even though the cache survives.
            scroll.set_offset(point(px(0.), px(-1900.)));
            w.render_frame(cx);
            assert_ne!(cancel.load(Ordering::Relaxed), 0);
            (first, cost)
        });
        visual.run_until_parked();
        visual.update(|_, cx| {
            assert!(!first.read(cx).running && first.read(cx).lines.is_empty());
            let sides = cache.sides.borrow();
            let last = sides.back().unwrap().highlights.as_ref().unwrap().read(cx);
            assert!(last.lines.is_empty() && !last.running);
            assert_eq!(cache.spent.get(), cost);
        });
    }

    #[test]
    fn last_visible_reader_cancels_an_in_flight_parser() {
        use std::sync::Barrier;
        struct Waiting(Arc<Barrier>);
        impl diffz_core::registry::LanguageProvider for Waiting {
            fn claim(&self, _: &str) -> Option<(&str, u8)> {
                Some(("test", 1))
            }
            fn highlight(&self, _: &str, _: &str, cancel: &AtomicUsize) -> Option<Vec<Vec<Span>>> {
                assert_eq!(cancel.load(Ordering::Relaxed), 0);
                self.0.wait();
                self.0.wait();
                assert_ne!(cancel.load(Ordering::Relaxed), 0);
                None
            }
        }
        let gate = Arc::new(Barrier::new(2));
        let mut registry = Registry::default();
        registry.add_language(Arc::new(Waiting(gate.clone())));
        let reader = Rc::new(Demand::default());
        let other = reader.clone();
        let flag = reader.0.clone();
        drop(reader);
        let worker = std::thread::spawn(move || registry.highlight("a.rs", "fn x() {}", &flag));
        gate.wait();
        drop(other);
        gate.wait();
        worker.join().unwrap();
    }

    #[test]
    fn indexing_is_bounded_and_refuses_ambiguous_or_inconsistent_rows() {
        let mut patch = String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n");
        for n in 1..=MAX_SIDES + 1 {
            patch.push_str(&format!("@@ -{n} +{n} @@\n context\n"));
        }
        let mut patch =
            diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
        let cache = ExcerptCache::default();
        let registry = Arc::new(Registry::default());
        let locate = |cache: &ExcerptCache, patch, n| {
            let snapshot = Arc::new(Snapshot::new("test".into(), patch, None, vec![]));
            Excerpt::new(
                cache,
                &snapshot,
                &registry,
                &snapshot.patch.files[0].id,
                Side::Right,
                n,
                n,
            )
            .locate()
        };
        for n in 1..=MAX_SIDES + 1 {
            assert!(locate(&cache, patch.clone(), n as u32).is_some());
        }
        assert_eq!(cache.sides.borrow().len(), MAX_SIDES);
        assert_eq!(cache.sides.borrow()[0].key.1, 1);
        patch.files[0].hunks[0].rows.make_mut()[0].set_new_line(Some(2));
        assert!(locate(&ExcerptCache::default(), patch.clone(), 1).is_none());
        patch.files[0].hunks[0].new_start = 2;
        assert!(locate(&ExcerptCache::default(), patch, 2).is_none());
    }

    #[test]
    fn excerpt_context_stops_at_the_hunk_and_stays_on_one_side() {
        let patch = diffz_core::patch::parse_patch(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -4,4 +4,5 @@\n one\n-\told\n+\tnew\n+more\n next\n last\n@@ -9 +10 @@\n other\n", Default::default()).unwrap();
        let snapshot = Arc::new(Snapshot::new("test".into(), patch, None, vec![]));
        let registry = Arc::new(Registry::default());
        let lines = |side, start, end| {
            let source = Excerpt::new(
                &ExcerptCache::default(),
                &snapshot,
                &registry,
                &snapshot.patch.files[0].id,
                side,
                start,
                end,
            );
            source.locate().map(|location| {
                location
                    .rows(&snapshot)
                    .map(|row| row.text().to_string())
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
