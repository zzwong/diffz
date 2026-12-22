use super::*;
use crate::{
    design::{ROW_HEIGHT_TWO_LINE, Role as Ty, TypeStyle, disclosure},
    theme::Ink,
    viewport::InlineReview,
};

/// The canvas already knows the exact bottom of each wrapped source line.
pub(super) fn card(review: InlineReview, owner: WeakEntity<Workbench>, skin: Skin) -> AnyElement {
    let InlineReview {
        point,
        title,
        detail,
        expanded,
        bounds,
    } = review;
    let key = format!("inline-{:?}-{}", point.side, point.line);
    let header = disclosure(key.clone(), title, expanded, skin).on_toggle({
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
