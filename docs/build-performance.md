# Build performance

Cargo builds diffz. The `make` targets run it through
[Kache](kache-bootstrap.md) so a fresh worktree reuses artifacts already built
on the same machine; `KACHE=0` keeps plain Cargo's incremental state for a long
edit session in one checkout.

For compiler and profile candidates on Rust 1.99.0, see
[the October 29 qualification report](compiler-profile-2026-10-29.md).

## Optional `fast-dev` profile

Cargo's wildcard dependency override also applies to build scripts, procedural
macros and their dependencies, so the dev profile compiles those tools at
`opt-level = 2`. The `fast-dev` profile in `.cargo/config.toml` compiles them at
`opt-level = 0` and keeps dev's runtime optimization, debug info, assertions and
overflow checks:

```sh
cargo build --profile fast-dev --locked -p diffz
cargo test --profile fast-dev --locked \
  --workspace --all-features --lib --bins --tests
```

Artifact-cold builds of the whole workspace on an x86_64 Linux workstation,
2026-10-19, Rust 1.98.1, with dependencies downloaded and Kache off:

| Profile | 16 jobs | 32 jobs |
| --- | ---: | ---: |
| dev | 132.44 s | 109.34 s |
| `fast-dev` | 102.31 s | 87.93 s |

Edit-and-test times were the same for both profiles. A unit-graph audit found
identical dependency features and effective settings for all 598 runtime units.

The profile inherits `release` to avoid the dev wildcard override, then restores
the development settings. Keep its workspace and local-path entries in sync when
adding crates or changing profiles. It has its own `target/fast-dev/` directory,
so use one profile consistently to benefit from warm artifacts.

## Why not Bazel

