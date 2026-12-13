use super::*;
use crate::media::ViewerAt;
use gpui_kit::{RenderImage, WindowVisibility};
use std::{rc::Rc, time::Duration};

const VIEW: (&str, usize) = ("video-view", 0);
const TIMES: &[u32] = &[0, 100, 140, 300, 400];

#[derive(Default)]
struct Trace {
    opens: usize,
    starts: Vec<usize>,
    finished: u64,
    dropped: usize,
    credits: Vec<usize>,
    partial: bool,
    stale: bool,
    throttle: Option<Duration>,
}
struct Clip(Mutex<Trace>, &'static [u32]);
impl Default for Clip {
    fn default() -> Self {
        Self(Default::default(), TIMES)
    }
}
struct Owner(Arc<Clip>, u64);
struct Reader(Arc<Clip>, u64, usize, bool);
impl film::Clip for Clip {
    fn boundaries_ms(&self) -> &[u32] {
        self.1
    }
    fn source_capacity(&self) -> usize {
        film::INPUT_LIMIT
    }
    fn open(self: Arc<Self>) -> Box<dyn film::Playback> {
        self.0.lock().unwrap().opens += 1;
        Box::new(Owner(self, 0))
    }
}
impl film::Playback for Owner {
    fn prepare(&mut self, index: usize) -> Result<Box<dyn film::Frames>, film::Failure> {
        if let Some(delay) = self.0.0.lock().unwrap().throttle.take() {
            return Err(film::Failure::Throttled(delay));
        }
        self.1 += 1;
        self.0.0.lock().unwrap().starts.push(index);
        Ok(Box::new(Reader(self.0.clone(), self.1, index, true)))
    }
    fn run(&mut self) -> Result<(), film::Failure> {
        let mut log = self.0.0.lock().unwrap();
        log.finished = self.1;
        if log.partial {
            Err(film::Failure::Decoder)
        } else {
            Ok(())
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().dropped += 1;
    }
}
impl film::Frames for Reader {
    fn advance(&mut self) -> Result<(), film::Failure> {
        assert!(!self.3);
        self.2 += 1;
        assert!(self.2 < self.0.1.len() - 1);
        self.3 = true;
        self.0.0.lock().unwrap().credits.push(self.2);
        Ok(())
    }
    fn receive(&mut self, timeout: Duration) -> Result<Option<film::Frame>, film::Failure> {
        assert!(timeout.is_zero() && self.3);
        let log = self.0.0.lock().unwrap();
        if self.1 != log.finished && !log.partial {
            return Ok(None);
        }
        self.3 = false;
        Ok(Some(film::Frame {
            serial: if log.stale { self.1 - 1 } else { self.1 },
            index: self.2,
            start_ms: self.0.1[self.2],
            delay_ms: self.0.1[self.2 + 1] - self.0.1[self.2],
            bgra: vec![255; film::FRAME_BYTES].into_boxed_slice(),
        }))
    }
}

type PlayerTest<'a> = (
    Arc<Blobs>,
    Arc<Clip>,
    Entity<Workbench>,
    &'a mut VisualTestContext,
);

fn setup(cx: &mut TestAppContext) -> PlayerTest<'_> {
    setup_times(cx, TIMES)
}
fn setup_times<'a>(cx: &'a mut TestAppContext, times: &'static [u32]) -> PlayerTest<'a> {
    let clip = Arc::new(Clip(Default::default(), times));
    let blobs = Arc::new(Blobs {
        with_decoder: true,
        clip: Some(clip.clone()),
        ..Default::default()
    });
    let (app, v) = open(cx, URL, blobs.clone());
    v.update(|w, c| {
        first_load(w, c);
        w.press("enter", c);
    });
    settle(v);
    v.update(|w, c| {
        w.press("shift-tab", c);
        let opener = w.find(VIEW);
        assert_eq!(opener.focused(), Some(true));
        assert_eq!(opener.role(), Some(Role::Button));
        assert!(opener.label().unwrap().contains("clip.mp4"));
    });
    assert_eq!(clip.0.lock().unwrap().opens, 0);
    (blobs, clip, app, v)
}
fn key(v: &mut VisualTestContext, key: &'static str) {
    v.update(|w, c| w.press(key, c));
    settle(v);
}
fn tick(v: &mut VisualTestContext, ms: u64) {
    v.executor().advance_clock(Duration::from_millis(ms));
    v.run_until_parked();
    settle(v);
}
fn position(v: &mut VisualTestContext, want: &str) {
    v.update(|w, _| {
        let label = w.find("video-position").label().unwrap().to_string();
        assert!(label.starts_with(want), "{label}, expected {want}");
    })
}
fn image(app: &Entity<Workbench>, v: &mut VisualTestContext) -> Arc<RenderImage> {
    v.update(|w, c| {
        let image = app.read(c).media.playing_image().unwrap();
        assert!(w.has_image_atlas_entry(&image));
        image
    })
}

