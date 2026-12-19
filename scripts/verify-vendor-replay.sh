#!/bin/sh
# Replay the published crates and compare them with the checked-in sources.
set -eu
export LC_ALL=C

# Name, published version, SHA-256. Archive arguments follow this order.
crates='
gpui 0.3.0 92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c
gpui_platform_linux 0.3.0 661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51
gpui_renderer_wgpu 0.3.0 4e18c61ed6fc8c58788a14d847138a601f80e35298c7a51c03e5063624ab1a60
'

fail() {
    printf 'verify-vendor-replay: %s\n' "$*" >&2
    exit 1
}

usage() {
    {
        printf 'Usage: %s' "$0"
        printf '%s\n' "$crates" | awk 'NF { printf " %s-%s.crate", $1, $2 } END { print "" }'
        printf '       %s --fetch\n' "$0"
    } >&2
    exit 2
}

fetch=0
if [ "$#" -eq 1 ] && [ "$1" = --fetch ]; then
    fetch=1
else
    count=$(printf '%s\n' "$crates" | awk 'NF { n++ } END { print n+0 }')
    [ "$#" -eq "$count" ] || usage
    for arg do
        case $arg in --*) usage ;; esac
    done
fi

here=$(cd "$(dirname "$0")/.." && pwd)
patches=$here/patches
[ -f "$patches/series" ] || fail 'missing patches/series'
scratch=$(mktemp -d "${TMPDIR:-/var/tmp}/diffz-vendor-replay.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
trap 'exit 1' HUP INT TERM
mkdir "$scratch/replay"

while read -r name version digest; do
    [ -n "$name" ] || continue
    release=$name-$version
    copy=$scratch/$release.crate
    if [ "$fetch" -eq 1 ]; then
        archive=https://static.crates.io/crates/$name/$release.crate
        curl --disable --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 \
            -o "$copy" "$archive" || fail "cannot download $name $version from crates.io"
    else
        archive=$1
        shift
        [ -f "$archive" ] || fail "missing $release.crate: $archive"
        # Check the same bytes we unpack, even if the caller's cache changes.
        cp -- "$archive" "$copy"
    fi
    sum=$(sha256sum <"$copy")
    [ "${sum%% *}" = "$digest" ] || fail "SHA-256 mismatch for $archive (expected $digest)"
    tar -xzf "$copy" -C "$scratch"
    mv "$scratch/$release" "$scratch/replay/$name"
    rm -f "$scratch/replay/$name/Cargo.lock"
done <<EOF_CRATES
$crates
EOF_CRATES

for dir in "$here/vendor/"*/; do
    [ -d "$dir" ] || continue
    dir=${dir%/}
    [ -d "$scratch/replay/${dir##*/}" ] || fail "vendor/${dir##*/} has no pinned archive"
done

for file in "$patches/"*.patch; do
    [ -f "$file" ] || continue
    grep -Fxq -- "${file##*/}" "$patches/series" || fail "patches/${file##*/} is not listed in patches/series"
done

patch_tree() {
    while read -r name version digest; do
        [ -n "$name" ] || continue
        case $1 in
            "$name-$version"-*.patch) printf '%s\n' "$name"; return ;;
        esac
    done <<EOF_CRATES
$crates
EOF_CRATES
    return 1
}

while IFS= read -r entry || [ -n "$entry" ]; do
    case $entry in
        '') continue ;;
        */*) fail "invalid patches/series entry: $entry" ;;
    esac
    tree=$(patch_tree "$entry") || fail "invalid patches/series entry: $entry"
    [ -f "$patches/$entry" ] || fail "patches/series lists a missing patch: $entry"
    patch -d "$scratch/replay/$tree" -p3 --fuzz=0 --batch --forward --quiet \
        --no-backup-if-mismatch --reject-file=- <"$patches/$entry" || fail "could not apply patches/$entry with fuzz=0"
done <"$patches/series"

# Diffz adds this file for its Bazel build; crates.io does not ship it.
local_build=$here/vendor/gpui_platform_linux/BUILD.bazel
replay_build=$scratch/replay/gpui_platform_linux/BUILD.bazel
if [ -f "$local_build" ] && [ ! -L "$local_build" ] && [ ! -e "$replay_build" ] && [ ! -L "$replay_build" ]; then
    cp "$local_build" "$replay_build"
fi

status=0
for replay in "$scratch/replay/"*; do
    tree=${replay##*/}
    [ -d "$here/vendor/$tree" ] || fail "missing vendor/$tree"
    if git --no-pager diff --no-index --no-ext-diff --no-textconv --no-color --no-renames \
        -- "$replay" "$here/vendor/$tree"; then
        printf 'vendor/%s matches the replay\n' "$tree"
    else
        [ "$?" -eq 1 ] || fail "could not compare vendor/$tree with the replay"
        printf 'verify-vendor-replay: vendor/%s differs from the replay\n' "$tree" >&2
        status=1
    fi
done
exit "$status"
