# Changelog

This file records every notable change to the project.

Formatting follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Start diffz with `--allow-entire-writes` to approve an Entire Change or
  publish findings after reviewing a preview. The preview explains why each
  draft stays local, even when none can be sent. Diffz checks the review
  diff when Entire returns a null comparison base and distinguishes a moved
  head from other approval conflicts. If a response is lost, **Reconcile**
  checks the author and content on Entire without sending the review again.

- GitHub pull request reviews have an **Artifacts** tab in the overview panel.
  Choose **Show Artifacts** in the command palette to open it directly.
  The tab loads pull request artifacts on demand through GitHub's REST API,
  showing each artifact's type, author, timestamp, and commit match (**Current
  commit**, **Other commit**, or **Unassociated**). Markdown artifacts render
  inline through the guarded prose and attachment image pipeline (including
  `github-production-user-asset-6210df.s3.amazonaws.com` redirects) with
  revision switching keyed by artifact version, paginated history loading, and
  bounded textual comparisons between revisions; interactive `embedded_html`
  artifacts show metadata, optional inert plain-text source, and **Open on
  GitHub** in the system browser.
- Entire reviews list the checkpoints that touched the reviewed commits in the
  Sessions tab, with agent, time, commit, session count, files touched and an
  out-of-diff summary. Selecting a checkpoint narrows the Files tree to its
  files, and touched diff files carry a subtle session badge. Checkpoint
  metadata is read on demand and kept in memory; a permission refusal, missing
  access or failed read says so plainly instead of claiming no agent work, and
  no prompt, summary or transcript is retained or saved.
- Local `--git` reviews list their commits, with an "Entire checkpoint" or
  "Amp thread" chip on commits that carry those trailers. The files panel can
  group files by commit, and "Open this commit" opens one commit on its own.
- Entire reviews have a Sessions tab in the overview. It lists up to ten
  agent sessions linked to the reviewed commits, with agent, model, last
  activity and a copyable ID, and says whether the list is complete. Session
  lines no longer appear in the Checks tab. "Open Change in Entire" opens the
  Change on Entire, where the full session records live.
- Explore changes through eight source-linked review lenses. Open **Show
  Lenses** from the command palette or **Lenses** from the review overview
  menu, and save switches across reviews with **Manage Lenses**. The lenses
  cover **Permissions** (structured `Added`, `Removed` and `Changed` facts for
  `.claude` settings and other agent configuration, with an inline patch
  excerpt around the selected flag), **Dependencies** (`Cargo.lock` map and
  table that follow selection across changed lockfiles, keep failed lockfiles
  visible, and order multi-version crates numerically so `2.0.0` comes before
  `10.0.0`), **Moved code** (with **Jump to Other End** from the lens, Files
  tree, diff gutter, and command palette), **Noise** (folding lockfiles,
  generated files, custom `generated_paths` globs editable in **Manage
  Lenses**, and whitespace-only hunks, with **Show noise** and a trailing Noise
  group in commit-grouped file lists), **Provenance** (commit-by-file matrix
  with pinned commit headings that scrolls with keyboard movement and tracks
  the selected cell, falls back to a list with a caption, is omitted in staged
  and working-tree reviews, and offers an **Agent Commits Only** trailer
  filter), **Public API** (top-level public functions in `lib.rs` and
  `src/**/*.rs`, excluding `src/bin` and `tests.rs`, with impl methods and
  nested `mod` functions outside the view; highlighting changed signature
  tokens inline on one wrapped line and narrowing multiline signature result
  ranges to the changed line so comments stay available), **CI workflows**
  (GitHub Actions job prerequisites, switching between multiple changed
  workflow files, keeping failed workflow files visible, and letting you pick
  each added, removed or unchanged prerequisite link on its exact old or new
  line for Open File and Comment), and **Database schema** (Prisma relations,
  switching between multiple schema files, keeping valid models when another
  model has an unknown type or missing target/key and showing the coverage
  warning beside the valid graph, letting you select each changed field or
  relation on its exact side and line, and falling back to the list in narrow
  windows while keeping field and relation selection). Results link to their
  source in the diff, support **View Patch**, move through results with the
  arrow keys, Page Up/Down, Home and End, and restore scroll position and focus
  when you return from the diff.

