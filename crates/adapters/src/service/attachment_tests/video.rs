use super::*;
use crate::github::attachments::video_prompt;
use diffz_core::review_details::description::{Passage, VideoPrompt, VideoRoute, VideoSource};

const ASSET: &str = "https://github.com/user-attachments/assets/demo.mp4";
const DIRECT: &str = "https://user-images.githubusercontent.com/7/demo.MP4";
const PRIVATE: &str = "https://private-user-images.githubusercontent.com/3/demo.mp4";

fn cards(s: &Arc<Snapshot>) -> Vec<VideoSource> {
    description::blocks(s)
        .into_iter()
        .flat_map(|block| match block {
            Block::WithVideos(parts) => parts,
            _ => vec![],
        })
        .filter_map(|part| match part {
            Passage::Video { offset, source, .. } => {
                assert_eq!(source.offset(), offset);
                Some(source)
            }
            _ => None,
        })
        .collect()
}

fn fetch(
    f: &Fixture,
    s: &Arc<Snapshot>,
    source: &VideoSource,
    prompt: VideoPrompt,
) -> std::result::Result<Vec<u8>, Failure> {
    f.services
        .attachments
        .fetch_video(s, source, prompt, &Cancellation::default())
}

#[test]
fn only_a_disclosed_literal_occurrence_in_this_github_pr_can_start_dns() {
    let f = Fixture::new();
    let s=f.open(&format!("{ASSET}\n\n{ASSET}\n\n{DIRECT}\n\n{PRIVATE}\n\n{ENTRY}\n\n![demo.mp4]({ASSET})\n\nSee {ASSET}\n\n`{ASSET}`\n\n{ASSET}?jwt=DEMO_SECRET\n\n{ASSET}.mov\n\n{ASSET}.webm\n\n{ASSET}é.mp4"));
    assert!(
        !s.overview
            .description
            .as_ref()
            .unwrap()
            .contains("DEMO_SECRET")
    );
    let vids = cards(&s);
    assert_eq!(vids.len(), 7);
    assert!(vids[4..].iter().all(|v| video_prompt(&s, v).is_none()));
    assert_eq!(attachments::access(&s, &sources(&s)[0]), Access::Blocked);
    let prompt = video_prompt(&s, &vids[0]).unwrap();
    assert_eq!(prompt.route.host, "github.com");
    assert_eq!(
        prompt.route.redirects,
        [
            "private-user-images.githubusercontent.com",
            "user-images.githubusercontent.com"
        ]
    );
    assert_eq!(vids[1].number(), 2);
    assert_eq!(vids[1].address(&s), Some(ASSET));
    assert_eq!(
        fetch(&f, &s, &vids[1], prompt.clone()),
        Err(Failure::ConsentRequired)
    );
    for wrong in [
        VideoRoute {
            host: "elsewhere.org",
            ..prompt.route
        },
        VideoRoute {
            redirects: &[],
            ..prompt.route
        },
    ] {
        assert_eq!(
            fetch(
                &f,
                &s,
                &vids[0],
                VideoPrompt {
                    route: wrong,
                    ..prompt.clone()
                }
            ),
            Err(Failure::ConsentRequired)
        );
    }
    let resumed = Arc::new(
        f.services
            .open(OpenRequest::Resume(s.id.clone()), Cancellation::default())
            .unwrap()
            .snapshot,
    );
    for replacement in [Arc::new((*s).clone()), resumed] {
        assert!(vids[0].address(&replacement).is_none());
        assert_eq!(
            fetch(&f, &replacement, &vids[0], prompt.clone()),
            Err(Failure::Blocked)
        );
        assert_eq!(
            fetch(&f, &replacement, &cards(&replacement)[0], prompt.clone()),
            Err(Failure::ConsentRequired)
        );
    }
    for case in 0..5 {
        let mut other = (*s).clone();
        let target = other.remote.as_mut().unwrap();
        match case {
            0 => target.provider = ProviderId::GITLAB,
            1 => target.repository.host = "github.example.org".into(),
            2 => target.pr = 0,
            3 => {
                target.compare = Some(CompareRefs {
                    base: "a".into(),
                    head: "b".into(),
                    direct: false,
                })
            }
            _ => target.provider = ProviderId::ENTIRE,
        }
        let other = Arc::new(other);
        assert!(video_prompt(&other, &cards(&other)[0]).is_none());
    }
    assert!(f.calls().is_empty());
}

