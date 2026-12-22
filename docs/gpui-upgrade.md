# GPUI upgrade and patch maintenance

Diffz uses GPUI Kit **1.0.0** with standalone GPUI **0.3.0** crates from
Zed revision `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`.
Cargo uses the exact Git revision and vendored sources listed below.

| Source | Version | Patch retained | Exact revision or source |
| --- | --- | --- | --- |
| gpui-kit | 1.0.0 | | Published on crates.io |
| gpui | 0.3.0 | Visual magnification, exact live raster retention, viewport/accessibility and overlay mapping, and activation-context API | Published crate (`92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c`) plus `patches/gpui-0.3.0-activation.patch` and `patches/gpui-0.3.0-magnification.patch` |
| gpui_platform_linux | 0.3.0 | X11 frame-demand scheduling, direct Wayland activation handoff, detectable X11 key repeat, scale-aware X11 minimum window size, `open_url` handler results, and AltGr LevelThree text input | Published crate (`661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51`) plus `patches/gpui_platform_linux-0.3.0-x11-demand.patch`, `patches/gpui_platform_linux-0.3.0-activation.patch`, `patches/gpui_platform_linux-0.3.0-external-activation.patch`, `patches/gpui_platform_linux-0.3.0-x11-repeat.patch`, `patches/gpui_platform_linux-0.3.0-x11-min-size.patch`, `patches/gpui_platform_linux-0.3.0-open-uri-result.patch`, and `patches/gpui_platform_linux-0.3.0-altgr.patch` |
| gpui_renderer_wgpu | 0.3.0 | Vulkan-first initialization, Linux variable font weights, and a 1 MiB initial instance buffer | Published crate (`4e18c61ed6fc8c58788a14d847138a601f80e35298c7a51c03e5063624ab1a60`) plus `patches/gpui_renderer_wgpu-0.3.0-vulkan-first.patch`, `patches/gpui_renderer_wgpu-0.3.0-variable-font-weight.patch`, and `patches/gpui_renderer_wgpu-0.3.0-instance-buffer.patch` |
| gpui-base | 1.0.0 | Caret blink timeout and inactive-window behavior | `745edb5b11f99f3d6cbb22530395a07cdb383c57` |
| gpui_platform | 0.3.0 | | Published on crates.io (transitive selector for the Linux backend) |

Diffz vendors separate per-application patch sets for each published standalone
crate, matching the shared patch set in `zzwong/rex-ox` at `e95211a725834db96ffcd550e734eaf2f14dbb4a`.
The Linux `x11-demand`, `activation`, and `x11-min-size` patches and all three
renderer patches replay without fuzz and match that reference byte for byte.
The detectable X11 repeat and open-uri-result patches carry Diffz's own changes
on the 0.3.0 source. The AltGr patch ports the LevelThree text fix from that
reference without its unrelated `last_key_*` keycode API.
Drop `x11-min-size` once Diffz uses a GPUI release
containing `zed-industries/gpui#302`. The old `gpui-pre-macos` fork is dropped:
the standalone 0.3.0 family and GPUI Kit 1.0.0 no longer require a separate
macOS patch set for demand-driven frames or idle presentation.

GPUI 0.3.0 uses path tiles in place of eager path intermediate textures.
Diffz sets a five-second caret blink idle timeout through Kit's theme, which
propagates the policy to Base and retains it across theme changes.
The pinned `PlatformWindow` trait exposes `supports_activation_token` and
`activate_with_token`; the Wayland backend implements both. Startup tokens
continue to be consumed by the first toplevel window.

Diffz and Rex Ox share the core activation and Linux external-activation
patches. Keep the handoff timeout in Diffz. On a capable window, a supplied
token suppresses later generic activation even if it expires before use or
submission fails. Without a token or protocol support, the window follows
the usual activation path after the save wait. Submission alone cannot tell
the application whether the compositor moved focus.

