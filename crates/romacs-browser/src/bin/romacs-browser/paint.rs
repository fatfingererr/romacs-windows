//! A framed page's accelerated paints, on their way to the frame socket.
//!
//! CEF lends each paint's DMA-BUF planes for the callback's length: the
//! helper sends duplicates of their descriptors beside the paint (the
//! kernel duplicates them as they cross), waits for the display's ack or
//! the bound, and returns, leaving CEF's descriptors open and CEF's.

use std::os::fd::BorrowedFd;
use std::sync::Once;

use cef::{AcceleratedPaintInfo, sys::cef_color_type_t};
use romacs_browser::frames::Outcome;
use romacs_browser_proto::frame;

use crate::state;

/// DRM's ARGB8888 and ABGR8888, as CEF's BGRA and RGBA name them in memory
/// order.
const AR24: u32 = u32::from_le_bytes(*b"AR24");
const AB24: u32 = u32::from_le_bytes(*b"AB24");

/// Send PAGE's paint INFO, if the helper has a frame socket.
pub fn send(page: u64, info: &AcceleratedPaintInfo) {
    let Some((paint, fds)) = describe(page, info) else { return };
    let outcome = state::with(|helper| helper.frames.as_mut().map(|frames| frames.paint(paint, &fds))).flatten();
    if let Some(Outcome::Closed(reason)) = outcome {
        eprintln!("frames-closed: {reason}; later paints are dropped");
    }
}

/// INFO as a paint of PAGE and its planes' descriptors, borrowed from CEF
/// for as long as INFO is; `None` for a paint that names no plane, or a
/// format with no DRM fourcc.
fn describe(page: u64, info: &AcceleratedPaintInfo) -> Option<(frame::Paint, Vec<BorrowedFd<'_>>)> {
    let count = usize::try_from(info.plane_count).ok().filter(|count| (1..=frame::MAX_PLANES).contains(count))?;
    let format = match *info.format.as_ref() {
        cef_color_type_t::CEF_COLOR_TYPE_BGRA_8888 => AR24,
        cef_color_type_t::CEF_COLOR_TYPE_RGBA_8888 => AB24,
        _ => return None,
    };
    let (width, height) = (u32::try_from(info.extra.coded_size.width).ok()?, u32::try_from(info.extra.coded_size.height).ok()?);
    let planes = &info.planes[..count];
    if planes.iter().any(|plane| plane.fd < 0) {
        return None;
    }
    // SAFETY: UNSAFE(CEF lends raw descriptors, whose lifetime no crate can know)
    // CEF keeps them open until the callback that lent INFO returns, and
    // the borrows live no longer than INFO.
    let fds = planes.iter().map(|plane| unsafe { BorrowedFd::borrow_raw(plane.fd) }).collect();
    let planes = planes.iter().map(|plane| frame::Plane { stride: plane.stride, offset: plane.offset, size: plane.size }).collect();
    Some((frame::Paint { page, seq: 0, width, height, format, modifier: info.modifier, planes }, fds))
}

/// Say once that a popup widget, such as a `<select>`'s open list, is not
/// drawn: it is a second paint the frame socket has no place for yet.
pub fn popup() {
    static SAID: Once = Once::new();
    SAID.call_once(|| eprintln!("romacs-browser: a popup widget (such as an open <select> list) is not drawn: popups are not yet sent"));
}
