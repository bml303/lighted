# Milestones

What has been built, and what is planned. Effort is counted in working sessions rather than calendar time. One session means one feature built, tested by hand and merged. The pace is set by hand-testing more than by the coding. The estimates for planned work come from how the earlier work went; they are not measurements.

## Done

Built before releases were counted (0.1.0, see the [changelog](CHANGELOG.md)). The original estimates turned out about right.

| Milestone | What it includes |
|---|---|
| **Incremental core** | One edit primitive, incremental re-highlighting and re-shaping |
| **Navigation** | Fuzzy file finder, project-wide search, file watcher, file tree |
| **Language intelligence** | LSP diagnostics, completion, hover, go-to-definition, references, rename, formatting, code actions, signature help, inlay hints |
| **More languages** | Grammars for Rust, C, C++, Go, Python, JavaScript, TypeScript, HTML, CSS, JSON, TOML, YAML, Bash and Markdown; servers for Rust, C/C++, Go and TypeScript |
| **Settings** | A settings file (font, tab width, Zed themes) and a keymap |
| **Multiple cursors** | Cursor and selection are lists throughout the editor model |
| **Split panes** | Several visible document views, with tabs |
| **Ecosystem, in part** | Snippets and an integrated terminal |

Beyond the original plan: git (markers, diffs, staging, commits, branches, blame), a Markdown preview, pictures and PDFs, folding, sessions, and since 0.2 a bundled font, a command line, desktop integration and releases.

## Planned

| Milestone | What it includes | Rough effort |
|---|---|---|
| **MCP interface** | An AI coding agent sees what the editor knows (0.3.0), proposes changes for you to review (0.4.0), uses the language servers' refactorings (0.5.0), asks you questions (0.6.0) and runs commands where you see them (0.6.1), and is told what you have open with every prompt (0.6.2); and gets what you send it with Alt+S, an experiment (0.6.3); then terminal tabs (0.7.0), the terminal's selection for the agent (0.7.1), rejecting with a reason (0.7.2), a review tab that follows its file (0.7.3) and command-only code actions held for review (0.7.4) | Done: 14 sessions, released as 0.7.4 |
| **Custom title bar** | An opt-in title bar of lighted's own, with the menus in it, on Linux | Done: 1 session (0.7.5) |
| **macOS** | lighted on a Mac: built and tested there, with Cmd for the editor's shortcuts, the Mac's own way of finding the shell, the PATH and the config, and a signed app to download | 4–6 sessions, plus the Apple Developer setup; done in 0.8.0 to 0.8.2 |
| **Language packs** | More languages without code: a grammar compiled to WASM, its queries and a few settings, in a folder lighted reads at startup, in the layout of Zed's language extensions; their language servers, also any language's from the settings; a script that installs them | Done: 3 sessions, released as 0.14.0, the signed Mac app allowed to run the grammars; downloaded by lighted itself since 0.14.1 |
| **Plugin API** | Plugins that run code, as WASM components with a WIT interface of our own, as the README's plugin strategy decides; only for what language packs and settings cannot do | A design project; weeks rather than sessions |
| **Stabilizing (0.13)** | No new features: the bugs daily use turns up, and whole kinds of them looked for on purpose (what the event loop waits on, who gets which key); a test for every fix | Until its exit rule holds, weeks rather than sessions |
| **1.0** | What a 1.x update promises not to break (settings, keymap, command line, MCP tools); large files and unsaved changes after a crash; the platforms' last steps; a front page for users | 3–5 sessions, plus the decisions |

- **MCP interface**: see the section below.
- **Custom title bar**: see the section at the end. After the MCP interface, or between its steps.
- **macOS** and **Windows**: see the sections at the end. macOS was the first platform after Linux, because it could be tested on real hardware; Windows followed.
- **Language packs**: see the section at the end. Next after macOS: the languages lighted does not know are what you miss most, and adding one needs data, not code.
- **Plugin API**: Zed themes and highlight queries, which need no plugin code, are already read directly, and language packs add whole languages the same way. What is left is plugins that run code; whether they are needed is decided once language packs are in use.
- **Stabilizing** and **1.0**: see the section at the end. 1.0 after stabilizing, which 0.14.0 interrupted for the language packs and which goes on in 0.14.x.

## MCP interface