Magnification is adapted to 0.3.0's per-window glyph cache and atlas-invalidation
rules. Live raster eviction currently tracks glyphs, not SVG tiles, matching the
previous fork. `ShapedGlyphs` keeps native glyph order and positions when bidi
text is split into visual runs.

### Verify vendored sources

From the repository root, check that the published crate archives and the
patches listed in `patches/series` reproduce `vendor/gpui`,
`vendor/gpui_platform_linux`, and `vendor/gpui_renderer_wgpu`:

```sh
scripts/verify-vendor-replay.sh --fetch
```

The verifier checks each archive's pinned SHA-256 and applies the patches
without fuzz. It does not run the vendored crates' tests. Use
`python3 scripts/qualify-gpui-activation.py` for Wayland activation tests.
Running `cargo test --lib --features test-support` in `vendor/gpui` exercises
the magnified raster, accessibility, overlay, activation and bidi regressions;
the SVG tests need upstream font fixtures that the published crate does not
ship. During verification those fixtures were supplied temporarily outside git
(`IBMPlexSans-Regular.ttf` and `Lilex-Regular.ttf` from the matching Zed
revision); they are not vendored.

### Patch inventory

- `gpui-0.3.0-activation.patch`: default-unsupported `PlatformWindow` activation
  context methods, `Window` wrappers, the test-window activation sink, and
  activation-token Debug redaction with tests.
- `gpui-0.3.0-magnification.patch`: `magnification.rs`, scene view transform and
  culling, magnified overlay/native-view/accessibility/IME bounds, input
  translation and scroll panning, and exact live raster cache retention adapted
  to the per-window glyph cache and atlas eviction.
- `gpui_platform_linux-0.3.0-x11-demand.patch`: X11 frame-demand scheduling
  (byte-identical to `rex-ox` `e95211a7`).
- `gpui_platform_linux-0.3.0-activation.patch`: Wayland startup activation
  token lifetime handling and tests (byte-identical to `rex-ox` `e95211a7`).
- `gpui_platform_linux-0.3.0-external-activation.patch`: Wayland
  `supports_activation_token`/`activate_with_token` submission path and tests.
- `gpui_platform_linux-0.3.0-x11-repeat.patch`: XKB detectable auto-repeat,
  `KeymapNotify` held-key tracking, and repeat tests ported to 0.3.0.
- `gpui_platform_linux-0.3.0-x11-min-size.patch`: scale X11 `WM_NORMAL_HINTS`
  minimum size by the display scale factor so the logical minimum stays
  780×520 (byte-identical to `rex-ox` `e95211a7`; drop once Diffz uses a GPUI
  release containing `zed-industries/gpui#302`).
- `gpui_platform_linux-0.3.0-open-uri-result.patch`: reports whether the X11 or
  Wayland `open_url` path accepted a URI (including portal cancellation) and
  exposes `open_url_with_result`, ported from `rex-ox` `e95211a7` with
  `with_launch_result` unit tests. It should be offered upstream to
  `zed-industries/gpui`.
- `gpui_platform_linux-0.3.0-altgr.patch`: preserve LevelThree text under Ctrl
  by using the selected keysym for `key_char` and marking AltGr key-down events
  `prefer_character_input` on X11 and Wayland, with XKB tests ported from
  `rex-ox` `e95211a7`. Offer this behavior upstream to `zed-industries/gpui`.
- `gpui_renderer_wgpu-0.3.0-vulkan-first.patch`,
  `gpui_renderer_wgpu-0.3.0-variable-font-weight.patch`, and
  `gpui_renderer_wgpu-0.3.0-instance-buffer.patch`: byte-identical to `rex-ox`
  `e95211a7`.

### 1.0.0 / 0.3.0 validation

