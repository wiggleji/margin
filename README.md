<p align="center"><img src="docs/icon.png" width="128" alt="Margin icon"></p>

<h1 align="center">Margin</h1>

<p align="center">
A light, fast git client for macOS, Windows, and Linux, with notes in the margin.<br>
Write Markdown notes on commits, branches, and tasks, and let AI agents read and write them too.
</p>

<p align="center">
<a href="https://margin.scooop.cc"><b>Website</b></a> ·
<a href="https://github.com/wiggleji/margin/releases/latest"><b>Download</b></a> (macOS · Windows · Linux) ·
<a href="docs/GUIDE.md">Guide</a>
</p>

<p align="center">
<a href="https://buymeacoffee.com/wiggleji"><img src="https://img.shields.io/badge/Buy%20me%20a%20coffee-FFDD00?style=for-the-badge&logo=buymeacoffee&logoColor=black" alt="Buy me a coffee"></a>
</p>

![Margin: a commit's diff with a note beside it](site/img/hero.webp)

## Languages

English, 한국어, 日本語 and 简体中文 (Settings → Appearance → Language; follows your system by default). Corrections and new languages are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md#translations).

## Light enough to leave open

About **13 MB** to download, **near-zero CPU** when idle, and around **40 MB** of memory. Margin is written in Rust and drawn on the GPU, with no browser engine inside.

## Features

**Everyday git**

- History graph and diffs (inline or side by side), with search by author, task, or date.
- Stage or discard single lines and hunks, then commit or amend.
- [Fix up an older commit](docs/GUIDE.md#fix-up-an-older-commit) with the staged changes in one step.
- [Interactive rebase](docs/GUIDE.md#interactive-rebase): drag to reorder; reword, squash, fixup, or drop.
- [Resolve conflicts](docs/GUIDE.md#resolving-conflicts) side by side, per conflict.
- [Undo](docs/GUIDE.md#undo) (⌘Z / Ctrl+Z) for commits, merges, rebases, resets, and deleted branches.
- [File history and blame](docs/GUIDE.md#file-history-and-blame), following renames.
- Branches, tags, stash, worktrees (each opens as a tab), Git Flow, and a command palette (⌘P / Ctrl+P) for everything.

**Review and GitHub**

- [Compare any two branches](docs/GUIDE.md#review-mode) like a pull request, or review a GitHub pull request in Margin: files changed with Viewed marks, commits, conversation, comments on any line, and Approve / Request changes.
- Pull request status, CI checks, and review threads right in the diff, with reply and resolve.
- [CI notifications](docs/GUIDE.md#ci-notifications) when a GitHub Actions run you started fails.

**Keep repositories tidy**

- [Branch cleanup](docs/GUIDE.md#branch-cleanup): merged, gone-on-remote, old, and in-a-worktree branches, with a preview of each branch's commits before anything is deleted, and undo afterwards.
- [All repositories](docs/GUIDE.md#all-repositories): every open repository in one table, with branch, ahead/behind, changes, conflicts, branches and worktrees, pull requests, and CI.
- [Insights](docs/GUIDE.md#insights): commits per week, when the team works, busiest folders, and most active people.

**Notes and tasks**

- Markdown notes on commits, branches, tasks, and the repo. Plain files in `.git/margin/notes`, never committed.
- Tasks from Jira, GitHub Issues, or any tracker by link.
- [Notes sync](docs/GUIDE.md#notes-sync-icloud-drive--dropbox--google-drive) through iCloud Drive, Dropbox, or Google Drive.

**Agents (MCP)**

- An MCP server, so AI agents read the notes you left before they start, write down what they did, and see git history, pull requests, tasks, and [branch cleanup](docs/GUIDE.md#branch-cleanup). See [Connect an agent](#connect-an-agent).

<table>
<tr>
<td><img src="site/img/review.webp" alt="Comparing a feature branch with main"></td>
<td><img src="site/img/cleanup.webp" alt="Branch cleanup with a preview of a branch's commits"></td>
</tr>
<tr>
<td><img src="site/img/overview.webp" alt="All repositories at a glance"></td>
<td><img src="site/img/insights.webp" alt="Insights: commits per week, heatmap, busiest folders"></td>
</tr>
</table>

## Install

**macOS** (Homebrew):

```bash
brew install --cask wiggleji/tap/margin
```

**Windows** (winget; it installs Git for Windows too if you don't have it):

```bash
winget install wiggleji.Margin
```

**Linux** (Homebrew):

```bash
brew install wiggleji/tap/margin
```

These put `margin` (open a repository: `margin .`) and `margin-mcp` on your PATH. On macOS and Windows Margin keeps itself up to date after that; on Linux, `brew upgrade margin`.

Or get the latest from [Releases](https://github.com/wiggleji/margin/releases/latest):

- **macOS** (Apple Silicon and Intel): **Margin-&lt;version&gt;.dmg**. Open it and drag Margin into Applications. After that, Margin updates itself (**Margin → Check for Updates…**; automatic by default). If macOS says the app can't be opened, run this once:

  ```bash
  xattr -dr com.apple.quarantine /Applications/Margin.app
  ```

- **Windows** (64-bit): **Margin-&lt;version&gt;-windows-x64-setup.exe** (no administrator rights needed; it can add `margin` to PATH), or the portable zip. Install [Git for Windows](https://git-scm.com/download/win) first. If SmartScreen says *Windows protected your PC*, click **More info → Run anyway** (the installer isn't code-signed yet).
- **Linux** (x64): **Margin-&lt;version&gt;-x86_64.AppImage** for any distribution (`chmod +x` it and run; it updates itself), **margin_&lt;version&gt;_amd64.deb** for Debian and Ubuntu (`sudo apt install ./margin_<version>_amd64.deb`), or **margin-&lt;version&gt;-linux-x64.tar.gz** for any distribution (unpack, then `./install.sh` installs to `~/.local`). Needs `git`, and `zenity` or `kdialog` for folder pickers.

### Open from the terminal

Installed with Homebrew? It's there already. Otherwise, in Margin, choose **Margin → Install 'margin' Command…** (or ⌘P → *Install 'margin' command*). Then:

```bash
margin .
```

```bash
margin ~/src/my-project
```

If Margin is already open, the folder opens as a new tab in the same window.

## Connect an agent

Add Margin's MCP server to your agent's configuration:

```json
{
  "mcpServers": {
    "margin": {
      "command": "/Applications/Margin.app/Contents/MacOS/margin-mcp",
      "args": ["--repo", "/path/to/repo"]
    }
  }
}
```

Elsewhere, `command` is `margin-mcp` next to the app: on Windows `%LOCALAPPDATA%\Programs\Margin\margin-mcp.exe` (installer default), from the `.deb` `/usr/bin/margin-mcp`, from the tar.gz `~/.local/bin/margin-mcp`. With the AppImage, use the AppImage itself with `"args": ["mcp", "--repo", "/path/to/repo"]`.

## Build from source

Requires `git` and [rustup](https://rustup.rs) (the Rust version is pinned in `rust-toolchain.toml`).

```bash
cargo build --release
```

```bash
./target/release/margin /path/to/repo
```

Margin builds and runs on **macOS, Windows, and Linux** from the same source; CI tests all three.

- **Windows:** install [Git for Windows](https://git-scm.com/download/win) first; run `target\release\margin.exe`.
- **Linux:** install the X11/Wayland libraries first (`sudo apt-get install libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev` on Debian/Ubuntu). For folder pickers, have `zenity` or `kdialog` installed.

To package a DMG or cut a release, see [docs/RELEASING.md](docs/RELEASING.md).

## Contributing

Issues and pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md).

## Support

Margin is free and open source. If it helps you, you can [buy me a coffee](https://buymeacoffee.com/wiggleji). ☕

<a href="https://buymeacoffee.com/wiggleji"><img src="https://img.shields.io/badge/Buy%20me%20a%20coffee-FFDD00?style=for-the-badge&logo=buymeacoffee&logoColor=black" alt="Buy me a coffee"></a>

## License

MIT, see [LICENSE](LICENSE). Third-party notices: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

The Margin name and icon aren't covered by the license. If you publish a fork, please give it its own name and icon.