#[gpui_kit::test]
fn ready_press_opens_only_the_second_local_clip_even_before_repaint(cx: &mut TestAppContext) {
    use gpui_kit::{KeyDownEvent, Keystroke};
    let clip = Arc::new(Clip::default());
    let blobs = Arc::new(Blobs {
        with_decoder: true,
        clip: Some(clip.clone()),
        ..Default::default()
    });
    let offset = URL.len() + 2;
    let body = format!("{URL}\n\n{URL}\n\n{}", "More.\n\n".repeat(50));
    let (app, v) = open(cx, &body, blobs.clone());
    let opener = ("video-view", offset);
    v.update(|w, c| {
        first_load(w, c);
        w.press("tab", c);
        w.press("tab", c);
        prompt(w, offset);
        w.press("enter", c);
    });
    settle(v);
    let local = |v: &VisualTestContext| {
        app.read_with(v, |a, _| {
            let media = &a.media;
            let key = ImageKey::Video(media.description_epoch, offset);
            let Some(ImageState::Poster(p)) = media.store.as_ref().unwrap().state(&key) else {
                panic!()
            };
            assert!(Arc::ptr_eq(
                p.clip.as_ref().unwrap(),
                blobs.clip.as_ref().unwrap()
            ));
            p.image.id
        })
    };
    let original = local(v);
    v.update(|w, c| {
        w.press("shift-tab", c);
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-1500.))), c);
    });
    settle(v);
    v.update(|w, c| {
        assert!(!w.find(opener).visible());
        assert_eq!(w.find(opener).focused(), Some(true));
        w.press("enter", c);
        assert!(app.read(c).media.viewer_focus.is_focused(w));
    });
    settle(v);
    v.update(|w, c| {
        // Dispatch the next press while the viewer is still in the last frame.
        app.update(c, |a, c| a.close_viewer(w, c));
        w.dispatch_event(
            KeyDownEvent {
                keystroke: Keystroke::parse("space").unwrap(),
                is_held: false,
                prefer_character_input: false,
            }
            .to_platform_input(),
            c,
        );
        assert!(app.read(c).media.viewer_focus.is_focused(w));
        down(w, c, "space", true);
        down(w, c, "space", false);
        up(w, c, "space");
    });
    tick(v, 500);
    position(v, "Frame 1");
    assert!(clip.0.lock().unwrap().starts.is_empty());
    key(v, ".");
    position(v, "Paused · Frame 2");
    key(v, "escape");
    v.simulate_resize(size(px(1360.), px(900.)));
    settle(v);
    v.update(|w, c| {
        let ring = w.find(opener).bounds().dilate(px(3.));
        assert_eq!(w.find(PANEL).bounds().intersect(&ring), ring);
        assert_eq!(w.find(opener).focused(), Some(true));
        assert!(w.try_find(LOAD).is_some());
        assert!(w.try_find(VIEW).is_none());
        assert!(c.global::<OpenedReviews>().0.borrow().is_empty());
    });
    assert_eq!(original, local(v));
    assert_eq!(clip.0.lock().unwrap().opens, 2);
    assert_eq!(*blobs.projected_videos.lock().unwrap(), [0, offset]);
    assert_eq!(*blobs.videos.lock().unwrap(), [offset]);
}

