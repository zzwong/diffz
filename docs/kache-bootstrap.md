# Reusing the pinned Kache executable

Kache-backed Make commands install pinned Kache 2.4.0 once per host and tool
directory. The default frontend path is

```text
$XDG_CACHE_HOME/diffz/tools/kache/2.4.0/<rust-host>/bin/kache
```

An unset or relative `XDG_CACHE_HOME` uses `~/.cache`. The host is the selected
`rustc -vV` host triple, such as `x86_64-unknown-linux-gnu` or
`aarch64-apple-darwin`. Paths containing spaces are supported.

The version and host namespace separate incompatible tools. This directory is
for worktrees on the same local host. It is not a portable executable cache for
different machines, container images, libc versions, or network-mounted homes;
use an explicit `KACHE_ROOT` for each such native environment.

## What is reused

The first `make kache` performs `cargo install --locked --version 2.4.0` and
explicitly targets the selected Rust host. It clears both compiler wrappers and
gives bootstrap compilation its own temporary target and build directories.
An inherited `CARGO_BUILD_TARGET` cannot select a different install target.
Source downloads can still use Cargo's normal registry cache.

The tagged release requires Rust 1.95. Diffz pins Rust 1.100.1.
Keep the `kache` frontend and its companion `kache-engine` in the same
directory. The frontend's `--version` forwards to the engine and checks that
the releases agree. Later invocations verify and reuse the pair across
worktrees and after `cargo clean`. Measure the first install separately from
compiler and cache timings.
[Kache 2.4.0 release](https://github.com/kunobi-ninja/kache/releases/tag/v2.4.0) ·
[Tagged manifest](https://github.com/kunobi-ninja/kache/blob/v2.4.0/Cargo.toml)

The artifact-store policy remains in `scripts/kache.toml`. By default, Make keeps
runtime and socket under the checkout's `target/kache/<version>`.
Before starting Cargo, `scripts/run-kache.py` resolves the runtime directory
against the checkout root and selects an absolute effective config. Compiler
wrappers invoked from nested packages use the same runtime. Give concurrent
worktrees separate mutable Cargo targets. An empty target can still restore
artifacts from a warm Kache store.

## Runtime configuration

The checked-in TOML remains the policy source. Kache's `ignore_env = true`
intentionally ignores an ambient `KACHE_RUNTIME_DIR`; setting that environment
variable alone cannot make the relative policy path independent of compiler cwd.
The launcher changes only `cache.runtime_dir` in an effective TOML snapshot and
preserves all other settings and comments. The source file is not rewritten.

Snapshots live under `target/kache/config/<content-sha256>.toml`, with owner-only
file permissions. Complete files are published atomically and reused unchanged.
Different concurrent config selections cannot overwrite a file another compiler
is about to read. A target clean removes these small generated files along with
other checkout outputs, and the next Make command prepares them again.

The launcher rejects invalid TOML, a non-string/empty/NUL-containing runtime setting,
and unexpected generated-file contents or ownership before starting the requested
command. Quoted or dotted keys, inline tables and multiline TOML strings are
supported. A Make-selected policy that omits `cache.runtime_dir` uses the
versioned checkout runtime. Direct launcher calls can choose the same path
with `--default-runtime`; without that option they use `target/kache/runtime`.

The checked-in policy enables local-only caching and size-based store GC with
an 8 GiB budget. A free-space floor of zero disables low-disk recovery. Orphaned
and idle target cleanup, unused-unit pruning, and incremental-directory cleanup
are disabled. Adaptive incremental compilation within a target stays enabled.
Cross-worktree target and incremental seeding and hermetic build-script runs
are disabled during this migration.
[Tagged configuration reference](https://github.com/kunobi-ninja/kache/blob/v2.4.0/docs/getting-started/configuration.mdx)

For an explicit policy, config and socket paths are resolved against the checkout
root; absolute paths and spaces are supported. For example:

```sh
make build KACHE_CONFIG='/absolute/policies/local kache.toml' \
  KACHE_SOCKET='target/custom runtime/daemon.sock'
```

An absolute or `~/` runtime path in that policy is preserved or home-expanded;
it can intentionally select a shared location. When a custom policy permits
environment overrides, an existing `KACHE_RUNTIME_DIR` keeps its precedence,
with relative paths resolved against the checkout before Cargo changes cwd.
The launcher continues to disable the separate host config and select the
Make-requested socket and compiler wrapper. It invokes the requested command
directly, preserving its arguments, exit code and termination signals.

## Concurrent use and failures

`scripts/bootstrap-kache.py` resolves parent-directory aliases and takes a
process lock beside the selected install directory. Two cooperating Make
invocations install once; the second waits and then validates the completed
tool. The lock inode is kept permanently so waiters cannot acquire different
locks for the same destination.

Installation happens in a unique hidden staging directory on the same
filesystem. The helper checks the candidate's version before atomically
renaming the completed install into place. Failed installs propagate their exit
status and remove only their own staging tree. An ordinary interrupted install
does not publish a partial tool. A forced kill or host crash can leave an unused
hidden stage, but later invocations do not select it.

An existing incomplete directory, wrong-version executable, or symlink in the
managed installation fails explicitly. The helper does not overwrite or remove
that state. An error identifies the selected path so it can be inspected before
repair. An unrelated external executable is never overwritten.

## Overrides and plain Cargo

Explicit Make overrides remain available:

```sh
# A separate native environment or an intentionally checkout-local tool.
make build KACHE_ROOT=/absolute/project-tool-cache/kache/2.4.0
make kache KACHE_ROOT=target/kache/tools/2.4.0

# An already installed frontend with its matching engine beside it.
make build KACHE_BIN='/absolute/preinstalled tools/kache'

# Wrapper-free escape routes; no Kache bootstrap.
make build-plain
make check KACHE=0
make check-native KACHE=0
make run KACHE=0 ARGS='--fixture F01'
make install-dev KACHE=0
```

The plain-Cargo routes clear both Rust compiler wrappers and set
`KACHE_BUILD_SCRIPT_CACHE=0` so any existing Kache launchers run the preserved
scripts when Cargo schedules them. For a negative-control build with compiler
caching still enabled, run `KACHE_BUILD_SCRIPT_CACHE=0 make build`. The switch
is environment-only and works with `ignore_env = true`. For a comparison,
give each lane a separate store and runtime and use two fresh Cargo targets
per lane. Confirm execution with a fixture-side counter. A repeat in the same
target can be fresh to Cargo and skip the script in either lane.
[Upstream build-script behavior](https://github.com/kunobi-ninja/kache/blob/v2.4.0/docs/how-it-works/build-scripts.mdx)

## Daemon, diagnostics, and rollback

Kache 2.4.0 can start a daemon for a local build. The default data endpoint is
`target/kache/2.4.0/daemon.sock` with a sibling `daemon.ctl` control endpoint.
Use a short absolute socket path in a private directory via `KACHE_SOCKET`
if a checkout path exceeds the platform's Unix socket limit.

Run diagnostics with the same policy, runtime and socket as the build. For
example, from the checkout root with the executable selected by Make, run

```sh
kache_bin=/absolute/path/to/bin/kache
kache_cmd() {
  python3 -B scripts/run-kache.py --bin "$kache_bin" --config scripts/kache.toml \
    --default-runtime target/kache/2.4.0 --socket target/kache/2.4.0/daemon.sock \
    -- "$kache_bin" "$@"
}
kache_cmd daemon status --json
kache_cmd doctor --json
kache_cmd stats --full --json
kache_cmd daemon stop
```

The machine-readable command envelope includes `schema_version`, `command`,
and `success`. A stopped daemon is a successful status query with
`daemon_running=false`. Doctor findings can accompany exit 0. Argument
errors exit 2, and command failures exit 1. The launcher preserves the child
status. For build-script reuse, inspect `build_script_run` events in the
selected runtime's `events.jsonl`. This is a separate schema from CLI JSON.
Stats can start a daemon. Restart a scoped daemon when changing its effective
policy, since an immutable new config snapshot leaves the old file intact.
[Command reference](https://github.com/kunobi-ninja/kache/blob/v2.4.0/docs/commands/reference.mdx) ·
[Daemon lifecycle](https://github.com/kunobi-ninja/kache/blob/v2.4.0/docs/daemon/lifecycle.mdx)

Expect cold misses for changed keys, including build-script compilation keys.
`KACHE_VERSION` selects the default tool and runtime namespaces. For 0.21.0
comparisons or rollback, use the old checkout's policy and a separate
absolute `local_store`, runtime/socket and fresh Cargo target. Stop the 2.4.0
daemon on its own endpoint when retiring that lane. Existing v2 launchers keep
a copy of their engine in the Cargo profile. Use a fresh target for a downgrade
or use the plain-Cargo routes to bypass caching in an existing target. To update
v2 launchers in place, stop builds and programs using that target before running
`kache doctor --repair-build-scripts <target>` with the new pair. Keep the old
install and shared cache for rollback. [Upstream build-script launchers](https://github.com/kunobi-ninja/kache/blob/v2.4.0/docs/how-it-works/build-scripts.mdx)

## Removing owned tool state

Stop Kache-backed builds and daemons in the relevant worktrees first. Remove
only the exact version/host tool directory you intended to retire. Leave its
sibling `.install.lock` in place: unlinking it while an installer or waiter may
exist can split the lock. Do not remove a shared `diffz/tools` parent as a repair
shortcut. The next invocation recreates a removed tool through normal bootstrap.

After confirming that no installer is running, leftover hidden
`.<rust-host>.install-*` stages beside that version's host directory may be
removed individually. The helper deliberately has no automatic stale-stage or
artifact-store cleanup policy. It never runs `kache init`, edits global Cargo
configuration, or purges another checkout's outputs.

## Verification

`python3 scripts/tests/test_bootstrap_kache.py -v` uses subprocess fixtures to
exercise real file locks and atomic publication without compiling Kache. It
covers concurrent aliases, two-worktree reuse after target removal, failed and
wrong-version candidates, retained external/symlink state, host selection,
spaces, overrides, and wrapper-free Make routes. CI runs these fixtures on
Linux and macOS; existing Rust/native checks remain in place.

These tests establish bootstrap behavior. They do not substitute for the
version-migration correctness experiments or measured artifact reuse in
[#116](https://github.com/zzwong/diffz/issues/116) and
[#117](https://github.com/zzwong/diffz/issues/117).

`python3 scripts/tests/test_run_kache.py -v` covers absolute runtime selection,
custom policies, concurrent immutable snapshots, spaces, plain-Cargo bypass and
command failure propagation. These fixtures run in the existing Linux/macOS CI
jobs without compiling or installing Kache. An optional real pinned-wrapper
probe runs `rustc -vV` from checkout and nested crate directories and requires
both passthrough events to land in the same runtime:

```sh
DIFFZ_TEST_KACHE_BIN=/absolute/path/to/bin/kache \
DIFFZ_TEST_RUSTC=/absolute/toolchain/bin/rustc \
  python3 scripts/tests/test_run_kache.py \
    RuntimeTests.test_real_pinned_wrapper_keeps_nested_crate_events_in_one_runtime -v
```

The real probe uses fresh isolated HOME/XDG/store/runtime paths and disables
automatic cleanup. Its compiler queries can start a local 2.4.0 daemon, which
the probe stops on its scoped socket. Full application, cache performance and
daemon lifecycle qualification remain tracked in #116/#117.
