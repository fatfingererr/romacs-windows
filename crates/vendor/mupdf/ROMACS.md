# mupdf 0.8.0, as Romacs carries it

This directory is the `mupdf` crate (mupdf-rs, AGPL-3.0) as crates.io
publishes version 0.8.0: its `src/`, `Cargo.toml` and `LICENSE`, without
the README, examples and tests. The `[[example]]` and `[[test]]` tables
are dropped with them. `mupdf-sys` (MuPDF's C sources) still comes from
crates.io. The workspace's `[patch.crates-io]` points `mupdf` here;
`exclude` keeps it out of the workspace.

## Why it exists

MuPDF's PDF page lookup (`pdf_lookup_page_obj`) first maps every page of
the page tree, reading every page object, the first time any page is
looked up on a document handle. In a large book whose page objects lie
across the whole file, that is one disk seek per page: a 250 MB, 901-page
book on a cold spinning disk took 18 to 75 s before its first page drew,
on each worker's handle. MuPDF has the switch (`pdf_set_page_tree_cache`),
and the published crate does not expose it.

## Changes

- `src/pdf/document.rs`: `PdfDocument::set_page_tree_cache`, calling
  `pdf_set_page_tree_cache`. `crates/romacs-documents` turns the map off on
  every handle it opens, and back on for whole-document work.
