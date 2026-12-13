# Silent video decoder

On Linux, `diffz --doctor` shows which `ffmpeg` and H.264 decoder diffz
would use, for example `ffmpeg (optional): /usr/bin/ffmpeg (libopenh264)`.
If the probe fails or neither decoder appears, the report shows the path
followed by `(decoder not available)`. A missing tool and other platforms
report `unavailable`.
The report escapes control and non-ASCII bytes and shortens the escaped
path after 512 characters. Without a listed decoder, Description keeps the
link card and never fetches video.

Use a trusted `PATH`. `--doctor` runs `ffmpeg -hide_banner -decoders` explicitly.
Desktop startup does not look for `ffmpeg` or schedule a probe. A background
worker runs the same check when it first finds an eligible MP4 address in a
pull request description. The check does not contact the host or load the video.
Only the first regular `ffmpeg` the current user can execute in an absolute
`PATH` directory qualifies. The probe gets no media or standard input. It allows
one second, 128 KiB of standard output, no diagnostic output and only a
successful exit. It looks for video decoder names, preferring `h264` over
`libopenh264`. The process remembers the result, including failure. Restart
diffz to check again after changing the installation.

A listing does not test the decoder, runtime libraries or required command
options. A decode can still fail. Neither a failed probe nor a failed decode
tries another executable, decoder or set of options.

## Load a preview

In a GitHub pull request, choose **Load** on one video in Description.
The card shows the first frame, with the duration only when the timing
checks below pass. **Open in Browser** opens the pull
request, including after a refusal. It never opens the upload address.

Only existing bare, named MP4 cards in a github.com pull request qualify.
The address must use literal ASCII HTTPS and one of these paths:

- `github.com/user-attachments/assets/NAME.mp4` can redirect up to three
  times, only to the two hosts below. The card names both before Load.
- `user-images.githubusercontent.com/ID/NAME.mp4` and
  `private-user-images.githubusercontent.com/ID/NAME.mp4` require a numeric
  ID and cannot redirect.

The extension is case insensitive. No query, fragment, credentials or escapes
are allowed on an initial address. An opaque upload ID, a filename in link
text, MOV and WebM do not grant access. Videos are not Evidence pictures.

Keep the whole card visible while pressing Load. Scrolling, switching
panels or windows, hiding the window or opening a menu or dialog interrupts
an unfinished press. After release, the queued or running request continues
through those changes. Refreshing, replacing or closing the review, or
quitting diffz, cancels it. Even an identical refresh starts over.

Load authorizes one read of one occurrence. Identical addresses have
separate controls. Eviction removes the whole preview and restores Load.
After memory refusals, the panel restores Load in reading order for as
many transfers as fit. Scrolling a card out of view and back also restores
Load. Neither case starts another read. A transport, decode
or display failure keeps its explanation. Neither the bytes, a redirect
destination nor the choice is saved. The original stable address remains
part of the Markdown.

The attachment reader resolves and pins each HTTPS hop only after Load.
Every returned address must be public. It uses isolated resolver and curl
processes without ambient credentials, proxies or automatic redirects.
The entire walk has 20 seconds, 32 KiB of headers and 16 MiB of bodies,
including redirects. A final response must be one HTTP/1.1 200 with
`video/mp4`, the exact Content-Length and no encoding, transfer coding,
trailer, content range or redirect. The decoder checks the bytes separately.
A host that needs authentication or serves a different response cannot
provide a preview here.

## Watch a silent preview

When the card shows a duration, click **Open Video** or focus the poster
and press Enter or Space. After Load, focus moves to **Open in Browser**.
Press Shift-Tab to reach **Open Video**. The viewer starts on the first frame.
Playback uses the bytes already loaded for that card. Opening, replaying,
stepping and seeking never request them again. There is no audio or
automatic loop.

- Press Space with the viewer or timeline focused to play or pause.
  Tab and Shift-Tab move between Close, Play or Pause, Previous Frame,
  Next Frame and the timeline. Enter or Space presses a focused button.
- Comma steps back one frame, stopping at the first. Period steps forward,
  returning to the first frame after the last. Both pause. The counter
  numbers frames from one. Times are in seconds, to the millisecond.
- Press or drag on the timeline. The viewer pauses and shows the requested
  time separately until release. Moving past either end clamps the time
  to the start or end. On the timeline, Left and Down subtract 100 ms,
  Right and Up add 100 ms, and Home and End go to the boundaries. The
  viewer waits for 120 ms of quiet after a keyboard adjustment. Each seek
  shows the frame containing that time, including the last frame at the end.
