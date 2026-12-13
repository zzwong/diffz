//! A pull belongs to one viewer opening. A displayed frame waits without a decode slot.
mod movie;
use super::*;
use crate::{
    app::Workbench,
    design::{ImageSurface, PlaybackAction, Transport, image_fill, texture},
};
use diffz_core::{
    domain::digest,
    media::animation::{self, Animation},
    provider::Cancellation,
    revisions::DISK_CHANGED,
};
use gpui_kit::{AppContext, Context, ImageId, Task, Window};
use std::time::{Duration, Instant};

enum Delay {
    Running { deadline: Instant, _timer: Task<()> },
    Paused(Duration),
    // A movie can cancel a blocked pull on pause. Its previous frame has
    // already waited, unlike a poster that has never started playing.
    Elapsed,
}

#[derive(Default)]
enum Presentation {
    #[default]
    Ready,
    AwaitingPaint(Option<PlaybackAction>),
}

#[derive(Default)]
pub(super) struct Playback {
    pub state: Transport,
    pub image: Option<Arc<RenderImage>>,
    pub refusal: Option<String>,
    pub painted_still: Option<ImageId>,
    presentation: Presentation,
    movie: Option<movie::Movie>,
    stream: Option<Box<Animation>>,
    cancel: Cancellation,
    delay: Option<Delay>,
    job: Option<Task<()>>,
    // Pause can race a synchronous pull. Keep its result, but don't present it.
    pending: Option<Pull>,
    stepping: bool,
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl MediaView {
    pub(crate) fn stop_playback(&mut self) {
        if let Some(image) = self.playback.image.take() {
            self.retired.push(image);
        }
        self.playback = Playback::default();
        if let Some(store) = &mut self.store {
            store.pin_video(None);
            store.reserve_playback(0);
        }
    }

    #[cfg(test)]
    pub(crate) fn playing_image(&self) -> Option<Arc<RenderImage>> {
        self.playback.image.clone()
    }
}

struct Pull {
    stream: Option<Box<Animation>>,
    image: Option<Arc<RenderImage>>,
    number: u32,
    delay: Duration,
}

fn pull(mut stream: Box<Animation>) -> Result<Pull, String> {
    let frame = stream
        .next()
        .ok_or("The animation has no more frames.")?
        .map_err(|e| e.to_string())?;
    // Frame one is already in the store. Reconstruct it only for disposal and timing.
    let image = if frame.number == 1 {
        None
    } else {
        Some(texture(&frame.image).ok_or("Couldn’t draw this frame.")?)
    };
    Ok(Pull {
        stream: (!frame.last).then_some(stream),
        image,
        number: frame.number,
        delay: frame.delay,
    })
}

fn open(
    services: &dyn WorkbenchServices,
    snapshot: &Snapshot,
    file: &FileId,
    side: Side,
    identity: &str,
    cancel: Cancellation,
) -> Result<Box<Animation>, String> {
    const CHANGED: &str = "The image changed. Refresh the review to play it.";
    let cap = Budget::default().source_bytes;
    let bytes = match services.read_blob(snapshot, file, side, cap, cancel.clone()) {
        BlobRead::Bytes(bytes) => bytes,
        BlobRead::Unavailable(reason) if reason == DISK_CHANGED => return Err(CHANGED.into()),
        _ => return Err("Couldn’t read the animation again.".into()),
    };
    if cancel.cancelled() || bytes.len() as u64 > cap || digest(&[&bytes]) != identity {
        return Err(CHANGED.into());
    }
    Animation::new(bytes, cancel)
        .map(Box::new)
        .map_err(|e| e.to_string())
}

impl Workbench {
    fn playable_still(&self) -> Option<ImageId> {
        let ViewerAt::File { file, side, .. } = self.media.viewer.as_ref()? else {
            return None;
        };
        let ImageState::Ready(ready) = self.media.store.as_ref()?.state(&ImageKey::File {
            file: file.clone(),
            side: *side,
        })?
        else {
            return None;
        };
        ready.source_digest.as_ref().map(|_| ready.image.id)
    }

