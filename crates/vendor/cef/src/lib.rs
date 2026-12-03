#![doc = include_str!("../README.md")]

pub mod args;
pub mod rc;
pub mod string;
pub mod window_info;
pub mod wrapper;

#[rustfmt::skip]
mod bindings;
pub use bindings::*;

pub use rc::Rc as _;

pub use cef_dll_sys as sys;

#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
compile_error!("Romacs carries the CEF bindings for x86-64 Linux only");

pub const SEEK_SET: i32 = 0;
pub const SEEK_CUR: i32 = 1;
pub const SEEK_END: i32 = 2;
