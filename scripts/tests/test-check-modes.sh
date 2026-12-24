#!/usr/bin/env bash
# Record Cargo arguments without building. Split CI must preserve every gate.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d "${TMPDIR:-/var/tmp}/diffz-check-modes.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
cat > "$work/cargo" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$*"
SH
chmod +x "$work/cargo"
export PATH="$work:$PATH"
bash scripts/check.sh native > "$work/native"
bash scripts/check.sh core > "$work/core"
bash scripts/check.sh core-release > "$work/core-release"
bash scripts/check.sh workspace > "$work/workspace"
LC_ALL=C sort "$work/native" > "$work/expected"
LC_ALL=C sort "$work/core-release" "$work/workspace" > "$work/actual"
diff -u "$work/expected" "$work/actual"
grep -Fx 'build --locked --release -p diffz --features syntax' "$work/core-release"
grep -Fx 'test --locked --workspace --all-features' "$work/workspace"
grep -v '^build ' "$work/core-release" | diff -u "$work/core" -
if bash scripts/check.sh invalid 2>/dev/null; then
  echo 'Unknown check mode succeeded' >&2
  exit 1
fi
