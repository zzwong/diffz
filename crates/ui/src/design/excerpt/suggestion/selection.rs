//! The signs and the expanded tabs belong to the layout, not the clipboard.
use super::*;
use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};

pub(super) struct Selection {
    handle: TextSelectionHandle,
    text: Rc<RefCell<String>>,
    _refresh: Subscription,
}

impl Suggestions {
    // The window drops whitespace-only selections and trims both ends on
    // Copy. Use the exact slice when both endpoints belong to one change.
    pub fn copy(&self, cx: &mut App) {
        for state in self.selections.borrow().iter() {
            let selection = state.read(cx);
            let handle = &selection.handle;
            let Some(snapshot) = handle.snapshot(cx) else {
                continue;
            };
            let id = Some(handle.entity_id());
            if snapshot.anchor().entity_id() == id && snapshot.cursor().entity_id() == id {
                let text = selection.text.borrow().clone();
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    return;
                }
            }
        }
        cx.propagate();
    }
}

#[derive(Default)]
pub(super) struct ChangeText {
    source: String,
    rows: Vec<Row>,
}

struct Row {
    source: Range<usize>,
    display: SharedString,
    layout: TextLayout,
    highlight: Rc<RefCell<Option<Range<usize>>>>,
}

impl ChangeText {
    pub(super) fn row(
        &mut self,
        source: &str,
        ending: &str,
        display: DisplayText,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        color: Hsla,
    ) -> Div {
        let display = SharedString::from(display.text);
        let text = StyledText::new(display.clone()).with_highlights(styles);
        let layout = text.layout().clone();
        let highlight = Rc::new(RefCell::new(None));
        self.rows.push(Row {
            source: self.source.len()..self.source.len() + source.len(),
            display,
            layout: layout.clone(),
            highlight: highlight.clone(),
        });
        self.source.push_str(source);
        self.source.push_str(ending);
        div()
            .flex_1()
            .min_w_0()
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        if let Some(range) = highlight.borrow().as_ref() {
                            paint(&layout, range, color, window);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(text)
    }

    // One registration spans both sides. Wait for every row's text layout so
    // the two endpoints can address one continuous slice, even across wraps.
    pub(super) fn layer(
        self,
        id: ElementId,
        order: u64,
        reader: &Suggestions,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let key = ElementId::NamedChild(Arc::new(id), "selection".into());
        let state = window.use_keyed_state(key, cx, |window, cx| {
            let handle = TextSelectionHandle::new("", cx);
            let refresh = handle.refresh_window_on_change(window, cx);
            let selected = Rc::new(RefCell::new(String::new()));
            let copy = selected.clone();
            handle.copy_with(move |_| copy.borrow().clone(), cx);
            Selection {
                handle,
                _refresh: refresh,
                text: selected,
            }
        });
        reader.selections.borrow_mut().push(state.clone());
        canvas(
            move |bounds, window, cx| {
                let selection = state.read(cx);
                let handle = selection.handle.clone();
                let selected = selection.text.clone();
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
                let projection = handle.update_runs(&runs, cx);
                for (row, range) in self.rows.iter().zip(projection.ranges()) {
                    row.highlight.replace(range.clone());
                }
                selected.borrow_mut().clear();
                if let Some(points) = handle.snapshot(cx).and_then(|s| s.window_points()) {
                    let a = self.offset(points.anchor());
                    let b = self.offset(points.cursor());
                    selected
                        .borrow_mut()
                        .push_str(&self.source[a.min(b)..a.max(b)]);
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

fn paint(layout: &TextLayout, range: &Range<usize>, color: Hsla, window: &mut Window) {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return;
    };
    let bounds = layout.bounds();
    let height = layout.line_height();
    let mut stripe = |a, b| window.paint_quad(fill(Bounds::from_corners(a, b), color));
    if start.y == end.y {
        stripe(start, point(end.x, end.y + height));
    } else {
        stripe(start, point(bounds.right(), start.y + height));
        if end.y > start.y + height {
            stripe(
                point(bounds.left(), start.y + height),
                point(bounds.right(), end.y),
            );
        }
        stripe(point(bounds.left(), end.y), point(end.x, end.y + height));
    }
}
