//! The browser helper's parts that need no libcef, so they build and test
//! anywhere: its argument contract ([`args`]), the ABI it checks for
//! ([`abi`]), its control channel ([`control`]), the CDP messages it frames
//! ([`cdp`]) and its viewport arithmetic ([`view`]). The binary
//! (`src/bin/romacs-browser`) is what links libcef and drives it.

pub mod abi;
pub mod args;
pub mod cdp;
pub mod control;
pub mod view;
