# lpac

A lightweight terminal for macOS, written in Rust. It keeps your consoles in named sessions in a sidebar, next to your notes, dev servers and SSH hosts, and tells you when an AI agent needs you.

> [!WARNING]
> **Work in progress.** lpac is a personal tool that I use every day and share as is. Expect bugs, missing features and changes without notice. There are no support guarantees.

## Before you install

- **macOS on Apple Silicon only.** It is developed and used on a single Mac with a recent macOS. The app declares macOS 12 as its minimum, but older versions are untested. There is no Intel download, and no Linux or Windows version.
- **The interface is in Spanish only.** So are the code comments and the commit history.
- **zsh is expected.** Other shells open, but some features only work in zsh (see the table below).

## Install

Download the `.dmg` from [Releases](https://github.com/lopongoaca/lpac/releases), open it and drag `lpac` to Applications. Downloads there are signed and notarized by Apple.

From version 0.1.1 on, lpac updates itself:

- It checks GitHub for a new release shortly after opening and every 6 hours, and downloads it in the background.
- It only accepts a download that has the same developer signature as your copy and is notarized by Apple.
- It **never restarts on its own**. A notice appears in the sidebar, and the update is installed when you quit or choose to restart.
- To check by hand or turn this off, use *lpac → Buscar actualizaciones…*

Version 0.1.0 can't update itself: quit it and replace the app once. Copies you build yourself only update if they are signed with the same developer certificate as the releases. Your sessions and notes are stored outside the app.

## What each feature needs

lpac works on its own as a terminal with sessions, notes and a file explorer. The rest builds on tools that you install and configure yourself.

| Feature | What you need | Limits |
| --- | --- | --- |
| Sessions, tabs, notes, file explorer | Nothing | |
| Restoring running programs on reopen | zsh | Only known-safe programs restart by themselves |
| Command suggestions with `# question` | zsh, and [Claude Code](https://code.claude.com/docs) installed and signed in | Local consoles only. Needs internet and counts toward your Claude usage |
| Command suggestions with ⌘I | Claude Code installed and signed in | Also works inside SSH consoles. Same internet and usage notes |
| Images in the console | Claude Code | Other programs work only if they use the Kitty graphics protocol with Unicode placeholders |
| Agent status and notifications | Claude Code, Codex or opencode running in lpac | opencode status is a guess based on its output, and can't tell when it is waiting for you |
| lazygit notification | [lazygit](https://github.com/jesseduffield/lazygit), with your own custom command that writes the commit message and opens a terminal editor | Only tells you that the message is ready to review |
| macOS notifications | The packaged app, and your permission when macOS asks | They don't work with `cargo run` |
| Running dev servers | Nothing | Hides system services, other apps and ports from 49152 up, so Docker containers and databases that run as apps don't show |
| Starting a project with ▶ | A `package.json` with a `dev`, `develop`, `start:dev`, `start` or `serve` script, in a folder open in a session. Also its package manager: pnpm, npm, yarn or bun | No Python, PHP or other project types yet |
| SSH hosts in the sidebar | Hosts already defined in `~/.ssh/config` | lpac reads that file but never edits it. There is no form for adding hosts |
| Browsing and editing files on a server | A saved host that you can log in to **with a key**, without typing a password | Text files up to 2 MB for editing. You can't create, rename or delete files from the explorer |
| Following `cd` on a server | A server prompt that puts the folder in the terminal title, as Debian and Ubuntu usually do | Otherwise, navigate by hand |

The terminal uses JetBrains Mono if it is installed, and Menlo if not.

## Features

### Sessions
- Each session holds several consoles in tabs. Group, rename, color, pin and drag them in any order.
- Split a tab into panes, side by side or stacked, to see several consoles or notes at once. Drag the line between them to resize, or double-click it to even them out. Panes come back when you reopen the app.
- ⌃Q jumps back to the previous session, and ⌃1…9 goes straight to one.
- Images you attach in Claude Code show up right in the console. Click one to see it large; Esc or another click closes it.
- ⌘V also pastes a copied image, such as a screenshot. lpac saves it as a temporary PNG and types its path, which Claude Code turns into an attachment. Local consoles only.
- When you reopen the app, your sessions and folders come back. Claude Code (in the same conversation), lazygit, vim, `pnpm dev` and similar programs restart. Any other command is typed at the prompt but **not run**, so a deploy never repeats itself.
- Commands that start with a space are not recorded.

### AI agents
- A spinning arc means an agent is working. An orange dot means it is waiting for you.
- If an agent finishes or needs you in a tab you aren't looking at, you get a notification. Clicking it opens that tab.

### Command suggestions
- Describe what you want, and Claude Code offers a few commands. The one you pick is typed into the console and **never run for you**.
- Suggestions come from an AI model and can be wrong. Read them before pressing Enter, above all on a server.

### Servers
- The bottom of the sidebar lists the dev servers running on your Mac, with their port and project. Click one to go to its console, open it in the browser, or stop it.
- Hosts from `~/.ssh/config` are in the same list. Clicking one opens a session where every new tab connects to that server.
- In an SSH session, ⇧⌘B browses the server's files. You can open, edit, save and download them.
- Before saving to a server, lpac checks whether the file changed since you opened it. The first save from each editor window also keeps a copy of the previous version in `~/.lpac-copias` on that server. Those copies are never cleaned up automatically. **You are editing live files, so be careful with production.**

### Notes
- Notes are split into blocks, with shortcuts borrowed from [Heynote](https://heynote.com). Each block can have its own language for syntax colors.
- They save by themselves as plain text files. Closing a note moves its file to a folder of closed notes instead of deleting it.
- ⇧⌘P searches inside notes, and ⌘S exports one as `.txt`.

### Files
- ⇧⌘B shows the folder of the current console. Double-click a file to edit it in its own window, with syntax colors for 29 languages.

## Privacy

- lpac has no telemetry and no account. On its own it only contacts GitHub, to look for updates, and you can turn that off.
- Command suggestions run your own Claude Code, which sends your question to Anthropic. In local consoles it also sends which well-known files are in the folder (such as `package.json`), but not their contents. On servers it sends the name of the operating system.
- Notes, sessions and the last command of each console are stored unencrypted in `~/Library/Application Support/elepe-console`. The folder keeps the app's former name.

## Shortcuts

The full list is in the app menu, under *lpac → Atajos de teclado*.

| Shortcut | Action |
| --- | --- |
| ⌘N / ⌘O | New session / open a folder as a session |
| ⇧⌘N | New notes session |
| ⌘T / ⌘W | New console or note / close it (or just its pane) |
| ⇧⌘W | Close session |
| ⌘1…9, ⌃Tab, ⌥⌘← → | Switch tabs |
| ⌃Q | Previous session; hold ⌃ to choose among recent ones |
| ⌃1…9 | Go to a session (hold ⌃ to see the numbers) |
| ⌥⌘↑ ↓ | Previous / next session |
| ⌘R / ⇧⌘R | Rename tab / session |
| ⇧⌘P | Search sessions, tabs, servers and note text |
| ⌘I | Suggest commands for the current console |
| ⌘D / ⇧⌘D | Split to the right / down |
| ⌥⌘← → ↑ ↓ | Go to the pane on that side. At the edge, switch tab or session |
| ⌘[ ⌘] | Previous / next pane |
| ⌃⌘← → ↑ ↓ | Resize the pane |
| ⇧⌘Enter | Zoom a pane, or show them all again |
| ⌘B / ⇧⌘B | Show or hide sessions / files |
| ⌘S | Export the note as `.txt`, or save the open file |
| ⌘+ ⌘- ⌘0 | Font size |
| ⌘K | Clear |
| ⌘V | Paste text or a copied image |
| ⇧Enter | New line without sending (Claude Code) |

In notes:

| Shortcut | Action |
| --- | --- |
| ⌘Enter / ⌥Enter | New block after / before |
| ⇧⌘Enter / ⌥⇧Enter | New block at the end / at the start |
| ⌥⌘Enter | Split the block at the cursor |
| ⌘↑ ⌘↓ | Previous / next block |
| ⌘L | Choose the block's language |
| ⌘A | Select the block |
| Backspace | Removes an empty block |

## Build from source

You need a recent stable [Rust](https://rustup.rs) and Xcode or its Command Line Tools.

```sh
./scripts/bundle.sh    # builds dist/lpac.app
cargo run --release    # runs without packaging
cargo test             # runs the whole app without a window, using real shells
```

`bundle.sh` signs with the *Developer ID Application* certificate in your keychain, or with the identity in `ELEPE_SIGN`. Without a certificate it signs ad hoc, and macOS may ask for permissions again after each build.

`scripts/release.sh` builds the notarized download. It needs a paid Apple Developer account and [uv](https://docs.astral.sh/uv/), which runs `dmgbuild`. The updater expects each GitHub release to be tagged `vX.Y.Z` and to include the `.dmg` with the name the script gives it.

<details>
<summary>How the code is organized</summary>

- `terminal.rs`: PTY and emulation with `alacritty_terminal`, one thread per console.
- `view.rs`, `glyphs.rs`, `keys.rs`: grid drawing, keyboard, mouse and selection.
- `app.rs`: sidebar, tabs, shortcuts and dialogs (egui + OpenGL).
- `clipboard.rs`: ⌘V with a copied image.
- `images.rs`: images in the console (Kitty graphics protocol).
- `split.rs`: panes inside a tab.
- `files.rs`, `editor.rs`, `palette.rs`: file explorer, editor windows and search.
- `agent.rs`, `lazygit.rs`: status of AI agents and lazygit.
- `ask.rs`: command suggestions with ⌘I. `hooks.zsh` handles `#` and records what is running, without touching your zsh configuration.
- `hotkeys.rs`: the shortcut list in the menu. Keep it in sync with the tables above.
- `ssh.rs`: hosts from `~/.ssh/config` and access to their files.
- `servers.rs`: running servers, found with `lsof` on a separate thread.
- `restore.rs`: what restarts on reopen. The list of safe programs is in `is_safe`.
- `notes.rs`, `syntax.rs`: block notes and syntax colors.
- `model.rs`: sessions and groups, saved in `state.json`.
- `updates.rs`: finds, verifies and installs new releases.
- `menu.rs`, `notify.rs`: macOS menu and notifications.

</details>

## License

[MIT](LICENSE)