### Changed

- Files, Lenses, and Sessions leave space between the current row and the
  one under the pointer. Checkpoints group their files under the agent.
  Following a lens or draft highlights whole lines so word changes stay
  visible.
- On wide windows, review drafts beside the diff. Select a draft to see its
  lines before continuing to the separate confirmation step. Lenses share
  the inspector, with a link back to the other end of a code move. Local
  reviews offer **Done** and keep the summary on this device.
- Home shows a preview when resuming the open review. **Open** groups local
  sources below the address field. In Entire reviews, **Sessions** groups
  checkpoints by commit and lists recorded sessions separately.
- The Files sidebar groups the review title, scope, and progress. Select the
  title to read the full description or Trail intent. **Mark Reviewed** and
  **Review** stay in the toolbar when the sidebar is hidden. Use **Files**
  below the diff to pick another file, or the arrows to step through the
  filtered list. The toolbar’s **…** opens the command palette, including
  text size controls.
- Expand a line thread or an Entire finding below its source line. Threads
  show who started the discussion and who replied last. Choose **Open**
  for the full review controls. Narrow readers keep the
  gutter controls. In **Comments**, choose **All** and expand **Stale
  findings** to see earlier feedback grouped by code version.

- Upgrade to GPUI Kit 1.0.0 with standalone GPUI 0.3.0, fixing glyph and
  atlas cache leaks, recovering from GPU out-of-memory errors, and moving
  macOS to the stock backend without the custom fork. X11 key repeat now
  reports held keys correctly, and visual magnification, activation handoff,
  and the Vulkan-first variable-weight renderer patches continue to work.
- Update Wasmtime 48.0.x and 51.0.x to 48.0.12 and 51.0.2 (Cranelift 0.135.12
  and 0.138.2) for security fixes covering RUSTSEC-2026-0691 through
  RUSTSEC-2026-0693.
- Large, regular hunks reconstruct source rows on demand. Saved patches
  keep their format. In `diffz-core`, `Hunk::rows` and `RowBuilder::finish`
  now use `PatchRows`. Use `.into()` on an existing row vector. Access
  borrowed `RowRef` values with `iter()`, `get(i)` or `at(i)`. Use
  `row.into_owned()` to keep one row, `PatchRow::view()` to borrow one,
  and `rows.make_mut()` to expand a hunk for editing.
- Large reviews use less memory by sharing source text and compacting each
  patch row. Existing saves keep the same format and IDs. In `diffz-core`,
  construct rows with `PatchRow::new` and read them with `old_line()`,
  `new_line()` and `text()`. Use the matching setters for edits.
  `shared_text()` and `presentation::Cell::text` use `patch::RowText`,
  which accepts strings via `.into()` and dereferences to `str`.

### Fixed

- **Comments** now shows standalone discussions from the parent Entire Trail
  alongside findings on the selected Change. Open a discussion to read its
  messages.
- **Sessions** now lists indexed Entire checkpoints when the response uses
  `checkpointId` and `agents`. Select a checkpoint to filter **Files**.

- Opening the inspector keeps the diff aligned with the toolbar. The Files
  divider ends at the rounded corner instead of extending below the diff.
- Entire reviews report inaccessible checkpoint storage when the viewer
  lacks access or the app loses access while loading the list.
- The Entire Change picker shows “branch unavailable” for a deleted branch.
  Closed and merged Changes no longer count as drafts when Entire reports
  that they are not ready for review.
- Open Entire Changes now load when Entire omits the base commit or merge
  base. Diffz resolves both against the Change's head and checks them again
  before showing the review.
- `make check` and `make check-native` now honor `KACHE=0` and run with
  plain Cargo without installing or starting Kache.
- The shared-cache benchmark records failed upload cleanup and rejects the
  affected measurement. It still attempts each remaining shutdown and cleanup
  step if an earlier one fails.
