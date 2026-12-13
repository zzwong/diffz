//! The viewer fits the picture above a fixed playback footer.
mod video;
use super::{ButtonStyle, Role as Ty, SPACE_8, SPACE_12, TypeStyle, button};
use crate::theme::{Ground, Ink, Skin};
use gpui_kit::{Role, prelude::*, *};
use std::rc::Rc;
pub(crate) use video::*;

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
    fn actions(self) -> [(PlaybackAction, &'static str, &'static str); 3] {
        let toggle = if matches!(self, Self::Playing(_)) {
            "Pause"
        } else {
            "Play"
        };
        [
            (PlaybackAction::Toggle, toggle, "Space when focused"),
            (PlaybackAction::Step, "Next Frame", "Period"),
            (PlaybackAction::Restart, "Restart", "R"),
        ]
    }

    pub fn label(self) -> String {
        match self {
            Self::Ready => "Frame 1".into(),
            Self::Playing(n) => format!("Playing · Frame {n}"),
            Self::Paused(n) => format!("Paused · Frame {n}"),
            Self::Ended(n) => format!("Ended · Frame {n}"),
        }
    }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn next_frame_names_the_period_key() {
    assert!(
        Transport::Ready
            .actions()
            .contains(&(PlaybackAction::Step, "Next Frame", "Period"))
    );
}

pub fn playback_controls(
    state: Transport,
    focus: &[FocusHandle; 3],
    skin: Skin,
    act: impl Fn(PlaybackAction, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let act = Rc::new(act);
    let ground = Ground::Raised;
    let controls = state
        .actions()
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
