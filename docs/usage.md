# Usage reference

[Quick start](../README.md#usage) · [Walkthroughs](walkthroughs.md) · [Keyboard shortcuts](#keyboard-shortcuts-and-navigation)

## Open a review

```sh
diffz                                  # open Home
diffz owner/repo#123                   # GitHub pull request (or full URL)
diffz 'group/project!123'              # GitLab merge request (or full URL)
diffz https://entire.com/et/acme/-/trails/42/changes/widget/7  # Entire Change
diffz https://github.com/owner/repo/compare/v1.0...v2.0        # ref compare (read-only)
diffz change.patch                     # unified diff file
diffz --git /repo --base main --head HEAD  # base...head between any two revisions
diffz --changes /repo                  # all uncommitted changes against HEAD
diffz --staged /repo                   # staged changes against HEAD
diffz --worktree /repo                 # unstaged and untracked changes
diffz --resume SNAPSHOT_ID             # reopen a saved review
diffz --fixture F01                    # bundled sample review
```

With no argument, diffz opens **Home** or resumes your last review if
configured. Choose **Open** to paste a URL, pick a patch or compare local
changes. Outside a text field, paste an address with `Cmd+V` on macOS
or `Ctrl+V` on Linux.

On **Home**, choose **Resume** to return to your latest review. If it’s
still open, a short diff shows where you left off.

An existing file takes precedence over an address. Use `--patch`, `--pr`,
`--mr`, `--compare` or `--trail` to specify the source.

Choose **All changes** in **Open source** or run `diffz --changes .` to see
staged, unstaged and untracked files together. A partially staged file shows
its current contents once. Edits that cancel out disappear. Before the first
commit the comparison starts from an empty tree. Git ignores apply to new
files. Use `--inspect --changes .` for the same snapshot as JSON.

If a staged deletion and an untracked file share a path, use **Staged** and
**Working tree** separately. The combined review stops to avoid showing two
entries for one path.

### In the reader

- Use unified or split view to see word-level edits. The default build
  highlights syntax in 19 languages.
- Compare rendered Markdown side by side in split view or stack the two
  versions in unified view.
- Select the title in **Files** to read the description or Trail intent.
- Press `S` to change the [review scope](#review-scope). **Mark Reviewed**
  advances to the next unreviewed file.
- Hide the sidebar with `Cmd+B` or `Ctrl+B`. Use **Files** below the diff
  to pick another file without pinning the sidebar.
- Expand a thread or finding below its line. Choose **Open** for the full
  controls. In narrow windows, use the gutter mark.
- Press `F1` for shortcuts or `Cmd+K` / `Ctrl+K` for the command palette.

### Tools and storage

diffz reads repositories without checking out files, staging changes or
writing to the working tree. Network requests use `gh`, `glab`, `entire` or
`curl`. Run `diffz --help` for options and `diffz --doctor` to check tools,
including optional [video support](video.md) on Linux.

Saved reviews, drafts, settings and `diffz.log` share a state directory.
Use `--state-dir` to choose a different one.

| System | Default location |
| --- | --- |
| macOS | `~/Library/Application Support/diffz` |
| Linux | `$XDG_STATE_HOME/diffz` or `~/.local/state/diffz` |

## GitHub access and saved reviews

### Authentication

- On github.com, diffz uses your `gh` login, `GH_TOKEN` or `GITHUB_TOKEN`.
- For other hosts, use `gh auth login --hostname HOST`. The GitHub adapter
  uses the stored login for that host and ignores token variables.
- Other adapters receive none of the four GitHub CLI token variables.

### Opening a pull request

On github.com, diffz checks the account and pull request with read-only
GraphQL queries through `gh`. REST supplies metadata if GraphQL is unavailable.

A single commit directly on the base tip with no discussion and up to
100 text files can open from a commit diff. Other changes use the pull
request diff and file list.

When reopening an eligible review, diffz checks the account, repository,
revisions, ancestry and full file list against GitHub before reusing the
patch. It refreshes the description, review state and checks on every open.

GitHub API reads and writes share six slots per reader. If GitHub reports
a rate limit, diffz pauses new requests for that quota or host. Wait for
the indicated interval before trying again.

### While GitHub responds

Saved lines can be stale, even if a public repository has since become
private. Only snapshots recorded as public on github.com qualify.

| Action | What appears |
| --- | --- |
| Open a new window | Up to 40 lines from the first saved hunk, read-only. The live review replaces them on success. A failed open clears them. |
| Switch to another review | A read-only card with up to eight saved lines. The current review keeps focus and receives commands until the switch finishes. |
| Refresh the current review | No card. |
| Resume from Home | The saved snapshot is available offline. |

## Background launch and JSON output

`diffz` returns as soon as the request is handed off or a new window starts, so
scripts and other tools can call it without blocking.

- When a diffz window is already open on the same state directory, it switches
  to the new review and comes to the front; drafts for the previous review stay
  saved.
- Otherwise a new window starts in the background and writes errors to
  `diffz.log` in the state directory.
- A running window refuses a new review while a comment is being written, and
  refuses requests for write permissions (`--allow-github-writes`,
  `--allow-gitlab-writes`, or `--allow-entire-writes`) that it was not started
  with.
- Pass `--foreground` to run the window in the terminal and wait for it to
  close.

`--json` prints the outcome as one JSON line on stdout:

```json
{"status":"launched","source":{"Fixture":"F03"}}
{"status":"handed_off","source":{"Remote":{"provider":"GitHub","address":"owner/repo#1"}}}
{"status":"error","message":"a comment is being written in diffz; save or discard it first"}
```

`status` is `launched` (a new window opened the request and accepts handoffs),
`handed_off` (the running window took it), or `error`. `source` is the
serialized request, or `null` when none was named; `message` appears only with
`error`. The exit status is `0` when `status` is not `error`, and non-zero
otherwise.

## Review with a coding agent

Install the [diffz skill](../skills/diffz/SKILL.md) in your project with
`npx skills add zzwong/diffz --skill diffz`. The skill needs a separate
[diffz installation](install.md). Try “Open my staged changes in diffz and
tell me where to start reading.”

### Install for your account

If `diffz --help` lists `skills`, use the copy bundled with the app. These
commands work offline without Node. With v0.5.0, use the project install
above or copy the skill file to one of the paths below.

| Agent | Install | Destination |
| --- | --- | --- |
| Codex | `diffz skills install` | `~/.agents/skills/diffz/SKILL.md` |
| Claude Code | `diffz skills install --claude` | `~/.claude/skills/diffz/SKILL.md` |

Run `diffz skills check` (add `--claude` for Claude Code) after an upgrade.
It exits nonzero if the file is missing or differs. Compare it with
`diffz skills get`, then move your copy aside before reinstalling.
Installation never replaces an existing file.

### Share selected feedback

1. Select source lines in the reader. In the command palette, choose
   **Export selected context**.
2. Check the text and overlapping draft notes in the preview. Enter an
   absolute path to a new JSON file outside the repository.
3. Give the agent that file and say which changes to make. For example,
   “Use these diffz notes to fix the retry loop, then show me the diff.”

The export includes the review title and origin, which can identify your
repository or a local path. Anyone you share it with can read the selected
code and notes. Exporting it does not contact an agent.

`diffz feedback FILE` checks a version 1 export and prints it as one JSON
line without opening your review database. It cannot verify the file's
origin or tell whether the code changed. Check the side, path, text and
reviewed revision before applying feedback. On v0.5.0, share the JSON
file directly.

## Comparing two refs

`--compare` takes a GitHub or GitLab compare URL and detects the provider from
the URL:

- GitHub: `HOST/OWNER/REPO/compare/BASE...HEAD`
- GitLab: `HOST/GROUP/PROJECT/-/compare/FROM...TO` or `/-/compare?from=&to=`

Both three-dot forms show what `HEAD` (or `TO`) changed since the two refs
diverged, matching the browser view. Refs may contain slashes when
percent-encoded, and a GitHub ref may name a fork as `owner:branch`.

The two-dot form (`BASE..HEAD`, or `straight=true` on GitLab) diffs the two
commits directly. GitHub's API does not expose a two-dot diff, so diffz accepts
it only when `BASE` is an ancestor of `HEAD` (where both forms agree) and
otherwise asks for the three-dot URL.

A compare review is read-only: it has no review to publish even with
`--allow-*-writes`, and the **Review preview** panel says so. Drafts stay local
and can be exported. When GitHub caps the list of commits or files, or GitLab
omits a large file's text, a coverage warning appears above the diff.

## Commits in a local comparison

A `--git` review diffs `--base` (default `main`) against `--head` (default
`HEAD`) from their merge base (`base...head`), so it can compare any two
revisions in a local repository. It lists its commits on the overview's
Description tab, oldest first, each with its short SHA and subject.

- A commit message carrying an `Entire-Checkpoint` trailer shows an "Entire
  checkpoint" chip; `Amp-Thread-ID` shows an "Amp thread" chip. Other commits
  show no chip. Trailers are read from Git alone, with no network call and no
  Entire or Amp account.
- **Group files by commit** (**Group by commit** when the panel is narrow) in
  the files panel lists each changed file under every commit that touched it,
  following renames to the file's current name.
- **Open** on a commit opens that commit alone as a new local review against
  its first parent; a root commit opens against the empty tree.
- A range with more than 500 commits lists the newest 500 and notes that the
  list is truncated. `--changes`, `--staged` and `--worktree` reviews have no
  commit range and show no commit list.

To check a report from another tool against this comparison, see
[Local findings reports](findings.md).

## Pull request artifacts

On a GitHub pull request, choose **Artifacts** from the review overview menu
or **Show Artifacts** from the command palette. diffz reads the artifacts
through GitHub's REST API when you first open the tab.

The badge shows which commit the artifact belongs to. **Current commit**
matches the head of the review snapshot. **Other commit** points to a
different commit. **Unassociated** means the artifact has no linked commit.

Markdown renders inline. Choose a version under **Revisions** to switch
between revisions, even when they share a commit. **Load older revisions**
fetches more history. To see what changed from v2 to v3, select v3 and
choose **Compare with v2**. The text diff compares the first 400 lines of
each revision and shows up to 200 lines of changes and context.

For interactive HTML (`embedded_html`), **Open on GitHub** opens the latest
revision in your browser, even if you selected an older one. When source is
available, **View inert source** shows the selected revision as plain text
without running it.

## Lenses

Choose **Lenses** in the Files sidebar or below the diff when the sidebar
is hidden. You can also choose **Show Lenses** in the command palette.
Select a result to read its source in the diff. **Open File** returns to
the reader. When the patch contains the exact lines, **Comment** opens a
local draft. In a narrow window, choose **All Lenses** above the diff to
switch views.

- **Permissions** shows changes to requested access. A workflow can request
  access that the repository does not grant.
- **Dependencies** compares changed `Cargo.lock` files. **Map** connects
  changed crates to the path packages that refer to them. **Table** lists
  the changes. A path package can be a workspace member or a vendored crate.
- **Moved code** pairs runs of at least three matching lines. The two
  previews highlight the matching lines in context. Select a preview,
  choose **Jump to Other End**, or follow **Moved from** or **Moved to**
  above the diff when the previews sit beside it.
- **Noise** folds lockfiles, generated files and likely formatting changes.
  Generated markers (`@generated` and Go's `Code generated ... DO NOT EDIT.`
  header) are detected only near the top of a file, in a hunk that starts at
  line 1. The `generated_paths` setting adds path patterns with `*` and `**`
  globs; patterns are not regular expressions. **Show Lines** opens an item.
  Folding leaves the reviewed count alone. Spacing in multiline strings,
  regular expressions and JSX can matter even when the text comparison labels
  a change as whitespace only.
- **Provenance** shows which commits touched each file in a local comparison.
  **Agent Commits Only** filters the file list by recognised commit trailers.
  Trailers link commits to agents and cannot prove who wrote a particular line.
  When the commit list is truncated, the lens covers only the loaded commits.
- **Public API** compares top-level public functions in Rust `lib.rs` files
  and library sources under `src/`. It skips `main.rs`, `build.rs`, `tests.rs`,
  `src/bin/`, tests, benches, and examples. A changed signature is a reason
  to check callers. The lens reads declarations only. It does not evaluate
  conditional compilation (`#[cfg]`), follow re-exports, expand macros, or
  build the crate. Macro-generated declarations and downstream callers are
  outside this view.
- **CI workflows** traces literal `needs` dependencies in GitHub Actions.
  Arrows point from a prerequisite to the job that waits for it. Dashed
  arrows mark removed links. Select a changed job to see its source. Runtime
  conditions and matrix expansion can affect which jobs actually run.
- **Database schema** compares models and explicit relationships in a
  self-contained Prisma schema. Select a changed model to compare its
  fields before and after the change. The lens reads declarations only. It never
  connects to a database or runs a migration.

In this example, **Moved code** highlights four matching lines from
`plan.rs` at their new location in `release.rs`. Choose **Jump to Other End**
to see the original lines.

![The two previews connect the old and new locations of release_tag beside the diff](lenses.png)

The Public API and CI workflows views require a build with syntax support.
Large maps fall back to a list. A standalone patch may contain complete
additions or deletions that can still be compared.

**Manage Lenses** saves the switches across reviews. File comparisons read
up to 20 changed files per lens and up to 2 MiB per file. A patch alone
usually lacks the complete versions of a modified file. Open a Git
comparison to inspect those versions. The original patch stays available.

## Review scope

For a GitHub pull request or a local Git comparison, press `S` in the diff or
choose **Everything…** (**All…** when space is tight) in the Files sidebar to open
the **Review scope** picker (**Review Scope…** in the command palette). On
other sources, `S` opens the picker and explains why the review cannot be
narrowed. See [Design: Review scope](design.md#review-scope) for the picker's
interface behaviour.

**Commit Range…** compares the tree at **From** (excluded) with the tree at
**To** (included). **To** defaults to the open head. Both commits must belong
to the review history, and **From** must be an ancestor of **To** or the same
revision. Ranges require a complete commit list (up to 500 local commits).
**Since Last Review** can still work without the full list. Narrowed views are
read-only; choose **Everything** to return to your place.

### GitHub pull requests

Choose **Check GitHub** to read the available history. **Since Last Review**
uses the latest confirmed submission diffz saved for your account on that pull
request. Choosing it or a **To** revision queries GitHub again. diffz requires
verifiable comparisons with at most 250 commits and fewer than 300 files in the
selected diff; missing or inconsistent history, file details, or patch data can
also block a comparison.

### Local Git comparisons

Choose **Mark Review Done…** and confirm to record the open head locally. This
sends nothing and leaves file marks untouched. On a later head at the same
repository and base, choose **Continue Local Review…** to pick the earlier head
for **Since Last Review**. diffz checks ancestry before linking the reviews.

Local review history and ranges require Git with `--no-lazy-fetch` and
`--attr-source` (upstream Git 2.45 or later, or a build with both options) and
a non-shallow repository with the required objects available locally. Pinned
reads never fetch missing objects and never follow replacement objects or
grafts. With an older Git, you can still open and resume the full comparison.

**Mark Review Done…** and **Continue Local Review…** rebuild the saved patch
using its original commit IDs and current Git settings. If the rebuilt patch
differs, diffz leaves history unchanged. Switching branches can change
attributes or submodule settings; restore the original branch and settings or
open a fresh comparison. If replace refs or inherited `GIT_CONFIG_PARAMETERS`
affected the patch, reopen without those overrides, because pinned reads ignore
them.

### Hidden submodule pointers and attributes

Marking a review done records review of the full comparison, not every
intervening text edit. It also checks for hidden submodule pointers against the
base and, if linked, the current completed head of that chain. Without a link,
it checks every chain tip that is an ancestor of the open head at the same
canonical repository root and base, starting a separate chain and skipping
siblings and earlier tips that Git explicitly reports as missing locally. Other
read failures stop the check.

Missing tips stay in history and count toward both limits: **Continue Local
Review…** offers the latest 50 tips, and the unlinked check refuses to save
above 128 tips. Restore a missing commit locally to continue its chain, compare
from it, or advance a linked review. Raw pointer comparisons share a 32 MiB
limit, and the request has a 60-second deadline.

If Git hid a submodule pointer, check `diff.ignoreSubmodules` and
`submodule.<name>.ignore` in Git configuration and `ignore` in `.gitmodules`,
then reopen with the changes visible. A pointer can also revert to its base
value or be hidden by a rename. After completion refuses, choose **Done
Anyway…** to review each missing change locally, one at a time. Read each path
and its pointers (long paths take several steps; `\xHH` represents one byte).
**Acknowledge and Mark Done** re-checks the comparison and history before
saving. `Esc` discards acknowledgments. Opening a range or **Since Last
Review** never counts as completion.

For local **Commit Range…** and **Since Last Review**, diffz uses attributes
from the destination commit and includes changed submodule pointers. It ignores
system attributes and the configured attributes file. If `.git/info/attributes`
exists, diffz refuses the comparison because those rules can override committed
attributes.

## Publishing reviews

On a local comparison or patch, **Done** closes the review and keeps the
summary on this device. On a hosted review, select a draft beside the diff
to see its source lines on wide windows. Choose **Back to drafts** from the
confirmation to return to the diff without sending anything.

Comments and review summaries stay local drafts in SQLite until you publish
them. Publishing is off by default. Start diffz with `--allow-github-writes`
for GitHub, `--allow-gitlab-writes` for GitLab, or `--allow-entire-writes` for
Entire. Open **Review** (**Preview Review** in the File menu) and confirm the
preview to send it. The outbox tracks each send so you can check an interrupted
batch without sending it twice.

On an Entire Change, **Approve** leaves draft comments local. **Publish
findings** sends a summary, low-severity findings, or both. Review the list of
drafts that stay local before confirming. See [Publishing on
Entire](entire.md#publishing) for location rules and recovery.

The comment composer writes Markdown. Its toolbar inserts headings, emphasis,
quotes, code, links, lists, and checklists around the selection, and Preview
renders the comment. Type `/` to insert a table with chosen dimensions, a code
block with a language, a quote of the selected source line, or a saved reply.
You can save the current comment as a reply from that menu; saved replies live
with your local settings.

On GitLab, you can publish single-line and multi-line diff comments, review
summaries, approvals, and change requests. Multi-line comments must stay on one
side of a single diff hunk. GitLab controls whether a change request blocks
merging according to its plan and project settings.

## Keyboard shortcuts and navigation

macOS uses `Cmd`; Linux uses `Ctrl`. Press `F1` anywhere inside diffz (or `?`
from the diff or file tree) to open the shortcut list.

| Action | Shortcut |
| --- | --- |
| Keyboard shortcuts | `?` / `F1` |
| Command palette | `Cmd K` |
| Open a diff source | `Cmd O` |
| Open address from clipboard (outside a text field) | `Cmd V` |
| Cycle among recent reviews | `Cmd Shift O` |
| Search the loaded diff | `Cmd F` |
| Open review scope from the diff | `S` |
| Show or hide the file tree | `Cmd B` |
| Show or hide the overview panel | `Cmd I` |
| Next / previous file | `]` / `[` |
| Next / previous hunk | `N` / `P` |
| Toggle soft wrap | `Alt Z` |
| Toggle split view | `Cmd Alt S` |
| Toggle prose rich view | `Cmd Shift R` |
| Show or hide word marks inside rich diff blocks | `Cmd Shift I` |
| Draft a comment on selected lines, or the whole file when none are selected | `C` |
| Draft a comment for the whole file | `Shift C` |
| Copy selected source | `Cmd C` |
| Preview review | `Cmd Enter` |
| Check for a newer revision | `Cmd R` |
| Larger / smaller text | `Cmd =` / `Cmd -` |
| Close open panel or drop selection | `Esc` |
| Move focus between panes | `Tab` |

Scrolling stops at a file's first and last line. Lift your finger and scroll
again in the same direction to fill the edge indicator and move to the
neighbouring file. Touchpad flicks coast with inertia on Linux as well as
macOS. Click `+` in the gutter to start a comment anchored to that line.

## Related guides

- [Installation](install.md) · [Linux packages](linux.md) · [Entire setup](entire.md) · [Themes](themes.md)
- [Extensions](extensions.md) · [Design](design.md) · [Performance](performance.md) · [Releases](releasing.md)
