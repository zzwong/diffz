# Silent video decoder

`diffz --doctor` reports `ffmpeg (optional): found` on Linux when an absolute
`PATH` directory contains a regular file named `ffmpeg` that the current user
has permission to execute. It skips inaccessible entries. It does not run the
file or check its format, version or codecs. Other platforms report
`unavailable`. Review cards still
open the pull request. They do not fetch video or call the decoder.

## Input and timing

`WorkbenchServices::video_decoder` returns an optional `media::video::Decoder`.
Discovery is not permission to read anything. `poster` takes ownership of one
already approved `Vec<u8>` with length and capacity at most 16 MiB. It accepts
neither paths nor addresses. No media goes into saved state or temporary files.

The adapter checks a narrow subset before starting a child:

- Fast-start MP4 with at most 64 KiB before the media, one self-contained
  `avc1` video track, contiguous chunks and one final `mdat`. No extra tracks,
  cover art, external references, edits, composition offsets or fragments.
- Progressive 8-bit 4:2:0 H.264, square pixels, no rotation. Both the coded
  and displayed dimensions must fit 1280 × 720. One sequence and one picture
  parameter set, at most four references, picture order type 2, one IDR or P
  slice per sample. Sync entries must match the IDRs. No in-band parameter
  changes. The reader checks headers, not the compressed macroblocks.
- At most 300 pictures and 15 seconds. Each sample lasts 20–1000 whole
  milliseconds. The time-to-sample table must cover the sample sizes exactly.
  Its total must agree with each known movie, track and media duration after
  timescale conversion. A zero or all-ones duration permits a poster only;
  a missing header or disagreement fails admission.

This excludes many screen recordings. At a constant 30 fps each picture lasts
33⅓ ms. The decoder returns `Unsupported` before starting `ffmpeg`, even when
the total duration is exactly one second. It never rounds frame times. A
25 fps recording (40 ms per picture) or a variable-rate recording with whole
millisecond delays can pass the timing check. A microphone track, B-frames,
an edit list or a 1920 × 1080 picture still rules out a preview.

`Unsupported` means the decoder cannot use the layout or timing. For example,
320 × 240 samples with 2:1 pixels can have a 640 × 240 display size. The
adapter rejects non-square pixels and track scaling rather than stretching the
picture. It also rejects a movie clock that cannot represent the exact end.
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

The child runs in its own process group with an empty environment and `/` as
its working directory. Both protocol lists permit only `pipe`. The command
forces the MOV demuxer and H.264 decoder, turns off external references, maps
only video and strips metadata and chapters. The worker calls `execve` directly.
An unrecognized executable returns `Unavailable` without a shell fallback.
A missing H.264 decoder fails the decode. There is no `ffprobe`, tool download
or retry with weaker options. The installed executable must be trusted. These
limits are not a sandbox.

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
`/proc` and a local FFmpeg build with `lavfi`, `libx264` and native H.264,
run the opt-in tests separately from other measurements:

```sh
cargo test --locked -p diffz-adapters --lib video::real:: -- --ignored --nocapture --test-threads=1
```

The generator muxes synthetic pictures into anonymous memory. The tests check
poster identity, constant and varying timing, suffix hashes after restarts,
reader shutdown and a minute of paced replacements. RSS samples separate the
Rust test process from its child. Live counts cover consumer-owned raw buffers,
not allocator overhead, pipes, textures or a running desktop viewer.