A running lighted that an AI coding agent such as Claude Code can talk to over the [Model Context Protocol](https://modelcontextprotocol.io). The agent can already read, search and write files itself, and the file watcher already reloads what it writes. So the interface offers only what the editor knows and the disk doesn't.

### What it offers, most useful first

1. **What you're looking at.** The active document, cursor position, selection, open tabs and panes. Then "fix this" or "why does this fail" needs no explanation of where *this* is.
2. **Unsaved changes.** Which documents are modified, and their buffer contents. Without that, the agent edits the disk copy of a file you're halfway through changing. The watcher then leaves your buffer alone, and the two versions split apart without either of you noticing.
3. **The language servers' answers.** Diagnostics, go-to-definition, references, hover types and document symbols, taken from the servers lighted already runs with a warm index. That is faster and more accurate than grepping, and needs no extra `cargo check`.
4. **Showing you things.** Open a file at a line, highlight a range, or open a proposed change as a diff for you to accept or reject.
5. **The integrated terminal's output**, read-only, so the agent can see the error you just ran into.

Left out on purpose: driving the UI, and changing a buffer behind your back. An agent's change reaches a buffer only when you accept it (see the plan below); otherwise it goes to disk, and the watcher reloads it.

### Design

- Each running instance listens on a Unix socket under `$XDG_RUNTIME_DIR`, readable only by you (mode 0600).
- `lighted --mcp` is a small stdio MCP server that the agent starts. It connects to a running instance and passes requests through. With several instances open, it picks the one whose project root contains the agent's working directory (or else one whose folder is inside it, or else one with a file of it open). If no instance has the project open, a tool call says so and names the windows that are running.
- Requests are answered on the UI thread between frames, like the other events, so they see a consistent state. LSP answers are asynchronous anyway and come back through the existing request/response handling.

### Steps

1. **Read-only, items 1–3** (2–3 sessions): the socket, `lighted --mcp`, and tools for editor state, buffers and LSP queries. These carry no risk and settle the protocol. *Built in 0.3.0:* `editor_state`, `read_buffer`, `diagnostics`, `hover`, `definition`, `references`, `document_symbols`, `workspace_symbols`.
2. **Showing things, item 4** (1–2 sessions): open at a location, highlight, and a diff to accept or reject. That last part needs UI work. *Built in 0.3.0:* `show_in_editor`, which opens a file at a place or selects a range (the selection is the highlight). *Still to do:* the diff to accept or reject.
3. **Terminal output, item 5** (1 session). *Built in 0.3.0:* `terminal_output`.

## MCP interface: the plan from here

0.3.0 lets an agent look at the editor. What follows lets it act there, and every action is one you see and can refuse. The steps are in order: each one builds on the one before. The estimates are guesses, like the ones above.

### 4. Changes for you to review (2–3 sessions)

The agent proposes a change. lighted shows it as a diff, and you accept or reject it. This also solves the unsaved-changes problem: an accepted change goes into the buffer, not onto the disk, so your unsaved edits and the agent's stay one version.

*Built in 0.4.0*, except where noted below.

- **The tool.** `propose_change(summary, edits)`, where each edit names its file, an `old_text` that must occur exactly once, and its `new_text`: the shape agents already use for editing files, so they need no line numbers. A new file is a single edit with an empty `old_text`. The edits are checked against the editor's text (unsaved changes included) before anything is shown; an `old_text` that is missing or occurs twice is an error, and nothing is shown.
- **Several files.** One proposal can change several files (a rename does). You review it as one: one diff tab per file, accepted or rejected together.
- **The diff tab.** It reuses the diff tabs that git changes already use: a read-only document with every line, removed lines tinted red and added ones green. It differs in that the old side is the buffer, not the last commit, and it shows the agent's summary in the status bar with the keys to accept (Alt+Enter; Ctrl+Enter already replaces all) or reject (Escape). The line diff is computed in lighted: git compares files on disk, and the buffer may not be saved. A small Myers diff over lines is enough, so no new dependency.
- **Accepting.** The edits go into the document as one undo step, with Ctrl+Z to take them back. A document that had no unsaved changes is saved right away, as `apply_workspace_edit` already does for rename. A file that is not open is written (and a new one created).
- **Stale proposals.** The edits are applied again to the text as it is when you accept: if every `old_text` is still found once, they are made there; if not, nothing changes, the status bar says why, and the proposal can only be rejected. The review tab follows the text (0.7.3): when the file changes, by your typing or on disk, it shows the edits applied to the text as it is now; if they no longer fit, it keeps what it showed and the status line says why.
- **The answer to the agent.** `propose_change` returns at once with an id and "shown to the user". `proposal_status(id, wait_seconds)` returns accepted (with what became of each file), rejected (with why: rejected, or its tabs closed) or pending, waiting up to the given time (at most 25 seconds) for a decision. **Alt+R** rejects with a reason you type, which the agent is given (0.7.2). Waiting inside `propose_change` itself would run into the agent's tool timeout, which you may take longer than.
- **Later, if wanted:** accepting or rejecting single hunks; this is where most of the UI work would be, so it comes after the whole-proposal version has been used for a while.

*Open question:* agents edit files with their own tools and would have to choose `propose_change` instead. The tool instructions can ask for that when the user has the file open with unsaved changes, or when the user asks to review changes. Routing every edit through review would need the agent's own help (in Claude Code a hook on its edit tools could do it); that is for after this step, once it is clear how review feels in daily use.

### 5. The language servers' refactorings (1–2 sessions)

lighted already asks servers to rename, format and fix (code actions), and applies their workspace edits (`app/symbols.rs`). The agent gets the same, and the changes go through step 4's review instead of straight into the documents. *Built in 0.5.0*, except where noted.

A server's change is proposed as edits of the blocks it changes, each with two lines of context, rather than as the file's whole new text: then a proposal can still be accepted after you edit elsewhere in the file.

- `rename_symbol(path, line, column, new_name)`: every file the server would change, as one proposal.
- `code_actions(path, line, column, end_line?, end_column?)` lists the fixes and rewrites the server offers there, by number; `apply_code_action(number)` turns the chosen one into a proposal. An action that only runs a server command (its edits come back afterwards, as `workspace/applyEdit` requests) is run, and those edits are caught into a proposal instead of made; the server is told they are held for review (0.7.4).
- `format_document(path)`: the formatting as a proposal (often a no-op, which is said instead).
- `signature_help(path, line, column)`: read-only, like hover.

### 6. Asking you (1 session)

*Built in 0.6.0.* `ask_user(question, choices?, wait_seconds?)` asks in the window. The question does not take the keyboard when it arrives (your next keys would answer it): it waits in the status bar ("Agent asks (Alt+A): …", cut off where the bar ends), and the window asks the desktop for your attention if it is not in front. Alt+A or a click on that line opens it in the palette: the question above the input, the choices listed (picked with the arrow keys and Enter), and any other typed answer taken as it is. Escape leaves it waiting. `ask_user` waits up to 25 seconds for the answer; if it has not come, it returns an id, and `user_answer(id, wait_seconds)` waits further, the way `proposal_status` does. A question unanswered for half an hour is dropped.

MCP has a feature of its own for this ("elicitation"), but there it is the *agent's* program that asks, in its own window. Asking in the editor fits when the question is about what you see there.

### 7. Running commands where you see them (1–2 sessions)

*Built in 0.6.1.* `run_in_terminal(command, wait_seconds)` types a command into the integrated terminal, runs it, and returns its output and exit status once it is done (or what it printed so far, after `wait_seconds`; `command_status` waits further). The agent could run it itself; the point is that you see it, in your shell, with your environment.

- **Your permission.** A command does not run before you allow it. It is a question as in step 6 ("Run `…` in the terminal?", Alt+A), with three answers: run it, run every command agents ask for until lighted closes, or don't. A typed answer refuses it, and is the reason the agent is given. (The "every command" choice lasts until lighted closes, not in the session: a new start asks again.)
- **Not while you type.** If a program runs in the terminal (its foreground process is not the shell), or you have typed at the prompt since your last Enter or Ctrl+C, the command is refused with a reason rather than mixed into your input. The panel opens if it was closed, without taking the keyboard.
- **Knowing when it is done.** The terminal does not know where a command's output ends. lighted wraps the command, ` printf '\033]777;lighted-run\007'; COMMAND; printf '\033]777;lighted-ran;%d\007' $?` (`$status` in fish), so that the shell prints an invisible marker before it and one with the exit status after it. The output between them is read by a screen of its own, so progress bars and colors come out as plain text. The leading space keeps the line out of the shell's history. You see the wrapped line at the prompt.
- **A terminal of its own (0.7.0).** The terminal panel has tabs, and agents' commands run in theirs, the `agent:` tab, so that a program in yours (an agent itself, say) does not stand in their way.