- Play from the end starts again. Esc returns focus to **Open Video** on
  the same card. Hiding or deactivating the window closes the viewer.
  Refresh discards the preview.

A pass can run slower than the recording. The viewer waits for a successful
paint and the frame delay before it requests another frame. It never skips
pictures to catch up. Play from inside a frame waits only for the rest of
that frame, even in a one-frame clip. Pause keeps the remaining delay.
If the delay has already expired, resuming requests the next frame without
waiting again. Motion settings do not change playback timing.

The first pause on a frame starts a 600 ms timer. Stepping to a frame
counts as a pause. If the frame delay ends before the viewer paints the
picture, that also starts the timer. Play and Pause on the same frame
never restart it. When the timer expires, the viewer releases the idle
decoder but keeps the picture and its remaining delay. The next frame
needs a new pass.

Stepping back, seeking and replaying can also start passes. Returning to
the poster alone needs none.
Each opening allows **16 starts in any one second**, including cancelled
attempts. During a burst the controls stay available and only the latest
target waits for a start. Esc cancels the wait. There is no lifetime count
limit. If decoding fails, the viewer shows the poster and a reason.

## Input and timing

`WorkbenchServices::needs_video_discovery` checks the cache and the literal
address against the current snapshot. On open and refresh, a worker holds
one shared media slot while it starts or waits for discovery. Quitting
cancels the check and waits for the worker to reap the child. Rendering uses
the projected prompts. Dispatch rechecks the prompt and reads only the cache
with `WorkbenchServices::video_decoder`. It returns `None` before or during
discovery and after failure. Discovery grants no permission to fetch media. `poster` takes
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
   returns a `Frames` reader with credit for its first picture. The opening
   tracks the last 16 calls to `run` on a monotonic clock, including passes
   cancelled while waiting for a permit. If all fall within the past second,
   `prepare` returns `Throttled` with the remaining wait instead. It reserves
   no pass or serial. One timer wakes the viewer to prepare the current
   target on the same owner. No decode slot is held for this wait.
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
- A poster gets three seconds. A pass gets the clip duration plus three
  seconds of cumulative work from before spawn through final drain and exit.
  Only time in `poll` without frame credit stops that clock. Waiting for
  decoder output with credit, feeding input and draining pipes count.
  A separate 2.5-second wall limit applies to the first picture, each next
  picture (including time waiting for credit) and final cleanup. The pipe
  loop cannot interrupt a blocked OS spawn or reap.
- One poster or the remaining pictures of a pass, 921,600 bytes each. Stderr
  is discarded, never interpreted or logged. Any error output prevents success;
  a byte beyond 32 KiB stops the child immediately.

## Review budget

The two shared read and decode slots include poster work through child
cleanup. The review’s 192 MiB retention limit includes a 26 MiB reservation
per poster job. The transport grows one body buffer in powers of two up to
the remaining allowance. A moving resize can briefly hold 8 + 16 MiB.
Decoding instead holds one input, 921,600 raw bytes and a 929,616-byte
texture. The renderer copies BGRA directly with a one-texel border.

A timed poster keeps the source allocation at its actual capacity, the
boundary table and the texture. An untimed poster keeps only the texture.
Each adds 4 KiB for bookkeeping. Cancellation does not release a running
worker’s charge.

To reserve space, diffz can evict offscreen stills and posters, least
recently shown first. A poster request cannot reclaim the current file pair,
viewer pins, outstanding reservations or the pictures and posters in the
panel viewport. If the window loses focus or hides, or a menu or dialog
covers the panel, the last viewport stays protected until the panel resumes
or its contents change. That protection does not request pictures.
A new video request counts retired textures until their last reference drops.
If retirement alone could free enough space, diffz checks up to four more
times at 25 ms intervals before refusing the request. Other queued reads
wait behind it. The checks do not start a read or hold a decode slot.

The viewer pins the poster and clip. A playback pass
shares one slot and the playback lock through child cleanup. Before a
pass starts, the store reserves another 3 MiB for one raw frame and two
bordered textures during replacement (2,780,832 bytes in all, plus
bookkeeping). Each replacement removes the previous atlas key. A cancelled
pass keeps its charge through cleanup and the last texture reference.
A retired clip still held by a worker counts until the last owner releases
it. The retention limit does not bound allocator overhead, pipes, child
processes, renderer allocations or GPU memory.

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
constant and varying timing, suffix hashes after restarts, slow steps through
clean EOF, reader shutdown and a minute of paced replacements.
RSS samples separate the Rust test process from its child. Live counts cover
consumer-owned raw buffers, not allocator overhead, pipes, textures or a
running desktop viewer.
