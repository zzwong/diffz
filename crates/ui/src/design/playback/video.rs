use super::*;
use crate::design::{
    FILL_MARGIN, Overlay, RADIUS_MD, fill_overlay, key_hints_without_enter, path_heading,
    path_room,
    slider::{ScrubPhase, capture_scrub, rail, slider_stop, slider_track},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum VideoAction {
    Toggle,
    Previous,
    Next,
    Seek(u32),
    Earlier,
    Later,
    Drag(ScrubPhase, u32),
}

impl VideoAction {
    pub fn key(key: &str, timeline: bool) -> Option<Self> {
        Some(match key {
            "," => Self::Previous,
            "." => Self::Next,
            "left" | "down" if timeline => Self::Earlier,
            "right" | "up" if timeline => Self::Later,
            "home" if timeline => Self::Seek(0),
            "end" if timeline => Self::Seek(u32::MAX),
            _ => return None,
        })
    }
}

pub(crate) struct VideoControls {
    pub state: Transport,
    pub elapsed: u32,
    pub duration: u32,
    pub requested: Option<u32>,
}

fn clock(ms: u32) -> String {
    format!("{}.{:03} s", ms / 1000, ms % 1000)
}

impl VideoControls {
    pub fn draw(
        self,
        focus: &[FocusHandle; 4],
        skin: Skin,
        act: impl Fn(VideoAction, &mut Window, &mut App) + 'static,
    ) -> Div {
        use VideoAction::*;
        let act = Rc::new(act);
        let ground = Ground::Raised;
        let toggle = self.state.actions()[0].1;
        let controls = [
            (Toggle, toggle, "Space when focused"),
            (Previous, "Previous Frame", "Comma"),
            (Next, "Next Frame", "Period"),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (action, label, key))| {
            let act = act.clone();
            // A press on Pause must not become Play if the pass ends before release.
            let id = if action == Toggle && label == "Pause" {
                "video-pause"
            } else {
                "video-control"
            };
            button((id, index), label, skin)
                .on(ground)
                .style(if index == 0 {
                    ButtonStyle::Neutral
                } else {
                    ButtonStyle::Quiet
                })
                .focus_handle(&focus[index])
                .tooltip(format!("{label} · {key}"))
                .on_click(move |_, w, c| act(action, w, c))
        });
        let value = self.requested.unwrap_or(self.elapsed);
        let duration = self.duration;
        let time = format!("{} / {}", clock(self.elapsed), clock(duration));
        let status = match self.requested {
            Some(ms) => format!("Seek to {}", clock(ms)),
            None => self.state.label(),
        };
        let id = "video-timeline";
        let drag = act.clone();
        let track = capture_scrub(
            slider_track(id, value as f32 / duration as f32, skin, ground),
            &focus[3],
            move |phase, fraction, w, c| {
                drag(
                    Drag(phase, (fraction * duration as f32).round() as u32),
                    w,
                    c,
                )
            },
            |b, _| rail(b),
        );
        let inc = act.clone();
        let dec = act.clone();
        let set = act.clone();
        let slider = slider_stop(id, &focus[3], skin, ground)
            .aria_label("Video position in milliseconds")
            .aria_value(clock(value))
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(duration.into())
            .aria_numeric_value(value.into())
            .aria_numeric_value_step(100.)
            .on_a11y_action(accesskit::Action::Increment, move |_, w, c| {
                inc(Later, w, c)
            })
            .on_a11y_action(accesskit::Action::Decrement, move |_, w, c| {
                dec(Earlier, w, c)
            })
            .on_a11y_action(accesskit::Action::SetValue, move |data, w, c| {
                if let Some(accesskit::ActionData::NumericValue(v)) = data
                    && v.is_finite()
                {
                    set(Seek(v.round().clamp(0., duration.into()) as u32), w, c);
                }
            })
            .child(track)
            .test_support()
            .track_focus(&focus[3].clone().tab_stop(true));
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(SPACE_8)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_8)
                    .children(controls)
                    .child(
                        div()
                            .id("video-position")
                            .role(Role::Label)
                            .aria_label(format!("{status} · {time}"))
                            .ty(Ty::Caption)
                            .text_color(skin.ink(Ink::Muted, skin.raised))
                            .child(format!("{status} · {time}"))
                            .test_support(),
                    )
                    .child(div().flex_1())
                    .child(key_hints_without_enter(
                        "video-hints",
                        &[("Esc", "Close")],
                        skin,
                        ground,
                    )),
            )
            .child(slider)
    }
}

pub(crate) fn video_overlay(
    name: &str,
    number: usize,
    surface: impl IntoElement,
    skin: Skin,
    window: &Window,
) -> Overlay {
    let detail = format!("· Video {number} · Silent");
    let room = path_room(window.viewport_size().width - FILL_MARGIN * 2., &detail);
    fill_overlay("video-viewer", format!("{name} {detail}"), skin)
        .heading(path_heading(name, detail, room, skin, Ground::Raised))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .p(SPACE_12)
                .rounded(RADIUS_MD)
                .bg(skin.base)
                .border_1()
                .border_color(skin.border)
                .child(surface),
        )
}
