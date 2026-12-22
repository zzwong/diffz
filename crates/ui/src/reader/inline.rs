use super::*;
use crate::{
    design::{ROW_HEIGHT_TWO_LINE, Role as Ty, TypeStyle, disclosure},
    theme::Ink,
    viewport::InlineReview,
};

#[derive(Clone, Default)]
pub(crate) struct InlineFocus(std::rc::Rc<std::cell::RefCell<Vec<Controls>>>);

struct Controls {
    point: SourcePoint,
    header: FocusHandle,
    open: FocusHandle,
}

impl InlineFocus {
    // Only mounted cards keep tab stops. When the focused card leaves the
    // viewport, hand navigation back to the document before dropping it.
    pub(super) fn prepaint(
        &self,
        cards: Vec<InlineReview>,
        diff: &FocusHandle,
        owner: WeakEntity<Workbench>,
        skin: Skin,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let mut old = self.0.take();
        let mut next = Vec::with_capacity(cards.len());
        let mut elements = Vec::with_capacity(cards.len());
        for review in cards {
            let controls = old
                .iter()
                .position(|c| c.point == review.point)
                .map(|i| old.swap_remove(i))
                .unwrap_or_else(|| Controls {
                    point: review.point.clone(),
                    header: cx.focus_handle(),
                    open: cx.focus_handle(),
                });
            if !review.expanded && controls.open.is_focused(window) {
                controls.header.focus(window, cx);
            }
            let bounds = review.bounds;
            let mut element = card(review, &controls, owner.clone(), skin);
            element.layout_as_root(
                size(bounds.size.width.into(), bounds.size.height.into()),
                window,
                cx,
            );
            element.prepaint_at(bounds.origin, window, cx);
            elements.push(element);
            next.push(controls);
        }
        if old
            .iter()
            .any(|c| c.header.is_focused(window) || c.open.is_focused(window))
        {
            diff.focus(window, cx);
        }
        self.0.replace(next);
        elements
    }
}

/// The canvas already knows the exact bottom of each wrapped source line.
fn card(
    review: InlineReview,
    controls: &Controls,
    owner: WeakEntity<Workbench>,
    skin: Skin,
) -> AnyElement {
    let InlineReview {
        point,
        title,
        detail,
        expanded,
        bounds,
    } = review;
    let key = format!("inline-{:?}-{}", point.side, point.line);
    let header = disclosure(key.clone(), title, expanded, skin)
        .focus_handle(&controls.header)
        .on_toggle({
            let owner = owner.clone();
            let point = point.clone();
            move |_, _, cx| {
                let _ = owner.update(cx, |app, cx| {
                    if let Some(view) = &app.viewport
                        && view.borrow().owns_preview(&point)
                    {
                        view.borrow_mut().toggle_inline(&point);
                        cx.notify();
                    }
                });
            }
        });
    div()
        .v_flex()
        .w(bounds.size.width)
        .h(bounds.size.height)
        .bg(skin.surface)
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .debug_selector(move || key.clone())
        .child(header)
        .when(expanded, |d| {
            d.child(
                div()
                    .h_flex()
                    .h(ROW_HEIGHT_TWO_LINE)
                    .px(SPACE_12)
                    .gap(SPACE_8)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Ty::Body)
                            .text_color(skin.ink(Ink::Text, skin.surface))
                            .text_ellipsis()
                            .line_clamp(2)
                            .overflow_hidden()
                            .child(detail),
                    )
                    .child(
                        button(
                            format!("inline-open-{:?}-{}", point.side, point.line),
                            "Open",
                            skin,
                        )
                        .focus_handle(&controls.open)
                        .on(Ground::Surface)
                        .style(ButtonStyle::Quiet)
                        .on_click(move |_, w, cx| {
                            let _ = owner.update(cx, |app, cx| {
                                let Some(view) = &app.viewport else { return };
                                if !view.borrow().owns_preview(&point) {
                                    return;
                                }
                                view.borrow_mut().selection = Some(SourceSelection {
                                    start: point.clone(),
                                    end: point.clone(),
                                });
                                app.open_marker(w, cx);
                            });
                        }),
                    ),
            )
        })
        .into_any_element()
}
