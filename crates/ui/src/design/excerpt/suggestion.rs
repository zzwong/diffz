//! A replacement uses the anchor itself, not the excerpt's context or word pairs.
use super::*;
use crate::{design::note, theme::Ground};
mod selection;
use selection::ChangeText;

/// A short fence can repeat thousands of original lines. Limit layout across
/// the whole reader, independently of the review's syntax budget. Never draw
/// a prefix of a replacement as if it were the whole change.
#[derive(Clone)]
pub struct Suggestions {
    cache: ExcerptCache,
    registry: Arc<Registry>,
    skin: Skin,
    remaining: Rc<Cell<usize>>,
    blocks: Rc<Cell<usize>>,
    selections: Rc<RefCell<selection::ReadingOrder>>,
}

impl Suggestions {
    pub fn new(cache: &ExcerptCache, registry: &Arc<Registry>, skin: Skin) -> Self {
        Self {
            cache: cache.clone(),
            registry: registry.clone(),
            skin,
            remaining: Rc::new(Cell::new(2 * 1024 * 1024)),
            blocks: Rc::default(),
            selections: Rc::default(),
        }
    }

    /// Keep the terminator on each proposed line: no lines means deletion, while
    /// one newline replaces the target with a blank line.
    pub fn change(
        &self,
        id: impl Into<ElementId>,
        source: Option<Excerpt>,
        path: &str,
        replacement: Arc<str>,
    ) -> Option<AnyElement> {
        // Bound even empty changes and repeated lookups of the same large
        // target. Keep the prose after the last change in reading order.
        const MAX_BLOCKS: usize = 128;
        let index = self.blocks.get();
        self.blocks.set(index + 1);
        if index >= MAX_BLOCKS {
            return (index == MAX_BLOCKS).then(|| {
                note(
                    id,
                    format!("This thread shows at most {MAX_BLOCKS} suggested changes."),
                    self.skin,
                    Ground::Raised,
                )
                .into_any_element()
            });
        }
        Some(
            SuggestedChange {
                id: id.into(),
                source,
                reader: self.clone(),
                path: path.into(),
                replacement,
            }
            .into_any_element(),
        )
    }

    fn fits(&self, original: Option<(&Excerpt, &Located)>, text: &str) -> bool {
        // Charge a minimum for every row, including empty lines.
        let mut cost = text.len();
        if cost > self.remaining.get() {
            return false;
        }
        cost += 128 * text.lines().count();
        if let Some((src, located)) = original {
            for row in located.rows(&src.snapshot) {
                cost += 128 + row.text().len();
                if cost > self.remaining.get() {
                    return false;
                }
            }
        }
        let Some(left) = self.remaining.get().checked_sub(cost) else {
            return false;
        };
        self.remaining.set(left);
        true
    }
}

#[derive(IntoElement)]
struct SuggestedChange {
    id: ElementId,
    source: Option<Excerpt>,
    reader: Suggestions,
    path: String,
    replacement: Arc<str>,
}

// The same comment ID can acquire a different body without a new patch ID.
struct Proposal {
    text: Arc<str>,
    path: String,
    review: Weak<Cell<usize>>,
    demand: Option<Demand>,
    spans: Option<Vec<Vec<Span>>>,
}

