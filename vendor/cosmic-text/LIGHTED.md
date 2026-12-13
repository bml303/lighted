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

Drop this folder, and the `[patch.crates-io]` entry, once a release of
cosmic-text has the change.
