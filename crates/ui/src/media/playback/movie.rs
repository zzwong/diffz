//! A movie borrows the approved occurrence. It has no route back to transport.
mod pass;
use super::*;
use crate::design::{ScrubPhase, VideoAction, VideoControls, note, video_overlay};
use crate::theme::Ground;
use diffz_core::{media::video, review_details::description::VideoSource};
use gpui_kit::{AnyElement, KeyDownEvent, TestSupportExt, prelude::*};

pub(super) struct Movie {
    source: VideoSource,
    name: String,
    poster: ImageId,
    clip: Arc<dyn video::Clip>,
    lease: Option<PlayerLease>,
    // Absent until the poster paints and while a pass owns it through reap.
    owner: Option<Box<dyn video::Playback>>,
    reader: Option<Box<dyn video::Frames>>,
    serial: u64,
    credit: bool,
    index: usize,
    // A seek can land inside a long frame. Keep its exact time so successive
    // small keyboard adjustments can reach the following boundary.
    elapsed: u32,
    target: Option<usize>,
    requested: Option<u32>,
    dragging: bool,
    pending: Option<VideoAction>,
}

impl Movie {
    fn last(&self) -> usize {
        self.clip.boundaries_ms().len() - 2
    }

    fn delay(&self) -> Duration {
        let times = self.clip.boundaries_ms();
        Duration::from_millis((times[self.index + 1] - times[self.index]).into())
    }

    fn cancel_pass(&mut self) {
        self.reader = None;
        self.credit = false;
        self.target = None;
    }
}

impl Workbench {
    pub(crate) fn open_movie(
        &mut self,
        source: &VideoSource,
        poster: ImageId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ImageKey::Video(self.media.description_epoch, source.offset());
        let Some(store) = &self.media.store else {
            return;
        };
        let Some(ImageState::Poster(p)) = store.state(&key) else {
            return;
        };
        let Some(offer) = self
            .media
            .description
            .as_ref()
            .and_then(|d| d.posters().find(|o| o.prompt.source == *source))
        else {
            return;
        };
        let Some(clip) = &p.clip else { return };
        if self.media.viewer.is_some()
            || p.image.id != poster
            || store.presentation(&key).failed()
            || !self
                .active
                .as_ref()
                .is_some_and(|a| source.address(&a.snapshot).is_some())
        {
            return;
        }
        let movie = Movie {
            source: source.clone(),
            name: offer.name.clone(),
            poster,
            clip: clip.clone(),
            lease: None,
            owner: None,
            reader: None,
            serial: 0,
            credit: false,
            index: 0,
            elapsed: 0,
            target: None,
            requested: None,
            dragging: false,
            pending: None,
        };
        self.media.stop_playback();
        self.media
            .store
            .as_mut()
            .unwrap()
            .pin_video(Some(key.clone()));
        self.media.movie_opening += 1;
        self.media.playback.movie = Some(movie);
        self.media.suspend_panel();
        self.media.viewer = Some(ViewerAt::Video(key));
        self.media.viewer_focus.focus(w, cx);
        cx.notify();
    }

    // The covered panel and the viewer share the poster's presentation. A
    // refusal on either surface can precede the viewer's deferred paint report.
    pub(crate) fn reconcile_movie(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = &self.media.store else {
            return;
        };
        let failed = |key: &ImageKey| {
            !matches!(store.state(key), Some(ImageState::Poster(_)))
                || store.presentation(key).failed()
        };
        if let Some(ViewerAt::Video(key)) = &self.media.viewer {
            if failed(key) {
                self.close_viewer(w, cx);
            }
        } else if let Some(description) = &self.media.description
            && let Some(offer) = description.posters().find(|o| o.actions.view.is_focused(w))
            && failed(&ImageKey::Video(
                self.media.description_epoch,
                offer.prompt.source.offset(),
            ))
        {
            offer.actions.open.focus(w, cx);
        }
    }

