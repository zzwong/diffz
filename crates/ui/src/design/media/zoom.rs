//! Inspect the already decoded preview, without changing the window or the texture.
use super::*;
use crate::design::{ButtonStyle, icon_button};
use gpui_kit::component::IconName;
use std::cell::Cell;

const MAX: f32 = 32.;

#[derive(Clone, Copy)]
struct View {
    scale: f32,
    offset: Point<Pixels>,
    drag: Option<Point<Pixels>>,
    bounds: Bounds<Pixels>,
    preview: PreviewSize,
}

impl View {
    fn new(preview: PreviewSize) -> Self {
        Self {
            scale: 1.,
            offset: Default::default(),
            drag: None,
            bounds: Default::default(),
            preview,
        }
    }

    fn shown(&self) -> Size<f32> {
        fit(
            size(self.preview.width as f32, self.preview.height as f32),
            self.bounds.size.map(f32::from),
        )
        .map(|length| length * self.scale)
    }

    fn can_pan(&self) -> bool {
        let shown = self.shown();
        self.scale > 1.
            && (px(shown.width) > self.bounds.size.width
                || px(shown.height) > self.bounds.size.height)
    }

    fn constrain(&mut self) {
        let shown = self.shown();
        let limit = |length, room: Pixels| ((px(length) - room) / 2.).max(px(0.));
        let x = limit(shown.width, self.bounds.size.width);
        let y = limit(shown.height, self.bounds.size.height);
        self.offset.x = self.offset.x.clamp(-x, x);
        self.offset.y = self.offset.y.clamp(-y, y);
    }

    fn zoom(&mut self, scale: f32, anchor: Point<Pixels>) {
        if !scale.is_finite() {
            return;
        }
        let scale = scale.clamp(1., MAX);
        let from_center = anchor - self.bounds.center();
        self.offset = from_center - (from_center - self.offset).map(|v| v * (scale / self.scale));
        self.scale = scale;
        self.drag = None;
        self.constrain();
    }

    fn step(&mut self, factor: f32) {
        self.zoom(self.scale * factor, self.bounds.center());
    }

    fn key(&mut self, key: &Keystroke) -> bool {
        let mods = key.modifiers;
        if mods.control || mods.alt || mods.platform || mods.function {
            return false;
        }
        let step = self.bounds.size.map(|v| v / 4.);
        match key.key.as_str() {
            "+" | "=" => self.step(2.),
            "-" => self.step(0.5),
            "0" => self.step(0.),
            "left" if mods.shift => self.offset.x += step.width,
            "right" if mods.shift => self.offset.x -= step.width,
            "up" if mods.shift => self.offset.y += step.height,
            "down" if mods.shift => self.offset.y -= step.height,
            _ => return false,
        }
        self.constrain();
        true
    }
}

struct Zoom {
    view: Cell<View>,
    out: FocusHandle,
    fit: FocusHandle,
    plus: FocusHandle,
}

impl Zoom {
    fn change(&self, window: &mut Window, cx: &mut App, action: impl FnOnce(&mut View)) {
        let mut view = self.view.get();
        action(&mut view);
        // A disabled button drops out of the focus trap, taking Esc with it.
        if (view.scale == 1. && self.out.is_focused(window))
            || (view.scale == MAX && self.plus.is_focused(window))
        {
            self.fit.focus(window, cx);
        }
        self.view.set(view);
        window.refresh();
    }

    fn controls(self: &Rc<Self>, skin: Skin) -> Div {
        let scale = self.view.get().scale;
        let step = |factor| {
            let zoom = self.clone();
            move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
                zoom.change(w, cx, |v| v.step(factor))
            }
        };
        let on = Ground::Raised;
        div()
            .flex()
            .items_center()
            .gap(SPACE_4)
            .child(
                icon_button("zoom-out", IconName::Minus, "Zoom Out", skin)
                    .focus_handle(&self.out)
                    .on(on)
                    .tooltip("Zoom out · -")
                    .on_click(step(0.5))
                    .when(scale == 1., |b| {
                        b.disabled("The image already fits.").reason_in_tooltip()
                    }),
            )
            .child(
                button("zoom-fit", "Fit", skin)
                    .focus_handle(&self.fit)
                    .on(on)
                    .style(ButtonStyle::Quiet)
                    .selected(scale == 1.)
                    .tooltip("Fit image · 0")
                    .on_click(step(0.)),
            )
            .child(
                icon_button("zoom-in", IconName::Plus, "Zoom In", skin)
                    .focus_handle(&self.plus)
                    .on(on)
                    .tooltip("Zoom in · +")
                    .on_click(step(2.))
                    .when(scale == MAX, |b| {
                        b.disabled("Maximum zoom reached.").reason_in_tooltip()
                    }),
            )
            .when(scale > 1., |d| {
                d.child(
                    crate::design::note("zoom-level", format!("{scale:.1}× fit"), skin, on)
                        .test_support(),
                )
            })
    }
}

#[derive(IntoElement)]
pub(crate) struct StillViewer {
    pub overlay: Overlay,
    pub surface: ImageSurface,
    pub label: String,
    pub footer: AnyElement,
}

