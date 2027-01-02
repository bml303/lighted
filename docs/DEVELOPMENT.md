# Developing lighted

How lighted is built, released and laid out, and the decisions behind it. For using lighted, see the [README](../README.md) and the [guide](GUIDE.md); for what is planned, [MILESTONES.md](../MILESTONES.md).

## Building

```sh
cargo run                  # offers the folders opened before, each with its tabs
cargo run -- path/to/file  # opens a file
cargo run -- path/to/dir   # opens a folder in the file tree, with its tabs
```

For a build to keep, `cargo build --release` makes `target/release/lighted` (optimized, stripped; it needs nothing beside it). Building takes Rust 1.100 or newer, a C compiler (for the tree-sitter grammars) and CMake (wasmtime's build runs it, for its C headers; on a Mac it is not there by itself: `brew install cmake`).

On a Mac, to build the app yourself: `cargo build --release && scripts/package-macos.sh` writes the zip to `target/dist/`.

On Windows, to build them yourself: `cargo build --release` and then `scripts\package-windows.ps1` writes both to `target\dist\` (the MSI needs WiX 5: `dotnet tool install --global wix --version 5.0.2`).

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

Every pull request is checked by CI (`.github/workflows/ci.yml`) on x86_64 and aarch64 Linux, on macOS (Apple Silicon) and on Windows (x64 and ARM64): `cargo fmt --check`, `cargo clippy --all-targets` with warnings as errors (without and with the feature `self-test`), `cargo test`, and a release build. On `main`, after a merge, it also runs the stress tests on x86_64 Linux, in release (`src/stress.rs`: `cargo test --release stress:: -- --ignored --test-threads=1`): one-line JSON and JavaScript of a megabyte, 300 000 lines, a line of emoji, right-to-left and combining characters, brackets nested 5 000 deep, and bytes of every kind for decoding. They check that opening, typing, searching, formatting and undoing such text finishes, and that twice the text takes not much more than twice as long, a ratio rather than a time limit.

### Tests of the whole app

Most tests are of one module. Where two features meet, which is where most bugs were found (see the milestone *Stabilizing* in `MILESTONES.md`), a test uses the whole app as it is used: the scenarios in `src/app/scenarios.rs`, which drive it through the trait `Drive` (`src/app/drive.rs`). In `cargo test` that is a `TestApp` (`src/app/testkit.rs`): lighted started on a folder of the test's own (`lighted FOLDER`), with all of the app but the window. Its window state is made without one and draws into a picture, with the same code as for the window. The test presses keys, clicks, and checks what the documents, the window state and the files hold afterwards:

```rust
let mut t = D::open(&[("notes.txt", "one\n")]);   // D: Drive
t.open_file("notes.txt");
t.type_text("zero ");
t.press("primary-w");            // primary: Cmd on a Mac, Ctrl elsewhere
assert!(t.asking());             // whether to save the changes
t.press("primary-n");            // a shortcut does not answer
assert!(t.asking());
```

- A scenario is named in the list `scenarios!` at the top of the file, which makes a test of it and a step of the self-test (below). It reaches into the app only through `with`, `state` and `active`, which take a closure: in the self-test the app is in another thread.
- The test is the event loop: `press`, `type_text`, `click` and `click_tree` hand the app what the window would, then `settle` does what the loop does after it (what other threads woke the app for, what follows a batch of events, a frame drawn if one was asked for). `wait_until` waits for what a thread does: git's answer, a file changed on the disk.
- A key is a `KeyPress` (`src/key.rs`), which the window's events are turned into: winit's `KeyEvent` cannot be made outside winit.
- Nothing of the user's is touched: the home, config and runtime folders are a sandbox of the test's (`platform::sandbox`), where settings, sessions, backups and the MCP socket go; lighted's own variables (`LIGHTED_SETTINGS`, …) are not read there. The clipboard is the test's own, and a file dialog answers what the test said it would (`answer_dialog`), else the test fails. Since the sandbox is the process's, apps of tests run one at a time.
- No language server is started for a scenario, whatever the machine has. One that needs a server gets the scenarios' own (`with_server`): `src/app/toy_server.rs`, a thread that speaks the protocol and knows a little Rust, with the same answers everywhere. It works them out from the text as lighted told it, so an edit reported wrong makes them wrong. How a real server is started is not tested by scenarios.
- On a Mac a test's app has no menu bar: AppKit makes menus on the main thread only, and tests run on others. So the keys the menu bar takes before the window (`app::mac_menu`) go to the window in a test, and the menu bar's part is not tested.
- Drawing needs a graphics adapter, but a software one does: on Linux Mesa's lavapipe (`mesa-vulkan-drivers`, which CI installs), on Windows WARP; `WGPU_BACKEND` and `WGPU_ADAPTER_NAME` choose another.
- A bug that is fixed gets a test that fails without the fix: undo the fix, and see it fail.

### The self-test: in a window, with you

```sh
cargo run --features self-test -- --self-test
```

runs the same scenarios in real windows: with the platform's event loop, graphics driver and window system, which `cargo test` goes without. It is started by hand, on each platform, before a release say. Windows open and close by themselves (a new app in a new window for each scenario); the last step is yours: a word typed on your keyboard, and a look at the window. Without an answer it is skipped after a minute and a half. Closing a window ends the test.

How it went is printed and written to `lighted-self-test.txt` in the temporary folder: the system and graphics adapter, each scenario, and the commands that no scenario ran. The exit status is 0 if nothing failed. A scenario that fails, or panics while a frame is drawn, does not end the others.

- The feature `self-test` is not in released builds, so what is tested is a build of the same code, not the released file.
- As in `cargo test`, lighted's own files go to a sandbox, and file dialogs answer what the scenario said. The clipboard is the system's here: a scenario that copies replaces what you copied.
- Keys and clicks of scenarios are made after winit's, and on a Mac do not go through the menu bar. Only the last step tests that the system's arrive. Native dialogs are not tested.
- `src/app/selftest.rs`: the scenarios run on a thread (`script`) and send what they do to the event loop's handler (`Stage`). A step that needs a person goes there, like `your_keyboard_and_your_eyes`, with `person_confirms` for a question.

## Making a release

Every release has a version of its own in `Cargo.toml`, with a section in `CHANGELOG.md` and a line in the metainfo (a test says so if one is missing). A tag on `main` that is that version — `git tag vX.Y.Z && git push origin vX.Y.Z` — makes the release: `.github/workflows/release.yml` builds both Linux architectures and packs them with `scripts/package.sh`, builds `lighted.app` with `scripts/package-macos.sh`, and publishes them with that section as the notes.

The Mac's app is signed with a Developer ID and notarized when the repository has these secrets (Settings → Secrets and variables → Actions); without them it is signed ad hoc:
- `MACOS_CERTIFICATE` — the *Developer ID Application* certificate with its private key, exported from Keychain Access as a `.p12`, in base64 (`base64 -i certificate.p12 | pbcopy`), and `MACOS_CERTIFICATE_PASSWORD`, the password it was exported with;
- `NOTARY_APPLE_ID` (the Apple ID's email), `NOTARY_TEAM_ID` (the team's ten-character ID, on developer.apple.com under Membership) and `NOTARY_PASSWORD` (an app-specific password, made at account.apple.com).

To sign and notarize on your own Mac instead, store the password in the keychain once (`xcrun notarytool store-credentials lighted-notary --apple-id … --team-id …`) and run `MACOS_SIGN_IDENTITY="Developer ID Application: …" NOTARY_PROFILE=lighted-notary scripts/package-macos.sh`.

The app's icon, `assets/macos/lighted.icns`, is made from the SVG icon by `scripts/macos-icon.sh` (with `rsvg-convert`, from Homebrew's `librsvg`); run it again when the SVG changes.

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

## Layout

- `assets/desktop/` — the launcher (`.desktop`), the icon (SVG) and the AppStream description, all named by the app id.
- `assets/fonts/` — Fira Code (regular and bold; SIL Open Font License 1.1, see `LICENSE-FiraCode.txt` there), compiled into the binary: the font of documents, the terminal and the menus, whatever fonts the system has, or if it has none. Italics are slanted from the regular face. With it Nerd Fonts' Symbols Nerd Font Mono (MIT, its icons under the licences `LICENSE-SymbolsNerdFont.txt` lists): the icons prompts, `eza` and status lines draw with, found whatever the font, so the terminal shows them with no Nerd Font installed.
- `src/cli.rs` — the command line: options, files, `file:line:column`.
- `src/json_format.rs` — lighted's own formatting of JSON: re-indents it, copying strings, numbers and comments as they are.
- `src/links.rs` — links in a line of a terminal's output: web addresses, and files with the place after their names (`src/main.rs:12:5`). Pure functions; `src/app/links.rs` asks the disk.
- `src/linediff.rs` — a line diff (Myers'), for showing a proposed change against a document that may not be saved.
- `src/mcp/` — the MCP interface: `socket.rs` (the socket each window answers on), `bridge.rs` (`lighted --mcp`, the server an agent starts, and how it picks the window), `context.rs` (`lighted --context`, the editor's state for a prompt hook), `tools.rs` (the tools as the agent is told about them), `position.rs` (columns in characters, bytes and UTF-16 units).
- `src/terminal.rs` — the integrated terminal: a shell on a pseudo-terminal (`portable-pty`), its screen (`vt100` interprets the escape sequences), the answers to what programs ask the terminal (what kind it is, where the cursor is — fish waits for the first), and the xterm encoding of key presses.
- `src/markdown.rs` — Markdown laid out as styled lines of text, for the preview (`pulldown-cmark` parses).
- `src/media.rs` — files that are not text: pictures decoded (`image`), PDFs looked into (`hayro`), SVGs drawn (`resvg`), other bytes as a hex dump.
- `src/main.rs` — entry point: loads the document and theme, starts the event loop.
- `src/key.rs` — `KeyPress`, a key pressed or let go of as lighted reads it: made from winit's `KeyEvent`, and by tests.
- `src/app/` — the `Application`: owns the open documents and the window, and reacts to events.
  - `mod.rs` — the struct and the winit event-loop glue (window events, redraw, exit); what the loop does is in methods of their own (`start`, `woken`, `after_events`, `on_window_event`), which tests call in its place.
  - `scenarios.rs`, `drive.rs`, `testkit.rs`, `toy_server.rs`, `selftest.rs` — tests of the whole app, without a window and in one (see *Tests of the whole app* and *The self-test* above).
  - `input.rs` — routes key presses and clicks to the menu, tabs, sidebar, find bar or document; `run_command` executes a `Command`.
  - `tabs.rs` — opening, switching and closing documents; the file tree's root.
  - `files.rs` — saving and the native Open / Save As dialogs.
  - `guard.rs` — status-bar notices and the unsaved-changes prompt.
  - `wayland_drop.rs` — files dropped on the window under Wayland, which winit does not report: a thread with its own event queue on winit's connection, also bringing the drag's pointer position.
  - `into_tree.rs` — files and folders copied into the file tree by a drop or Ctrl+V, with the drop's folder and overwrite confirmation.
  - `mac_drop.rs` — pictures dropped on the window on a Mac that are not files yet (from a browser, a screenshot's thumbnail), which winit does not take: a view over winit's that draws nothing.
  - `edit.rs` — clipboard, undo/redo, select all, word deletion, layout-based motions.
  - `session.rs` — remembering what is open (on quit, and every half minute), the window's size and the terminal, and bringing it all back at the next start; the documents without a file come back with it, from backups of their own (`backups.rs`).
  - `search.rs` — find bar keys and the replace commands.
  - `completion.rs` — when to ask the language server for completions, and inserting the chosen one.
  - `navigate.rs` — hover (asked for once the mouse rests on a name), go to definition and the way back.
  - `format.rs` — formatting through the language server, on request and on save, of the document or the selection; JSON by `json_format.rs`, YAML and TOML by the pretty_yaml and taplo crates.
  - `outline.rs` — go to symbol, in the file and in the project.
  - `hints.rs` — asking the language servers for inlay hints.
  - `problems.rs` — the list of the project's problems, and stepping through the active file's.
  - `symbols.rs` — find references, rename, quick fixes, and the signature of the call being typed.
  - `terminal.rs` — starting shells, a tab for each (and the agents'), showing the panel, and sending keys to it.
  - `links.rs` — printed and OSC 8 links in the terminal: the one under the mouse underlined while Ctrl (Cmd) is held, and opened by a click. OSC 8 targets are limited to HTTP(S) and existing local files.
  - `tasks.rs` — tasks from the opened folder's `.lighted/tasks.json`, bounded and reviewed before starting in a dedicated terminal.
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
  - `render.rs` — the per-frame render (text areas, rectangles, the render pass), into the window's surface or, in tests, a picture (`Target`).
  - `window.rs` — `AppWindow`, the window, or none: what is asked of it without one is answered as a plain window would.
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
- `src/web_servers.rs` — what the servers of Vue and Astro need to start: where TypeScript is, and for Vue two servers behind one client. The test with the real ones, if they are on the PATH: `cargo test vues_and_astros -- --ignored`.
- `src/project.rs` — the project's file list (`git ls-files`, or a directory walk), fuzzy ranking of paths for the file finder, and the project-wide text search.
- `src/find.rs` — find in file: smart-case matching and next/previous selection (pure functions).
- `src/line_input.rs` — a one-line input with a cursor and a selection: what is typed in the palette.
- `src/stress.rs` — stress tests on unusual and large text (see CI above); generated data, no files.
- `src/snippet.rs` — the snippet syntax (`$1`, `${1:text}`, `$0`), read into text and stops.
- `src/git.rs` — git integration via CLI: repo root lookup, `status --porcelain` parsing, `diff --unified=0` hunk parsing for the gutter, and whole-file diffs for the diff tabs.
- `src/language.rs` — the language registry: for each language its file extensions, tree-sitter grammar, highlighting query and language server.
- `src/language_pack.rs` — language packs: languages read from the config folder at startup, in the layout of Zed's extensions, with grammars in WASM (`tests/packs/` has one for the tests).
- `src/pack_source.rs`, `src/app/packs.rs` — Get Language Pack…: the packs published, listed in the palette, downloaded and put in place. `scripts/language-packs.txt` says which there are, each at a commit of its extension; changed on main, `.github/workflows/language-packs.yml` builds them (`scripts/build-language-packs.sh`), tries them with lighted and publishes them as the files of the release `language-packs`. Try some before: `scripts/build-language-packs.sh OUT`, then `python3 -m http.server -d OUT` and `LIGHTED_PACKS_URL=http://localhost:8000 cargo run`.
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

The languages, their files and their servers are listed in [the guide](GUIDE.md#languages).

Adding a language is one entry in `LANGUAGES` plus its grammar crate; or, without code, a language pack ([the guide](GUIDE.md#language-packs)), whose languages are found before the built-in ones. A pack's grammar is compiled by wasmtime when the first file needs it (some 10 to 60 ms in a release build, Swift's 140) and then shared; each parser that uses one has a WASM store of its own (`language_pack::set_language`). Embedded languages are highlighted too: `<script>` and `<style>` in HTML, and in Markdown the fenced code blocks (by the language named after the fence), HTML blocks, front matter, and the inline markup (emphasis, links, code spans). The host language's injection query (the `injections` field of its entry) finds these parts; each is parsed by its own language's grammar as a layer over the main syntax tree, and kept up to date incrementally like it. Embedding goes one level deep.
- Query *captures* (`@comment`, `@string`, `@keyword`, …) are resolved against the active theme's `syntax` scope table, so Zed themes apply to highlighting with zero extra mapping.
- **Incremental:** the highlighter keeps the syntax tree and every line's spans. After an edit the old tree is told what moved (`Tree::edit`), the parser reuses everything the edit did not touch, and the query is re-run only over the edited lines plus the ranges tree-sitter reports as structurally changed (`changed_ranges`). An opening `/*` still re-colors the rest of the file, as it must. The parser and the query's text predicates read the editor's lines directly; the document is never joined into one string.
- Spans are per line and become that line's cosmic-text `AttrsList` in `view/style.rs`.

**Theming** (`theme.rs`, Phase 4a):
- Where themes are found and how one is chosen: [the guide](GUIDE.md#themes).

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
- `LIGHTED_LOSE_DEVICE=10` destroys the graphics device ten seconds after the window is made, to try what a lost device does (a driver reset, a remote session): the window stops drawing and its title says so, and saving and quitting still work.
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

## Notes

- `glyphon` is pulled from **git `main`** because the last *published* crate targets an older `wgpu` than the examples. If you need reproducibility, pin a revision in `Cargo.toml`.
- The cursor and selection use a **batched vertex buffer** approach: one buffer update per frame, one draw call for all rectangles. This scales better than per-rect uniform buffers.
- This is a **spike, not a framework** — it's meant to be read, understood, and extended. Every stage is commented with what it does and why.