- On Linux/glibc, diffz caps the allocator at two malloc arenas at startup
  unless `MALLOC_ARENA_MAX` or `GLIBC_TUNABLES` already configures them,
  reducing retained private memory across reviews.
- X11 windows on scaled displays keep the full 780×520 logical minimum size
  instead of shrinking the minimum to 390×260 at 200% scale.
- On Linux, clicking a review link that no browser or desktop portal handler
  accepted now says so in the status line and copies the link to the clipboard
  so it can be opened manually.
- On Linux, AltGr text now survives Ctrl being held, so German `AltGr+Q`
  (`@`) and `AltGr+E` (`€`) reach the comment editor and search field instead
  of being dropped or triggering shortcuts.

## [0.4.2] - 2026-12-06

### Changed

- Update Wasmtime 48.0.x and 51.0.x to 48.0.11 and 51.0.1 for security
  fixes covering RUSTSEC-2026-0633 through RUSTSEC-2026-0648 (except
  RUSTSEC-2026-0644).

## [0.4.1] - 2026-12-01

### Changed

- Parallelize Home discovery (GitHub, GitLab, tool health, PR briefings, and
  freshness checks) and pipeline GitHub PR capture for faster sync and diff
  opens.
- Upgrade `rusqlite` to 0.43.0 (with `libsqlite3-sys` 0.40.0) and `wasmtime`
  to 51.0.0.
- Upgrade to patched GPUI 0.3.14 and GPUI Kit 0.11.0, preserving magnification,
  idle-frame behavior, and activation handoff, and adding Linux variable font
  weight support.

### Fixed

- Open diffs from Home without waiting for inbox sync, see what’s loading, and
  keep the same request running when you click or press Enter again.

## [0.4.0] - 2026-11-29

### Added

- Add a Git Home workspace for navigating pull requests, merge requests, local
  Git repositories, and recent reviews. Home provides a collapsible rail
  (`Inbox`, `Continue`, `Needs review`, `My PRs`, `Local Git`, `Saved`,
  `Starred`, and tool health), a Smart Omnibox that filters locally or opens
  pasted URLs and paths, read-only `gh`, `glab`, and `git` discovery backed by
  a stale-while-revalidate SQLite cache with upstream freshness checks, a
  toggleable right-hand PR Briefing pane (`I`, overlay on narrow windows), a
  live Customize Home popover (`,`), and `Home` ↔ `Reader` round-trips with
  configurable launch behavior.
- Open Entire Trail Changes from a URL, `--trail`, or the Open panel, using
  an authenticated Entire CLI and `curl`. Entire-hosted repositories, GitHub
  mirrors, and older `entire.io` links are recognized. A project Trail opens
  directly when it has one accessible Change; ambiguous or incomplete results
  ask for a specific Change URL. The saved overview includes gate and CI check
  results, with stale or missing evidence marked unavailable or pending, plus
  bounded session summaries without retaining prompts or fetching transcripts.
  Reviews are read-only, with local drafts and exports. See [Entire setup and
  scope](docs/entire.md).
- Experimental, off by default: with `DIFFZ_PINCH_MAGNIFY=1`, a trackpad pinch
  magnifies the whole window like Safari, up to 5x, around the point under your
  fingers. Layout and the code font size stay as they are and text is redrawn
  sharp at the new size. Scrolling pans the magnified view before it scrolls the
  diff; pinching back out or pressing Escape returns to normal size.
  `DIFFZ_DEBUG_MAGNIFY=2@400,300` opens the window already magnified. This uses
  a patched `gpui-pre`, pinned in `Cargo.toml`.
- `scripts/profile-macos.sh` measures memory and CPU on macOS over a fixed set of
  scenarios, each in a fresh process on a quiet machine, and compares a run
  against an earlier one. `docs/performance.md` describes the method and records
  the baseline. With `DIFFZ_PROFILE_STEPS=N` set, diffz fills its frame buffers
  after the window opens and steps through N files after the source loads, so
  the script needs no keystrokes.
