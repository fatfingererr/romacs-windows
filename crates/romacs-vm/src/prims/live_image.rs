//! Live images (lane live-image): the live VM copied at idle and written as
//! an image a worker adopts in place of the world (`world::save`). Not in
//! GNU. The policy, when a pass is asked for and which image a zygote
//! adopts, is Lisp's (lisp/vm/live-image.el).
use super::*;
use std::os::unix::ffi::OsStrExt;

/// KEY, 64 hexadecimal digits, as bytes.
fn key_of(cx: &Leaf<'_>, key: Value) -> std::result::Result<[u8; 32], Fault> {
    let text = cx.string_view(key)?;
    let hex = text.bytes();
    let mut bytes = [0u8; 32];
    if hex.len() != 64 { return Err(Fault::Wrong("stringp", key)); }
    for (at, byte) in bytes.iter_mut().enumerate() {
        let pair = std::str::from_utf8(&hex[2 * at..2 * at + 2]).map_err(|_| Fault::Wrong("stringp", key))?;
        *byte = u8::from_str_radix(pair, 16).map_err(|_| Fault::Wrong("stringp", key))?;
    }
    Ok(bytes)
}

// Ask for a live image of this session in DIR, derived from the world whose
// key is WORLD-KEY (64 hexadecimal digits, as `isolate-world' holds it):
// the command loop's next idle starts its pass. t.
defsubr! { name = "romacs--live-image-start", gnu = "romacs:live-image", effect = Global,
fn live_image_start(cx, dir: Value, world_key: Value) {
    let dir = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&cx.file_name_bytes(dir)?));
    let world = key_of(cx, world_key)?;
    cx.live_image_start(dir, world);
    Ok(Value::TRUE)
}}

// The live images' state: a plist of :asked and :running (t or nil),
// :abandoned (how many passes ended without an image), :why (why the last
// did, or nil) and :last, the last image written: a plist of its :file,
// :at, :generation, :key, :bytes and :pass, the pass's :steps, :slowest
// (the slowest steps' CPU microseconds and where each began and ended),
// :copy-us, :p50-us, :p99-us, :max-us, their CPU time's :cpu-p50-us,
// :cpu-p99-us and :cpu-max-us, :elapsed-ms, :arena-used, :arena-held,
// :shared, :tombstones and :tombstone-bytes (the free table entries the
// image keeps) and :write-ms.
defsubr! { name = "romacs--live-image-state", gnu = "romacs:live-image", effect = Reads,
fn live_image_state(cx) {
    cx.live_image_state()
}}

// The symbols written since the write generation GENERATION ended, the
// generation of a live image (its :generation): their values, functions or
// properties may differ from the image's. Not those EXCLUDE lists.
defsubr! { name = "romacs--live-image-written", gnu = "romacs:live-image", effect = Reads,
fn live_image_written(cx, generation: Value; optional exclude: Value) {
    let generation = generation.integer_value().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| Fault::Wrong("natnump", generation))?;
    cx.live_image_written(generation, exclude)
}}

// What a spawn from the session's last live image must carry, past the
// variables EXCLUDE lists: (written SYMBOL...), the symbols written since
// the image, whose values and plists go to the child; or (stale SYMBOL
// WHY), the first whose function, buffer-localness or special declaration
// changed since (WHY: function, local or special), which no value can
// carry, so the spawn starts from the world. Nil without an image.
defsubr! { name = "romacs--live-image-delta", gnu = "romacs:live-image", effect = Reads,
fn live_image_delta(cx; optional exclude: Value) {
    cx.live_image_delta(exclude)
}}
