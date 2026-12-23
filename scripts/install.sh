#!/bin/sh

# Keep the entry point last so an interrupted download cannot run a partial installer.
main() {
    set -eu
    exec >&2
    releases=https://github.com/zzwong/diffz/releases
    build_guide=https://github.com/zzwong/diffz/blob/main/docs/install.md#build-from-source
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
            '  --dry-run    Download only SHA256SUMS and show commands (DIFFZ_DRY_RUN=1).' \
            '  -h, --help   Show this help.'
    }

    while [ "$#" -gt 0 ]; do
        case $1 in
            --user) user=1 ;;
            --dry-run) dry=1 ;;
            --version)
                [ -n "${2:-}" ] || die 'Give a version, for example --version 0.4.2.'
                version=$2
                shift ;;
            -h|--help) usage; exit 0 ;;
            *) die "Unknown option: $1. See --help." ;;
        esac
        shift
    done
    case $user:$dry in
        [01]:[01]) ;;
        *) die 'Set DIFFZ_USER and DIFFZ_DRY_RUN to 0 or 1.' ;;
    esac
    case $version in v?*) version=${version#v} ;; esac
    case $version in
        '') base=$releases/latest/download ;;
        *[!0-9.]*|.*|*.|*..*|*.*.*.*) die 'Use a version such as 0.4.2.' ;;
        *.*.*) base=$releases/download/v$version ;;
        *) die 'Use a version such as 0.4.2.' ;;
    esac

    linux_package() {
        if [ -e /run/ostree-booted ]; then
            reason='This is an image-based ostree system.'
            return
        fi
        os_release=/etc/os-release
        if [ ! -r "$os_release" ]; then os_release=/usr/lib/os-release; fi
        [ -r "$os_release" ] || return 0
        ID='' ID_LIKE='' VERSION_ID='' UBUNTU_CODENAME='' VERSION_CODENAME=''
        # shellcheck source=/dev/null
        . "$os_release"
        if [ "$ID" = steamos ]; then
            reason='SteamOS uses a read-only system image.'
            return
        fi

        # A derivative's own VERSION_ID does not identify its base distribution.
        deb=''
        case "$ID $ID_LIKE " in
            'fedora '*) manager=dnf; suffix=.fc$VERSION_ID.x86_64.rpm ;;
            'debian '*|'ubuntu '*) deb=$ID$VERSION_ID ;;
            'arch '*|*' arch '*) manager=pacman; suffix=-x86_64.pkg.tar.zst ;;
            *' ubuntu '*)
                case $UBUNTU_CODENAME in
                    noble) deb=ubuntu24.04 ;;
                    resolute) deb=ubuntu26.04 ;;
                esac ;;
            *' debian '*)
                case $VERSION_CODENAME in
                    bookworm) deb=debian12 ;;
                    trixie) deb=debian13 ;;
                esac ;;
        esac
        if [ -n "$deb" ]; then manager=apt-get; suffix=.${deb}_amd64.deb; fi
        if [ -n "$manager" ] && ! command -v "$manager" >/dev/null; then
            reason="Could not find $manager."
            manager=''
        fi
    }

    platform=$(uname -s)-$(uname -m)
    manager='' reason=''
    if [ "$platform" = Darwin-x86_64 ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then
        platform=Darwin-arm64
    fi
    case $platform in
        Linux-x86_64) portable=-linux-x86_64.tar.gz; linux_package ;;
        Darwin-arm64)
            macos=$(sw_vers -productVersion)
            [ "${macos%%.*}" -ge 15 ] || die 'Update to macOS 15 or newer to install diffz.'
            portable=-macos-arm64.dmg ;;
        *) die "No build for $platform. See $releases or build from source: $build_guide" ;;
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
            set -- curl -qfsSL --proto '=https' --tlsv1.2 -o "$file" "$base/$file"
        elif command -v wget >/dev/null; then
            # A private HOME confines wget's HSTS file. Use proxy variables instead of ~/.wgetrc.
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
        package='' fallback=''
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
                    [ -z "$package" ] || die "Ambiguous package in SHA256SUMS. Check $releases."
                    package=$name
                    expected=$sum ;;
            esac
        done < SHA256SUMS
        # Keep the package name for --user recovery advice, but never install it implicitly.
        if [ -n "$package" ] && [ "$user" = 0 ]; then
            asset=$package
        else
            [ -n "$fallback" ] || die "No matching entry in SHA256SUMS. Check $releases."
            asset=$fallback
            expected=$fallback_sum
            manager=''
            if [ "$platform" = Linux-x86_64 ]; then
                if [ "$user" = 0 ] || [ -n "$reason" ]; then
                    printf '%s Using the portable user install.\n' "${reason:-No package matches this system.}"
                fi
                if [ "$(id -u)" = 0 ]; then printf 'Running as root. The user install uses %s.\n' "$HOME"; fi
            fi
        fi
        case $expected in *[!0-9a-f]*) die "Invalid checksum. Check $releases." ;; esac
        [ "${#expected}" = 64 ] || die "Invalid checksum. Check $releases."
        # A new latest release can appear between the two requests.
        release=${asset#diffz?}
        release=${release%%-*}
        base=$releases/download/v$release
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

    # DNF and pacman accept older local packages without asking for an explicit downgrade.
    is_downgrade() {
        case $manager in
            dnf)
                current=$(rpm -q --qf '%{EPOCHNUM}:%{VERSION}-%{RELEASE}' diffz 2>/dev/null) || return 1
                target=${asset#diffz-}
                target=0:${target%.x86_64.rpm}
                # RPM compares epoch, version and release. Keep macro syntax out of its operands.
                case $current$target in *[!a-zA-Z0-9.:_+~^-]*) die 'Check the installed diffz RPM version.' ;; esac
                newer=$(rpm --eval "%{expr:v\"$current\" > v\"$target\"}") || die 'Check the installed diffz RPM version.'
                [ "$newer" = 1 ] ;;
            apt-get)
                current=$(dpkg-query -W -f='${db:Status-Status} ${Version}' diffz 2>/dev/null) || return 1
                case $current in 'installed '*) current=${current#installed } ;; *) return 1 ;; esac
                # Release filenames substitute a dot for Debian's revision separator.
                target=${asset#diffz_}
                dpkg --compare-versions "$current" gt "${target%"$suffix"}~$deb" ;;
            pacman)
                current=$(pacman -Q diffz 2>/dev/null) || return 1
                target=${asset#diffz-}
                order=$(vercmp "${current#diffz }" "${target%"$suffix"}") || die 'Check that vercmp is installed and retry.'
                [ "$order" -gt 0 ] ;;
        esac
    }

    install_package() {
        hint='Check your package manager and permissions, then retry.'
        case $manager in
            dnf) set -- dnf install -y --setopt=install_weak_deps=False ;;
            apt-get)
                set -- apt-get install -y --no-install-recommends
                hint='Refresh package lists with sudo apt-get update and retry.' ;;
            pacman) set -- pacman -U --noconfirm ;;
        esac
        if is_downgrade; then
            [ -n "$version" ] || die "A newer package is installed. Use --version $release to downgrade."
            printf 'Requested downgrade to diffz %s.\n' "$version"
            if [ "$manager" = apt-get ]; then set -- "$@" --allow-downgrades; fi
        fi
        if [ "$(id -u)" != 0 ]; then set -- sudo "$@"; fi
        run "$@" "./$asset" || die "$hint"
    }

    # Check every destination before the first write. Directory links are intentional.
    check_share_paths() {
        for source in "$1"/*; do
            dest=$data/${source#unpack/usr/share/}
            if [ -d "$source" ]; then
                check_share_paths "$source"
            elif [ -L "$dest" ]; then
                die "Move the symbolic link at $dest and retry."
            fi
        done
    }

    install_portable() {
        bin=${XDG_BIN_HOME:-$HOME/.local/bin}
        data=${XDG_DATA_HOME:-$HOME/.local/share}
        case $bin in /*) ;; *) die 'Use an absolute path for XDG_BIN_HOME.' ;; esac
        case $data in /*) ;; *) die 'Use an absolute path for XDG_DATA_HOME.' ;; esac
        # The archive's ./ entry must not change the private directory's permissions.
        run mkdir unpack
        run tar -xzf "$asset" -C unpack || die 'Check tar and available disk space, then retry.'
        run ./unpack/usr/bin/diffz --version || {
            if [ "$?" = 126 ]; then die 'Set TMPDIR to a directory that allows execution and retry.'; fi
            hint="Build from source: $build_guide"
            if [ -n "$package" ]; then
                hint="Run the installer without --user (unset DIFFZ_USER) to install $package."
            fi
            die "The portable build needs glibc 2.43 or newer and compatible system libraries. Check with ldd --version.
$hint"
        }
        if [ "$dry" = 0 ]; then check_share_paths unpack/usr/share; fi
        run mkdir -p "$bin" "$data" || die "Check write access to $bin and $data."
        # Recursive cp can reject linked directories. Pass the same loop to the preview.
        # shellcheck disable=SC2016
        run sh -ec '
            copy_tree() {
                mkdir -p "$2"
                for path in "$1"/*; do
                    if [ -d "$path" ]; then
                        copy_tree "$path" "$2/${path##*/}"
                    else
                        cp "$path" "$2/"
                    fi
                done
            }
            copy_tree unpack/usr/share "$1"
        ' sh "$data" || die "Check write access to $data."
        run mv -f unpack/usr/bin/diffz "$bin/" || die "Check write access to $bin."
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
        parent=$apps
        if [ ! -d "$apps" ]; then parent=$HOME; fi
    fi
    case $parent in /*) ;; *) die 'Use an absolute path for TMPDIR and HOME.' ;; esac
    tmp=$(mktemp -d "$parent/.diffz.XXXXXXXX") || die "Check write access and space in $parent."
    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM
    if [ "$dry" = 1 ]; then show cd "$tmp"; fi
    cd "$tmp"
    download SHA256SUMS
    select_asset
    if [ -n "$manager" ] && [ "$dry" = 0 ] && [ "$(id -u)" != 0 ] && ! command -v sudo >/dev/null; then
        die 'Install sudo or run the package install as root.'
    fi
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