On Linux, formatting, `scripts/check.sh core`, all-feature and strict
all-target Clippy, the UI library suite (`diffz-ui --lib`: 1,054 passed, two
ignored), full `diffz-ui --tests` (1,106 passed, including 52 integration tests
and `design_debt`), `cargo-deny`, the vendored replay and replay-fixture tests,
`bazel-vendor-linux.py --check`, the Cranelift generator verification, and the
activation qualification script passed. The vendored GPUI library tests passed
576 with two ignored when run with `test-support` and temporary upstream font
fixtures, including the magnification, activation, accessibility, overlay and
bidi regressions. The vendored Linux tests passed 75, including the ported
LevelThree AltGr tests. The activation qualification exercised all four Wayland
activation tests and both isolated backend feature configurations.

The full Python fixture suite ran on Fedora 44: the qualification, Bazel
boundary and Linux release-workflow cases all passed; the Debian packaging
and DejaVu test-font cases require `dpkg-architecture` and those fonts, which
are not installed in that environment. The hosted GitHub X11 smoke requires
its Ubuntu 24.04 runner prerequisites. Isolated Xvfb screenshots with
Lavapipe verified crisp text at normal scale and with
`DIFFZ_DEBUG_MAGNIFY=2@100,100`.

On 2026-12-22, the locked desktop build at `63c0b834` resolved a single GPUI
runtime. `gpui-pre-macros` is a procedural macro dependency. Running
`scripts/verify-vendor-replay.sh --fetch` reproduced the core, Linux and WGPU
sources. The native results below identify the builds used for each check.

#### Headless real-GPU Linux session validation (#248)

Checked on a release build of commit `ea0233b1` on `main` on x86_64 Linux
(Fedora 44), Mutter `50.6` / GNOME Shell `50.6`, Mesa `26.2.5`, and an AMD GPU
(`amdgpu`) inside isolated disposable headless compositor sessions
(`1920x1080@60` virtual monitor):

- **X11 (Mutter 50.6 + Xwayland, real `amdgpu`):**
  - Idle `F01` window over 30 s measured `0.0%` CPU, `0.0` voluntary and
    nonvoluntary context switches/s, and `0.0 ms` `drm-engine-gfx` idle delta
    (`2.87 ms` total from initial paint, `66.43 MB` PSS), confirming the X11
    frame-demand patch (#88, where the pre-patch `7e2dc6f` baseline on
    Xwayland / `amdgpu` measured `60.13` voluntary csw/s; a direct `0.4.2`
    `scripts/profile-linux.py` X11 run was not re-run).
  - With Vulkan available, `/proc/<pid>/maps` mapped `libvulkan_radeon.so`
    with zero `libEGL`, `libgallium`, or `libGLX` mappings.
  - With Vulkan ICDs hidden (`VK_DRIVER_FILES=/nonexistent` and
    `VK_ICD_FILENAMES=/nonexistent`), the window still opened and painted `F01`
    via the GL fallback (`libEGL_mesa.so`, `libgallium-26.2.5.so`, `amdgpu`,
    `0.0%` idle CPU, `0.0` csw/s).
- **Wayland (GNOME Shell 50.6 headless, real `amdgpu`):**
  - Startup with a genuine `xdg_activation_v1` token (minted by a Wayland test
    client with a real `wl_keyboard.key` serial and app ID
    `io.github.zzwong.Diffz`) transferred focus from the launcher window to
    Diffz and painted `F01` on `amdgpu`.
  - A second invocation handing off with a fresh genuine token returned
    `handed_off` and immediately transferred focus from the active launcher
    window back to the existing Diffz window.
  - A handoff with a compositor-rejected token returned `handed_off` without
    stealing focus from the active launcher window; a wire check
    (`WAYLAND_DEBUG=1` with synthetic non-genuine tokens only) confirmed one
    `xdg_activation_v1.activate` and zero `get_activation_token` calls for a
    fresh token, zero `activate` and zero `get_activation_token` calls when
    locally expired (`>2.4 s` after `accept`), and one `get_activation_token`
    plus one `activate` call on a tokenless control handoff.
  - With `DIFFZ_DEBUG_MAGNIFY=2@100,100`, magnified drag-selection copied the
    aimed diff line (`line 4`, `LINE_04`), and clicking two horizontal offsets
    inside the floating comment editor placed the caret at the aimed character
    positions (`abcdefg1hijklmnop2qrstuvwxyz`).
