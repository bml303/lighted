# cosmic-text 0.19.0, patched for lighted

This is cosmic-text 0.19.0 as published on crates.io (MIT or Apache-2.0,
see the licence files), used through `[patch.crates-io]` in lighted's
`Cargo.toml`. Only `src/`, the manifest, the licences, README and
changelog are kept; the upstream tests, benches, fonts and screenshots
are left out, and so are their `[[test]]` and `[[bench]]` entries in
`Cargo.toml`.

## What differs from upstream

Shaping looked at every attribute span of a line for every word in it
(`shape.rs`: the ASCII fast path of `ShapeWord::build`, and the
decoration spans of `ShapeSpan::build`), which made a long line with
many spans quadratic: a 1 MB JSON line with 108,000 highlight spans took
11.7 s to shape, against 0.5 s with none. `AttrsList::spans_overlapping`
(`attrs.rs`) returns only the spans that overlap a range, from the
`RangeMap`, and those three loops use it. The result is the same, since
they skipped the other spans anyway; with the patch the line takes
0.5 s.

Typing in such a line shaped all of it again for each key, 530 ms a
keystroke in that 1 MB line. lighted turns on the `shape-run-cache`
feature, so that words shaped before are reused, and these changes made
the rest of shaping a line quicker (48 ms then):

- `ShapeLine::build` (`shape.rs`): a line with no character from U+0590 on
  (where the right-to-left scripts start) and no paragraph separator is
  one left-to-right run, so the bidirectional algorithm, 27 ms on that
  line, is not run for it.
- `ShapeSpan::build` (`shape.rs`): whether a break between two punctuation
  characters would split a ligature (`keeps_together`, which shapes the
  pair) is asked once for each pair and attributes in a line, rather than
  at every such break: in JSON that is nearly every word.
- `ShapeRunCache::len` and `is_empty` (`shape_run_cache.rs`), so lighted
  can tell when to trim the cache.

`BufferLine::layout_opt_mut` (`buffer_line.rs`) gives a line's laid-out
glyphs to change, as `layout_opt` gives them to read. lighted's terminal
moves each glyph onto its cell with it: a character from a fallback font
(`❯` is not in Fira Code) is as wide as that font says, and would push
the rest of its row off the grid the cursor and the cells' colors are
drawn on.

Drop this folder, and the `[patch.crates-io]` entry, once a release of
cosmic-text has these changes.