impl RenderOnce for StillViewer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let skin = self.surface.skin;
        let preview = self.surface.preview;
        let zoom = window
            .use_keyed_state("still-view", cx, |_, cx| {
                Rc::new(Zoom {
                    view: Cell::new(View::new(preview)),
                    out: cx.focus_handle(),
                    fit: cx.focus_handle(),
                    plus: cx.focus_handle(),
                })
            })
            .read(cx)
            .clone();
        if zoom.view.get().preview != preview {
            zoom.view.set(View::new(preview));
        }
        let can_pan = zoom.view.get().can_pan();
        let paint = zoom.clone();
        let surface = self
            .surface
            .render_at(window, cx, move |surface, bounds, w| {
                let mut view = paint.view.get();
                view.bounds = bounds;
                view.constrain();
                if view.can_pan() != can_pan {
                    w.request_animation_frame();
                }
                paint.view.set(view);
                let shifted = Bounds::new(bounds.origin + view.offset, bounds.size);
                let Some((dest, whole)) = placed_bounds(preview, view.shown(), shifted, w) else {
                    return true;
                };
                paint_texture(surface.image, dest.intersect(&bounds), whole, w)
            });
        let wheel = zoom.clone();
        let pinch = zoom.clone();
        let down = zoom.clone();
        let drag = zoom.clone();
        let up = zoom.clone();
        let outside = zoom.clone();
        let image = div()
            .id("viewer-image")
            .role(Role::Image)
            .aria_label(self.label)
            .flex_1()
            .min_h_0()
            .flex()
            .p(SPACE_12)
            .rounded(RADIUS_MD)
            .bg(skin.base)
            .border_1()
            .border_color(skin.border)
            .when(can_pan, |d| {
                d.cursor(if zoom.view.get().drag.is_some() {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::OpenHand
                })
            })
            .on_scroll(move |e, w, cx| {
                // Three wheel steps (three lines each on Linux) double the scale.
                crate::scrolling::claim(cx);
                let steps = e.delta.pixel_delta(SPACE_20).y / (SPACE_20 * 9.);
                wheel.change(w, cx, |v| v.zoom(v.scale * steps.exp2(), e.position));
                cx.stop_propagation();
            })
            // GPUI suppresses hover-based pinch handlers after keyboard input.
            .capture_pinch(move |e, w, cx| {
                if pinch.view.get().bounds.contains(&e.position) {
                    pinch.change(w, cx, |v| v.zoom(v.scale * (1. + e.delta), e.position));
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                if can_pan {
                    down.change(w, cx, |v| v.drag = Some(e.position));
                }
            })
            .on_mouse_move(move |e, w, cx| {
                if let Some(last) = drag.view.get().drag {
                    drag.change(w, cx, |v| {
                        v.drag =
                            (e.pressed_button == Some(MouseButton::Left)).then_some(e.position);
                        if v.drag.is_some() {
                            v.offset += e.position - last;
                            v.constrain();
                        }
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, w, cx| {
                up.change(w, cx, |v| v.drag = None)
            })
            .on_mouse_up_out(MouseButton::Left, move |_, w, cx| {
                outside.change(w, cx, |v| v.drag = None)
            })
            .child(surface)
            .test_support();
        let footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(SPACE_8)
            .child(zoom.controls(skin))
            .when(can_pan, |d| {
                d.child(
                    crate::design::key_hint("zoom-pan", "Shift + arrows", "Pan", skin)
                        .on(Ground::Raised),
                )
            })
            .child(self.footer);
        div()
            .absolute()
            .inset_0()
            .on_key_down(move |e, w, cx| {
                let mut view = zoom.view.get();
                if view.key(&e.keystroke) {
                    zoom.change(w, cx, |v| *v = view);
                    cx.stop_propagation();
                }
            })
            .child(self.overlay.child(image).footer(footer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn zoom_anchors_the_pointer_and_pan_stops_at_the_image_edges() {
        let mut view = View::new(PreviewSize {
            width: 1600,
            height: 900,
        });
        view.bounds = Bounds::new(point(px(20.), px(40.)), size(px(400.), px(300.)));
        let pointer = view.bounds.center() + point(px(50.), px(-20.));
        assert!(!view.can_pan());
        view.zoom(2., pointer);
        assert!(view.can_pan());
        assert_eq!(view.offset, point(px(-50.), px(20.)));
        assert!(view.key(&Keystroke::parse("shift-right").unwrap()));
        assert_eq!(view.offset, point(px(-150.), px(20.)));
        view.offset = point(px(-999.), px(999.));
        view.constrain();
        assert_eq!(view.offset, point(px(-200.), px(75.)));
        view.step(0.);
        assert_eq!(view.offset, Point::default());
        assert_eq!(view.shown(), size(400., 225.));
    }

    #[::core::prelude::v1::test]
    fn tiny_images_start_native_and_stay_centered_when_enlarged() {
        let mut view = View::new(PreviewSize {
            width: 8,
            height: 8,
        });
        view.bounds = Bounds::new(Point::default(), size(px(400.), px(300.)));
        assert_eq!(view.shown(), size(8., 8.));
        view.zoom(100., view.bounds.origin);
        assert_eq!(view.shown(), size(256., 256.));
        assert!(!view.can_pan());
        assert_eq!(view.offset, Point::default());
        view.zoom(f32::NAN, Point::default());
        assert_eq!(view.scale, MAX);
    }
}
