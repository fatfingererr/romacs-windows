//! Spell checking for Romacs, in process: hunspell dictionaries read by
//! spellbook, the words of a text and the rules that skip code-like ones,
//! each text's marks across its edits, and the one thread that checks.
//! It holds no Lisp value and knows no buffer: the VM hands it strings
//! with character offsets and paints the ranges it gives back.

#![forbid(unsafe_code)]

pub mod check;
pub mod dict;
pub mod marks;
pub mod service;
pub mod words;