### 8. Telling the agent what changed (2 sessions, the second an experiment)

The plan was MCP *resources*: the server offers the editor state, the client subscribes, and the agent learns about a new selection or new errors without asking. Claude Code's documentation does not mention resource subscriptions, so nothing says such a notice would reach the agent. Two other ways do:

- **A hook (built in 0.6.2).** `lighted --context` prints, in a few lines, what you have open in the window that has the project: the active file with the cursor and the lines in view, the selection (up to 2,000 characters), files with unsaved changes, error and warning counts, and the proposals and questions waiting for you. Claude Code runs it as a `UserPromptSubmit` hook, and its output goes along with every prompt you send: "fix this" needs no `editor_state` call first. With no such window it prints nothing, and it never takes more than 2 seconds.
- **A channel (built in 0.6.3, an experiment).** Claude Code's *channels* let an MCP server push a message into the running session. **Alt+S** ("Send Selection to Agent…") asks for a note and sends it, with your selection and its file and lines (or the cursor's place), as a message to the agent. The bridge declares the `claude/channel` capability and passes messages on as `notifications/claude/channel`; it waits for them with `channel_listen`, a call the window holds until there is one. Channels are a research preview: a server of one's own needs `claude --dangerously-load-development-channels server:lighted` at every start, and without it the messages are ignored. Worth trying; not worth depending on yet.

### Order and what each step depends on

1. **Step 4** first: steps 5 and 7 build on its review, and it is what makes an agent's edits safe while you have unsaved changes.
2. **Step 5** next: little new code, since the editor already does the refactorings.
3. **Steps 6 and 7** share the "waiting for you" machinery that step 4 introduces (an id now, the answer later).
4. **Step 8** last, and only if the test shows it is used.

## Custom title bar

