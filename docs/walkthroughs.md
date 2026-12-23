# Review walkthroughs

<picture>
  <source media="(prefers-color-scheme: light)" srcset="screenshot-light.png">
  <img alt="An inline discussion under the retry loop in upload.rs" src="screenshot.png">
</picture>

## Read a reply and mark a file reviewed

Does the retry loop handle a 403? Expand the thread to read the reply.
Hide the sidebar, pick `src/error.rs` from **Files**, then choose
**Mark Reviewed** to advance to the next file.

[![The author explains why a 403 stops the upload. Marking error.rs reviewed advances progress to one of four files.](reader.gif)](https://zzwong.github.io/diffz/reader.mp4)

## Filter files by Entire checkpoint

Open **Sessions** from **Description**. The Codex checkpoint narrows the five
files to two. The Claude Code checkpoint shows three. **Clear** restores all
five.

[![Switching checkpoints filters the file list to the workflow and tests, then to the Rust changes.](entire.gif)](https://zzwong.github.io/diffz/entire.mp4)

## Follow moved code between files

Where did `release_tag` come from? Follow **Moved from** above the diff to
see the original lines in `plan.rs`. Select the `release.rs` preview in
**Moved code** to jump back.

[![The Moved code lens switches between the deleted and added lines of release_tag.](moved-code.gif)](https://zzwong.github.io/diffz/moved-code.mp4)

## Review workflow permissions

The release workflow now requests `contents: write`. Open **Permissions**
in Lenses to compare it with the previous `read` access. Choose **Comment**
to ask whether only the publish job needs write access. Open **Review**
and select the draft to highlight the line beside it.

[![A draft about write access appears beside line 8 of the release workflow.](lenses.gif)](https://zzwong.github.io/diffz/lenses.mp4)
