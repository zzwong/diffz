use super::*;
use video::Failure;

const DECODE: &str = "Couldn’t decode this video.";
const MEMORY: &str = "Not enough memory for playback.";

impl Workbench {
    pub(super) fn movie_timer(
        &mut self,
        delay: Duration,
        fire: fn(&mut Self, &mut Window, &mut Context<Self>),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let player = &mut self.media.playback;
        let wait = cx.background_executor().timer(delay);
        let cancel = player.cancel.clone();
        player.job = Some(cx.spawn_in(w, async move |this, cx| {
            wait.await;
            let _ = this.update_in(cx, |app, w, cx| {
                if !cancel.cancelled() && app.current_movie(w) {
                    app.media.playback.job = None;
                    fire(app, w, cx);
                }
            });
        }));
    }

    // A picture gets one grace period, starting at its first pause or
    // missed paint deadline. Only new credit earns another one.
    pub(in crate::media::playback) fn park_movie(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let player = &self.media.playback;
        if player.job.is_none()
            && let Some(movie) = &player.movie
            && movie.reader.is_some()
            && !movie.credit
            && movie.index != movie.last()
        {
            self.movie_timer(
                Duration::from_millis(600),
                |app, _, _| app.media.playback.movie.as_mut().unwrap().reader = None,
                w,
                cx,
            );
        }
    }

    pub(super) fn drive_movie(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let player = &mut self.media.playback;
        let movie = player.movie.as_mut().unwrap();
        let Some(index) = movie.target else { return };
        if let Some(reader) = &mut movie.reader {
            // A parked reader may resume before its expiry. Never let that
            // timer cancel the next pull or hide a decoder failure.
            player.job = None;
            if !movie.credit && reader.advance().is_err() {
                return self.movie_failed(DECODE, w, cx);
            }
        } else {
            // A superseded pass still owns the clip until its worker returns.
            let Some(mut owner) = movie.owner.take() else {
                return;
            };
            if movie.lease.is_none() {
                movie.lease = self.media.store.as_mut().unwrap().reserve_player();
            }
            let Some(lease) = &movie.lease else {
                return self.movie_failed(MEMORY, w, cx);
            };
            let reader = match owner.prepare(index) {
                Ok(r) => r,
                Err(Failure::Throttled(delay)) => {
                    // Keep only the live target. Input replaces this job and
                    // closing the viewer drops it, just like a pending seek.
                    movie.owner = Some(owner);
                    if player.image.is_none() {
                        movie.lease = None;
                    }
                    return self.movie_timer(
                        delay.max(Duration::from_millis(1)),
                        Self::drive_movie,
                        w,
                        cx,
                    );
                }
                Err(_) => return self.movie_failed(DECODE, w, cx),
            };
            movie.reader = Some(reader);
            movie.serial += 1;
            let serial = movie.serial;
            let charge = lease.worker.clone();
            let gate = self.media.playback_gate.clone();
            let slots = self.media.slots.clone();
            let cancel = player.cancel.clone();
            cx.spawn_in(w, async move |this, cx| {
                let (owner, result, _charge) = cx
                    .background_spawn(async move {
                        let _guard = gate.lock().await;
                        let result = slots.run(|| owner.run()).await;
                        (owner, result, charge)
                    })
                    .await;
                let _ = this.update_in(cx, |app, w, cx| {
                    if cancel.cancelled() || !app.current_movie(w) {
                        return;
                    }
                    let player = &mut app.media.playback;
                    let movie = player.movie.as_mut().unwrap();
                    if movie.serial != serial {
                        return;
                    }
                    movie.owner = Some(owner);
                    if movie.reader.is_none() {
                        app.drive_movie(w, cx);
                    } else if let Err(error) = result {
                        let why = match error {
                            Failure::Timeout => "Video playback timed out.",
                            Failure::Unavailable => "The video decoder is unavailable.",
                            _ => DECODE,
                        };
                        app.movie_failed(why, w, cx);
                    } else if movie.credit {
                        app.receive_movie(w, cx);
                    } else if movie.index == movie.last()
                        && matches!(player.delay, Some(Delay::Elapsed))
                        && matches!(player.state, Transport::Playing(_))
                    {
                        app.request_frame(w, cx);
                    }
                });
            })
            .detach();
        }
        movie.credit = true;
        self.receive_movie(w, cx);
    }

    // The reader owns the sole handoff. Poll only an outstanding credit; a
    // sleeping or paused presentation needs no polling task or forwarded frame.
    fn receive_movie(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let player = &mut self.media.playback;
        player.job = None;
        let movie = player.movie.as_mut().unwrap();
        let Some(reader) = &mut movie.reader else {
            return;
        };
        let frame = match reader.receive(Duration::ZERO) {
            Ok(Some(f)) => f,
            Ok(None) if movie.owner.is_none() => {
                return self.movie_timer(Duration::from_millis(4), Self::receive_movie, w, cx);
            }
            Err(_) if movie.owner.is_none() => return, // run reports the terminal error
            _ => return self.movie_failed(DECODE, w, cx),
        };
        movie.credit = false;
        let times = movie.clip.boundaries_ms();
        if movie.serial != frame.serial
            || movie.target != Some(frame.index)
            || frame.start_ms != times[frame.index]
            || frame.delay_ms != times[frame.index + 1] - frame.start_ms
        {
            return self.movie_failed(DECODE, w, cx);
        }
        let Some(image) = movie.lease.as_ref().unwrap().texture(&frame.bgra) else {
            return self.movie_failed(MEMORY, w, cx);
        };
        drop(frame.bgra);
        self.show_movie_frame(frame.index, Some(image), w, cx);
    }
}