    pub(crate) fn interrupt_movie(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.media.viewer, Some(ViewerAt::Video(_))) {
            self.close_viewer(w, cx);
            for image in self.media.take_retired() {
                cx.drop_image(image, Some(w));
            }
        }
    }

    fn current_movie(&self, w: &Window) -> bool {
        let Some(movie) = &self.media.playback.movie else {
            return false;
        };
        let Some(ViewerAt::Video(key)) = &self.media.viewer else {
            return false;
        };
        w.is_visible() && w.is_window_active() && self.media.playback.refusal.is_none()
            && self.active.as_ref().is_some_and(|a| movie.source.address(&a.snapshot).is_some())
            && *key == ImageKey::Video(self.media.description_epoch, movie.source.offset())
            && self.media.store.as_ref().is_some_and(|s| s.generation() == self.media.generation
                && matches!(s.state(key), Some(ImageState::Poster(p)) if p.image.id == movie.poster))
    }

    pub(in crate::media) fn movie_viewer(
        &self,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ViewerAt::Video(key) = self.media.viewer.as_ref()? else {
            return None;
        };
        let store = self.media.store.as_ref()?;
        let player = &self.media.playback;
        let movie = player.movie.as_ref()?;
        let ImageState::Poster(p) = store.state(key)? else {
            return None;
        };
        let frame = player.image.as_ref().map(|i| i.id);
        let surface = image_fill(
            player.image.as_ref().unwrap_or(&p.image).clone(),
            CANVAS,
            self.skin(),
            frame.is_none().then(|| store.presentation(key)),
        );
        let cancel = player.cancel.clone();
        let serial = movie.serial;
        let paint = cx.listener(move |app, ok: &bool, w, cx| {
            let player = &app.media.playback;
            if !cancel.cancelled()
                && player.movie.as_ref().is_some_and(|m| m.serial == serial)
                && player.image.as_ref().map(|i| i.id) == frame
                && app.current_movie(w)
            {
                app.movie_painted(*ok, w, cx);
            }
        });
        let cancel = player.cancel.clone();
        let close = cx.listener(move |app, _: &(), w, cx| {
            if !cancel.cancelled() {
                app.close_viewer(w, cx);
            }
        });
        let mut overlay = video_overlay(
            &movie.name,
            movie.source.number(),
            surface.on_paint(move |ok, w, c| paint(&ok, w, c)),
            self.skin(),
            w,
        )
        .focus(&self.media.viewer_focus)
        .esc_handled_elsewhere()
        .on_dismiss(move |w, c| close(&(), w, c));
        if let Some(why) = &player.refusal {
            overlay = overlay.footer(
                note("movie-error", why.clone(), self.skin(), Ground::Raised).test_support(),
            );
        } else if player.painted_still.is_some() {
            let cancel = player.cancel.clone();
            let action = cx.listener(move |app, a: &VideoAction, w, cx| {
                if !cancel.cancelled() {
                    app.movie_action(*a, w, cx);
                }
            });
            let controls = VideoControls {
                state: player.state,
                elapsed: movie.elapsed,
                duration: movie.clip.duration_ms(),
                requested: movie.requested,
            };
            overlay = overlay.footer(controls.draw(
                &self.media.video_focus,
                self.skin(),
                move |a, w, c| action(&a, w, c),
            ));
        }
        // GPUI retains pending button clicks by element identity across renders.
        Some(
            gpui_kit::div()
                .absolute()
                .inset_0()
                .id(("movie-opening", self.media.movie_opening))
                .child(overlay)
                .into_any_element(),
        )
    }

    pub(in crate::media) fn movie_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use VideoAction::*;
        let key = event.keystroke.key.as_str();
        if matches!(key, "space" | "enter") && (event.is_held || w.default_prevented()) {
            w.prevent_default();
            return true;
        }
        let focus = self.media.video_focus.iter().position(|h| h.is_focused(w));
        let action = match key {
            "enter" | "space" => match focus {
                Some(0) => Toggle,
                Some(1) => Previous,
                Some(2) => Next,
                _ if key == "space"
                    && (focus == Some(3) || self.media.viewer_focus.is_focused(w)) =>
                {
                    Toggle
                }
                _ => return false,
            },
            _ => match VideoAction::key(key, focus == Some(3)) {
                Some(a) => a,
                None => return false,
            },
        };
        if (!event.is_held || matches!(action, Earlier | Later)) && !w.default_prevented() {
            self.movie_action(action, w, cx);
        }
        w.prevent_default();
        true
    }

    fn movie_painted(&mut self, ok: bool, w: &mut Window, cx: &mut Context<Self>) {
        let player = &mut self.media.playback;
        if !ok {
            if player.image.is_none() {
                self.close_viewer(w, cx);
            } else {
                self.movie_failed("This device couldn’t display the video.", w, cx);
            }
            return;
        }
        let movie = player.movie.as_mut().unwrap();
        if player.painted_still.is_none() {
            player.painted_still = Some(movie.poster);
            movie.owner = Some(movie.clip.clone().open());
            cx.notify();
            return;
        }
        if !matches!(
            std::mem::take(&mut player.presentation),
            Presentation::AwaitingPaint(_)
        ) {
            return;
        }
        let n = movie.index as u32 + 1;
        let playing = matches!(player.state, Transport::Playing(_));
        player.state = if playing {
            Transport::Playing(n)
        } else {
            Transport::Paused(n)
        };
        movie.elapsed = movie
            .requested
            .take()
            .unwrap_or(movie.clip.boundaries_ms()[movie.index]);
        cx.notify();
        if let Some(action) = movie.pending.take() {
            self.movie_action(action, w, cx);
        } else if playing && matches!(player.delay, Some(Delay::Elapsed)) {
            self.request_frame(w, cx);
        }
    }

    fn movie_action(&mut self, action: VideoAction, w: &mut Window, cx: &mut Context<Self>) {
        use Transport::*;
        use VideoAction::*;
        if !self.current_movie(w) || self.media.playback.painted_still.is_none() {
            return;
        }
        let player = &mut self.media.playback;
        let movie = player.movie.as_mut().unwrap();
        if matches!(player.presentation, Presentation::AwaitingPaint(_)) {
            if let Drag(phase, _) = action {
                if phase != ScrubPhase::Start && !movie.dragging {
                    return;
                }
                movie.dragging = true;
            }
            movie.pending = Some(action);
            return;
        }
        let i = movie.index;
        let n = i as u32 + 1;
        let playing = matches!(player.state, Playing(_));
        let ended = matches!(player.state, Ended(_));
        let duration = movie.clip.duration_ms();
        let time = movie.requested.unwrap_or(movie.elapsed);
        if matches!(action, Drag(phase,_) if phase != ScrubPhase::Start) && !movie.dragging {
            return;
        }
        // Toggling the presentation clock must not renew the idle reader's
        // timer. Seeks, deferred starts and credited pulls remain replaceable.
        if action != Toggle || movie.reader.is_none() || movie.credit {
            player.job = None;
        }
        let delay = player.delay.take();
        movie.dragging = false;
        player.state = Paused(n);
        cx.notify();
        match action {
            Toggle if playing => {
                player.delay = match delay {
                    Some(Delay::Running { deadline, .. }) => Some(Delay::Paused(
                        deadline.saturating_duration_since(cx.background_executor().now()),
                    )),
                    other => other,
                };
                if movie.target.is_some() {
                    movie.cancel_pass();
                }
                movie.requested = None;
                self.park_movie(w, cx);
            }
            Toggle => {
                player.state = Playing(n);
                let replay = ended
                    || (movie.elapsed == duration
                        && movie.requested.is_none()
                        && movie.target.is_none());
                if movie.last() == 0 && (replay || player.image.is_none()) {
                    // Verify EOF even for one picture. Carry the poster's
                    // committed seek into the decoded frame unless replaying.
                    movie.cancel_pass();
                    movie.requested = (!replay && time != 0).then_some(time);
                    movie.target = Some(0);
                    self.drive_movie(w, cx);
                } else if replay {
                    movie.cancel_pass();
                    self.show_movie_frame(0, None, w, cx);
                } else if movie.target.is_some() {
                    self.drive_movie(w, cx);
                } else if movie.requested.is_some() {
                    self.commit_seek(w, cx);
                } else if matches!(delay, Some(Delay::Elapsed)) {
                    player.delay = delay;
                    self.request_frame(w, cx);
                } else {
                    let remaining = match delay {
                        Some(Delay::Paused(d)) => d,
                        _ => movie.delay(),
                    };
                    self.wait_for_frame(remaining, w, cx);
                }
            }
            Previous | Next => {
                let base = movie.target.unwrap_or(i);
                let index = if action == Previous {
                    base.saturating_sub(1)
                } else if base == movie.last() {
                    0
                } else {
                    base + 1
                };
                movie.requested = None;
                self.select_frame(index, w, cx);
            }
            _ => {
                movie.cancel_pass();
                let ms = match action {
                    Earlier => time.saturating_sub(100),
                    Later => time + 100,
                    Seek(ms) | Drag(_, ms) => ms,
                    _ => unreachable!(),
                }
                .min(duration);
                movie.requested = Some(ms);
                match action {
                    Drag(ScrubPhase::Abort, _) => movie.requested = None,
                    Drag(ScrubPhase::Start | ScrubPhase::Move, _) => movie.dragging = true,
                    Drag(ScrubPhase::Finish, _) => self.commit_seek(w, cx),
                    _ => self.movie_timer(Duration::from_millis(120), Self::commit_seek, w, cx),
                }
            }
        }
    }

    fn commit_seek(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let movie = self.media.playback.movie.as_mut().unwrap();
        let Some(ms) = movie.requested else { return };
        let index = movie.clip.frame_at(ms);
        self.select_frame(index, w, cx);
    }

    fn select_frame(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let movie = self.media.playback.movie.as_mut().unwrap();
        if movie.credit || index != movie.index + 1 {
            movie.cancel_pass();
        }
        if index == 0 {
            self.show_movie_frame(0, None, w, cx);
        } else {
            movie.target = Some(index);
            self.drive_movie(w, cx);
        }
    }

    pub(super) fn movie_due(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.current_movie(w) {
            return;
        }
        let player = &mut self.media.playback;
        let movie = player.movie.as_mut().unwrap();
        if movie.index == movie.last() {
            // The last paint and its deadline can precede the worker's clean exit.
            if movie.owner.is_some() {
                player.state = Transport::Ended(movie.index as u32 + 1);
                movie.elapsed = movie.clip.duration_ms();
                movie.cancel_pass();
                cx.notify();
            }
            return;
        }
        movie.target = Some(movie.index + 1);
        self.drive_movie(w, cx);
    }

    fn show_movie_frame(
        &mut self,
        index: usize,
        image: Option<Arc<RenderImage>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let player = &mut self.media.playback;
        let movie = player.movie.as_mut().unwrap();
        movie.index = index;
        movie.target = None;
        player.presentation = Presentation::AwaitingPaint(None);
        if let Some(old) = std::mem::replace(&mut player.image, image) {
            cx.drop_image(old, Some(w));
        }
        cx.notify();
        if player.image.is_none() {
            movie.lease = None;
        }
        let delay = movie.requested.map_or_else(
            || movie.delay(),
            |ms| Duration::from_millis((movie.clip.boundaries_ms()[index + 1] - ms).into()),
        );
        if matches!(player.state, Transport::Playing(_)) {
            self.wait_for_frame(delay, w, cx);
        } else {
            player.delay = Some(Delay::Paused(delay));
            self.park_movie(w, cx);
        }
    }

    fn movie_failed(&mut self, why: &str, w: &mut Window, cx: &mut Context<Self>) {
        let player = &mut self.media.playback;
        let movie = player.movie.as_mut().unwrap();
        movie.cancel_pass();
        movie.owner = None;
        movie.lease = None;
        movie.pending = None;
        player.job = None;
        player.delay = None;
        player.refusal = Some(why.to_owned());
        if let Some(image) = player.image.take() {
            cx.drop_image(image, Some(w));
        }
        self.media.viewer_focus.focus(w, cx);
        cx.notify();
    }
}