    pub(super) fn viewer_surface(&self, ready: &Ready, cx: &mut Context<Self>) -> ImageSurface {
        let player = &self.media.playback;
        let image = player.image.as_ref().unwrap_or(&ready.image);
        // Share a still's device refusal across cards and the viewer. A failed
        // animation frame must not poison the still that replaces it.
        let presentation = if player.image.is_none()
            && let Some(ViewerAt::File { file, side, .. }) = &self.media.viewer
        {
            self.media.store.as_ref().map(|store| {
                store.presentation(&ImageKey::File {
                    file: file.clone(),
                    side: *side,
                })
            })
        } else {
            None
        };
        let surface = image_fill(image.clone(), ready.preview, self.skin(), presentation);
        if ready.source_digest.is_none() || player.refusal.is_some() {
            return surface;
        }
        // The store reuses the same still across openings. The cancellation token
        // belongs to this opening and pass, while the IDs distinguish its frames.
        let cancel = player.cancel.clone();
        let still = ready.image.id;
        let frame = player.image.as_ref().map(|image| image.id);
        let report = cx.listener(move |app, painted: &bool, window, cx| {
            if cancel.cancelled()
                || app.playable_still() != Some(still)
                || app.media.playback.image.as_ref().map(|image| image.id) != frame
            {
                return;
            }
            if !painted {
                if frame.is_some() {
                    app.refuse_playback(
                        "This device couldn’t display the animation.".into(),
                        window,
                        cx,
                    );
                } else {
                    // The common surface already supplies the still's failure notice.
                    app.media.stop_playback();
                    app.media.viewer_focus.focus(window, cx);
                    cx.notify();
                }
                return;
            }
            let player = &mut app.media.playback;
            if frame.is_none() && player.painted_still != Some(still) {
                player.painted_still = Some(still);
                cx.notify();
            } else if let Presentation::AwaitingPaint(action) =
                std::mem::take(&mut player.presentation)
            {
                if let Some(action) = action {
                    app.playback_action(action, window, cx);
                } else if player.delay.is_none() && matches!(player.state, Transport::Playing(_)) {
                    // The frame's deadline elapsed before the window drew it.
                    app.request_frame(window, cx);
                }
            }
        });
        surface.on_paint(move |painted, w, cx| report(&painted, w, cx))
    }

    pub(super) fn playback_action(
        &mut self,
        action: PlaybackAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use PlaybackAction::*;
        use Transport::*;
        let player = &self.media.playback;
        let Some(still) = player.painted_still else {
            return;
        };
        if !window.visibility().is_visible() || self.playable_still() != Some(still) {
            return;
        }
        let ended = matches!(player.state, Ended(_));
        if let Presentation::AwaitingPaint(pending) = &mut self.media.playback.presentation {
            // Last input wins. Pause and resume change the clock immediately;
            // replacing the frame or starting a pass must wait for paint success.
            if action != Toggle || ended {
                *pending = Some(action);
                return;
            }
            *pending = None;
        }
        if action == Restart || ended {
            self.media.stop_playback();
            self.media.playback.painted_still = Some(still);
            cx.notify();
            if action != Toggle {
                return;
            }
        }
        let player = &mut self.media.playback;
        let delay = player.delay.take();
        let n = match player.state {
            Playing(n) if action == Toggle => {
                if let Some(Delay::Running { deadline, .. }) = delay {
                    let now = cx.background_executor().now();
                    player.delay = Some(Delay::Paused(deadline.saturating_duration_since(now)));
                }
                player.state = Paused(n);
                cx.notify();
                return;
            }
            Playing(n) | Paused(n) => n,
            _ => 1,
        };
        player.stepping = action == Step;
        player.state = if player.stepping {
            Paused(n)
        } else {
            Playing(n)
        };
        cx.notify();
        if let (Toggle, Some(Delay::Paused(remaining))) = (action, delay) {
            self.wait_for_frame(remaining, window, cx);
        } else if let Some(frame) = player.pending.take() {
            self.present(frame, window, cx);
        } else if player.job.is_none() {
            self.request_frame(window, cx);
        }
    }

