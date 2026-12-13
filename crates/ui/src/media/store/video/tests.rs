use super::*;
use diffz_core::review_details::description::{Block, Passage, VideoRoute, blocks};

fn demands() -> Vec<VideoPrompt> {
    let mut snapshot = crate::media::tests::hosted(&["a.png"]);
    snapshot.overview.description =
        Some("https://github.com/user-attachments/assets/demo.mp4\n\n".repeat(4));
    let mut parts = blocks(&Arc::new(snapshot));
    let Block::WithVideos(cards) = parts.pop().unwrap() else {
        panic!()
    };
    cards
        .into_iter()
        .map(|card| {
            let Passage::Video { source, .. } = card else {
                panic!()
            };
            VideoPrompt {
                source,
                route: VideoRoute {
                    host: "github.com",
                    redirects: &[],
                },
            }
        })
        .collect()
}

fn start(store: &mut MediaStore, epoch: u64, prompt: &VideoPrompt) -> (Job, Charge) {
    let job = store
        .approve_video(epoch, &prompt.source, prompt.clone())
        .pop()
        .unwrap();
    let load = store.take_video(&job.key).unwrap();
    (job, load.charge.unwrap())
}

struct Timed;
impl Clip for Timed {
    fn source_capacity(&self) -> usize {
        video::INPUT_LIMIT
    }
    fn boundaries_ms(&self) -> &[u32] {
        &[0, 100, 200]
    }
    fn open(self: Arc<Self>) -> Box<dyn video::Playback> {
        unreachable!()
    }
}
fn result(charge: Charge) -> Outcome {
    let poster = StoredPoster::new(video::Poster {
        bgra: vec![0; video::FRAME_BYTES].into_boxed_slice(),
        clip: Some(Arc::new(Timed)),
    })
    .unwrap();
    Outcome::Poster(VideoResult { poster, charge })
}

#[test]
fn stale_video_results_keep_their_charge_until_release_across_epochs_and_reviews() {
    let prompts = demands();
    let prompt = &prompts[0];
    let mut store = MediaStore::new(SnapshotId("same".into()), 1, JOB_BYTES * 2);
    let (old, a) = start(&mut store, 1, prompt);
    let old_result = result(a);
    store.clear_description();
    assert!(old.cancel.cancelled());
    let (new, b) = start(&mut store, 2, prompt);
    assert_eq!(store.used(), 2 * JOB_BYTES);
    assert!(store.show(&FileId("a.png".into())).is_empty());
    let jobs = store.finish(1, &old.key, old_result);
    assert_eq!(jobs.len(), 1);
    assert!(store.state(&old.key).is_none());
    assert_eq!(store.state(&new.key), Some(&ImageState::Pending));
    assert_eq!(store.used(), JOB_BYTES);
    let mut replacement = MediaStore::new(SnapshotId("same".into()), 2, JOB_BYTES);
    replacement.video_budget = store.video_budget.clone();
    store.close();
    assert!(new.cancel.cancelled());
    assert!(
        replacement
            .approve_video(3, &prompt.source, prompt.clone())
            .is_empty()
    );
    assert_eq!(replacement.used(), JOB_BYTES);
    replacement.finish(1, &new.key, result(b));
    assert_eq!(replacement.used(), 0);
    assert_eq!(replacement.live(), 0);
}

