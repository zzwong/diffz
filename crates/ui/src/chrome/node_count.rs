//! Counts the layout nodes an element builds, so a test can pin how many elements a row costs.
use gpui_kit::*;
use std::cell::RefCell;

thread_local! {
    /// The node counts of every element wrapped by `counted` since the last `take`.
    static SINK: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn take() -> Vec<usize> {
    SINK.with(|sink| std::mem::take(&mut *sink.borrow_mut()))
}

/// The position of a layout node in its frame: nodes are numbered in the order they are
/// requested, so two probes either side of an element bracket what it asked for.
fn position(id: LayoutId) -> usize {
    let text = format!("{id:?}");
    let digits: String = text
        .chars()
        .rev()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let key: u64 = digits
        .chars()
        .rev()
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    (key & 0xffff_ffff) as usize
}

pub(crate) struct Counted(Option<AnyElement>);

pub(crate) fn counted(element: impl IntoElement) -> Counted {
    Counted(Some(element.into_any_element()))
}

impl Element for Counted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let before = position(window.request_layout(Style::default(), [], cx));
        let layout = self.0.as_mut().unwrap().request_layout(window, cx);
        let after = position(window.request_layout(Style::default(), [], cx));
        // A frame reuses the numbers of nodes freed by the one before, so only a frame on a
        // fresh window numbers its nodes in order.
        if let Some(nodes) = after.checked_sub(before + 1) {
            SINK.with(|sink| sink.borrow_mut().push(nodes));
        }
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.as_mut().unwrap().prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.as_mut().unwrap().paint(window, cx);
    }
}