The window's title bar is the system's, and the menu bar is a row of its own below it. An opt-in title bar of lighted's own would put the menus in the title bar, as VS Code does, and give the document that row's height back.

### What it takes

- **The setting.** `custom_title_bar`, off by default. Read when the window opens (winit's `with_decorations(false)`); a change applies at the next start.
- **The bar.** The menu bar becomes the title bar: the menus on one side, the window's buttons (minimize, maximize, close) on the other, the window title or the version between them. The buttons follow the desktop's layout setting (GNOME's `button-layout`: which buttons, and on which side), read once at start.
- **Moving and resizing.** A press on the bar's empty part moves the window (`drag_window`); a double-click there maximizes or restores it. The window's edges and corners resize it (`drag_resize_window`), with the matching mouse pointer in a band a few pixels wide.
- **Lost on purpose.** The window menu (right-click on the bar) and the window's shadow are the system's, and there is no way to ask for them from inside the window; they go. Snapping to a screen edge by dragging is the compositor's, and is kept.

### Why only Linux, and only opt-in

- **GNOME** draws no title bars for apps: the one there now is winit's own, so a custom one loses nothing native. **KDE and X11** desktops draw a proper bar, which the setting would swap for lighted's: so it stays a choice, not the default.
- **macOS and Windows**, when lighted runs there, need their own way. macOS keeps its native buttons over a content area that reaches the top (a transparent title bar); Windows makes a fully custom bar awkward (Snap Layouts appear over the system's maximize button). Neither was in this milestone; both came with their platforms (see *macOS* and *Windows*).

### Steps

*Both built in one session, in 0.7.5: a window without the system's title bar cannot be resized at all, so the bar was not usable without the second step. Beyond the plan: a right click on the bar opens the system's window menu after all (winit asks the compositor for it), and a thin border frames the window, which has no shadow.*

1. **The bar** (1 session): the setting, the buttons, moving, double-click, the menus in the bar.
2. **Resizing and polish** (≤ 1 session): edges and corners, pointers, the button layout setting, high zoom levels.

## macOS

lighted runs on Linux only. Most of what it is built on already works on a Mac: wgpu draws with Metal, and winit, the clipboard (arboard), the file dialogs (rfd), file watching (notify, with FSEvents), the pseudo-terminal (portable-pty) and the Unix sockets of the MCP bridge are all portable. What does not carry over is a handful of places that ask Linux directly, and what a Mac user expects that a Linux user does not.

### What has to change

- **Where things are.**
  - **The MCP sockets** are in `$XDG_RUNTIME_DIR`, which macOS does not set. There they go into the per-user `$TMPDIR` (`/var/folders/…`), which only the user can read.
  - **The config** stays in `~/.config/lighted`, as command-line tools on a Mac keep it. `~/Library/Application Support` would be the Mac's own place, but the folder is meant to be edited by hand.
  - **Zed's extensions**, where themes and queries are also looked for, are in `~/Library/Application Support/Zed/extensions` on a Mac.
- **What runs in the terminal.**
  - **The login shell** is read from `/etc/passwd`, which a Mac does not use for its users. It would come from the system's user database instead (`getpwuid`).
  - **A tab's name** is the program running in it, read from `/proc/<pid>/comm`; a Mac has no `/proc`. There it comes from `proc_name` (libproc).
  - **Whether the terminal is busy** (process groups, `tcgetpgrp`) works the same on a Mac.
- **The PATH.** An app started from the Dock or Finder does not get the PATH a shell sets up: `rust-analyzer` in `~/.cargo/bin`, `node` from nvm or Homebrew's `/opt/homebrew/bin` are not found, so language servers do not start. At launch lighted asks the login shell for its PATH once (`$SHELL -lic 'echo $PATH'`) and uses that, as VS Code does.
- **Keys.**
  - **Cmd for the editor:** Cmd+S, Cmd+C, Cmd+Z, Cmd+P and the rest, where Linux has Ctrl. The default keymap swaps Ctrl for Cmd. Ctrl stays free for the terminal (Ctrl+C, Ctrl+R) and for the few keys a Mac also uses Ctrl for. A keymap file can name `cmd-` keys.
  - **Option is Alt:** Alt+S, Alt+A, Alt+R and Alt+arrows need it. A Mac's Option key types characters (Option+S is ß), so these shortcuts go by the physical key, not by the character typed.
  - **Mac habits:** Cmd+arrows go to the line's and document's ends, Option+arrows by word, and Cmd+Q, Cmd+W and Cmd+, are what they are everywhere on a Mac.
- **The menu and the title bar.**
  - **The menus:** a Mac puts them in the screen's menu bar at the top, not in the window, so they move there, with lighted's commands and their shortcuts (the `muda` crate). The menu row inside the window goes, and the document gets its room.
  - **The title bar:** the window keeps the Mac's own buttons (red, yellow, green), with the content reaching up under a transparent title bar. That is the Mac's form of `custom_title_bar`, and needs none of the Linux bar's moving and resizing.
- **Getting it.**
  - **An app bundle,** `lighted.app`: Info.plist, an `.icns` icon and the binary. The `lighted` command (for `--mcp` and `--context`) is a link into it.
  - **Signed and notarized:** an app that is not is blocked by Gatekeeper on first start ("cannot be verified"). This needs an Apple Developer account (99 USD a year). Without one, the app can still be opened with right-click → Open, which is fine for testing but not for others.
  - **Built and released:** CI builds and tests on GitHub's macOS runners (Apple Silicon); the release workflow makes a `.dmg` or `.zip`, for Apple Silicon only (Intel Macs are being phased out), signed and notarized in the workflow.

### Steps

1. **It builds and starts** (1 session): CI on macOS (build, clippy, tests), the sockets in `$TMPDIR`, the login shell and tab names without `/proc`, the PATH from the login shell, Zed's folders. Tested on the Mac: a window, the terminal, a language server. *Built in 0.8.0:* everything Linux-specific is in `src/platform.rs`. The sockets go in the folder the system names for the user's temporary files (`confstr`, the same folder `$TMPDIR` names), so the app from the Dock and the bridge from a terminal agree; the PATH is taken only when lighted was not started from a terminal (no `TERM`), and waits at most 3 seconds for the shell.
2. **Keys** (1–2 sessions): Cmd for the editor, Option as Alt by the physical key, the Mac's motions, the menu labels showing ⌘ and ⌥. The keymap file learns `cmd-`. *Built in 0.8.1:* the Mac's keymap is Linux's with Ctrl made Cmd, and a table of exceptions (`MAC_BINDINGS`). Option shortcuts go by the key without modifiers, so unbound Option combinations still type their characters. winit's default Mac menu is turned off: its Quit skipped the unsaved-changes question.
3. **Menu and title bar** (1 session): the menus in the Mac's menu bar, the transparent title bar. *Built in 0.8.2:* the menu bar comes from `MENUS` with muda, plus the lighted and Window menus every Mac app has. Only Cmd shortcuts go in the menu, because macOS hands a menu's key to the menu before the window: Ctrl and Option keys stay with the terminal and typing. A menu command does what its key does in the window (`app::mac_menu`). The window's top strip stays, 28 points high, under a transparent title bar that follows the theme's dark or light. The menus are also in that strip, right of the Mac's buttons: `custom_title_bar` is on by default on a Mac.
4. **The app and the release** (1–2 sessions): the bundle, the icon, signing and notarization, the release workflow, the README's install section for a Mac. *Built in 0.8.2:* `scripts/package-macos.sh` makes `lighted.app` (Info.plist and icon from `assets/macos/`, the icon made from the SVG by `scripts/macos-icon.sh`) and zips it with `ditto`; the release workflow runs it on macOS 15. It signs with the Developer ID and notarizes with the repository's Apple secrets (ad hoc in a fork without them); on your own Mac a keychain profile does it (`NOTARY_PROFILE`).

## Windows

Most of the porting for the Mac was also the porting for Windows: what asks the system directly is in `src/platform.rs`. wgpu draws with DirectX 12 (or Vulkan), and winit, the clipboard, the file dialogs, file watching and the pseudo-terminal (ConPTY, through portable-pty) work as they are. Tested on a Windows 11 machine on ARM64.

### What has to change

- **Where things are.** The config in `%APPDATA%\lighted` (where Windows programs keep their settings; `$XDG_CONFIG_HOME` still wins); the MCP sockets in `%LOCALAPPDATA%\lighted`, which only the user can open; Zed's extensions in `%LOCALAPPDATA%\Zed`.
- **The MCP bridge.** Windows has had AF_UNIX sockets since Windows 10 1803, so the bridge keeps its sockets (through the `uds_windows` crate: std has them only behind an unstable feature) instead of named pipes. The folder's access list does what mode 0700 does elsewhere.
- **Paths.** `canonicalize` gives `\\?\C:\…` on Windows, which git and language servers do not understand and which does not compare equal to `C:\…`: `platform::canonicalize` drops the prefix where it is not needed, and clippy (`clippy.toml`) refuses the std one. File URIs are `file:///C:/…`; a server's `c:` comes back as `C:`. git writes `C:/…` and wants `/` in paths inside the repository.
- **The terminal.** PowerShell is the shell (`pwsh` where it is installed, else Windows PowerShell). There are no process groups: the program a tab is named after, and what makes the shell busy, is the shell's newest child process. ConPTY does not end the output when the shell exits, so the shell's process is waited for.
- **`run_in_terminal`.** The markers around a command are printed with `Write-Host` and `[char]27`, and the status is `$?` or `$LASTEXITCODE`. ConPTY passes the markers on at once but the output only when it next draws, so the end marker may come first: the output is taken in until it has stopped for 300 ms, without the prompt's line. In cmd.exe, which cannot print the markers, agents' commands are refused.
- **Keys** are Linux's, except that AltGr arrives as Ctrl+Alt: a key pressed with both that types a character and is not bound is typing (`@`, `{`, `|` on many layouts). The **title bar** is lighted's own by default (`custom_title_bar`), as Windows apps such as VS Code have it: the menus in it, buttons as wide as the system's, and the system's shadow, border and rounded corners kept (winit's undecorated shadow). What it loses is Snap Layouts on the maximize button, which need the window to answer `WM_NCHITTEST` with `HTMAXBUTTON`; dragging to a screen edge still snaps.

### Steps

1. **It builds and starts** (1 session): CI on Windows (x64 and ARM64), the folders, the sockets, the paths, the terminal and `run_in_terminal` as above. *Done (0.10.0).* Tested on Windows 11 (ARM64): the window, the file tree with git, highlighting, the tests (the terminal ones against real PowerShell in ConPTY). Since then: the slow opening of files when a language server exits at once, a built-in palette of lighted's own, the title bar, and pictures, PDFs and hex dumps (on every platform).
2. **Daily use** (1–2 sessions): language servers started as `.cmd` shims (npm installs `typescript-language-server.cmd`, which `Command` does not find by its bare name), Explorer's "Open with", high-DPI and mixed-DPI monitors, the window's icon. *Done (0.10.0); mixed-DPI monitors in 0.12.6, tried with 125% and 150%.* Also done: lighted.exe is a windowed program (no console window), files keep their `\r\n` line breaks and byte-order mark, and text in UTF-16 or Windows-1252 opens as text and is saved in it.
3. **The release** (1–2 sessions): an MSI and a zip, for x64 and ARM64, from the release workflow on GitHub's Windows runners; then a winget package; the README's install section. In this order:
   1. **The icon in the executable**, so Explorer, the taskbar and the Start menu show it.
   2. **"Open with" and PATH**: the MSI registers lighted for text files (Explorer's "Open with", not taking over any file type) and puts `lighted` on the PATH, so that `lighted .` works in a terminal as on Linux and the Mac.
   3. **The MSI**, built with WiX 5 from `assets/windows/lighted.wxs` (by `scripts/package-windows.ps1`, not `cargo-wix`, whose templates are WiX 3's and per machine): Windows' own installer format, so installing, upgrading and uninstalling are the system's (an entry in Settings → Apps), and IT departments can deploy it. Installed per user, without administrator rights. Next to it a **zip** with `lighted.exe`, for those who want nothing installed.
   Steps 1 to 3 are done (0.10.0): the release workflow builds the MSI and the zip on `windows-2025` and `windows-11-arm`, and installs the MSI there to check that it runs. Explorer's folder menu also has "Open in lighted".
   4. **winget** (`winget install lighted`): a manifest submitted to Microsoft's winget-pkgs repository, pointing at the MSI of the GitHub release; each release updates it.

   *Not chosen:* a setup program (Inno Setup, NSIS), which does in its own scripts what an MSI leaves to Windows, and suits managed machines less; MSIX, which must be signed even outside the Store, and whose sandbox gets in the way of an editor that starts shells, language servers and git.

   **Signing**: the Windows releases stay unsigned. SmartScreen warns when the download is opened ("Windows protected your PC", then "More info → Run anyway"), which the README says.

## Language packs

lighted knows 14 languages, each compiled in (`src/language.rs`): its tree-sitter grammar, its queries and its language server's command. Zed knows hundreds, through extensions. Most of what makes a language is data, though, and lighted already reads some of Zed's: its themes, and the `highlights.scm` of an installed extension in place of lighted's own for a language it knows.

A language needs:
- **A grammar**, which tells tree-sitter how to parse it. Grammars are C code, compiled in today; tree-sitter can also load one compiled to WASM while the program runs (the crate's `wasm` feature, which brings wasmtime). That is how Zed loads its languages.
- **Queries** (`.scm`): highlighting, and where they exist indents, brackets and folds.
- **A few settings:** the file extensions and names, the comment marks, and the language server's command.

None of it runs code of the pack's own, so a language pack is a folder, not a plugin.

### Design

- **Zed's layout.** A pack is laid out as an installed Zed language extension is: `grammars/<name>.wasm`, and `languages/<name>/` with `config.toml` (Zed's: `name`, `grammar`, `path_suffixes`, `line_comments`, `block_comment` …) and the `.scm` files. Existing extensions then work as they are, without a format of lighted's own.
- **Where:** `~/.config/lighted/languages/`, one folder per pack, read at startup.
- **Language servers:** in a Zed extension, starting the server is WASM code against Zed's extension API, which often downloads the server too. lighted does not run that code: the command comes from a `[servers]` table in the settings (`elixir = ["elixir-ls"]`), which can also replace the command of a built-in language. You install the server yourself, as for the built-in languages now.
- **Built-in languages stay compiled in**, so lighted works with no packs and without loading WASM for them. A pack for a language lighted knows replaces its queries, as Zed's `highlights.scm` does today.
- **Getting packs:** from the extensions' own repositories (public, each with its licence), built with tree-sitter's CLI (`tree-sitter build --wasm`), or copied from a Zed installation. Not downloaded from Zed's servers on lighted's behalf: their terms are for Zed.

### Risks

- **Size and build time:** wasmtime adds several MB to the binary and to every build. Measured in step 1, before anything else depends on it.
- **The grammar's ABI:** a grammar is built for a range of tree-sitter versions. One that lighted's tree-sitter cannot load is said in the status bar and skipped; rebuilding it with a newer CLI fixes it.
- **The language table is static today** (`&'static Language`): languages found at startup have to join it, with names and extensions that can collide with the built-in ones (the pack wins, and the status bar says so).
- **Queries written for Zed:** some use captures or predicates Zed adds. Unknown captures are left uncolored; checked against a handful of real extensions in step 2.

### Steps

1. **A WASM grammar** (1 session): the `wasm` feature, one grammar loaded from a file, a document highlighted with it; the binary's size and the build time before and after. If they are too high, the fallback is native grammars built as shared libraries (`.so`, `.dylib`), which need no wasmtime but a C compiler where the pack is built. *Done, and kept*: the binary grows by 6.7 MB to 45.8 MB (2.7 MB compressed), a clean release build from 77 s to 106 s; a grammar loads in 11 to 63 ms, parses about 40 % slower than a native one, and a keystroke costs the same.
2. **Packs from a folder** (1–2 sessions): Zed's `config.toml` and the queries read from `~/.config/lighted/languages/`; the language table extended at startup; comment marks, folds and indents from the pack. Tested with a few of Zed's extensions (Elixir, Zig, Lua, Svelte). *Built* (`src/language_pack.rs`) and tested with Java, C#, Zig and Svelte: colors, embedded languages and comment marks. Folds and indents go by the text's indentation for every language, so a pack's queries for them are not read. The signed Mac app needs an entitlement for code made at run time: tested on a Mac, the hardened runtime ends the app with SIGKILL when a grammar is compiled; `allow-jit` is not enough, `allow-unsigned-executable-memory` is (`assets/macos/lighted.entitlements`).
3. **Language servers from the settings** (1 session): the `[servers]` table, for packs and to override the built-in languages; the settings file's checks know it. *Built*: the table, applied when the settings are saved; and the usual servers of Java, C#, Zig and Svelte are known, so that their packs need no setting.
4. **Getting a pack** (1 session): `scripts/language-pack.sh <repository>` clones an extension, builds its grammar to WASM and installs the folder; the README's section on languages says how, and which servers to install. *Built*: it takes several extensions at once, by name, URL or folder, and installs every language they have a grammar for, at the commits they name; the guide says how. With Java, C#, Zig and Svelte that is ten languages.

5. **Packs from lighted itself**: Get Language Pack… in the palette lists packs and installs the one picked, the same on all three systems, with the grammars built already: no git, no Node, no compiler. *Built*: lighted's own repository builds and publishes them (`scripts/language-packs.txt`, five packs, 1.2 MB in all), not Zed's extension service, so lighted depends on nobody's terms. Swift is new among them. The script stays for every other extension.

### Open

- **The script on Windows**, now only for packs that are not published. It needs Git, and Git for Windows brings Git Bash, so a PowerShell script of its own would save nobody an installation, only cost a second script to keep in step. First: run it in Git Bash on Windows (it knows `%APPDATA%`, but has not run there). If it works, the guide says so and the Windows downloads carry it, as those for Linux and the Mac do.

## 1.0

1.0 is a promise more than a feature: that a 1.x update does not break what people have set up, and that lighted does not lose their work. 0.10.0 was the first release on all three systems; what is between it and 1.0, as gone through after it:

### What 1.0 promises to keep

Written down in the README (a short *Compatibility* section) before 1.0, and kept through 1.x. *Written in 0.11.4*: the MCP tools keep their names and parameters, their answers may say more or say it differently; the environment variables, `--context` and `snippets.json` are kept too; the session and the backups, the default key bindings and the Alt+S channel are not promised.

- **`settings.toml`**: keys keep their names and meaning. New keys may come; a renamed key keeps working, with a notice, as `settings.json` became `settings.toml` in 0.7.6.
- **The keymap file and the command names** (`goto-bracket`, `expand-selection` …), which keymaps name.
- **The command line**: `lighted FILE:LINE:COL`, `lighted DIR`, `--help`, `--version`, `--mcp`.
- **The MCP tools** (names, parameters, answers), which agents' setups and prompts depend on: the riskiest promise, since the MCP plan above is not finished. From 1.0, changes to them only as new versions of a tool, the old one kept.
- **Zed's themes and `highlights.scm`**: what is read today keeps being read; nothing is promised about what Zed adds to its formats.

### Not losing work: to find out, and fix, before promising it

- **Large files.** Tried in 0.11.1, on generated logs, code and JSON:
  - *Colors* were the cost: tree-sitter takes about 0.2 s and 100 MB of memory for each megabyte of code (a 42 MB Rust file: 23 s and 7 GB). Since 0.11.1 a file over 4 MB opens without colors or a language server, and the status bar says so.
  - *Plain text* copes: a 200 MB log opens in under a second, but takes 1.7 GB, about eight bytes for every byte of the file. Most of that is the layout library's line for every line of the file, built at once whether it is shown or not. Building them only for what is shown is the next step, if memory turns out to matter.
  - *A very long line* did not cope: 20 MB of JSON on one line took 5 s and 5 GB to show, even without colors, since the layout library lays out a line whole. 1 MB lines were made quick in 0.10.4 and 0.10.8. Since 0.11.3 a file with a line over 4 MB opens read-only, that line shown in pieces, in a tenth of a second; Format Document makes it editable.
- **A crash with unsaved changes.** Checked: unsaved changes to files were lost, documents without a file were kept only by the session (every 30 s, and only with a folder open), and saving wrote files in place, so a power cut in the middle could leave one cut off. Since 0.11.2 unsaved changes are backed up a few seconds after they are made and come back at the next start, and files are saved whole or not at all.
- **Line breaks and encodings**: done in 0.10.0 (`\r\n` and byte-order marks kept, UTF-16 and Windows-1252 read and saved in them).

### Platforms

- **Windows**: winget. The installer stays unsigned.
- **Linux**: only the tarball so far. A Flatpak or an AppImage would install lighted as other apps are; not for 1.0, soon after.
- **The oldest systems supported**, written down in 0.12.1: Ubuntu 22.04 (glibc 2.35: the aarch64 release ran there, window included, with 22.04's own libraries), macOS 11 (the program's minimum is 11.0, and nothing in it is newer) and Windows 10 1809, not 1803 as said before: the terminal needs the pseudo-console (ConPTY), which came with 1809.

### Gaps 1.0 may leave open, if it says so

- **Accessibility**: lighted draws all its text on the GPU, so screen readers see none of it. A real gap for an editor, and a large piece of work (AccessKit); named in the README as a known limitation rather than made a condition of 1.0.
- **Plugins and language packs**: the 14 languages built in, as planned above.
- **Updates**: lighted does not look for new versions; they are announced on GitHub (and through winget, or later Homebrew, where it comes from there).
- **The interface is in English only.**

### How it presents itself

The README is a developer's record ("a spike, not a framework", the phases of its building). 1.0 needs a front page for users: what lighted is, how to install it, the first steps and the keys; the design notes further down, or in a file of their own. *Done in 0.12.7*: the README is the front page (what lighted is, installing, first steps, the main keys, agents in brief); the full reference is `docs/GUIDE.md`, and building, releasing and the design notes are `docs/DEVELOPMENT.md`.

### Stabilizing first (0.13)

In December 2026, with 0.12.8, lighted was not close to 1.0: too many bugs, some subtle and some less so. Most of them were not in new code but where two features meet, each right on its own and tested on its own:

- *One window per folder* (0.12.5) met the MCP socket: a window opening a folder asked every lighted whether it had the folder, itself too, and waited 3 s for its own event loop, which was the one asking (fixed in 0.12.8).
- *The Mac's menu bar* met *the terminal*: a key the menu shows is a key the menu takes, so showing F9 there would have taken it from htop (0.12.8 passes such a key on to the terminal).

So 0.13 adds no features. It is for:

- **What daily use turns up**, on the Mac and on Windows, each with a test that fails without the fix, so that what is stabilized stays so.
- **Whole kinds of bug, looked for on purpose** rather than one at a time:
  - *What the event loop waits on.* Anything it waits for outside itself freezes the window, and macOS writes a hang report of it. Known: the other windows are asked one after another, up to 3 s each, when a folder is opened; backups are flushed to the disk (`F_FULLFSYNC`) on the event loop, seen in a hang report of 0.12.7. To go through: the sockets, the disk, git, the language servers, the clipboard.
  - *Who gets a key.* The same key is the document's, the terminal's, the menu bar's, the file tree's or the palette's, and on a Mac Option types characters. A table of which key goes where in which state, checked against the code, and tests for it.
- **The hang reports** in `/Library/Logs/DiagnosticReports/lighted_*` (on Windows, Reliability Monitor's "Stopped responding" entries), read after each release.

It ends when its exit rule holds: two to three weeks of daily use on the Mac and on Windows without a bug that loses work or freezes the window. Then a release candidate for 1.0.

0.14.0 brought the language packs in between, a feature after all. Stabilizing goes on in 0.14.x, bugs only, with the same exit rule; the packs are part of what daily use is to try.

### The way there

0.10.x for what daily use turns up; 0.11 (done) with formatting of JSON, YAML and TOML by lighted itself, and files of a megabyte on one line opened and typed in quickly; 0.12 (done) with large files, crash safety (and hot exit) and the compatibility section; then 0.13 to stabilize (above), interrupted by 0.14 with the language packs and continued in 0.14.x, and 1.0 after a release candidate. First for 1.0: the platforms' last steps (Windows signing, the oldest systems supported written down), then the front page for users.