#[test]
fn video_lru_releases_whole_occurrences_but_counts_retired_textures_and_protected_work() {
    let prompts = demands();
    let keys: Vec<_> = prompts
        .iter()
        .map(|p| ImageKey::Video(1, p.source.offset()))
        .collect();
    let pixels = texture_bytes(CANVAS.width, CANVAS.height);
    let charge = pixels + BOOKKEEPING + video::INPUT_LIMIT as u64 + 12;
    let mut store = MediaStore::new(SnapshotId("s".into()), 1, JOB_BYTES + charge + pixels);
    for p in &prompts[..2] {
        let (job, c) = start(&mut store, 1, p);
        store.finish(1, &job.key, result(c));
    }
    assert_eq!(store.used(), charge * 2);
    store.visible_videos(vec![keys[0].clone(), keys[2].clone()]);
    let (job, c) = start(&mut store, 1, &prompts[2]);
    assert_eq!(store.used(), store.limit);
    assert!(matches!(store.poster(1, &prompts[1]), PosterMat::Load(_)));
    let retired = store.take_retired();
    assert_eq!(retired.len(), 1);
    assert_eq!(store.used(), store.limit);
    drop(retired);
    assert_eq!(store.used(), store.limit - pixels);
    store.finish(1, &job.key, result(c));
    assert_eq!(store.live(), 2);
    assert!(store.reserve_playback(JOB_BYTES));
    assert_eq!(store.live(), 1);
    let derived = store.reserve(1 << 20).unwrap();
    assert!(
        store
            .approve_video(1, &prompts[3].source, prompts[3].clone())
            .is_empty()
    );
    assert_eq!(store.playback_reserved(), JOB_BYTES);
    assert!(store.used() <= store.limit);
    store.retire_derived(derived, None);
    assert!(store.reserve_playback(0));
    drop(store.take_retired());
    store.visible_videos(vec![keys[1].clone()]);
    store.request(keys[1].clone());
    assert!(store.show_description(vec![]).is_empty());
    assert!(matches!(store.poster(1, &prompts[1]), PosterMat::Load(_)));
}

#[test]
fn pressure_on_a_file_round_trip_retries_only_stills_and_keeps_all_charges() {
    use super::super::tests::picture;
    let prompts = demands();
    let pixels = texture_bytes(640, 360);
    let mut store = MediaStore::new(SnapshotId("s".into()), 1, 2 * JOB_BYTES);
    let (job, c) = start(&mut store, 1, &prompts[0]);
    store.finish(1, &job.key, result(c));
    let (other, busy) = start(&mut store, 1, &prompts[1]);
    store.visible_videos(vec![job.key.clone()]);
    assert!(!other.cancel.cancelled());
    other.cancel.cancel();
    // Fill the remaining space without reclaiming the visible video.
    let derived = store.reserve(store.spare() - pixels).unwrap();
    assert!(store.reserve_playback(pixels));
    assert_eq!(store.used(), store.limit);
    assert_eq!(store.spare(), 0);
    assert!(!store.reserve_playback(JOB_BYTES));
    let file = FileId("a.png".into());
    let pair = store.show(&file);
    assert_eq!(pair.len(), 1);
    let next = store.finish(1, &pair[0].key, picture(640, 360));
    assert_eq!(next.len(), 1);
    store.finish(1, &next[0].key, picture(640, 360));
    assert!(matches!(store.poster(1, &prompts[0]), PosterMat::Load(_)));
    assert!(!store.can_retry(&job.key));
    let retired = store.take_retired();
    assert_eq!(retired.len(), 1);
    assert_eq!(store.used(), JOB_BYTES + derived.0 + 4 * pixels);
    // A visible picture is one byte short, even after the cancelled job
    // left the viewport. Its charge and the retired texture are still live.
    let fill = store.reserve(store.spare() - pixels + 1).unwrap();
    let mat = store.show_description(vec![0]).pop().unwrap();
    store.finish(1, &mat.key, picture(640, 360));
    assert!(!store.can_retry(&mat.key));
    assert!(store.show(&file).is_empty());
    store.select(&FileId("text".into()));
    let retry = store.show_description(vec![0]);
    assert_eq!(retry.len(), 1);
    assert_eq!(retry[0].key, mat.key);
    store.finish(1, &mat.key, picture(640, 360));
    assert!(store.ready(&mat.key).is_some());
    store.retire_derived(fill, None);
    store.retire_derived(derived, None);
    assert!(store.reserve_playback(0));
    drop(retired);
    store.finish(1, &other.key, result(busy));
    store.visible_videos(vec![job.key, other.key]);
    assert!(store.show_description(vec![0]).is_empty());
    assert!(matches!(store.poster(1, &prompts[0]), PosterMat::Load(_)));
    assert_eq!(store.in_flight(), 0);
    assert_eq!(store.used(), 2 * pixels);
}

