# Linux

Launch Diffz inside a graphical session with a Vulkan driver appropriate for
your GPU. The desktop backend supports Wayland and X11. Build commands below
run from the repository root.

## Release installer and packages

The [release installer](../README.md#installing) verifies the download against
`SHA256SUMS` before installing the latest release:

- On x86_64 Linux, it uses `dnf` for Fedora, `apt-get` for Debian and Ubuntu,
  and `pacman` for Arch Linux and derivatives such as Omarchy. It uses `sudo`
  unless you are root. Debian and Ubuntu derivatives such as Linux Mint get the
  DEB for their base release when the installer recognizes its codename.
- On OSTree systems and SteamOS, with `--user`, or when no package or package
  manager matches, it installs the portable archive without `sudo`. It runs
  `diffz --version` before copying files to `~/.local/bin` and `~/.local/share`
  (or `XDG_BIN_HOME` and `XDG_DATA_HOME`). Put the bin directory on your
  desktop session's `PATH` so the launcher can find `diffz`.

The Linux portable archive is built on Fedora 44 for **current distributions
with glibc 2.43 or newer** and compatible runtime libraries. Check your system
with `ldd --version`. On Debian 12, Debian 13, and Ubuntu 24.04, run the
installer without `--user` to get the matching DEB. If no package matches your
system, [build from source](#build-from-source).

For manual downloads, get the matching asset and the combined `SHA256SUMS` file
from the [GitHub Releases page](https://github.com/zzwong/diffz/releases). Each
release includes an x86_64 RPM, an x86_64 portable `.tar.gz` archive, an x86_64
Arch Linux package, and distro-specific `amd64` DEBs for Debian 12, Debian 13,
Ubuntu 24.04 LTS, and Ubuntu 26.04 LTS. Verify the downloaded file before
installing or unpacking it:

```sh
sha256sum -c --ignore-missing SHA256SUMS
```

`--ignore-missing` checks the matching local asset without requiring every
release asset to be downloaded. See [Installing diffz](install.md) for
installer flags (`--dry-run`, `--version`, `--user`) and uninstall steps.

## Build from source

Install Rust through [rustup](https://rustup.rs); the repository's
`rust-toolchain.toml` selects the toolchain. Install the native dependencies
for your distribution, then build and open a patch:

```sh
cargo build --locked --release -p diffz
./target/release/diffz change.patch
```

### Fedora

```sh
sudo dnf install gcc gcc-c++ cmake pkgconf-pkg-config fontconfig-devel wayland-devel \
  libxkbcommon-devel libxkbcommon-x11-devel libX11-devel libXcursor-devel \
  libXi-devel libxcb-devel openssl-devel libzstd-devel vulkan-loader-devel \
  mesa-vulkan-drivers fontconfig dejavu-sans-mono-fonts
```

To create an RPM and portable tarball from the release binary:

```sh
sudo dnf install rpm-build desktop-file-utils appstream
bash scripts/stage-linux.sh
bash scripts/package-linux-rpm.sh
bash scripts/package-linux-tarball.sh
(cd dist && sha256sum *.rpm *.tar.gz > SHA256SUMS)
sudo dnf install ./dist/diffz-*.rpm
```

Packages and the checksum manifest are written to `dist/`. Verify each
downloaded or copied package with `sha256sum -c --ignore-missing SHA256SUMS`
from that directory.

The release workflow builds Fedora 44 x86_64 packages, then installs the
checksummed RPM in a separate, fresh Fedora 44 container. DNF resolves the
RPM's required dependencies with weak dependencies disabled; no build tools
or extra runtime libraries are installed by the smoke job. The RPM explicitly
requires matching-architecture `vulkan-loader` and `libwayland-client` because
these libraries are loaded dynamically, outside automatic ELF dependencies.
The gate checks those requirements in the built RPM before installation, then
checks linked libraries, `--version`, `--help`, patch inspection, and the installed
desktop entry, AppStream metadata, icon, license, and third-party notices.
A failed smoke job blocks [release publication](releasing.md). This is
headless installation coverage; GPU rendering and live Wayland/X11 behavior
still need separate desktop validation.

These runtime libraries do not supply a GPU driver. Desktop use still needs a
working Vulkan driver appropriate for your GPU: use `mesa-vulkan-drivers` for
supported Mesa GPUs, or keep your GPU vendor's driver. Do not replace a working
vendor driver just to install Diffz. The renderer can try EGL/OpenGL when
Vulkan cannot drive the surface, but that opportunistic fallback is not
separately qualified by this packaging gate and is not a substitute for the
documented Vulkan setup. EGL is not required for the Vulkan path.

Pull requests that change Fedora build or packaging inputs run these same
build and smoke jobs. They upload workflow artifacts for inspection, skip the
other release platforms, and cannot publish a release. The release helper requires a
successful Linux tag build and a verified macOS package.

The smoke helper is intended for a disposable Fedora container: it installs
the RPM into the running system. Its regression tests use mocked package
commands and do not install packages or compile Diffz:

```sh
python3 scripts/tests/test_smoke_linux_rpm.py -v
```

### Debian and Ubuntu

Debian and Ubuntu use the same application code and `.deb` packaging helper.
Build a package **on the distribution release where it will be installed**:
sharing the format does not guarantee compatibility between library versions.
In particular, do not repackage the Fedora binary or assume a Debian 13 build
will run on Debian 12 or Ubuntu 24.04.

The Debian packaging workflow targets Debian 12, Debian 13, Ubuntu 24.04 LTS,
and Ubuntu 26.04 LTS on `amd64` (Intel/AMD 64-bit). It builds separately in each
distribution, validates desktop metadata, and installs the result in a fresh
container with only declared runtime dependencies. The headless smoke tests
cover `--version`, `--help`, and patch inspection, not GPU rendering or a live
Wayland/X11 session. Check the workflow result before relying on an artifact.
Pull requests build only Debian 12 and Ubuntu 26.04; pushes to `main`, release
tags, and manual runs build all four.

#### Native build cache identity

The package workflow restores Cargo dependency artifacts only after preparing
the distribution's builder. It pulls the selected base image, records its
resolved image ID, installs native packages and the pinned Rust toolchain, and
runs `scripts/debian-build-environment.py` inside that container. The helper
hashes the image ID, installed package names/versions/architectures, the actual
Rust/C/C++ compiler and linker executables and their version output, and the C
compiler's target. It resolves Rust binaries through `rustup which`, so a
rustup proxy is not mistaken for the selected compiler.

This digest is part of both the exact and fallback Cargo cache prefixes. A
changed native package, base image or compiler creates a different namespace;
an unchanged native environment can still reuse dependencies across commits.
The existing Cargo action separately keys Rust/Cargo configuration and source
dependency inputs. The build runs in the same prepared container, with no
second package installation between fingerprinting and compilation. Missing
tools, failed probes or an unsaved identity receipt fail preparation before
any compiled-artifact restore.

Pull requests and pushes to `main` keep their existing cache restore/save
policy. Release tags and manual runs remain cold and still collect the native
identity. Each distribution uploads a separate `native-build-environment`
artifact containing the digest and its allowlisted inputs, including after a
later build failure. It contains no environment-variable dump. The workflow
removes only its own temporary builder container and keeps the independent
installation smoke test in a fresh container from the resolved base image.

These are observed build inputs, not a fully immutable builder image: apt
repositories can select newer packages on the next run. Package versions and
compiler hashes do not attest to arbitrary manual changes inside a container.
Keep native setup before the identity step; a future immutable builder image
must include the native packages and Rust toolchain, rather than installing
unversioned packages after its digest has been selected. Cache transfer cost,
cross-host reuse and desktop rendering still need their own measurements.

Compare two saved receipts without probing the current host or touching caches:

```sh
python3 scripts/debian-build-environment.py --compare before.json after.json
```

The JSON report validates complete schema-v1 container or schema-v2 hosted
receipts, verifies both digests, and lists changed package versions,
added/removed packages, compiler identities and environment fields separately.
A package-list reorder is reported explicitly even when versions are unchanged.
`same_identity` reports digest equality, not whether two environments are safely
interchangeable. A valid comparison exits zero even when identities differ;
missing, malformed or tampered receipts fail. Do not remove cache-key inputs just
because the compiler section is unchanged: native headers and libraries can
change independently. Receipt authenticity is not established by a matching
self-contained digest.

The identity and container lifecycle regression fixtures run without Rust,
Docker or package installation:

```sh
python3 scripts/tests/test_debian_build_environment.py -v
```

The cache prefix behavior follows the pinned
[Swatinem action's key construction](https://github.com/Swatinem/rust-cache/blob/6323deb102c322ba6fcbdcafc7e3dddab59af2b6/src/config.ts).

#### Build and package locally

Install the native build dependencies, then use the pinned rustup toolchain:

```sh
sudo apt-get update
sudo apt-get install build-essential clang cmake pkg-config python3 \
  ca-certificates curl git fontconfig fonts-dejavu-core libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libx11-xcb-dev \
  libxcursor-dev libxi-dev libxcb1-dev libssl-dev libzstd-dev libvulkan-dev
cargo build --locked --release -p diffz
```

To create and install a package from that release binary:

```sh
sudo apt-get install dpkg-dev binutils desktop-file-utils appstream
bash scripts/stage-linux.sh
desktop-file-validate dist/linux-root/usr/share/applications/io.github.zzwong.Diffz.desktop
appstreamcli validate --no-net dist/linux-root/usr/share/metainfo/io.github.zzwong.Diffz.metainfo.xml
bash scripts/package-linux-deb.sh
(cd dist && sha256sum ./*.deb > SHA256SUMS)
sudo apt install ./dist/diffz_0.3.1-1_amd64.deb
```

Use the actual filename printed by the helper if the version or architecture
differs. Building the package does not need root. It includes the executable,
desktop entry, scalable icon, AppStream metadata, license, and package changelog.
APT installs dependencies automatically; installing the binary alone does not.

For a published release, download the `.deb` for your exact distribution and
`amd64` architecture together with the combined `SHA256SUMS` file as described
under [Release installer and packages](#release-installer-and-packages).
Standalone workflow artifacts are build outputs, not public release downloads.

The helper derives linked-library requirements with `dpkg-shlibdeps`, including
minimum ABI versions and distribution-specific names such as `libssl3t64`.
The package also declares libraries loaded dynamically by the desktop backend.
A working Vulkan GPU driver is still required: use `mesa-vulkan-drivers` for
supported Mesa GPUs, or your GPU vendor's driver. Do not replace a working
vendor driver just to install Diffz. Git, `gh`, and `glab` are optional and
needed only for their corresponding review sources.

`DIFFZ_DIST` selects the output directory; `DIFFZ_STAGE` selects an existing
staged tree (default `$DIFFZ_DIST/linux-root`). `DIFFZ_VERSION` overrides the
upstream version, and `DIFFZ_DEB_REVISION` defaults to `1`; CI uses revisions
such as `1~debian13`. SemVer prereleases are mapped from `-rc` to Debian's
`~rc` ordering. Set `SOURCE_DATE_EPOCH` to make package timestamps repeatable.

The helper accepts native `amd64` and `arm64` ELF binaries and rejects a
mismatched architecture rather than relabeling it. Native ARM64 builds are not
covered by this CI matrix; ARM64 and other distribution releases need their
own build and desktop verification before being advertised as supported.

Run the packaging regression tests without compiling GPUI:

```sh
python3 scripts/tests/test_package_linux_deb.py
```

These tests compile a tiny ELF fixture and use the real Debian packaging tools;
they do not establish that the Diffz desktop binary builds or renders correctly.

## Arch Linux and Omarchy

Build a package as your normal user:

```sh
sudo pacman -S --needed base-devel rust
bash scripts/package-arch.sh --syncdeps
sudo pacman -U target/arch-package/diffz-0.3.1-1-x86_64.pkg.tar.zst
```

The helper exports a pinned source snapshot from the local Git checkout,
verifies its checksum, and invokes makepkg. Prepared sources and packages
are written to `target/arch-package/`. Cargo also populates its cache;
`--syncdeps` installs missing dependencies with pacman. The recipe uses
Arch's packaged Rust compiler and declares build and runtime dependencies.
The release workflow builds the package with `--nocheck` because tests run
in the CI workflow; a local makepkg build still runs the recipe's `check()`.

For a clean chroot build with Arch devtools:

```sh
sudo pacman -S --needed devtools
bash scripts/package-arch.sh --prepare-only
cd target/arch-package
extra-x86_64-build
```

The package installs the executable, desktop entry, scalable icon, AppStream
metadata and MIT license. For a new package version, update `_commit`,
`sha256sums`, and `pkgver`/`pkgrel` in `packaging/arch/PKGBUILD` together.
CI rejects mismatched release tags and application changes absent from the
pinned source.

To run a development build beside the installed package, with its own state
directory and launcher, see `make run` and `make install-dev` in
[CONTRIBUTING.md](../CONTRIBUTING.md#development-builds-beside-an-installed-release).

## Desktop use

Launch Diffz from the application menu or open a patch with `diffz change.patch`.
Git, GitHub CLI and GitLab CLI enable their corresponding review sources.

### Code fonts

On Linux, Diffz resolves the system's `monospace` alias with Fontconfig at
startup and passes the concrete family name to GPUI. It does not assume that
`DejaVu Sans Mono` is installed, and it does not use GPUI's proportional UI-font
fallback for code. The same resolver is used by `--probe`.

Use `--font "Noto Sans Mono"` to prefer an installed code font. Missing or
proportional choices fall back to the system monospace font; substitutions
are reported on stderr. If no fixed-width font is available, desktop startup
fails with an installation hint instead of silently displaying proportional
code. macOS font selection is unchanged. Headless `--inspect`, `--help`,
`--version`, and `--doctor` do not require Fontconfig.

RPM and DEB packages require Fontconfig and a DejaVu monospace fallback. The
Arch recipe already requires `fontconfig` and `ttf-dejavu`. Source builds and
portable archives need these runtime dependencies installed separately.

To diagnose an older build, check what is actually installed:

```sh
fc-list --format '%{family}\n' | grep -F 'DejaVu Sans Mono'
fc-match --format '%{family[0]} | spacing=%{spacing}\n' monospace
# Temporary override for an older binary:
diffz --font "$(fc-match --format '%{family[0]}' monospace)" change.patch
```

To run the resolver regressions without building GPUI (requires `rustc`,
Python, Fontconfig, DejaVu Sans and Liberation Mono):

```sh
rustc --edition=2021 --test crates/app/src/code_font.rs -o /tmp/diffz-font-tests
/tmp/diffz-font-tests
python3 scripts/tests/test_code_font.py -v
```

The integration tests compile the production resolver and use temporary,
isolated font databases, including a system with no DejaVu Sans Mono. They
never change your desktop's font configuration. GPU text rendering and
Wayland/X11 still require desktop validation.

Omarchy colors are opt-in. Choose **Omarchy current theme** in the theme
picker or launch with `diffz --theme current change.patch`. The choice persists
and palette changes reload while the app is running. See [Themes](themes.md)
for palette paths, format and color mapping.
