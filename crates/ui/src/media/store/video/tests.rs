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
    assert!(other.cancel.cancelled());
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
