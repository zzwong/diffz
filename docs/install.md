# Installing diffz

diffz supports x86_64 Linux and Apple Silicon macOS (macOS 15 or newer).
Windows is not supported.

## Release installer

Install the latest release with:

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh
```

[Read the installer first](https://zzwong.github.io/diffz/install.sh). It
downloads `SHA256SUMS` and verifies the release asset before installing it.

- **macOS:** On Apple Silicon running macOS 15 or newer, the installer copies
  `Diffz.app` from the DMG to `/Applications`, or to `~/Applications` when
  you pass `--user` or cannot write to `/Applications`.
- **Linux:** The installer picks a matching native package (`dnf`, `apt-get`,
  or `pacman`) or falls back to the portable archive under `~/.local`. See
  [Linux release installer and packages](linux.md#release-installer-and-packages)
  for per-distribution behaviour, OSTree, SteamOS, `PATH`, and glibc
  requirements.

### Previewing, pinning, and user installs

`--dry-run` downloads only `SHA256SUMS` and prints the chosen asset, URLs,
checksum, and commands without installing anything. `--version` pins a release
and allows a package downgrade. `--user` installs in your home directory
(`~/Applications` on macOS, or `~/.local/bin` and `~/.local/share` on Linux).

Flags and environment variables work the same way. These two previews produce
the same output:

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh -s -- --user --version 0.4.2 --dry-run
curl -fsSL https://zzwong.github.io/diffz/install.sh | DIFFZ_USER=1 DIFFZ_VERSION=0.4.2 DIFFZ_DRY_RUN=1 sh
```

### Limits

`SHA256SUMS` comes from the same release. It detects a corrupted download but
does not protect against a compromised release. The macOS app is ad-hoc signed
and is not Developer ID signed or notarized.

## Manual release downloads

Download release assets and the combined `SHA256SUMS` file from the
[GitHub Releases page](https://github.com/zzwong/diffz/releases).

### macOS DMG

On Apple Silicon with macOS 15 or newer, download the `arm64` DMG and
`SHA256SUMS`. In the directory containing both files, verify the checksum:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
```

Open the DMG and drag `Diffz.app` to Applications. Because the app is ad-hoc
signed and not notarized, remove macOS's quarantine marker before opening it:

```sh
xattr -d com.apple.quarantine /Applications/Diffz.app
open /Applications/Diffz.app
```

### Linux packages

See [Linux release installer and packages](linux.md#release-installer-and-packages)
for the supported RPM, DEB, Arch, and portable `.tar.gz` assets and checksum
verification commands.

## External tools

Install and authenticate `gh` for GitHub reviews or `glab` for GitLab reviews.
Entire reviews use `entire login` and `curl`; see
[Entire setup](entire.md#setup). Patch files and local Git comparisons do not
require a forge CLI. Run `diffz --doctor` to check which external tools are
available on `PATH`.

## Uninstalling

- **macOS:** Move `Diffz.app` to the Trash.
- **Linux package install:** Run `sudo dnf remove diffz`,
  `sudo apt-get remove diffz`, or `sudo pacman -R diffz`.
- **Linux user install:** Remove the installed files below, using the same
  `XDG_BIN_HOME` and `XDG_DATA_HOME` values you used to install:

```sh
data=${XDG_DATA_HOME:-$HOME/.local/share}
rm -f "${XDG_BIN_HOME:-$HOME/.local/bin}/diffz" \
  "$data/applications/io.github.zzwong.Diffz.desktop" \
  "$data/icons/hicolor/scalable/apps/io.github.zzwong.Diffz.svg" \
  "$data/metainfo/io.github.zzwong.Diffz.metainfo.xml" \
  "$data/licenses/diffz/LICENSE" \
  "$data/doc/diffz/THIRD_PARTY_NOTICES.md"
rmdir "$data/doc/diffz" "$data/licenses/diffz" 2>/dev/null || :
```

## Build from source

macOS and Linux desktop builds are supported. On Linux, install the native
dependencies for your distribution first; see
[Linux build from source](linux.md#build-from-source).

You need a Rust toolchain installed through [rustup](https://rustup.rs); it
reads the pinned version from `rust-toolchain.toml` automatically. You also
need CMake to build the WebAssembly runtime for extension grammars (see
[Extensions](extensions.md)), or pass
`--no-default-features --features desktop,syntax` to build without extension
grammars.

```sh
git clone https://github.com/zzwong/diffz
cd diffz
cargo build --release -p diffz
./target/release/diffz --pr rust-lang/cargo#17441
```

On macOS, you can also build an app bundle:

```sh
bash scripts/build-macos-app.sh release
open target/release/Diffz.app
```

A source-build bundle is unsigned. Release DMGs are ad-hoc signed, and are not
Developer ID signed or notarized.
