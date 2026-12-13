//! Opt-in only. Use the installed muxer, not the parser tests' box builder.
use super::{Result, tests::find};
use diffz_core::{media::video::*, provider::Cancellation};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    fs::{self, File},
    io::Read,
    os::fd::{AsRawFd, FromRawFd},
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn decoder() -> std::sync::Arc<dyn Decoder> {
    let (path, codec) = super::discover().unwrap();
    eprintln!("decoder {} ({})", path.display(), codec.unwrap());
    super::decoder().unwrap()
}

fn synthetic(profile: &str, varying: bool, fps: u32, frames: u32) -> Vec<u8> {
    // The muxer must seek to relocate moov. An anonymous RAM descriptor lets
    // it do so without creating a media file in the filesystem.
    // SAFETY: the name is NUL-terminated; take ownership only on success.
    let fd = unsafe { libc::memfd_create(c"synthetic".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(fd >= 0);
    // SAFETY: fd is fresh and exclusively owned by this File.
    let file = unsafe { File::from_raw_fd(fd) };
    // A decoder-only installation can consume samples from a separate encoder.
    let generator = std::env::var_os("DIFFZ_TEST_FFMPEG_GENERATOR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| super::ffmpeg_in(&std::env::var_os("PATH").unwrap()).unwrap());
    assert!(generator.is_absolute());
    eprintln!("generator {} at {fps} fps", generator.display());
    let mut command = Command::new(generator);
    command.env_clear().args([
        "-v",
        "error",
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        &format!("testsrc2=size=1280x720:rate={fps}"),
    ]);
    if varying {
        command.args([
            "-vf",
            r"settb=1/1000,setpts=100*N-60*mod(N\,2)",
            "-fps_mode",
            "passthrough",
            "-enc_time_base",
            "1:1000",
        ]);
    }
    let mut generator = command
        .args([
            "-frames:v",
            &frames.to_string(),
            "-c:v",
            "libx264",
            "-profile:v",
            profile,
            "-threads",
            "1",
            "-bf",
            "0",
            "-g",
            "15",
            "-movflags",
            "+faststart",
            "-use_editlist",
            "0",
            "-f",
            "mp4",
            "-y",
        ])
        .arg(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            file.as_raw_fd()
        ))
        .spawn()
        .unwrap();
    eprintln!("generator pid {}", generator.id());
    assert!(generator.wait().unwrap().success());
    let mut bytes = Vec::new();
    file.take((INPUT_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .unwrap();
    eprintln!(
        "{profile} varying={varying} {} bytes {:02x?}",
        bytes.len(),
        Sha256::digest(&bytes)
    );
    bytes
}

fn pass(
    owner: &mut dyn Playback,
    index: usize,
    visit: impl FnOnce(&mut dyn Frames, &str),
) -> Result<()> {
    let mut reader = owner.prepare(index)?;
    thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = scope.spawn(move || {
            tx.send(fs::canonicalize("/proc/thread-self").unwrap())
                .unwrap();
            owner.run()
        });
        let path = rx.recv().unwrap();
        visit(&mut *reader, path.to_str().unwrap());
        drop(reader);
        worker.join().unwrap()
    })
}

fn next(reader: &mut dyn Frames) -> Frame {
    reader.receive(Duration::from_secs(4)).unwrap().unwrap()
}

fn fractional_poster(fps: u32, frames: u32, duration: u32) {
    let bytes = synthetic("baseline", false, fps, frames);
    let field = |tag, offset: usize| {
        let at = find(&bytes, tag) + offset;
        u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
    };
    let count = field(b"stsz", 8);
    assert_eq!(count, frames);
    if frames != fps {
        assert!(!count.is_multiple_of(3));
        assert!((duration - 1) * fps < count * 1000 && count * 1000 < duration * fps);
    }
    assert_eq!(field(b"mdhd", 16) * fps, field(b"mdhd", 12) * frames);
    assert_eq!(field(b"mvhd", 12), 1000);
    assert_eq!(field(b"mvhd", 16), duration);
    assert_eq!(field(b"tkhd", 20), duration);
    eprintln!("{frames} frames at {fps} fps, movie and track {duration}/1000 s");
    let poster = decoder().poster(bytes, &Cancellation::default()).unwrap();
    assert!(poster.clip.is_none());
    assert_eq!(poster.bgra.len(), FRAME_BYTES);
    let pixels = poster.bgra.as_chunks::<4>().0;
    assert!(pixels.iter().all(|p| p[3] == 255));
    // testsrc2's first and fourth bars are red and blue, respectively.
    let red = pixels[100 * WIDTH + 50];
    let blue = pixels[100 * WIDTH + 370];
    assert!(red[2] > red[0] && blue[0] > blue[2]);
    eprintln!(
        "BGRA {} bytes {:02x?}",
        poster.bgra.len(),
        Sha256::digest(&poster.bgra)
    );
}

#[test]
#[ignore = "needs a local H.264 decoder and a lavfi/libx264 generator"]
fn fractional_rate_posters_have_pixels_but_no_clip() {
    for fps in [30, 60] {
        fractional_poster(fps, fps, 1000);
    }
}

#[test]
#[ignore = "needs a local H.264 decoder and a lavfi/libx264 generator"]
fn rounded_movie_end_at_30_fps_allows_only_a_poster() {
    fractional_poster(30, 100, 3334);
}

#[test]
#[ignore = "needs a local H.264 decoder and a lavfi/libx264 generator"]
fn rounded_movie_end_at_60_fps_allows_only_a_poster() {
    fractional_poster(60, 101, 1684);
}

#[test]
#[ignore = "needs a local H.264 decoder and a lavfi/libx264 generator"]
fn poster_timing_steps_and_restart_hashes() {
    let tool = decoder();
    for (profile, varying) in [("baseline", false), ("main", false), ("high", true)] {
        let mut bytes = synthetic(profile, varying, 10, 40);
        let start = Instant::now();
        let Poster { bgra, clip } = tool
            .poster(bytes.clone(), &Cancellation::default())
            .unwrap();
        let clip = clip.unwrap();
        eprintln!("poster {:?}, {} ms", start.elapsed(), clip.duration_ms());
        assert_eq!(clip.duration_ms(), if varying { 3940 } else { 4000 });
        assert_eq!(clip.frame_at(clip.duration_ms()), 39);
        let at = find(&bytes, b"mdhd") + 16;
        bytes[at..at + 4].fill(0);
        let still = tool.poster(bytes, &Cancellation::default()).unwrap();
        assert!(still.clip.is_none());
        assert!(still.bgra == bgra);
        let mut owner = clip.clone().open();
        let mut hashes = Vec::new();
        for (serial, index) in [0, 1, 19, 39, 19].into_iter().enumerate() {
            pass(&mut *owner, index, |reader, _| {
                for i in index..40 {
                    let frame = next(reader);
                    assert_eq!((frame.index, frame.serial), (i, serial as u64 + 1));
                    let start = i as u32 * 100 - if varying && i % 2 == 1 { 60 } else { 0 };
                    assert_eq!(frame.start_ms, start);
                    assert_eq!(clip.frame_at(start + frame.delay_ms - 1), i);
                    let hash = Sha256::digest(&frame.bgra);
                    if i == 0 {
                        assert!(frame.bgra == bgra);
                    }
                    if index == 0 {
                        hashes.push(hash);
                    } else {
                        assert_eq!(hashes[i], hash);
                    }
                    drop(frame);
                    if i != 39 {
                        reader.advance().unwrap();
                    }
                }
            })
            .unwrap();
            eprintln!(
                "start={index} matched through 39; first hash {:02x?}",
                hashes[index]
            );
        }
        assert_eq!(
            pass(&mut *owner, 2, |reader, _| {
                drop(next(reader));
            }),
            Err(Failure::Cancelled)
        );
    }
}

#[test]
#[ignore = "needs a local H.264 decoder and a lavfi/libx264 generator"]
fn slow_steps_reach_clean_eof_in_one_pass() {
    let poster = decoder()
        .poster(
            synthetic("baseline", false, 10, 10),
            &Cancellation::default(),
        )
        .unwrap();
    let mut owner = poster.clip.unwrap().open();
    // Nine half-second holds exceed the entire four-second decode budget.
    pass(&mut *owner, 0, |reader, _| {
        for index in 0..10 {
            if index != 0 {
                thread::sleep(Duration::from_millis(500));
                reader.advance().unwrap();
            }
            let frame = next(reader);
            assert_eq!((frame.index, frame.serial), (index, 1));
        }
    })
    .unwrap();
}

fn rss(pid: &str) -> Option<u64> {
    let info = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    info.lines()
        .find_map(|s| s.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

// Track ownership across replacement rather than inferring live frames from RSS.
struct Live<'a> {
    _pixels: Box<[u8]>,
    count: &'a Cell<usize>,
}
impl<'a> Live<'a> {
    fn new(pixels: Box<[u8]>, count: &'a Cell<usize>) -> Self {
        assert_eq!(pixels.len(), FRAME_BYTES);
        count.set(count.get() + 1);
        Self {
            _pixels: pixels,
            count,
        }
    }
}
impl Drop for Live<'_> {
    fn drop(&mut self) {
        self.count.set(self.count.get() - 1);
    }
}

#[test]
#[ignore = "one minute of paced synthetic playback with local ffmpeg"]
fn paced_residency() {
    let poster = decoder()
        .poster(synthetic("high", false, 10, 40), &Cancellation::default())
        .unwrap();
    let mut owner = poster.clip.unwrap().open();
    let live = Cell::new(0);
    let poster = Live::new(poster.bgra, &live);
    let start = Instant::now();
    let mut current = None;
    let mut count = 0;
    let mut peak_child = 0;
    let mut peak_buffers = 0;
    let mut peak_tasks = 0;
    while start.elapsed() < Duration::from_secs(60) {
        let mut interrupted = false;
        let result = pass(&mut *owner, 0, |reader, task| {
            for index in 0..40 {
                let frame = next(reader);
                assert_eq!(frame.index, index);
                let incoming = Live::new(frame.bgra, &live);
                peak_buffers = peak_buffers.max(live.get());
                current = Some(incoming);
                count += 1;
                if count % 10 == 1 {
                    let children =
                        fs::read_to_string(format!("{task}/children")).unwrap_or_default();
                    for pid in children.split_whitespace() {
                        peak_child = peak_child.max(rss(pid).unwrap_or_default());
                        if let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) {
                            peak_tasks = peak_tasks.max(tasks.count());
                        }
                    }
                    eprintln!(
                        "ms={} frames={count} rss_kib={} consumer_buffers={}",
                        start.elapsed().as_millis(),
                        rss("self").unwrap(),
                        live.get()
                    );
                }
                thread::sleep(Duration::from_millis(100));
                if index == 39 {
                    break;
                }
                if start.elapsed() >= Duration::from_secs(60) {
                    interrupted = true;
                    break;
                }
                reader.advance().unwrap();
            }
        });
        assert_eq!(
            result,
            if interrupted {
                Err(Failure::Cancelled)
            } else {
                Ok(())
            }
        );
    }
    drop((current, poster, owner));
    eprintln!(
        "ms={} frames={count} final_rss_kib={} sampled_child_peak_kib={peak_child} sampled_tasks={peak_tasks} consumer_peak={peak_buffers} consumer_after_drop={}",
        start.elapsed().as_millis(),
        rss("self").unwrap(),
        live.get()
    );
    assert_eq!(peak_buffers, 3);
    assert_eq!(live.get(), 0);
}
