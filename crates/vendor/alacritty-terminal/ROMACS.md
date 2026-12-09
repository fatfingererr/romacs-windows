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
