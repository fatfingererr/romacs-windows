//! `romacs-mail`: built-in mail indexer, search engine, and NDJSON service for Romacs.
#![forbid(unsafe_code)]

pub mod client;
pub mod db;
pub mod maildir;
pub mod mime;
pub mod model;
pub mod net;
pub mod proto;
pub mod query;
pub mod server;
pub mod spam;
pub mod sync;
pub mod warm;
