# crates/vendor/swash
The `swash` crate 0.2.10, with tricky TrueType faces hinted as FreeType
hints them; `ROMACS.md` lists what changed and why.

## Boundary
- Its user is `crates/romacs-renderer-wgpu`, which rasterizes glyphs with
  it, through `crates/romacs-layout`'s fonts.
- Changes stay small and are listed in `ROMACS.md`, one each, with the
  reason. Every other file stays as crates.io publishes it.

## Tests
- `cargo test --offline -p romacs-renderer-wgpu` draws DFKai-SB, a tricky
  face, through the patched cache where the system has it (Windows's
  kaiu.ttf, or the file `ROMACS_TEST_TRICKY_FONT` names); elsewhere the
  test says it was skipped.
