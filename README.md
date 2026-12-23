<h1 align="center">diffz</h1>

<p align="center">Native code review for GitHub, GitLab, Entire, and local Git.</p>

<p align="center">
  <a href="docs/install.md#build-from-source"><img src="https://img.shields.io/badge/Rust-GPUI-42567a?style=flat-square&amp;labelColor=202a3c&amp;logo=rust&amp;logoColor=ffffff" alt="Built with Rust and GPUI"></a>
  <a href="docs/install.md#linux-packages"><img src="https://img.shields.io/badge/Linux-x86__64-286454?style=flat-square&amp;labelColor=202a3c&amp;logo=linux&amp;logoColor=ffffff" alt="Linux x86_64"></a>
  <a href="docs/install.md#macos-dmg"><img src="https://img.shields.io/badge/macOS%2015%2B-Apple%20Silicon-286454?style=flat-square&amp;labelColor=202a3c&amp;logo=apple&amp;logoColor=ffffff" alt="macOS 15 or later on Apple Silicon"></a>
</p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/readme/screenshot-light.svg">
  <img src="docs/readme/screenshot.svg" alt="The diffz reader shows the changed files and an inline discussion about retrying failed uploads in upload.rs.">
</picture>

<p align="center">
  <a href="#installing">Install</a> · <a href="#review-walkthroughs">Walkthroughs</a> · <a href="https://zzwong.github.io/diffz/watch.html">Watch demo (40s)</a>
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
diffz --changes .          # All local changes
diffz change.patch         # Patch file
diffz --fixture F01        # Sample review
```

For hosted reviews, sign in with [`gh`, `glab`, or `entire`](docs/install.md#external-tools).
[Drafts stay local](docs/usage.md#publishing-reviews) until you enable publishing and confirm.

[Usage guide](docs/usage.md) · [Keyboard shortcuts](docs/usage.md#keyboard-shortcuts-and-navigation) · [Themes](docs/themes.md)

Ask your coding agent to open a change in diffz or work through [notes you share](docs/usage.md#review-with-a-coding-agent).

```sh
npx skills add zzwong/diffz --skill diffz
```

## Review walkthroughs

<p align="center">
  <a href="docs/walkthroughs.md#read-a-reply-and-mark-a-file-reviewed"><picture><source media="(max-width: 639px)" srcset="docs/readme/reader.svg" width="404"><img src="docs/readme/reader.svg" width="49%" alt="Read inline replies about an upload that failed with a 403."></picture></a>
  <a href="docs/walkthroughs.md#filter-files-by-entire-checkpoint"><picture><source media="(max-width: 639px)" srcset="docs/readme/entire.svg" width="404"><img src="docs/readme/entire.svg" width="49%" alt="Filter by Entire checkpoint to see the two files Codex changed."></picture></a>
  <a href="docs/walkthroughs.md#follow-moved-code-between-files"><picture><source media="(max-width: 639px)" srcset="docs/readme/moved-code.svg" width="404"><img src="docs/readme/moved-code.svg" width="49%" alt="Follow code between files from plan.rs to release.rs."></picture></a>
  <a href="docs/walkthroughs.md#review-workflow-permissions"><picture><source media="(max-width: 639px)" srcset="docs/readme/lenses.svg" width="404"><img src="docs/readme/lenses.svg" width="49%" alt="Check workflow permissions as access changes from read to write."></picture></a>
</p>

---

[Contributing](CONTRIBUTING.md) · [MIT license](LICENSE) · [Notices](THIRD_PARTY_NOTICES.md)
