//! `romacs-mail`: built-in mail indexer, search engine, and NDJSON service for Romacs.
#![forbid(unsafe_code)]

pub mod allowlist;
pub mod client;
pub mod db;
pub mod maildir;
pub mod mime;
pub mod model;
pub mod net;
pub mod proto;
pub mod query;
pub mod server;
pub mod sync;
