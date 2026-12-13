#!/bin/sh

# Keep the entry point last so an interrupted download cannot run a partial installer.
main() {
    set -eu
    exec >&2
    releases=https://github.com/zzwong/diffz/releases
    version=${DIFFZ_VERSION:-}
    user=${DIFFZ_USER:-0}
    dry=${DIFFZ_DRY_RUN:-0}

    die() {
        printf 'diffz: %s\n' "$1"
        exit 1
    }

    usage() {
        printf '%s\n' 'Usage: sh install.sh [--user] [--version V] [--dry-run] [--help]' \
            '  --user       Install in your home directory (DIFFZ_USER=1).' \
            '  --version V  Choose a release such as 0.4.2 (DIFFZ_VERSION=V).' \
            '  --dry-run    Download only SHA256SUMS and show commands (DIFFZ_DRY_RUN=1).'
    }

    while [ "$#" -gt 0 ]; do
        case $1 in
            --user) user=1 ;;
            --dry-run) dry=1 ;;
            --version)
                [ -n "${2:-}" ] || die 'Give a version, for example --version 0.4.2.'
                version=$2
                shift ;;
            --help) usage; exit 0 ;;
            *) die "Unknown option: $1. See --help." ;;
        esac
        shift
    done
    case $user:$dry in
        [01]:[01]) ;;
        *) die 'Set DIFFZ_USER and DIFFZ_DRY_RUN to 0 or 1.' ;;
    esac
    case $version in
        '') base=$releases/latest/download ;;
        *[!0-9.]*|.*|*.|*..*|*.*.*.*) die 'Use a version such as 0.4.2.' ;;
        *.*.*) base=$releases/download/v$version ;;
        *) die 'Use a version such as 0.4.2.' ;;
    esac

    linux_package() {
        [ "$user" = 0 ] && [ -r /etc/os-release ] || return 0
        ID='' ID_LIKE='' VERSION_ID=''
        # shellcheck source=/dev/null
        . /etc/os-release
        case "$ID $ID_LIKE " in
            'fedora '*) manager=dnf; suffix=.fc$VERSION_ID.x86_64.rpm ;;
            'debian '*|'ubuntu '*) manager=apt-get; suffix=.$ID${VERSION_ID}_amd64.deb ;;
            'arch '*|*' arch '*) manager=pacman; suffix=-x86_64.pkg.tar.zst ;;
        esac
        if [ -n "$manager" ] && ! command -v "$manager" >/dev/null; then
            manager=''
        fi
    }

    platform=$(uname -s)-$(uname -m)
    manager=''
    case $platform in
        Linux-x86_64) portable=-linux-x86_64.tar.gz; linux_package ;;
        Darwin-arm64) portable=-macos-arm64.dmg ;;
        *) die "No build for $platform. See $releases or build from source: https://github.com/zzwong/diffz#build-from-source" ;;
    esac

    # Quote paths for both the preview and the PATH hint, never for evaluation.
    quote() {
        case $1 in
            *[!a-zA-Z0-9_./:=+-]*)
                word=$1
                printf "'"
                while [ "${word#*\'}" != "$word" ]; do
                    printf "%s" "${word%%\'*}'\\''"
                    word=${word#*\'}
                done
                printf "%s'" "$word" ;;
            *) printf '%s' "$1" ;;
        esac
    }

    show() {
        quote "$1"
        shift
        for arg do printf ' '; quote "$arg"; done
        printf '\n'
    }

    run() {
        if [ "$dry" = 1 ]; then show "$@"; else "$@"; fi
    }

    download() {
        file=$1
        if command -v curl >/dev/null; then
            set -- curl -qfsSL -o "$file" "$base/$file"
        elif command -v wget >/dev/null; then
            # Keep wget's HSTS file private without requiring GNU-only options.
            set -- env HOME="$tmp" wget -q -O "$file" "$base/$file"
        else
            die 'Install curl or wget and try again.'
        fi
        if [ "$dry" = 1 ]; then show "$@"; fi
        if [ "$dry" = 0 ] || [ "$file" = SHA256SUMS ]; then
            "$@" || die "Could not download $file. Check the release at $releases and retry."
        fi
    }

    select_asset() {
        asset='' fallback=''
        while read -r sum name || [ -n "$name" ]; do
            case $name in
                *[!a-zA-Z0-9._-]*) continue ;;
                diffz-[0-9]*|diffz_[0-9]*) ;;
                *) continue ;;
            esac
            release=${name#diffz?}
            release=${release%%-*}
            [ -z "$version" ] || [ "$version" = "$release" ] || continue
            case $name in
                "diffz-$release$portable")
                    [ -z "$fallback" ] || die "Ambiguous archive in SHA256SUMS. Check $releases."
                    fallback=$name
                    fallback_sum=$sum ;;
                "diffz-$release-"[0-9]*"${suffix:-}"|"diffz_$release-"[0-9]*"${suffix:-}")
                    [ -n "$manager" ] || continue
                    [ -z "$asset" ] || die "Ambiguous package in SHA256SUMS. Check $releases."
                    asset=$name
                    expected=$sum ;;
            esac
        done < SHA256SUMS
        if [ -z "$asset" ]; then
            [ -n "$fallback" ] || die "No matching entry in SHA256SUMS. Check $releases."
            asset=$fallback
            expected=$fallback_sum
            manager=''
        fi
        case $expected in *[!0-9a-f]*) die "Invalid checksum. Check $releases." ;; esac
        [ "${#expected}" = 64 ] || die "Invalid checksum. Check $releases."
        printf '%s\nSHA256: %s\n' "$asset" "$expected"
    }

    verify() {
        if command -v sha256sum >/dev/null; then
            set -- sha256sum "$asset"
        elif command -v shasum >/dev/null; then
            set -- shasum -a 256 "$asset"
        else
            die 'Install sha256sum or shasum and try again.'
        fi
        if [ "$dry" = 1 ]; then show "$@"; return; fi
        actual=$("$@") || die 'Could not read the download. Check disk space and retry.'
        [ "${actual%% *}" = "$expected" ] || die "Checksum mismatch for $asset. Retry or check $releases."
    }

    install_package() {
        case $manager in
            dnf) set -- dnf install -y --setopt=install_weak_deps=False "./$asset" ;;
            apt-get) set -- apt-get install -y --no-install-recommends "./$asset" ;;
            pacman) set -- pacman -U --noconfirm "./$asset" ;;
        esac
        if [ "$(id -u)" != 0 ]; then set -- sudo "$@"; fi
        run "$@" || die 'Check your package manager and permissions, or try --user.'
    }

    # Recursive cp can write through a destination symlink, even with -f.
    check_share_paths() {
        for source in "$1"/*; do
            dest=$data/${source#usr/share/}
            [ ! -L "$dest" ] || die "Move the symbolic link at $dest and retry."
            if [ -d "$source" ]; then check_share_paths "$source"; fi
        done
    }

    install_portable() {
        bin=${XDG_BIN_HOME:-$HOME/.local/bin}
        data=${XDG_DATA_HOME:-$HOME/.local/share}
        case $bin in /*) ;; *) die 'Use an absolute path for XDG_BIN_HOME.' ;; esac
        case $data in /*) ;; *) die 'Use an absolute path for XDG_DATA_HOME.' ;; esac
        run tar -xzf "$asset" || die 'Check tar and available disk space, then retry.'
        if [ "$dry" = 0 ]; then check_share_paths usr/share; fi
        run mkdir -p "$bin" "$data" || die "Check write access to $bin and $data."
        run cp -R usr/share/. "$data/" || die "Check write access to $data."
        run mv -f usr/bin/diffz "$bin/" || die "Check write access to $bin."
        if [ -f "$data/applications/mimeinfo.cache" ] && command -v update-desktop-database >/dev/null; then
            run update-desktop-database "$data/applications" || printf 'Could not refresh the desktop cache.\n'
        fi
        if [ -f "$data/icons/hicolor/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null; then
            run gtk-update-icon-cache -f -t "$data/icons/hicolor" || printf 'Could not refresh the icon cache.\n'
        fi
        case :$PATH: in
            *:"$bin":*) ;;
            *) printf '%s is not on PATH. Add this line to your shell profile:\n' "$bin"
               printf 'export PATH=%s\n' "$(quote "$bin"):\"\$PATH\"" ;;
        esac
    }

    install_mac() {
        app=$apps/Diffz.app
        run mkdir -p "$apps" "$tmp/mount" || die 'Check directory permissions and retry.'
        run hdiutil attach -readonly -nobrowse -mountpoint "$tmp/mount" "$asset" || die "Open the DMG manually from $releases."
        mounted=1
        run ditto "$tmp/mount/Diffz.app" "$tmp/Diffz.app" || die 'Check disk space and retry.'
        run hdiutil detach "$tmp/mount" || die 'Close files on the mounted image and retry.'
        mounted=0
        # Keep the old bundle until the staged copy is ready and the image is detached.
        if [ -e "$app" ] || [ -L "$app" ]; then
            run mv "$app" "$tmp/previous.app" || die "Check write access to $apps or try --user."
        fi
        run mv "$tmp/Diffz.app" "$app" || die "Check write access to $apps or try --user."
        installed=1
        printf 'Start diffz with: open %s\n' "$(quote "$app")"
    }

    cleanup() {
        if [ "$dry" = 0 ] && [ "$mounted" = 1 ]; then
            hdiutil detach "$tmp/mount" || die "Eject $tmp/mount before removing $tmp."
        fi
        if [ "$installed" = 0 ] && { [ -e "$tmp/previous.app" ] || [ -L "$tmp/previous.app" ]; }; then
            if [ -e "$app" ] || ! mv "$tmp/previous.app" "$app"; then
                die "Restore the old app from $tmp/previous.app."
            fi
        fi
        rm -rf "$tmp"
    }

    mounted=0 installed=0
    parent=${TMPDIR:-/tmp}
    if [ "$platform" = Darwin-arm64 ]; then
        apps=/Applications
        if [ "$user" = 1 ] || [ ! -w "$apps" ]; then apps=$HOME/Applications; fi
        # Keep the staged bundle on the destination volume so replacement is a rename.
        if [ "$dry" = 0 ]; then
            parent=$apps
            if [ ! -d "$apps" ]; then parent=$HOME; fi
        fi
    fi
    case $parent in /*) ;; *) die 'Use an absolute path for TMPDIR and HOME.' ;; esac
    tmp=$(mktemp -d "$parent/.diffz.XXXXXXXX") || die "Check write access and space in $parent."
    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM
    if [ "$dry" = 1 ]; then show cd "$tmp"; fi
    cd "$tmp"
    download SHA256SUMS
    select_asset
    download "$asset"
    verify
    if [ -n "$manager" ]; then
        install_package
    elif [ "$platform" = Darwin-arm64 ]; then
        install_mac
    else
        install_portable
    fi
}
{ main "$@"; }
