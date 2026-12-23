# Alacritty terminal backend

The library sources are from Alacritty revision
`29dc55375da817d53540f4caefbe708703c57b07`, under Apache-2.0. The
manifest names the same dependencies and packages the library independently.
Alacritty's large reference recordings remain at the upstream revision.

Romacs follows row identity when it publishes a terminal buffer. The grid
carries identity with the row, and a row's cell revision changes on a
mutable access. In-place erase keeps the identity. Scroll-created and
reactivated rows take fresh IDs. Storage swaps entire rows through safe Rust.
The rest of the upstream unsafe code is unchanged.

Width changes report old cell spans from the actual reflow operations,
including spans that move to a new row, and track hard line breaks separately
from cells. The terminal reports the primary
and alternate grids separately even when the primary grid is inactive.

The event loop takes an optional `PtyTap` (`EventLoop::set_tap`) that parses
each chunk of PTY output in place of `Processor::advance`. The helper's tap
advances the terminal up to the end of each sideband OSC it reads (7, 9, 99,
133, 7501, 7577), so a shell mark reads the cursor row the shell wrote it at.
A shell mark inside a synchronized update (mode 2026) ends the update
(`Processor::stop_sync`) before the cursor is read, so the bytes the processor
held back are on the grid; the rest of that update is shown unsynchronized.

The event loop counts the input bytes sent to it and not yet written to the
PTY (`EventLoop::set_unwritten`, `EventLoopSender::unwritten`); input dropped
for a screen that is gone leaves the count, and the count is zero once a
loop that ran ends: its receiver is dropped first, so no send's bytes stay
counted. (A loop that fails to register its PTY never ran.) On
Windows the helper hands input on to the loop only while no more than 2 MiB
of it is unwritten (`pace`, `crates/romacs-vm-gui/src/terminal/helper_windows.rs`).

On Windows (`src/tty/windows/`) a terminal's shell is on a pseudoconsole, and
these differ from upstream's. Their tests are
`crates/romacs-vm-gui/tests/terminal_console_windows.rs` and
`terminal_service_windows.rs`; what has none says so.

- `console.rs` is ours. `Session` is what the helper keeps of the shell once
  the event loop has the rest, as it keeps the pty's master and the shell's
  pidfd on Unix: it closes the console, ends the shell, and asks whether the
  shell runs anything, of a job that only counts. The console is closed once,
  on a thread of its own, as before Windows 11 24H2 that waits for the output
  to be read.
- Upstream tells the shell's end as it comes and reads once more. Ours closes
  the console then, reads on, and tells the end when the output has ended
  (`Pty::next_child_event`).
- A shell that ends before the event loop listens is told of all the same
  (`ChildExitWatcher::register`). Upstream's was never told.
- A read that stops with more to come asks to be called again
  (`UnblockedReader::try_read`). Upstream's left no waker, and the last of a
  burst waited for the next key.
- What fails while a terminal is made or resized is an error, or nothing, and
  no panic; what was made before it is closed. Our copies of the console's pipe
  ends are closed, or its end would never be read; so are the shell's handles,
  its process's after the wait on it is over. (No test makes Windows refuse the
  wait on a shell that runs.)
- A Ctrl-C reaches what the shell runs: a process started in a group of its own
  is deaf to it, and so is all it starts, until it says otherwise.
- A size past what a console can have is the largest.
- `conpty.dll` is not loaded by name, from wherever one may be: the calls are
  Windows's own. The environment is in the order Windows asks for. (Neither has
  a test: they are as the code reads.)
