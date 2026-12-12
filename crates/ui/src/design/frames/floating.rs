use super::*;

fn position(
    pane: Bounds<Pixels>,
    row: Option<Bounds<Pixels>>,
    card: Size<Pixels>,
) -> Point<Pixels> {
    let dock = pane.bottom() - card.height;
    let Some(row) = row else {
        return point(pane.center().x - card.width / 2., dock);
    };
    let x = row.left().min(pane.right() - card.width).max(pane.left());
    let below = row.bottom() + ANCHORED_GAP;
    let above = row.top() - ANCHORED_GAP - card.height;
    let y = if below <= dock {
        below
    } else if above >= pane.top() {
        above
    } else {
        dock
    };
    point(x, y)
}

/// The pane and row are only known after the source canvas has shaped this frame.
/// A separate layout root lets the form use those measurements without resizing the source.
pub(super) fn form(
    pane: AnchorSlot,
    row: AnchorSlot,
    card: Stateful<Div>,
    minimum: Option<Pixels>,
    dismiss: Option<DismissHandler>,
    trap: impl FnOnce(Stateful<Div>) -> AnyElement + 'static,
) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .block_mouse_except_scroll()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if let Some(close) = &dismiss {
                close(window, cx);
            }
            cx.stop_propagation();
        })
        .child(
            canvas(
                move |_, window, cx| {
                    let pane = pane.take_bounds()?;
                    let row = row.take_bounds().filter(|b| b.intersects(&pane));
                    let room = pane.inset(ANCHORED_MARGIN);
                    let width = floating_width(pane.size.width);
                    let height = room.size.height;
                    let mut card = trap(
                        card.w(width)
                            .max_h_full()
                            .when_some(minimum, |d, h| d.min_h(h.min(height)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    );
                    let mut measured =
                        card.layout_as_root(size(width.into(), height.into()), window, cx);
                    // A wrapped toolbar can cost one more row. Let the field give up
                    // that much room before docking; never compress a tall sheet to fit.
                    if let Some(row) = row {
                        let side = (room.bottom() - row.bottom()).max(row.top() - room.top())
                            - ANCHORED_GAP;
                        if side >= minimum.unwrap_or_default()
                            && side < measured.height
                            && measured.height - side <= ROW_HEIGHT_TWO_LINE
                        {
                            measured =
                                card.layout_as_root(size(width.into(), side.into()), window, cx);
                        }
                    }
                    card.prepaint_at(position(room, row, measured), window, cx);
                    Some(card)
                },
                paint,
            )
            .size_full(),
        )
        .into_any_element()
}

fn paint(_: Bounds<Pixels>, card: Option<AnyElement>, window: &mut Window, cx: &mut App) {
    if let Some(mut card) = card {
        card.paint(window, cx);
    }
}

/// This canvas covers the inside of the form, not the window. The toolbar can move
/// when the form flips, scrolls or wraps, even on the frame the menu first opens.
pub(super) fn menu(
    anchor: AnchorSlot,
    card: Stateful<Div>,
    dismiss: Option<DismissHandler>,
) -> AnyElement {
    canvas(
        move |bounds, window, cx| {
            let target = anchor.take_bounds()?;
            let room = bounds.inset(ANCHORED_MARGIN);
            let below = menu_room_in_sheet(target.bottom(), Some(bounds));
            let above = target.top() - room.top() - ANCHORED_GAP;
            let up = above > below;
            // Prefer the clearer side, but slide past the anchor before clipping a
            // control. Only content taller than the form itself needs to scroll.
            let height = room.size.height.min(ANCHORED_MAX_HEIGHT);
            let width = room.size.width.min(ANCHORED_MAX_WIDTH);
            let mut card = card
                .min_w(ANCHORED_MIN_WIDTH.min(width))
                .max_w(width)
                .max_h(height)
                .on_mouse_down_out(move |event, window, cx| {
                    if !target.contains(&event.position)
                        && let Some(close) = &dismiss
                    {
                        close(window, cx);
                    }
                })
                .into_any_element();
            let intrinsic = card.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            // Max-content height assumes unwrapped text. At the width limit the
            // body needs another layout before reserving space for the footer.
            let measured = if intrinsic.width >= width {
                card.layout_as_root(size(width.into(), AvailableSpace::MaxContent), window, cx)
            } else {
                intrinsic
            };
            let x = target
                .left()
                .min(room.right() - measured.width)
                .max(room.left());
            let y = if up {
                target.top() - ANCHORED_GAP - measured.height
            } else {
                target.bottom() + ANCHORED_GAP
            };
            card.prepaint_at(
                point(x, y.min(room.bottom() - measured.height).max(room.top())),
                window,
                cx,
            );
            Some(card)
        },
        paint,
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_floating_form_prefers_below_then_above_then_the_bottom_of_its_pane() {
        let pane = Bounds::new(point(px(280.), px(80.)), size(px(330.), px(480.)));
        let card = size(px(300.), px(200.));
        let row = |y| Some(Bounds::new(point(px(490.), px(y)), size(px(260.), px(68.))));
        // Both sides fit. Clamp a right-hand row to the unobscured right edge.
        assert_eq!(position(pane, row(286.), card), point(px(310.), px(358.)));
        assert_eq!(position(pane, row(430.), card), point(px(310.), px(226.)));
        let tall = size(px(330.), px(390.));
        assert_eq!(position(pane, row(286.), tall), point(px(280.), px(170.)));
        assert_eq!(position(pane, None, card), point(px(295.), px(360.)));
    }

    #[test]
    fn a_missing_row_does_not_reuse_a_previous_measurement() {
        let slot = AnchorSlot::new();
        let row = Bounds::new(point(px(10.), px(30.)), size(px(300.), px(100.)));
        slot.report(row);
        assert_eq!(slot.take_bounds(), Some(row));
        assert_eq!(slot.take_bounds(), None);
    }
}