#[test]
fn poster_reclaims_only_the_cold_still_and_waits_for_its_last_reference() {
    use super::super::tests::picture;
    let p = &demands()[0];
    let pixels = texture_bytes(32, 16);
    let mut store = MediaStore::new(SnapshotId("s".into()), 1, JOB_BYTES + 5 * pixels);
    let file = FileId("sky.png".into());
    for job in store.show(&file) {
        store.finish(1, &job.key, picture(32, 16));
    }
    let blend = store.reserve(pixels).unwrap();
    for i in 0..3 {
        let job = store.show_description(vec![i]).pop().unwrap();
        store.finish(1, &job.key, picture(32, 16));
    }
    store.pin(Some(0));
    let cold = ImageKey::Description(1);
    let image = store.ready(&cold).unwrap().image.clone();
    assert!(store.approve_video(1, &p.source, p.clone()).is_empty());
    assert!(matches!(store.poster(1, p), PosterMat::Pending));
    assert!(store.state(&cold).is_none());
    assert_eq!(store.live(), 4);
    assert_eq!(store.take_retired(), std::slice::from_ref(&image));
    assert!(store.show(&file).is_empty());
    assert_eq!(store.in_flight(), 0);
    let key = store.video_check().unwrap();
    assert!(store.resume_video(&key).is_empty());
    assert_eq!(store.video_check(), Some(key.clone()));
    drop(image);
    let jobs = store.resume_video(&key);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].key, key);
    assert_eq!(store.used(), store.limit);
    assert!(store.resume_video(&key).is_empty());
    let load = store.take_video(&key).unwrap();
    store.finish(1, &key, result(load.charge.unwrap()));
    assert_eq!(store.live(), 5);
    store.retire_derived(blend, None);
}

#[test]
fn a_visible_poster_is_not_collateral_and_refresh_ends_the_retirement_wait() {
    let prompts = demands();
    let mut store = MediaStore::new(SnapshotId("s".into()), 1, JOB_BYTES);
    let (first, charge) = start(&mut store, 1, &prompts[0]);
    store.finish(1, &first.key, result(charge));
    let p = &prompts[1];
    let next = ImageKey::Video(1, p.source.offset());
    store.visible_videos(vec![first.key.clone(), next.clone()]);
    assert!(store.approve_video(1, &p.source, p.clone()).is_empty());
    assert!(matches!(store.poster(1, p), PosterMat::Failed(_)));
    assert!(store.take_retired().is_empty());
    assert!(store.video_check().is_none());
    assert!(!store.can_retry(&next));
    assert!(store.take_video(&next).is_none());
    store.visible_videos(vec![next.clone()]);
    store.reoffer_videos();
    assert!(matches!(store.poster(1, p), PosterMat::Load(_)));
    assert!(store.approve_video(1, &p.source, p.clone()).is_empty());
    let retired = store.take_retired();
    assert_eq!(store.used(), texture_bytes(640, 360));
    assert_eq!(store.video_check(), Some(next.clone()));
    store.clear_description();
    drop(retired);
    assert!(store.resume_video(&next).is_empty());
    assert!(store.take_video(&next).is_none());
    assert_eq!(store.used(), 0);
    assert!(store.waiting.is_empty());
}

#[test]
fn queued_approval_cannot_displace_the_suspended_panel() {
    use super::super::tests::picture;
    for protect_poster in [true, false] {
        let prompts = demands();
        let mut store = MediaStore::new(SnapshotId("review".into()), 1, 2 * JOB_BYTES);
        let (poster, c) = start(&mut store, 1, &prompts[0]);
        store.finish(1, &poster.key, result(c));
        let still = store.show_description(vec![0]).pop().unwrap();
        store.finish(1, &still.key, picture(32, 16));
        let p = &prompts[1];
        let next = ImageKey::Video(1, p.source.offset());
        store.visible_videos(vec![poster.key.clone(), next.clone()]);
        // Even losing just the picture would cover the shortfall. A queued
        // Load must not use either covered entry when a slot comes back.
        store.limit = store.used() + JOB_BYTES
            - if protect_poster {
                texture_bytes(32, 16) + 1
            } else {
                1
            };
        let jobs = store.show(&FileId("pair.png".into()));
        assert_eq!(jobs.len(), 2);
        assert!(store.approve_video(1, &p.source, p.clone()).is_empty());
        store.suspend_panel();
        store.suspend_panel();
        assert!(store.has_suspended_media());
        for job in jobs {
            assert!(store.finish(1, &job.key, Outcome::Missing).is_empty());
        }
        assert!(store.video_check().is_none());
        assert!(store.take_video(&next).is_none());
        assert!(store.take_retired().is_empty());
        assert!(store.ready(&still.key).is_some());
        assert!(matches!(
            store.state(&poster.key),
            Some(ImageState::Poster(_))
        ));
        assert!(matches!(store.poster(1, p), PosterMat::Failed(_)));
        store.visible_videos(vec![next.clone()]);
        assert!(!store.has_suspended_media());
        assert!(store.show_description(vec![]).is_empty());
        store.reoffer_videos();
        assert!(matches!(store.poster(1, p), PosterMat::Load(_)));
        assert_eq!(store.in_flight(), 0);
        let mut jobs = store.approve_video(1, &p.source, p.clone());
        if jobs.is_empty() {
            assert_eq!(store.video_check(), Some(next.clone()));
            drop(store.take_retired());
            jobs = store.resume_video(&next);
        }
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].key, next);
        let charge = store.take_video(&next).unwrap().charge.unwrap();
        store.finish(1, &next, result(charge));
        store.suspend_panel();
        assert!(store.has_suspended_media());
        store.clear_description();
        assert!(!store.has_suspended_media());
        store.visible_videos(vec![ImageKey::Video(2, 0)]);
        store.suspend_panel();
        store.close();
        assert!(!store.has_suspended_media());
    }
}

