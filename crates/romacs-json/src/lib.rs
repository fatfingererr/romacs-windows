//! JSON scanning over borrowed bytes, shared by consumers with different
//! value representations. Neither the scan nor the compact copy needs an
//! evaluator, so the host can retain JSON without building Lisp values.

#![forbid(unsafe_code)]

pub mod scanner;

pub mod compact;
