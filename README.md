# lighted

A native, GPU-rendered editor in Rust — the "how hard is it to build a Zed clone?" experiment, made real.

**Phase 3a is done:** syntax highlighting via tree-sitter. The editor core (Phase 2) — text buffer, cursor movement, selection, keyboard input — is in place, and now `.rs` files render with colors.

## The stack

| Concern            | Crate                          | Role |
|--------------------|--------------------------------|------|
| Window + input     | `winit`                        | OS window, events |
| GPU abstraction    | `wgpu`                         | Vulkan / Metal / DX12 |
| Text → pixels      | `glyphon`                      | cosmic-text + wgpu middleware |
| Shaping & layout   | `cosmic-text` (via glyphon)    | glyphs, runs, font fallback, cursor motion |
| Syntax trees       | `tree-sitter` + `tree-sitter-rust` | parse the doc for highlighting |
| Rasterization      | `swash` (via glyphon)          | glyph bitmaps |
| Glyph atlas        | `etagere` (via glyphon)        | packs glyphs into a texture |
| Cursor + selection | batched wgpu vertex buffer     | solid rectangles (non-text geometry) |

`glyphon` does the heavy lifting (shape → rasterize → atlas → one instanced draw
call). The cursor and selection highlights are drawn with a dedicated pipeline
that takes a vertex buffer of rectangles. Syntax colors ride along with the
text: tree-sitter emits colored byte-range spans, which become cosmic-text
`Attrs` applied through `set_rich_text` — no extra render passes.

## Run it

```sh
cargo run                  # shows a welcome message
cargo run -- path/to/file  # opens a file
```

**Keyboard controls:**
- **Type** to insert text
- **Arrow keys** to move the cursor
- **Shift + arrows** to extend the selection
- **Home/End** to jump to line start/end
- **PageUp/PageDown** to move by viewport
- **Enter** to insert a newline
- **Backspace/Delete** to delete

A window opens with the text rendered in a monospace font on a dark background. The cursor is a white bar; selections are highlighted in translucent blue. Open a `.rs` file to see tree-sitter syntax highlighting (keywords, strings, comments, numbers, types).

## Layout

- `src/main.rs` — window, wgpu surface, event loop, render loop, keyboard handling, rectangle pipeline.
- `src/editor.rs` — editor state: text buffer (Vec<String>), cursor (cosmic-text `Cursor`), selection anchor, editing operations.
- `src/highlight.rs` — tree-sitter syntax highlighting: parses the doc, emits colored byte-range spans.

### Architecture

**Editor model** (`editor.rs`):
- Source of truth: `lines: Vec<String>` (one entry per line, no newline separators).
- Cursor/anchor: cosmic-text `Cursor { line, index }` where `index` is a byte offset within the line.
- Editing operations: insert text, insert newline, backspace, forward delete, delete selection (handles multi-line splices).

**Syntax highlighting** (`highlight.rs`):
- `Highlighter` holds a tree-sitter `Parser` + the grammar chosen by file extension.
- `highlight(text)` parses and walks the tree, emitting `Span { range, color }` for keywords, strings, comments, numbers, and types.
- Spans are turned into cosmic-text `Attrs` in `main.rs` and applied via `set_rich_text`.

**Rendering mirror** (`main.rs`):
- `text_buffer: glyphon::Buffer` — cosmic-text's shaping/layout buffer, synced from `Editor` via `set_rich_text()` (text + highlight spans).
- Cursor/selection rectangles computed each frame from `text_buffer.cursor_position()` and `LayoutRun::highlight()`.
- Batched vertex buffer: selection rects (behind text) + cursor rect (in front of text), drawn with alpha blending.

### Per-frame render loop

1. Update the glyphon viewport to the current surface size.
2. `prepare` — shape + rasterize any dirty glyphs into the atlas.
3. Compute cursor position and selection highlight rects from the text layout.
4. Build vertex buffer: selection rects + cursor rect.
5. Acquire a swapchain image.
6. One render pass: **clear → draw rects (selections + cursor) → draw text (glyphon)**.
7. Submit + present.

## What's next (the roadmap ahead)

Phase 3 is delivered in sub-phases:

- ~~**Phase 3a — syntax highlighting**~~ ✅ done (tree-sitter, Rust grammar).
- **Phase 3b — tabs / multiple buffers.**
- **Phase 3c — file tree sidebar.**
- **Phase 3d — LSP** (diagnostics, completion, go-to-definition).
- **Phase 3e — git integration** (dirt markers, blame).
- **Phase 4 — ecosystem:** plugins (WASM), embedded terminal, and optionally real-time collaboration.

## Notes

- `glyphon` is pulled from **git `main`** because the last *published* crate targets an older `wgpu` than the examples. If you need reproducibility, pin a revision in `Cargo.toml`.
- The cursor and selection use a **batched vertex buffer** approach: one buffer update per frame, one draw call for all rectangles. This scales better than per-rect uniform buffers.
- This is a **spike, not a framework** — it's meant to be read, understood, and extended. Every stage is commented with what it does and why.
