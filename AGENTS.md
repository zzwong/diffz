# Agent guide

## Workspace

Four crates make up the Cargo workspace:

- `diffz-core`: patch parsing, snapshots, layout contracts, theme palettes,
  syntax highlighting, and review state. No UI dependencies.
- `diffz-adapters`: SQLite storage, bounded subprocesses, and adapters for Git,
  GitHub (`gh`), GitLab (`glab`), and Entire.
- `diffz-ui`: the desktop GPUI application (reader, file tree, panels, lenses,
  theming).
- `diffz`: the CLI entry point that wires services together.

## Build, test and CI checks

Run commands from the repository root. Use the pinned Rust toolchain in
`rust-toolchain.toml`.

```sh
cargo fmt --all -- --check
bash scripts/check.sh core     # fmt, core/adapter/CLI tests, clippy without GPUI
bash scripts/check.sh native   # core checks plus full workspace tests and release build
```

`scripts/check.sh` runs tests with `cargo nextest` when it is installed and with
`cargo test` otherwise. On a many-core machine, prefer
`cargo nextest run --workspace --all-features` for the full suite.

`scripts/check.sh core` builds `diffz` without the `desktop` feature, so run
`cargo build -p diffz` before launching the app afterwards. `make check` and
`make check-native` run the same gates through the pinned Kache 2.4.0 workflow;
use `KACHE=0` to run plain Cargo.

UI tests need syntax support. Run the full UI integration tests and library
tests, and run the design debt test explicitly when touching styling so
`design_debt_only_goes_down` is never missed:

```sh
cargo test -p diffz-ui --tests --features syntax
cargo test -p diffz-ui --test design_debt --features syntax
cargo test -p diffz-ui --lib --features syntax
```

Lint the workspace both with and without the `syntax` feature:

```sh
cargo clippy --workspace --lib --tests --features syntax -- -D warnings
cargo clippy --workspace --lib -- -D warnings
```

CI also runs `cargo clippy --locked --workspace --all-features --all-targets -- -D warnings`.

When changing dependencies or `Cargo.lock`, run the dependency gates as well:

```sh
cargo-deny --log-level warn --manifest-path ./Cargo.toml --all-features check
python3 scripts/bazel-vendor-linux.py --check
python3 scripts/verify-cranelift-generators.py --output /tmp/cranelift-generators
```

`make run` builds and launches a development binary with
`--state-dir ~/.local/state/diffz-dev` (`$XDG_STATE_HOME/diffz-dev`, or
`DEV_STATE_DIR`) and `--foreground`. Never point a development build at the
release state directory or interfere with a running release instance: the
development build can migrate the database past what the release reads, and
the release's handoff socket or lock will reject or take over requests. A
`--state-dir` in `ARGS` takes precedence. `--doctor` must be the only argument,
so `make run ARGS=--doctor` omits `--foreground` and the state directory.

## Design system and UI rules

- Style through `crate::design` and `crate::theme` (`Skin`). Do not add ad-hoc
  `font_weight`, text sizes, or literal `.opacity(...)` calls outside
  `crates/ui/src/design/`.
- Add a new look to `design/` first. Spacing, radii, heights, icon sizes, and
  shadows come from `design`.
- `crates/ui/tests/design_debt.rs` checks `crates/ui/design-debt.toml`; counts
  may only go down. After removing debt, run
  `DESIGN_DEBT_UPDATE=1 cargo test -p diffz-ui --test design_debt --features syntax`
  to update the counts.
- Use `design::arrow`, `design::with_arrows`, or an SVG `AppIcon` instead of raw
  Unicode arrow characters (`→`, `↗`, `↘`).
- Keep `ListRow::aria_selected` tied to `cursor` only, not hover or other
  selection state.

See [docs/design.md](docs/design.md) for the full contract.

## Changelog

Update `CHANGELOG.md` under `## [Unreleased]` in Keep a Changelog format for
every user-visible feature, notable fix, breaking API change, or dependency
security bump. Match the existing sentence style and wrapping.

## GitHub PR artifacts

Every PR that changes UI, visuals, user workflows, or non-trivial architecture
must publish a GitHub PR artifact with `gh pr-artifact publish` so human
reviewers can verify the change visually without checking out and rebuilding.
Treat this as part of landing the PR, not an optional extra.

Publish a Markdown report with embedded native screenshots or videos:

```sh
gh pr-artifact publish <pr> visual-walkthrough.md \
  --attach ./before.png --attach ./after.png
```

Or publish an interactive, self-contained HTML artifact (`.html` files are
published as `embedded_html` automatically, or pass `--type embedded_html`):

```sh
gh pr-artifact publish <pr> review-guide.html
gh pr-artifact publish <pr> review-guide.html --type embedded_html
```

Rerunning with the same name updates the artifact for the PR's current head
commit. Before publishing, keep private review data, credentials, and personal
paths out of captured images and artifacts, and check legibility at actual
display size.
