#!/bin/sh
# Fail if the Linux build uses a different copy of a vendored crate, or none.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here"
root=$(pwd -P)

# Cargo.lock also lists unused patches and dependencies that aren't built.
# Check amd64 CI and arm64, which the Debian package helper also supports.
# Keep `(*)` markers free of color codes.
tree=$(cargo tree --locked -q --color never -e all --workspace --all-features \
    --target x86_64-unknown-linux-gnu --target aarch64-unknown-linux-gnu \
    --prefix none -f '{p}')
failed=0
for manifest in vendor/*/Cargo.toml; do
    [ -f "$manifest" ] || continue
    dir=${manifest%/Cargo.toml}
    package=$(python3 -I -c '
import sys, tomllib
with open(sys.argv[1], "rb") as manifest:
    package = tomllib.load(manifest)["package"]
print(package["name"], package["version"])
' "$manifest")
    name=${package% *}
    version=${package##* }
    printf '%s\n' "$tree" | awk -v name="$name" -v want="$name v$version ($root/$dir)" -v dir="$dir" '
        $1 == name && $2 ~ /^v[0-9]/ {
            sub(/ \(\*\)$/, "")
            if ($0 == want) found = 1
            else if (!seen[$0]++) {
                printf "check-vendored: %s is built without the patches in %s\n", $0, dir > "/dev/stderr"
                bad = 1
            }
        }
        END {
            if (!found) {
                printf "check-vendored: the build does not use %s; check its [patch.crates-io] entry\n", dir > "/dev/stderr"
                bad = 1
            }
            exit bad
        }' || failed=1
done
exit "$failed"
