//! A live keyboard specimen on the Media page.
#[cfg(test)]
mod tests;
use super::*;

pub(super) struct Sample {
    pub focus: FocusHandle,
    anchor: AnchorSlot,
    value: u8,
}

impl Sample {
    pub fn new(window: &mut Window, cx: &mut Context<Gallery>) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |g, window, cx| {
            g.reveal_sample(&g.range.anchor, cx);
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        })
        .detach();
        Self {
            focus,
            anchor: AnchorSlot::new(),
            value: 50,
        }
    }
}

impl Gallery {
    pub(super) fn range_sample(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.skin();
        let set = Self::act(cx, |g, value, _, _| g.range.value = value);
        let control = slider(
            "gallery-range",
            "After",
            self.range.value,
            &self.range.focus,
            skin,
            Ground::Raised,
            std::rc::Rc::new(set),
        );
        block(
            "range",
            "Slider",
            None,
            skin,
            vec![specimen(
                "Onion skin",
                Some("Drag or use the arrow keys. Home and End show each original."),
                skin,
                div()
                    .relative()
                    .w_full()
                    .max_w(PICKER_WIDTH)
                    .child(self.range.anchor.probe())
                    .child(control),
            )],
        )
    }
}
