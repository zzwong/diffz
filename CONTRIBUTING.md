# Contributing

Issues and small pull requests are welcome. For bugs, include your OS, diffz
version, reproduction steps, and what you expected. Remove private code and
credentials from screenshots or example patches. Report vulnerabilities through
the private channel described in [SECURITY.md](SECURITY.md).

See [docs/install.md](docs/install.md#build-from-source) for build
requirements. Rustup uses the toolchain pinned in the repository. The
development Make targets are:

```sh
make build
make build-release
make build-plain
make check
make check-native
make run ARGS="--fixture F01"
make install-dev
make uninstall-dev
make help
```

`make build` and `make check` use the optional pinned Kache 2.4.0 workflow;
`make build-plain` uses regular Cargo. The first Kache run includes bootstrap
and cold-build cost. Its executable lives under
`$XDG_CACHE_HOME/diffz/tools/kache/<version>/<rust-host>` (or
`~/.cache/diffz/tools/...` when XDG_CACHE_HOME is unset or relative), so new
worktrees and `cargo clean` reuse the installed tool. A full target clean still
removes compiled app outputs; it does not empty Kache's artifact store.
By default, each checkout keeps its own target directory, Kache runtime state
and daemon socket. Make resolves the policy's relative runtime path before Cargo
enters individual crate directories, so their wrapper events use the same
checkout runtime. Kache commands clear `RUSTC_WORKSPACE_WRAPPER` in their
child environment so an inherited workspace wrapper is not nested inside Kache.
The selected `KACHE_BIN` is the sole compiler wrapper; direct Cargo commands
remain available for custom wrapper combinations.
See [Kache bootstrap](docs/kache-bootstrap.md) for installation locking,
explicit tool overrides, first-install behavior, and bounded removal.

For a fresh worktree, use `make run` to reuse dependencies and other
artifacts from the local Kache store. If you repeatedly edit and revert
core types in one checkout, use `make run KACHE=0` to keep Cargo's
incremental state warm. In the [Linux and macOS trials](https://github.com/zzwong/diffz/issues/115#issuecomment-8010544569),
plain Cargo rebuilt those changes faster. Stick with one mode during an
edit session, since switching can trigger a rebuild.

See [build performance](docs/build-performance.md) for measured local build/test
costs, targeted iteration commands, and the Bazel evaluation. Core checks group
the feature-free packages into one Cargo invocation, then test syntax and Wasm
separately to preserve coverage. The opt-in Linux trial can build the full desktop
with `scripts/bazel-trial.sh build //:diffz` or run all-feature tests with
`scripts/bazel-trial.sh test //:tests`; existing Make targets and CI keep Cargo.
The [follow-up trials](docs/bazel-tuning.md) cover native parallelism, pipelining,
Nextest, cache reuse, and the opt-in `scripts/bazel-worker-trial.sh` experiment.
The [cold-build profiling](docs/bazel-cold-builds.md) compares further scheduling
and compiler changes against Cargo, with an optional `fast-dev` Cargo
profile and a repeatable `scripts/benchmark-cold-builds.py` runner.
The [shared-cache trials](docs/bazel-shared-cache.md) compare fresh checkouts,
artifact downloads, and semantic edits against Cargo. The [cache setup
guide](docs/bazel-cache-setup.md) covers the opt-in local cache, shared gRPC
endpoint, reusable toolchains, and stable test environment. Use
`--config=fast-dev` for the measured Bazel settings; `--config=cache-eager`
also downloads intermediate artifacts before editing.

### Workspace and checks

Four crates make up the workspace:

| Crate | Contents |
| --- | --- |
| `diffz-core` | Patch parsing, snapshot handling, layout contracts, theme palettes, syntax highlighting, and the state behind comments and reviews. No UI dependencies. |
| `diffz-adapters` | SQLite storage, a bounded subprocess runner, and adapters for Git, GitHub (`gh`), GitLab (`glab`), and Entire (`entire` and `curl`). |
| `diffz-ui` | The desktop GPUI application: the reader, the file tree, panels, the rich view, theming. |
| `diffz` | The CLI entry point, with services wired together. |

Direct check commands:

```sh
bash scripts/check.sh core     # fmt, core and adapter tests, clippy (no GPUI build)
bash scripts/check.sh native   # the above plus full workspace tests and release build
cargo build -p diffz           # rebuild the desktop binary after check.sh core
```

`scripts/check.sh`, and the `make check` targets that call it, run tests with
[cargo-nextest](https://nexte.st) when it is installed and fall back to
`cargo test`. Nextest runs tests from every crate at once, so the full suite
takes about 30 s instead of 60 s on a 32-thread Linux workstation once it is
built. On four cores the two are close, and CI uses `cargo test`. To install it:

```sh
cargo install --locked cargo-nextest
cargo nextest run --workspace --all-features   # the full suite on its own
```

Because `scripts/check.sh core` compiles a binary without the `desktop`
feature, run `cargo build -p diffz` afterwards before launching the app again
(`scripts/check.sh native` rebuilds with default features). `--inspect` prints
the JSON form of a loaded snapshot without opening a window, which is useful on
machines with no display.

### Development builds beside an installed release

A second diffz using the release's state directory hands its request to the
running release or fails on its lock, and a development build could migrate the
database past what the release reads. So `make run` passes
`--state-dir $XDG_STATE_HOME/diffz-dev` (default `~/.local/state/diffz-dev`; set
`DEV_STATE_DIR` to change it) before `ARGS`, along with `--foreground` so the
window stays attached to the terminal:

```sh
make run ARGS="--git . --base main"
make run ARGS="'/tmp/review files/change.patch'"  # ARGS is split by the shell
make run RELEASE=1 ARGS=--inspect                 # release profile (slow: thin LTO)
```

A `--state-dir` in `ARGS` takes precedence. `--doctor` must be the only
argument, so `make run ARGS=--doctor` omits `--foreground` and the state
directory.

On Linux, `make install-dev` builds the same way and installs
a `~/.local/bin/diffz-dev` wrapper, its binary payload at
`~/.local/libexec/diffz-dev`, a "Diffz (dev)" launcher
(`io.github.zzwong.Diffz.Dev.desktop`) and its icon under `~/.local/share`,
using the development state directory. It never replaces the release's
`diffz` files, and it does not register for patch files, so the release stays
their default handler. The wrapper passes the configured `DEV_STATE_DIR` before
CLI arguments, so a later `--state-dir` overrides it; standalone `--doctor` is
passed through without extra arguments. `make uninstall-dev` removes those four
files and leaves the state directory. Both take absolute `PREFIX` and `DATADIR` (default
`$XDG_DATA_HOME` or `PREFIX/share`) paths. Add `KACHE=0` to build with regular
Cargo, or `BIN=target/debug/diffz` to install a binary that is already built.
Windows opened by either build share the `io.github.zzwong.Diffz` app ID.

On macOS, `make install-dev` builds `Diffz Dev.app` (bundle ID
`io.github.zzwong.Diffz.Dev`) and installs it to `~/Applications`, replacing an
earlier copy, and links `~/.local/bin/diffz-dev` to its executable, so
`diffz-dev URL` hands off to the Dev app and starts it when it is not running.
The Dev app runs beside the release `Diffz.app`. The build writes the
development state directory into the bundle (`Contents/Resources/state-dir`),
which diffz reads when no `--state-dir` is given, so the Dock, `open`, and the
`diffz-dev` link all use `~/.local/state/diffz-dev` (or `DEV_STATE_DIR`) with a
handoff socket and lock of their own; a path over 104 bytes is refused, as a
socket cannot bind it. `APPLICATIONS_DIR` changes the install directory, and
`make uninstall-dev` removes the app and the link, keeping the state directory.

### Debug info in development builds

Workspace crates build with `debug = 1`. Dependencies build without debug info,
except the GPUI stack (`gpui`, `gpui_platform`, `gpui_platform_linux`,
`gpui_renderer_wgpu`, `gpui-base`, `gpui-component`, `gpui-kit`), which keeps it
because that is where a crash worth a gdb session usually is. The dev binary is
257 MB instead of 454 MB and each link takes 1.25 s instead of 1.85 s.

Panic backtraces still list and name workspace and GPUI frames with their
`file:line`. A frame inside any other dependency keeps its symbol name but loses
its `file:line`, and frames inlined into it are no longer listed at all. Bundled
C code (SQLite, the tree-sitter parsers) compiles without `-g` for the same
reason, so gdb cannot place those frames either.

To get the debug info back for one build, without editing the manifest:

```sh
cargo build --config 'profile.dev.package."*".debug=1' -p diffz  # every dependency
cargo build --config 'profile.dev.package.zbus.debug=1' -p diffz # one dependency
```

Each form changes the fingerprint of the packages it covers, so that build and
the first build without the flag afterwards recompile them; for the whole tree
that is about 8 to 11 minutes on eight cores. A
`CARGO_PROFILE_DEV_PACKAGE_*_DEBUG` environment variable does not work, because
Cargo does not read package-scoped profile keys from the environment.

### Patched GPUI renderer

Cargo builds the renderer from `vendor/gpui_renderer_wgpu` through the
`[patch.crates-io]` entry in `Cargo.toml`. It uses the published
`gpui_renderer_wgpu` 0.3.0 crate plus three patches: Vulkan-first
initialization, Linux variable font weights, and a 1 MiB initial instance
buffer. See the [GPUI upgrade guide](docs/gpui-upgrade.md) for the patch files
and how to verify the vendored source.

Interface code in `crates/ui` styles text and colour through
`crates/ui/src/design` and `Skin`; a new look is added there first (see
[docs/design.md](docs/design.md)). The design debt test,
`cargo test -p diffz-ui --test design_debt`, fails when a one-off text size,
weight, opacity or Kit variant is added outside `design/`. A change to pixels
comes with matched before and after screenshots.

Pull requests run Linux CI. Maintainers can request a separate
[macOS check](docs/releasing.md#check-macos).

For desktop changes, run `make check-native` on macOS and try the affected
interaction. Keep PRs focused, add regression tests where useful, and mention
what you tested. A change that claims a memory or CPU effect includes the
before-and-after table from `scripts/profile-macos.sh --compare`, measured as
[docs/performance.md](docs/performance.md#ab-protocol-for-pull-requests)
describes. Contributions use the project's MIT license.