- **Known limits and pending items:** X11 checks ran under Xwayland inside
  headless Mutter rather than an Xorg session, no physical display output was
  attached, and the Wayland launcher was a test client rather than GNOME
  Shell's own launcher. Optional #248 items (Wayland touchpad pinch with
  `DIFFZ_PINCH_MAGNIFY=1` and a second Wayland compositor) were not run.

On 2026-12-22, the published v0.4.2 Linux binary and the release build
of 63c0b834 measured 0.00% and 0.033% CPU respectively. Both recorded
zero voluntary and involuntary context switches per second.
The comparison used the F01 scenario from
`scripts/profile-linux.py` under Xwayland 24.1.14 on headless Mutter 50.6
with amdgpu. Each build ran once for 30 seconds after settling. The profiler
flagged background load, so this checks for periodic wakeups only.

#### Reader controls on Linux

On 2026-12-22, the desktop build of `07e59a9a` opened fixture F01 under
Xvfb with Lavapipe at 1160 × 760. Hiding the sidebar with Ctrl+B kept
**Mark Reviewed** and **Review** in place. Clicking **Files** below the
diff opened the picker. Escape closed it, F1 opened the keyboard shortcuts,
and Ctrl+B restored the sidebar after dismissing the shortcuts.

#### Native Apple Silicon macOS validation (#247, #248)

Checked on an Apple Silicon Mac (macOS `26.2`, `1920x1080 @ 60.00 Hz`, display
scale `1`, Low Power Mode `0`, thermal state nominal, unlocked console
session), comparing the official `v0.4.2` release binary
(`diffz-0.4.2-macos-arm64.dmg`) against a release build of `main` (GPUI
`0.3.0`, no `gpui-pre-macos` fork) via
`scripts/profile-macos.sh --scenarios open-panel,f01,handoff-to-f01 --repeat 3`
(30 s settled idle window per run; medians with min–max across 3 runs):

- **`open-panel`:** `v0.4.2` measured `0.00%` CPU (`0.00–0.00`) and `0.9` csw/s
  (`0.8–0.9`), `61.3 MB` `phys_footprint` (`20.1 MB` `IOSurface`, 4 frame
  buffers); GPUI `0.3.0` measured `0.00%` CPU (`0.00–0.00`) and `0.8` csw/s
  (`0.8–0.9`), `55.6 MB` `phys_footprint` (`-5.7 MB`, `-9%`; `15.1 MB`
  `IOSurface`, 3 frame buffers).
- **`f01`:** `v0.4.2` measured `0.00%` CPU (`0.00–0.00`) and `0.9` csw/s
  (`0.9–0.9`), `54.8 MB` `phys_footprint` (`20.1 MB` `IOSurface`, 4 frame
  buffers); GPUI `0.3.0` measured `0.00%` CPU (`0.00–0.00`) and `0.8` csw/s
  (`0.8–0.9`, `-14%`), `56.2 MB` `phys_footprint` (`+1.5 MB`, within `v0.4.2`'s
  `54.5–57.4 MB` spread; `15.1 MB` `IOSurface`, 3 frame buffers).
- **`handoff-to-f01`:** `v0.4.2` measured `0.00%` CPU (`0.00–0.00`), `0.8`
  csw/s (`0.7–0.8`), `88.0 MB` `phys_footprint` (`20.1 MB` `IOSurface`,
  `56.4 MB` `MALLOC dirty`, `20.2 MB` live heap); GPUI `0.3.0` measured `0.00%`
  CPU (`0.00–0.00`), `0.7` csw/s (`0.7–0.8`), `65.1 MB` `phys_footprint`
  (`-22.9 MB`, `-26%`; `15.1 MB` `IOSurface`, `-17.9 MB` non-`IOSurface`,
  `34.1 MB` `MALLOC dirty`, `-40%`; `19.5 MB` live heap).