    fn request_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Presentation::AwaitingPaint(_) = self.media.playback.presentation {
            self.park_movie(window, cx);
            return;
        }
        if self.media.playback.movie.is_some() {
            self.movie_due(window, cx);
            return;
        }
        let Some(ViewerAt::File { file, side, from }) = self.media.viewer.clone() else {
            return;
        };
        let Some(active) = &self.active else { return };
        // Load Images authorizes hosted previews, not a second read for playback.
        if !is_local(&active.snapshot) {
            return;
        }
        let snapshot = active.snapshot.clone();
        let Some(store) = self.media.store.as_mut() else {
            return;
        };
        if store.snapshot() != &snapshot.id || !window.visibility().is_visible() {
            return;
        }
        let key = ImageKey::File {
            file: file.clone(),
            side,
        };
        let Some(ImageState::Ready(ready)) = store.state(&key) else {
            return;
        };
        if self.media.playback.painted_still != Some(ready.image.id) {
            return;
        }
        let Some(identity) = ready.source_digest.clone() else {
            return;
        };
        let generation = store.generation();
        let stream = self.media.playback.stream.take();
        if stream.is_none() && !store.reserve_playback(animation::RESERVATION) {
            self.refuse_playback("Not enough memory for playback.".into(), window, cx);
            return;
        }
        #[cfg(test)]
        {
            self.media.playback_pulls += 1;
        }
        let services = self.services.clone();
        let slots = self.media.slots.clone();
        let gate = self.media.playback_gate.clone();
        let cancel = self.media.playback.cancel.clone();
        let work = cancel.clone();
        let at = ViewerAt::File {
            file: file.clone(),
            side,
            from,
        };
        self.media.playback.job = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    // A cancelled codec may still be returning on another thread. Never
                    // overlap its allocation with a restart, even across reviews.
                    let _guard = gate.lock().await;
                    slots
                        .run(|| {
                            if work.cancelled() {
                                return Err(String::new());
                            }
                            let stream = match stream {
                                Some(stream) => stream,
                                None => open(&*services, &snapshot, &file, side, &identity, work)?,
                            };
                            pull(stream)
                        })
                        .await
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                if cancel.cancelled()
                    || app.media.generation != generation
                    || app.media.viewer.as_ref() != Some(&at)
                {
                    return;
                }
                let player = &mut app.media.playback;
                player.job = None;
                match result {
                    Err(why) => app.refuse_playback(why, window, cx),
                    Ok(frame)
                        if !player.stepping && matches!(player.state, Transport::Paused(_)) =>
                    {
                        player.pending = Some(frame)
                    }
                    Ok(frame) => app.present(frame, window, cx),
                }
            });
        }));
    }

    fn refuse_playback(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        self.media.stop_playback();
        self.media.playback.refusal = Some(why);
        self.media.viewer_focus.focus(window, cx);
        cx.notify();
    }

    fn present(&mut self, frame: Pull, window: &mut Window, cx: &mut Context<Self>) {
        let player = &mut self.media.playback;
        let Pull {
            stream,
            image,
            number,
            delay,
        } = frame;
        player.stream = stream;
        if image.is_some() {
            player.presentation = Presentation::AwaitingPaint(None);
        }
        if let Some(old) = std::mem::replace(&mut player.image, image) {
            cx.drop_image(old, Some(window));
        }
        cx.notify();
        if player.stream.is_none() {
            player.state = Transport::Ended(number);
        } else if player.stepping {
            if number == 1 {
                self.request_frame(window, cx);
            } else {
                player.state = Transport::Paused(number);
                player.delay = Some(Delay::Paused(delay));
            }
        } else {
            player.state = Transport::Playing(number);
            self.wait_for_frame(delay, window, cx);
        }
    }

    fn wait_for_frame(&mut self, delay: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let player = &mut self.media.playback;
        let cancel = player.cancel.clone();
        let deadline = cx.background_executor().now() + delay;
        let wait = cx.background_executor().timer(delay);
        let timer = cx.spawn_in(window, async move |this, cx| {
            wait.await;
            let _ = this.update_in(cx, |app, window, cx| {
                if !cancel.cancelled() && matches!(app.media.playback.state, Transport::Playing(_))
                {
                    let player = &mut app.media.playback;
                    player.delay = player.movie.as_ref().map(|_| Delay::Elapsed);
                    app.request_frame(window, cx);
                }
            });
        });
        player.delay = Some(Delay::Running {
            deadline,
            _timer: timer,
        });
    }
}
