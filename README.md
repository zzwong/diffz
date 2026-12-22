# diffz

diffz is a native desktop app for reading and reviewing diffs: GitHub pull
requests, GitLab merge requests, Entire Changes, patch files, and local Git
comparisons. It is written in Rust with [GPUI](https://www.gpui.rs) and runs on
x86_64 Linux and Apple Silicon macOS (macOS 15 or newer).

![diffz showing Dependencies alongside the Cargo.lock diff](docs/screenshot.png)

## Features

- **Multiple sources:** Opens GitHub pull requests (`gh`), GitLab merge
  requests (`glab`), GitHub and GitLab ref comparisons, Entire Changes
  (`entire` and `curl`; see [Entire support](docs/entire.md)), unified diff
  files, and local Git diffs.
- **Readable diffs:** Unified and split layouts, soft wrap, built-in syntax
  colouring in 19 languages, word-level marks on changed lines, and a rich view
  for Markdown files (side by side in split view, stacked in unified view).
- **Untruncated long lines:** Text measurement uses the platform's native text
  system, so long lines never truncate and wrapped prose or minified files
  select and scroll as expected.
- **[Lenses](docs/usage.md#lenses):** Follow a dependency change to its
  lockfile entry, jump between both ends of a move, or inspect requested
  workflow permissions. Choose **Show Lenses** in the command palette.
- **[PR artifacts](docs/usage.md#pull-request-artifacts):** Read Markdown
  reports and compare revisions in the review overview, or open interactive
  HTML on GitHub.
- **Fixed snapshots:** Each review is a snapshot that does not change under
  you. Refresh checks for a newer revision and offers it as a separate step.
- **Local drafts, gated publishing:** Line and file comments start as local
  drafts in SQLite. Publishing to GitHub or GitLab is off until you enable it
  with a flag, and a preview always comes first.
- **Themes:** Light and dark themes ship built in. [Omarchy](https://omarchy.org)
  `colors.toml` palettes reload live as the file changes
  ([themes](docs/themes.md)).

## Review a change with lenses

In this example, six lines moved from `plan.rs` to `release.rs`. Choose
either end to see the matching lines in the diff.

![Moved code with six lines from plan.rs selected in release.rs](docs/lenses.png)

[Watch the local review](docs/lenses.mp4): start on the Lenses overview,
open Permissions to compare `read` with requested `write` access, draft a
question on the changed workflow line, then confirm it is counted in Review
preview.

## Installing

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh
```

[Read the installer first](https://zzwong.github.io/diffz/install.sh), or
preview what it will do without installing anything:

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh -s -- --dry-run
```

The installer verifies the download against `SHA256SUMS` and installs the
latest release on x86_64 Linux and Apple Silicon macOS 15 or newer. Windows is
not supported.

- Need `--user`, `--version`, manual DMG downloads, or uninstall steps? See
  [Installing diffz](docs/install.md).
- Need Linux package details, distribution rules, or glibc requirements? See
  [Linux](docs/linux.md#release-installer-and-packages).

Install and authenticate `gh` for GitHub reviews, `glab` for GitLab reviews, or
`entire` and `curl` for Entire Changes ([Entire setup](docs/entire.md#setup)).
Patch files and local Git comparisons need no forge CLI.

### Build from source

diffz builds from source on macOS and Linux with a Rust toolchain via
[rustup](https://rustup.rs), plus your distribution's native dependencies on
Linux. See [Build from source](docs/install.md#build-from-source) for the full
steps, CMake requirements, and macOS app bundle instructions.

## Usage

```sh
diffz                                  # open Home
diffz owner/repo#123                   # GitHub pull request (or full URL)
diffz group/project!123                # GitLab merge request (or full URL)
diffz https://entire.com/et/acme/-/trails/42/changes/widget/7  # Entire Change
diffz https://github.com/owner/repo/compare/v1.0...v2.0        # ref compare (read-only)
diffz change.patch                     # unified diff file
diffz --git /repo --base main --head HEAD  # base...head between any two revisions
diffz --staged /repo                   # staged changes against HEAD
diffz --worktree /repo                 # unstaged and untracked changes
diffz --resume <snapshot id>           # reopen a saved review
diffz --fixture F01                    # bundled sample review
```

A lone argument opens the patch file at that path when one exists, and is
otherwise parsed as a pull request, merge request, compare, or Entire Trail
address. Use `--pr`, `--mr`, `--trail`, `--compare`, or `--patch` to name the
source explicitly. With no argument, diffz opens **Home** by default (or
resumes your last review if configured). The **Open source** panel recognizes
the same addresses and patch files as you type or paste them and selects the
matching source tab. Outside a text field, press `Cmd+V` (`Ctrl+V` on Linux) to
open an address from the clipboard.

`diffz` returns immediately so scripts and other tools can call it. When a
window is already open on the same state directory, it switches to the new
review and comes to the front while keeping drafts saved. Otherwise a new
window starts in the background and logs errors to `diffz.log`. Pass
`--foreground` to wait for the window to close, or `--json` for one-line status
output ([background launch and JSON output](docs/usage.md#background-launch-and-json-output)).

diffz treats repositories as read-only and never checks out, stages, or writes
to them. All network requests go through `gh`, `glab`, `entire`, or `curl`. Run
`diffz --help` for all options and `diffz --doctor` to check installed tools,
including optional `ffmpeg` on Linux for GitHub MP4 previews
([silent video decoder](docs/video.md)).

For github.com, diffz uses your `gh` login or the usual `GH_TOKEN` or
`GITHUB_TOKEN` environment variable. For other GitHub hosts, sign in with
`gh auth login --hostname HOST`. The GitHub adapter uses the stored login for
that host and ignores token environment variables. Other adapter commands
do not receive the four GitHub CLI token variables.

On github.com, diffz checks the account and PR with read-only GraphQL
queries through `gh`. A single commit directly on the base tip with no
discussion and up to 100 text files can open from a commit diff. When you
open it again, diffz can reuse the saved patch after checking the account,
repository, revisions, ancestry and full file list against GitHub. It
refreshes the description, review state and checks on each open. To read
a saved snapshot offline, resume it from Home.

When a new window opens a PR saved from a public github.com repository,
it can show the first 40 lines of the first saved hunk while GitHub
responds. The read-only preview shows the saved revision. It can be out
of date, including if the repository has since become private. The live
review replaces it when ready. A failed open clears the preview. Private
and older snapshots without a public visibility record skip this step.

When an existing window switches to a different eligible PR, a small
read-only card can show up to eight saved lines while GitHub responds.
The current review keeps keyboard focus and remains the target of review
commands until the switch completes. Refreshing the review on screen
skips the card.

Other changes use the PR diff and file list. REST also supplies metadata
when GraphQL is unavailable.

Concurrent GitHub API reads and writes share six slots per reader. When
GitHub reports a rate limit, diffz pauses new requests for that quota or
host. Wait for the indicated interval before trying again.

To narrow a GitHub pull request or local Git comparison by commit range or
since your last review, press `S` in the diff or choose **Everything…**
(**All…** when space is tight) in the Files sidebar. Press `F1` anywhere (`?` from
the diff or file tree) for keyboard shortcuts, or `Cmd+K` (`Ctrl+K` on Linux)
for the command palette. See [Usage reference](docs/usage.md) for ref
comparisons, local commit lists, review scope rules, and the full shortcut
table.

Select the review title in the Files sidebar to read the full description
or Trail intent. **Mark Reviewed** advances to the next unreviewed file.
Hide the sidebar with `Cmd+B` (`Ctrl+B` on Linux) to give the diff more room.
Use **Files** below the diff to pick a file without pinning the sidebar.

Expand a thread or finding below its line to read a preview, then choose
**Open** for the full controls. In a narrow reader, use the gutter mark
instead.

## Publishing reviews

Comments and review summaries stay local drafts until you publish them. Start
diffz with `--allow-github-writes` for GitHub, `--allow-gitlab-writes` for
GitLab, or `--allow-entire-writes` for [Entire](docs/entire.md#publishing).
Open **Review** (**Preview Review** in the File menu) and confirm the preview
to send it. Ref comparisons remain read-only. You can export local drafts.

Click `+` in the gutter or press `C` to draft a comment on selected lines (or
the whole file when none are selected). The Markdown composer includes a
formatting toolbar and a `/` menu for tables, code blocks, quotes, and saved
replies. See [Publishing reviews](docs/usage.md#publishing-reviews) for GitLab
options and outbox reconciliation.

## Where data lives

Saved reviews, drafts, settings, and `diffz.log` live under
`~/Library/Application Support/diffz` on macOS and `$XDG_STATE_HOME/diffz`
(default `~/.local/state/diffz`) on Linux. Pass `--state-dir` to run against a
different directory.

## Documentation

- [Installing diffz](docs/install.md): installer options, macOS DMG,
  uninstalling, and building from source
- [Linux](docs/linux.md): Linux installer behaviour, packages, distribution
  build dependencies, and code fonts
- [Usage reference](docs/usage.md): background launch and `--json`, ref
  comparisons, local commits, review scope rules, publishing, and keyboard
  shortcuts
- [Entire support](docs/entire.md): setup, Trail and Change URLs, and current
  integration scope
- [Themes](docs/themes.md): built-in themes and Omarchy `colors.toml` palettes
- [Silent video decoder](docs/video.md): optional `ffmpeg` setup and GitHub
  MP4 previews on Linux
- [Extensions](docs/extensions.md): extension architecture and WebAssembly
  grammars
- [Design](docs/design.md): interface rules, shared blocks, and review scope
  interaction
- [Performance](docs/performance.md): macOS and Linux memory and CPU profiling
- [Releases](docs/releasing.md): release process and packaging workflow
- [Contributing](CONTRIBUTING.md): workspace crates, Make targets, check
  scripts, and pull requests

## License

MIT; the full text is in [LICENSE](LICENSE), with third-party notices in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