#[test]
fn a_suspended_pin_is_not_space_for_another_load_or_still_retry() {
    let prompts = demands();
    let mut store = MediaStore::new(SnapshotId("review".into()), 1, 2 * JOB_BYTES);
    let (pin, c) = start(&mut store, 1, &prompts[0]);
    store.finish(1, &pin.key, result(c));
    let (cold, c) = start(&mut store, 1, &prompts[1]);
    store.finish(1, &cold.key, result(c));
    store.pin_video(Some(pin.key.clone()));
    store.suspend_panel();
    let free = store.spare();
    store.limit -= free - JOB_BYTES + 1;
    assert_eq!(store.spare(), JOB_BYTES - 1);
    // The poster transfer can wait for the cold texture too. Even then,
    // one byte is missing unless it wrongly counts the viewer pin.
    let pixels = texture_bytes(640, 360);
    store.limit -= pixels;
    assert!(
        store
            .approve_video(1, &prompts[2].source, prompts[2].clone())
            .is_empty()
    );
    assert_eq!(store.live(), 2);
    assert!(store.video_check().is_none());
    store.limit += pixels + 1;
    let (next, c) = start(&mut store, 1, &prompts[3]);
    assert_eq!(store.used(), store.limit);
    assert!(matches!(store.state(&pin.key), Some(ImageState::Poster(_))));
    assert!(store.state(&cold.key).is_none());
    store.finish(1, &next.key, result(c));
    store.request(cold.key);
    assert!(store.show_description(vec![]).is_empty());
    assert!(matches!(store.poster(1, &prompts[1]), PosterMat::Load(_)));
}

#[test]
fn player_pin_and_lease_survive_pressure_cancellation_and_review_replacement() {
    let prompts = demands();
    let mut store = MediaStore::new(SnapshotId("review".into()), 1, JOB_BYTES);
    let (job, c) = start(&mut store, 1, &prompts[0]);
    store.finish(1, &job.key, result(c));
    let retained = store.used();
    store.pin_video(Some(job.key.clone()));
    store.suspend_panel();
    store.limit = retained + PLAYER_BYTES - 1;
    assert_eq!(store.spare(), PLAYER_BYTES - 1);
    assert_eq!(store.available(), PLAYER_BYTES - 1);
    assert!(store.reserve_player().is_none());
    assert!(!store.reserve_playback(PLAYER_BYTES));
    assert!(store.reserve(PLAYER_BYTES).is_none());
    store.limit = retained + PLAYER_BYTES;
    let lease = store.reserve_player().unwrap();
    assert_eq!(store.used(), store.limit);
    assert!(
        store
            .approve_video(1, &prompts[1].source, prompts[1].clone())
            .is_empty()
    );
    let worker = lease.worker.clone();
    let Some(ImageState::Poster(p)) = store.state(&job.key) else {
        panic!()
    };
    let clip = p.clip.clone();
    let raw = vec![0; video::FRAME_BYTES];
    let old = lease.texture(&raw).unwrap();
    let replacement = lease.texture(&raw).unwrap();
    assert!(lease.texture(&raw).is_none());
    drop(lease);
    let retired = store.close();
    let mut next = MediaStore::new(SnapshotId("next".into()), 2, store.limit);
    next.video_budget = store.video_budget.clone();
    assert_eq!(next.used(), store.limit);
    drop(retired);
    assert_eq!(next.used(), store.limit - texture_bytes(640, 360));
    drop(clip);
    assert_eq!(next.used(), PLAYER_BYTES);
    drop(worker);
    drop(old);
    assert_eq!(next.used(), PLAYER_BYTES);
    drop(replacement);
    assert_eq!(next.used(), 0);
}

