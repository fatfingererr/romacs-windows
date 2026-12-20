//! Terminal helper process, Protocol v4 wire framing, incremental row
//! projection, and the GUI session's `TerminalHost` implementation.

mod commands;
pub mod helper;
pub mod osc;
#[cfg(windows)]
mod pipes_windows;
mod projection;
pub mod proto;
mod publication;
mod rows;
pub mod service;
mod sideband;
pub mod wire_sideband;
