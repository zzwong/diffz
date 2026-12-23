# diffz

Review GitHub pull requests, GitLab merge requests, Entire Changes, patches
and local Git diffs in a native desktop app for x86_64 Linux and Apple
Silicon Macs running macOS 15 or later.

[Install](#installing) · [Usage](#usage) · [Keyboard shortcuts](docs/usage.md#keyboard-shortcuts-and-navigation) · [Publishing reviews](#publishing-reviews)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshot-light.png">
  <img alt="An inline discussion below the retry loop in upload.rs. The author explains why a 403 stops the upload." src="docs/screenshot.png">
</picture>

## Review walkthroughs

<details>
<summary>Read a thread and mark a file reviewed · 11 seconds</summary>

The retry loop handles timeouts. Does it retry a 403 too? Expand the
thread under the changed line to read the reply. Hide the sidebar, pick
`src/error.rs` from **Files**, then choose **Mark Reviewed** to advance
to the next file.

![An inline reply, the floating file picker and review progress advancing to one of four files](docs/reader.gif)

[Download the inline review walkthrough (MP4)](docs/reader.mp4?raw=true)

</details>

<details>
<summary>Follow moved code between files · 6 seconds</summary>

The release tag helper disappeared from `plan.rs`. Choose **Moved code**
in [Lenses](docs/usage.md#lenses). Follow **Moved from** above the diff to
see the original lines, then select the preview for `release.rs` to jump back.

![The Moved code lens switches between the deleted and added lines of release_tag](docs/moved-code.gif)

[Download the moved code walkthrough (MP4)](docs/moved-code.mp4?raw=true)

</details>

<details>
<summary>Review a workflow permission change · 14 seconds</summary>

The release workflow now requests `contents: write`. Open **Permissions**
in Lenses to compare it with the previous `read` access. Choose **Comment**
to ask whether only the publish job needs write access. Open **Review**
and select the draft to highlight the line beside it.

![Drafting a comment beside Permissions and selecting it in Review to highlight line 8](docs/lenses.gif)

[Download the permissions review walkthrough (MP4)](docs/lenses.mp4?raw=true)

</details>

<details>
<summary>Trace a change to an Entire checkpoint · 12 seconds</summary>

Read the Trail intent, then switch from **Description** to **Sessions**.
Select a checkpoint under a commit to filter **Files**. In this sample
[Entire](docs/entire.md) Change, the Codex checkpoint touches two files
and the Claude Code checkpoint touches three. **Clear** brings back all
five files.

![Switching between two checkpoints filters the file list to the workflow and tests, then to the Rust changes](docs/entire.gif)

[Download the Entire checkpoints walkthrough (MP4)](docs/entire.mp4?raw=true)

</details>

## Features

- Read unified or split diffs with word-level changes, soft wrap and syntax
  colouring in 19 languages. Select and scroll long lines without truncation.
- Compare rendered Markdown side by side in split view or stacked in
  unified view.
- Use [Lenses](docs/usage.md#lenses) to trace dependencies to the lockfile,
  follow moved code and inspect workflow permissions.
- Open [PR artifacts](docs/usage.md#pull-request-artifacts) alongside the
  diff. Read Markdown reports, compare revisions or open interactive HTML
  on GitHub.
- Compare two GitHub or GitLab refs in a
  [read-only review](docs/usage.md#comparing-two-refs).
- Keep your place as new commits arrive. **Refresh** offers a new snapshot
  without replacing the one you're reviewing.
- Save drafts locally. [Publishing](#publishing-reviews) to GitHub, GitLab
  or Entire requires an explicit launch flag and a preview.
- Choose a light or dark [theme](docs/themes.md), or follow changes to
  your Omarchy `colors.toml` palette.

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

diffz is written in Rust with [GPUI](https://www.gpui.rs). Install Rust via
[rustup](https://rustup.rs) and, on Linux, your distribution's native
dependencies. See [Build from source](docs/install.md#build-from-source) for
the full steps, CMake requirements, and macOS app bundle instructions.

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

On **Home**, **Resume** returns to your latest review. When that review
is still open, a short diff shows where you left off. Use **Open** to
paste a review URL or choose a patch, branch comparison, staged changes
or working tree.

## Publishing reviews

Comments and review summaries stay local drafts until you publish them. Start
diffz with `--allow-github-writes` for GitHub, `--allow-gitlab-writes` for
GitLab, or `--allow-entire-writes` for [Entire](docs/entire.md#publishing).
Open **Review** (**Preview Review** in the File menu). On wide windows,
select a draft to see its lines beside the summary. Continue to the
confirmation screen to check what will be sent before publishing.

Hosted ref comparisons remain read-only. For a patch or local Git review,
**Done** keeps the summary on this device. You can export local drafts.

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
