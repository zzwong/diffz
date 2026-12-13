#!/bin/sh
set -eu

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

if [ "${DIFFZ_DISPOSABLE_INSTALL_TEST_CONTAINER:-}" != 1 ] || [ ! -f /install.sh ]; then
    fail 'Run only in a disposable install test container with /install.sh mounted.'
fi

fake_os_release() {
    # Leave the image's /usr/lib/os-release alone if /etc/os-release is a symlink.
    rm -f /etc/os-release
    printf '%s\n' "$@" > /etc/os-release
}

assert_absent() {
    for path do
        [ ! -e "$path" ] && [ ! -L "$path" ] || fail "Unexpected install path: $path"
    done
}

check_preview() {
    preview=$(sh -s -- --dry-run < /install.sh 2>&1) || fail "$preview"
    printf '%s\n' "$preview"
    printf '%s\n' "$preview" | grep -Eqx "$1" || fail "Expected a release filename matching $1."
}

check_portable_preview() {
    check_preview 'diffz-[0-9.]+-linux-x86_64\.tar\.gz'
    if [ "$#" -gt 0 ]; then
        printf '%s\n' "$preview" | grep -Fqi "$1" || fail "Expected a fallback reason containing $1."
    fi
    if printf '%s\n' "$preview" | grep -Eq '^(sudo )?(apt-get|dnf5?|pacman)([[:space:]]|$)'; then
        fail 'Portable install preview must not invoke a package manager.'
    fi
}

check_downgrade() {
    output=$(sh -s -- --version 0.4.1 < /install.sh 2>&1) || fail "$output"
    printf '%s\n' "$output" | grep -F 'Requested downgrade to diffz 0.4.1.' || fail "$output"
    installed=$(/usr/bin/diffz --version)
    printf '%s\n' "$installed"
    [ "$installed" = 'diffz 0.4.1' ] || fail "Expected diffz 0.4.1 after downgrade, got $installed."
}

check_glibc_failure() {
    # The DEB supplies the runtime dependencies, but the system glibc is too old.
    data=$HOME/diffz-user-data
    bin=$HOME/diffz-user-bin
    assert_absent "$data" "$bin"
    if output=$(XDG_DATA_HOME="$data" XDG_BIN_HOME="$bin" sh -s -- --user < /install.sh 2>&1); then
        fail "Expected --user to fail on $ID $VERSION_ID: $output"
    fi
    printf '%s\n' "$output" | grep -F 'GLIBC_2.43' || fail "$output"
    printf '%s\n' "$output" | grep -F 'glibc 2.43' || fail "$output"
    printf '%s\n' "$output" | grep -F 'without --user' | grep -F ".${ID}${VERSION_ID}_amd64.deb" || fail "$output"
    assert_absent "$data" "$bin"
}

check_fedora_user_install() {
    # The tarball uses the Fedora runtime libraries installed with the RPM.
    useradd -m tester
    # Expand these paths in the nonroot shell, not in the setup shell.
    # shellcheck disable=SC2016
    HOME=/home/tester chroot --userspec=tester / sh -ec '
        test "$(id -u)" != 0
        apps=$HOME/dotfiles/applications
        data=$HOME/.local/share
        bin=$HOME/.local/bin
        entry=io.github.zzwong.Diffz.desktop
        mkdir -p "$apps" "$data"
        ln -s "$apps" "$data/applications"
        sh -s -- --user < /install.sh
        test -L "$data/applications"
        test -f "$apps/$entry"
        test -x "$bin/diffz"
        "$bin/diffz" --version

        target=$HOME/desktop-target
        printf "%s\n" "Keep this file unchanged." > "$target"
        before=$(sha256sum "$target")
        rm "$apps/$entry"
        ln -s "$target" "$apps/$entry"
        if output=$(sh -s -- --user < /install.sh 2>&1); then
            printf "%s\n" "$output" "Expected --user to reject a symlinked desktop file." >&2
            exit 1
        fi
        printf "%s\n" "$output" | grep -Ei "symbolic link|symlink"
        test -L "$apps/$entry"
        test "$(sha256sum "$target")" = "$before"
    '
}

# shellcheck source=/dev/null
. /etc/os-release
case "$ID" in
    debian|ubuntu)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        apt-get install -y --no-install-recommends ca-certificates curl ;;
    arch) pacman -Syu --noconfirm ;;
esac
sh < /install.sh
case "$ID" in
    fedora) rpm -q diffz ;;
    debian|ubuntu) dpkg-query -W -f='${Status}\n' diffz | grep -x 'install ok installed' ;;
    arch) pacman -Q diffz ;;
esac
test -x /usr/bin/diffz
/usr/bin/diffz --version

case "$ID:${VERSION_ID:-}" in
    fedora:*)
        check_fedora_user_install
        check_downgrade
        touch /run/ostree-booted
        check_portable_preview ostree
        rm /run/ostree-booted
        fake_os_release ID=unsupported
        check_portable_preview
        assert_absent "$HOME/.local/bin/diffz" ;;
    debian:12|debian:13)
        check_glibc_failure
        if [ "$VERSION_ID" = 13 ]; then check_downgrade; fi
        fake_os_release ID=debian-derivative ID_LIKE=debian "VERSION_CODENAME=$VERSION_CODENAME"
        check_preview "diffz_[0-9].*\.debian${VERSION_ID}_amd64\.deb" ;;
    ubuntu:24.04)
        check_glibc_failure
        fake_os_release ID=linuxmint VERSION_ID=22 'ID_LIKE="ubuntu debian"' VERSION_CODENAME=wilma UBUNTU_CODENAME=noble
        check_preview 'diffz_[0-9].*\.ubuntu24\.04_amd64\.deb' ;;
    ubuntu:26.04)
        fake_os_release ID=ubuntu-derivative 'ID_LIKE="ubuntu debian"' UBUNTU_CODENAME=resolute
        check_preview 'diffz_[0-9].*\.ubuntu26\.04_amd64\.deb' ;;
    arch:*)
        check_downgrade
        fake_os_release ID=steamos ID_LIKE=arch
        check_portable_preview SteamOS ;;
esac
