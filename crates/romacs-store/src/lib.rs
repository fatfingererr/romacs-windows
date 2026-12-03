//! The buffer store: every buffer's text, text properties, markers,
//! overlays, narrowing, local variables and undo history, as Rust data.
//!
//! A [`Buffer`] value is a snapshot: cloning it is O(1), and edits to one
//! clone never show in another. A [`Store`] holds each buffer's head; Lisp
//! turns edit through [`Txn`]s that commit by rebasing their ops over what
//! the core did meanwhile (`ops` states the overlap rules). Lisp values
//! are opaque handles ([`Value`]), held and compared, never interpreted.

pub mod anchors;
mod apply;
pub mod buffer;
pub mod internal;
pub mod locals;
pub mod ops;
pub mod overlays;
pub mod plist;
pub mod props;
pub mod runs;
pub mod store;
pub mod text;
mod tree;
pub mod undo;
mod undo_apply;
pub mod view;

pub use anchors::{AnchorId, Bias};
pub use buffer::{Buffer, Error};
pub use ops::{Insert, Op, OverlayEdit, PropEdit, Rank};
pub use props::{Key, PropSet, Typed, Value};
pub use runs::Runs;
pub use store::{BufferId, Store, Txn};
pub use text::{Cursor, Piece, Text};
pub use undo::{Entry, UndoEdit};