- Renamed and copied files show where they came from. The toolbar folds the shared
  parts of the two paths, as in `crates/ui/src/{panels.rs → panels/mod.rs}`; the
  tree row appends the old file name dimmed when the name changed, and its tooltip
  gives both full paths. The file filter also matches the old path. diffz now reads
  the `similarity index` and `dissimilarity index` headers.
- A file with no lines to show says why instead of leaving the reader blank: a
  pure rename or copy (with its similarity), a mode change, a binary change, or a
  submodule change.

### Changed

- Upgrade the patched GPUI stack to 0.3.9 and GPUI Kit to 0.7.3, preserving
  the existing magnification and idle-frame behavior.
- Upgrade bundled SQLite via rusqlite 0.41.1 (`libsqlite3-sys` 0.39.1) for
  RUSTSEC-2026-0459, refresh `thiserror` to 2.0.21, update Wasmtime to 50.0.3
  and `url` to 2.5.9 for dependency advisories, and pin the build toolchain to
  Rust 1.99.0.
- The file tree folds a folder that holds a single changed file into that file's
  row, showing the folder path dimmed before the file name, so such folders no
  longer take a row of their own.
- Primary buttons in the Open panel, the review preview, export, and the empty
  reader size to their label instead of stretching across the panel.
- The file tree button in the title bar is highlighted like the Wrap and Split
  toggles while the tree is pinned open, and screen readers announce it as a
  toggle with that state.
- The timer that stops a runaway extension annotator ticks only while one is
  running. Before, once any extension had annotated, it woke diffz about 100
  times a second for the rest of the session.
- A text field's cursor stops blinking, and stays visible, after 5 seconds
  without input, and stops while the window is inactive; typing or clicking
  resumes it. Before, a focused field such as the Open panel's woke diffz
  twice a second for as long as it kept focus.
- On macOS, a visible window no longer wakes at the display's refresh rate
  while nothing changes. The display link stops 200 ms after the last redraw
  and restarts when the window needs a frame.

### Fixed

- Forward one-shot Wayland activation tokens across single-instance CLI
  handoffs, and reject unsupported handoff acknowledgement protocol versions.
- Bound inline diff LCS tables on very large lines while preserving prose diff
  fallbacks, and release copied rich text when leaving its source or file.
- Preserve gitlinks when custom submodule diff formats are configured, and
  preserve terminal carriage returns before EOF markers in patch parsing.
- Local Git snapshots preserve blank context lines rather than treating them
  as malformed hunks.
- Linux profiling reads current DRM GPU residency counters.
- Fedora release validation installs the RPM in a clean runtime before
  publication.
- The title-bar pill says "Merged" for a merged pull request or merge request
  instead of "Closed". A review saved before this shows "Closed" until it is
  refreshed.

## [0.3.1] - 2026-09-29

### Fixed

- The Arch Linux package builds again. The v0.3.0 tag pinned a wrong source
  checksum, so v0.3.0 was never published; 0.3.1 ships the same application.

## [0.3.0] - 2026-09-29

### Added

- `diffz URL` and `diffz --compare URL` open a GitHub or GitLab compare of two
  refs, such as two release tags, from its URL. Three-dot and `?from=&to=` forms show what the
  head changed since the merge base; `..` and `straight=true` diff the two
  commits directly (on GitHub only when the base is an ancestor of the head).
  Compares are read-only, and the coverage warning reports GitHub's commit and
  file caps and GitLab's omitted diffs.
- A compare's overview lists the releases in its range: each tag on the
  head's first-parent path, with its date, commits, files, lines changed,
  release notes, and a link. Selecting one narrows the file tree to the files it
  touched, "Open this step" opens it as a compare of its own, and each file in
  the tree names the releases that changed it. The timeline keeps the newest 30
  tags and says so. Releases load after the compare shows; if they cannot be
  read, the compare stays open with a warning.
- In a compare that spans two releases or more, the diff marks each added line
  with the release that introduced it: a band in the gutter in that release's
  color, and the tag and commit on hover and in the line panel. Removed lines
  say "removed in this range", or name the releases that touched the file.
  Narrowing the tree to one release fades the other releases' lines. Blame is
  read through `gh` or `glab` only for the file on screen and the next few, is
  saved with the snapshot for offline resume, and a file whose blame cannot be
  read shows no release, is named in one warning, and is read again next session. The release badges in the
  file tree now follow files renamed inside the range.
