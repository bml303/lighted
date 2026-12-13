# lighted

A fast, native code editor for Linux, macOS and Windows, drawn on the GPU and written in Rust.

![lighted logo](./assets/desktop/io.github.bml303.lighted.svg)

![lighted on a Mac: a Rust file with inlay hints and the file tree beside it, the README's preview in a second pane, and Claude Code in the terminal below, explaining the function under the cursor](docs/screenshot.png)

lighted opens at once, stays out of the way, and has what a day of programming needs:

- **Syntax highlighting** with tree-sitter, in Zed's themes, for Rust, Python, JavaScript, TypeScript, Go, C and C++, Bash, JSON, TOML, YAML, HTML, CSS and Markdown.
- **Language servers**: errors as you type, completion, hover, go to definition, references, rename, quick fixes, inlay hints and formatting.
- **A project at a time**: a file tree, tabs and split panes, go to file, find in files, and a command palette with every command in it. Each folder keeps its tabs, and unsaved changes survive a crash.
- **Git**: changed lines in the margin, diffs, staging, commits, branches and blame.
- **A terminal** below the documents, several if you like.
- **A Markdown preview**, pictures and PDFs, code folding, multiple cursors and snippets.
- **Coding agents** such as Claude Code see what you have open, and propose their changes as diffs you accept or reject.

## Install

The [releases page](https://github.com/bml303/lighted/releases) has lighted for each system, each file with a `.sha256` beside it to check the download against.

**Windows** (10 version 1809 or later, or 11; x64 or ARM64): run the installer, `lighted-*-x86_64-windows.msi`, or `lighted-*-aarch64-windows.msi` for ARM64 (such as a Snapdragon laptop). It installs lighted for you alone, without administrator rights, and puts it in the Start menu and on the `PATH`. The installer is not signed yet, so Windows warns before running it ("Windows protected your PC": *More info*, then *Run anyway*). `lighted-*-windows.zip` has `lighted.exe` alone, to run from wherever it is unpacked.

**macOS** (11 or later, Apple Silicon): unpack `lighted-*-arm64-macos.zip` into Applications. The app is signed and notarized by Apple, so it opens without a warning.

```sh
shasum -a 256 -c lighted-*-arm64-macos.zip.sha256
ditto -x -k lighted-*-arm64-macos.zip /Applications
ln -s /Applications/lighted.app/Contents/MacOS/lighted /opt/homebrew/bin/lighted   # to start it from a terminal too
```

**Linux** (x86_64 or aarch64, Wayland or X11, glibc 2.35 or newer as in Ubuntu 22.04): the archive is laid out like an install prefix, so copying its contents into `~/.local` installs the program, its launcher and its icon.

```sh
sha256sum -c lighted-*-linux.tar.gz.sha256
tar -xzf lighted-*-linux.tar.gz
cp -r lighted-*-linux/bin lighted-*-linux/share ~/.local/
```

lighted needs nothing else. Git and the language servers are used when they are installed; the [guide](docs/GUIDE.md#languages) says which server each language takes and how to install it. [Installing](docs/GUIDE.md#installing) has the details, and [DEVELOPMENT.md](docs/DEVELOPMENT.md) how to build lighted yourself.

## First steps

```sh
lighted                 # lists the folders opened before: Enter opens one, with its tabs
lighted .               # this folder in the file tree
lighted src/main.rs:42  # a file, at line 42
```

- **Open a folder** with **Ctrl+Shift+O**, or one opened before with **Ctrl+Alt+O**. The file tree shows it, and the tabs it had come back. A folder is open in one window at a time; **Ctrl+Shift+N** opens another window.
- **Find a command** with **Ctrl+Shift+P**: every command is in the palette, with its key. The menus have them too.
- **Settings**: **Ctrl+,** opens `settings.toml`, with every setting and what it does. Saving it applies it. Keys can be changed in `keymap.json` (see [Custom key bindings](docs/GUIDE.md#custom-key-bindings)).
- **Install the language server** of your language when the status bar asks for it: it says which, and a click copies the command.

On a Mac, the keys are **Cmd** where they say Ctrl and **Option** where they say Alt ([the exceptions](docs/GUIDE.md#keys-on-a-mac)).

## The main keys

| Key | What it does |
|---|---|
| **Ctrl+P** | Go to a file of the project |
| **Ctrl+Shift+P** | The command palette |
| **Ctrl+F** / **Ctrl+H** | Find / replace in the file |
| **Ctrl+Shift+F** | Find in the project's files |
| **Ctrl+B** | Show or hide the file tree |
| **Ctrl+`** | Open or hide the terminal |
| **Ctrl+\\** | Split the document area |
| **Ctrl+Tab** | Next tab |
| **Ctrl+D** | Select the next match too (multiple cursors) |
| **Ctrl+/** | Comment lines out or in |
| **Ctrl+Space** | Completion |
| **F12** / **Alt+-** | Go to the definition / go back |
| **Shift+F12** | Where the name is used |
| **F2** | Rename the name everywhere |
| **Ctrl+.** | Quick fixes |
| **Ctrl+Shift+M** | The project's problems |
| **Ctrl+Shift+G** | Source control: stage, commit, switch branches |
| **Ctrl+=** / **Ctrl+-** | Zoom in / out |

The [guide](docs/GUIDE.md) has them all.

## Coding agents

A coding agent such as Claude Code can ask lighted what you are looking at: the active file, the cursor and the selection, changes you have not saved, and what the language servers know. Nothing changes without you: the agent's changes come as diffs, which you accept with **Alt+Enter** or reject with **Esc**. For Claude Code:

```sh
claude mcp add --scope user lighted -- lighted --mcp
```

The [guide](docs/GUIDE.md#coding-agents-mcp) has the tools, the hook that sends your context along with every prompt, and **Alt+S**, which sends a selection to the agent.

## More

- [The guide](docs/GUIDE.md): everything lighted does, every key and setting.
- [Compatibility](docs/GUIDE.md#compatibility): what a 1.x update promises not to break.
- [CHANGELOG.md](CHANGELOG.md): what changed in each version.
- [DEVELOPMENT.md](docs/DEVELOPMENT.md): building, releasing, how lighted is made, and the decisions behind it. [MILESTONES.md](MILESTONES.md): what comes next.

## Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. lighted itself does not use the network: it starts the programs you set up (git, language servers, your shell, the programs an agent runs in its terminal), and what those send is up to them.

## License

MIT, see [LICENSE](LICENSE). The fonts built in have their own licences, in `assets/fonts/`.
