<h1 align="center">diffz</h1>

<p align="center">Native code review for GitHub, GitLab, Entire, and local Git.</p>

<p align="center">
  <a href="docs/install.md#build-from-source"><img src="https://img.shields.io/badge/Rust-GPUI-42567a?style=flat-square&amp;labelColor=202a3c&amp;logo=rust&amp;logoColor=ffffff" alt="Built with Rust and GPUI"></a>
  <a href="docs/install.md#linux-packages"><img src="https://img.shields.io/badge/Linux-x86__64-286454?style=flat-square&amp;labelColor=202a3c&amp;logo=linux&amp;logoColor=ffffff" alt="Linux x86_64"></a>
  <a href="docs/install.md#macos-dmg"><img src="https://img.shields.io/badge/macOS%2015%2B-Apple%20Silicon-286454?style=flat-square&amp;labelColor=202a3c&amp;logo=apple&amp;logoColor=ffffff" alt="macOS 15 or later on Apple Silicon"></a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshot-light.png">
  <img src="docs/screenshot.png" alt="The diffz reader shows the changed files and an inline discussion about retrying failed uploads in upload.rs.">
</picture>

<p align="center">
  <a href="#installing">Install</a> · <a href="#review-walkthroughs">Walkthroughs</a> · <a href="https://zzwong.github.io/diffz/watch.html">Watch the 40-second demo</a>
</p>

## Installing

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh
```

<a name="build-from-source"></a>

[Installer source](https://zzwong.github.io/diffz/install.sh) · [Releases](https://github.com/zzwong/diffz/releases) · [Install options](docs/install.md) · [Build from source](docs/install.md#build-from-source)

## Usage

Paste a review URL into diffz or open a change from the terminal.

```sh
diffz owner/repo#123       # GitHub
diffz 'group/project!123'  # GitLab
diffz --worktree .         # Local changes
diffz change.patch         # Patch file
diffz --fixture F01        # Sample review
```

For hosted reviews, sign in with [`gh`, `glab`, or `entire`](docs/install.md#external-tools).
[Drafts stay local](docs/usage.md#publishing-reviews) until you enable publishing and confirm.

## Review walkthroughs

<table>
  <tr>
    <td width="50%" align="center">
      <a href="docs/walkthroughs.md#read-a-reply-and-mark-a-file-reviewed">
        <img src="docs/previews/reader.png" width="392" alt="An inline reply explains why a 403 stops the upload."><br>
        Read an inline reply
      </a>
    </td>
    <td width="50%" align="center">
      <a href="docs/walkthroughs.md#filter-files-by-entire-checkpoint">
        <img src="docs/previews/entire.png" width="392" alt="Sessions lists the two files changed in a Codex checkpoint."><br>
        Filter files by Entire checkpoint
      </a>
    </td>
  </tr>
  <tr>
    <td align="center">
      <a href="docs/walkthroughs.md#follow-moved-code-between-files">
        <img src="docs/previews/moved-code.png" width="392" alt="The Moved code lens connects four lines in plan.rs to their new location in release.rs."><br>
        Follow moved code
      </a>
    </td>
    <td align="center">
      <a href="docs/walkthroughs.md#review-workflow-permissions">
        <img src="docs/previews/lenses.png" width="392" alt="The Permissions lens shows a workflow changing from read to write access."><br>
        Check workflow permissions
      </a>
    </td>
  </tr>
</table>

[Usage guide](docs/usage.md) · [Keyboard shortcuts](docs/usage.md#keyboard-shortcuts-and-navigation) · [Themes](docs/themes.md) · [Contributing](CONTRIBUTING.md)

[MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
