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
