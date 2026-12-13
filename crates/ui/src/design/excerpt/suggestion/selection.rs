//! The signs and the expanded tabs belong to the layout, not the clipboard.
use super::*;
use gpui_kit::base::{
    TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
    text::{TextView, TextViewState},
};

#[derive(Default)]
pub(super) struct ReadingOrder {
    prose_count: u64,
    fragments: Vec<Fragment>,
}

enum Fragment {
    Prose(Entity<TextViewState>),
    Change(Entity<Selection>),
}

#[derive(IntoElement)]
struct Paragraph {
    reader: Suggestions,
    id: ElementId,
    source: SharedString,
    ground: Ground,
}

impl RenderOnce for Paragraph {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, cx| {
            TextViewState::markdown(&self.source, cx)
        });
        state.update(cx, |view, cx| view.set_text(&self.source, cx));
        let mut order = self.reader.selections.borrow_mut();
        order.prose_count += 1;
        order.fragments.push(Fragment::Prose(state.clone()));
        crate::design::prose(TextView::new(&state), self.reader.skin, self.ground).ty(Role::Body)
    }
}

impl Suggestions {
    pub fn paragraph(&self, id: impl Into<ElementId>, source: &str, ground: Ground) -> AnyElement {
        Paragraph {
            reader: self.clone(),
            id: id.into(),
            source: source.to_owned().into(),
            ground,
        }
        .into_any_element()
    }

    pub(super) fn selection(
        &self,
        id: ElementId,
        window: &mut Window,
        cx: &mut App,
    ) -> (ChangeText, Entity<Selection>, u64) {
        let key = ElementId::NamedChild(Arc::new(id), "selection".into());
        let state = window.use_keyed_state(key, cx, Selection::new);
        let selected = state.read(cx).range(cx);
        let mut order = self.selections.borrow_mut();
        order.fragments.push(Fragment::Change(state.clone()));
        // TextViews take consecutive one-based positions. A change occupies
        // the gap after the preceding view, including gap zero. The inclusive
        // interval admits all changes in that gap; their layouts clip each
        // to the actual gesture. Only the fragment list orders ties for Copy.
        (ChangeText::new(selected), state, order.prose_count)
    }

    pub fn copy(&self, cx: &mut App) {
        let order = self.selections.borrow();
        if !order.fragments.iter().any(|fragment| {
            matches!(fragment, Fragment::Change(state) if !state.read(cx).range(cx).is_empty())
        }) {
            return;
        }
        // Window Copy drops whitespace-only fragments and trims the result.
        // Use the rendered prose and exact source slices, inserting a line
        // break only where the preceding fragment didn't supply one.
        let mut text = String::new();
        for fragment in &order.fragments {
            let part = match fragment {
                Fragment::Prose(view) => {
                    // TextView terminates a fully selected paragraph with a synthetic LF.
                    let mut prose = view.read(cx).selected_text();
                    if prose.ends_with('\n') {
                        prose.pop();
                    }
                    prose
                }
                Fragment::Change(state) => state.read(cx).selected_text(cx),
            };
            if !part.is_empty() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&part);
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.stop_propagation();
    }
}

pub(super) struct Selection {
    handle: TextSelectionHandle,
    layout: RefCell<ChangeText>,
    _refresh: Subscription,
}

impl Selection {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let handle = TextSelectionHandle::new("", cx);
        let refresh = handle.refresh_window_on_change(window, cx);
        let weak = cx.weak_entity();
        handle.copy_with(
            move |cx| {
                weak.upgrade()
                    .map_or_else(String::new, |state| state.read(cx).selected_text(cx))
            },
            cx,
        );
        Self {
            handle,
            layout: RefCell::new(ChangeText::new(0..0)),
            _refresh: refresh,
        }
    }

    fn range(&self, cx: &App) -> Range<usize> {
        let Some(points) = self.handle.snapshot(cx).and_then(|s| s.window_points()) else {
            return 0..0;
        };
        let layout = self.layout.borrow();
        let a = layout.offset(points.anchor());
        let b = layout.offset(points.cursor());
        a.min(b)..a.max(b)
    }

    fn selected_text(&self, cx: &App) -> String {
        self.layout.borrow().source[self.range(cx)].to_owned()
    }
}

