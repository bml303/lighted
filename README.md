# lighted

A **Phase 2** native, GPU-rendered editor in Rust — the "how hard is it to build a Zed clone?" experiment, made real.

Phase 2 adds a real editor core: text buffer, cursor movement, selection, keyboard input, and buffer↔screen coordinate mapping. The rendering pipeline stays the same; now it's driven by actual editing state.

## The stack

| Concern            | Crate                          | Role |
|--------------------|--------------------------------|------|
| Window + input     | `winit`                        | OS window, events |
| GPU abstraction    | `wgpu`                         | Vulkan / Metal / DX12 |
| Text → pixels      | `glyphon`                      | cosmic-text + wgpu middleware |
| Shaping & layout   | `cosmic-text` (via glyphon)    | glyphs, runs, font fallback, cursor motion |
| Rasterization      | `swash` (via glyphon)          | glyph bitmaps |
| Glyph atlas        | `etagere` (via glyphon)        | packs glyphs into a texture |
| Cursor + selection | batched wgpu vertex buffer     | solid rectangles (non-text geometry) |

`glyphon` does the heavy lifting (shape → rasterize → atlas → one instanced draw call). The cursor and selection highlights are drawn with a dedicated pipeline that takes a vertex buffer of rectangles — demonstrating how you'd render *anything* that isn't text (gutters, minimap, diagnostics, ...).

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

A window opens with the text rendered in a monospace font on a dark background. The cursor is a white bar; selections are highlighted in translucent blue.

## Layout

- `src/main.rs` — window, wgpu surface, event loop, render loop, keyboard handling, rectangle pipeline.
- `src/editor.rs` — editor state: text buffer (Vec<String>), cursor (cosmic-text `Cursor`), selection anchor, editing operations.

### Architecture

**Editor model** (`editor.rs`):
- Source of truth: `lines: Vec<String>` (one entry per line, no newline separators).
- Cursor/anchor: cosmic-text `Cursor { line, index }` where `index` is a byte offset within the line.
- Editing operations: insert text, insert newline, backspace, forward delete, delete selection (handles multi-line splices).

**Rendering mirror** (`main.rs`):
- `text_buffer: glyphon::Buffer` — cosmic-text's shaping/layout buffer, synced from `Editor` via `set_text()`.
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

- **Phase 3 — language & tooling:** tree-sitter syntax highlighting, LSP, file tree, tabs, git integration.
- **Phase 4 — ecosystem:** plugins (WASM), embedded terminal, and optionally real-time collaboration.

## Notes

- `glyphon` is pulled from **git `main`** because the last *published* crate targets an older `wgpu` than the examples. If you need reproducibility, pin a revision in `Cargo.toml`.
- The cursor and selection use a **batched vertex buffer** approach: one buffer update per frame, one draw call for all rectangles. This scales better than per-rect uniform buffers.
- This is a **spike, not a framework** — it's meant to be read, understood, and extended. Every stage is commented with what it does and why.
