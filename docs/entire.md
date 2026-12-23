# Entire support

Diffz opens a repository Change within an [Entire](https://entire.com) Trail
using your Entire CLI login. It uses `curl` to fetch source context without
reformatting the file. [Publishing](#publishing) is off by default.
The initial integration covers Entire-hosted repositories and GitHub mirrors.
It does not yet cover every Entire feature; the remaining work is listed
under [Roadmap](#roadmap).

The initial opening workflow is tracked in
[#176](https://github.com/zzwong/diffz/issues/176), and authenticated diff and
source loading in [#177](https://github.com/zzwong/diffz/issues/177).

## Setup

Install the [Entire CLI](https://docs.entire.com/installation) and `curl`, and
make both available on the path used to launch Diffz. With Homebrew on macOS:

```sh
brew install --cask entireio/tap/entire
curl --version
entire version
entire login
diffz --doctor
```

On Linux, install `curl` with your distribution's package
manager, then use Entire's official installer:

```sh
curl -fsSL https://entire.com/install.sh | bash
entire version
entire login
diffz --doctor
```

Use `entire login --device` where a browser cannot open directly. The minimum
CLI version is **v0.12.2**. The reference version for the [live checks](#tested-with)
is **v0.13.7**.
`--doctor` checks external tools, not access to a particular repository.
A successful login must still have permission to read the selected repository.
Opening a bare project Trail also needs permission to inspect that project;
an explicit Change URL uses repository reads instead.

Diffz reads your existing login context. It does not run `entire enable`, install
capture hooks, create a mirror, clone a repository, or publish a Change. You do
not need to enable session capture to review a Change.

## Open a Change

Use the URL for one Change in a Trail:

```sh
# A repository hosted on Entire.
diffz --trail 'https://entire.com/et/acme/-/trails/42/changes/widget/7'

# A GitHub repository mirrored on Entire.
diffz 'https://entire.com/gh/acme/-/trails/42/changes/widget/7'

# Inspect the loaded snapshot without opening a window.
diffz --inspect --trail 'https://entire.com/et/acme/-/trails/42/changes/widget/7'
```

The examples use placeholder project, repository, and review numbers. Copy the
actual Change URL from Entire. The Open panel and clipboard opening recognize
the same addresses. Existing-window handoff and saved-review resume use the
same source as a terminal launch.

| URL component | Meaning |
| --- | --- |
| `entire.com` | Current Entire web host. Older `entire.io` links are also accepted. |
| `et/acme` | An Entire project named `acme`. |
| `gh/acme` | A GitHub owner namespace mirrored on Entire. |
| `-/trails/42` | Project Trail number 42. |
| `changes/widget/7` | Change number 7 in repository `widget`. |

Earlier repository-scoped URLs such as
`https://entire.com/gh/acme/widget/trails/7` also identify one Change. Use a
clean HTTPS link: credentials, custom ports, and query parameters are rejected.
If a copied link includes tracking or redirect query parameters, remove that
query before opening it. This integration targets Entire's production hosts;
custom or staging API origins are not accepted.

A project Trail and its repository Changes have different numbers. A Trail can
contain several Changes, even in different repositories. A URL such as
`https://entire.com/et/acme/-/trails/42` opens directly only when the response
identifies one accessible Change without reporting a partial result. Otherwise
the desktop Open panel offers a paged list of readable repository Changes,
with a notice when membership may be access-filtered. Choose a row with the
mouse or Up/Down and Enter. Back returns to the Open form; Esc cancels. The
current review remains unchanged until the selected Change finishes loading.
The noninteractive CLI still asks for a specific Change URL and lists available
URLs; it never silently chooses the first repository or combines unrelated diffs.

An Entire Change in a GitHub mirror is still opened through Entire. Its number
is not treated as a GitHub pull request number. This also matters for
Entire-only branches that have not been forwarded to GitHub.

### Review a Change

Select the Change title in the **Files** sidebar to read the Trail intent
and full description. With the sidebar hidden, choose **Files** below the
diff to pick another file. **Mark Reviewed** and **Review** stay in the
toolbar.

In **Comments**, choose **Load** to read findings on this Change and
discussions on the parent Trail. Select a discussion to read its messages.
Expand a finding below its line for a preview, then choose **Open** for details.
In a narrow reader, use the gutter mark instead. To see feedback grouped by
code version, set the **Findings** filter to **All** and expand **Stale
findings**. Those findings stay off the current diff.

### Local repositories

An existing local checkout works with Diffz's normal Git commands, regardless
of where it is hosted:

```sh
diffz --git /path/to/checkout --base main
diffz --staged /path/to/checkout
diffz --worktree /path/to/checkout
```

These commands read local Git data. They do not fetch or require an Entire
login. Cloning, fetching, and configuring an `entire://` remote remain normal
Git/Entire CLI operations you perform separately.

A `--git` review lists its commits, and a commit whose message carries an
`Entire-Checkpoint` trailer shows an "Entire checkpoint" chip. The chip comes
from the trailer alone: Diffz does not call the Entire CLI or API for it, and it
does not read `.entire/metadata` or the checkpoint refs. The
[commit list section](usage.md#commits-in-a-local-comparison) covers the rest.

## Scope of this integration

- Load one selected Change, with its title, state, and diff.
- Use the project and repository's assigned API regions, rather than assuming
  that all repositories live in the login account's home region.
- Keep the loaded review as a snapshot and use the existing refresh workflow
  to look for later work.
- Show gates and external CI checks included in the selected Change's detail,
  with their saved status, non-blocking labels, and safe HTTPS details links.
  Missing, stale, or unknown evidence does not become a passing result.
- Show the parent Trail's title and intent above the Change description, and
  each reviewer's state, with approvals on an older head marked stale. The
  approval history is read when you expand it. On a GitHub mirror, a note says
  that Entire approvals do not count as GitHub reviews.
- Switch to another Change in the same Trail with the "Switch to another Change
  in this Trail" command or the Trail's "Other Changes…" button. The chosen
  Change opens as its own review; drafts stay with the Change they were
  written on.
- List up to ten indexed sessions linked to the captured comparison in the
  overview's Sessions tab, with their agents, models, activity times, and
  copyable IDs. Partial or inaccessible session history is identified;
  transcripts are not fetched. "Open Change in Entire", in the command palette
  and below the list, opens the Change on Entire, where the full session
  records live.
- Read source context for the selected snapshot without rewriting JSON file
  formatting during transport.
- List the Change's findings and threads and the parent Trail's discussions
  when you choose **Load** in **Comments**. Rows are grouped by file and show kind, author, message count and
  last activity; findings also show severity, status and Entire's stale mark.
  Selecting a row reads its messages, and a finding's suggested change is shown
  read-only. Filters separate agents and automation from people. The default
  shows open findings that are not stale.
- Place a loaded finding on the diff when its location provably matches the
  code on screen. It shows as a gutter mark on the new side of its lines, in
  its severity's color, opens in the line panel, and is listed in the
  Annotations tab with the source `entire`. A file-level finding marks its
  file. Every other finding row says why it is not on the diff. Findings on the
  whole Change stay in their own group. **Hide from diff** removes the marks
  and inline previews. Both follow the filters in Comments. See
  [Findings on diff lines](#findings-on-diff-lines).
- Keep comments as local drafts, export them, or preview findings and approvals
  when you enable publishing for this launch.

Open, draft, closed, and merged Changes can be read when Entire supplies the
complete immutable revision set. A terminal Change does not need its former
branch to exist. An unindexed or incomplete snapshot reports a loading error
rather than substituting the current branch tip.

Standalone Entire commit and compare URLs, immutable source-line permalinks,
moving findings from older code versions onto the displayed head, full
review/CI history, and checkpoint transcripts are not part of this initial
workflow.
`--compare` continues to accept the GitHub and GitLab forms described in
[Comparing two refs](usage.md#comparing-two-refs). The absence of session or
review details in Diffz is not evidence that Entire has none.

## Publishing

Start diffz with `--allow-entire-writes` and open **Review** on a Change.
The flag applies to this launch only. If a running window lacks permission,
quit it and start again with the flag. Opening and refreshing a Change only
read from Entire. You must confirm the preview in the window to publish.

- **Approve** records your approval for the exact head shown in the preview.
  You can include a summary. Draft comments stay local.
- **Publish findings** sends a summary, findings, or both. Each comment becomes
  a low-severity finding under your account and counts toward the repository's
  Findings gate. On a GitHub mirror, findings go to Entire only and do not
  appear on the GitHub pull request.

On wide windows, select a local draft in **Review preview** to see its
source beside the summary. Choose **Continue…** (**Continue to Review** in
narrow windows). Check the account, repository, revision and text before
confirming. In a wide window, **Back to drafts** returns to the diff without
sending anything. File comments require a file at the reviewed head.
Lines and ranges must be on the new side of one hunk. The preview lists drafts
that stay local and explains why. If all drafts stay local, add a summary or
a finding on the reviewed head before you can confirm.

You can send up to 100 findings at once. Entire can set a lower limit.
Diffz limits the encoded request to 2 MiB, including the summary, comments
and selected text, so it can check the full batch after a lost response.

Diffz checks your account, the Change and its revisions before sending. If
the head moved, choose **Refresh** and prepare a new preview. For findings,
diffz starts a review at the displayed comparison base and head, checks the
returned revision and batch limit, then saves the review ID before sending
the batch. Approval uses a separate request with the expected head. If
Entire refuses an approval without reporting a head mismatch, check whether
approvals are enabled for the Change.

If the outbox shows **Result unknown**, choose **Reconcile**. This reads
Entire without resending, even after a restart with publishing off. Diffz
checks the saved review ID, summary and all findings across pages. The
review and every finding must identify your account. For approvals, diffz
looks for one new approval by your account on the reviewed head with the
same message. If the start response was lost, there is no review ID to
check. Incomplete or ambiguous evidence leaves the operation unresolved
and blocks another send for the same Change and account.

## Authentication and data routing

This section records the integration contract for maintainers. Entire has a
control plane called Core and regional data APIs. A project Trail and a
repository Change need not share the same API region. Diffz reads
`GET /api/v1/me` on Core to verify the acting account.

1. An explicit Change URL already identifies the repository and Change number,
   so it uses repository reads directly. A bare project Trail first calls
   Core's `GET /api/v1/project-resolver/{forge}/{project}`. Diffz validates the
   returned project reference and its `apiUrl`, `primaryProcessingCell`, and
   `region`, then reads
   `GET /api/v1/{forge}/{project}/trails/{number}?project_id=PROJECT_ID&intent_document=true`
   on the assigned project host.
   It selects one Change only when the result is explicitly complete and
   unambiguous. For an explicit Change URL, the same two reads run after the
   Change detail names its parent, only to show the Trail's intent. If they
   fail, or return a Trail other than the named parent, the Change opens
   without an intent block and without an error.
2. Resolve the repository with the exact forge-qualified Core directory filter
   `GET /api/v1/repos?filter=et/PROJECT/REPO` or its `gh/OWNER/REPO` equivalent.
   Verify the returned namespace/provider and canonical repository name. A
   name-only lookup is insufficient: a native `et` repository and a `gh` mirror
   can share the same owner/repository spelling. This bounded lookup does not
   enumerate the account or follow pages. A nonempty `nextPageToken`,
   `truncated: true`, or `candidatesIncomplete: true` fails as incomplete instead
   of selecting a partial result.
3. Match `repos[].primaries.processing` to exactly one `placements[].id`,
   require that placement to be ready, and use its `apiBaseUrl`. If that optional
   field is absent, read the authenticated Core `GET /api/v1/clusters` catalog
   (at most 1 MiB and 1,024 entries). Match the placement's cluster slug, or,
   when that slug is absent from the catalog, its exact cell label in a trusted
   catalog URL. Require one match and a trusted HTTPS `apiUrl`; never select
   the default region or another ready placement. An explicitly malformed
   inline origin still fails instead of enabling fallback. Read the
   repository Change at `GET /api/v1/repos/{placement}/changes/{number}`.
   Validate its identity and any selected parent Trail, including the exact
   `parent.path` of `/api/v1/{forge}/{project}/trails/{id}`. A current Change URL
   must match the returned parent number and namespace. A legacy URL with a
   discoverable, valid parent is canonicalized to the current Change URL; an
   absent parent does not prevent a legacy repository-scoped read.
4. Use the ID form each regional operation requires. Git-data paths such as
   `/api/v1/git/repos/{repoId}/diff` require a placement ULID. A project ID,
   project Trail ID, repository Change number, and public `repo_…` repository
   identity are not interchangeable with that ULID. Recheck the repository,
   account, Change pins, and any selected project membership before installing
   the snapshot.

Repository Change reads no longer use the deprecated
`/api/v1/repos/{placement}/trails/{number}` API family. Project Trail reads and
browser links containing `/trails/` are unchanged.

The primary can have `status: "ready"`. Selecting any ready mirror, or looking
for `status: "processing"`, does not establish the processing primary. If the
assigned host cannot be resolved or its identity is missing, fail with an actionable routing error;
do not fall back to a guessed US or home-region endpoint.

`entire api --to core` uses the selected login's Core. `--to cell` alone uses
the account's home cell; the adapter must supply the validated repository or
project host through `ENTIRE_API_BASE_URL` for region-specific reads. Paths
remain relative to that host. It must not forward credentials to arbitrary
hosts derived from pasted URLs or follow cross-host redirects with a bearer.

The user's account and repository permissions govern reads, including private
repositories. The published Git-data API requires a bearer with pull access;
a public web page does not establish an anonymous API contract. Diffz uses the
own-account workflow, which does not require registering an Entire plugin.

### Review revisions and approvals

Entire can reuse a code version created by a push. If the start response or
a review snapshot returns `base_sha: null`, diffz reads
`GET /api/v1/repos/{placement}/changes/{number}/reviews/{review_id}/diff`
once per check, with a 32 MiB response limit. The code version ID, comparison
base and head must all match. Diffz also checks the head on the original
response and each snapshot page. If verification fails, diffz stops before
sending findings or leaves an uncertain result unresolved.

Diffz sends `approve` and accepts `approved` or `approve` in the response
and approval history. The commit and message must match the preview. An
HTTP 409 indicates a moved head only when the error code or type identifies
`approval_head_mismatch`. Other conflicts can mean approvals are disabled.

### Diff and source context

The adapter uses these published Git operations on the selected region:

| Operation | Path and query |
| --- | --- |
| Resolve missing base revisions | `/api/v1/git/repos/{repoId}/merge-base?commitA=BASE_REF&commitB=HEAD` |
| List changed files | `/api/v1/git/repos/{repoId}/compare?base=BASE&head=HEAD&includeStats=true` |
| Read the unified diff | `/api/v1/git/repos/{repoId}/diff?base=BASE&head=HEAD` |
| Read a source file | `/api/v1/git/repos/{repoId}/raw/{PATH}?ref=REVISION` |

Diffz encodes each query value and the raw-file path. When Change detail
supplies `base_sha`, `head_sha`, and `merge_base_sha`, Diffz uses those commits
directly, even if the branch has since disappeared.

On open and draft Changes, `base_sha` or `merge_base_sha` can be null or
absent. Diffz then asks the regional `merge-base` endpoint to resolve the
`base` branch against `head_sha`. The first entry in `resolvedSHAs` pins the
base tip and the second must match the head. Diffz uses `mergeBaseSHA` as the
comparison base. Any supplied pins must agree. Terminal (`closed` or `merged`)
Changes must supply pinned commits directly. Diffz rechecks all three commits
before installing the snapshot and around on-demand reads.

A `compare` response with `truncated: true` cannot be presented as an exhaustive
changed-file list.

Metadata and unified diff text can pass through `entire api`. Source files
need a different path: in v0.12.2, `entire api` pretty-prints every response
whose body is valid JSON, even when the endpoint is returning a source file.
Using that output would alter whitespace and trailing newlines in JSON source.
Diffz obtains the login bearer through `entire auth token` and passes it to
`curl` through standard input to fetch the raw response. Metadata and diff
reads hand the same token to `entire api` through the `ENTIRE_TOKEN`
environment variable of that one process. The token is not a command-line
argument, URL parameter, log line, or part of a stored snapshot. Fetching
context must preserve the source bytes before the reader processes them.

### Read failures

When a read fails, Diffz names the cause from the HTTP status and, for a 404,
the problem `type` that the regional OpenAPI publishes for Git reads. It reads
nothing else from an error body, so server text never appears in a message.

| Response | What Diffz reports |
| --- | --- |
| 401 | Entire did not accept the login; run `entire login`. |
| 403 | Entire denied the login access to the repository or project. |
| 404 `git-read/ref-not-found` | A branch or commit the Change needs is gone, or the repository has no commits yet. |
| 404 `git-read/object-missing` | Entire's replica has not caught up yet. |
| 404 `git-read/repo-gone` | The repository is empty or deleted. |
| 404 `git-read/path-not-found` | The path does not exist at the captured revision. |
| Raw-file 404 with `Entire-Path` and no problem body | The file does not exist at the captured revision. |
| Any other 404 | The resource does not exist, or the login cannot read it. |
| 429 | Entire is rate limiting the reads. |
| 503 | Entire is unavailable, or its code host is rate limiting it. |
| Other 5xx | Entire could not answer; try again later. |

A replica-lag 404 is read again after 1 second, then after 2 more. A 429 or 503
is read again after its `Retry-After` delay, when the header gives a number of
seconds; an HTTP date is not used. Each read makes at most three attempts and
waits at most 10 seconds in total. A `Retry-After` that would pass that budget
ends the read at once, and the message says when a later try may work. A 401,
403, or any other 404 is never read again. During capture, a delayed read is
sent again only while the Change detail still has the same pins. If the Change
has moved, capture starts over at its new head, as it does when the final pin
check finds movement. That Change detail read is itself retried within its own
10-second budget, so one delayed read during capture can wait longer than 10
seconds in total, and a capture repeats its reads on each pass.

On CLI 0.13.7, `entire api --include` writes the status line and headers to
stderr and the body to stdout. The raw-file read asks `curl` for the same split
with `--dump-header /dev/stderr`, so the source bytes on stdout stay exact.

Opening another source, cancelling a load, or closing the window stops a
context expansion's `entire` and `curl` processes at once, including during a
retry wait.

### Gates and CI context

The Change detail's `mergeability` object carries `head_sha`, `gates`, and
`checks`. The gate/CI overview reads this object without making extra network
requests. Its head must match the snapshot before any result is used. A gate
must have current head and evaluation pins before a passing outcome is shown;
stale reasons, an in-flight evaluation, inconsistent outcomes, and unknown
statuses remain pending or unavailable.

CI runs are meaningful only when `checks.availability` is `available`. A
completed run with the explicit `success` conclusion is shown as passing;
neutral, skipped, cancelled, and unknown results are not converted to success.
Missing required checks can appear as queued placeholders even when CI evidence
is unavailable. Diffz preserves those pending placeholders and explains the
availability limit. Gate and check results do not create a human review
approval or a locally inferred merge decision.

### Trail intent, reviewers and approvals

The Trail intent is `intentDocument.text_snapshot` from the project Trail
detail, or its plain `intent` when the document is absent. Like the Change
description, it is kept as Entire returned it. A Change whose parent Trail
cannot be read shows no intent block.

Reviewer states come from `reviewers[]` in the Change detail that pins the
snapshot, so they need no extra request. Each row keeps `login`, the
identity's `display_name`, `status` as written and `is_approval_stale`. Only
an `approved` status that is not stale is shown as an approval. Unknown
statuses are shown with underscores as spaces, never as an approval. A row that
cannot be read is left out with a notice.

The approval history is read from
`GET /api/v1/repos/{placement}/changes/{number}/approvals` when you expand it,
with the same account and Change pin checks as the discussion reader. The
displayed history stays in memory. Before sending an approval, the outbox
reads the history separately and saves the existing approval IDs so it can
exclude them during reconciliation. The route declares no
pagination, so the list is shown as returned, with no completeness claim. An
event on a commit other than the displayed head is labelled "on an earlier
commit". A failed read, including a 404, shows a notice under Reviewers and
leaves the review usable.

Approvals do not prove that they count toward the Human Review gate, so diffz
never derives a merge decision from them. The overview's decision stays unset
for Entire Changes, and each gate keeps its own state and reason.

The Trail picker command reads the parent Trail's Change list again with the
same discovery rules as a bare Trail link, including the access-filtering
notice. It always shows the list, even for a Trail with one Change.

### Session summaries

An optional read requests
`/api/v1/repos/{placement}/sessions?base=MERGE_BASE&head=HEAD&limit=10` with the
snapshot's immutable revisions. It happens before the final identity rechecks.
The overview's Sessions tab shows at most ten sessions, each with its agent,
model, last activity time (or its start time when last activity is absent),
and a shortened ID that can be copied. The saved review keeps only those
fields. It does not retain prompts, session display names, or full response
objects, and it does not fetch transcripts.

One line above the list says how complete it is:

| Line | When |
| --- | --- |
| All indexed sessions for this range | Entire reports complete history and no further page. |
| More sessions exist; showing N | Entire returned a continuation cursor or more rows than requested, and at least one row is usable. diffz does not read further pages. |
| Session history is incomplete | History is still indexing or in an unknown state, the session branch or source is missing, a row is malformed or duplicated, or there is a continuation cursor but no usable row on the page. |
| Session metadata is unavailable | The read failed, access was denied, the response was malformed, or it named another repository. |

An empty complete result reads "Entire reports no indexed sessions for this
range. This does not rule out unrecorded work." It is the only state that reads
as empty. A failed or unauthorized optional session read leaves the diff
usable; cancelling the overall load still cancels it.

"Open Change in Entire", in the command palette and below the list, opens the
Change detail's `url` when Entire supplies an HTTPS link on the review's host,
and the Change address otherwise.

Under **Sessions**, **Checkpoints** groups activity by commit. Select a
checkpoint to filter **Files** to the paths it touched. Select a path under
the checkpoint to jump to it. Select the checkpoint again or choose **Clear**
in the sidebar to remove the filter. Diffz lists paths outside the diff
separately. A **session** badge means a checkpoint touched that file. A
missing badge does not rule out unrecorded work.

Diffz loads checkpoints separately and keeps them in memory only. Entire
reviews saved by v0.4.2 and earlier can still show session details under
**Checks**. Refresh the review to load the session summaries in **Sessions**.

## Verification

Automated contract tests verify URL parsing, subprocess arguments, routing
responses, diff loading, raw-file preservation, publishing and recovery
without a real account. The fake CLI in
`crates/adapters/tests/support/fake_entire.py` uses redacted responses from
a two-Change Trail on Linux with Entire
CLI **0.13.7** (#182). The captured scenario replays the responses unchanged,
including the diff and the raw JSON file read through the fake curl. Other
scenarios add cases such as pagination, indexed sessions and access failures.

The capture date and CLI version in
`crates/adapters/tests/fixtures/entire/manifest.json` apply to every listed
file. Run `cargo test -p diffz-adapters --test entire --locked` to check the
inventory, redaction and reader. To check private names too, set
`DIFFZ_FIXTURE_DENYLIST_FILE` to a file outside the repository with one literal
name per line. Matching ignores case.

The first live pass caught null `base_sha` and `merge_base_sha` on open
Changes (fixed in #407 / #409). The initial offline test mapped the user to
root with `unshare -Urn`, so Entire could not read the user's login. The
follow-up preserved the user's ID and isolated only network access.

Cases still **not qualified** live are:

- A GitHub mirror on Entire (including an Entire-only branch), a repository in
  a processing region outside the account's home region, and a large diff.
- Findings from a review agent.
- Naturally expired tokens, revoked access mid-session, unavailable processing
  placements, and retryable replica lag.
- macOS desktop GUI sessions for Entire reviews.

### Tested with

| CLI version | diffz commit | Date | Platform | Case | Outcome |
| --- | --- | --- | --- | --- | --- |
| `0.13.7` | `e8a34fe7` | 2026-12-20 | Linux | Live contract suite (`entire_live`, 8 checks) on open Change (rename, delete, deliberate JSON, Rust) + 2-Change Trail | Passed (8/8; 0 Deprecation/Sunset headers) |
| `0.13.7` | `e8a34fe7` | 2026-12-20 | Linux | Live contract suite (`entire_live`, 8 checks) on merged Change after `--delete-branch` (binary PNG, CRLF, no final newline) | Passed (8/8) |
| `0.13.7` | `92473d19` | 2026-12-20 | Linux | `diffz --inspect --trail` on both Changes (file list, rename, delete, binary, deliberate JSON, CRLF, no final newline, gates, Trail intent, sessions) | Passed; diffs matched `git diff <merge-base>..<head>`, gates matched `entire trail show --json`, session count `0` (capture disabled -> `coverage: incomplete`) |
| `0.13.7` | `92473d19` | 2026-12-20 | Linux (Xvfb) | GUI open via Change URL argument, Open-panel Change URL, and bare Trail URL (2-Change picker with Up/Down/Enter) | Passed |
| `0.13.7` | `92473d19` | 2026-12-20 | Linux (Xvfb) | On-demand Comments load of human finding (`entire trail finding add`), diff-line placement, and raw context expansion (`Show N above` via `curl`) | Passed (placed on diff line with gutter mark; added 8 unchanged lines) |
| `0.13.7` | `92473d19` | 2026-12-20 | Linux (Xvfb) | Local draft save, quit, relaunch, and saved-review resume; push new commit + Refresh | Passed (draft persisted across restart; old snapshot stayed pinned and Refresh offered the new head) |
| `0.13.7` | `92473d19` | 2026-12-20 | Linux | Merge Change with `--delete-branch` and reopen via `--inspect --trail` | Passed (post-merge Change detail supplied pinned `base_sha`/`merge_base_sha`) |
| `0.13.7` | `f1081127` | 2026-12-20 | Linux | Failure: `entire` missing from `PATH` | Passed: `Install Entire CLI 0.12.2 or newer, then run entire login.` |
| `0.13.7` | `92473d19` | 2026-12-20 | Linux (Xvfb) | Failure: `curl` missing from `PATH` during context expansion | Passed: `Install curl to read byte-exact Entire source context` |
| `0.13.7` | `f1081127` | 2026-12-20 | Linux | Failure: signed out (`ENTIRE_CONTEXT` set to unused context) | Passed: `Entire authentication failed. Install Entire CLI 0.12.2 or newer and run entire login.` |
| `0.13.7` | `f1081127` | 2026-12-20 | Linux | Failure: unreadable / nonexistent repository Change URL | Passed: `Entire could not resolve one accessible repository with this forge-qualified name` |
| `0.13.7` | `82983d92` | 2026-12-20 | Linux | Open a Change and expand source context offline (`unshare --user --map-current-user --net`) | Passed. Both reported `Entire API read failed. Check entire login, CLI 0.12.2 or newer, and network access.` |
| `0.13.7` | `82983d92` | 2026-12-20 | Linux | Select diff lines on a live Change and choose **Export selected context** | Passed. The export dialog showed the selected range and created a private JSON file. |
| `0.13.7` | `9ac3ef9f` | 2026-12-21 | Linux | Opt-in publishing and approval ([#181](https://github.com/zzwong/diffz/issues/181)) | Two low-severity findings left the Findings gate passing. A changed head blocked sending. Approval succeeded on the new head. Read-only reconciliation confirmed simulated unknown outcomes. |
| `0.13.7` | `63c0b834` | 2026-12-22 | Linux | `--inspect --trail` and all eight live checks on two open Changes and one merged Change | All three opened. All 24 checks passed with fresh clones and a two-Change Trail. Discovery flagged possible partial access. |
| `0.13.7` | `63c0b834` | 2026-12-22 | Linux (Brave) | [Signed-in web checks](https://github.com/zzwong/diffz/issues/182#issuecomment-7942823692) | Confirmed the inline human finding, line comment editor, Timeline, empty Sessions view, commit URL and selected-line URL. |
| `0.13.7` | `d4d3a42a` | 2026-12-23 | Linux | [Interrupted publish](https://github.com/zzwong/diffz/issues/181) | Killed the service after HTTP 200 on the findings batch, before it read the response. Restart recovered `UnknownOutcome`. Reconcile returned `Confirmed` with no new POST. One draft produced one finding. |
| `0.13.7` | `d4d3a42a` | 2026-12-23 | Linux | Approve with the gate disabled, then enabled | First attempt reported “Entire refused the approval (HTTP 409). Approvals may be disabled or unavailable for this Change.” A new approval with the gate enabled matched the reviewed head. |
| `0.13.7` | `d4d3a42a` | 2026-12-23 | Linux (Xvfb) | One Change with a finding, a standalone discussion and an indexed synthetic session | Comments omitted the Trail discussion ([#426](https://github.com/zzwong/diffz/issues/426)). Sessions showed one row and “Checkpoints unavailable” ([#427](https://github.com/zzwong/diffz/issues/427)). |
| `0.13.7` | `a114ccab` | 2026-12-23 | Linux (Xvfb) | Same signed-in Change after both fixes | Comments showed the line 2 finding and opened the standalone message. Approval history showed the approved commit. Sessions matched the CLI's one session. Selecting its checkpoint filtered Files to the one touched path. |
| `0.13.7` | `a114ccab` | 2026-12-23 | Linux | Live contract tests with the Change, its clone and a two-Change Trail | Passed all eight checks. Discovery reported possible partial access. |

The December 21 run simulated a lost response by restoring an outbox entry.
The December 23 run interrupted a live request in a separate private repository.
Only synthetic session data was uploaded. The approval event was visible in
history even though the reviewer row still showed Pending. A recorded approval
does not by itself satisfy the gate.

### Live contract test

`crates/adapters/tests/entire_live.rs` checks that the installed Entire CLI and
Entire's API still have the shapes the adapter reads. The eight live checks
need a signed-in CLI and network access. They run only with `--ignored` and
`DIFFZ_ENTIRE_LIVE=1` set.

```sh
DIFFZ_ENTIRE_LIVE=1 cargo test -p diffz-adapters --test entire_live -- --ignored
```

Without further variables it checks the CLI version against the reference
version, the `entire api --include` output split, the login token, and the Core
cluster catalog routing, and looks for `Deprecation` or `Sunset` headers on
`/api/v1/me` and `/api/v1/clusters`. Optional variables add more reads:

| Variable | Adds |
| --- | --- |
| `DIFFZ_ENTIRE_LIVE_CHANGE` | A Change URL to open. Set it with `DIFFZ_ENTIRE_LIVE_CLONE`. |
| `DIFFZ_ENTIRE_LIVE_CLONE` | A local clone that has the Change's base and head commits. The Change's file list and statuses must equal `git diff --name-status`, and each text file's source must equal the clone's blob. |
| `DIFFZ_ENTIRE_LIVE_TRAIL` | A project Trail URL whose discovery must list at least two Changes. |

The header check covers every route these reads use, including `merge-base`
and raw source when needed.
A check whose variables are unset returns early and reports as passed. Add
`--nocapture` after `--ignored` to see which checks were skipped.
A failure names the check and the CLI version. It never prints a response
body, stderr, a token, or account data.

## Roadmap

The [Entire integration](https://github.com/zzwong/diffz/issues/175) covers
the Trail picker, findings, discussions, approval history, session summaries
and per-file checkpoints. See [Linux verification](https://github.com/zzwong/diffz/issues/182)
and the [live results and limits](#verification). [Publishing](#publishing)
requires an explicit launch flag.

[Hosted commit and compare browsing](https://github.com/zzwong/diffz/issues/180)
is outside this scope. Use local Git reviews in a clone for those cases.

## Research baseline and primary sources

Contract research was performed on **2026-11-05** against the public
documentation and OpenAPI specification, plus **Entire CLI v0.12.2**, commit
`c4f103d8dfed1f1549db9b2c793f2d7e10f65eb8`. The CLI tag is pinned; the web
documentation and server specification can change. These sources establish
the intended contract, not a claim of authenticated runtime verification.

For [#234](https://github.com/zzwong/diffz/issues/234), the published regional
OpenAPI 0.1.0 identifies the `/changes/` routes as current. The installed CLI
reports **v0.13.7**; its [generated Core client](https://github.com/entireio/cli/blob/ce4ef666e74a9f0a31df8f3e6b968b1fb8a2bf6c/internal/coreapi/oas_client_gen.go)
uses the published [project resolver](https://docs.entire.com/api-reference/control-plane/projects/resolve-a-canonical-project-reference)
in place of `/api/v1/projects/resolve/{forge}/{project}`. Live signed-in runs
under [#182](https://github.com/zzwong/diffz/issues/182) confirmed that
`/changes/` responses supply `parent.path` as
`/api/v1/{forge}/{project}/trails/{id}` and leave `base_sha`/`merge_base_sha`
null on open Changes until merged (#407).

| Subject | Primary source |
| --- | --- |
| Installation and login | [Installation](https://docs.entire.com/installation), [Authentication](https://docs.entire.com/guides/api/authentication) |
| Hosting and mirror identities | [Repositories](https://docs.entire.com/guides/repositories/repository), [Mirrors](https://docs.entire.com/guides/repositories/mirrors) |
| Project Trail / repository Change model | [Trail CLI reference](https://docs.entire.com/cli-reference/trail), [v0.12.2 architecture](https://github.com/entireio/cli/blob/v0.12.2/docs/architecture/project-trails-cli.md) |
| Assigned-region routing | [Regions and routing](https://docs.entire.com/guides/api/regions-and-routing), [v0.12.2 project resolver](https://github.com/entireio/cli/blob/v0.12.2/cmd/entire/cli/project_trail_target.go) |
| API discovery and schemas | [API guide](https://docs.entire.com/guides/api/getting-started), [documentation index](https://docs.entire.com/llms.txt), [regional OpenAPI](https://docs.entire.com/openapi/regional.json) |
| Git diff and raw contents | [Unified diff](https://docs.entire.com/api-reference/git/repositories/get-unified-diff), [raw file](https://docs.entire.com/api-reference/git/repositories/get-raw-file-by-path) |
| CLI output and routing behavior | [v0.12.2 `api_cmd.go`](https://github.com/entireio/cli/blob/v0.12.2/cmd/entire/cli/api_cmd.go) |
| Session metadata and coverage | [Sessions in a repository](https://docs.entire.com/api-reference/sessions/sessions/sessions-in-a-repository) |
| Checkpoint storage and privacy | [Session storage](https://docs.entire.com/guides/checkpoints/checkpoint-storage), [separate checkpoint repository](https://docs.entire.com/guides/checkpoints/store-checkpoints-in-another-repo) |

### Typed Change discovery (adapter API)

`EntireReader::choices` reads a bare project Trail into `TrailChoices` without
loading a diff. It exposes readable repository/Change labels and the explicit
partial-access marker. Empty or partially visible membership is not evidence
that the Trail has no other Changes. Duplicate identities and malformed rows
are rejected rather than silently omitted.

`EntireReader::snapshot_choice` opens one index from that immutable result. It
rechecks the account, project identity/routing, selected Change ID and repository
placement before diff capture and retains the normal end-of-capture identity
checks. Callers must pass the typed result, not reconstruct a choice solely from
its display URL. An account change or replaced/removed choice requires fresh
discovery. These APIs do not publish reviews or retain authentication tokens.

The provider/service boundary carries these choices as an opaque in-memory
handle. The desktop picker opens through that handle rather than rebuilding a
URL; saved snapshots and later refreshes still refer to one selected Change.
The picker renders at most 50 rows per page and bounds remote display labels.
The Trail picker command reopens the picker for the parent Trail of an open
Change. See [Verification](#verification).

### Findings and discussion readers

`EntireReader::discussions` reads two lists on demand. The Change's processing
region serves `/api/v1/repos/{placement}/changes/{number}/discussions` with
`per_page` and `cursor`. The parent Trail's project region serves
`/api/v1/{host}/{project}/trails/{trailId}/discussions` with `project_id`,
`pageSize` and `pageToken`. The reader checks the parent against the saved
Trail ID and the project resolver. Repository readers without project access
can still see the Change threads.

Both lists share a limit of ten 100-item pages and 8 MiB of raw CLI response
bytes, including whitespace and JSON escapes. The reader follows `next_cursor`
or `nextPageToken`, never the event watermark. A page limit sets `has_more`.
Repeated IDs, looping cursors and mismatched identities fail the read.

`EntireReader::scoped_discussion` loads messages from the selected row's
endpoint with the opaque discussion ID appended to its path,
preserving opaque message and reply IDs, authors, contributor/participant
identities, last-message metadata, summary/message etags, timestamps, empty
bodies, resolution state and original finding metadata. IDs are not converted
to GitHub's numeric comment IDs. Findings remain unanchored: original provider
locations are not proof of a matching file/line in the current diff. Unknown
kinds/identity metadata are retained rather than misclassified as human approval.
Both operations verify the account and Change identity/base/head around reads;
a changed snapshot is rejected.
Discussion content may still change independently of the source revision.

`EntireReader::findings` reads
`GET /api/v1/repos/{placement}/changes/{number}/reviews/comments?stale=any&include_dismissed=true&per_page=100`.
Entire leaves out stale and dismissed findings by default, so both filters are
sent on every page, including those that carry a `cursor`. Paging, the repeated
cursor and identity guards, and the page and byte limits are the same as for
discussions. A row missing a required field, or belonging to another Change,
fails the whole read. Finding locations stay in the code version Entire
reviewed; the next section says when diffz places them.

`WorkbenchServices::findings`, `discussions` and `scoped_discussion` dispatch these
reads under the service's read permit. Nothing they return is written to the
review store. The Comments tab joins a finding to its reply thread on the
finding's `discussion_id` or the discussion's `review_comment_id`, so each
appears once. A read is bound to the installed review: installing any snapshot,
including a refresh that lands on the same head, cancels it and drops its
result, and a result whose snapshot ID or head no longer matches is dropped.
On resume the tab starts at "not loaded". A refresh of the same Change reads
the list again when it had been loaded, and places the findings on the new head.

### Findings on diff lines

A finding's location has a path, start and end lines, a granularity (`line`,
`range`, `file` or `whole_change`) and the selected text, all in the code
version the finding's review covered. It has no old or new side. After the
findings pages, `EntireReader::findings` reads each review that has a finding
on a file from
`GET /api/v1/repos/{placement}/changes/{number}/reviews/{review_id}?per_page=1`,
and keeps its `code_version` ID and `head_sha`. It reads at most 20 reviews,
those whose newest finding was created most recently, because the review of
the displayed head is usually the latest. Findings in other reviews stay
unplaced. A review whose detail cannot be
read, names another Change, or disagrees with its own code version is left out.

A finding is placed only when every check passes:

1. Its `code_version_id` (and its location's, when given) is the code version
   of its review, and that version's `head_sha` is the displayed head.
2. Its path is the new path of a file in this diff. A finding on the old path
   of a renamed file, or on a deleted file, stays unplaced with that reason.
3. For a line or range, every line from start to end is a new-side row of one
   loaded hunk.
4. When selected text is given and not empty, it equals those rows, joined by
   newlines. A single trailing newline and CRLF endings are not differences.

Placement checks the location independently of `stale_outcome`. Diffz omits
stale findings from the diff even when their lines still match. Other placed
findings use an `Anchor::Lines` on the new side, or an `Anchor::File`, with source
`entire`. Severity `critical`, `high` or `error` maps to an error, `medium`
or `warning` to a warning, `low` or `info` to info, and anything else to a
note. Nothing is remapped across versions or renames, and base-side
coordinates are never assumed. **Hide from diff** in **Comments** removes
gutter marks and inline previews. The rows still show their placement with
"(hidden)" appended.

The captured human finding on `notes.rs` has a start line and a null end
line. Its review names the previous head even though `stale_outcome` is
`current`. Diffz keeps it in Comments without placing it on the newer diff.
