#!/bin/sh
# Offline integration tests for the replay, using two small crate archives.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d "${TMPDIR:-/var/tmp}/diffz-vendor-test.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
trap 'exit 1' HUP INT TERM
mkdir "$scratch/scripts" "$scratch/patches" "$scratch/vendor"

make_crate() {
    name=$1 version=$2
    release=$name-$version
    mkdir -p "$scratch/$release/src"
    printf '[package]\nname = "%s"\nversion = "%s"\n' "$name" "$version" >"$scratch/$release/Cargo.toml"
    touch "$scratch/$release/Cargo.lock"
    printf '// 1\n// 2\n// 3\n// original\n// 5\n// 6\n// 7\n' >"$scratch/$release/src/lib.rs"
    tar -czf "$scratch/$release.crate" -C "$scratch" "$release"
    sum=$(sha256sum <"$scratch/$release.crate")
    printf '%s %s %s\n' "$name" "$version" "${sum%% *}" >>"$scratch/crates"
    mv "$scratch/$release" "$scratch/vendor/$name"
    rm "$scratch/vendor/$name/Cargo.lock"
}

make_crate gpui_platform_linux 1.0.0
make_crate fixture-extra 2.0.0
set -- "$scratch/gpui_platform_linux-1.0.0.crate" "$scratch/fixture-extra-2.0.0.crate"

verify=$scratch/scripts/verify-vendor-replay.sh
# Replace only the archive pins in the throwaway copy of the verifier.
awk -v table="$scratch/crates" '
    /^crates=\047$/ {
        print
        while ((getline row < table) > 0) print row
        while (getline > 0 && $0 != "\047") {}
    }
    { print }
' "$here/scripts/verify-vendor-replay.sh" >"$verify"
chmod +x "$verify"

entry=gpui_platform_linux-1.0.0-fixture.patch
series=$scratch/patches/series
printf '%s\n' "$entry" >"$series"
cat >"$scratch/patches/$entry" <<'EOF_PATCH'
--- a/vendor/gpui_platform_linux/src/lib.rs
+++ b/vendor/gpui_platform_linux/src/lib.rs
@@ -1,7 +1,7 @@
 // 1
 // 2
 // 3
-// original
+// patched
 // 5
 // 6
 // 7
EOF_PATCH
source=$scratch/vendor/gpui_platform_linux/src/lib.rs
printf '// 1\n// 2\n// 3\n// patched\n// 5\n// 6\n// 7\n' >"$source"
printf '# Diffz-only build rule\n' >"$scratch/vendor/gpui_platform_linux/BUILD.bazel"
log=$scratch/replay.log

check() {
    want=$1 label=$2
    shift 2
    got=0
    "$verify" "$@" >"$log" 2>&1 || got=$?
    if [ "$got" -ne "$want" ]; then
        printf 'FAIL %s (exit %s, expected %s)\n' "$label" "$got" "$want" >&2
        cat "$log" >&2
        exit 1
    fi
}

expect() {
    if ! grep -Fq -- "$1" "$log"; then
        printf 'FAIL %s (missing output: %s)\n' "$label" "$1" >&2
        cat "$log" >&2
        exit 1
    fi
}

check 0 'clean replay' "$@"
expect 'vendor/gpui_platform_linux matches the replay'
expect 'vendor/fixture-extra matches the replay'
echo "ok   $label"

cp "$source" "$scratch/original.rs"
printf '// one-line drift\n' >>"$source"
check 1 'changed vendored source' "$@"
expect 'vendor/gpui_platform_linux differs from the replay'
expect 'vendor/gpui_platform_linux/src/lib.rs'
expect '+// one-line drift'
mv "$scratch/original.rs" "$source"
echo "ok   $label"

printf 'not the pinned crate\n' >"$scratch/wrong.crate"
check 1 'wrong first archive' "$scratch/wrong.crate" "$2"
expect 'SHA-256 mismatch'
echo "ok   $label"
check 1 'wrong second archive' "$1" "$scratch/wrong.crate"
expect 'SHA-256 mismatch'
echo "ok   $label"

mv "$scratch/patches/$entry" "$scratch/original.patch"
check 1 'missing patch' "$@"
expect "patches/series lists a missing patch: $entry"
echo "ok   $label"
mv "$scratch/original.patch" "$scratch/patches/$entry"

: >"$series"
check 1 'patch missing from series' "$@"
expect "patches/$entry is not listed in patches/series"
echo "ok   $label"
printf '%s\n' "$entry" >"$series"

# Only a boundary context line changes; fuzz=1 can ignore it.
awk '!changed && /^@@ / { print; getline; print " // wrong context"; changed=1; next } { print }' \
    "$scratch/patches/$entry" >"$scratch/changed.patch"
# Prove the fixture requires fuzz, rather than failing for another reason.
tar -xzf "$1" -C "$scratch"
patch -d "$scratch/gpui_platform_linux-1.0.0" -p3 --fuzz=1 --dry-run --batch --quiet <"$scratch/changed.patch"
mv "$scratch/changed.patch" "$scratch/patches/$entry"
check 1 'patch needs fuzz' "$@"
expect "could not apply patches/$entry with fuzz=0"
echo "ok   $label"

check 2 'usage' "$1"
expect 'Usage:'
echo "ok   $label"
