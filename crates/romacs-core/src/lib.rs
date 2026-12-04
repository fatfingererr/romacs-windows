//! The editor core: the seam a swappable Lisp client runs behind, and pure
//! editor modules split out of `romacs-vm`.
//!
//! `romacs-core` never depends on `romacs-vm`. Editor objects cross the
//! seam as ids; a client keeps its own Lisp values.

#![forbid(unsafe_code)]

pub mod bidi;
pub mod claims;
pub mod seam;

pub use seam::{BufferId, Busy, Core, Lisp, Step, Turn, TurnId, Wait, Woke};