#[gpui_kit::test]
fn hiding_a_playing_viewer_keeps_another_occurrences_approval(cx: &mut TestAppContext) {
    let clip = Arc::new(Clip::default());
    let blobs = Arc::new(Blobs {
        with_decoder: true,
        clip: Some(clip.clone()),
        ..Default::default()
    });
    let second = URL.len() + 2;
    let (app, v) = open(cx, &format!("{URL}\n\n{URL}"), blobs.clone());
    v.update(|w, c| {
        first_load(w, c);
        w.press("enter", c);
    });
    settle(v);
    let permits = v.update(|_, c| crate::media::hold_decode_slots(c));
    key(v, "tab");
    v.update(|w, c| {
        prompt(w, second);
        w.click(("video-load", second), c);
    });
    settle(v);
    key(v, "shift-tab");
    key(v, "shift-tab");
    v.update(|w, c| w.click(VIEW, c));
    settle(v);
    position(v, "Frame 1");
    key(v, "space");
    tick(v, 150);
    assert_eq!(clip.0.lock().unwrap().starts, [1]);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
    v.simulate_visibility_change(WindowVisibility::Hidden);
    drop(permits);
    tick(v, 900);
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    assert_eq!(*blobs.videos.lock().unwrap(), [0, second]);
    v.simulate_visibility_change(WindowVisibility::Visible);
    settle(v);
    v.update(|w, c| {
        assert!(app.read(c).media.viewer.is_none());
        assert_eq!(w.find(VIEW).focused(), Some(true));
        assert!(w.find(("video-view", second)).bounds().size.width > px(0.));
    });
    key(v, "enter");
    position(v, "Frame 1");
    assert_eq!(*blobs.videos.lock().unwrap(), [0, second]);
}