pub(super) struct ChangeText {
    source: String,
    rows: Vec<Row>,
    selected: Range<usize>,
}

struct Row {
    source: Range<usize>,
    display: SharedString,
    layout: TextLayout,
}

impl ChangeText {
    pub(super) fn new(selected: Range<usize>) -> Self {
        Self {
            source: String::new(),
            rows: Vec::new(),
            selected,
        }
    }

    pub(super) fn styles(
        &self,
        source: &str,
        display: &DisplayText,
        spans: &[Span],
        fill: Hsla,
        skin: Skin,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let local = |offset: usize| offset.saturating_sub(self.source.len()).min(source.len());
        let range = local(self.selected.start)..local(self.selected.end);
        let selected = (!range.is_empty()).then_some(range);
        code_styles(
            source,
            display,
            spans,
            selected.as_slice(),
            skin.selection,
            fill,
            skin,
        )
    }

    pub(super) fn row(
        &mut self,
        source: &str,
        ending: &str,
        spans: &[Span],
        fill: Hsla,
        skin: Skin,
    ) -> Div {
        let display = DisplayText::new(source, 4);
        let styles = self.styles(source, &display, spans, fill, skin);
        let display = SharedString::from(display.text);
        let text = StyledText::new(display.clone()).with_highlights(styles);
        self.rows.push(Row {
            source: self.source.len()..self.source.len() + source.len(),
            display,
            layout: text.layout().clone(),
        });
        self.source.push_str(source);
        self.source.push_str(ending);
        div().flex_1().min_w_0().child(text)
    }

    // One registration spans both sides. Wait for every row's text layout so
    // the two endpoints can address one continuous slice, even across wraps.
    pub(super) fn layer(self, state: Entity<Selection>, order: u64) -> impl IntoElement + use<> {
        canvas(
            move |bounds, window, cx| {
                let handle = state.read(cx).handle.clone();
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                let registration = TextSelectionRegistration::new(hitbox, bounds)
                    .with_document_order(order)
                    .with_text_bounds(self.rows.iter().map(|row| row.layout.bounds()).collect())
                    .with_rendered_element(&handle, window, cx);
                handle.register(registration, window, cx);
                let runs: Vec<_> = self
                    .rows
                    .iter()
                    .map(|row| {
                        TextSelectionRun::new(
                            row.display.clone(),
                            row.layout.clone(),
                            row.layout.bounds(),
                        )
                    })
                    .collect();
                handle.update_runs(&runs, cx);
                // A resize can change which source bytes the endpoints cover.
                // Repaint both fill and ink together if the old layout differed.
                let painted = self.selected.clone();
                let selection = state.read(cx);
                selection.layout.replace(self);
                if selection.range(cx) != painted {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn offset(&self, point: Point<Pixels>) -> usize {
        let index = self
            .rows
            .partition_point(|row| row.layout.bounds().bottom() <= point.y);
        let Some(row) = self.rows.get(index) else {
            return self.source.len();
        };
        let bounds = row.layout.bounds();
        if point.y < bounds.top() {
            return row.source.start;
        }
        let Some(line) = row.layout.line_layout_for_index(0) else {
            return row.source.start;
        };
        let display = line
            .closest_index_for_position(point - bounds.origin, row.layout.line_height())
            .unwrap_or_else(|nearest| nearest);
        // Keep tab maps only for the two endpoints, not every expanded byte
        // of every line in the reader.
        let source = &self.source[row.source.clone()];
        row.source.start
            + if source.contains('\t') {
                DisplayText::new(source, 4).source_byte(display)
            } else {
                display
            }
    }
}
