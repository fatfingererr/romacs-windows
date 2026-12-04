//! Agent harnesses' own logs read as a chat's transcript: its end first,
//! the rest a page at a time as the chat asks, never the whole file.
//!
//! Romacs keeps no copy of a transcript.  A session's harness log is the
//! truth, read by one small adapter per harness, in the log's own order:
//! what the user saw stream.  This crate selects the lines a page shows and
//! the seams between them; what each line says stays the harness's Lisp
//! adapter's to read (`romacs-agent-claude-history--events`).
//!
//! A seam is neutral: `SeamKind::Earlier` says only that a line does not go
//! on from the conversation line before it (it continues from an earlier
//! point, or from one the log does not hold), never what the user did;
//! `SeamKind::Summarized` stands for a compaction's boundary.
//!
//! What is not read yet is a hole, named by a `u64` token: the chat shows a
//! line for it, and fills it from either side (`Transcript::fill`).  No fill
//! reads past its budget's cap (`Budget::cap`).  A record longer than
//! `Transcript::LARGE`, whatever the budget, is framed across fills and
//! shown, if at all, as one `Item::Large` row.  The caller places every
//! item by its offset: a seam a later fill decides may sit below rows an
//! earlier page gave.

mod claude;
mod lines;
mod page;
pub mod rows;
pub mod transcripts;

pub use page::{Budget, Direction, Error, Item, Large, Line, Log, Page, Seam, SeamKind, Transcript};
