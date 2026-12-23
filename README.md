# diffz

Native code review for GitHub, GitLab, Entire, and local Git.

[![Play the 40-second diffz demo. Two agents change five files. Spot the extra permission.](packaging/site/poster.png)](https://zzwong.github.io/diffz/watch.html)

## Installing

Linux (x86_64) and macOS 15 or later (Apple Silicon).

```sh
curl -fsSL https://zzwong.github.io/diffz/install.sh | sh
```

[Installer source](https://zzwong.github.io/diffz/install.sh) · [Releases](https://github.com/zzwong/diffz/releases) · [Install options](docs/install.md)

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

| In the reader | In the inspector |
| --- | --- |
| [Read an inline reply](docs/walkthroughs.md#read-a-reply-and-mark-a-file-reviewed) | [Find an agent’s changes](docs/walkthroughs.md#filter-files-by-entire-checkpoint) |
| [Follow moved code](docs/walkthroughs.md#follow-moved-code-between-files) | [Check workflow permissions](docs/walkthroughs.md#review-workflow-permissions) |

[Usage guide](docs/usage.md) · [Keyboard shortcuts](docs/usage.md#keyboard-shortcuts-and-navigation) · [Themes](docs/themes.md) · [Contributing](CONTRIBUTING.md)

[MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
