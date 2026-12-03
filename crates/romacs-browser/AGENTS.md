# crates/romacs-browser
The browser helper: the one process that loads libcef. A session starts it
staged beside the user's CEF, drives its pages over one control socket, and
Chromium runs it again as each subprocess.

## Boundary
- Romacs ships no CEF; the helper loads the user's system libcef. Nothing
  else in the workspace links it, and the library and tests name no libcef
  symbol: only the binary links, against the build's stub.
- The records are `crates/romacs-browser-proto`'s; staging is its `stage`.
- The bindings are `crates/vendor/cef` and `crates/vendor/cef-dll-sys`.
- No GPU code: a framed helper's Wayland endpoint
  (`crates/romacs-browser/src/display.rs`) advertises the render node and
  formats the session's `Display` names.

## Contracts
- `romacs-browser --control-fd N --profile DIR` and one of `--headless`,
  `--frames-fd M`; anything else is CEF's. Exits:
  `romacs_browser_proto::exit`. Stderr lines start `profile-locked:`,
  `init-failed:`, `display-missing:` (a framed helper's first request was
  no `Display`), `display-failed:`, or `frames-closed:`.
- The first libcef call in every process is `cef_api_hash(15100, 0)`.
- A reply over a record's size is sent as a failed call saying so.
- A page's pending state is pushed before each of its events, and changed
  state at most once per loop turn. Requests wait in one queue: a start
  (not `chrome-error:`) serves the oldest, a failure the one of its URL
  else the oldest, a fragment move the oldest of its URL; each end echoes
  that serial. An error page ends as its failed load; a replaced
  request's abort ends nothing. With none waiting, the state before the
  end says loading ended.
- A framed page paints at most 120 a second; each paint waits 50 ms at
  most for its ack, else is dropped. A frame socket that fails is closed
  for good. At exit a framed helper prints `frames: sent= acked= dropped=`.

## Tests
- `cargo test --offline -p romacs-browser`: the library's units, and the
  helper run staged (`crates/romacs-browser/tests/helper.rs`). Without
  `/usr/lib/cef`, a GPU Vulkan samples DMA-BUFs on, or an Xvfb
  (`ROMACS_TEST_XVFB`), a test that needs it prints `skipped:`.

## Traps
- libcef must come before libc in the binary's needed list (`ffi.rs`'s
  `#[link]`): its `close` finds libc's through `dlsym(RTLD_NEXT)`.
- No CEF call while the UI thread's state is borrowed (`state::with`): CEF
  calls handlers back from inside its calls.
- Copying the helper while another thread forks can make its exec fail
  with ETXTBSY: stage and spawn under one lock.
- `PR_SET_PDEATHSIG` fires when the spawning thread ends: spawn the helper
  from a thread that lives as long as the session.
- Chromium drops input to a document it has not painted: a page's keys,
  text and pointer wait in `state.rs` from a main-frame load start to its paint.
- A script's `.focus()` raises no `OnVirtualKeyboardRequested`; the render
  process's `OnFocusedNodeChanged` (`render.rs`) reports every focus.
- Chromium on Ozone Wayland waits forever without `wl_compositor` and a
  `wl_output` whose `done` came, and paints nothing without DMA-BUF feedback.

## Decisions
- 2026-12-03: headless is `--ozone-platform=headless --use-angle=swiftshader`;
  without the second the GPU process fails on a missing X display, retried.
- 2026-12-03: popups are refused until they can be pages of their own; a
  popup widget's paint is not sent, and said once on stderr.
- 2026-12-03: `WAYLAND_DISPLAY` is set before any thread runs: it alone
  points Chromium at the endpoint. `DISPLAY` and the session bus stay.