- `diffz <target>` detects what it was given: a patch file, a GitHub pull
  request (`owner/repo#123` or a URL), or a GitLab merge request
  (`group/project!123` or a URL). `--pr`, `--mr` and `--patch` still work.
- `--json` prints whether a request was handed off or launched, or why it
  failed, as one JSON line. `--foreground` keeps the window attached to the
  terminal.
- The Open panel recognizes what is typed or pasted into its main field, with
  the same rules as `diffz <target>`: pull request, merge request and compare
  addresses, and existing patch files. It selects the matching tab and names
  what it found, and Enter opens it. The tabs still work for choosing a source
  by hand, and Branches keeps its base and head fields.
- Cmd+V (Ctrl+V elsewhere), outside a text field, opens a pull request, merge
  request, compare address, or patch file path from the clipboard, as a later
  `diffz` invocation would. It is listed in the palette, the menus and the key
  sheet, and says why in the status line when it declines.
- On macOS, `make install-dev` installs `Diffz Dev.app` to `~/Applications` and
  links `~/.local/bin/diffz-dev` to it. The Dev app has its own bundle ID and
  development state directory, so it runs beside the release app without
  sharing its handoff socket or lock. `make uninstall-dev` removes both.

### Changed

- `diffz` with no arguments, and a launch from the Dock or Finder, opens the
  Open panel with recent reviews instead of the sample fixture named F01.
  `--fixture F01` still opens it. `--inspect` now needs a source.
- `diffz` returns right away instead of waiting for the window to close. When
  diffz is already running on the same state directory, the open window
  switches to the new review and comes to the front, instead of the second
  launch failing because the state directory is in use.
  Invocations that start at once share one new window, a comment being
  written is never replaced, and a window started in the background logs its
  errors to `diffz.log` in the state directory.

## [0.2.0] - 2026-09-26

### Added

- Extensions can provide WebAssembly tree-sitter grammars, highlight queries,
  themes, and sandboxed component annotators. `diffz --doctor` checks extension
  manifests and compiles their grammars and components.
- A `theme.toml` can override the app's skin colours and syntax tokens while
  extending an existing palette. Existing `colors.toml` themes still work.
- Built-in checks flag conflict markers and whitespace errors. Annotations
  appear in the gutter, file tree, line panel, and review overview.
- Hovering the file-tree toggle, or resting the pointer against the window's
  left edge, while the file panel is collapsed floats the panel over the diff,
  so a file can be picked without pinning the panel back open. It stays while
  the pointer is on the toggle, the edge, or the panel, and closes shortly
  after the pointer leaves them; clicking the toggle pins it as before.
  The panel fades in as it slides the last few pixels into place and fades back
  out on the way, so catching it again with the pointer holds it where it is.
- A keyboard sheet lists every bound key, grouped by what it does, under `?`
  from the diff or the file tree and under `F1` from anywhere, including while
  a field has the caret. Its rows come from the same table the command palette
  and the menus read, so they cannot drift from the bindings, and clicking a
  row closes the sheet and runs the command. `?`, `F1`, and Esc all close it.

### Changed

- Review providers, languages, themes, and annotators use registries and typed
  contracts. Existing GitHub and GitLab review data and payloads remain
  compatible across builds.
- Stored snapshots are compressed and limited to the 50 most recently used,
  while snapshots needed by pending drafts or outbox entries are retained.
- GitHub pull request parts are fetched concurrently when opening a review.
- The status line keeps its room in the footer. Instead of a fixed strip of up
  to twelve key hints, which clipped mid-word and pushed the status text, the
  outbox, and the theme buttons off screen below about 1150 pixels, the footer
  shows at most three hints chosen for what is in front of you: the focused
  file tree, the find bar, a live selection, or plain reading. A `?` chip for
  the full sheet is always there, and under 600 pixels it is all that is left.
