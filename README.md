# diffz

diffz is a desktop tool that reads and reviews diffs, whether that is a GitHub
pull request, a GitLab merge request, an Entire Change, a patch file, or changes
inside a local Git repository. The implementation is Rust, on top of
[GPUI](https://www.gpui.rs).

![diffz showing a pull request from rust-lang/cargo](docs/screenshot.png)

## Features

- GitHub pull requests open via `gh`; GitLab merge requests via `glab`. It also
  reads unified diff files, the staged or unstaged state of a repository, and
  any pair of Git revisions.
- Changes within Entire Trails open through `entire` and `curl`, using your
  Entire login. Entire-hosted repositories and GitHub mirrors are supported;
  captured gates, CI checks, and brief session summaries accompany the diff.
  Drafts stay local. See [Entire support and setup](docs/entire.md).
- Nothing truncates long lines. Text measurement goes through the platform's
  native text system; wrapped Markdown files and minified ones select and
  scroll the way you expect.
- Views come in unified or split layout, with soft wrap, syntax colouring in 18
  languages, plus word-level marks within changed lines.
- Prose files get a rich view that lays Markdown blocks out side by side.
- Comments on lines or files begin as local drafts, kept in a SQLite store.
  Publishing to either GitHub or GitLab stays off until you enable it with a
  flag, and a preview always comes first.
- Each review is a snapshot, so the diff on screen cannot change under you.
  Refresh looks for a newer revision and, when one exists, offers it as a
  separate step.
- Light and dark themes ship in the box, and a `colors.toml` palette from
  [Omarchy](https://omarchy.org) works too, reloading live as the file changes.
  Details in [docs/themes.md](docs/themes.md).

## Installing

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh
```

[Read the installer first](https://zzwong.github.io/diffz/install.sh).
It checks the download against `SHA256SUMS` before installing the latest release.

- On x86_64 Linux, it uses `dnf` for Fedora, `apt-get` for Debian and Ubuntu,
  and `pacman` for Arch Linux and derivatives such as Omarchy. It uses `sudo`
  unless you are root. Debian and Ubuntu derivatives such as Linux Mint get
  the DEB for their base release when the installer recognizes its codename.
- On OSTree systems and SteamOS, with `--user`, or when no package or manager
  matches, it uses the portable archive without `sudo`. It runs `diffz --version`
  before copying files to `~/.local/bin` and `~/.local/share`. Put the bin
  directory on your desktop session's `PATH` so the launcher can find `diffz`.
- On Apple Silicon with macOS 15 or newer, it copies `Diffz.app` from the DMG
  to `/Applications`, or to `~/Applications` with `--user` or if you cannot
  write to `/Applications`.

The Linux archive is built on Fedora 44 for **current distributions with
glibc 2.43 or newer** and compatible [runtime libraries](docs/linux.md).
Check with `ldd --version`. On Debian 12, Debian 13 and Ubuntu 24.04, run
the installer without `--user` to get the matching DEB. If there is no
matching package, [build from source](#build-from-source).

`--dry-run` downloads only `SHA256SUMS` and prints the asset, URLs, checksum
and commands. Pin a release with `--version` to allow a package downgrade.
These two previews are equivalent:

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh -s -- --user --version 0.4.2 --dry-run
curl -fsSL https://zzwong.github.io/diffz/install.sh | DIFFZ_USER=1 DIFFZ_VERSION=0.4.2 DIFFZ_DRY_RUN=1 sh
```

**Limits:** `SHA256SUMS` comes from the same release. It detects a corrupted
download but cannot protect against a compromised release. The macOS app is
ad-hoc signed and not notarized.

### Uninstalling

Run `sudo dnf remove diffz`, `sudo apt-get remove diffz` or `sudo pacman -R diffz`
for a package install. On macOS, move `Diffz.app` to the Trash.

For a Linux user install, remove the files below. Use the same `XDG_BIN_HOME`
and `XDG_DATA_HOME` values you used to install.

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

### Linux packages

For each published release, download Linux packages from the [GitHub Releases
page](https://github.com/zzwong/diffz/releases). The supported assets are an
x86_64 RPM, an x86_64 portable `.tar.gz` archive, an x86_64 Arch Linux package,
and distro-specific `amd64` DEBs built for Debian 12, Debian 13, Ubuntu 24.04
LTS, and Ubuntu 26.04 LTS.

Download the package matching your distribution and architecture together with
the combined `SHA256SUMS` file. Verify the downloaded package with
`sha256sum -c --ignore-missing SHA256SUMS` before installing or unpacking it.
The `--ignore-missing` option checks the matching local asset without requiring
every release asset to be downloaded.

### macOS DMG

macOS 15 or newer Apple Silicon users can download the arm64 DMG and the
combined `SHA256SUMS` file from the [GitHub Releases
page](https://github.com/zzwong/diffz/releases). In the directory containing
both files, verify the download:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
```

Open the DMG and drag `Diffz.app` to Applications. The app is ad-hoc signed;
it is not Developer ID signed or notarized. Remove macOS's quarantine marker
and open it with:

```sh
xattr -d com.apple.quarantine /Applications/Diffz.app
open /Applications/Diffz.app
```

Install and authenticate `gh` for GitHub reviews or `glab` for GitLab reviews.
Entire reviews use `entire login` and require `curl`; see
[Entire setup](docs/entire.md#setup). Patch files and local Git comparisons do
not require a forge CLI.

### Build from source

macOS and Linux desktop builds are available. See [Linux installation](docs/linux.md)
for distribution dependencies and Fedora, Arch Linux, and Omarchy packages.
Windows is not supported.

You need a Rust toolchain installed through [rustup](https://rustup.rs); it
reads the pinned version from `rust-toolchain.toml` on its own. You also need
CMake, which builds the WebAssembly runtime for extension grammars, or build with
`--no-default-features --features desktop,syntax` to leave extension grammars out.
Install `gh` or `glab` too if you plan to look at pull requests or merge requests,
or `entire` and `curl` for Entire Changes.

```sh
git clone https://github.com/zzwong/diffz
cd diffz
cargo build --release -p diffz
./target/release/diffz --pr rust-lang/cargo#17441
```

macOS can additionally produce an app bundle:

```sh
bash scripts/build-macos-app.sh release
open target/release/Diffz.app
```

This source-build bundle is unsigned. Release DMGs are ad-hoc signed, but are
not Developer ID signed or notarized.


## Usage

```sh
diffz owner/repo#123                   # GitHub pull request (or a full URL)
diffz group/project!123                # GitLab merge request (or a full URL)
diffz https://entire.com/et/acme/-/trails/42/changes/widget/7  # Entire Change (read-only)
diffz https://github.com/owner/repo/compare/v1.0...v2.0  # GitHub or GitLab compare (read-only)
diffz change.patch                     # unified diff file
diffz --pr owner/repo#123              # the same, naming the source explicitly
diffz --mr group/project!123
diffz --trail https://entire.com/gh/acme/-/trails/42/changes/widget/7
diffz --patch change.patch
diffz --compare https://gitlab.com/group/project/-/compare/v1.0...v2.0
diffz --git /repo --base main          # main..HEAD in a local repository
diffz --staged /repo                   # the index against HEAD
diffz --worktree /repo                 # unstaged and untracked changes
diffz --resume <snapshot id>           # reopen a saved review
```

A lone argument opens the patch file at that path if there is one, and is
otherwise read as a pull request, merge request, compare, or Entire Trail
address. With no argument, diffz shows the Open panel, which lists recent
reviews; `--fixture F01` opens the
bundled sample. The Open field recognizes the same addresses and patch files
as you type or paste them and selects the matching tab, and `Ctrl+V` (`Cmd+V`
on macOS) outside a text field opens an address on the clipboard.

`diffz` returns as soon as the request is on its way, so scripts and coding
agents can call it. When a diffz window is already open on the same state
directory, it switches to the new review and comes to the front; your drafts
for the previous one stay saved. Otherwise a new window starts in the
background. The exit status says whether the request was taken. A window
refuses a new review while a comment is being written, and refuses requests
for write permissions it was not started with. `--foreground` runs the window
in the terminal and waits for it to close, as earlier versions did. A window
started in the background writes its errors to `diffz.log` in the state
directory.

`--json` prints the outcome as one line on stdout:

```json
{"status":"launched","source":{"Fixture":"F03"}}
{"status":"handed_off","source":{"Remote":{"provider":"GitHub","address":"owner/repo#1"}}}
{"status":"error","message":"a comment is being written in diffz; save or discard it first"}
```

`status` is `launched` (a new window opened the request and is taking others),
`handed_off` (the running window took it), or `error`. `source` is the request
as diffz serializes it, or `null` when none was named; `message` comes only
with `error`. The exit status is 0 exactly when `status` is not `error`.

The complete option list is `diffz --help`; `diffz --doctor` reports which
external tools the machine has. On Linux it reports the path to optional
`ffmpeg` and the H.264 decoder it lists. Use a trusted `PATH`: `--doctor` runs
`ffmpeg -hide_banner -decoders` to check the list, not whether decoding works.
The desktop runs that check in the background for the first eligible GitHub
MP4 upload, not at startup. With a listed decoder, Description offers **Load**
for each eligible upload. The [video decoder](docs/video.md) reads only in-memory
bytes and shows a still for supported recordings. **Open in Browser** opens the
pull request, not the upload.

diffz treats repository contents as read-only. It never checks out, stages, or
writes to them. Network requests run through external tools: `gh` and `glab`
for GitHub and GitLab, and `entire` and `curl` using your existing Entire login.
Entire reviews are read-only, including when GitHub or GitLab publishing is
enabled; local drafts and exports remain available.

### Entire Trails

An Entire Trail can contain Changes from several repositories. Paste a Change
URL ending in `/changes/REPO/NUMBER` into the Open panel, pass it as a lone
argument, or use `--trail`. A project Trail URL opens directly when it identifies
one accessible Change; if the choice is ambiguous or incomplete, diffz asks for
a specific Change URL. Both `/et/` repositories and `/gh/` GitHub mirrors are
recognized, including older `entire.io` links.

[docs/entire.md](docs/entire.md) covers setup, URL forms, authentication and
regional routing, current limitations, and the remaining integration work.

### Comparing two refs

`--compare` takes the URL of a compare page, typically two tags, and picks
GitHub or GitLab from it. GitHub's form is `HOST/OWNER/REPO/compare/BASE...HEAD`
and GitLab's `HOST/GROUP/PROJECT/-/compare/FROM...TO`, or
`/-/compare?from=&to=`. Both show what HEAD changed since the two refs
diverged, as the browser does. Refs may contain slashes when percent-encoded,
and a GitHub head may name a fork as `owner:branch`.

The two-dot form (`BASE..HEAD`, or `straight=true` on GitLab) diffs the two
commits directly. GitHub's API has no such diff, so diffz accepts it only when
BASE is an ancestor of HEAD, where both forms agree, and otherwise asks for the
three-dot URL.

A compare is read-only: it has no review to publish, even with
`--allow-*-writes`, and the Preview panel says so. Drafts you write stay local
and can be exported. If GitHub caps the list of commits or files, or GitLab
leaves out a large file's text, the coverage warning above the diff says so.

### Commits in a local comparison

A `--git` review lists its commits on the overview's Description tab, oldest
first, each with its short SHA and subject. A commit whose message carries an
`Entire-Checkpoint` trailer shows an "Entire checkpoint" chip, and one with
`Amp-Thread-ID` shows "Amp thread". Other commits show no chip. The trailers
come from Git alone, with no network call and no Entire or Amp account.

"Group by commit" in the files panel lists each changed file under every commit
that touched it, following a rename to the file's current name. "Open this
commit" opens one commit as a new local review against its first parent; a root
commit opens against the empty tree. A range of more than 500 commits lists the
newest 500 and says the list is truncated. `--staged` and `--worktree` reviews
have no commit range, so they show no list.

### Review scope

For a GitHub pull request or a local Git comparison, press `S` in the diff
or choose **Everything…** in the title bar to open **Review Scope…**.
The button reads **All…** when space is tight. On other sources, `S` still
opens the picker and explains why you cannot narrow the review.

**Commit Range…** compares the tree at **From** (excluded)
with the tree at **To** (included). **To** defaults to the open head. The
commits must match the review history and **From** must be an ancestor of
**To** or the same revision. Ranges need a complete commit list (up to 500
local commits). **Since Last Review** can still work without the full list.
Both views are read-only. Choose **Everything** to return to your place.

For a GitHub pull request, **Check GitHub** reads the available history.
**Since Last Review** uses the latest confirmed submission diffz saved for
your account on that pull request. Choosing it or a **To** revision reads
GitHub again. diffz needs verifiable comparisons with at most 250 commits
and fewer than 300 files in the selected diff. Missing or inconsistent
history, file details or patch data can also prevent a comparison.

For a local Git comparison, choose **Mark Review Done…** and confirm to record
the open head locally. This sends nothing and leaves file marks alone. On a
later head at the same repository and base, use **Continue Local Review…** to
pick the earlier head for **Since Last Review**. diffz checks ancestry before
linking the reviews.

Local review history and ranges require `--no-lazy-fetch` and `--attr-source`
(upstream Git 2.45 or later, or a build with both options). They need a
non-shallow repository with the required objects available locally. Pinned
reads never fetch missing objects or follow replacement objects or grafts.
With older Git you can still open and resume the full comparison.

**Mark Review Done…** and **Continue Local Review…** rebuild the saved patch
with its original commit IDs and current Git settings. If the patch differs,
diffz leaves history unchanged. A branch switch can change attributes or
submodule settings. Restore the original branch and settings or open a fresh
comparison. If replace refs or inherited `GIT_CONFIG_PARAMETERS` affected the
patch, reopen without those overrides. Pinned reads ignore them.

Done records review of the full comparison, not every intervening text edit.
It also checks for hidden submodule pointers. It checks the base and, if you
linked the review, the current completed head of that chain. Without a link
it checks every chain tip that is an ancestor of the open head at the same
canonical repository root and base. It starts a separate chain, skipping
siblings and earlier tips that Git explicitly reports as missing locally.
Other read failures stop the check. Missing tips stay in history and count
toward both limits: Continue offers the latest 50 tips, and the unlinked
check refuses to save above 128 tips. Restore a missing commit locally to
continue its chain, compare from it or advance a linked review.
Raw pointer comparisons share a 32 MiB limit. The request has 60 seconds.

If Git hid a pointer, check `diff.ignoreSubmodules` and
`submodule.<name>.ignore` in Git configuration and `ignore` in `.gitmodules`,
then reopen with the changes visible. A pointer can also revert to its base
value or a rename can hide an update. In either case, after Done refuses,
choose **Done Anyway…** to review the missing changes locally, one at a time.
Read each path and its pointers. Long paths take several steps; `\xHH`
represents one byte. **Acknowledge and Mark Done** checks the comparison and
history again before saving. Esc discards the acknowledgments. Opening a
range or **Since Last Review** never counts as completion.

For local **Commit Range…** and **Since Last Review**, diffz uses attributes
from the destination commit and includes changed submodule pointers. It
ignores system attributes and the configured attributes file. If
`.git/info/attributes` exists, diffz refuses the comparison because those
rules can override committed attributes.

### Publishing reviews

A comment or a review summary stays a draft until you publish it. By default
publishing is off. To turn it on, start diffz passing `--allow-github-writes`;
GitLab needs `--allow-gitlab-writes`. Confirming the preview is still
required before anything leaves the machine. A local outbox keeps a record of
everything sent, so a batch cut off midway can be reconciled rather than sent
twice.

The comment composer writes Markdown. Its toolbar inserts headings, emphasis,
quotes, code, links, lists, and checklists around the selection. Preview shows
the rendered comment. Type `/` to insert a table with chosen dimensions, a code
block with a language, a quote of the selected source line, or a saved reply.
You can save the current comment as a reply from that menu; replies are stored
with your local settings.

On GitLab you can publish single-line and multi-line diff comments, review
summaries, approvals, and change requests. Multi-line comments must stay on one
side of one diff hunk. GitLab controls whether a change request blocks merging
according to its plan and project settings.

### Keyboard shortcuts

macOS uses `Cmd`; Linux uses `Ctrl`. `F1` opens the same list inside the app from
anywhere, `?` from the diff or the file tree.

| Action | Shortcut |
| --- | --- |
| Keyboard shortcuts | `?` / `F1` |
| Command palette | `Cmd K` |
| Open a diff source | `Cmd O` |
| Cycle among the reviews you opened recently | `Cmd Shift O` |
| Search the diff you loaded | `Cmd F` |
| Choose the review scope from the diff | `S` |
| Hide or show the tree of files | `Cmd B` |
| Hide or show the review's overview panel | `Cmd I` |
| Next / previous file | `]` / `[` |
| Next / previous hunk | `N` / `P` |
| Turn soft wrap on or off | `Alt Z` |
| Turn split view on or off | `Cmd Alt S` |
| Turn the prose rich view on or off | `Cmd Shift R` |
| Show or hide word marks inside rich diff blocks | `Cmd Shift I` |
| Draft a comment on selected lines, or the whole file when none are selected | `C` |
| Draft a comment for the whole file | `Shift C` |
| Copy the selected source | `Cmd C` |
| Preview your review | `Cmd Enter` |
| Look for a newer revision | `Cmd R` |
| Larger / smaller text | `Cmd =` / `Cmd -` |
| Close the open panel, or drop the current selection | `Esc` |
| Move focus between the panes | `Tab` |

Scrolling stops at a file's first and last line. To move on, lift your finger and
scroll again in the same direction: a bar along that edge fills as you pull, and the
neighbouring file opens once it is full. Touchpad flicks keep coasting after the
finger lifts, on Linux as well as macOS. A `+` in the gutter starts a comment
anchored to that line.

## Where data lives

Reviews you save, drafts, and settings live under
`~/Library/Application Support/diffz` on macOS, and under
`$XDG_STATE_HOME/diffz` (default `~/.local/state/diffz`) on every other
platform. Pass `--state-dir` to run against a different directory.

## Development

The optional local Kache workflow is available through the root Makefile:

```sh
make build
make check
make help
```

Four crates make up the workspace:

| Crate | Contents |
| --- | --- |
| `diffz-core` | Patch parsing, snapshot handling, layout contracts, theme palettes, syntax highlighting, and the state behind comments and reviews. No UI dependencies. |
| `diffz-adapters` | SQLite storage, a bounded subprocess runner, and adapters for Git, GitHub (`gh`), GitLab (`glab`), and Entire (`entire` and `curl`). |
| `diffz-ui` | The desktop GPUI application: the reader, the file tree, panels, the rich view, theming. |
| `diffz` | The CLI entry point, with services wired together. |

```sh
bash scripts/check.sh core     # fmt, core and adapter tests, clippy (no GPUI build)
bash scripts/check.sh native   # the above plus full workspace tests and release build
cargo build -p diffz           # rebuild the desktop binary after check.sh
```

Because `scripts/check.sh` compiles a binary that leaves out the desktop
feature, run `cargo build -p diffz` after it and before you launch the app
again. `--inspect` prints the JSON form of a loaded snapshot without opening
any window, handy for exercising the core on machines with no display.

On macOS, `bash scripts/profile-macos.sh` measures memory and CPU over a fixed set
of scenarios; [docs/performance.md](docs/performance.md) explains the method,
the metrics, and the recorded baseline.

[CONTRIBUTING.md](CONTRIBUTING.md) covers bug reports and sending changes.

## License

MIT; the full text is in [LICENSE](LICENSE), with third-party notices in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
