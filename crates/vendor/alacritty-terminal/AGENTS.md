# crates/vendor/alacritty-terminal

Alacritty owns terminal grid mutation and reflow. The Romacs helper reads
that grid for publication.

## Contracts

- A row stamp moves with its cells. A write changes the revision, and
  recycling a row changes its identity. Equal cells can have distinct
  identities.
- Upstream `Row` equality and recordings describe cells. A row stamp is
  runtime data and does not enter the serialized upstream grid.
- Keep the vendoring pin and changes in `crates/vendor/alacritty-terminal/ROMACS.md`.

## Tests

- `crates/romacs-vm-gui/tests/terminal_grid.rs` tests row identity through
  the grid operations used by the helper.
