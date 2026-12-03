//! Agent harnesses' own logs read as a chat's transcript: its end first,
//! the rest a page at a time as the chat asks, never the whole file.
//!
//! Romacs keeps no copy of a transcript.  A session's harness log is the
//! truth, read by one small adapter per harness, in the log's own order:
//! what the user saw stream.  This crate selects the lines a page shows and
//! marks where the conversation was rewound; what each line says stays the
//! harness's Lisp adapter's to read (`romacs-agent-claude-history--events`).
//!
//! What is not read yet is a hole, named by a `u64` token: the chat shows a
//! line for it, and fills it from either side (`Transcript::fill`).

mod claude;
mod lines;
mod page;

pub use page::{Budget, Direction, Error, Item, Line, Log, Page, Transcript};
