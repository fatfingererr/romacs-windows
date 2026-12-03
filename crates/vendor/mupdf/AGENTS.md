# crates/vendor/mupdf
The `mupdf` crate 0.8.0 (mupdf-rs), with one binding added; `ROMACS.md`
lists what changed and why.

## Boundary
- Its one user is `crates/romacs-documents`, the document engine.
- Changes stay small and are listed in `ROMACS.md`, one each, with the
  reason; MuPDF's C stays in `mupdf-sys` from crates.io.

## Tests
- `cargo test --offline -p romacs-documents` exercises every binding the
  engine uses.
