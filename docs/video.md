# Silent video decoder

On Linux, `diffz --doctor` shows which `ffmpeg` and H.264 decoder diffz
would use, for example `ffmpeg (optional): /usr/bin/ffmpeg (libopenh264)`.
If the probe fails or neither decoder appears, the report shows the path
followed by `(decoder not available)`. A missing tool and other platforms
report `unavailable`.
The report escapes control and non-ASCII bytes and shortens the escaped
path after 512 characters. Review cards still open the pull request. They do
not fetch video or call the decoder.

Use a trusted `PATH`. `--doctor` runs `ffmpeg -hide_banner -decoders` explicitly.
Desktop startup does not look for `ffmpeg` or schedule a probe. Only the first
regular `ffmpeg` the current user can execute in an absolute `PATH` directory
qualifies. The probe gets no media or standard input. It allows
one second, 128 KiB of standard output, no diagnostic output and only a
successful exit. It looks for video decoder names, preferring `h264` over
`libopenh264`. The process remembers the result, including failure. Restart
diffz to check again after changing the installation.

A listing does not test the decoder, runtime libraries or required command
options. A decode can still fail. Neither a failed probe nor a failed decode
tries another executable, decoder or set of options.

## Input and timing

Call `WorkbenchServices::discover_video_decoder` on a worker only after a
video qualifies for a preview. It can start the probe or wait for another
worker to finish it. For rendering and dispatch, read only the cache with
`WorkbenchServices::video_decoder`. It returns `None` before or during discovery
and after failure. Discovery grants no permission to fetch media. `poster` takes
ownership of one already approved `Vec<u8>` with length and capacity at most
16 MiB. It accepts neither paths nor addresses. No media goes into saved
state or temporary files.

The adapter checks a narrow subset before starting a decode:

- Fast-start MP4 with at most 64 KiB before the media, one self-contained
  `avc1` video track, contiguous chunks and one final `mdat`. No extra tracks,
  cover art, external references, edits, composition offsets or fragments.
- Progressive 8-bit 4:2:0 H.264, square pixels, no rotation. Both the coded
  and displayed dimensions must fit 1280 × 720. One sequence and one picture
  parameter set, at most four references, picture order type 2, one IDR or P
  slice per sample. Sync entries must match the IDRs. No in-band parameter
  changes. The reader checks headers, not the compressed macroblocks.
- At most 300 pictures and 15 seconds. Each sample lasts 20–1000 ms, with
  one exception for posters: exactly 1/60 second. The time-to-sample table
  must cover the sample sizes exactly. Its total must match any known media
  duration exactly. A missing header or a known movie or track duration that
  differs from the total by at least one movie tick rules out even a poster.

A nonzero difference of less than one movie tick permits only a poster, as
does a fractional millisecond sample or a zero or all-ones header duration.
For example, 100 frames at 30 fps span 3333⅓ ticks on a 1000 Hz movie clock.
A muxer can write 3334 ticks in the movie and track headers. The adapter
returns no clip, duration or playback.

At 30 or 60 fps, each picture lasts 33⅓ or 16⅔ ms. Neither gives a playback
timeline, even when the recording lasts exactly one second. The adapter never
rounds frame times. A 25 fps recording (40 ms per picture) or a variable-rate
recording with whole millisecond delays can pass the playback check. A
microphone track, B-frames, an edit list or a 1920 × 1080 picture still rules
out a preview.

`Unsupported` means the decoder cannot use the layout or timing. For example,
320 × 240 samples with 2:1 pixels can have a 640 × 240 display size. The
adapter rejects non-square pixels and track scaling rather than stretching the
picture.
`Limit` marks a bound such as the maximum picture count. `Corrupt` indicates
structural damage, such as a truncated sample or conflicting counts. `Decoder`
can mean that `ffmpeg` lacks a codec. It does not diagnose the recording.

A successful poster has one 640 × 360 opaque BGRA canvas, scaled to fit with
padding. Only a timed poster retains the source in a shared `Clip`.
`boundaries_ms` gives container starts and the exclusive end, not timestamps
measured from raw pixels. `frame_at` chooses the last start at or before the
requested time and clamps the endpoint to the last picture.

## Process and ownership

Call `poster` and `Playback::run` on a worker. Hold the shared decode slot,
retention reservation and shutdown barrier through return, even on cancellation.
The worker owns the child and reaps it. Never wait for it on the UI thread.

1. Call `Clip::open` once per opening. `prepare(index)` reserves a pass and
   returns a `Frames` reader with credit for its first picture. Each opening
   permits 16 passes, including restarts, seeks and cancelled attempts.
2. Run the owner on a worker. Every pass starts at byte zero, trims by decoded
   frame index and uses passthrough timing, not frame-rate conversion. Reaching
   a later picture costs the prefix decode. There is no range or time seek.
3. `receive` transfers one complete canvas with its pass serial, index, start
   and delay. Release the raw buffer after converting it for display. Call
   `advance` once after presenting it to request the next picture. The worker
   holds at most one raw canvas and stops reading stdout without credit. The
   child can still read ahead within its own limits.
4. Drop the reader to cancel or supersede a pass. Discard stale frames by
   opening and serial. Wait for `run` to return before preparing a replacement.
   Only successful return means a complete pass. The adapter holds the final
   picture until it verifies the exact output count, complete input, clean
   stderr, EOF and successful exit. Only a one-picture poster may close stdin
   early. A later decode error can invalidate a pass after earlier pictures
   have been delivered.

The probe and decoder each run in their own process group with an empty
environment and `/` as the working directory. Both use `execve` directly,
without a shell fallback. Both apply the Linux hard limits below. These
limits are not a sandbox. There is no `ffprobe` or tool download.

For posters and playback both protocol lists permit only `pipe`. The command
forces the MOV demuxer, allows only the selected decoder in `-codec_whitelist`
and names it with `-c:v` before the input. It turns off external references,
maps only video and strips metadata and chapters.

- One stream, 1 MiB probe, one second of media analysis, 1,048,576 pixel
  decoder ceiling, 32 MiB per allocation, one thread per codec and filter,
  four buffered filter frames. FFmpeg also uses internal helper threads.
- Linux hard limits: 768 MiB address space, six CPU seconds, zero regular-file
  and core size. A failed limit or unsupported option fails the decode.
- Wall limits: three seconds for a poster, duration plus three seconds for a
  pass, 2.5 seconds to the first or next picture including withheld credit.
  The clock starts before spawn. A blocked OS spawn or reap cannot itself be
  interrupted by the pipe loop.
- One poster or the remaining pictures of a pass, 921,600 bytes each. Stderr
  is discarded, never interpreted or logged. Any error output prevents success;
  a byte beyond 32 KiB stops the child immediately.

## Offline checks

The ordinary tests use synthetic headers and fake executables. On Linux with
`/proc` and a supported `ffmpeg` on `PATH`, run the opt-in tests separately
from other measurements. To generate samples they need `lavfi` and `libx264`.
If the selected build lacks them, set `DIFFZ_TEST_FFMPEG_GENERATOR` to the
absolute path of a trusted local build that has them. Only the tests use
this setting, and only to generate the input:

```sh
cargo test --locked -p diffz-adapters --lib video::real:: -- --ignored --nocapture --test-threads=1
```

The generator muxes synthetic pictures into anonymous memory. The tests check
30 and 60 fps stills with exact and rounded movie ends, poster identity,
constant and varying timing, suffix hashes after restarts, reader shutdown
and a minute of paced replacements.
RSS samples separate the Rust test process from its child. Live counts cover
consumer-owned raw buffers, not allocator overhead, pipes, textures or a
running desktop viewer.
