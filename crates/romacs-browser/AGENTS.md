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
- Without `--headless` Chromium takes the session's display; until a
  private one exists, sessions pass `--headless`.

## Contracts
- `romacs-browser --control-fd N --profile DIR [--headless]`; anything else
  is CEF's. Exits: `romacs_browser_proto::exit`. A locked profile's stderr
  line starts `profile-locked:`, other refusals `init-failed:`.
- The first libcef call in every process is `cef_api_hash(15100, 0)`.
- A reply over a record's size is sent as a failed call saying so.
- A page's pending state is pushed before each of its events, and changed
  state at most once per loop turn.

## Tests
- `cargo test --offline -p romacs-browser`: the library's units, and the
  helper run staged (`crates/romacs-browser/tests/helper.rs`). Without
  `/usr/lib/cef` the page and profile tests print `skipped:`.

## Traps
- libcef must come before libc in the binary's needed list (`ffi.rs`'s
  `#[link]`): its `close` finds libc's through `dlsym(RTLD_NEXT)`.
- No CEF call while the UI thread's state is borrowed (`state::with`): CEF
  calls handlers back from inside its calls.
- Copying the helper while another thread forks can make its exec fail
  with ETXTBSY: stage and spawn under one lock.
- `PR_SET_PDEATHSIG` fires when the spawning thread ends: spawn the helper
  from a thread that lives as long as the session.

## Decisions
- 2026-12-03: headless is `--ozone-platform=headless --use-angle=swiftshader`;
  without the second the GPU process fails on a missing X display, retried.
- 2026-12-03: popups are refused until they can be pages of their own.