- The patched GPUI renderer allocates its path-rasterization targets on the
  first frame that draws a vector path and then keeps them, rather than
  releasing them after two idle seconds. diffz draws no vector paths, so it
  still allocates none of them and its memory footprint is unchanged.

### Fixed

- A launch that cannot create a native window now exits with a failure status.
- The rich prose view now shows the same scrollbar as the source view: a thumb
  appears along the right edge while scrolling, reports how far through the file
  the reader is, and can be dragged. Markdown files previously scrolled with no
  scrollbar at all.

## [0.1.2] - 2026-09-19

### Changed

- Touchpad scrolling coasts after the finger lifts on Linux, where the
  compositor delivers raw finger deltas and nothing more; a quick flick now
  travels three to five times as far as the finger did, in line with browsers.
  A finger set back on the pad stops the coast.
- Turning to the neighbouring file at a file edge is now a deliberate pull: a
  second gesture in the same direction fills a bar along that edge and the file
  turns once the bar is full. A slow drag that paused at the edge, a resting
  finger's jitter, or a coast can no longer turn the file by accident.
- `DIFFZ_SCROLL_TRACE=1` writes each wheel event and coast start to stderr.
- Linux windows start faster and use much less memory: the renderer no longer
  initialises Mesa's GL stack beside Vulkan, and path-rasterization targets are
  allocated only while vector paths are drawn. Measured on a 2880x1920 display,
  resident memory falls from 209 MB to 74 MB, GPU memory from 246 MB to 136 MB,
  and content appears about 90 ms sooner. Machines without a usable Vulkan
  driver still fall back to GL.

## [0.1.1] - 2026-09-17

### Changed

- `--inspect` prints repository paths as JSON strings. Paths that are not valid UTF-8 stay byte arrays, and saved reviews and snapshot IDs are unchanged.
- Local Arch package builds no longer produce a separate `diffz-debug` package.

### Fixed

- `--inspect`, `--doctor`, `--help`, and `--version` exit cleanly when their output is piped into a command that stops reading, instead of aborting.
- GitHub pull requests and GitLab merge requests open when `gh` or `glab` is a symlinked shim, such as a mise shim on a desktop launcher's `PATH`.
- Errors from `gh` and `glab` include a short, redacted excerpt of the tool's own error output.
- The release `SHA256SUMS` manifest lists Debian package filenames as GitHub publishes them.

## [0.1.0] - 2026-09-14

### Added

- Reads unified patch files
- Compares local Git revisions
- Opens GitHub pull requests through `gh` and GitLab merge requests through `glab`
- Three view modes: split, unified, and wrap
- Rich side-by-side rendering for Markdown and other prose files
- Line and file comments drafted locally, a review preview, and publishing to GitHub or GitLab behind an opt-in flag
- Omarchy themes through `--theme`, with live reload when the theme file changes
- Linux x86_64 RPM and portable archive packages.
- An x86_64 Arch Linux package.
- Distro-specific amd64 DEB packages for Debian 12, Debian 13, Ubuntu 24.04, and Ubuntu 26.04.
- An Apple Silicon macOS DMG release that is ad-hoc signed and not notarized.
- Recognizable file-tree icons across common languages, frameworks, and build and infrastructure formats.

### Changed

- Updated Unicode segmentation to 1.13.3, the CSS grammar to 0.25.0, and SHA-2 to 0.11.0. Snapshot and file hash encoding remains unchanged.
- Improved memory use and rendering performance for large diffs.
- Refreshed macOS fullscreen title-bar spacing and layout.
- Bracket adjacent-file navigation now resets to the first hunk.
- Dragging or flinging the file tree left collapses it and restores its previous width when reopened.

### Fixed

- Theme choices expose accessible names, appearance, and the currently applied theme.
- The keyboard outline for built-in themes matches the choice applied with Enter.
- Comment editors distinguish file comments from line comments in their accessible labels.
- Linux monospace font resolution uses Fontconfig to select a fixed-width system font.
- Corrected TSX highlighting and made syntax colors clearer.
