//! L1's export sentinel (P0A-9, P0A-10), one fixture for every exporter's
//! test: text made at run time, never in a literal, left held only by L1's
//! first-store images, in both shapes a segment keeps it. A symbol's
//! before-image keeps the string once in `l1-sentinel-held` alive; a
//! string's before-image keeps a copy of `l1-sentinel-text`'s first bytes.
//! A collection after the forms shows that the images alone hold it: the
//! embedder's `Vm::collect_garbage`, since `garbage-collect` is a boundary
//! (L1b §3) and would end the segment, dropping the images.

/// The forms, evaluated in order and then collected after, that leave the
/// sentinel so, L1 on.
pub const SETUP: [&str; 4] = [
    "(setq l1-sentinel-held (make-string 40 ?Q) l1-sentinel-text (make-string 40 ?Q))",
    "(romacs--l1 t t)",
    "(setq l1-sentinel-held nil)",
    "(dotimes (i 40) (aset l1-sentinel-text i ?x))",
];

/// Whether BYTES hold a copy of the sentinel.
pub fn holds(bytes: &[u8]) -> bool {
    bytes.windows(40).any(|w| w.iter().all(|&b| b == b'Q'))
}
