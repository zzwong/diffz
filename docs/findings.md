# Check a local findings report

Use a report from an external tool to see which findings match a local
Git comparison. diffz reads the JSON file you choose. It never runs the
tool, follows a path in the report or fetches a URL from it.

## In the reader

1. Open **Branches** or run `diffz --git . --base main --head HEAD`.
2. In **Annotations** or the command palette, choose **Open findings report**.
   Enter the absolute path to the JSON file.
3. Pick a claim from the list or use **Previous** and **Next**. Use Page Up
   and Page Down to read a long explanation.
4. Choose **Show in diff** to select the matching lines. **Back to selection**
   or Alt+Left returns to your original file, scroll position and selection.

Claims without a match stay in the list with a reason. Only matched claims
get gutter markers. On a narrow window, jumping closes the inspector so the
code stays visible. Reopen **Annotations** to continue.

**Remove** clears the report from this review. The report also clears when
a new comparison loads. An unreadable replacement leaves the previous
report in place.

## In the terminal

```sh
diffz --inspect --git . --base main --head HEAD --findings review.json
```

The command prints the checked report. Each finding has a `target` in the
reader or a `reason` it could not be placed. A stale report has a
`mismatch` and no targets. A successful exit means the report was readable.
Check `complete` and `coverage` even if the list is empty.

## Write a report

Start with the [sample JSON](../crates/core/tests/fixtures/findings.json).
Run the same comparison without `--findings` to read the snapshot. Copy
these three values from the comparison the tool actually checked.

| Report field | Snapshot field | Meaning |
| --- | --- | --- |
| `repository` | `local.root` | Absolute UTF-8 path to this checkout |
| `base` | `local.base` | Full merge base object ID |
| `head` | `local_head` | Full reviewed commit ID |

Set `version` to `1`. Name the `tool`, say what it checked and skipped in
`coverage`, and set `complete` to false for a partial run. Put each claim
in `findings` with a `title` and `explanation`. A finding from an earlier
run must give its own `head`.

Use the exact Git `path` on the indicated `side`. Use `Left` for the old
file and `Right` for the new one. Line numbers start at 1. The inclusive
`end` defaults to `start`. Both ends and every intervening line must be
in one loaded hunk. Optional `selected_text` must match whole lines,
including whitespace, joined by a single LF with no added terminator.

## Expected results

For the [sample patch](../crates/core/tests/fixtures/findings.patch) in
`/example/relay`, the [offline tests](../crates/core/tests/findings.rs)
check the following placements.

| Finding | Result |
| --- | --- |
| Retry count limit | Right line 3 in `src/retry.rs` |
| Client return type | Outside the patch |
| Zero delay | Different head |
| Removed constant | Left line 1 in `src/defaults.rs` |
| Old options type | Left lines 2–3 of `src/options.rs`, shown under `src/retry.rs` |
| Migration guide | No line number |

## Limits

Only local commit comparisons support reports. Paths are relative to the
repository and use forward slashes. The file must be a regular JSON file
up to 1 MiB, with at most 256 findings. Unknown fields are rejected.

Limits in UTF-8 bytes are 128 for the tool, 256 for a title, 4,096 for
each path, 8,192 for coverage or an explanation, and 65,536 for selected
text. A range can span up to 10,001 lines.
