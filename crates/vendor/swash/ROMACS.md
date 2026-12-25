# swash 0.2.10, as Romacs carries it

This directory is the `swash` crate (Apache-2.0 OR MIT) as crates.io
publishes version 0.2.10: its `src/`, `Cargo.toml`, `LICENSE-APACHE` and
`LICENSE-MIT`, without the README. Every file is the published one but
`src/scale/hinting_cache.rs`. The workspace's `[patch.crates-io]` points
`swash` here; `exclude` keeps it out of the workspace. Its dependencies
(`skrifa`, `zeno`, `yazi`) still come from crates.io.

## Why it exists

swash hints every TrueType face with one fixed mode: skrifa's interpreter
in smooth LCD mode with backward compatibility, which, as FreeType's v40
interpreter does, drops the instructions' horizontal moves. A few old CJK
faces, the ones FreeType calls tricky (`FT_FACE_FLAG_TRICKY`: DFKai-SB,
MingLiU and the other DynaLab faces), build their strokes from small
components that only those moves put in place. Unhinted or hinted that way,
their characters draw as scattered pieces: on an English Windows, Romacs's
fallback chose DFKai-SB for han, and every Chinese character was wrong (G4
finding F1). FreeType gives such a face its native hinter without backward
compatibility, and skrifa documents the same for a face whose
`OutlineGlyphCollection::require_interpreter` is true: the interpreter
engine with the mono target.

## Changes

- `src/scale/hinting_cache.rs`: `hinting_options` takes the interpreter in
  mono mode for a face that requires it, and the published mode for every
  other face, when a hinting instance is made or reconfigured. Nothing else
  changes: an ordinary face is hinted exactly as before.

## Updating

When the workspace moves to a later swash, compare its hinting cache with
this one: if it gives tricky faces the interpreter itself, drop this copy
and the patch entry; otherwise copy the new release here and apply the
change again.
