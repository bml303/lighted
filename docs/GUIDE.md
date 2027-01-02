# The lighted guide

Everything lighted does, and every key and setting. The [README](../README.md) has how to install it and the first steps; [CHANGELOG.md](../CHANGELOG.md) says what changed in each version.

On a Mac, read **Cmd** for **Ctrl** and **Option** for **Alt**, except where *Keys on a Mac* below says otherwise.

## Starting lighted

The program takes any number of files, one folder, and a place in a file:

```sh
lighted a.rs b.rs          # both, each in a tab; the first is shown
lighted src/main.rs:42:7   # at line 42, column 7 (the column is optional)
lighted . notes.md         # the folder in the file tree, the file open
lighted --help             # the options, the config files, the environment
lighted --version
```

## Installing

**On Linux**, the [releases page](https://github.com/bml303/lighted/releases) has an archive for x86_64 and one for aarch64, each with a `.sha256` beside it. It is laid out like an install prefix, so copying its contents installs the program, its launcher and its icon:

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

**On Windows** (10 version 1809 or later, or 11; x64 or ARM64; from 0.10.0), the releases page has an installer, `lighted-*-x86_64-windows.msi` or `lighted-*-aarch64-windows.msi` (for ARM64, such as a Snapdragon laptop). It installs lighted for you alone, without administrator rights, in `%LOCALAPPDATA%\Programs\lighted`. lighted is then in the Start menu and on your PATH (`lighted .` in a terminal opened afterwards), in Explorer's "Open with" for text files, and in a folder's menu as "Open in lighted" (on Windows 11 under "Show more options"). It does not make itself the program for any kind of file. Settings → Apps uninstalls it; a newer installer replaces an older version. To check the download first, in PowerShell:

```powershell
(Get-FileHash lighted-0.10.0-x86_64-windows.msi).Hash   # the same as in the .sha256 beside it
```

The installer and `lighted.exe` are not signed yet, so Windows warns before running them ("Windows protected your PC": *More info*, then *Run anyway*). For those who want nothing installed, `lighted-*-windows.zip` has `lighted.exe` alone, to run from wherever it is unpacked.

## Systems supported

The oldest of each (checked for 0.12.1; kept through 1.x unless a release says otherwise):

- **Linux**: glibc 2.35, as Ubuntu 22.04 has it (the releases are built there), on x86_64 or aarch64, under Wayland or X11, with a Vulkan or OpenGL driver. The program needs only the C library at start; the display and the graphics driver are loaded when the window opens. Checked by running the aarch64 release on Ubuntu 22.04 with its own libraries.
- **macOS 11** (Big Sur), on Apple Silicon: the app says so (`LSMinimumSystemVersion`), the program is built for it (its minimum is 11.0, and nothing in it was built for a newer one), and the newest system framework it uses is from macOS 11.
- **Windows 10 version 1809** (October 2018 Update) or 11, x64 or ARM64: the terminal needs the pseudo-console Windows has had since 1809, the agent bridge the sockets it has had since 1803.

## What lighted needs

On Linux (x86_64 or aarch64):
- a graphical session: Wayland, or X11;
- a GPU driver: Vulkan, or OpenGL through EGL (Mesa's software renderers will do);
- of the system's libraries only the C library is linked; `libwayland-client` or `libX11`/`libxcb`, `libxkbcommon` and `libvulkan` or `libEGL` are loaded when the window opens — a desktop has them;
- for the file dialogs, the desktop's portal (`xdg-desktop-portal`), which GNOME and KDE bring along.

Everything else is optional and missed quietly: `git` (no change markers, no source control), the language servers (no diagnostics or completion for that language), a login shell other than `/bin/sh` for the terminal. Nothing needs to be installed beside the binary, and nothing needs to exist in the home directory: the config folder is made when something is first saved there.

A file that does not exist yet opens empty and is made by saving. One that cannot be read (no permission) is not opened: a read-only tab says why. One that is not text opens for what it is: a picture, a PDF, or else a hex dump (see *Pictures, PDFs and other files*). If the window cannot be made — no graphical session, no GPU driver — it says so in a line and exits with status 1; an argument it does not understand is status 2.

## Keyboard controls

- **Type** to insert text
- **Arrow keys** to move the cursor
- **Shift + arrows** to extend the selection
- **Home/End** to jump to line start/end
- **PageUp/PageDown** to move by viewport
- **Enter** to insert a newline
- **Backspace/Delete** to delete

## Mouse controls

- **Click** in the document to position the cursor; **Shift+click** extends the selection
- **Drag** to select text (dragging past the top/bottom edge scrolls)
- **Double-click** selects a word, **triple-click** a line
- **Click a tab** to switch; **click the ×** on a tab to close it
- **Click a sidebar entry** to open a file, or to open/close a directory in the tree
- **Scroll the mouse wheel** over the document to scroll it

## Keys on a Mac

The keys in this guide are the Mac's are the Mac's: **Cmd** wherever they say Ctrl (Cmd+S, Cmd+C, Cmd+P, Cmd+Shift+P …), and **Option** wherever they say Alt. The exceptions, where a Mac (or VS Code on a Mac) has its own key, or the system has the Cmd key:
- **Option+← / →** move by word, **Cmd+← / →** to the line's start and end, **Cmd+↑ / ↓** to the document's; with **Shift** they select. **Option+Backspace** deletes the word before the cursor, **Cmd+Backspace** everything before it on the line.
- **Cmd+G / Cmd+Shift+G** — next / previous match; **Cmd+Option+F** — replace
- **Ctrl+Option+↓ / ↑** (or Option+F3 / Option+Shift+F3) — next / previous change; Cmd+Option+↓ / ↑ add cursors
- **Ctrl+Shift+→ / ←** — expand / shrink the selection (Cmd+Shift+↑ / ↓ select to the document's start and end)
- **Cmd+Option+→ / ←** (or **Ctrl+Tab**) — next / previous tab; **Ctrl+Cmd+→ / ←** — next / previous pane, with **Shift** move the tab there; **Cmd+Option+↑ / ↓** — add a cursor above or below
- These keep **Ctrl**: **Ctrl+Space** (completion; Cmd+Space is Spotlight), **Ctrl+\`** (terminal), **Ctrl+Shift+G** (source control), **Ctrl+-** (go back). **Cmd+click** goes to a definition, and opens a link in the terminal.
- **Option** shortcuts (Option+S, Option+A, Option+R, Option+↑ …) go by the key, whatever character the layout puts on Option with it; any other Option combination types its character, as everywhere on a Mac.
- In the terminal, **Cmd+C / Cmd+V** copy and paste, other Cmd keys are the editor's, and **Ctrl** keys go to the shell (Ctrl+C, Ctrl+R). Option types its characters there too; with the arrow keys and Backspace it is Alt.
- Menus show the keys the Mac way: ⌘ Cmd, ⌥ Option, ⇧ Shift, ⌃ Ctrl.
- **Accents** from a dead key combine with the next letter (^ then e is ê); until it is typed, the accent shows underlined at the cursor (in the palette and the find bar, in their input). The system's pop-ups — the accent menu of a held key, the emoji picker (Ctrl+Cmd+Space) — open at the cursor.

## Editing shortcuts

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

## Find in file

- **Ctrl+F** — open the find bar (shown in the status bar); a single-line selection becomes the query
- **Enter / Shift+Enter** or **F3 / Shift+F3** — next / previous match
- **Esc** — close the find bar; clicking into the document keeps it open and returns typing to the document
- Lowercase queries ignore case; a query with an uppercase letter matches exactly
- **Ctrl+H** — find bar with a replace field; **Tab** switches between the two fields
- **Enter** in the replace field — replace the current match and move to the next; **Ctrl+Enter** — replace all (one undo step)

## Session

- **Each folder keeps its tabs.** Opening a folder — from the list at start, **Ctrl+Alt+O**, **Ctrl+Shift+O** or `lighted DIR` — opens the files that were open in it when it was last left: in their panes and tab order, each at its cursor and scroll position, with the tab that had the keyboard, and the terminal if it was open. Files that no longer exist are skipped; previews and diffs are not remembered; a file that was open in two panes comes back in the first. Each folder's session is a file in `~/.config/lighted/sessions/`.
- **Started without arguments**, lighted lists the folders opened before (as **Ctrl+Alt+O** does): **Enter** opens one with its tabs, **Escape** starts without one: the file tree then says that no folder is open (not the system's root folder or drive), and Go to File and Find in Files ask for a folder first. A run started with a file opens just that file, and writes no folder's session unless a folder is opened.
- **A folder is open in one window.** Opening a folder that another lighted window has open — `lighted DIR`, **Ctrl+Alt+O**, **Ctrl+Shift+O** or the list at start — brings that window to the front instead of opening it a second time: its session and the unsaved changes kept for it are the folder's, and a coding agent working in it finds the one window. (Only a lighted of 0.12.5 or later is found so.)
- The window's own session is `~/.config/lighted/session.json` (or the path in `$LIGHTED_SESSION`, with the folders' sessions in `sessions/` beside it): the window's size and whether it was maximized — the window opens like that at every start, with or without arguments — and the terminal panel's height. Until 0.11.2 there was one session, of the last folder; at the first start it becomes that folder's session.
- **Documents without a file are kept whole**, by the window rather than a folder. Quitting does not ask about them: an untitled tab with text in it is back at the next start without arguments, unsaved as it was (closing such a tab still asks). Moving on to another folder takes them along. Each is kept in a file of its own (in the backup folder below), so several windows do not write over each other's: the next lighted started without arguments opens those of every window that has quit. A run started with a file or a folder leaves them for that start. If one cannot be written, nothing closes and the status bar says why. (Until 0.12.10 they were in `session.json`; at the first start they are moved.)
- While the app runs, the session is written again every half minute in which something about it changed, and a document without a file is backed up within seconds of a change, like unsaved changes to a file — a crash or a killed session loses little.
- **Quitting keeps unsaved changes** (hot exit). Ctrl+Q, or moving on to another folder, does not ask about unsaved changes to files: they are kept (in the backup folder below) for the folder that was open, and when it is opened again its files come back with the changes, unsaved as they were (**Ctrl+Z** takes them away), and the status bar says so, also if a file was changed on disk since. A file opened elsewhere before then gets its changes back too. Read-only documents still ask, and if the changes cannot be written, nothing closes and the status bar says why. The setting `hot_exit = false` asks as before.
- **Unsaved changes survive a crash.** A few seconds after a document changes, its unsaved text is copied to `~/.config/lighted/backup/` (or the folder in `$LIGHTED_BACKUP`); the copy goes once the changes are saved or dropped, and they go when lighted quits normally, unless kept for next time (above). After a crash, a power cut or a killed lighted, the next start opens those documents with the unsaved changes back (**Ctrl+Z** takes them away again), and the status bar says so; also if the file was changed on disk since. A second lighted window leaves the backups of one that is running alone.
- **Saving writes a file whole or not at all**: to a temporary file beside it, flushed to the disk, then renamed over it, keeping its permissions and writing through a symbolic link to the file it names. A file with several names (hard links), one owned by someone else, or one in a folder where no file can be made is written in place, as before. `session.json` and the other files lighted writes for itself are written the same way.

## Settings

- **Ctrl+,** (or **Open Settings File** in the File menu and the palette) opens `~/.config/lighted/settings.toml` (or `$XDG_CONFIG_HOME/lighted/settings.toml`, or the path in `$LIGHTED_SETTINGS`), a [TOML](https://toml.io) file with every setting in it, each with a comment saying what it does. Settings it does not have yet are added (with their defaults) when you open it. Saving the file applies it at once; anything wrong with it is said in the status bar, and the rest still applies. While you edit it, what is wrong is marked where it is, like a language server's diagnostics (hover, the status bar, the Problems list, F8): a value of the wrong kind or out of range, a theme or font that is not there, TOML that does not parse (errors), a setting lighted does not know, with the one you may have meant (a warning). A setting commented out (`# theme = "one dark"`) or left out has its default.
- **Open Project Settings** in the File menu or command palette opens `.lighted/settings.toml` in the folder you opened. Project settings override global settings; omitted values inherit the global ones. The initial project-safe settings are `indent_width`, `format_on_save`, `inlay_hints`, `sticky_scroll`, `indent_guides` and `minimap`. Project files cannot set `terminal_shell` or `[servers]`, since those settings can launch programs. Saving applies the file, and switching folders loads that folder's settings.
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
  - `[servers]` — the language servers, by language, in place of the usual ones (see *Language servers of your choice*). A table: it goes at the end of the file, after all other settings.
- Zooming and toggling word wrap write their setting to the file, so they are remembered. Only the value changes: your comments and the order of the file stay as they are.
- Before 0.7.6 the file was `settings.json`. At the first start of a newer lighted, its settings move to `settings.toml` (each with its comment), and the old file is kept as `settings.json.old`.

## Multiple cursors

- **Alt+click** adds a cursor. **Alt+Shift+↑/↓** adds one on the line above or below. **Ctrl+D** selects the word at the cursor, and with every further press the next place it occurs (around the end of the document), each with a cursor of its own.
- Everything then happens at every cursor: typing, Backspace/Delete, Enter, Tab, the arrow keys and word motions (with Shift: selecting), cut and paste. Copy takes every selection, one per line; pasting text with as many lines as there are cursors gives each cursor its line. All of it is one undo step. Cursors that meet become one.
- **Esc** or a plain click goes back to a single cursor.

## File shortcuts

- **Drop files or folders on the visible file tree** — copy them into the folder under the pointer, or into the project root in empty space. With the tree focused, **Ctrl+V** pastes files or folders copied in the file manager into the selected folder (or the selected file's folder, or the root). An existing name is asked about before it is replaced.
- **Ctrl+O** — open file(s); **Ctrl+Shift+O** — open a folder in the file tree. Moving on from another folder closes its tabs first (they belong to the project being left, which keeps their unsaved changes; documents without a file come along), or with `hot_exit = false` asks about unsaved changes first.
- **Ctrl+Alt+O** (Cmd+Option+O on a Mac) — open a folder opened before, with its tabs: the palette lists the last 20, most recent first (`~/.config/lighted/recent_folders.json`); type to narrow them down, **Enter** opens. Starting lighted without arguments shows the same list.
- **Ctrl+S** — save (asks for a name if the document is untitled); **Ctrl+Shift+S** — save as; **Ctrl+Alt+S** — save all documents with unsaved changes (untitled ones are left for you to name)

## Completion

In files whose language server is running (see *Languages*):
- Suggestions appear as you type a word, or after a trigger character such as `.` or `::`; **Ctrl+Space** asks for them explicitly. **↑/↓** select, **Enter** or **Tab** insert, **Esc** closes; clicking an entry inserts it. Typing on narrows the list.

## Hover and go to definition

In files whose language server is running:
- Rest the mouse on a name for half a second and a popup shows what the language server knows about it: its type or signature and its documentation. **Ctrl+I** shows it for the name at the cursor. The popup stays while the mouse is on the name or on the popup; the wheel scrolls it when the text is long. Moving away, typing or clicking closes it.
- **F12** or **Ctrl+click** goes to where the name at the cursor is defined, opening the file if need be (also files outside the project, such as the standard library). **Alt+-** goes back to where the jump started; up to 50 jumps are remembered.

## References, rename and signatures

In files whose language server is running:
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

## Go to file

- **Ctrl+P** — list the project's files: type to filter (fuzzy; `vmod` finds `src/view/mod.rs`, and a `/` in the query matches across directories), **↑/↓** to select, **Enter** to open, **Esc** to close. The project is the git repository the file tree's folder belongs to — tracked files plus untracked ones that are not ignored — or, outside a repository, the folder itself without hidden and build directories.

## Changes by other programs

- **Large files**: a file over 4 MB opens without syntax colors and is not given to a language server (the status bar says so), so that it opens in a moment. A file with a line over 4 MB (a big JSON file on one line, say) shows that line broken into pieces of 10 kB and is read-only, since laying out such a line whole takes seconds and gigabytes; it cannot be saved as it is shown. **Format Document** (JSON, YAML, TOML) makes it an ordinary document with short lines, editable, which saving then writes.
- A file that changes on disk while it is open is reloaded automatically (as one undo step, so **Ctrl+Z** brings the previous text back). If the document has unsaved changes it is left alone, and the status bar says the file changed. The file tree follows files being added to or removed from its folder.

## Find in files

- **Ctrl+Shift+F** — search the project's files (the same set **Ctrl+P** lists; files over 1 MB and binary files are skipped). Results update as you type, one row per matching line (`path:line: text`, at most 500); **↑/↓** to select, **Enter** to open the file with the match selected, **Esc** to close. Matching is smart-case, as in **Ctrl+F**. A selection within one line becomes the query. Open documents are searched as they are in their tabs, unsaved changes included.

## Command palette

- **Ctrl+Shift+P** — open the command palette: type to filter (fuzzy, e.g. `zi` finds *Zoom In*), **↑/↓** to select, **Enter** to run, **Esc** to close. Every command is listed with its shortcut.
- What is typed in the palette is edited as in a text field: **←/→**, **Home/End**, by word with **Ctrl+←/→** (Option on a Mac), **Shift** with any of them selects, **Ctrl+A** (Cmd+A) selects all, **Ctrl+Backspace/Delete** deletes a word, and cut, copy and paste work. On a Mac also **Cmd+←/→**, **Cmd+Backspace** and the Emacs keys of its text fields: **Ctrl+A/E** to the start and end, **Ctrl+B/F**, **Ctrl+H/D**, **Ctrl+K**.

## Custom key bindings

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
- Command names: `new-terminal`, `next-terminal`, `prev-terminal`, `select-terminal-1` … `select-terminal-9`, `new-tab`, `new-window`, `close-tab`, `next-tab`, `prev-tab`, `select-tab-1` … `select-tab-9`, `open-file`, `open-folder`, `open-recent-folder`, `new-file`, `new-folder`, `rename-file`, `delete-file`, `find-file`, `save`, `save-as`, `save-all`, `quit`, `undo`, `redo`, `cut`, `copy`, `paste`, `select-all`, `expand-selection`, `shrink-selection`, `find`, `replace`, `find-next`, `find-prev`, `replace-all`, `find-in-files`, `complete`, `show-hover`, `goto-definition`, `go-back`, `goto-bracket`, `goto-symbol`, `goto-project-symbol`, `find-references`, `rename-symbol`, `format-document`, `format-selection`, `code-actions`, `signature-help`, `toggle-sidebar`, `toggle-terminal`, `toggle-word-wrap`, `toggle-preview`, `split-right`, `focus-next-pane`, `focus-prev-pane`, `move-tab-right`, `move-tab-left`, `show-palette`, `open-keymap`, `open-settings`, `open-project-settings`, `open-snippets`, `get-language-pack`, `run-task`, `zoom-in`, `zoom-out`, `zoom-reset`, `delete-word-left`, `delete-to-line-start`, `line-start`, `line-end`, `word-left`, `word-right`, `document-start`, `document-end`, `move-line-up`, `move-line-down`, `toggle-comment`, `add-cursor-above`, `add-cursor-below`, `select-next-occurrence`, `show-diff`, `show-changes`, `stage-file`, `stage-all`, `commit`, `switch-branch`, `show-problems`, `next-problem`, `prev-problem`, `fold`, `unfold`, `fold-all`, `unfold-all`, `next-change`, `prev-change`, `revert-change`, `blame-line`.
- Problems in the file (unknown key or command, invalid JSON) are reported in the status bar; the rest of the file still applies.

## Indent guides

- A thin vertical line marks each level of indentation, in the whitespace before the text: every `indent_width` columns of spaces, or one per tab. Through blank lines the guides go on as deep as the lines around them, so a block's guide runs unbroken to its end. The guide of the block the cursor is in is brighter.
- The colors are the theme's (`editor.indent_guide`, `editor.indent_guide_active`), or else the text color, faded. A wrapped line has them only on its first row. `indent_guides = false` in the settings turns them off.

## Minimap

- At the right edge of each pane, left of the scrollbar: every line of the document as small strokes in its colors, with a box over the lines on screen. A document longer than the strip scrolls the strip along with it, so its start shows at the top and its end at the bottom.
- A click scrolls so that the line there is in the middle of the screen; holding the button and moving the mouse keeps scrolling.
- Panes narrower than about 520 points have none, and previews have none. `minimap = false` in the settings turns it off; the text then gets the room.

## Sticky scroll

- The lines the top of a pane is inside of — the function, the `impl`, the module, told by indentation — stay in sight at its top while their bodies scroll by, up to five of them, on a slightly lighter ground with a line under it. A click on one goes to it (**Alt+-** comes back). The cursor never ends up under them: moving it there scrolls.
- `"sticky_scroll": false` in the settings turns it off. Previews and diffs have none.

## Folding

- **F9** folds the block the cursor is in: the lines under the cursor's line that are indented further — a function's body, a block, a list — or, if there are none, the block that line is part of. Three dots after the line stand for what is hidden; a closing `}` stays in sight. The line numbers of the folded line and of the line after what it hides are marked with a band. F9 again folds the next block out.
- **Shift+F9** on a folded line opens it again, and so does a click on the dots or on either marked line number. **Ctrl+F9** folds everything that can be folded, **Ctrl+Shift+F9** opens everything. (All four are in the View menu too.) On a Mac, Unfold is **Option+F9**: Shift+F9 is the system's, it shows and hides the Metal Performance HUD.
- A fold opens by itself when the cursor ends up inside — going to a definition, a search match, a problem — or when its hidden lines are edited. Up, Down, Left and Right step over it. Folds belong to the pane: the same file in two panes can be folded differently. They are not kept when the tab is closed.

## Snippets

- A completion with places to fill in — a call with its arguments, `for … in … {}` — is inserted with the first place selected: type over it, **Tab** goes to the next, **Shift+Tab** back; after the last the cursor is left where the snippet says. **Esc**, or moving the cursor out of the snippet, makes Tab a Tab again.
- Your own snippets live in `~/.config/lighted/snippets.json` (or the path in `$LIGHTED_SNIPPETS`); *Open Snippets File* (File menu, palette) opens it, and saving it applies it. Per language — `rust`, `python`, `javascript`, `typescript`, `tsx`, `go`, `c`, `cpp`, `bash`, `json`, `toml`, `yaml`, `html`, `css`, `markdown` — or `"*"` for all, a word and what it becomes when **Tab** is pressed right after it:

  ```json
  { "rust": { "pfn": "pub fn ${1:name}($2) {\n\t$0\n}" },
    "*":    { "todo": ["TODO(${1:me}): $0"] } }
  ```

  `$1`, `$2` … are the places Tab visits in order, `${1:name}` one with text already there, `$0` where the cursor ends up. A body may be a list of lines; lines after the first are indented like the line the word was on, and a tab in a body is one step of indentation. A language's snippet wins over a `"*"` one of the same word.

## Tab shortcuts

- **Ctrl+N** — new tab
- **Ctrl+Shift+N** — new window: another lighted, which lists the folders opened before to open one (**Esc**: none). The documents without a file stay in the window that has them.
- **Ctrl+W** — close tab (asks first if it has unsaved changes: **S** save, **D** discard, **Esc** cancel; quitting asks the same with `hot_exit = false`)
- **Ctrl+Tab / Ctrl+Shift+Tab** — cycle the tabs of the focused pane
- **Alt+1 … Alt+9** — switch to that tab in visible order: panes from left to right, then each pane's tabs from left to right
- A **single click** on a file in the tree opens it in a *preliminary* tab, its title in italics: the next file clicked takes that tab over, so browsing does not pile up tabs. A **double click** on the file or on the tab — or editing the file — makes the tab a lasting one. Files opened any other way (Ctrl+P, dialogs, search results, Enter in the tree) get lasting tabs.

## Panes

The document area split into columns, each with its own tabs:
- **Ctrl+\\** — split right: a new pane opens next to the focused one, showing the active document a second time at the same place. The two tabs scroll and move their cursors independently; an edit in one shows in the other at once.
- **Alt+→ / Alt+←** — focus the next / previous pane; clicking into a pane focuses it too
- **Alt+Shift+→ / Alt+Shift+←** — move the active tab to the pane on that side; moved right from the last pane, it gets a new pane of its own
- A pane closes when its last tab is closed or moved away. The mouse wheel and the scrollbar work on the pane under the mouse, focused or not.
- Closing a tab asks about unsaved changes only when it is the last one showing that document.

## Terminal

- **Ctrl+`** opens a terminal panel below the documents and gives it the keyboard; pressed again there, it hides the panel (the shell keeps running). It runs your login shell — the one set with `chsh` — in the project folder (with none open, in your home folder).
- **The terminals follow the folder.** Opening another folder replaces each terminal whose shell waits at its prompt outside that folder with one in it, in the same tab; a shell in the folder or below it stays. A terminal running a program (Claude Code, a server, an editor) is kept as it is, and the status bar says so. Where the shell has gone with `cd` is known on the Mac and on Linux; on Windows, where it started counts.
- **Several terminals:** a row of tabs along the panel's top, one per terminal, named after the program running in it (`fish`, `cargo`, `claude`). **Ctrl+Shift+`** or the `+` opens another, **Alt+PageDown** / **Alt+PageUp**, **Ctrl+1 … Ctrl+9** or a click switches, and the `×` closes one (so does `exit`).
- While the terminal has the keyboard, keys go to the shell (Ctrl+C, arrows, Tab …). The editor keeps only: Ctrl+`, the terminal keys above, the palette, go to file, find in files, zoom, Ctrl+Tab, Alt+1 … Alt+9, Ctrl+1 … Ctrl+9, Alt+A, Alt+S and quit. **Ctrl+Shift+V** pastes; files copied in the file manager are pasted as their paths, quoted where needed, and a picture as the path of a PNG file made of it. A file dropped elsewhere on the window while the terminal has the keyboard types its path there; a drop on the file tree is copied as above. On a Mac so does a picture dragged from a browser, or the thumbnail of a screenshot just taken: it is saved as a file first.
- **Links:** hold **Ctrl** (**Cmd** on a Mac) and the web address or file under the mouse is underlined; a click then opens it. A web address (`http://…`, `https://…`) opens in your browser. A file opens in a tab, at the place written after its name, if there is one: `src/main.rs:12:5` as compilers, tests and stack traces write it, `main.ts(12,5)`, Python's `"x.py", line 12`; **Alt+-** goes back to where you were. A path that does not say where it starts is looked for in the folder the shell is in, then in the folders above it up to the project's (a build started in a part of the project names its files from the project's folder); only a file that exists is a link. A link broken at the panel's edge into several rows is one link, unless the program drew the rows itself (a full-screen program does). A program that takes the mouse gets the click where there is no link. Links marked by a program with OSC 8 are followed too, for `http://`, `https://` and local `file://` targets; other URI schemes are ignored.
- **Tasks:** *Run Task…* in the command palette lists tasks from the opened folder's `.lighted/tasks.json`. Lighted reads each task's `label`, `command`, and optional `cwd` fields. Pick one to review its full command and working directory; press **Enter** there to run it in a new terminal tab. Task files are project code: lighted never runs one when a folder opens. Commands run with your normal shell permissions, so review them before starting. Commands must be on one line, and task working directories must stay inside the opened folder.

  ```jsonc
  [
    { "label": "Test", "command": "cargo test", "cwd": "." },
    { "label": "Build release", "command": "cargo build --release" }
  ]
  ```
- **Selecting:** drag over the terminal's text, double-click a word (or a path, `src/app/run.rs:42`), triple-click a row. It is copied when you release the mouse button (`terminal_copy_on_select`), and **Ctrl+Shift+C** copies it too. A key press, a click or scrolling ends the selection. An agent sees it too: `editor_state` and `lighted --context` include it, and **Alt+S** from the terminal sends it. Click into a document to type there again, into the panel to return.
- The mouse wheel scrolls back through earlier output; drag the panel's top edge to resize it. The panel closes when the shell exits.
- Colors (16, 256 and true color), bold, italic and full-screen programs (`vim`, `htop`, `less`) work. The wheel scrolls programs that take over the screen.
- **Clicks inside programs:** a program that asks for the mouse (htop, Neovim, lazygit, fzf, tmux …) gets the clicks, drags and releases of all three buttons, with Ctrl and Alt. **Shift+drag** still selects text over it, and so does a click while earlier output is scrolled back to.

## Word wrap

- **Alt+Z** turns word wrap off and on for all documents (on by default; the choice is remembered, see *Settings*). With it off, long lines run on to the right: the view follows the cursor sideways, and **Shift+wheel** or a sideways trackpad swipe scrolls. Markdown previews always wrap.

## Markdown preview

- **Ctrl+Shift+V** in a Markdown file opens its preview (in an SVG file, its picture: see *Pictures*) in a tab of its own, next to the file's; again closes it and returns to the file. The preview follows the source as you type. To see both at once, move the preview to the pane on the right (**Alt+Shift+Right**; a new pane, if there is none).
- Headings, bold and italic, links, inline code, lists and task lists, block quotes, rules, tables (aligned in columns) and code blocks, which are highlighted like files of their language.
- The preview is read-only, but its text can be selected, copied and searched.
- Not shown: images (their alt text stands in), and HTML, which appears as written.

## Pictures, PDFs and other files

- A picture (PNG, JPEG, GIF, WebP, BMP, ICO) opens in its tab, whole and never larger than it is; transparent parts show a checkerboard. A PDF shows its pages one under the other, as wide as the pane; the pages in view are drawn as you get to them.
- **+** and **-** zoom, **0** fits it to the pane again, **1** shows it at its actual size; **Ctrl+wheel** (**Cmd+wheel** on a Mac) zooms at the mouse. The wheel, the arrows, **Page Up/Down**, **Space**, **Home** and **End** scroll.
- The status bar says what it is, its size and the zoom (a PDF: the page in the middle of the pane, of how many).
- An SVG file is text, and opens as such: **Ctrl+Shift+V** shows its picture, which follows the text as you edit it (while the text has a mistake, the last picture stays, and the status bar says what is wrong).
- Any other file that is not text opens as a hex dump (its first MB): offsets, bytes, and the printable ones as characters. Read-only, and none of these is ever saved over its file.

## Git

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

## Menu bar

- **File** — New Tab / New Window / Open File… / Open Folder… / Open Recent Folder… / Go to File… / New File… / New Folder… / Rename… / Delete… / Save / Save As… / Save All / Close Tab / Open Settings File / Open Project Settings / Open Keymap File / Open Snippets File / Get Language Pack… / Run Task… / Quit (`Ctrl+Q`)
- **Git** — Source Control / Show Changes in File / Stage or Unstage File / Stage All Changes / Commit… / Switch Branch… / Go to Next Change / Go to Previous Change / Revert Change at Cursor / Blame Line
- **Edit** — Undo / Redo / Cut / Copy / Paste / Select All / Expand Selection / Shrink Selection / Select Next Occurrence / Add Cursor Above / Add Cursor Below / Toggle Line Comment / Quick Fix… / Rename Symbol… / Format Document / Format Selection / Find / Replace / Find in Files…
- **Go** — Go to File… / Go to Symbol in File… / Go to Symbol in Project… / Go to Definition / Go Back / Go to Matching Bracket / Find References / Problems… / Go to Next Problem / Go to Previous Problem / Show Hover / Show Signature / Next Tab / Previous Tab
- **View** — Toggle Sidebar / Zoom In (`Ctrl+=`) / Zoom Out (`Ctrl+-`) / Reset Zoom (`Ctrl+0`). Zoom scales the whole window — document, menus, tabs, file tree and status bar — in steps of 10%, from 50% to 300%. The zoom is remembered between sessions (see *Settings*).
- **Esc** — close an open menu
- **On a Mac** the menus are in the screen's menu bar, not in the window. In front is the **lighted** menu: About, Settings and the Keymap file, the system's Services and Hide, and Quit (which keeps unsaved changes, as Cmd+Q does). Behind is the **Window** menu: Minimize (Cmd+M), Zoom, Full Screen. The menus show the shortcuts with Cmd, and the function keys of commands that have no Cmd key (Fold F9, Unfold ⌥F9, Go to Definition F12 …); while the terminal has the keyboard, such a key still goes to the program in it. Those with only Ctrl or Option are left to the window, so that the terminal and typing keep them. The window keeps the Mac's own buttons, under a title bar that shows through to lighted's colors. The menus are also in the window, next to those buttons, and lighted draws the title; with `custom_title_bar = false` they are only in the menu bar and the strip is empty.
- **Title bar** — with `custom_title_bar = true`, the default, the menu bar is the window's title bar: the window's buttons at its ends where the desktop puts them (on GNOME, as its button layout says), the window's title in the middle and the version before the buttons. Drag its empty part to move the window, double-click it to maximize or restore, right-click it for the window menu; the window's edges and corners resize it. Without the system's title bar there is no window shadow either: a thin border frames the window instead. On GNOME, which leaves title bars to the apps, nothing native is lost; on KDE and other desktops that draw a proper title bar of their own, `custom_title_bar = false` brings theirs back. **On Windows**: the buttons are as wide as the system's, and Windows keeps the window's shadow, border and rounded corners, so lighted draws no border of its own. Snap Layouts, shown when the mouse rests on the system's maximize button, are not offered; dragging the bar to a screen edge still snaps the window.

## Coding agents (MCP)

a coding agent such as Claude Code can see what the editor knows that the files on disk do not. That is what you are looking at (the active file, the cursor and the selected text), changes you have not saved, and the language servers' answers. `lighted --mcp` is the [MCP](https://modelcontextprotocol.io) server the agent starts. It passes the agent's questions to the running lighted that has the agent's project open: the window whose folder holds the agent's current directory, or else one with a file of it open. For Claude Code:

```sh
claude mcp add --scope user lighted -- lighted --mcp
```

(`--scope user` makes it available in every project: which window it talks to follows from the directory Claude Code runs in.)

The MCP tools are deliberately editor-specific. Coding agents already read, search and write files; lighted adds the state they cannot get from disk (unsaved buffers, the active selection and language-server answers), reviewable edits, and commands run in the visible terminal with your permission. It does not duplicate general filesystem tools. On stdio, an in-progress call can be cancelled with MCP's `notifications/cancelled`; lighted drops its wait and asks the language server to stop the matching request. A tool action already underway in lighted, such as a terminal command, may continue after cancellation.

- No tool changes any text without you. `propose_change` shows a change to one or more files as a diff, in a review tab per file (`Proposed: name`): **Alt+Enter** accepts it, **Esc** rejects it, **Alt+R** rejects it with a reason you type (the agent is told why), and closing its tabs rejects it too (the Git menu and the palette have both as well). An accepted change goes into the open document as one undo step, which is saved if it had no unsaved changes, and stays unsaved among yours if it had; a file that is not open is written. The review tab follows the file: edit it, or let something change it on disk, and the diff shows the change applied to the text as it is now. If an edit no longer fits, the tab keeps what it showed, the status line says why, nothing can be accepted, and the proposal can only be rejected. The agent learns your decision from `proposal_status`. `rename_symbol`, `format_document` and `apply_code_action` (one of those `code_actions` lists) have the language server work out the change, and propose it the same way (`format_document` on a JSON, YAML or TOML file is lighted's own formatting); `signature_help` gives the signature of the call at a place. `ask_user` asks you a question in the window: it waits in the status bar ("Agent asks (**Alt+A**): …") without taking the keyboard, and Alt+A or a click there opens it in the palette, where you pick one of the answers offered or type your own; Esc leaves it for later. `run_in_terminal` runs a command in the integrated terminal, where you see it, once you allow it: it asks like `ask_user` ("Run `…` in the terminal?"), and you can allow it, allow every command until lighted closes, or refuse (a typed answer refuses, as the reason). The question shows the whole command: one of more than 1000 characters, or with control characters in it, is not asked about at all, and in a window too small to show it whole it can only be refused. It runs in a terminal of its own, the `agent:` tab, so that a program in yours (an agent itself, say) does not stand in its way; that tab shows when the command starts, unless you are typing in another terminal (then its tab is marked ●). It runs only on an empty prompt there (not while a program runs or you have typed something), and the agent gets its output and exit status. `show_in_editor` opens a file at a place or selects a range, for when you ask the agent to show you something (Alt+- goes back); the others only read. `editor_state` gives the project folder, the active document with its cursor, selection and the lines in view, the panes, and every open document with whether it has unsaved changes. `read_buffer` gives a document's text as the editor holds it. `diagnostics`, `hover`, `definition`, `references`, `document_symbols` and `workspace_symbols` ask the language servers lighted runs. `terminal_output` gives the last lines of the terminal showing in the panel, scrollback included.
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

## File tree shortcuts

- **Ctrl+B** — toggle the file-tree sidebar (or click the small tree at the left end of the status bar; the branch next to it shows the source-control list, and **>_** at the right end, before the branch name, the terminal)
- **↑/↓**, **PageUp/PageDown**, **Home/End** — move through the tree (while the sidebar is focused); **→** opens a directory, **←** closes it or moves to the enclosing directory
- **Mouse wheel** over the tree scrolls it; **drag its right edge** to change its width
- **Enter** — open the selected entry (on a Mac it renames it, as in the Finder: there **Cmd+↓** opens); **→** opens a file too
- **Esc** — return control to the editor (clicking in the document also works)
- **F2** — rename the selected file or folder; **Delete** or **Backspace** (on a Mac also **Cmd+Backspace**) — delete it
- **New File…**, **New Folder…**, **Rename…** and **Delete…** are in the File menu and the palette too. They act on the tree's selected entry while the tree has the keyboard, else on the active document's file. A new file goes in the selected folder (or the selected file's, or the document's) and opens in a tab.
- The name is typed in the palette, relative to that folder: `a/b.rs` creates the folders on the way, and a name ending in `/` is a folder. Renaming starts from the old name, with the part before the extension selected, so typing replaces it (Ctrl+A, or Cmd+A, selects all of it); a name with a `/` in it moves the file. Nothing is created or renamed over something that is there, or out of the folder (`..`).
- Deleting asks first (Enter deletes, Esc keeps it), then moves the file or folder to the system's trash, from where it can be put back. Tabs of deleted files close, unless they have unsaved changes: those stay, and saving brings the file back.
- Open documents follow a rename, also of a folder they are in: the tab, the language server and the highlighting go by the new name.


## Languages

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

Language servers are not bundled. When a file's server is not installed, the status bar says so, tinted, each time such a file becomes the active one — "Python needs pyright-langserver: npm install -g pyright" — and a click on it copies the command. The commands: `rustup component add rust-analyzer`, `npm install -g pyright`, `npm install -g typescript-language-server typescript@6` (the server does not work with TypeScript 7), `go install golang.org/x/tools/gopls@latest`, and for clangd on a Mac `xcode-select --install`, on Linux the distribution's `clangd` package. Once it is installed, lighted starts it when its window comes back to the front, or a file of that language is opened. A server that is installed and fails to start says why instead, with the last line it wrote to its error output — "C#: csharp-ls exited at start: You must install .NET to run this application." That one, on Windows, means lighted was started before .NET's `DOTNET_ROOT` was set: start it again.

### Language packs

A language lighted does not know can be added as a *language pack*: **Get Language Pack…** in the command palette (or the File menu) lists those there are, and downloads the one you pick. Nothing else has to be installed, and files that are open get their colors at once. Picked again, a pack is updated; the list says which are installed, and which have a newer version.

| Pack | Languages |
|---|---|
| Swift | Swift |
| Java | Java, Gradle, `.properties` |
| C# | C#, its project files |
| Zig | Zig |
| Svelte | Svelte |
| Vue | Vue |
| Astro | Astro |

- The packs are Zed's language extensions, their grammars compiled already, and come from [lighted's repository](https://github.com/bml303/lighted/releases/tag/language-packs). lighted asks for the list when you run the command, and at no other time. `$LIGHTED_PACKS_URL` names another place to get them from.
- They are put in `~/.config/lighted/languages/` (on Windows `%APPDATA%\lighted\languages\`), a folder each, laid out as Zed's extensions are. To remove one, delete its folder. Other windows read them when they start.

For an extension that is not in the list, a script makes the pack on your machine:

```sh
scripts/language-pack.sh elixir
```

- It takes the names of extensions at [github.com/zed-extensions](https://github.com/zed-extensions), the URL of any other's repository, or a folder. The same command again updates a pack.
- It fetches the extension and builds the grammars it names, for all the languages the extension has. None of the extension's own code is run.
- Unlike the command, it needs git and [tree-sitter's command-line tool](https://github.com/tree-sitter/tree-sitter/tree/master/crates/cli) (`npm install -g tree-sitter-cli`); without that, it runs it through `npx`. The first time, the tool downloads a compiler: about 300 MB, 1 GB unpacked, kept in your cache folder (`~/.cache/tree-sitter` on Linux), from where it can be deleted afterwards.
- The script is in the [repository](https://github.com/bml303/lighted/blob/main/scripts/language-pack.sh), and in the downloads for Linux (`share/lighted/`) and the Mac (`lighted.app/Contents/Resources/scripts/`). On Windows it runs in Git Bash (not tested yet).

A pack can also be put together by hand:

```
~/.config/lighted/languages/java/
  grammars/java.wasm           the tree-sitter grammar, compiled to WASM
  languages/java/
    config.toml                name, grammar, path_suffixes, line_comments or block_comment
    highlights.scm             what is colored how
    injections.scm             the parts written in other languages (optional)
```

- The grammar's file is named as `grammar` in `config.toml` says (C#: `c_sharp.wasm`). It is built with `tree-sitter build --wasm`, or comes with the releases of the grammar's repository. A language whose grammar is missing is left out, and the status bar says so.

About packs:

- A pack gives a language its colors, its comment marks (Ctrl+/) and its name in Markdown code blocks and snippets.
- Language servers are not part of a pack. For these languages lighted knows the usual one, and starts it if it is on the `PATH`; for others, name one in the settings (below).

  | Pack | Language server | Installed with |
  |---|---|---|
  | `java` | `jdtls` | Eclipse JDT Language Server (it needs a recent Java itself); on a Mac `brew install jdtls` |
  | `csharp` | `csharp-ls` | `dotnet tool install --global csharp-ls` |
  | `zig` | `zls` | the [release](https://github.com/zigtools/zls/releases) for your Zig: see below |
  | `swift` | `sourcekit-lsp` | comes with Swift: on a Mac with Xcode or `xcode-select --install`, elsewhere with the toolchain from swift.org |
  | `svelte` | `svelteserver --stdio` | `npm install -g svelte-language-server` |
  | `vue` | `vue-language-server --stdio` | `npm install -g @vue/language-server typescript-language-server typescript@6` |
  | `astro` | `astro-ls --stdio` | `npm install -g @astrojs/language-server typescript@6` |

- `zls` has to fit your Zig: `zig version` says which one you have, and the `zls` of the same version (for Zig 0.17.1, 0.17.1) is the one to take. Download the archive for your system from its [releases](https://github.com/zigtools/zls/releases), and put the `zls` in it (`zls.exe` on Windows) in a folder on your `PATH`, such as `~/.local/bin` on Linux. After an update of Zig to another 0.x, update `zls` too.

- Vue's and Astro's servers use the project's TypeScript, or if it has none (or version 7, which they cannot use), the one installed with them. For Vue, lighted runs TypeScript's server beside Vue's own. Astro's formats only in a project that has `prettier` and `prettier-plugin-astro`.

- A pack for a language lighted knows takes its place, and keeps the built-in language server.

### Language servers of your choice

The table `[servers]` in the settings says which language server runs for a language: the program and its arguments.

```toml
[servers]
python = ["pylsp"]                           # another than the usual one
bash = ["bash-language-server", "start"]     # one where lighted has none
go = []                                      # none
```

- The language is named as in the tables here, in lowercase, by its file extension, or as its language pack's folder is (`java`, `csharp`). JavaScript, TypeScript and TSX (`tsx`) are languages of their own, and so are C and C++ (`cpp`).
- Saving the settings applies it: a server that is no longer wanted is stopped, and the new one gets the documents that are open.
- As everything after `[servers]` belongs to it, the table goes at the end of the file. A single line `servers.go = []` does the same, and can stand among the other settings.
- A server is started for the project a file is in: for the languages in the tables, the nearest folder above the file with the language's project file (`Cargo.toml`, `pom.xml`, …), for others the nearest with a `.git`; failing that, the file's own folder.

## Themes

- lighted reads Zed's theme files (JSON): from its own `~/.config/lighted/themes/*.json` and straight from `~/.local/share/zed/extensions/{installed,work}/*/themes/*.json`. A file holds a family of variants (Dark, Light, …): a theme is asked for by a variant's name, by part of a file's name (its first variant) or by part of a variant's name, in that order of preference — the `editor.background`/`foreground`, the `syntax` scope table, and the diagnostic/VCS colors all drive the UI (text, chrome, gutter, underlines, sidebar).
- Which theme is used: the `theme` setting (see *Settings*) → `$LIGHTED_THEME` (a file path or a name) → the built-in palette (theme files found are only used when named). Try one with `LIGHTED_THEME=zedokai-darkest-machine lighted`.

## Compatibility

From 1.0 on, an update within 1.x does not break what you have set up, or what an agent's setup relies on. Until then (0.x) any of it may still change, and [CHANGELOG.md](CHANGELOG.md) says when it does.

**Kept through 1.x:**

- **Settings** (`settings.toml`): every key keeps its name, its meaning and the values it takes. New keys may come. A key that is renamed keeps working under its old name, with a notice, as `settings.json` became `settings.toml` in 0.7.6; a key no longer needed is still accepted.
- **The keymap** (`keymap.json`): its format, and the command names listed under *Key bindings* (`goto-bracket`, `expand-selection` …). New commands may come, and a renamed one keeps its old name too. The default bindings may change; a binding in your keymap file always wins.
- **Snippets** (`snippets.json`): VS Code's format, as far as lighted reads it now.
- **Where these files are**: the config folder (`$XDG_CONFIG_HOME/lighted` or `~/.config/lighted`; on Windows `%APPDATA%\lighted`), and the environment variables that point elsewhere: `LIGHTED_SETTINGS`, `LIGHTED_KEYMAP`, `LIGHTED_SNIPPETS`, `LIGHTED_SESSION`, `LIGHTED_BACKUP`, `LIGHTED_THEME`.
- **The command line**: `lighted`, `lighted FILE…`, `lighted FILE:LINE[:COL]`, `lighted FOLDER`, `--`, `--help`, `--version`, `--new-window`, `--mcp` and `--context`. What `--help` and `--context` print may be worded differently: people and agents read it, not programs.
- **The MCP tools**: `editor_state`, `read_buffer`, `diagnostics`, `hover`, `definition`, `references`, `document_symbols`, `workspace_symbols`, `signature_help`, `terminal_output`, `show_in_editor`, `propose_change`, `proposal_status`, `rename_symbol`, `format_document`, `code_actions`, `apply_code_action`, `ask_user`, `user_answer`, `run_in_terminal` and `command_status` keep their names and their parameters. New tools and new optional parameters may come. An answer keeps saying what it says, and may say more, or say it in other words: answers are written for an agent to read, not for a program to parse. A tool that has to change otherwise comes as a new tool, beside the old one.
- **Zed's themes and `highlights.scm` queries**: what lighted reads of them now it keeps reading. Nothing is promised about what Zed adds to its formats.

**Not promised:**

- The session (`session.json`, `sessions/`) and the backups (`backup/`): they are lighted's own. When their format changes, lighted moves over what is there, as 0.11.2 did with the session.
- The look of the window, the default key bindings, and the wording of what lighted says.
- **Alt+S**, sending a selection to the agent through a Claude Code channel: an experiment, as channels are in Claude Code. `LIGHTED_LSP_LOG`, which is for debugging.
