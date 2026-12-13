# lighted

A native, GPU-rendered editor in Rust — the "how hard is it to build a Zed clone?" experiment, made real.

![lighted logo](./assets/desktop/io.github.bml303.lighted.svg)

**Current state: usable day to day on Linux, macOS and Windows.** Tree-sitter highlighting with Zed themes; language servers (diagnostics, completion, go to definition, rename, quick fixes, inlay hints); split panes, tabs and a file tree; project-wide search and a command palette; git (change markers, diffs, staging, commits, branches, blame); an integrated terminal, a Markdown preview, pictures and PDFs, code folding, snippets and sessions; and an interface for AI coding agents such as Claude Code (MCP), whose changes you review before they are made. It runs on Linux (Wayland and X11, x86_64 and aarch64) and on macOS (Apple Silicon); [releases](https://github.com/bml303/lighted/releases) have a ready-made archive for Linux and a signed app for the Mac, and [CHANGELOG.md](CHANGELOG.md) says what changed in each version.

## The stack

| Concern            | Crate                          | Role |
|--------------------|--------------------------------|------|
| Window + input     | `winit`                        | OS window, events |
| GPU abstraction    | `wgpu`                         | Vulkan / Metal / DX12 |
| Text → pixels      | `glyphon`                      | cosmic-text + wgpu middleware |
| Shaping & layout   | `cosmic-text` (via glyphon)    | glyphs, runs, font fallback, cursor motion |
| Syntax trees       | `tree-sitter` + grammar crates | parse the doc for highlighting |
| Rasterization      | `swash` (via glyphon)          | glyph bitmaps |
| Glyph atlas        | `etagere` (via glyphon)        | packs glyphs into a texture |
| Cursor + selection | batched wgpu vertex buffer     | solid rectangles (non-text geometry) |
| Clipboard          | `arboard`                      | system copy / cut / paste |
| File dialogs       | `rfd`                          | native open / save dialogs (XDG portal) |
| File watching      | `notify`                       | inotify etc.: changes by other programs |

`glyphon` does the heavy lifting (shape → rasterize → atlas → one instanced draw
call). The cursor and selection highlights are drawn with a dedicated pipeline
that takes a vertex buffer of rectangles. Syntax colors ride along with the
text: tree-sitter emits colored spans per line, which become the cosmic-text
attributes of that line — no extra render passes.

## Run it

```sh
cargo run                  # offers the folders opened before, each with its tabs
cargo run -- path/to/file  # opens a file
cargo run -- path/to/dir   # opens a folder in the file tree, with its tabs
```

The program itself takes any number of files, one folder, and a place in a file:

```sh
lighted a.rs b.rs          # both, each in a tab; the first is shown
lighted src/main.rs:42:7   # at line 42, column 7 (the column is optional)
lighted . notes.md         # the folder in the file tree, the file open
lighted --help             # the options, the config files, the environment
lighted --version
```

**Systems supported**, the oldest of each (checked for 0.12.1; kept through 1.x unless a release says otherwise):

- **Linux**: glibc 2.35, as Ubuntu 22.04 has it (the releases are built there), on x86_64 or aarch64, under Wayland or X11, with a Vulkan or OpenGL driver. The program needs only the C library at start; the display and the graphics driver are loaded when the window opens. Checked by running the aarch64 release on Ubuntu 22.04 with its own libraries.
- **macOS 11** (Big Sur), on Apple Silicon: the app says so (`LSMinimumSystemVersion`), the program is built for it (its minimum is 11.0, and nothing in it was built for a newer one), and the newest system framework it uses is from macOS 11.
- **Windows 10 version 1809** (October 2018 Update) or 11, x64 or ARM64: the terminal needs the pseudo-console Windows has had since 1809, the agent bridge the sockets it has had since 1803.

**From a release.** The [releases page](https://github.com/bml303/lighted/releases) has an archive for x86_64 and one for aarch64, each with a `.sha256` beside it. It is laid out like an install prefix, so copying its contents installs the program, its launcher and its icon:

```sh
sha256sum -c lighted-*-linux.tar.gz.sha256
tar -xzf lighted-*-linux.tar.gz
cp -r lighted-*-linux/bin lighted-*-linux/share ~/.local/
```

(They are built on Ubuntu 22.04 and so need its C library or a newer one: glibc 2.35.)

**On a Mac** (Apple Silicon, macOS 11 or later), the releases page has `lighted-*-arm64-macos.zip` with `lighted.app` in it. Check it, unpack it and move the app to Applications:

```sh
shasum -a 256 -c lighted-*-arm64-macos.zip.sha256
ditto -x -k lighted-*-arm64-macos.zip /Applications
```

The app is signed with a Developer ID and notarized by Apple (from 0.8.2), so it opens without a warning. A zip you build yourself is signed ad hoc and is not stopped either, since it was not downloaded. Started from the Dock or the Finder, lighted takes the `PATH` from your login shell, so it finds the language servers a terminal would.

To start it from a terminal as well (`lighted .`), link the program inside the app to a folder on the `PATH`:

```sh
ln -s /Applications/lighted.app/Contents/MacOS/lighted /opt/homebrew/bin/lighted
```

To build the app yourself: `cargo build --release && scripts/package-macos.sh` writes the zip to `target/dist/`.

**On Windows** (10 version 1809 or later, or 11; x64 or ARM64; from 0.10.0), the releases page has an installer, `lighted-*-x86_64-windows.msi` or `lighted-*-aarch64-windows.msi` (for ARM64, such as a Snapdragon laptop). It installs lighted for you alone, without administrator rights, in `%LOCALAPPDATA%\Programs\lighted`. lighted is then in the Start menu and on your PATH (`lighted .` in a terminal opened afterwards), in Explorer's "Open with" for text files, and in a folder's menu as "Open in lighted" (on Windows 11 under "Show more options"). It does not make itself the program for any kind of file. Settings → Apps uninstalls it; a newer installer replaces an older version. To check the download first, in PowerShell:

```powershell
(Get-FileHash lighted-0.10.0-x86_64-windows.msi).Hash   # the same as in the .sha256 beside it
```

The installer and `lighted.exe` are not signed yet, so Windows warns before running them ("Windows protected your PC": *More info*, then *Run anyway*). For those who want nothing installed, `lighted-*-windows.zip` has `lighted.exe` alone, to run from wherever it is unpacked.

To build them yourself: `cargo build --release` and then `scripts\package-windows.ps1` writes both to `target\dist\` (the MSI needs WiX 5: `dotnet tool install --global wix --version 5.0.2`).

**Making a release.** Every release has a version of its own in `Cargo.toml`, with a section in `CHANGELOG.md` and a line in the metainfo (a test says so if one is missing). A tag on `main` that is that version — `git tag vX.Y.Z && git push origin vX.Y.Z` — makes the release: `.github/workflows/release.yml` builds both Linux architectures and packs them with `scripts/package.sh`, builds `lighted.app` with `scripts/package-macos.sh`, and publishes them with that section as the notes.

The Mac's app is signed with a Developer ID and notarized when the repository has these secrets (Settings → Secrets and variables → Actions); without them it is signed ad hoc:
- `MACOS_CERTIFICATE` — the *Developer ID Application* certificate with its private key, exported from Keychain Access as a `.p12`, in base64 (`base64 -i certificate.p12 | pbcopy`), and `MACOS_CERTIFICATE_PASSWORD`, the password it was exported with;
- `NOTARY_APPLE_ID` (the Apple ID's email), `NOTARY_TEAM_ID` (the team's ten-character ID, on developer.apple.com under Membership) and `NOTARY_PASSWORD` (an app-specific password, made at account.apple.com).

To sign and notarize on your own Mac instead, store the password in the keychain once (`xcrun notarytool store-credentials lighted-notary --apple-id … --team-id …`) and run `MACOS_SIGN_IDENTITY="Developer ID Application: …" NOTARY_PROFILE=lighted-notary scripts/package-macos.sh`.

The app's icon, `assets/macos/lighted.icns`, is made from the SVG icon by `scripts/macos-icon.sh` (with `rsvg-convert`, from Homebrew's `librsvg`); run it again when the SVG changes.

**In the desktop's menus.** `assets/desktop/` has what a desktop needs to list the app, show its icon and offer it for text files and folders ("Open With"): a launcher, an icon and a description for software centres. For one user, with the binary somewhere on the `PATH`:

```sh
cargo build --release
install -Dm755 target/release/lighted ~/.local/bin/lighted
install -Dm644 assets/desktop/io.github.bml303.lighted.desktop -t ~/.local/share/applications
install -Dm644 assets/desktop/io.github.bml303.lighted.svg -t ~/.local/share/icons/hicolor/scalable/apps
install -Dm644 assets/desktop/io.github.bml303.lighted.metainfo.xml -t ~/.local/share/metainfo
update-desktop-database ~/.local/share/applications
```

The window names itself `io.github.bml303.lighted`, which is how the desktop finds the launcher and the icon for it.

**What it needs to run** (Linux, x86_64 or aarch64):
- a graphical session: Wayland, or X11;
- a GPU driver: Vulkan, or OpenGL through EGL (Mesa's software renderers will do);
- of the system's libraries only the C library is linked; `libwayland-client` or `libX11`/`libxcb`, `libxkbcommon` and `libvulkan` or `libEGL` are loaded when the window opens — a desktop has them;
- for the file dialogs, the desktop's portal (`xdg-desktop-portal`), which GNOME and KDE bring along.

Everything else is optional and missed quietly: `git` (no change markers, no source control), the language servers (no diagnostics or completion for that language), a login shell other than `/bin/sh` for the terminal. Nothing needs to be installed beside the binary, and nothing needs to exist in the home directory: the config folder is made when something is first saved there.

A file that does not exist yet opens empty and is made by saving. One that cannot be read (no permission) is not opened: a read-only tab says why. One that is not text opens for what it is: a picture, a PDF, or else a hex dump (see *Pictures, PDFs and other files*). If the window cannot be made — no graphical session, no GPU driver — it says so in a line and exits with status 1; an argument it does not understand is status 2.

For a build to keep, `cargo build --release` makes `target/release/lighted` (optimized, stripped; it needs nothing beside it). Building takes Rust 1.100 or newer and a C compiler (for the tree-sitter grammars).

Every pull request is checked by CI (`.github/workflows/ci.yml`) on x86_64 and aarch64 Linux, on macOS (Apple Silicon) and on Windows (x64 and ARM64): `cargo fmt --check`, `cargo clippy --all-targets` with warnings as errors, `cargo test`, and a release build. On x86_64 Linux it also runs the stress tests in release (`src/stress.rs`: `cargo test --release stress:: -- --ignored --test-threads=1`): one-line JSON and JavaScript of a megabyte, 300 000 lines, a line of emoji, right-to-left and combining characters, brackets nested 5 000 deep, and bytes of every kind for decoding. They check that opening, typing, searching, formatting and undoing such text finishes, and that twice the text takes not much more than twice as long, a ratio rather than a time limit.

**Keyboard controls:**
- **Type** to insert text
- **Arrow keys** to move the cursor
- **Shift + arrows** to extend the selection
- **Home/End** to jump to line start/end
- **PageUp/PageDown** to move by viewport
- **Enter** to insert a newline
- **Backspace/Delete** to delete

**Mouse controls:**
- **Click** in the document to position the cursor; **Shift+click** extends the selection
- **Drag** to select text (dragging past the top/bottom edge scrolls)
- **Double-click** selects a word, **triple-click** a line
- **Click a tab** to switch; **click the ×** on a tab to close it
- **Click a sidebar entry** to open a file, or to open/close a directory in the tree
- **Scroll the mouse wheel** over the document to scroll it

**On a Mac**, the keys below are the Mac's: **Cmd** wherever they say Ctrl (Cmd+S, Cmd+C, Cmd+P, Cmd+Shift+P …), and **Option** wherever they say Alt. The exceptions, where a Mac (or VS Code on a Mac) has its own key, or the system has the Cmd key:
- **Option+← / →** move by word, **Cmd+← / →** to the line's start and end, **Cmd+↑ / ↓** to the document's; with **Shift** they select. **Option+Backspace** deletes the word before the cursor, **Cmd+Backspace** everything before it on the line.
- **Cmd+G / Cmd+Shift+G** — next / previous match; **Cmd+Option+F** — replace
- **Ctrl+Option+↓ / ↑** (or Option+F3 / Option+Shift+F3) — next / previous change; Cmd+Option+↓ / ↑ add cursors
- **Ctrl+Shift+→ / ←** — expand / shrink the selection (Cmd+Shift+↑ / ↓ select to the document's start and end)
- **Cmd+Option+→ / ←** (or **Ctrl+Tab**) — next / previous tab; **Ctrl+Cmd+→ / ←** — next / previous pane, with **Shift** move the tab there; **Cmd+Option+↑ / ↓** — add a cursor above or below
- These keep **Ctrl**: **Ctrl+Space** (completion; Cmd+Space is Spotlight), **Ctrl+\`** (terminal), **Ctrl+Shift+G** (source control), **Ctrl+-** (go back). **Cmd+click** goes to a definition.
- **Option** shortcuts (Option+S, Option+A, Option+R, Option+↑ …) go by the key, whatever character the layout puts on Option with it; any other Option combination types its character, as everywhere on a Mac.
- In the terminal, **Cmd+C / Cmd+V** copy and paste, other Cmd keys are the editor's, and **Ctrl** keys go to the shell (Ctrl+C, Ctrl+R). Option types its characters there too; with the arrow keys and Backspace it is Alt.
- Menus show the keys the Mac way: ⌘ Cmd, ⌥ Option, ⇧ Shift, ⌃ Ctrl.
- **Accents** from a dead key combine with the next letter (^ then e is ê); until it is typed, the accent shows underlined at the cursor (in the palette and the find bar, in their input). The system's pop-ups — the accent menu of a held key, the emoji picker (Ctrl+Cmd+Space) — open at the cursor.

**Editing shortcuts:**
- **Ctrl+C / Ctrl+X / Ctrl+V** — copy / cut / paste (system clipboard)
- **Ctrl+Z**, **Ctrl+Shift+Z / Ctrl+Y** — undo, redo
- **Ctrl+A** — select all
- **Ctrl+Shift+↑** — expand the selection to the next larger piece of syntax: a word, what is between brackets, the brackets with it, a call, a statement, a block, a function. **Ctrl+Shift+↓** shrinks it back the same way. Only the main cursor; the others go. Pieces come from the syntax tree, so this needs a known language.
- **Tab** — indent the selected lines, or insert whitespace to the next indent stop
- **Shift+Tab** — outdent the selected lines (or the cursor's line)
- **Enter** — new line, keeping the current indentation (one level deeper after `{`, `(` or `[`)
- **Brackets and quotes** — typing `(`, `[`, `{`, `"` or a backtick also inserts the closer (and `'` outside Rust files); typing the closer steps over it; with a selection the opener wraps it; Backspace inside an empty pair removes both
- **Alt+↑ / Alt+↓** — move the current line up or down
- **Ctrl+/** — comment the selected lines (or the cursor's line) out, or back in if they all are comments: `//`, `#`, `<!-- -->` or `/* */`, depending on the language. Blank lines are skipped, and the marks line up at the least indented line.
- The bracket next to the cursor — `()`, `[]`, `{}` — and the one it pairs with are tinted and underlined. Pairs are found in the syntax tree, so a bracket in a string or a comment pairs with nothing; in files of no known language, and in code embedded in another language, nothing is marked.
- **Ctrl+M** (also on a Mac) goes to the bracket that pairs with the one next to the cursor; away from brackets, to the opening bracket of the pair the cursor is in. The cursor lands outside the pair — before an opening bracket, after a closing one — so pressing again comes back. On a Mac, **Ctrl+Shift+M** selects up to there instead (from before an opening bracket, the whole pair); on Linux that key is the Problems list. Every cursor goes. In the Go menu as *Go to Matching Bracket*.

**Find in file:**
- **Ctrl+F** — open the find bar (shown in the status bar); a single-line selection becomes the query
- **Enter / Shift+Enter** or **F3 / Shift+F3** — next / previous match
- **Esc** — close the find bar; clicking into the document keeps it open and returns typing to the document
- Lowercase queries ignore case; a query with an uppercase letter matches exactly
- **Ctrl+H** — find bar with a replace field; **Tab** switches between the two fields
- **Enter** in the replace field — replace the current match and move to the next; **Ctrl+Enter** — replace all (one undo step)

**Session:**
- **Each folder keeps its tabs.** Opening a folder — from the list at start, **Ctrl+Alt+O**, **Ctrl+Shift+O** or `lighted DIR` — opens the files that were open in it when it was last left: in their panes and tab order, each at its cursor and scroll position, with the tab that had the keyboard, and the terminal if it was open. Files that no longer exist are skipped; previews and diffs are not remembered; a file that was open in two panes comes back in the first. Each folder's session is a file in `~/.config/lighted/sessions/`.
- **Started without arguments**, lighted lists the folders opened before (as **Ctrl+Alt+O** does): **Enter** opens one with its tabs, **Escape** starts without one. A run started with a file opens just that file, and writes no folder's session unless a folder is opened.
- **A folder is open in one window.** Opening a folder that another lighted window has open — `lighted DIR`, **Ctrl+Alt+O**, **Ctrl+Shift+O** or the list at start — brings that window to the front instead of opening it a second time: its session and the unsaved changes kept for it are the folder's, and a coding agent working in it finds the one window. (Only a lighted of 0.12.5 or later is found so.)
- The window's own session is `~/.config/lighted/session.json` (or the path in `$LIGHTED_SESSION`, with the folders' sessions in `sessions/` beside it): the window's size and whether it was maximized — the window opens like that at every start, with or without arguments — the terminal panel's height, and the documents without a file. Until 0.11.2 there was one session, of the last folder; at the first start it becomes that folder's session.
- **Documents without a file are kept whole**, by the window rather than a folder. Quitting does not ask about them: an untitled tab with text in it is back at the next start without arguments, unsaved as it was (closing such a tab still asks). Moving on to another folder takes them along. A run started with a file takes them along, so they are not lost.
- While the app runs, the session is written again every half minute in which something about it changed, and within seconds of a change to a document without a file — a crash or a killed session loses little.
- **Quitting keeps unsaved changes** (hot exit). Ctrl+Q, or moving on to another folder, does not ask about unsaved changes to files: they are kept (in the backup folder below) for the folder that was open, and when it is opened again its files come back with the changes, unsaved as they were (**Ctrl+Z** takes them away), and the status bar says so, also if a file was changed on disk since. A file opened elsewhere before then gets its changes back too. Read-only documents still ask, and if the changes cannot be written, nothing closes and the status bar says why. The setting `hot_exit = false` asks as before.
- **Unsaved changes survive a crash.** A few seconds after a document changes, its unsaved text is copied to `~/.config/lighted/backup/` (or the folder in `$LIGHTED_BACKUP`); the copy goes once the changes are saved or dropped, and they go when lighted quits normally, unless kept for next time (above). After a crash, a power cut or a killed lighted, the next start opens those documents with the unsaved changes back (**Ctrl+Z** takes them away again), and the status bar says so; also if the file was changed on disk since. A second lighted window leaves the backups of one that is running alone.
- **Saving writes a file whole or not at all**: to a temporary file beside it, flushed to the disk, then renamed over it, keeping its permissions and writing through a symbolic link to the file it names. A file with several names (hard links), one owned by someone else, or one in a folder where no file can be made is written in place, as before. `session.json` and the other files lighted writes for itself are written the same way.

**Settings:**
- **Ctrl+,** (or **Open Settings File** in the File menu and the palette) opens `~/.config/lighted/settings.toml` (or `$XDG_CONFIG_HOME/lighted/settings.toml`, or the path in `$LIGHTED_SETTINGS`), a [TOML](https://toml.io) file with every setting in it, each with a comment saying what it does. Settings it does not have yet are added (with their defaults) when you open it. Saving the file applies it at once; anything wrong with it is said in the status bar, and the rest still applies. While you edit it, what is wrong is marked where it is, like a language server's diagnostics (hover, the status bar, the Problems list, F8): a value of the wrong kind or out of range, a theme or font that is not there, TOML that does not parse (errors), a setting lighted does not know, with the one you may have meant (a warning). A setting commented out (`# theme = "one dark"`) or left out has its default.
  - `theme` — a Zed theme: the name of one of its variants (`"ayu light"`), part of its file's name (`"zedokai"`, which means that file's first variant), or the path of a theme file. lighted looks for theme files in `~/.config/lighted/themes/`, where any Zed theme file can go (Zed's own built-in themes, such as Ayu, One and Gruvbox, are in Zed's repository under `assets/themes`), and in Zed's installed extensions. Default: lighted's built-in colors (a theme file is only used when named here).
  - `font_family` — the font of documents and the terminal, by the name of an installed font (`"JetBrains Mono"`). Default: Fira Code, which comes with the app.
  - `font_ligatures` — set text with the font's ligatures (`->` as an arrow, `!=` as one sign), default `false`.
  - `font_size` — 8 to 40, default 16.
  - `indent_width` — spaces per indentation level, 1 to 16, default 4 (documents indented with tabs keep their tabs).
  - `word_wrap` — `true` or `false`.
  - `zoom` — in percent, 50 to 300, default 100 (zooming in the app writes it).
  - `hover_delay_ms` — how long the mouse rests on a name before the hover popup appears, default 500.
  - `terminal_shell` — the program the terminal runs. Default: your login shell.
  - `terminal_font_family` — the terminal's font, by name (`"JetBrains Mono"`). Default: the documents' font. A Nerd Font is not needed for a prompt's icons: they come with the app.
  - `terminal_font_size` — the terminal's font size in percent of the documents' (at the same zoom), 50 to 200, default 100: `80` is smaller, `120` larger.
  - `terminal_copy_on_select` — text selected in the terminal goes to the clipboard as soon as the mouse button is released, without Ctrl+Shift+C, default `true`.
  - `hot_exit` — `false` asks about unsaved changes when lighted quits or opens another folder, instead of keeping them for next time; default `true`.
  - `format_on_save` — `true` has the language server (for JSON, YAML and TOML, lighted itself) format a document before it is saved, default `false`.
  - `inlay_hints` — show the language server's inlay hints (see *Language server*), default `true`.
  - `sticky_scroll` — keep the lines the top of a pane is inside of in sight (see *Sticky scroll*), default `true`.
  - `indent_guides` — a thin line at each level of indentation (see *Indent guides*), default `true`.
  - `minimap` — the whole document, small, at the right edge of each pane (see *Minimap*), default `true`.
  - `custom_title_bar` — `true` puts the menus in a title bar of lighted's own, in place of the system's (see *Menu bar*), default `true`; `false` brings the system's title bar back. It is read when lighted starts. On a Mac it puts the menus next to the window's own buttons.
- Zooming and toggling word wrap write their setting to the file, so they are remembered. Only the value changes: your comments and the order of the file stay as they are.
- Before 0.7.6 the file was `settings.json`. At the first start of a newer lighted, its settings move to `settings.toml` (each with its comment), and the old file is kept as `settings.json.old`.

**Multiple cursors:**
- **Alt+click** adds a cursor. **Alt+Shift+↑/↓** adds one on the line above or below. **Ctrl+D** selects the word at the cursor, and with every further press the next place it occurs (around the end of the document), each with a cursor of its own.
- Everything then happens at every cursor: typing, Backspace/Delete, Enter, Tab, the arrow keys and word motions (with Shift: selecting), cut and paste. Copy takes every selection, one per line; pasting text with as many lines as there are cursors gives each cursor its line. All of it is one undo step. Cursors that meet become one.
- **Esc** or a plain click goes back to a single cursor.

**File shortcuts:**
- **Ctrl+O** — open file(s); **Ctrl+Shift+O** — open a folder in the file tree. Moving on from another folder closes its tabs first (they belong to the project being left, which keeps their unsaved changes; documents without a file come along), or with `hot_exit = false` asks about unsaved changes first.
- **Ctrl+Alt+O** (Cmd+Option+O on a Mac) — open a folder opened before, with its tabs: the palette lists the last 20, most recent first (`~/.config/lighted/recent_folders.json`); type to narrow them down, **Enter** opens. Starting lighted without arguments shows the same list.
- **Ctrl+S** — save (asks for a name if the document is untitled); **Ctrl+Shift+S** — save as; **Ctrl+Alt+S** — save all documents with unsaved changes (untitled ones are left for you to name)

**Completion** (in files whose language server is running, see *Languages*):
- Suggestions appear as you type a word, or after a trigger character such as `.` or `::`; **Ctrl+Space** asks for them explicitly. **↑/↓** select, **Enter** or **Tab** insert, **Esc** closes; clicking an entry inserts it. Typing on narrows the list.

**Hover and go to definition** (same condition):
- Rest the mouse on a name for half a second and a popup shows what the language server knows about it: its type or signature and its documentation. **Ctrl+I** shows it for the name at the cursor. The popup stays while the mouse is on the name or on the popup; the wheel scrolls it when the text is long. Moving away, typing or clicking closes it.
- **F12** or **Ctrl+click** goes to where the name at the cursor is defined, opening the file if need be (also files outside the project, such as the standard library). **Alt+-** goes back to where the jump started; up to 50 jumps are remembered.

**References, rename and signatures** (same condition):
- **Shift+F12** lists every place the name at the cursor is used, its definition included, as `file:line: text`. Typing narrows the list (by file name or text), Enter goes to the highlighted place, **Alt+-** comes back. Jumps from *Find in Files* are remembered the same way.
- **F2** renames the name at the cursor wherever it is used: type the new name and press Enter (Esc cancels).
  - Open documents are changed in their tabs, as one undo step each. A document that had no unsaved changes is saved again right away, so the project's files agree with each other; one that had unsaved changes stays unsaved.
  - Files that are not open are changed on disk.
  - Unsaved changes in other tabs are no obstacle: the language server knows every open document as it is in its tab.
- **Ctrl+R** lists what the file defines — functions, types, fields, each with what it belongs to — in the order they appear; typing narrows the list, Enter goes there. **Ctrl+T** searches what the whole project defines: the language server does the matching, anew as you type, and each entry says which file it is in. **Alt+-** comes back from either.
- **Ctrl+.** lists what the language server offers to do at the cursor or about the selection: fixes for the problems reported there (add the missing import, apply the compiler's suggestion) and rewrites (extract a variable, fill in match arms). Typing narrows the list, Enter makes the change — one undo step, nothing is saved. Some offers are a command the server runs itself (organize imports, some refactorings): the server then sends the changes to make, and they are made the same way.
- **Ctrl+Shift+M** lists the project's problems — everything the language servers report, also for files that are not open: errors first, then warnings, then notes, as `file:line  message`, with the totals next to the query. Type to narrow the list down (by file name or message); Enter goes there, **Alt+-** comes back.
- **F8** / **Shift+F8** go to the next / previous problem in the active file, from the cursor and around; its message shows in the status bar.
- **Inlay hints**: what the language server knows but the text does not say is shown dimmed between the characters — the type of a variable (`let x: u8 = …`), the name of a parameter (`twice(count: 4)`). They are not part of the text: the cursor steps over them, and they are neither selected nor copied. They follow the text as you type and are brought up to date when the server answers. Hints longer than 48 characters are cut short. Turn them off with the setting `inlay_hints`.
- **Ctrl+Shift+I** formats the document through the language server (Rust: rustfmt), as one undo step; with the setting `format_on_save` every save does. If the server cannot format (a syntax error, say) the status bar says so, and a save still saves. **JSON** (`.json`, `.jsonc`), which has no server, lighted formats itself: one member or element to a line, indented with the document's indentation (`indent_width` spaces, or tabs if the file has them). Only the space between values changes: numbers, strings, the order of keys, comments and trailing commas stay as they are, and JSON that is not valid is laid out as far as its brackets go. **YAML** (`.yaml`, `.yml`) lighted formats with [pretty_yaml](https://github.com/g-plane/pretty_yaml) and **TOML** (`.toml`) with [taplo](https://taplo.tamasfe.dev), as `taplo fmt` does: indented by the document's indentation (YAML by as many spaces, as it has no tabs), the space around `:` and `=` and in lists made regular, strings in YAML put in double quotes where that changes nothing else. What a string says, and the comments, stay; text that does not parse is left alone, and the status bar names the line.
- **Format Selection** (Edit menu and palette, `format-selection`; no key of its own) formats only the selected text: JSON, YAML and TOML by lighted, other languages by the server if it formats parts of files. The lines after the first are indented like the line the selection starts on, so a value selected inside a larger file fits where it is.
- Typing `(` or `,` in a call shows the function's signature above the cursor, the parameter being typed in bold, with the first paragraph of its documentation. It follows the cursor from parameter to parameter and closes when the cursor leaves the call, on Escape or on a click. **Ctrl+Shift+Space** shows it at any time.
- Both work in the focused pane. Where a name has several definitions, the first one is taken.

**Go to file:**
- **Ctrl+P** — list the project's files: type to filter (fuzzy; `vmod` finds `src/view/mod.rs`, and a `/` in the query matches across directories), **↑/↓** to select, **Enter** to open, **Esc** to close. The project is the git repository the file tree's folder belongs to — tracked files plus untracked ones that are not ignored — or, outside a repository, the folder itself without hidden and build directories.

**Changes by other programs:**
- **Large files**: a file over 4 MB opens without syntax colors and is not given to a language server (the status bar says so), so that it opens in a moment. A file with a line over 4 MB (a big JSON file on one line, say) shows that line broken into pieces of 10 kB and is read-only, since laying out such a line whole takes seconds and gigabytes; it cannot be saved as it is shown. **Format Document** (JSON, YAML, TOML) makes it an ordinary document with short lines, editable, which saving then writes.
- A file that changes on disk while it is open is reloaded automatically (as one undo step, so **Ctrl+Z** brings the previous text back). If the document has unsaved changes it is left alone, and the status bar says the file changed. The file tree follows files being added to or removed from its folder.

**Find in files:**
- **Ctrl+Shift+F** — search the project's files (the same set **Ctrl+P** lists; files over 1 MB and binary files are skipped). Results update as you type, one row per matching line (`path:line: text`, at most 500); **↑/↓** to select, **Enter** to open the file with the match selected, **Esc** to close. Matching is smart-case, as in **Ctrl+F**. A selection within one line becomes the query. Open documents are searched as they are in their tabs, unsaved changes included.

**Command palette:**
- **Ctrl+Shift+P** — open the command palette: type to filter (fuzzy, e.g. `zi` finds *Zoom In*), **↑/↓** to select, **Enter** to run, **Esc** to close. Every command is listed with its shortcut.
- What is typed in the palette is edited as in a text field: **←/→**, **Home/End**, by word with **Ctrl+←/→** (Option on a Mac), **Shift** with any of them selects, **Ctrl+A** (Cmd+A) selects all, **Ctrl+Backspace/Delete** deletes a word, and cut, copy and paste work. On a Mac also **Cmd+←/→**, **Cmd+Backspace** and the Emacs keys of its text fields: **Ctrl+A/E** to the start and end, **Ctrl+B/F**, **Ctrl+H/D**, **Ctrl+K**.

**Custom key bindings:**
- Run **Open Keymap File** from the command palette. It opens `~/.config/lighted/keymap.json` (or `$XDG_CONFIG_HOME/lighted/keymap.json`, or the path in `$LIGHTED_KEYMAP`), creating it if needed.
- The file is a JSON object mapping keys to command names; `null` removes a binding. Entries are applied on top of the defaults, and saving the file from lighted applies it immediately:

  ```json
  {
    "ctrl-shift-d": "toggle-sidebar",
    "ctrl-s": "save-as",
    "ctrl-q": null
  }
  ```
- Keys are modifiers (`ctrl`, `shift`, `alt`, `cmd`) and a key joined by `-`: `cmd` is Cmd on a Mac and the Super key elsewhere, `alt` is Option on a Mac (`option` and `super` are accepted too); a character (`s`, `=`, `/`) or one of `enter`, `tab`, `backspace`, `delete`, `escape`, `space`, `left`, `right`, `up`, `down`, `home`, `end`, `pageup`, `pagedown`, `f1`…`f12`.
- Command names: `new-terminal`, `next-terminal`, `prev-terminal`, `new-tab`, `close-tab`, `next-tab`, `prev-tab`, `open-file`, `open-folder`, `open-recent-folder`, `new-file`, `new-folder`, `rename-file`, `delete-file`, `find-file`, `save`, `save-as`, `save-all`, `quit`, `undo`, `redo`, `cut`, `copy`, `paste`, `select-all`, `expand-selection`, `shrink-selection`, `find`, `replace`, `find-next`, `find-prev`, `replace-all`, `find-in-files`, `complete`, `show-hover`, `goto-definition`, `go-back`, `goto-bracket`, `goto-symbol`, `goto-project-symbol`, `find-references`, `rename-symbol`, `format-document`, `format-selection`, `code-actions`, `signature-help`, `toggle-sidebar`, `toggle-terminal`, `toggle-word-wrap`, `toggle-preview`, `split-right`, `focus-next-pane`, `focus-prev-pane`, `move-tab-right`, `move-tab-left`, `show-palette`, `open-keymap`, `open-settings`, `open-snippets`, `zoom-in`, `zoom-out`, `zoom-reset`, `delete-word-left`, `delete-to-line-start`, `line-start`, `line-end`, `word-left`, `word-right`, `document-start`, `document-end`, `move-line-up`, `move-line-down`, `toggle-comment`, `add-cursor-above`, `add-cursor-below`, `select-next-occurrence`, `show-diff`, `show-changes`, `stage-file`, `stage-all`, `commit`, `switch-branch`, `show-problems`, `next-problem`, `prev-problem`, `fold`, `unfold`, `fold-all`, `unfold-all`, `next-change`, `prev-change`, `revert-change`, `blame-line`.
- Problems in the file (unknown key or command, invalid JSON) are reported in the status bar; the rest of the file still applies.

**Indent guides:**

- A thin vertical line marks each level of indentation, in the whitespace before the text: every `indent_width` columns of spaces, or one per tab. Through blank lines the guides go on as deep as the lines around them, so a block's guide runs unbroken to its end. The guide of the block the cursor is in is brighter.
- The colors are the theme's (`editor.indent_guide`, `editor.indent_guide_active`), or else the text color, faded. A wrapped line has them only on its first row. `indent_guides = false` in the settings turns them off.

**Minimap:**

- At the right edge of each pane, left of the scrollbar: every line of the document as small strokes in its colors, with a box over the lines on screen. A document longer than the strip scrolls the strip along with it, so its start shows at the top and its end at the bottom.
- A click scrolls so that the line there is in the middle of the screen; holding the button and moving the mouse keeps scrolling.
- Panes narrower than about 520 points have none, and previews have none. `minimap = false` in the settings turns it off; the text then gets the room.

**Sticky scroll:**
- The lines the top of a pane is inside of — the function, the `impl`, the module, told by indentation — stay in sight at its top while their bodies scroll by, up to five of them, on a slightly lighter ground with a line under it. A click on one goes to it (**Alt+-** comes back). The cursor never ends up under them: moving it there scrolls.
- `"sticky_scroll": false` in the settings turns it off. Previews and diffs have none.

**Folding:**
- **F9** folds the block the cursor is in: the lines under the cursor's line that are indented further — a function's body, a block, a list — or, if there are none, the block that line is part of. Three dots after the line stand for what is hidden; a closing `}` stays in sight. F9 again folds the next block out.
- **Shift+F9** on a folded line opens it again, and so does a click on the dots. **Ctrl+F9** folds everything that can be folded, **Ctrl+Shift+F9** opens everything. (All four are in the View menu too.) On a Mac, Unfold is **Option+F9**: Shift+F9 is the system's, it shows and hides the Metal Performance HUD.
- A fold opens by itself when the cursor ends up inside — going to a definition, a search match, a problem — or when its hidden lines are edited. Up, Down, Left and Right step over it. Folds belong to the pane: the same file in two panes can be folded differently. They are not kept when the tab is closed.

**Snippets:**
- A completion with places to fill in — a call with its arguments, `for … in … {}` — is inserted with the first place selected: type over it, **Tab** goes to the next, **Shift+Tab** back; after the last the cursor is left where the snippet says. **Esc**, or moving the cursor out of the snippet, makes Tab a Tab again.
- Your own snippets live in `~/.config/lighted/snippets.json` (or the path in `$LIGHTED_SNIPPETS`); *Open Snippets File* (File menu, palette) opens it, and saving it applies it. Per language — `rust`, `python`, `javascript`, `typescript`, `tsx`, `go`, `c`, `cpp`, `bash`, `json`, `toml`, `yaml`, `html`, `css`, `markdown` — or `"*"` for all, a word and what it becomes when **Tab** is pressed right after it:

  ```json
  { "rust": { "pfn": "pub fn ${1:name}($2) {\n\t$0\n}" },
    "*":    { "todo": ["TODO(${1:me}): $0"] } }
  ```

  `$1`, `$2` … are the places Tab visits in order, `${1:name}` one with text already there, `$0` where the cursor ends up. A body may be a list of lines; lines after the first are indented like the line the word was on, and a tab in a body is one step of indentation. A language's snippet wins over a `"*"` one of the same word.

**Tab shortcuts:**
- **Ctrl+N** — new tab
- **Ctrl+W** — close tab (asks first if it has unsaved changes: **S** save, **D** discard, **Esc** cancel; quitting asks the same with `hot_exit = false`)
- **Ctrl+Tab / Ctrl+Shift+Tab** — cycle the tabs of the focused pane
- A **single click** on a file in the tree opens it in a *preliminary* tab, its title in italics: the next file clicked takes that tab over, so browsing does not pile up tabs. A **double click** on the file or on the tab — or editing the file — makes the tab a lasting one. Files opened any other way (Ctrl+P, dialogs, search results, Enter in the tree) get lasting tabs.

**Panes** (the document area split into columns, each with its own tabs):
- **Ctrl+\\** — split right: a new pane opens next to the focused one, showing the active document a second time at the same place. The two tabs scroll and move their cursors independently; an edit in one shows in the other at once.
- **Alt+→ / Alt+←** — focus the next / previous pane; clicking into a pane focuses it too
- **Alt+Shift+→ / Alt+Shift+←** — move the active tab to the pane on that side; moved right from the last pane, it gets a new pane of its own
- A pane closes when its last tab is closed or moved away. The mouse wheel and the scrollbar work on the pane under the mouse, focused or not.
- Closing a tab asks about unsaved changes only when it is the last one showing that document.

**Terminal:**
- **Ctrl+`** opens a terminal panel below the documents and gives it the keyboard; pressed again there, it hides the panel (the shell keeps running). It runs your login shell — the one set with `chsh` — in the project folder.
- **Several terminals:** a row of tabs along the panel's top, one per terminal, named after the program running in it (`fish`, `cargo`, `claude`). **Ctrl+Shift+`** or the `+` opens another, **Alt+PageDown** / **Alt+PageUp** or a click switches, and the `×` closes one (so does `exit`).
- While the terminal has the keyboard, keys go to the shell (Ctrl+C, arrows, Tab …). The editor keeps only: Ctrl+`, the terminal keys above, the palette, go to file, find in files, zoom, Ctrl+Tab, Alt+A, Alt+S and quit. **Ctrl+Shift+V** pastes.
- **Selecting:** drag over the terminal's text, double-click a word (or a path, `src/app/run.rs:42`), triple-click a row. It is copied when you release the mouse button (`terminal_copy_on_select`), and **Ctrl+Shift+C** copies it too. A key press, a click or scrolling ends the selection. An agent sees it too: `editor_state` and `lighted --context` include it, and **Alt+S** from the terminal sends it. Click into a document to type there again, into the panel to return.
- The mouse wheel scrolls back through earlier output; drag the panel's top edge to resize it. The panel closes when the shell exits.
- Colors (16, 256 and true color), bold, italic and full-screen programs (`vim`, `htop`, `less`) work. The wheel scrolls programs that take over the screen.
- **Clicks inside programs:** a program that asks for the mouse (htop, Neovim, lazygit, fzf, tmux …) gets the clicks, drags and releases of all three buttons, with Ctrl and Alt. **Shift+drag** still selects text over it, and so does a click while earlier output is scrolled back to.

**Word wrap:**
- **Alt+Z** turns word wrap off and on for all documents (on by default; the choice is remembered, see *Settings*). With it off, long lines run on to the right: the view follows the cursor sideways, and **Shift+wheel** or a sideways trackpad swipe scrolls. Markdown previews always wrap.

**Markdown preview:**
- **Ctrl+Shift+V** in a Markdown file opens its preview (in an SVG file, its picture: see *Pictures*) in a tab of its own, next to the file's; again closes it and returns to the file. The preview follows the source as you type. To see both at once, move the preview to the pane on the right (**Alt+Shift+Right**; a new pane, if there is none).
- Headings, bold and italic, links, inline code, lists and task lists, block quotes, rules, tables (aligned in columns) and code blocks, which are highlighted like files of their language.
- The preview is read-only, but its text can be selected, copied and searched.
- Not shown: images (their alt text stands in), and HTML, which appears as written.

**Pictures, PDFs and other files:**
- A picture (PNG, JPEG, GIF, WebP, BMP, ICO) opens in its tab, whole and never larger than it is; transparent parts show a checkerboard. A PDF shows its pages one under the other, as wide as the pane; the pages in view are drawn as you get to them.
- **+** and **-** zoom, **0** fits it to the pane again, **1** shows it at its actual size; **Ctrl+wheel** (**Cmd+wheel** on a Mac) zooms at the mouse. The wheel, the arrows, **Page Up/Down**, **Space**, **Home** and **End** scroll.
- The status bar says what it is, its size and the zoom (a PDF: the page in the middle of the pane, of how many).
- An SVG file is text, and opens as such: **Ctrl+Shift+V** shows its picture, which follows the text as you edit it (while the text has a mistake, the last picture stays, and the status bar says what is wrong).
- Any other file that is not text opens as a hex dump (its first MB): offsets, bytes, and the printable ones as characters. Read-only, and none of these is ever saved over its file.

**Git:**
- An amber bar in front of a line marks it as changed since the last commit (updated when a file is saved or its tab is shown).
- **Ctrl+Shift+D** — show the changes in the active file: a read-only tab ("Changes: name") with every line of the file, the added lines tinted green, the removed ones — shown in between, with a `-` for a line number — tinted red. It opens at the first change and follows the file as it is saved or changed on disk; unsaved edits show once saved. A file git does not track yet is new as a whole.
- **Enter** in that tab (or **Ctrl+Shift+D** again) goes to the file, at the line the cursor is on; **Alt+-** comes back.
- **Ctrl+↓ / ↑** (or **Alt+F3** / **Alt+Shift+F3**) go to the next / previous change in the file (the lines marked in the gutter, as of the last save), around the ends. In a tab of changes (Ctrl+Shift+D) they go from one block of added or removed lines to the next, and so do **Tab** / **Shift+Tab**, which have nothing else to do in a tab that is not edited. The status bar there says which change the cursor is in, of how many, and these keys.
- *Revert Change at Cursor* (Git menu, palette) takes the change the cursor is in back to what the last commit has: changed lines get their old text, added lines go, removed lines return. It is an edit like any other — **Ctrl+Z** undoes it, and nothing is saved. The file must be saved first, because changes are told from what is on disk.
- **Alt+B** — blame: the status bar says who last changed the cursor's line, when, and in which commit (`a1b2c3d  Name, 2026-03-01: message`).
- **Ctrl+Shift+G** — source control: the sidebar lists the repository's changed files in place of the file tree — the staged ones first, then the others, each with git's status letter (`M` modified, `A` added, `D` deleted, `?` not tracked yet). Again (while the list has the keyboard) brings the file tree back.
  - **↑/↓** move through the list. **Enter** or a click on a file shows its changes (the list keeps the keyboard, so ↓ Enter goes on to the next); **Space** or a double click stages it, or takes a staged file back. On a heading, Space stages or takes back everything under it.
  - **✓ Commit…** (Enter or a click; also *Commit…* in the Git menu and the palette) asks for a message and commits what is staged — or, if nothing is staged, every change. Files are committed as they are on disk; a notice says so if documents have unsaved changes.
  - The first row and the right end of the status bar show the branch (`⎇ main`). Enter or a click there lists the branches: pick one to switch to it, or type a new name to create that branch and switch to it. Open files that differ on the other branch are reloaded; git refuses to switch if that would overwrite changes.
- *Stage or Unstage File* (Git menu, palette) does that for the active file.
- What git does elsewhere — a commit in the terminal, another branch — shows at once: the repository's `.git` directory is watched.

**Menu bar:**
- **File** — New Tab / Open File… / Open Folder… / Open Recent Folder… / Go to File… / New File… / New Folder… / Rename… / Delete… / Save / Save As… / Save All / Close Tab / Open Settings File / Open Keymap File / Open Snippets File / Quit (`Ctrl+Q`)
- **Git** — Source Control / Show Changes in File / Stage or Unstage File / Stage All Changes / Commit… / Switch Branch… / Go to Next Change / Go to Previous Change / Revert Change at Cursor / Blame Line
- **Edit** — Undo / Redo / Cut / Copy / Paste / Select All / Expand Selection / Shrink Selection / Select Next Occurrence / Add Cursor Above / Add Cursor Below / Toggle Line Comment / Quick Fix… / Rename Symbol… / Format Document / Format Selection / Find / Replace / Find in Files…
- **Go** — Go to File… / Go to Symbol in File… / Go to Symbol in Project… / Go to Definition / Go Back / Go to Matching Bracket / Find References / Problems… / Go to Next Problem / Go to Previous Problem / Show Hover / Show Signature / Next Tab / Previous Tab
- **View** — Toggle Sidebar / Zoom In (`Ctrl+=`) / Zoom Out (`Ctrl+-`) / Reset Zoom (`Ctrl+0`). Zoom scales the whole window — document, menus, tabs, file tree and status bar — in steps of 10%, from 50% to 300%. The zoom is remembered between sessions (see *Settings*).
- **Esc** — close an open menu
- **On a Mac** the menus are in the screen's menu bar, not in the window. In front is the **lighted** menu: About, Settings and the Keymap file, the system's Services and Hide, and Quit (which keeps unsaved changes, as Cmd+Q does). Behind is the **Window** menu: Minimize (Cmd+M), Zoom, Full Screen. The menus show the shortcuts with Cmd; those with only Ctrl or Option are left to the window, so that the terminal and typing keep them. The window keeps the Mac's own buttons, under a title bar that shows through to lighted's colors. The menus are also in the window, next to those buttons, and lighted draws the title; with `custom_title_bar = false` they are only in the menu bar and the strip is empty.
- **Title bar** — with `custom_title_bar = true`, the default, the menu bar is the window's title bar: the window's buttons at its ends where the desktop puts them (on GNOME, as its button layout says), the window's title in the middle and the version before the buttons. Drag its empty part to move the window, double-click it to maximize or restore, right-click it for the window menu; the window's edges and corners resize it. Without the system's title bar there is no window shadow either: a thin border frames the window instead. On GNOME, which leaves title bars to the apps, nothing native is lost; on KDE and other desktops that draw a proper title bar of their own, `custom_title_bar = false` brings theirs back. **On Windows**: the buttons are as wide as the system's, and Windows keeps the window's shadow, border and rounded corners, so lighted draws no border of its own. Snap Layouts, shown when the mouse rests on the system's maximize button, are not offered; dragging the bar to a screen edge still snaps the window.

**Coding agents (MCP):** a coding agent such as Claude Code can see what the editor knows that the files on disk do not. That is what you are looking at (the active file, the cursor and the selected text), changes you have not saved, and the language servers' answers. `lighted --mcp` is the [MCP](https://modelcontextprotocol.io) server the agent starts. It passes the agent's questions to the running lighted that has the agent's project open: the window whose folder holds the agent's current directory, or else one with a file of it open. For Claude Code:

```sh
claude mcp add --scope user lighted -- lighted --mcp
```

(`--scope user` makes it available in every project: which window it talks to follows from the directory Claude Code runs in.)

- No tool changes any text without you. `propose_change` shows a change to one or more files as a diff, in a review tab per file (`Proposed: name`): **Alt+Enter** accepts it, **Esc** rejects it, **Alt+R** rejects it with a reason you type (the agent is told why), and closing its tabs rejects it too (the Git menu and the palette have both as well). An accepted change goes into the open document as one undo step, which is saved if it had no unsaved changes, and stays unsaved among yours if it had; a file that is not open is written. The review tab follows the file: edit it, or let something change it on disk, and the diff shows the change applied to the text as it is now. If an edit no longer fits, the tab keeps what it showed, the status line says why, nothing can be accepted, and the proposal can only be rejected. The agent learns your decision from `proposal_status`. `rename_symbol`, `format_document` and `apply_code_action` (one of those `code_actions` lists) have the language server work out the change, and propose it the same way (`format_document` on a JSON, YAML or TOML file is lighted's own formatting); `signature_help` gives the signature of the call at a place. `ask_user` asks you a question in the window: it waits in the status bar ("Agent asks (**Alt+A**): …") without taking the keyboard, and Alt+A or a click there opens it in the palette, where you pick one of the answers offered or type your own; Esc leaves it for later. `run_in_terminal` runs a command in the integrated terminal, where you see it, once you allow it: it asks like `ask_user` ("Run `…` in the terminal?"), and you can allow it, allow every command until lighted closes, or refuse (a typed answer refuses, as the reason). It runs in a terminal of its own, the `agent:` tab, so that a program in yours (an agent itself, say) does not stand in its way; that tab shows when the command starts, unless you are typing in another terminal (then its tab is marked ●). It runs only on an empty prompt there (not while a program runs or you have typed something), and the agent gets its output and exit status. `show_in_editor` opens a file at a place or selects a range, for when you ask the agent to show you something (Alt+- goes back); the others only read. `editor_state` gives the project folder, the active document with its cursor, selection and the lines in view, the panes, and every open document with whether it has unsaved changes. `read_buffer` gives a document's text as the editor holds it. `diagnostics`, `hover`, `definition`, `references`, `document_symbols` and `workspace_symbols` ask the language servers lighted runs. `terminal_output` gives the last lines of the terminal showing in the panel, scrollback included.
- `lighted --context` prints what you have open in the window that has the current project, in a few lines: the active file with the cursor, the selection, unsaved files, error counts, and proposals and questions waiting. As a Claude Code `UserPromptSubmit` hook, its output goes along with every prompt, so the agent knows what "this" is without asking. With no such window it prints nothing. In `~/.claude/settings.json` (after installing a lighted that has `--context`: an older one fails the hook, which blocks the prompt):

  ```json
  {
    "hooks": {
      "UserPromptSubmit": [
        { "hooks": [{ "type": "command", "command": "lighted --context", "timeout": 5 }] }
      ]
    }
  }
  ```
- **Alt+S** ("Send Selection to Agent…") sends your selection, with its file and lines (or, from the terminal, what is selected there), and a note you type, to the agent as a message: it arrives in Claude Code's session as if you had written it there. This uses Claude Code's *channels*, a research preview: start Claude Code with `claude --dangerously-load-development-channels server:lighted` (and confirm), or the messages are ignored. The status bar says when no agent is listening.
- Each window listens on a socket in `$XDG_RUNTIME_DIR/lighted/` that only you can open. Without `XDG_RUNTIME_DIR` there is none (a line on standard error says so), and the window works as before.

**File tree shortcuts:**
- **Ctrl+B** — toggle the file-tree sidebar (or click the small tree at the left end of the status bar; the branch next to it shows the source-control list, and **>_** at the right end the terminal)
- **↑/↓**, **PageUp/PageDown**, **Home/End** — move through the tree (while the sidebar is focused); **→** opens a directory, **←** closes it or moves to the enclosing directory
- **Mouse wheel** over the tree scrolls it; **drag its right edge** to change its width
- **Enter** — open the selected entry (on a Mac it renames it, as in the Finder: there **Cmd+↓** opens); **→** opens a file too
- **Esc** — return control to the editor (clicking in the document also works)
- **F2** — rename the selected file or folder; **Delete** or **Backspace** (on a Mac also **Cmd+Backspace**) — delete it
- **New File…**, **New Folder…**, **Rename…** and **Delete…** are in the File menu and the palette too. They act on the tree's selected entry while the tree has the keyboard, else on the active document's file. A new file goes in the selected folder (or the selected file's, or the document's) and opens in a tab.
- The name is typed in the palette, relative to that folder: `a/b.rs` creates the folders on the way, and a name ending in `/` is a folder. Renaming starts from the old name, with the part before the extension selected, so typing replaces it (Ctrl+A, or Cmd+A, selects all of it); a name with a `/` in it moves the file. Nothing is created or renamed over something that is there, or out of the folder (`..`).
- Deleting asks first (Enter deletes, Esc keeps it), then moves the file or folder to the system's trash, from where it can be put back. Tabs of deleted files close, unless they have unsaved changes: those stay, and saving brings the file back.
- Open documents follow a rename, also of a folder they are in: the tab, the language server and the highlighting go by the new name.

A window opens with the text rendered in a monospace font, colored by whichever theme is active — a Zed theme JSON is picked up automatically if Zed is installed (see *Theming* below). The cursor is a bar in the theme's foreground color; selections are highlighted in translucent blue. Open a `.rs` file to see tree-sitter syntax highlighting driven by a real `.scm` query. The tab bar at the top shows open documents; a `●` marks unsaved changes. When `rust-analyzer` is installed, opening a `.rs` file also starts a language server: errors/warnings appear as colored underlines, and the message under the cursor shows in the status bar at the bottom.

## Compatibility

From 1.0 on, an update within 1.x does not break what you have set up, or what an agent's setup relies on. Until then (0.x) any of it may still change, and [CHANGELOG.md](CHANGELOG.md) says when it does.

**Kept through 1.x:**

- **Settings** (`settings.toml`): every key keeps its name, its meaning and the values it takes. New keys may come. A key that is renamed keeps working under its old name, with a notice, as `settings.json` became `settings.toml` in 0.7.6; a key no longer needed is still accepted.
- **The keymap** (`keymap.json`): its format, and the command names listed under *Key bindings* (`goto-bracket`, `expand-selection` …). New commands may come, and a renamed one keeps its old name too. The default bindings may change; a binding in your keymap file always wins.
- **Snippets** (`snippets.json`): VS Code's format, as far as lighted reads it now.
- **Where these files are**: the config folder (`$XDG_CONFIG_HOME/lighted` or `~/.config/lighted`; on Windows `%APPDATA%\lighted`), and the environment variables that point elsewhere: `LIGHTED_SETTINGS`, `LIGHTED_KEYMAP`, `LIGHTED_SNIPPETS`, `LIGHTED_SESSION`, `LIGHTED_BACKUP`, `LIGHTED_THEME`.
- **The command line**: `lighted`, `lighted FILE…`, `lighted FILE:LINE[:COL]`, `lighted FOLDER`, `--`, `--help`, `--version`, `--mcp` and `--context`. What `--help` and `--context` print may be worded differently: people and agents read it, not programs.
- **The MCP tools**: `editor_state`, `read_buffer`, `diagnostics`, `hover`, `definition`, `references`, `document_symbols`, `workspace_symbols`, `signature_help`, `terminal_output`, `show_in_editor`, `propose_change`, `proposal_status`, `rename_symbol`, `format_document`, `code_actions`, `apply_code_action`, `ask_user`, `user_answer`, `run_in_terminal` and `command_status` keep their names and their parameters. New tools and new optional parameters may come. An answer keeps saying what it says, and may say more, or say it in other words: answers are written for an agent to read, not for a program to parse. A tool that has to change otherwise comes as a new tool, beside the old one.
- **Zed's themes and `highlights.scm` queries**: what lighted reads of them now it keeps reading. Nothing is promised about what Zed adds to its formats.

**Not promised:**

- The session (`session.json`, `sessions/`) and the backups (`backup/`): they are lighted's own. When their format changes, lighted moves over what is there, as 0.11.2 did with the session.
- The look of the window, the default key bindings, and the wording of what lighted says.
- **Alt+S**, sending a selection to the agent through a Claude Code channel: an experiment, as channels are in Claude Code. `LIGHTED_LSP_LOG`, which is for debugging.

## Layout

- `assets/desktop/` — the launcher (`.desktop`), the icon (SVG) and the AppStream description, all named by the app id.
- `assets/fonts/` — Fira Code (regular and bold; SIL Open Font License 1.1, see `LICENSE-FiraCode.txt` there), compiled into the binary: the font of documents, the terminal and the menus, whatever fonts the system has, or if it has none. Italics are slanted from the regular face. With it Nerd Fonts' Symbols Nerd Font Mono (MIT, its icons under the licences `LICENSE-SymbolsNerdFont.txt` lists): the icons prompts, `eza` and status lines draw with, found whatever the font, so the terminal shows them with no Nerd Font installed.
- `src/cli.rs` — the command line: options, files, `file:line:column`.
- `src/json_format.rs` — lighted's own formatting of JSON: re-indents it, copying strings, numbers and comments as they are.
- `src/linediff.rs` — a line diff (Myers'), for showing a proposed change against a document that may not be saved.
- `src/mcp/` — the MCP interface: `socket.rs` (the socket each window answers on), `bridge.rs` (`lighted --mcp`, the server an agent starts, and how it picks the window), `context.rs` (`lighted --context`, the editor's state for a prompt hook), `tools.rs` (the tools as the agent is told about them), `position.rs` (columns in characters, bytes and UTF-16 units).
- `src/terminal.rs` — the integrated terminal: a shell on a pseudo-terminal (`portable-pty`), its screen (`vt100` interprets the escape sequences), the answers to what programs ask the terminal (what kind it is, where the cursor is — fish waits for the first), and the xterm encoding of key presses.
- `src/markdown.rs` — Markdown laid out as styled lines of text, for the preview (`pulldown-cmark` parses).
- `src/media.rs` — files that are not text: pictures decoded (`image`), PDFs looked into (`hayro`), SVGs drawn (`resvg`), other bytes as a hex dump.
- `src/main.rs` — entry point: loads the document and theme, starts the event loop.
- `src/app/` — the `Application`: owns the open documents and the window, and reacts to events.
  - `mod.rs` — the struct and the winit event-loop glue (window events, redraw, exit).
  - `input.rs` — routes key presses and clicks to the menu, tabs, sidebar, find bar or document; `run_command` executes a `Command`.
  - `tabs.rs` — opening, switching and closing documents; the file tree's root.
  - `files.rs` — saving and the native Open / Save As dialogs.
  - `guard.rs` — status-bar notices and the unsaved-changes prompt.
  - `edit.rs` — clipboard, undo/redo, select all, word deletion, layout-based motions.
  - `session.rs` — remembering what is open (on quit, and every half minute), the window's size, the terminal and the documents without a file, and bringing it all back at the next start.
  - `search.rs` — find bar keys and the replace commands.
  - `completion.rs` — when to ask the language server for completions, and inserting the chosen one.
  - `navigate.rs` — hover (asked for once the mouse rests on a name), go to definition and the way back.
  - `format.rs` — formatting through the language server, on request and on save, of the document or the selection; JSON by `json_format.rs`, YAML and TOML by the pretty_yaml and taplo crates.
  - `outline.rs` — go to symbol, in the file and in the project.
  - `hints.rs` — asking the language servers for inlay hints.
  - `problems.rs` — the list of the project's problems, and stepping through the active file's.
  - `symbols.rs` — find references, rename, quick fixes, and the signature of the call being typed.
  - `terminal.rs` — starting shells, a tab for each (and the agents'), showing the panel, and sending keys to it.
  - `preview.rs` — opening a preview (Markdown, or an SVG's picture) and keeping it in step with its source.
  - `diff.rs` — diff tabs: a file's changes against the last commit, kept in step with the file.
  - `changes.rs` — a file's changes from inside it: next / previous, taking one back, blame.
  - `scm.rs` — source control: the list of changes, staging, committing, switching branches.
  - `watch.rs` — watching the open files' directories (`notify`) and reloading documents changed by other programs.
  - `palette.rs` — keys and clicks of the palette overlay (command palette, file finder, project search), and editing what is typed in it.
  - `recent.rs` — the folders opened before, to open one again.
  - `keymap.rs` — locating, loading and re-loading the user keymap file.
  - `snippets.rs` — the user's snippets file, expanding a word with Tab, and Tab through a snippet's stops.
  - `mcp.rs` — running the MCP tools on the event loop; the language-server tools wait for their answers like the editor's own questions.
  - `mcp/refactor.rs` — the language servers' rename, formatting and code actions for agents, as proposals.
  - `ask.rs` — questions an agent asks you, waiting in the status bar until you answer them in the palette.
  - `channel.rs` — Alt+S, what you send an agent, and the bridges listening for it.
  - `run.rs` — commands an agent runs in the terminal: asking first, and what became of them.
  - `review.rs` — changes an agent proposes: the review tabs, accepting and rejecting, and the agents waiting for the decision.
  - `language.rs` — starting the language server and keeping it in sync. There is one server per kind of server and workspace (the nearest folder with a `Cargo.toml`, `package.json` …), so files of two projects each get answers about their own.
  - `settings.rs` — the settings file: reading it, applying it, and writing back what is changed from within the app (zoom, word wrap).
- `src/view/` — `WindowState`: GPU resources, shaped text buffers, layout and drawing. `bars.rs` has the version at the menu bar's right end and the buttons at the status bar's ends; `titlebar.rs` the title bar of lighted's own (window buttons, moving, resizing).
  - `mod.rs` — the struct, its construction, text sync/re-flow, key motions.
  - `doc.rs` — `DocView`, the per-tab view state (shaped text + scroll position, highlighter, git markers).
  - `render.rs` — the per-frame render (text areas, rectangles, the render pass).
  - `layout.rs` — chrome sizes and the pure scrollbar geometry functions.
  - `rects.rs` — the rectangle pipeline (vertex format, shader, `push_rect`).
  - `style.rs` — color and text-attribute helpers.
  - `sticky.rs` — sticky scroll: which lines the top of a view is inside of, and their text.
  - `folds.rs` — code folding: which lines a view hides (as empty lines of no height in its buffer, so lines still map 1:1), what a block is, and the marks.
  - `menu.rs`, `hover.rs`, `hints.rs`, `palette.rs`, `panes.rs`, `preview.rs`, `tabs.rs`, `terminal.rs`, `sidebar.rs`, `scroll.rs`, `zoom.rs`, `line_numbers.rs`, `search.rs` — one UI part each.
  - `picture.rs` — pictures and PDF pages in a tab: their own GPU pipeline (textures with mipmaps), zoom and scroll, and a thread drawing the PDF pages in view.
- `src/command.rs` — `Command` (every menu/shortcut action), `Chord` parsing, and the default `Keymap`.
- `src/editor.rs` — editor state: text buffer (Vec<String>), cursor (cosmic-text `Cursor`), selection anchor, editing operations, diagnostics.
- `src/highlight.rs` — query-based tree-sitter highlighting: loads a `.scm` query (Zed asset or bundled), runs it, emits colored byte-range spans.
- `src/theme.rs` — Zed theme JSON loader: picks up themes from Zed's extensions dir (or `$LIGHTED_THEME`), falls back to a built-in palette.
- `src/lsp.rs` — minimal LSP client: JSON-RPC over stdio, reader thread, `publishDiagnostics` parsing.
- `src/project.rs` — the project's file list (`git ls-files`, or a directory walk), fuzzy ranking of paths for the file finder, and the project-wide text search.
- `src/find.rs` — find in file: smart-case matching and next/previous selection (pure functions).
- `src/line_input.rs` — a one-line input with a cursor and a selection: what is typed in the palette.
- `src/stress.rs` — stress tests on unusual and large text (see CI above); generated data, no files.
- `src/snippet.rs` — the snippet syntax (`$1`, `${1:text}`, `$0`), read into text and stops.
- `src/git.rs` — git integration via CLI: repo root lookup, `status --porcelain` parsing, `diff --unified=0` hunk parsing for the gutter, and whole-file diffs for the diff tabs.
- `src/language.rs` — the language registry: for each language its file extensions, tree-sitter grammar, highlighting query and language server.
- `assets/queries/rust.scm` — lighted's bundled Rust highlighting query (Zed capture names).

### Architecture

**Editor model** (`editor.rs`):
- Source of truth: `lines: Vec<String>` (one entry per line, no newline separators).
- Cursor/anchor: cosmic-text `Cursor { line, index }` where `index` is a byte offset within the line.
- Every mutation goes through one primitive, `splice(from, to, text)`, which replaces a range and records an `Edit` (the range, what it held, what replaced it). Typing, Enter, Backspace, paste, indent, move line, replace all — all are one or more splices.
- Undo/redo: each step is the list of its edits (capped at 500 steps), undone by applying them in reverse; memory is proportional to what changed, not to the document. Consecutive same-label operations (typing, backspacing) coalesce into one `Ctrl+Z` step, VSCode-style.
- Multiple cursors: the editor has one main cursor, which every editing method acts on, and a list of additional ones that follow each change to the text. `for_each_cursor` runs an operation once per cursor, each taking its turn as the main one, and merges what that recorded into one undo step — so no editing method had to learn about several cursors.
- Change log: each edit is also kept as a `Change` (its position in lines, bytes and UTF-16 columns, plus the new text) and bumps the document's `revision`. Whatever mirrors the text — the shaped buffer, the syntax tree, the language server — remembers the revision it last saw and asks for `changes_since` it; if the log no longer reaches back that far (more than 256 edits, or a very large paste) it starts over from the full text. Correctness never depends on the log.
- Lines stay a plain `Vec<String>` rather than a rope: measured on a 20 000-line file, what a keystroke cost was re-parsing, re-highlighting and re-shaping everything, not storing the text.

**Syntax highlighting** (`highlight.rs`, Phase 4a):
- `Highlighter` holds a tree-sitter `Parser` + grammar chosen by file name (see **Languages** below), plus a compiled `tree_sitter::Query`.
- The query comes from a **Zed extension asset** if one is installed and compiles against our grammar (`languages/<lang>/highlights.scm` — query files are portable, so we reuse them verbatim), otherwise from the query bundled with lighted (Rust: `assets/queries/rust.scm`; the others: the one their grammar crate ships).
- Capture names a theme doesn't define fall back to shorter prefixes (`string.special.regex` → `string.special` → `string`) and to a small alias table for names grammars use but Zed themes spell differently (`text.title` → `title`).

**Languages** (`language.rs`):

| Language | Files | Language server (used if on the `PATH`) |
|---|---|---|
| Rust | `.rs` | `rust-analyzer` |
| Python | `.py`, `.pyi` | `pyright-langserver --stdio` |
| JavaScript | `.js`, `.mjs`, `.cjs`, `.jsx` | `typescript-language-server --stdio` |
| TypeScript, TSX | `.ts`, `.mts`, `.cts`, `.tsx` | `typescript-language-server --stdio` |
| Go | `.go` | `gopls` |
| C, C++ | `.c`, `.h`, `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx` | `clangd` |
| Bash | `.sh`, `.bash`, `.zsh`, `.bashrc`, … | — |
| JSON, TOML, YAML | `.json`, `.jsonc`, `.toml`, `Cargo.lock`, `.yaml`, `.yml` | — |
| HTML, CSS | `.html`, `.htm`, `.css` | — |
| Markdown | `.md`, `.markdown` (block structure only: headings, lists, code fences) | — |

Language servers are not bundled. When a file's server is not installed, the status bar says so, tinted, each time such a file becomes the active one — "Python needs pyright-langserver: npm install -g pyright" — and a click on it copies the command. The commands: `rustup component add rust-analyzer`, `npm install -g pyright`, `npm install -g typescript-language-server typescript`, `go install golang.org/x/tools/gopls@latest`, and for clangd on a Mac `xcode-select --install`, on Linux the distribution's `clangd` package. Once it is installed, lighted starts it when its window comes back to the front, or a file of that language is opened.

Adding a language is one entry in `LANGUAGES` plus its grammar crate. Embedded languages are highlighted too: `<script>` and `<style>` in HTML, and in Markdown the fenced code blocks (by the language named after the fence), HTML blocks, front matter, and the inline markup (emphasis, links, code spans). The host language's injection query (the `injections` field of its entry) finds these parts; each is parsed by its own language's grammar as a layer over the main syntax tree, and kept up to date incrementally like it. Embedding goes one level deep.
- Query *captures* (`@comment`, `@string`, `@keyword`, …) are resolved against the active theme's `syntax` scope table, so Zed themes apply to highlighting with zero extra mapping.
- **Incremental:** the highlighter keeps the syntax tree and every line's spans. After an edit the old tree is told what moved (`Tree::edit`), the parser reuses everything the edit did not touch, and the query is re-run only over the edited lines plus the ranges tree-sitter reports as structurally changed (`changed_ranges`). An opening `/*` still re-colors the rest of the file, as it must. The parser and the query's text predicates read the editor's lines directly; the document is never joined into one string.
- Spans are per line and become that line's cosmic-text `AttrsList` in `view/style.rs`.

**Theming** (`theme.rs`, Phase 4a):
- Loads Zed theme JSONs from lighted's own `~/.config/lighted/themes/*.json` and straight from `~/.local/share/zed/extensions/{installed,work}/*/themes/*.json`. A file holds a family of variants (Dark, Light, …): a theme is asked for by a variant's name, by part of a file's name (its first variant) or by part of a variant's name, in that order of preference — the `editor.background`/`foreground`, the `syntax` scope table, and the diagnostic/VCS colors all drive the UI (text, chrome, gutter, underlines, sidebar).
- Selection order: the `theme` setting (see *Settings*) → `$LIGHTED_THEME` (a file path or a name) → the built-in palette (theme files found are only used when named). Try it: `LIGHTED_THEME=zedokai-darkest-machine ./target/debug/lighted`.

**Rendering mirror** (`view/`):
- Zoom is one factor, `ui_scale`. Layout, hit-testing and every size in `view/layout.rs` are in logical pixels; the factor is applied in exactly three places: text areas are scaled as they are handed to glyphon, the rectangle shader's viewport is the logical window size, and incoming mouse positions are divided by it.
- Sideways scrolling (word wrap off) is cosmic-text's `scroll.horizontal`, which it maintains to keep the cursor in view but applies nowhere. `text_origin_of` subtracts it, so everything positioned relative to the text — glyphs, selections, underlines, clicks — follows; what sticks out of the text area is clipped (`clip_to_text`).
- The terminal panel takes its height from the document area (`doc_bottom`). A thread reads the shell's output and wakes the event loop; the screen is re-drawn as one text buffer line per row, with cell backgrounds and the cursor as rectangles. The screen is resized to the panel once per event-loop pass.
- Tabs are views, not documents: a `DocView` names the document it shows (`doc`, an index into the editors), and a document can have several — the same file in two panes. The editor's cursor belongs to the view that last had the keyboard; the others keep their own and carry it through edits using the change log (`map_pos`). Views that are not active catch up with their document once per event-loop pass.
- Panes (`view/panes.rs`): each pane lists the views that are its tabs and the one it shows; panes share the document area in equal columns. `active` stays the one document with the keyboard, and the focused pane is simply the one holding it. Each frame draws every pane's current view — text, line numbers, selection, diagnostics, scrollbar — clipped to the pane; only the active one gets a cursor.
- A Markdown preview is an ordinary read-only document whose text is the laid-out Markdown; its view's buffer gets fonts and sizes from the layout's styles instead of colors from a highlighter. Selection, search and scrolling therefore work as everywhere else.
- One `DocView` per tab, each with its own `text_buffer: glyphon::Buffer` — cosmic-text's shaping/layout buffer, with one `BufferLine` per editor line. After an edit only the lines that were edited or re-colored are replaced (`update_document_text` in `view/doc.rs`); every other line keeps its shaping and layout. On a 20 000-line Rust file that takes a keystroke from ~60 ms to ~0.5 ms (release build; `cargo test --release sync_timing -- --ignored --nocapture`). Switching tabs only changes which view is drawn, so every tab keeps its scroll position and nothing is re-parsed.
- A very long line (a megabyte of JSON on one line) is still shaped whole after each edit, but quickly: words shaped before are reused (cosmic-text's `shape-run-cache`, trimmed in `render` past 100 000 words), and the patched cosmic-text skips the bidirectional algorithm for text with no right-to-left characters and probes each pair of punctuation for a ligature once (`vendor/cosmic-text/LIGHTED.md`). In a line of 2 000 bytes or more, an edit re-colors only the part of the line around it (`Highlighter::requery_part`). A keystroke in a 1 MB line takes about 95 ms, from 590 ms.
- Cursor/selection rectangles computed each frame from `text_buffer.cursor_position()` and `LayoutRun::highlight()`.
- Batched vertex buffer: tab bar + selection rects + scrollbar thumb (behind text) and cursor rect (in front), drawn as two ranges around the glyphon text draw, with alpha blending.
- Tabs: `Application` owns `Vec<Editor>`; each tab gets its own small cosmic-text `Buffer` for its label, rendered as an extra glyphon `TextArea`. Tab widths are measured via `cursor_position` at end-of-text; clicks hit-test against per-frame tab rects.
- File tree: `Ctrl+B` toggles a sidebar showing the project folder as a tree (directories first; they open and close in place; `.git` is hidden). It starts at the first document's project root with the directories down to that document open. Only the rows in view are shaped, without wrapping, so row *n* is always *n* row-heights down — which is what clicks rely on — and long names are cut off at the sidebar's edge; the document text origin shifts right when it's open. Keyboard navigation (`↑/↓/Enter`, `Esc`) works while the sidebar is focused; clicking rows switches focus and opens files into tabs.

**Language server** (`lsp.rs` + `app/language.rs`):
- Opening a file whose language has a server (see **Languages**) spawns it, if installed, for the project root (the nearest ancestor with `Cargo.toml`, `package.json`, `go.mod`, …) and performs the `initialize` handshake; the file is `didOpen`'d in the server. Each kind of server is started once and kept running; one that is not installed is not tried again for that document, but for documents opened later, and for all when the window comes back to the front; the status bar says which server is missing and how to install it.
- Edits are sent as incremental `didChange` notifications (just the changed ranges, in UTF-16 columns) when the server advertises `TextDocumentSyncKind.Incremental`, as rust-analyzer does; otherwise, or when the change log has been trimmed, the full text is sent. Switching tabs `didClose`s the old document and `didOpen`s the new one.
- `LIGHTED_LSP_LOG=1` prints the start of every message exchanged with the server to stderr.
- Completion: `textDocument/completion` is sent without waiting; the answer comes back through the same channel as everything else and is matched by its request id. An answer for text that has changed since is dropped (a newer request is already out). The popup filters its entries locally as you type, then swaps in the fresh list. Snippet entries (`insertTextFormat` 2) are read by `snippet.rs` into text and the ranges of its stops, and inserted as one undo step; the editor keeps the stops as positions, moves them with every edit (the end of a stop grows with what is typed there), and Tab selects the next. Entries that need extra edits elsewhere (auto-imports) insert only the name.
- Requests *from* the server get an empty answer, so a server waiting on one doesn't stall.
- No async runtime: a reader thread owns the server's stdout, un-frames JSON-RPC messages, and pushes them through a channel. A winit `EventLoopProxy` wakes the event loop when messages arrive, so async diagnostics trigger a redraw.
- Every open document of a language with a server is open in that server (`didOpen`), is kept current there whichever tab is showing (`didChange`), and is closed there with its tab (`didClose`). Saving sends `didSave`, which is what makes rust-analyzer run `cargo check` again.
- Go to symbol asks for a file's symbols once (`textDocument/documentSymbol`, a tree that is flattened) and filters them in the palette; the project's symbols (`workspace/symbol`) are asked for again with every change of the query, and an answer to a query that has since changed is dropped.
- Quick fixes (`textDocument/codeAction`) are asked for with the diagnostics at the cursor, exactly as the server sent them, and come back as titled `WorkspaceEdit`s — the same thing a rename answers with, so one function makes the changes of both. An action may also carry a command, or be nothing but one: after its changes, `workspace/executeCommand` has the server run it, and what that changes comes back as a `workspace/applyEdit` request, which is answered once the edit is made. For an agent (`apply_code_action`) the command runs too, but the edits it asks for are caught and proposed for review; the server is told they were not applied, being held for review.
- Formatting (`textDocument/formatting`, and `textDocument/rangeFormatting` for a selection when the server offers it) is the one answer that is waited for (up to two seconds, `LspClient::wait_for`): a save must not happen before it. Servers are given a document's text with its final line break, as the file has it; the editor's lines do not include it, so edits reaching past the last line are translated (`document_edits`).
- `publishDiagnostics` is stored per-editor (LSP UTF-16 offsets converted to byte indices at render time) and drawn as severity-colored underlines via the rect pipeline; the message under the cursor appears in a bottom status bar.
- Hover and go to definition are two more questions of the same kind (`textDocument/hover`, `textDocument/definition`). The event loop normally sleeps until something happens; while the mouse rests on text it is told to wake up half a second later (`ControlFlow::WaitUntil`), and asks then. The hover text is Markdown and goes through the preview's renderer, so its code blocks are highlighted.
- Inlay hints leave the text and every position in it alone. The character in front of a hint gets extra letter spacing as wide as the hint (cosmic-text adds it to the glyph's advance), which opens a gap in the line; a second text buffer laid over the document's — one row per visible row, like the line numbers — draws the hints into the gaps. A hint at the end of a line needs no gap. Hints are asked for per document on screen whenever a view's hints are not those of the current text, one question at a time; meanwhile the old ones move with the edits. The server's `workspace/inlayHint/refresh` and newly published diagnostics trigger a new question, since a server answers with nothing before it has analyzed the project.
- Find references (`textDocument/references`) fills the palette with places instead of commands. Rename (`textDocument/rename`) answers with a `WorkspaceEdit`: lists of text edits per file, which go through `Editor::apply_edits` for open documents (back to front, one undo step) and through plain string surgery for files on disk. Signature help (`textDocument/signatureHelp`) reuses the hover popup, flagged so that typing re-asks instead of closing it.

**Git integration** (`git.rs` + `view/`):
- No libgit2 — we shell out to the `git` CLI and parse its stable machine-readable output (`rev-parse --show-toplevel`, `status --porcelain`, `diff HEAD --unified=0`). The parsers are pure string functions with unit tests.
- **Save**: `Ctrl+S` writes the document to its file (always ending with a final newline) and clears the dirty flag; untitled documents get a Save As dialog. A file keeps its line breaks: one with Windows' `\r\n` is saved with them, and a byte-order mark stays (the editor holds the lines with `\n` between them, `TextFormat` puts the file's back; the first line break says which kind a file uses). The same goes for its encoding: a file that is not UTF-8 opens as text all the same, as UTF-16 when it starts with that's byte-order mark, else as Windows-1252 (the code page of older Windows text in Western languages; a file with zero bytes in it is not text), and is saved in it; a character it cannot hold is refused when saving, with the reason, and the file is left as it was. When a file is not UTF-8 with `\n`, and nothing else is to be said, the status bar says what it is ("Windows-1252 · CRLF"). The same goes for a file an agent changes that is not open. New files get UTF-8 and `\n`.
- **File tree**: entries are colored by git state — untracked = green, modified/added/renamed = amber, clean = gray (via `set_rich_text` spans).
- **Change gutter**: an amber bar marks every line of the active file that differs from HEAD, recomputed on tab switch and after save.
- **Source control**: the sidebar's rows are either the file tree's or the list of changes (`git status --porcelain`, both status columns); selection, scrolling and clicking are the same code for both. Staging, committing and switching are plain `git add` / `reset` / `commit` / `switch`, run on the UI thread; afterwards (and whenever something changes in `.git`) the branch name, the sidebar, the change gutters and the diff tabs are redone. Background queries run with `GIT_OPTIONAL_LOCKS=0`, so they never take the index lock from a git running in a terminal.
- **Diff tabs**: `git diff HEAD` with unlimited context is the whole file with the removed lines in between. That text becomes an ordinary read-only document, highlighted as the file is; its view tints the added and removed rows and numbers the lines as the file does.

### Per-frame render loop

1. Update the glyphon viewport to the current surface size; refresh the status bar message.
2. Lay out tab rects (stored for click hit-testing); build text areas (document + tab labels + sidebar rows + status message).
3. `prepare` — shape + rasterize any dirty glyphs into the atlas.
4. Compute cursor position, selection highlight rects, and diagnostic underlines from the text layout.
5. Build vertex buffer: tab bar + sidebar + selections + diagnostic bars + git gutter + scrollbar thumb (behind text), then cursor (in front).
6. Acquire a swapchain image.
7. One render pass: **clear → draw rects behind text → draw text (glyphon) → draw cursor**.
8. Submit + present.

## What's next (the roadmap ahead)

Phase 3 is delivered in sub-phases:

- ~~**Phase 3a — syntax highlighting**~~ ✅ done (tree-sitter, Rust grammar).
- ~~**Phase 3b — tabs / multiple buffers**~~ ✅ done.
- ~~**Phase 3c — file tree sidebar**~~ ✅ done.
- ~~**Phase 3d — LSP**~~ ✅ done (rust-analyzer: diagnostics underlines + status bar; completion/hover later).
- ~~**Phase 3e — git integration**~~ ✅ done (Ctrl+S save, status-colored file tree, change gutter).
- ~~**Phase 4a — Zed asset compatibility**~~ ✅ done: highlighting now runs real
  `.scm` *queries* (Zed's `highlights.scm` assets when installed, bundled
  fallback otherwise), and the whole UI is themed from Zed theme JSONs
  (`zedokai` et al., picked up automatically from Zed's extensions dir, or
  `LIGHTED_THEME=<name-or-path>`).
- ~~**Phase 4b — usability**~~ ✅ done: main menu bar (File/View, `Ctrl+Q`),
  mouse-wheel scrolling (cosmic-text buffer scroll, wheel snaps to lines,
  cursor stays in view while typing), and correct colors — the surface is
  now non-sRGB (`Bgra8Unorm`) with glyphon `ColorMode::Web`, so every color
  written (clear color, chrome rects, glyphs) is the plain theme value with
  no driver-dependent sRGB conversion anywhere.
- ~~**Phase 4c–4h — real-editing hardening**~~ ✅ done: VSCode-compatible
  keymap (logical-key aware, so it works on any layout), double/triple-click
  word/line selection, undo/redo (`Ctrl+Z` / `Ctrl+Shift+Z` /
  `Ctrl+Y`, coalesced typing), and a draggable vertical scrollbar. Several
  cosmic-text traps were found and fixed along the way: `LayoutRun::highlight`
  has no line-range filter (selection bands must be clipped to the selected
  lines), cursor *affinity* must not leak into editor state, and X11 winit
  reports `text: Some(..)` even for Backspace/Delete.
- ~~**Phase 5a — clipboard + drag selection**~~ ✅ done: copy/cut/paste via
  the system clipboard (`arboard`, Wayland data-control with X11 fallback;
  paste is one undo step and normalizes line endings), an Edit menu, mouse
  drag selection with edge auto-scroll, and Shift+click to extend.
- ~~**Phase 5b — line numbers + indentation**~~ ✅ done: a line-number
  column (built from the visible layout rows, so wrapped lines and scrolling
  stay aligned; the cursor's line is highlighted), auto-indent on Enter
  (including the `{|}` three-line split), and Tab / Shift+Tab indent and
  outdent. Indentation is 4 spaces, or tabs when the file already uses them.
- ~~**Phase 5c — find in file**~~ ✅ done: `Ctrl+F` find bar in the status
  bar, incremental smart-case search, all matches highlighted, next/previous
  with wrap-around and an "n of m" counter (`src/find.rs`).
- ~~**Phase 5d — opening and saving**~~ ✅ done: native Open File / Open
  Folder / Save As dialogs (`rfd`, run off the UI thread), `lighted <folder>`
  on the command line, and a minimum window size.
- ~~**Phase 5e — replace + unsaved-changes guard**~~ ✅ done: `Ctrl+H`
  replace (current match or all), a save / discard / cancel prompt in the
  status bar before a tab close or quit would lose changes (including the
  window's close button), and status-bar notices for save errors.
- ~~**Phase 6a–6c — structure**~~ ✅ done: `main.rs` split into `app/` and
  `view/` modules; one `DocView` per tab (scroll position survives tab
  switches, no re-parse on switch); and a command registry with a keymap
  table (`src/command.rs`) that both the menus and the keyboard go through.
  Menus show each command's shortcut and highlight on hover; brackets and
  quotes auto-close.
- ~~**Phase 6d — zoom + command palette**~~ ✅ done: `Ctrl+=` / `Ctrl+-` /
  `Ctrl+0`, a wrap-aware scroll range, and a fuzzy command palette
  (`Ctrl+Shift+P`).
- ~~**Phase 6e — user keymap**~~ ✅ done: `keymap.json` layered over the
  default bindings, applied on save.
- ~~**Phase 6f — incremental core**~~ ✅ done: one edit primitive that every
  mutation goes through, edit-based undo, a change log with revisions, and
  three consumers that follow it instead of starting over on each keystroke —
  the shaped buffer (only changed lines are replaced), tree-sitter
  (incremental re-parse, per-line span cache) and the language server
  (incremental `didChange`).
- ~~**Phase 7a — go to file**~~ ✅ done: `Ctrl+P` fuzzy file finder over
  the project's files, sharing the command palette's overlay.
- ~~**Phase 7b — find in files**~~ ✅ done: `Ctrl+Shift+F` project-wide
  search in the same overlay, results as you type.
- ~~**Phase 7c — file watching**~~ ✅ done: documents reload when their
  file changes on disk; the file tree follows its folder.
- ~~**Phase 7d — more languages**~~ ✅ done: a language registry with 15
  languages highlighted (Python, JavaScript/TypeScript, Go, C/C++, Bash,
  JSON/TOML/YAML, HTML/CSS, Markdown) and a language server per language.
- ~~**Phase 8a — completion**~~ ✅ done: language-server completions in
  a popup under the cursor.
- ~~**Phase 8b — split panes**~~ ✅ done: side-by-side panes, each with
  its own tabs.
- ~~**Phase 8c — Markdown preview**~~ ✅ done: a live preview in a
  tab next to the source's.
- ~~**Phase 8d — terminal**~~ ✅ done: a shell in a panel below the
  documents.
- ~~**Phase 8e — hover and go to definition**~~ ✅ done: what a name
  is, where it is defined, and back.
- ~~**Phase 8f — embedded languages**~~ ✅ done: scripts and styles in
  HTML, code blocks and inline markup in Markdown.
- ~~**Phase 8g — multiple cursors**~~ ✅ done: Alt+click, a cursor
  above/below, select next occurrence.
- ~~**Phase 8h — settings**~~ ✅ done: a settings file for theme,
  font, indentation and more, applied on save.
- ~~**Phase 8i — references, rename, signatures**~~ ✅ done: where a
  name is used, renaming it everywhere, and the signature of the call
  being typed.
- ~~**Phase 8j — more from the language server**~~ ✅ done: every open
  document is open in its server; formatting (also on save), quick
  fixes, go to symbol in the file and the project.
- ~~**Phase 8k — session restore**~~ ✅ done: folder, files, panes
  and positions come back at the next start.
- ~~**Phase 8l — editing basics**~~ ✅ done: Save All, toggle line
  comment, bracket matching.
- ~~**Phase 9a — diff view**~~ ✅ done: a file's changes against the
  last commit in a tab.
- ~~**Phase 9c — inlay hints**~~ ✅ done: types and parameter names
  from the language server, drawn between the characters of a line.
- ~~**Phase 9d — problems**~~ ✅ done: every diagnostic of the project
  in one list; next / previous problem.
- ~~**Phase 9b — source control**~~ ✅ done: changed files in the
  sidebar, staging, committing, branches.
- ~~**Phase 9j — sticky scroll**~~ ✅ done: the enclosing headers stay
  at the top of a pane.
- ~~**Phase 9i — session polish**~~ ✅ done: window size, terminal,
  untitled documents, periodic save.
- ~~**Phase 9h — server commands**~~ ✅ done: quick fixes that are a
  command for the server to run.
- ~~**Phase 9g — changes**~~ ✅ done: next / previous change, revert
  the change at the cursor, blame a line.
- ~~**Phase 9f — folding**~~ ✅ done: blocks fold by indentation, per
  pane; folds follow edits and open when the cursor lands inside.
- ~~**Phase 9e — snippets**~~ ✅ done: tab stops for completions with
  places to fill in, and a file of your own snippets.
- ~~**Go to matching bracket**~~ ✅ done (Ctrl+M).
- **Next:** language packs (see MILESTONES.md), a debugger, or the plugin API.
- **Later — ecosystem:** own WASM plugin API,
  and optionally real-time collaboration.

## Plugin strategy (decision record)

Question asked: *can lighted's plugin API be made compatible with Zed, so
existing Zed plugins work?*

**Short answer: not the plugin binaries — but yes to the valuable assets, and
yes to the language servers they bridge to.**

What a Zed extension actually is: a WASM *component* (`wasm32-wasip2`) run in
Wasmtime, speaking a **versioned WIT interface** defined in Zed's
`crates/extension_api/wit/` (v0.0.1 … v0.8.0+), with the version embedded in
the wasm and checked by Zed's host per release channel. Running existing Zed
`.wasm` binaries in lighted would mean re-implementing Zed's `extension_host`
crate: the exact WIT surface for every supported version, plus the semantics
behind it (worktrees, projects, key-value store, HTTP, capability sandbox, LSP
plumbing) — much of which assumes Zed's world model we don't have. Not worth
it, and Zed breaks its own API between versions anyway.

The insight: **the reusable assets in the Zed ecosystem are not the wasm.**

| Extension content | Form | Reachable by lighted? |
|---|---|---|
| Themes | pure JSON color maps | ✅ read as-is |
| Snippets | pure JSON | ✅ read as-is |
| Languages | tree-sitter grammars + `highlights.scm` queries | ✅ lighted already uses tree-sitter — query-based highlighting is the planned upgrade from the kind-based highlighter (3a) |
| Language servers | native binaries (rust-analyzer, tsserver…); the wasm is just a bridge that spawns them | ✅ via a direct LSP client (3d) — no wasm layer needed |
| Procedural wasm logic | Zed-specific ABI | ❌ deliberately out of scope |

So the plan for Phase 4:

1. **LSP client first** (3d) — unlocks the largest ecosystem payoff directly.
2. **Zed *asset* compatibility** — a small loader for `extension.toml`,
   `themes/*.json`, and `languages/*/highlights.scm` from Zed's extensions
   directory. Cheap, and it upgrades highlighting to real `.scm` queries.
3. **Own plugin API as WASM components with WIT** — same technology Zed uses
   (`wasm32-wasip2` + Wasmtime), our own interface. If Zed compatibility ever
   matters, the WIT definitions are the seam: vendor a *subset* of Zed's
   interfaces and adapt the host side, rather than chasing the full ABI.

Later: languages became their own step before 3, *language packs*: Zed's
language extensions read as data (a WASM grammar, its queries and
`config.toml`), with the language server's command from the settings. See
[MILESTONES.md](MILESTONES.md).

## Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. lighted itself does not use the network: it starts the programs you set up (git, language servers, your shell, the programs an agent runs in its terminal), and what those send is up to them.

## Notes

- `glyphon` is pulled from **git `main`** because the last *published* crate targets an older `wgpu` than the examples. If you need reproducibility, pin a revision in `Cargo.toml`.
- The cursor and selection use a **batched vertex buffer** approach: one buffer update per frame, one draw call for all rectangles. This scales better than per-rect uniform buffers.
- This is a **spike, not a framework** — it's meant to be read, understood, and extended. Every stage is commented with what it does and why.
