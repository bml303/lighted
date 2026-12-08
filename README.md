# zedlite

A **Phase 1 spike** toward a native, GPU-rendered code editor in Rust — the
"how hard is it to build a Zed clone?" experiment, made real.

Phase 1 proves the rendering pipeline end to end: it opens a window, loads a
file (or shows a welcome message), and draws the text on the GPU using the same
building blocks a Zed-class editor uses.

## The stack

| Concern            | Crate                          | Role |
|--------------------|--------------------------------|------|
| Window + input     | `winit`                        | OS window, events |
| GPU abstraction    | `wgpu`                         | Vulkan / Metal / DX12 |
| Text → pixels      | `glyphon`                      | cosmic-text + wgpu middleware |
| Shaping & layout   | `cosmic-text` (via glyphon)    | glyphs, runs, font fallback |
| Rasterization      | `swash` (via glyphon)          | glyph bitmaps |
| Glyph atlas        | `etagere` (via glyphon)        | packs glyphs into a texture |
| The cursor         | tiny hand-written `wgpu` pipeline | a solid rectangle (non-text geometry) |

`glyphon` does the heavy lifting (shape → rasterize → atlas → one instanced draw
call). The cursor is drawn separately to show how you'd render *anything* that
isn't text (selections, gutters, minimap, ...).

## Run it

```sh
cargo run                  # shows a welcome message
cargo run -- path/to/file  # opens a file
```

A window opens with the text rendered in a monospace font on a dark background,
plus a thin cursor bar at the top-left. Resize the window — the text re-flows.

## Layout

- `src/main.rs` — window, wgpu surface, event loop, render loop, cursor pipeline.
- `src/editor.rs` — editor state (the text + a placeholder cursor). Phase 2 grows
  this into a real document model.

### Per-frame render loop

1. Update the glyphon viewport to the current surface size.
2. `prepare` — shape + rasterize any dirty glyphs into the atlas.
3. Acquire a swapchain image.
4. One render pass: **clear → draw text (glyphon) → draw cursor (solid-rect pipeline)**.
5. Submit + present.

## What's intentionally stubbed (the roadmap ahead)

- **Phase 2 — editor core:** rope-backed text buffer, real cursor movement &
  selection, buffer↔screen coordinate mapping, keyboard input, scrolling and
  viewport culling.
- **Phase 3 — language & tooling:** tree-sitter syntax highlighting, LSP, file
  tree, tabs, git integration.
- **Phase 4 — ecosystem:** plugins (WASM), embedded terminal, and optionally
  real-time collaboration.

## Notes

- `glyphon` is pulled from **git `main`** because the last *published* crate
  targets an older `wgpu` than the examples. If you need reproducibility, pin a
  revision in `Cargo.toml`.
- This is a **spike, not a framework** — it's meant to be read, understood, and
  extended. Every stage is commented with what it does and why.