- **Repeated Cargo `0.80.0...0.81.0` -> `F01` x 4 cycles (GPUI `0.3.0`, #71):**
  settled `F01` live heap stayed flat from cycle 2 (`18.60 -> 19.74 -> 19.72 ->
  19.73 MB`; `41,243 -> 41,051 -> 40,819 -> 40,841` nodes), Cargo live heap
  stayed flat from cycle 2 (`21.06 -> 23.68 -> 23.67 -> 23.68 MB`), `peak`
  stayed flat at `136.20 MB`, and `F01` `phys_footprint` settled at `55.18 MB`
  (`29.88 MB` `MALLOC dirty`) on cycle 4.
- **Known limits and pending manual checks:** `v0.4.2` runs flagged `IOSurface
  size unexpected` because `v0.4.2` held 4 frame buffers (`20.1 MB`) whereas
  current `profile-macos.sh` expects 3 (`15.1 MB`, which GPUI `0.3.0` matched
  with zero flags). The original SSH run could not drive the console with
  AppleScript or capture the screen. Trackpad pinch remains untested.

#### Mac console checks (#247, #248)

On 2026-12-22, an Apple M4 Mac mini running macOS 26.7.5 at 1920 × 1080,
60 Hz ran an instrumented release build of `63c0b834` with fixture F01 and
an isolated state directory. The temporary probe sent AppKit key events
inside Diffz and copied the window's Metal drawable before presentation.

- After Cmd-F and 63 seconds without input, the first captured frame showed
  `x` and two matches. The frame file was written about 20 ms after dispatch.
  This measures app output, not physical keyboard or display latency.
- An opaque window fully covered Diffz for about three seconds. AppKit
  reported the window as occluded. The first frame after uncovering matched
  the pre-cover frame pixel for pixel. Typing `y` updated the search.
- In a second run, macOS logged display off at 03:18:13 and on at 03:18:17
  local time. The last captured frame before sleep and the first after wake
  matched pixel for pixel. The next key changed `xy` to `xyw`.

## Historical 0.3.14 upgrade

The previous upgrade used GPUI Kit 0.11.0 with the 0.3.14 snapshot family.
The historical configuration was:

Diffz uses GPUI Kit **0.11.0** with the **0.3.14** GPUI snapshot family,
from Zed revision `f126950f9d3b62666f97437ae5d4ccac2272c4db`.
Cargo uses the exact Git revisions and vendored sources listed below.

| Source | Version | Patch retained | Exact revision or source |
| --- | --- | --- | --- |
| gpui-kit | 0.11.0 | | Published on crates.io |
| gpui-pre | 0.3.14 | Visual magnification, live raster/cache retention, viewport/accessibility and overlay mapping, and activation handoff | `58a3c27b57410becdd01d8489aa57ea95391770b` |
| gpui-pre-wgpu | 0.3.14 | Vulkan-first initialization, Linux variable font weights, and a 1 MiB initial instance buffer | Published crate plus `patches/gpui-pre-wgpu-0.3.14-vulkan-first.patch`, `patches/gpui-pre-wgpu-0.3.14-variable-font-weight.patch`, and `patches/gpui-pre-wgpu-0.3.14-instance-buffer.patch` |
| gpui-base | 0.11.0 | Stop cursor blinking in inactive windows | `87468a82a8df7794561b8f82e13e8b24c8711bfe` |
| gpui-pre-macos | 0.3.14 | Demand-driven display link and idle timeout | `0231762c142fc0a89c07aed627afb82f1e95d5ef` |
| gpui-pre-linux | 0.3.14 | X11 frame-demand scheduling, direct Wayland activation handoff and detectable X11 key repeat | Published crate plus `patches/gpui-pre-linux-0.3.14-x11-demand.patch`, `patches/gpui-pre-linux-0.3.14-activation.patch` and `patches/gpui-pre-linux-0.3.14-x11-repeat.patch` |

GPUI 0.3.14 uses path tiles in place of eager path intermediate textures.
Diffz sets a five-second caret blink idle timeout through Kit's theme, which
propagates the policy to Base and retains it across theme changes.
The pinned `PlatformWindow` trait exposes `supports_activation_token` and
`activate_with_token`; the Wayland backend implements both. Startup tokens
continue to be consumed by the first toplevel window.

### Verify vendored sources

From the repository root, check that the published crate archives and the
patches listed in `patches/series` reproduce `vendor/gpui-pre-linux` and
`vendor/gpui-pre-wgpu`:

```sh
scripts/verify-vendor-replay.sh --fetch
```

The verifier checks each archive's pinned SHA-256 and applies the patches
without fuzz. It does not run the vendored crates' tests. Use
`python3 scripts/qualify-gpui-activation.py` for Wayland activation tests.
The renderer tests require font fixtures that the published crate does not ship.

### 0.3.14 validation

On Linux, formatting, the locked app build, and strict all-feature,
all-target Clippy passed. The locked all-feature workspace suite passed 690
tests with four ignored. The vendored Wayland activation suite passed all four
tests.

The Python suite passed in Debian with the packaging tools and test fonts
installed (290 passed, one skipped). Running `cargo test --locked -p gpui-pre
--lib` from the workspace passed 493 tests with two ignored, including the
magnification and activation regressions. The tests load
`IBMPlexSans-Regular.ttf` and `Lilex-Regular.ttf` from
`../../../assets/fonts/` relative to GPUI's `src` directory. The verification
supplied those fixtures from the Zed revision above in the local Cargo cache.
The Git sources in the lockfile match the `deny.toml` allowlist. Cargo Deny
was unavailable locally.

## Historical 0.3.9 upgrade

The October upgrade used GPUI Kit **0.7.3** with the **0.3.9** GPUI snapshot family,
from Zed revision `93d745668805029476e6d7fbb19652116fed51de`.
[Kit 0.7.3 release](https://github.com/longbridge/gpui-kit/releases/tag/v0.7.3)
required that snapshot. A version-only bump bypasses patches whose package
versions no longer match, leaving magnification APIs unavailable. The upgrade
combined application PR #102 and Dependabot #107.

GPUI PR #3 integrated the 0.3.9 port on `zzwong/gpui-pre:diffz/main`.
The historical 0.3.9 pins after activation integration were:

| Source | Patch retained | Exact revision |
| --- | --- | --- |
| gpui-pre | Visual magnification, exact live raster/cache retention, viewport/accessibility, overlay mapping and activation-context API | `7f8bb39b9e7febfd21d17075934dc9dc0cf5501f` |
| gpui-pre-wgpu | Vulkan-first initialization and lazy path textures | `389e7f33bed4f6237ccb53f2b4884d996274a453` |
| gpui-base | Caret blink timeout and inactive-window behavior | `6235089ccddd423369749017dabb4f6df8a3c169` |
| gpui-pre-macos | Demand-driven display link and idle timeout | `28057de61df9442cb521497a63193e70dc36019f` |
| gpui-pre-linux | X11 frame-demand scheduling and direct Wayland activation handoff | Published 0.3.9 plus the X11 and activation patches from Diffz revision `21159b965cc2ffec22b82b2626183fc9c1979f38` |

The 0.3.9 port preserves upstream display-change notifications and frame-signal
metadata. Window resize re-clamps magnification and remaps the platform mouse
position. A GPUI regression exercises both resize and scale-factor callbacks.
The application adopts Kit's window initialization helper and heading style API.
Main's Wasmtime 48.0.6 and Rustls 0.23.46 security updates are retained.

During the Bazel pilot, the graph was regenerated for the 0.3.9 snapshot and icon
assets with `python3 scripts/bazel-vendor-linux.py` and
`CARGO_BAZEL_REPIN=1 scripts/bazel-trial.sh fetch //:all_build`. The generated
Linux target excluded inactive optional dependencies, including weak `scap?/x11`
edges that Cargo metadata can retain.

### Activation integration (October 24, 2026)

[GPUI PR #4](https://github.com/zzwong/gpui-pre/pull/4) adds default-unsupported
activation-context APIs and token-safe Debug formatting. The only real override
is Diffz's vendored Wayland `PlatformWindow`; X11/macOS retain the default and
ordinary activation. [Activation handoff](activation-handoff.md) documents the
finite ownership, limits and qualification boundaries.

The activation update changed the GPUI source and its pin. Its dependency
declarations stayed the same. The October 19 results below apply to the earlier
magnification revision. Direct GPUI and vendor tests, isolated backend feature
builds, and native focus tests were tracked separately from workspace CI.

The owner [retired the Bazel pilot](https://github.com/zzwong/diffz/issues/119#issuecomment-6386995653)
and [closed its trial without merge](https://github.com/zzwong/diffz/pull/150#issuecomment-6386995399).
The tracked Bazel graph records the earlier pilot. Cargo and its lockfile were
the validation path for the activation update.

### October 19, 2026 validation

Local Linux checks passed:

- Locked all-feature application build, workspace tests and strict all-target
  Clippy using the `fast-dev` profile; workspace formatting.
- Bazel `//:all_build` with `--config=fast-dev --config=cache-eager`, then
  `//:tests --nocache_test_results`: all 30 targets pass.
- 400 GPUI library tests, including painting/input mapping, exact live raster,
  accessibility/overlay geometry, display tracking and resize/scale callbacks.
  The standalone harness supplies upstream font/dev fixtures omitted from the
  published crate and runs three perf assertions as ordinary tests. One upstream
  property test is excluded because its published macro fails to compile; two
  upstream tests remain ignored. These are test-harness changes, not runtime
  changes to the pinned fork.
- The vendored Linux source exactly matches published 0.3.9 plus the recorded
  X11 patch. Downloaded source archives match the official crates.io index
  SHA-256 checksums.

Rendered checks use a private Xvfb display with Lavapipe, isolated fixture state,
and XTest input. Both main's 0.3.3 build and the 0.3.9 candidate render F01 and
accept comment text. The candidate shows a caret immediately on editor focus,
renders heading previews, repaints after resizing to 900×620, and accepts typing
and toolbar clicks with `DIFFZ_DEBUG_MAGNIFY=2@100,100`. Screenshots were inspected.
This is functional verification with software Vulkan, not a GPU performance
comparison. It does not establish hardware pinch behavior or native Wayland,
macOS or Windows runtime behavior. The new macOS CI job checks all application
targets with all features; it is a compile gate, not a runtime test.

Logs, source checksums, patch deltas, the standalone GPUI harness and screenshots:
`$XDG_STATE_HOME/diffz/evidence/gpui-refresh-2026-10-19/`.

## Future upgrades

Import a complete matching snapshot family, then port the fork changes and the
vendored Linux and renderer patches before changing Kit. Update each vendored
crate's version and published archive SHA-256 in its
`scripts/verify-vendor-replay.sh` row. Rename its patch files and their
`patches/series` entries to use the new `<crate>-<version>-` prefix; the
verifier uses that prefix to select the target tree. Run the replay command
above after updating the vendored sources and patches. Preserve upstream
changes at conflicts rather than replaying old platform code wholesale.
Verify exact Git pins remain fetchable, regenerate the Cargo lockfile, and
refresh the Arch source commit/checksum after committing application changes.
Run Linux tests, macOS compilation and rendered input checks before merging.
Remove a patch only when the chosen upstream snapshot includes its behavior
and regression coverage.

Historical 0.3.3 GPUI work branches remain under archive tags:
`archive/0.3.3-upstream-baseline`, `archive/0.3.3-visual-zoom`,
`archive/0.3.3-live-pinch-exact-raster`, and `archive/0.3.3-magnification-polish`.
Earlier 0.3.7 candidate checks and limited Wayland observations apply to that
candidate.
