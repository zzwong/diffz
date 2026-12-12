//! The viewer fits the picture above a fixed playback footer.
use super::{ButtonStyle, Role as Ty, SPACE_8, SPACE_12, TypeStyle, button};
use crate::theme::{Ground, Ink, Skin};
use gpui_kit::{Role, prelude::*, *};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlaybackAction {
    Toggle,
    Step,
    Restart,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    #[default]
    Ready,
    Playing(u32),
    Paused(u32),
    Ended(u32),
}

impl Transport {
    pub fn label(self) -> String {
        match self {
            Self::Ready => "Frame 1".into(),
            Self::Playing(n) => format!("Playing · Frame {n}"),
            Self::Paused(n) => format!("Paused · Frame {n}"),
            Self::Ended(n) => format!("Ended · Frame {n}"),
        }
    }
}

pub fn playback_controls(
    state: Transport,
    focus: &[FocusHandle; 3],
    skin: Skin,
    act: impl Fn(PlaybackAction, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let act = Rc::new(act);
    let toggle = if matches!(state, Transport::Playing(_)) {
        "Pause"
    } else {
        "Play"
    };
    let actions = [
        (PlaybackAction::Toggle, toggle, "Space when focused"),
        (PlaybackAction::Step, "Next Frame", "."),
        (PlaybackAction::Restart, "Restart", "R"),
    ];
    let ground = Ground::Raised;
    let controls = actions
        .into_iter()
        .enumerate()
        .map(|(index, (action, label, key))| {
            let act = act.clone();
            let style = if index == 0 {
                ButtonStyle::Neutral
            } else {
                ButtonStyle::Quiet
            };
            button(("playback", index), label, skin)
                .style(style)
                .on(ground)
                .focus_handle(&focus[index])
                .tooltip(format!("{label} · {key}"))
                .on_click(move |_, window, cx| act(action, window, cx))
        });
    div()
        .id("animation-controls")
        .role(Role::Group)
        .aria_label("Animation playback")
        .flex()
        .items_center()
        .gap(SPACE_8)
        .children(controls)
        .on_key_down(move |event, window, cx| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            // Space and Enter belong to the focused button, not the group.
            let action = match event.keystroke.key.as_str() {
                "." => PlaybackAction::Step,
                "r" => PlaybackAction::Restart,
                _ => return,
            };
            cx.stop_propagation();
            act(action, window, cx);
        })
        .child(
            div()
                .id("frame-counter")
                .role(Role::Label)
                .aria_label(state.label())
                .ml(SPACE_12)
                .ty(Ty::Caption)
                .text_color(skin.ink(Ink::Muted, skin.ground(ground)))
                .child(state.label())
                .test_support(),
        )
}