A Bazel and `rules_rust` build of the desktop app was tried from October 2026
and [retired](https://github.com/zzwong/diffz/issues/119#issuecomment-6386995653)
after a [hosted CI comparison](https://github.com/zzwong/diffz/pull/150). A fresh
hosted checkout took 176 s with Bazel, 118 s with Cargo and 66 s with Cargo and
Kache.

It was measured again on 2026-12-23 before its files were removed, on a 32-thread
x86_64 Linux workstation with Rust 1.100.1 and the full test suite. Bazel needed
local fixes to build at all. Cargo used the `fast-dev` profile and ran its tests
with `cargo nextest`. The edit rows are two samples each:

| Operation | Bazel | Cargo |
| --- | ---: | ---: |
| Artifact-cold build | 143 s | 141 s |
| Fresh output directory, warm cache | 5 s | 6 s with Kache |
| Core edit, build and test | 48 s | 35 s |
| UI edit, build and test | 28–45 s | 36 s |
| One test file edit, build and test | 7 s | 33 s |

Bazel skips tests that a change cannot affect, which is the last row. It loses
the core edit because `rules_rust` recompiles whole crates where Cargo compiles
incrementally. Its lockfile also records absolute paths to the vendored GPUI
crates, so every worktree rewrites it. Remote caching between machines and
remote execution were never tried.

The build files and full reports are in Git history: start from
`git show c2f77fd2:docs/build-performance.md`.

## Benchmark runner

`scripts/benchmark-cold-builds.py` measures artifact-cold Cargo builds. It also
supports explicit workloads, real edit probes, paired profile comparisons, and a
paired nightly fingerprint experiment. Compiler wrappers and native compiler
caches are off, and every run owns fresh directories under the checkout's
`target/`. Build output is kept for inspection; temporary scratch is removed.

Run the preflight first. It checks executable availability, installed Rust
toolchains, the Git revision, and configuration consistency without downloading
dependencies or installing toolchains:

```sh
python3 scripts/benchmark-cold-builds.py --preflight
```

The default workload remains `--workspace --all-features --all-targets`, including
the desktop and test graph. `--cargo-workload desktop` instead builds the native
application with `-p diffz --bin diffz` and its default features. A bare
`cargo build` selects only the core/adapters default members, so it is not a
desktop benchmark.

### Paired Cargo profile comparison

Compare the existing `dev` and `fast-dev` profiles in one invocation. Each
iteration builds both profiles from empty compiled-output directories, reversing
their order on alternating iterations: `dev`, `fast-dev`, then `fast-dev`, `dev`.
Both variants use the same committed source worktree and have independent target
and build directories. Requested no-op, edit/undo, and fresh-worktree scenarios
run for each profile. Three iterations therefore include six cold builds, the
requested follow-up builds, and final all-feature workspace tests for both
profiles. These commands are opt-in local trials, not additional CI jobs.

```sh
python3 scripts/benchmark-cold-builds.py --preflight --jobs 4 \
  --cargo-workload desktop --cargo-profile dev --cargo-compare-profile fast-dev \
  --cargo-incremental on --cargo-scenario noop --cargo-scenario edit

python3 scripts/benchmark-cold-builds.py --jobs 4 --iterations 3 \
  --cargo-workload desktop --cargo-profile dev --cargo-compare-profile fast-dev \
  --cargo-incremental on --cargo-scenario noop --cargo-scenario edit \
  --output "$HOME/.local/state/diffz/evidence/desktop-profile-pair-new"
```

Keep revision, toolchain, jobs, native compilers, flags, features and host the
same, and choose a job count supported by the machine's memory allocation. Unset
unexpected profile or Rust flag environment overrides before a trial; the
allowlisted values are recorded in setup. The runner retains its owned build
artifacts for inspection, including both profile targets and any fresh-worktree
copies, so provision enough disk for that state. The script does not modify
profile defaults. Native compilers default to `/usr/bin/gcc` and `/usr/bin/g++` on
Linux, and Apple's `/usr/bin/clang` and `/usr/bin/clang++` on macOS; `--cc` and
`--cxx` select explicit alternatives. Relative paths are interpreted from the
directory where you invoke the runner. Bare executable names are looked up on
the invoking environment's `PATH`. Preflight records an absolute path for each
choice and uses that same path for builds in disposable worktrees, preserving
symlinked compiler-launcher names.

`--cargo-incremental on` remains the runner's default. It explicitly sets
`CARGO_INCREMENTAL=1`, including when the calling shell set a different value.
Use `--cargo-incremental off` for a separately named non-incremental experiment;
that sets `CARGO_INCREMENTAL=0` for every variant and its verification. This
option also applies to single-profile trials. Cargo's [incremental override and
codegen-unit defaults](https://doc.rust-lang.org/cargo/reference/profiles.html#incremental)
mean an incremental-off `dev`/`fast-dev` comparison can also change codegen-unit
counts: this measures the complete profiles, not only their host-tool
optimization difference. Normal incremental edit latency requires its own
incremental-on observations.

Profile pairs require two distinct profile names, the default fingerprint mode, and no arbitrary `--cargo-arg` overrides. Evaluate fingerprint
changes separately on one fixed profile. Single-profile commands retain their
existing labels and CLI defaults. Profile pairs use `cargo-profile-1` and
`cargo-profile-2` labels; setup maps these labels to the exact profile names.
Final verification explicitly selects each compared profile, including `dev`.
Legacy single-profile `dev` verification keeps Cargo's default `test` profile,
which inherits `dev`; the actual selected verification profile is recorded.

### Matched nightly fingerprint comparison

[Cargo's content fingerprint experiment](https://doc.rust-lang.org/nightly/cargo/reference/unstable.html#checksum-freshness)
requires both `-Zchecksum-freshness` and `build.fingerprint="content"`. Using only
the flag does not select the current content mode. Install one dated nightly
separately, then use that exact toolchain for both sides of the comparison:

```sh
rustup toolchain install nightly-2026-10-19 --profile minimal

python3 scripts/benchmark-cold-builds.py --preflight \
  --cargo-toolchain nightly-2026-10-19 --cargo-fingerprint both \
  --cargo-workload desktop --cargo-profile fast-dev \
  --cargo-scenario noop --cargo-scenario edit --cargo-scenario fresh-worktree

python3 scripts/benchmark-cold-builds.py --jobs 32 --iterations 3 \
  --cargo-toolchain nightly-2026-10-19 --cargo-fingerprint both \
  --cargo-workload desktop --cargo-profile fast-dev \
  --cargo-scenario noop --cargo-scenario edit --cargo-scenario fresh-worktree \
  --output "$HOME/.local/state/diffz/evidence/desktop-fingerprints-new"
```

The runner requires a dated nightly from 2026-09-02 onward, checks that both
Cargo and rustc report nightly, and uses the resolved rustc from that toolchain.
It explicitly sets `mtime` and `content` in separate owned output directories,
reversing their order on alternating iterations. Comparing stable `mtime` against
nightly `content` would mix compiler changes with fingerprint changes. Arbitrary
`--cargo-arg` overrides and `RUSTC`/`RUSTC_BOOTSTRAP` overrides are rejected for
fingerprint trials. Profile experiments should use tracked configuration and
`--cargo-profile`.

### Scenarios, evidence and interpretation

Use `--cargo-scenario edit` for the three value edits. Add
`--cargo-scenario public-api` to both the preflight and the trial to measure
a public interface change separately. You can also select `public-api` alone.
Preflight checks that each selected source expression occurs exactly once.

Every iteration starts with an artifact-cold build. Additional phases are:

| Phase | What it measures |
| --- | --- |
| `noop` | Repeating the identical build with warm artifacts. |
| `edit-core`, `edit-ui`, `edit-app` | Real value changes to the existing core limit, UI scale, and application version probes. Each iteration uses a new value. |
| `edit-public-api` | Add a public `usize` field named `benchmark_<iteration>` to `diffz_core::patch::ParseLimits` and initialize it to zero in `Default`. This changes the layout of a type that adapters pass by value to `parse_patch`. |
| `undo-*` | Rebuilding after restoring the original source bytes; recorded separately from the edit. |
| `fresh-*-restore` | Copying that mode's seeded Cargo artifacts to a new owned output directory, preserving artifact timestamps. |
| `fresh-*` | Building an actual new Git worktree of the same commit using the copied artifacts. Git's new source timestamps are left untouched. |
| `verification` | Full workspace, all-feature tests after the build scenarios, using the selected profile/toolchain. |

Fingerprint, reuse and profile-comparison scenarios require a clean, committed
checkout. They create disposable source worktrees, keep the caller's source bytes and timestamps intact,
and check that the worktrees inherit the same Cargo configuration. Before editing,
the runner rejects the original checkout, symlinked files and paths that resolve
outside the worktree. The UI edit adjusts the scale assertion to preserve its
ratio. The app edit changes only the CLI version output expression.
Only an edit's own bytes are restored; concurrent changes cause failure and leave
the affected worktree for inspection. Failed or partially created worktrees are
removed with non-forced Git commands. A cleanup failure produces a failing exit
and `completed: false`, while an earlier compilation failure remains the primary
error.

`setup.json`, `measurements.jsonl`, and `completion.json` carry `schema_version`.
Setup records the revision, workload, profiles, explicit incremental setting,
toolchain versions, relevant build flags, source/configuration hashes and owned
paths. `cargo_variants` maps each output label to its profile and fingerprint
mode. Each phase records its exact command or copy operation, working directory,
output paths, exit code and duration; Cargo observations also record
`cargo_profile`, `cargo_incremental` (`"1"` or `"0"`), `scenario`, and `iteration`.
Final verification has no iteration number. These are additive schema-v1 fields;
the original `cargo_profile` setup field still names the baseline profile.
Raw logs and each build's Cargo HTML timing report are retained. Aggregate medians
by matching scenario, profile, incremental setting and fingerprint mode, keeping
the ordered individual samples. Do not combine cold, no-op, edits or undo builds
merely because they all have `phase: "build"`. The total runner duration also
includes setup, artifact copying, undo builds and final verification. In particular, final verification
expands the desktop graph to all-feature workspace tests and is not part of the
desktop build measurement.

Content fingerprints are still experimental. Build-script `rerun-if-changed`
inputs still use timestamps, and native/generated inputs or absolute paths can
still cause cross-worktree rebuilds. The local copy scenario excludes archive
compression and network transfer.
Retain the logs and investigate unexpectedly missing recompilation before
trusting a large gain. Validate the chosen configuration on the actual Linux and
macOS hardware, including test results and an interactive desktop smoke check,
before changing normal developer or CI defaults.

The harness regression suite checks the edit anchors on copies of the current
Rust sources. It uses temporary Git worktrees with fake compiler executables
to check isolation, controls, restoration and failure handling. Its timing
records are not Rust performance measurements:

```sh
python3 -m unittest discover -s scripts/tests -p test_benchmark_cold_builds.py -v
```
