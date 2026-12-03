# cef 151.0.0+151.3.11, as Romacs carries it

From crates.io (`tauri-apps/cef-rs`, Apache-2.0 OR MIT): safe Rust types
and the `wrap_*!` macros over `crates/vendor/cef-dll-sys`. The browser
helper (`crates/romacs-browser`) is its one user.

## What was kept

`src/lib.rs`, `args.rs`, `rc.rs`, `string.rs`, `window_info.rs`,
`wrapper/`, the x86-64 Linux bindings
(`src/bindings/x86_64_unknown_linux_gnu.rs`) and `README.md`.
The published crate carries no licence text; its manifest, kept, names
Apache-2.0 OR MIT.

## Changes

- Only the `sandbox` feature is left, on by default as upstream's: it picks
  `wrapper::message_router`'s path, and no longer forwards to
  `cef-dll-sys`, which has no features. `build-util` is no longer a default. `accelerated_osr` (wgpu, ash, the texture
  importers in `osr_texture_import/`), `build-util` (cargo_metadata, clap,
  the `bundle-cef-app` binary, `build_util/`), `dox` and `linux-x11` are
  gone, and so are the macOS modules (`application_mac`, `library_loader`,
  `sandbox`).
- The bindings of the other seven targets are gone; another target is a
  `compile_error!`. The tests, which need a CEF (`src/string.rs`'s and the
  bindings module's), are gone.
- Cut to the API floor with `crates/vendor/cef-dll-sys`: `BrowserSettings`
  has no `ax_viewport_collapse`, and `ImplBrowserHost` no
  `set_ax_viewport_collapse`.