impl Proposal {
    fn request(&mut self, cache: &ExcerptCache, registry: &Arc<Registry>, cx: &mut Context<Self>) {
        if self.demand.is_some() || self.spans.is_some() || self.text.len() > WORK_BUDGET {
            return;
        }
        let cost = self.text.len() + 4 * self.text.lines().count();
        let Some(slot) = cache.reserve(cost, cx) else {
            return;
        };
        let cancel = self.demand.insert(Demand::default()).0.clone();
        let registry = registry.clone();
        let path = self.path.clone();
        let text = self.text.clone();
        cx.spawn(async move |this, cx| {
            let job = cancel.clone();
            let spans = cx
                .background_spawn(async move {
                    registry
                        .highlight(&path, &text, &cancel)
                        .into_iter()
                        .take(MAX_LINES)
                        .collect()
                })
                .await;
            slot.finish(cx);
            let _ = this.update(cx, |state, cx| {
                if job.load(Ordering::Relaxed) == 0 {
                    state.spans = Some(spans);
                    state.demand = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn line(
    change: &mut ChangeText,
    text: &str,
    ending: &str,
    kind: RowKind,
    spans: &[Span],
    skin: Skin,
) -> Div {
    let (fill, sign, color) = line_colors(kind, skin);
    div()
        .flex()
        .items_start()
        .gap(SPACE_6)
        .px(SPACE_6)
        .py(SPACE_2)
        .bg(fill)
        .mono()
        .child(div().flex_shrink_0().text_color(color).child(sign))
        .child(
            change
                .row(text, ending, spans, fill, skin)
                .text_color(skin.ink(Ink::Text, fill)),
        )
}

impl SuggestedChange {
    fn removed(
        &self,
        change: &mut ChangeText,
        src: &Excerpt,
        located: Rc<Located>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let state = src.highlights(&located);
        let lines = located.rows(&src.snapshot).map(|row| {
            let n = row.number(src.side).unwrap();
            let spans = state.as_ref().and_then(|v| v.read(cx).lines.get(&n));
            line(
                change,
                row.text(),
                // Even a removal at EOF needs a separator before the additions.
                if row.ending == diffz_core::domain::LineEnding::CrLf {
                    "\r\n"
                } else {
                    "\n"
                },
                RowKind::Removed,
                spans.map_or(&[], |d| &d.spans),
                self.reader.skin,
            )
        });
        let src = src.clone();
        div()
            .id("removed")
            .test_support()
            .children(lines)
            .on_prepaint(move |bounds, window, cx| {
                src.observe(&located, state.is_some(), bounds, window, cx);
            })
    }

    fn added(
        &self,
        change: &mut ChangeText,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let key = ElementId::NamedChild(Arc::new(self.id.clone()), "proposal".into());
        let new = || Proposal {
            text: self.replacement.clone(),
            path: self.path.clone(),
            review: Rc::downgrade(&self.reader.cache.spent),
            demand: None,
            spans: None,
        };
        let state = window.use_keyed_state(key, cx, |_, _| new());
        let current = state.read(cx);
        if current.text != self.replacement
            || current.path != self.path
            || current.review.upgrade().is_none()
        {
            state.update(cx, |p, _| *p = new());
        }
        let lines = self
            .replacement
            .split_inclusive('\n')
            .enumerate()
            .map(|(i, raw)| {
                let text = raw.lines().next().unwrap();
                let spans = state.read(cx).spans.as_ref().and_then(|s| s.get(i));
                line(
                    change,
                    text,
                    &raw[text.len()..],
                    RowKind::Added,
                    spans.map_or(&[], Vec::as_slice),
                    self.reader.skin,
                )
            });
        let cache = self.reader.cache.clone();
        let registry = self.reader.registry.clone();
        div()
            .id("added")
            .test_support()
            .children(lines)
            .on_prepaint(move |bounds, window, cx| {
                state.update(cx, |p, cx| {
                    if bounds.intersect(&window.content_mask().bounds).is_empty() {
                        p.demand = None;
                    } else {
                        p.request(&cache, &registry, cx);
                    }
                });
            })
    }
}

impl RenderOnce for SuggestedChange {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let skin = self.reader.skin;
        let located = self
            .source
            .as_ref()
            .and_then(|src| src.location(self.id.clone(), true, window, cx));
        let fits = self.reader.fits(
            self.source.as_ref().zip(located.as_deref()),
            &self.replacement,
        );
        let deletion = self.replacement.is_empty();
        let note = match (fits, located.is_some(), deletion) {
            (false, _, _) => Some("This change exceeds the thread’s display limit."),
            (true, true, _) => None,
            (true, false, true) => {
                Some("Deletion. The original lines could not be verified in this diff.")
            }
            (true, false, false) => {
                Some("Only additions shown. The original lines could not be verified in this diff.")
            }
        };
        let title = "Suggested change";
        div()
            .id(self.id.clone())
            .test_support()
            .role(A11yRole::Group)
            .aria_label(title)
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(RADIUS_SM)
            .bg(skin.base)
            .ty(Role::Caption)
            .child(
                div()
                    .px(SPACE_6)
                    .py(SPACE_2)
                    .ty(Role::CaptionStrong)
                    .text_color(skin.ink(Ink::Text, skin.base))
                    .child(title),
            )
            .when_some(note, |d, note| {
                d.child(
                    div()
                        .px(SPACE_6)
                        .py(SPACE_2)
                        .ty(Role::Caption)
                        .text_color(skin.ink(Ink::Muted, skin.base))
                        .child(note),
                )
            })
            .when(fits && (located.is_some() || !deletion), |d| {
                let (mut change, state, order) = self.reader.selection(self.id.clone(), window, cx);
                d.child(
                    div()
                        .relative()
                        .when_some(self.source.as_ref().zip(located), |d, (src, located)| {
                            d.child(self.removed(&mut change, src, located, cx))
                        })
                        .when(!deletion, |d| d.child(self.added(&mut change, window, cx)))
                        .child(change.layer(state, order)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use gpui_kit::test::TestWindowExt;

    #[test]
    fn mixed_suggestion_styles_read_inside_and_outside_partial_tokens() {
        use crate::theme::to_rgb;
        let mut custom = Skin::new(true);
        custom.selection = rgb(0x777777).into();
        let text = "\tkeyword end";
        let display = DisplayText::new(text, 4);
        for skin in [Skin::new(true), Skin::new(false), custom] {
            for kind in [RowKind::Added, RowKind::Removed] {
                let fill = line_colors(kind, skin).0;
                for token in syntax::Token::ALL {
                    let spans = [Span { bytes: 1..8, token }];
                    let change = ChangeText::new(3..10);
                    let styles = change.styles(text, &display, &spans, fill, skin);
                    for i in 0..display.text.len() {
                        let (_, style) =
                            styles.iter().find(|(range, _)| range.contains(&i)).unwrap();
                        let selected = (6..13).contains(&i);
                        let ground = if selected { skin.selection } else { fill };
                        let color = style.color.unwrap();
                        let ratio = to_rgb(color).contrast_ratio(to_rgb(ground));
                        assert!(ratio >= 4.5, "{kind:?} {token:?} at {i}: {ratio}");
                        assert_eq!(style.background_color, selected.then_some(skin.selection));
                        assert_eq!(
                            color,
                            if (4..11).contains(&i) {
                                skin.token_ink(token, ground)
                            } else {
                                skin.ink(Ink::Text, ground)
                            }
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn repeated_empty_blocks_end_with_one_notice() {
        let reader = Suggestions::new(
            &ExcerptCache::default(),
            &Arc::new(Registry::default()),
            Skin::new(true),
        );
        assert_eq!(
            (0..200usize)
                .filter_map(|i| reader.change(("unavailable", i), None, "a.rs", "".into()))
                .count(),
            129
        );
    }

    #[test]
    fn exact_targets_keep_every_line_on_one_side_or_show_no_removals() {
        let patch = diffz_core::patch::parse_patch(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,6 +1,6 @@\n before\n one\n-\told \n+\tnew \n \n last\n after\n@@ -9 +9 @@\n other\n", Default::default()).unwrap();
        let snapshot = Arc::new(Snapshot::new("Review".into(), patch, None, vec![]));
        let registry = Arc::new(Registry::default());
        let cache = ExcerptCache::default();
        for (side, middle) in [(Side::Left, "\told "), (Side::Right, "\tnew ")] {
            let mut src = Excerpt::new(
                &cache,
                &snapshot,
                &registry,
                &snapshot.patch.files[0].id,
                side,
                2,
                5,
            );
            let exact = src.lines(src.start, src.end).unwrap();
            let text: Vec<_> = exact.rows(&snapshot).map(|row| row.text()).collect();
            assert_eq!(text, ["one", middle, "", "last"]);
            let reader = Suggestions::new(&cache, &registry, Skin::new(false));
            reader.remaining.set(4 * 128 + 16);
            assert!(!reader.fits(Some((&src, &exact)), "new\n"));
            assert!(reader.fits(Some((&src, &exact)), ""));
            assert!(!reader.fits(None, "\n"));
            src.end = 9;
            assert!(src.lines(src.start, src.end).is_none());
        }
    }

    #[gpui_kit::test]
    fn suggestion_syntax_retries_when_both_holders_disappear(cx: &mut TestAppContext) {
        let cache = ExcerptCache::default();
        let registry = Arc::new(Registry::default());
        let (waiting, _observe) = cx.update(|cx| {
            let proposal = || Proposal {
                text: "let a = 1;\n".into(),
                path: "a.rs".into(),
                review: Rc::downgrade(&cache.spent),
                demand: None,
                spans: None,
            };
            let holders = [cx.new(|_| proposal()), cx.new(|_| proposal())];
            let waiting = cx.new(|_| proposal());
            for p in holders.iter().chain([&waiting, &waiting]) {
                p.update(cx, |p, cx| p.request(&cache, &registry, cx));
            }
            assert_eq!(cache.jobs.get(), MAX_JOBS);
            assert!(waiting.read(cx).demand.is_none());
            drop(holders);
            // Only a notification of the waiting reader can trigger another request.
            let cache = cache.clone();
            let observe = cx.observe(&waiting, move |p, cx| {
                p.update(cx, |p, cx| p.request(&cache, &registry, cx));
            });
            (waiting, observe)
        });
        cx.run_until_parked();
        assert!(waiting.read_with(cx, |p, _| p.spans.is_some()));
        assert_eq!(cache.jobs.get(), 0);
        assert_eq!(cache.spent.get(), 3 * 15);
    }

    #[gpui_kit::test]
    fn suggestion_syntax_is_visible_only_cancellable_and_charged_to_the_review(
        cx: &mut TestAppContext,
    ) {
        struct Counter(Arc<AtomicUsize>);
        impl diffz_core::registry::LanguageProvider for Counter {
            fn claim(&self, _: &str) -> Option<(&str, u8)> {
                Some(("test", 1))
            }
            fn highlight(&self, _: &str, source: &str, _: &AtomicUsize) -> Option<Vec<Vec<Span>>> {
                assert_eq!(source, "let a = 1;\n");
                self.0.fetch_add(1, Ordering::Relaxed);
                None
            }
        }
        struct Sample(ExcerptCache, ScrollHandle, Arc<Registry>);
        impl Render for Sample {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let reader = Suggestions::new(&self.0, &self.2, Skin::new(true));
                div()
                    .id("pane")
                    .w(px(280.))
                    .h(px(80.))
                    .overflow_y_scroll()
                    .track_scroll(&self.1)
                    .child(div().h(px(100.)))
                    .children(reader.change("change", None, "a.rs", "let a = 1;\n".into()))
            }
        }
        let cache = ExcerptCache::default();
        let scroll = ScrollHandle::new();
        let calls = Arc::new(AtomicUsize::default());
        let mut registry = Registry::default();
        registry.add_language(Arc::new(Counter(calls.clone())));
        let (_, visual) =
            cx.add_window_view(|_, _| Sample(cache.clone(), scroll.clone(), Arc::new(registry)));
        visual.update(|w, cx| {
            w.render_frame(cx);
            assert_eq!(cache.spent.get(), 0);
            scroll.set_offset(point(px(0.), px(-100.)));
            w.render_frame(cx);
            assert_eq!(cache.jobs.get(), 1);
            scroll.set_offset(point(px(0.), px(0.)));
            w.render_frame(cx);
        });
        visual.run_until_parked();
        assert_eq!(cache.jobs.get(), 0);
        assert_eq!(cache.spent.get(), 15);
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        scroll.set_offset(point(px(0.), px(-100.)));
        for _ in 0..2 {
            visual.update(|w, cx| w.render_frame(cx));
            visual.run_until_parked();
            assert_eq!(calls.load(Ordering::Relaxed), 1);
            assert_eq!(cache.spent.get(), 30);
        }
        visual.update(|_, cx| {
            cx.new(|cx| assert!(cache.reserve(WORK_BUDGET, cx).is_none()));
            assert!(cache.waiting.borrow().is_empty());
        });
    }
}
