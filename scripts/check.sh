#!/usr/bin/env bash
# Local checks. With `core`, the GPUI build is skipped; `native` runs every gate.
set -euo pipefail
cd "$(dirname "$0")/.."
mode="${1:-core}"
# Two short-lived CI guests can cover the same gates as a single native run.
case "$mode" in
  core|native|core-release|workspace) ;;
  *) echo 'Usage: scripts/check.sh core|native|core-release|workspace' >&2; exit 2 ;;
esac
command -v cargo >/dev/null || { echo 'cargo is not installed; Rust tests were NOT run.' >&2; exit 127; }
# Nextest schedules tests from every crate together, where `cargo test` runs one
# test binary at a time. It is optional, and it does not run doctests.
if cargo nextest --version >/dev/null 2>&1; then
  run_tests() { cargo nextest run --locked "$@"; }
  run_doctests() { cargo test --locked "$@" --doc; }
else
  echo 'cargo-nextest is not installed; using the slower cargo test.' >&2
  run_tests() { cargo test --locked "$@"; }
  run_doctests() { :; }
fi
if [[ "$mode" != workspace ]]; then
  cargo fmt --all -- --check
  # Resolve the feature-free graph once and let Cargo schedule all test binaries.
  # Keep syntax and wasm separate below so all three feature configurations run.
  run_tests -p diffz-core -p diffz-adapters -p diffz --no-default-features
  run_tests -p diffz-core --features syntax
  run_tests -p diffz-core --features wasm
  cargo clippy --locked -p diffz-core -p diffz-adapters -p diffz --no-default-features --all-targets -- -D warnings
fi
if [[ "$mode" == native || "$mode" == workspace ]]; then
  run_tests --workspace --all-features
  run_doctests --workspace --all-features
  cargo clippy --locked --workspace --all-features --all-targets -- -D warnings
  cargo build --locked -p diffz
fi
if [[ "$mode" == native || "$mode" == core-release ]]; then
  cargo build --locked --release -p diffz --features syntax
fi
