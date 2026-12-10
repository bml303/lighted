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

Beyond the original plan: git (markers, diffs, staging, commits, branches, blame), a Markdown preview, folding, sessions, and since 0.2 a bundled font, a command line, desktop integration and releases.

## Planned

| Milestone | What it includes | Rough effort |
|---|---|---|
| **MCP interface** | An AI coding agent sees what the editor knows: what you're looking at, unsaved changes, the language servers' answers | Read-only 2–3 sessions, the rest 2–3 more |
| **Plugin API** | Plugins as WASM components with a WIT interface of our own, as the README's plugin strategy decides | A design project; weeks rather than sessions |

- **MCP interface**: see the section below.
- **Plugin API**: Zed themes and highlight queries, which need no plugin code, are already read directly. What is left is plugins that run code.

## MCP interface

A running lighted that an AI coding agent such as Claude Code can talk to over the [Model Context Protocol](https://modelcontextprotocol.io). The agent can already read, search and write files itself, and the file watcher already reloads what it writes. So the interface offers only what the editor knows and the disk doesn't.

### What it offers, most useful first

1. **What you're looking at.** The active document, cursor position, selection, open tabs and panes. Then "fix this" or "why does this fail" needs no explanation of where *this* is.
2. **Unsaved changes.** Which documents are modified, and their buffer contents. Without that, the agent edits the disk copy of a file you're halfway through changing. The watcher then leaves your buffer alone, and the two versions split apart without either of you noticing.
3. **The language servers' answers.** Diagnostics, go-to-definition, references, hover types and document symbols, taken from the servers lighted already runs with a warm index. That is faster and more accurate than grepping, and needs no extra `cargo check`.
4. **Showing you things.** Open a file at a line, highlight a range, or open a proposed change as a diff for you to accept or reject.
5. **The integrated terminal's output**, read-only, so the agent can see the error you just ran into.

Left out on purpose: typing into buffers or driving the UI. Changes go to disk as files, the watcher reloads them, and an edit is easy to follow.

### Design

- Each running instance listens on a Unix socket under `$XDG_RUNTIME_DIR`, readable only by you (mode 0600).
- `lighted --mcp` is a small stdio MCP server that the agent starts. It connects to a running instance and passes requests through. With several instances open, it picks the one whose project root contains the agent's working directory (or else one whose folder is inside it, or else one with a file of it open). If no instance has the project open, a tool call says so and names the windows that are running.
- Requests are answered on the UI thread between frames, like the other events, so they see a consistent state. LSP answers are asynchronous anyway and come back through the existing request/response handling.

### Steps

1. **Read-only, items 1–3** (2–3 sessions): the socket, `lighted --mcp`, and tools for editor state, buffers and LSP queries. These carry no risk and settle the protocol. *Built in 0.3.0:* `editor_state`, `read_buffer`, `diagnostics`, `hover`, `definition`, `references`, `document_symbols`, `workspace_symbols`.
2. **Showing things, item 4** (1–2 sessions): open at a location, highlight, and a diff to accept or reject. That last part needs UI work. *Built in 0.3.0:* `show_in_editor`, which opens a file at a place or selects a range (the selection is the highlight). *Still to do:* the diff to accept or reject.
3. **Terminal output, item 5** (1 session). *Built in 0.3.0:* `terminal_output`.
