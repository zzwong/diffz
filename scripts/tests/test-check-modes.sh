#!/usr/bin/env bash
# Record Cargo arguments without building. Split CI must preserve every gate.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d "${TMPDIR:-/var/tmp}/diffz-check-modes.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
cat > "$work/cargo" <<'SH'
#!/usr/bin/env bash
if [ "$*" = 'nextest --version' ]; then exit "$STUB_NEXTEST_STATUS"; fi
printf '%s\n' "$*"
SH
chmod +x "$work/cargo"
export PATH="$work:$PATH"

# $1: exit status of `cargo nextest --version`. $2: the expected test command.
check_modes() {
  export STUB_NEXTEST_STATUS=$1
  for mode in native core core-release workspace; do
    bash scripts/check.sh "$mode" > "$work/$mode"
  done
  LC_ALL=C sort "$work/native" > "$work/expected"
  LC_ALL=C sort "$work/core-release" "$work/workspace" > "$work/actual"
  diff -u "$work/expected" "$work/actual"
  grep -Fx 'build --locked --release -p diffz --features syntax' "$work/core-release"
  grep -Fx "$2 --locked --workspace --all-features" "$work/workspace"
  grep -v '^build ' "$work/core-release" | diff -u "$work/core" -
}
check_modes 0 'nextest run'
# Nextest skips doctests, so they need their own command.
grep -Fx 'test --locked --workspace --all-features --doc' "$work/workspace"
check_modes 101 'test'
if bash scripts/check.sh invalid 2>/dev/null; then
  echo 'Unknown check mode succeeded' >&2
  exit 1
fi