#[gpui_kit::test]
fn movie_one_picture_waits_for_one_delay_and_never_advances(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup_times(cx, &TIMES[..2]);
    key(v, "enter");
    for _ in 0..2 {
        key(v, "space");
        tick(v, 99);
        position(v, "Playing · Frame 1");
        tick(v, 1);
        position(v, "Ended · Frame 1 · 0.100 s");
    }
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.starts, [0, 0]);
    assert!(trace.credits.is_empty());
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_clock_keeps_an_interior_seek_through_single_picture_verification(cx: &mut TestAppContext) {
    use crate::design::{TOGGLE_KNOB, motion};
    use diffz_core::domain::Motion;
    let (blobs, clip, _, v) = setup_times(cx, &[0, 1000]);
    v.update(|w, c| {
        motion::choose(Motion::Off, c);
        assert_eq!(motion::effective(w, c), Motion::Off);
    });
    key(v, "enter");
    let b = v.update(|w, _| w.find("video-timeline").bounds());
    let x = b.left() + TOGGLE_KNOB / 2. + (b.size.width - TOGGLE_KNOB) * 0.751;
    let at = point(x, b.center().y);
    v.simulate_mouse_down(at, MouseButton::Left, Default::default());
    v.simulate_mouse_up(at, MouseButton::Left, Default::default());
    settle(v);
    position(v, "Paused · Frame 1 · 0.751 s");
    assert!(clip.0.lock().unwrap().starts.is_empty());
    key(v, "space");
    tick(v, 248);
    position(v, "Playing · Frame 1 · 0.751 s");
    tick(v, 1);
    position(v, "Ended · Frame 1 · 1.000 s");
    key(v, "space");
    tick(v, 999);
    position(v, "Playing · Frame 1 · 0.000 s");
    tick(v, 1);
    position(v, "Ended · Frame 1 · 1.000 s");
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.starts, [0, 0]);
    assert_eq!(trace.finished, 2);
    assert!(trace.credits.is_empty());
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_clock_resumes_a_blocked_pull_without_repeating_the_delay(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    v.update(|_, c| c.set_reduce_motion(true));
    key(v, "enter");
    let permits = v.update(|_, c| crate::media::hold_decode_slots(c));
    key(v, "space");
    tick(v, 100);
    assert_eq!(clip.0.lock().unwrap().starts, [1]);
    key(v, "space");
    position(v, "Paused · Frame 1");
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    key(v, "space");
    tick(v, 1);
    assert_eq!(clip.0.lock().unwrap().starts, [1]);
    drop(permits);
    settle(v);
    position(v, "Playing · Frame 2 · 0.100 s");
    tick(v, 39);
    position(v, "Playing · Frame 2");
    tick(v, 1);
    position(v, "Playing · Frame 3");
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.starts, [1, 1]);
    assert_eq!(trace.credits, [2]);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_rejects_pressure_before_prepare_and_keeps_the_opener(cx: &mut TestAppContext) {
    let (blobs, clip, app, v) = setup(cx);
    key(v, "enter");
    v.update(|_, c| {
        app.update(c, |a, _| {
            let store = a.media.store.as_mut().unwrap();
            assert!(store.reserve_playback(RETAINED_BYTES - store.retained()));
        })
    });
    key(v, ".");
    v.update(|w, _| assert!(w.find("movie-error").label().unwrap().contains("memory")));
    key(v, "escape");
    v.update(|w, _| assert_eq!(w.find(VIEW).focused(), Some(true)));
    assert!(clip.0.lock().unwrap().starts.is_empty());
    key(v, "enter");
    key(v, ".");
    position(v, "Paused · Frame 2");
    assert_eq!(clip.0.lock().unwrap().starts, [1]);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_controls_keep_identity_and_resume_at_the_latest_throttled_target(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    key(v, "enter");
    key(v, "tab");
    key(v, "tab");
    v.update(|w, c| {
        down(w, c, "space", false);
        down(w, c, "space", true);
        up(w, c, "space");
    });
    settle(v);
    position(v, "Playing · Frame 1");
    key(v, "enter");
    position(v, "Paused · Frame 1");
    key(v, "tab");
    key(v, "tab");
    key(v, "enter");
    position(v, "Paused · Frame 2");
    key(v, "shift-tab");
    key(v, "space");
    position(v, "Paused · Frame 1");
    for _ in 1..16 {
        key(v, ".");
        key(v, ",");
    }
    let previous = v.update(|w, c| w.focused(c).unwrap());
    clip.0.lock().unwrap().throttle = Some(Duration::from_millis(500));
    key(v, ".");
    tick(v, 300);
    clip.0.lock().unwrap().throttle = Some(Duration::from_millis(200));
    key(v, ".");
    tick(v, 199);
    position(v, "Paused · Frame 1");
    assert_eq!(clip.0.lock().unwrap().starts.len(), 16);
    v.update(|w, _| assert!(previous.is_focused(w)));
    tick(v, 1);
    position(v, "Paused · Frame 3");
    key(v, "space");
    position(v, "Paused · Frame 2");
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.opens, 1);
    assert_eq!(&trace.starts[16..], [2, 1]);
    assert_eq!(trace.finished, 18);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_throttle_cannot_cross_escape_or_close(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    key(v, "enter");
    clip.0.lock().unwrap().throttle = Some(Duration::from_secs(1));
    key(v, ".");
    key(v, "escape");
    v.update(|w, _| assert_eq!(w.find(VIEW).focused(), Some(true)));
    key(v, "enter");
    tick(v, 1200);
    position(v, "Frame 1");
    clip.0.lock().unwrap().throttle = Some(Duration::from_secs(1));
    key(v, ".");
    assert!(v.simulate_close());
    v.executor().advance_clock(Duration::from_secs(2));
    v.run_until_parked();
    assert!(clip.0.lock().unwrap().starts.is_empty());
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_toggles_cannot_renew_an_idle_reader(cx: &mut TestAppContext) {
    let (blobs, clip, app, v) = setup_times(cx, &[0, 1000, 2000, 3000, 4000]);
    key(v, "enter");
    key(v, ".");
    let frame = image(&app, v);
    tick(v, 450);
    for _ in 0..4 {
        key(v, "space");
        tick(v, 150);
        key(v, "space");
        tick(v, 400);
        position(v, "Paused · Frame 2");
    }
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    assert!(Arc::ptr_eq(&frame, &image(&app, v)));
    drop(frame);
    key(v, "space");
    tick(v, 399);
    position(v, "Playing · Frame 2");
    tick(v, 1);
    position(v, "Playing · Frame 3");
    tick(v, 1000);
    position(v, "Playing · Frame 4");
    tick(v, 1000);
    position(v, "Ended · Frame 4");
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.opens, 1);
    assert_eq!(trace.starts, [1, 2]);
    assert_eq!(trace.credits, [3]);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_idle_expiry_during_resume_keeps_the_next_step(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup_times(cx, &[0, 1000, 2000, 3000, 4000]);
    key(v, "enter");
    key(v, "space");
    tick(v, 1000);
    position(v, "Playing · Frame 2");
    tick(v, 750);
    key(v, "space");
    tick(v, 500);
    key(v, "space");
    tick(v, 99);
    assert_eq!(clip.0.lock().unwrap().dropped, 0);
    tick(v, 1);
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    position(v, "Playing · Frame 2");
    key(v, ".");
    tick(v, 150);
    position(v, "Paused · Frame 3");
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.opens, 1);
    assert_eq!(trace.starts, [1, 2]);
    assert!(trace.credits.is_empty());
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_unpainted_picture_cannot_keep_a_reader_parked(cx: &mut TestAppContext) {
    let (_, clip, _, v) = setup(cx);
    key(v, "enter");
    key(v, "space");
    v.simulate_resize(size(px(900.), px(80.)));
    tick(v, 100);
    tick(v, 40);
    tick(v, 600);
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    v.simulate_resize(size(px(900.), px(620.)));
    settle(v);
    position(v, "Playing · Frame 3");
    assert_eq!(clip.0.lock().unwrap().starts, [1, 2]);
}

#[gpui_kit::test]
fn movie_slow_steps_outlive_many_parked_passes(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    key(v, "enter");
    for _ in 0..10 {
        for label in [
            "Paused · Frame 2",
            "Paused · Frame 3",
            "Paused · Frame 4",
            "Paused · Frame 1",
        ] {
            key(v, ".");
            position(v, label);
            tick(v, 700);
        }
    }
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.opens, 1);
    assert_eq!(trace.starts, [1, 2, 3].repeat(10));
    assert_eq!(trace.finished, 30);
    assert_eq!(trace.dropped, 30);
    assert!(trace.credits.is_empty());
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_quit_waiting_for_a_permit_drops_the_reader(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    key(v, "enter");
    let permits = v.update(|_, c| crate::media::hold_decode_slots(c));
    key(v, ".");
    assert_eq!(clip.0.lock().unwrap().dropped, 0);
    cx.quit();
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    drop(permits);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_seek_cannot_cross_escape_reopen_or_quit(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    key(v, "enter");
    let permits = v.update(|_, c| crate::media::hold_decode_slots(c));
    for _ in 0..5 {
        key(v, "tab");
    }
    key(v, "end");
    tick(v, 120);
    assert_eq!(clip.0.lock().unwrap().starts, [3]);
    key(v, "escape");
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    key(v, "space");
    drop(permits);
    tick(v, 500);
    position(v, "Frame 1 · 0.000 s");

    let permits = v.update(|_, c| crate::media::hold_decode_slots(c));
    for _ in 0..5 {
        key(v, "tab");
    }
    key(v, "right");
    tick(v, 120);
    assert_eq!(clip.0.lock().unwrap().starts, [3, 1]);
    cx.quit();
    assert_eq!(clip.0.lock().unwrap().dropped, 2);
    drop(permits);
    assert_eq!(*blobs.discoveries.lock().unwrap(), 1);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_close_waiting_for_a_permit_drops_the_reader(cx: &mut TestAppContext) {
    let (_, clip, _, v) = setup(cx);
    key(v, "enter");
    let permits = v.update(|_, c| crate::media::hold_decode_slots(c));
    key(v, ".");
    assert!(v.simulate_close());
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    drop(permits);
    v.run_until_parked();
}

#[gpui_kit::test]
fn movie_steps_deadlines_and_clean_final_paint(cx: &mut TestAppContext) {
    let (blobs, clip, app, v) = setup(cx);
    key(v, "space");
    position(v, "Frame 1 · 0.000 s / 0.400 s");
    v.update(|w, c| {
        down(w, c, "space", true);
        up(w, c, "space");
    });
    tick(v, 500);
    assert!(clip.0.lock().unwrap().starts.is_empty());
    key(v, ".");
    position(v, "Paused · Frame 2 · 0.100 s");
    let old = image(&app, v);
    key(v, "space");
    tick(v, 20);
    key(v, "space");
    tick(v, 400);
    position(v, "Paused · Frame 2");
    key(v, "space");
    tick(v, 19);
    position(v, "Playing · Frame 2");
    tick(v, 1);
    position(v, "Playing · Frame 3 · 0.140 s");
    v.update(|w, _| assert!(!w.has_image_atlas_entry(&old)));
    drop(old);
    v.simulate_resize(size(px(900.), px(80.)));
    tick(v, 160);
    tick(v, 500);
    position(v, "Playing · Frame 3");
    v.simulate_resize(size(px(1360.), px(900.)));
    settle(v);
    position(v, "Ended · Frame 4 · 0.400 s");
    let last = image(&app, v);
    key(v, "space");
    position(v, "Playing · Frame 1");
    v.update(|w, _| assert!(!w.has_image_atlas_entry(&last)));
    key(v, "escape");
    v.update(|w, c| {
        assert_eq!(w.find(VIEW).focused(), Some(true));
        assert!(c.global::<OpenedReviews>().0.borrow().is_empty());
    });
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.opens, 1);
    assert_eq!(trace.starts, [1]);
    assert_eq!(trace.credits, [2, 3]);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_timeline_drag_abort_release_outside_and_keyboard_bounds(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    v.update(|w, c| w.click(VIEW, c));
    settle(v);
    for _ in 0..5 {
        key(v, "tab");
    }
    let bounds = v.update(|w, _| {
        let timeline = w.find("video-timeline");
        assert_eq!(timeline.role(), Some(Role::Slider));
        assert_eq!(timeline.focused(), Some(true));
        timeline.bounds()
    });
    let right = point(px(980.), bounds.center().y);
    v.simulate_mouse_down(bounds.center(), MouseButton::Left, Default::default());
    v.simulate_mouse_move(right, MouseButton::Left, Default::default());
    tick(v, 900);
    position(v, "Seek to 0.400 s");
    assert!(clip.0.lock().unwrap().starts.is_empty());
    v.simulate_mouse_move(right, None, Default::default());
    v.simulate_mouse_up(right, MouseButton::Left, Default::default());
    settle(v);
    position(v, "Paused · Frame 1");
    v.simulate_mouse_down(bounds.center(), MouseButton::Left, Default::default());
    v.simulate_mouse_up(right, MouseButton::Left, Default::default());
    settle(v);
    position(v, "Paused · Frame 4 · 0.400 s");
    key(v, ",");
    position(v, "Paused · Frame 3 · 0.140 s");
    for k in ["end", "home", "right", "right", "left"] {
        key(v, k);
    }
    tick(v, 119);
    assert_eq!(clip.0.lock().unwrap().starts, [3, 2]);
    tick(v, 1);
    position(v, "Paused · Frame 2 · 0.100 s");
    key(v, "end");
    tick(v, 120);
    position(v, "Paused · Frame 4");
    key(v, "home");
    tick(v, 120);
    position(v, "Paused · Frame 1");
    assert_eq!(clip.0.lock().unwrap().starts, [3, 2, 1, 3]);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_exact_end_replays_from_the_poster_and_steps_wrap_without_a_read(cx: &mut TestAppContext) {
    let (blobs, clip, _, v) = setup(cx);
    v.update(|w, c| w.click(VIEW, c));
    settle(v);
    for _ in 0..5 {
        key(v, "tab");
    }
    key(v, "end");
    tick(v, 120);
    position(v, "Paused · Frame 4 · 0.400 s");
    key(v, "space");
    position(v, "Playing · Frame 1 · 0.000 s");
    tick(v, 99);
    assert_eq!(clip.0.lock().unwrap().starts, [3]);
    tick(v, 1);
    position(v, "Playing · Frame 2 · 0.100 s");
    tick(v, 40);
    tick(v, 160);
    tick(v, 100);
    position(v, "Ended · Frame 4 · 0.400 s");
    key(v, ".");
    key(v, ",");
    position(v, "Paused · Frame 1 · 0.000 s");
    key(v, "escape");
    v.update(|w, c| {
        assert_eq!(w.find(VIEW).focused(), Some(true));
        assert!(c.global::<OpenedReviews>().0.borrow().is_empty());
    });
    let trace = clip.0.lock().unwrap();
    assert_eq!(trace.starts, [3, 1]);
    assert_eq!(trace.credits, [2, 3]);
    assert_eq!(trace.opens, 1);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
    assert_eq!(*blobs.projected_videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn movie_supersession_waits_for_reap_even_back_at_same_index(cx: &mut TestAppContext) {
    let (_, clip, _, v) = setup(cx);
    key(v, "enter");
    let permits = v.update(|_, c| crate::media::hold_decode_slots(c));
    key(v, ".");
    key(v, ".");
    key(v, ",");
    assert_eq!(clip.0.lock().unwrap().starts, [1]);
    assert_eq!(clip.0.lock().unwrap().dropped, 1);
    drop(permits);
    settle(v);
    position(v, "Paused · Frame 2");
    assert_eq!(clip.0.lock().unwrap().starts, [1, 1]);
    tick(v, 600);
    assert_eq!(clip.0.lock().unwrap().dropped, 2);
    key(v, ".");
    position(v, "Paused · Frame 3");
    assert_eq!(clip.0.lock().unwrap().starts, [1, 1, 2]);
}

#[gpui_kit::test]
fn movie_refuses_partial_stale_and_rejected_frames_without_retry(cx: &mut TestAppContext) {
    for case in 0..3 {
        let (blobs, clip, app, v) = setup(cx);
        key(v, "enter");
        match case {
            0 => clip.0.lock().unwrap().partial = true,
            1 => clip.0.lock().unwrap().stale = true,
            _ => v.update(|_, c| {
                let media = &app.read(c).media;
                let Some(ImageState::Poster(p)) = media
                    .store
                    .as_ref()
                    .unwrap()
                    .state(&ImageKey::Video(media.description_epoch, 0))
                else {
                    panic!()
                };
                let id = p.image.id;
                c.set_global(crate::design::ViewerAtlas(Rc::new(move |image| {
                    image.id == id
                })));
            }),
        }
        key(v, ".");
        tick(v, 1000);
        key(v, "space");
        key(v, ".");
        v.update(|w, c| {
            assert!(w.find("movie-error").visible());
            assert!(w.try_find("video-position").is_none());
            assert!(app.read(c).media.playing_image().is_none());
        });
        assert_eq!(clip.0.lock().unwrap().starts, [1]);
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
    }
}

#[gpui_kit::test]
fn movie_hide_deactivate_refresh_and_replace_end_the_opening(cx: &mut TestAppContext) {
    for case in 0..4 {
        let (blobs, clip, app, v) = setup(cx);
        key(v, "enter");
        key(v, ".");
        let old = image(&app, v);
        match case {
            0 => {
                v.simulate_visibility_change(WindowVisibility::Hidden);
                v.simulate_visibility_change(WindowVisibility::Visible);
            }
            1 => {
                v.deactivate_window();
                v.update(|w, _| w.activate_window());
            }
            2 => refresh_pr(v, &app, &blobs, review(URL).snapshot),
            _ => v.update(|_, c| app.update(c, |a, c| a.install(review("No video."), vec![], c))),
        }
        tick(v, 900);
        v.update(|w, c| {
            assert!(!w.has_image_atlas_entry(&old));
            assert!(app.read(c).media.viewer.is_none());
            if case < 2 {
                assert_eq!(w.find(VIEW).focused(), Some(true));
            }
            if case == 2 {
                assert!(app.read(c).context_selector.is_focused(w));
                assert!(w.find(LOAD).visible());
            }
        });
        if case < 2 {
            key(v, "enter");
            position(v, "Frame 1");
        }
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
        assert_eq!(clip.0.lock().unwrap().dropped, 1);
    }
}

#[gpui_kit::test]
fn movie_does_not_open_the_clip_on_empty_or_failed_viewer_paint(cx: &mut TestAppContext) {
    let (blobs, clip, app, v) = setup(cx);
    v.simulate_resize(size(px(900.), px(80.)));
    settle(v);
    key(v, "enter");
    key(v, "space");
    assert!(matches!(
        app.read_with(v, |a, _| a.media.viewer.clone()),
        Some(ViewerAt::Video(_))
    ));
    assert_eq!(clip.0.lock().unwrap().opens, 0);
    v.update(|_, c| c.set_global(crate::design::ViewerAtlas(Rc::new(|_| false))));
    v.simulate_resize(size(px(900.), px(620.)));
    settle(v);
    assert_eq!(clip.0.lock().unwrap().opens, 0);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
    v.update(|w, c| {
        assert!(w.find(("video-error", 0usize)).visible());
        assert!(app.read(c).media.viewer.is_none());
    });
}
