#!/bin/sh
# Exercise the guard with real Cargo resolution and an offline registry fixture.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
scratch=$(mktemp -d "${TMPDIR:-/var/tmp}/diffz-vendored-test.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$scratch/scripts" "$scratch/.cargo" "$scratch/src" \
    "$scratch/vendor/widget/src" "$scratch/registry/widget-2.0.0/src"
cp "$here/scripts/check-vendored.sh" "$scratch/scripts/"
cp "$here/rust-toolchain.toml" "$scratch/"
cd "$scratch"

export CARGO_HOME="$scratch/cargo-home" CARGO_NET_OFFLINE=true
cat >.cargo/config.toml <<'EOF_CONFIG'
[source.crates-io]
replace-with = "fixture-registry"
[source.fixture-registry]
directory = "registry"
EOF_CONFIG
printf '[package]\nname = "widget"\nversion = "1.0.0"\n' >vendor/widget/Cargo.toml
printf '[package]\nname = "widget"\nversion = "2.0.0"\n' >registry/widget-2.0.0/Cargo.toml
printf '{"files":{},"package":null}\n' >registry/widget-2.0.0/.cargo-checksum.json
touch src/lib.rs vendor/widget/src/lib.rs registry/widget-2.0.0/src/lib.rs

manifest() {
    cat >Cargo.toml <<'EOF_MANIFEST'
[package]
name = "fixture"
version = "0.1.0"
edition = "2024"

[patch.crates-io]
widget = { path = "vendor/widget" }

[dependencies]
EOF_MANIFEST
    printf '%s\n' "$@" >>Cargo.toml
    cargo generate-lockfile --offline -q
}

log=$scratch/guard.log
check() {
    want=$1 label=$2
    shift 2
    got=0
    scripts/check-vendored.sh >"$log" 2>&1 || got=$?
    if [ "$got" -ne "$want" ]; then
        printf 'FAIL %s (exit %s, expected %s)\n' "$label" "$got" "$want" >&2
        cat "$log" >&2
        exit 1
    fi
    for message do
        if ! grep -Fq -- "$message" "$log"; then
            printf 'FAIL %s (missing output: %s)\n' "$label" "$message" >&2
            cat "$log" >&2
            exit 1
        fi
    done
    echo "ok   $label"
}

manifest 'widget = "=1.0.0"'
check 0 'only the vendored copy'

registry_error='widget v2.0.0 is built without the patches in vendor/widget'
manifest 'widget = "=1.0.0"' 'other-widget = { package = "widget", version = "=2.0.0" }'
check 1 'vendored and registry copies coexist' "$registry_error"

manifest 'widget = "=2.0.0"'
grep -Fxq '[[patch.unused]]' Cargo.lock
check 1 'unused patch' "$registry_error" 'the build does not use vendor/widget'
