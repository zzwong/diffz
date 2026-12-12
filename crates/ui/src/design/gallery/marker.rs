use super::*;
use diffz_core::annotation::Severity::*;

pub(super) fn sample(skin: Skin) -> Div {
    let row = |label, conversation, severity, count, focused, hovered| {
        let marker = Marker {
            conversation,
            severity,
            count,
        };
        let state = MarkerState { focused, hovered };
        specimen(
            label,
            None,
            skin,
            div()
                .flex()
                .items_center()
                .gap(SPACE_4)
                .bg(skin.base)
                .px(SPACE_8)
                .h(ROW_HEIGHT)
                .child(
                    div()
                        .ty(Role::Body)
                        .mono()
                        .text_color(skin.ink(Ink::Muted, skin.base))
                        .child("42"),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| marker.paint(b, skin, skin.base, state, w, cx),
                    )
                    .w(px(MARKER_WIDTH))
                    .h(SEGMENT_HEIGHT),
                ),
        )
    };
    block(
        "markers",
        "Line markers",
        None,
        skin,
        vec![
            row("Conversation", true, None, 1, false, false),
            row("Note", false, Some(Note), 1, false, false),
            row("Information", false, Some(Info), 1, false, false),
            row("Warning", false, Some(Warning), 1, false, false),
            row("Error", false, Some(Error), 1, false, false),
            row("Three items · focus", true, Some(Warning), 3, true, false),
            row("Twelve items · hover", true, Some(Error), 12, false, true),
        ],
    )
}
