# crates/romacs-display-runtime
The render thread receives immutable frame snapshots and owns presentation.

## Contracts
- Take time from the frame via a FrameSample, EventTime or FutureDeadline.
  Put `// CLOCK: reason` directly above a necessary raw clock read such as
  `Instant::now()` or `.elapsed()`.

## Tests
- `cargo test --profile gate --locked --offline -p romacs-display-runtime --lib time_discipline_test`
  checks raw clock reads and stale annotations.
- For changes to `crates/romacs-display-runtime/src/thread_comm/input_delivery.rs`, see `lean/AGENTS.md` at
  the repository root for the model and optional `input_oracle` comparison.

## Traps
- On Windows a top-level window owned by a thread that reads no messages
  hangs every switch of input language: wgpu's OpenGL instance made one, so
  `crates/romacs-renderer-wgpu/src/gpu_policy.rs` leaves OpenGL out there.