#[test]
fn direct_hosts_never_redirect_and_asset_redirects_are_pinned_and_limited() {
    for (initial, hops, outcome) in [
        (DIRECT, vec![FIRST], Err(Failure::Redirect)),
        (PRIVATE, vec![SECOND], Err(Failure::Redirect)),
        (
            ASSET,
            vec!["https://objects.githubusercontent.com/demo.mp4"],
            Err(Failure::Redirect),
        ),
        (ASSET, vec![FIRST, SECOND, FIRST], Err(Failure::Redirect)),
        (
            ASSET,
            vec![FIRST, SECOND, PRIVATE, DIRECT],
            Err(Failure::Redirect),
        ),
        (ASSET, vec![FIRST, SECOND, DIRECT], Ok(b"demo".to_vec())),
        (PRIVATE, vec![], Ok(b"demo".to_vec())),
    ] {
        let f = Fixture::new();
        let s = f.open(initial);
        let source = cards(&s).remove(0);
        let prompt = video_prompt(&s, &source).unwrap();
        assert_eq!(prompt.route.redirects.is_empty(), initial != ASSET);
        let count = hops.len() + usize::from(outcome.is_ok());
        f.expect(
            &std::iter::once(initial)
                .chain(hops.iter().copied())
                .map(|url| (url, 16))
                .collect::<Vec<_>>(),
        );
        for (i, url) in hops.iter().enumerate() {
            f.redirect(i + 1, url);
        }
        f.reply(
            hops.len() + 1,
            "200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 4",
            b"demo",
        );
        assert_eq!(fetch(&f, &s, &source, prompt), outcome);
        assert_eq!(f.calls(), "dns\ncurl\n".repeat(count));
    }
}

#[test]
fn video_type_framing_aggregate_caps_and_public_answers_are_mandatory() {
    let f = Fixture::new();
    let s = f.open(ASSET);
    let source = cards(&s).remove(0);
    let read = || fetch(&f, &s, &source, video_prompt(&s, &source).unwrap());
    let valid = "200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 4";
    let mut expects = vec![(ASSET, 16); 5];
    expects.extend([
        (ASSET, 16),
        (FIRST, 16),
        (ASSET, 16),
        (FIRST, 7),
        (ASSET, 16),
    ]);
    f.expect(&expects);
    for (i, header) in [
        valid.replace("video/mp4", "image/png"),
        valid.replace("video/mp4", "video/webm"),
        format!("{valid}\r\nContent-Range: bytes 0-3/4"),
        format!("{valid}\r\nTrailer: X"),
        format!("{valid}\r\nTransfer-Encoding: chunked"),
    ]
    .iter()
    .enumerate()
    {
        f.reply(i + 1, header, b"demo");
        assert_eq!(read(), Err(Failure::Invalid));
    }
    let header = "x".repeat(17 << 10);
    for i in [6, 7] {
        f.reply(
            i,
            &format!("302 Found\r\nLocation: {FIRST}\r\nX: {header}"),
            b"",
        );
    }
    assert_eq!(read(), Err(Failure::Unavailable));
    for i in [8, 9] {
        f.reply(
            i,
            &format!("302 Found\r\nLocation: {FIRST}"),
            &vec![1; 9 << 20],
        );
    }
    assert_eq!(read(), Err(Failure::Unavailable));
    f.write("answers", "93.184.216.34 127.0.0.1");
    assert_eq!(read(), Err(Failure::Blocked));
    assert_eq!(f.calls(), "dns\ncurl\n".repeat(9) + "dns\n");
}

#[test]
fn cancellation_during_partial_video_discards_the_response() {
    let f = Fixture::new();
    let s = f.open(ASSET);
    let source = cards(&s).remove(0);
    f.expect(&[(ASSET, 16)]);
    f.write("stall", "");
    let cancel = Cancellation::default();
    let start = Instant::now();
    std::thread::scope(|scope| {
        let job = scope.spawn(|| {
            f.services.attachments.fetch_video(
                &s,
                &source,
                video_prompt(&s, &source).unwrap(),
                &cancel,
            )
        });
        while !f.dir.path().join("partial").exists() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        cancel.cancel();
        assert_eq!(job.join().unwrap(), Err(Failure::Cancelled));
    });
    assert_eq!(f.calls(), "dns\ncurl\n");
}