#[test]
fn a_pass_counts_outgoing_stills_and_a_transfer_counts_the_pass_through_reap() {
    use super::super::tests::picture;
    let prompts = demands();
    let mut store = MediaStore::new(SnapshotId("review".into()), 1, 2 * JOB_BYTES);
    let (pin, c) = start(&mut store, 1, &prompts[0]);
    store.finish(1, &pin.key, result(c));
    let still = store.show_description(vec![0]).pop().unwrap();
    store.finish(1, &still.key, picture(32, 16));
    store.pin_video(Some(pin.key.clone()));
    store.suspend_panel();
    store.retire(&still.key);
    store.limit = store.used() + PLAYER_BYTES;
    assert!(store.reserve_player().is_none());
    drop(store.take_retired());
    let lease = store.reserve_player().unwrap();
    let worker = lease.worker.clone();
    drop(lease);
    store.limit += JOB_BYTES - 1;
    let other = &prompts[1];
    let key = ImageKey::Video(1, other.source.offset());
    store.visible_videos(vec![key.clone()]);
    assert!(
        store
            .approve_video(1, &other.source, other.clone())
            .is_empty()
    );
    assert!(matches!(store.poster(1, other), PosterMat::Failed(_)));
    assert!(store.video_check().is_none());
    assert!(store.take_retired().is_empty());
    store.reoffer_videos();
    assert!(matches!(store.poster(1, other), PosterMat::Failed(_)));
    drop(worker);
    store.reoffer_videos();
    assert!(matches!(store.poster(1, other), PosterMat::Load(_)));
    assert!(store.show_description(vec![]).is_empty());
    let (next, charge) = start(&mut store, 1, other);
    assert_eq!(next.key, key);
    store.finish(1, &key, result(charge));
    assert!(matches!(store.state(&pin.key), Some(ImageState::Poster(_))));
}

#[test]
fn a_retired_clip_blocks_a_replacement_read_until_its_final_owner_returns() {
    let prompts = demands();
    let mut store = MediaStore::new(SnapshotId("same".into()), 1, JOB_BYTES);
    let (job, c) = start(&mut store, 1, &prompts[0]);
    store.finish(1, &job.key, result(c));
    let Some(ImageState::Poster(p)) = store.state(&job.key) else {
        panic!()
    };
    let source = p.clip.clone();
    store.clear_description();
    drop(store.take_retired());
    let p = &prompts[0];
    assert!(store.approve_video(2, &p.source, p.clone()).is_empty());
    let key = store.video_check().unwrap();
    assert!(store.resume_video(&key).is_empty());
    assert_eq!(store.in_flight(), 0);
    assert_eq!(store.video_check(), Some(key.clone()));
    drop(source);
    let jobs = store.resume_video(&key);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].key, key);
    assert_eq!(store.used(), JOB_BYTES);
}

#[test]
fn bgra_poster_keeps_its_channels_and_replicates_each_edge() {
    let mut raw = vec![0; video::FRAME_BYTES];
    raw[..4].copy_from_slice(&[1, 2, 3, 255]);
    raw[video::FRAME_BYTES - 4..].copy_from_slice(&[10, 20, 30, 255]);
    let image = crate::design::video_texture(&raw).unwrap();
    let bytes = image.as_bytes(0).unwrap();
    assert_eq!(bytes.len(), 929616);
    for offset in [0, 4, 642 * 4, 643 * 4] {
        assert_eq!(&bytes[offset..offset + 4], &raw[..4]);
        let end = bytes.len() - offset;
        assert_eq!(&bytes[end - 4..end], &raw[video::FRAME_BYTES - 4..]);
    }
    assert!(crate::design::video_texture(&raw[1..]).is_none());
}
