//! `save-match-data` (subr.el) as the compiler makes it: the macro's
//! `(match-data)` copies each register of a buffer match into a new marker
//! and `(set-match-data SAVED t)` reads them back, so an edit in the body
//! moves them. Here a buffer match's registers are pinned in its text's
//! anchor tree (`AnchorTree::pin`), which every edit of that text moves as
//! it moves a left-biased marker: through the base and indirect buffers
//! sharing it, `set-buffer-multibyte` and a unibyte file insertion, which
//! carry the tree, and `buffer-swap-text`, which hands the tree, and the
//! pins, to the other buffer. Restoring reads them where they went and
//! leaves the registers as `set-match-data` would from those markers.
//! A string match's registers are kept as they are: no edit moves them.
//!
//! The record of a save holds no Lisp value: the compiled form keeps the
//! match buffer in a register of its own, a root, and passes it back.
use crate::{Result, Value, Vm, coordinates::{ByteOffset, CharOffset}, data::Object};
use std::sync::atomic::{AtomicU64, Ordering};

/// The next save's id, unique across VMs: an indirect buffer's text, and
/// so its pins, can be another mutator's too.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// What a save holds of the registers.
#[derive(Clone, Copy, PartialEq, Eq, romacs_snapshot::Snapshot)]
enum Held {
    /// No search had set the match data.
    Unset,
    /// A string's positions, kept as numbers.
    Numbers,
    /// A live buffer's, pinned in its text: the saved groups say which
    /// registers are set, the pins where they are.
    Pinned,
    /// A dead buffer's: its markers would point nowhere.
    Nowhere,
}

#[derive(Clone, Copy, romacs_snapshot::Snapshot)]
struct Saved {
    id: u64,
    held: Held,
    /// Its registers in `Saves::groups`, from START, LEN of them.
    start: usize,
    len: usize,
}

/// The saves whose bodies are running, innermost last.
#[derive(Default, romacs_snapshot::Snapshot)]
pub(crate) struct Saves {
    saved: Vec<Saved>,
    groups: Vec<Option<(usize, usize)>>,
    /// Pins taken back, reused from one restore to the next.
    taken: Vec<u32>,
}

impl Saves {
    /// The save ID, its registers moved to the end of `groups`, where the
    /// restore reads and then drops them; None when no save has that id.
    fn take(&mut self, id: u64) -> Option<Saved> {
        let at = self.saved.iter().rposition(|s| s.id == id)?;
        let saved = self.saved.remove(at);
        if at < self.saved.len() {
            let held: Vec<_> = self.groups.drain(saved.start..saved.start + saved.len).collect();
            for later in &mut self.saved[at..] { later.start -= saved.len; }
            self.groups.extend(held);
        }
        Some(Saved { start: self.groups.len() - saved.len, ..saved })
    }
}

impl Vm {
    /// `save-match-data` begins, BUFFER the match buffer: save the match
    /// data, and return the id the end passes back.
    pub(crate) fn match_data_save(&mut self, buffer: Value) -> Result<Value> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let regexp = &self.mutator.regexp;
        let len = regexp.groups.iter().rposition(Option::is_some).map_or(0, |at| at + 1);
        let held = if !regexp.succeeded {
            Held::Unset
        } else if buffer == Value::NIL {
            Held::Numbers
        } else if self.live_buffer_value(buffer) {
            Held::Pinned
        } else {
            Held::Nowhere
        };
        let len = if held == Held::Unset { 0 } else { len };
        let crate::mutator::Mutator { regexp, match_saves: saves, .. } = &mut self.mutator;
        let start = saves.groups.len();
        saves.groups.extend_from_slice(&regexp.groups[..len]);
        saves.saved.push(Saved { id, held, start, len });
        if held == Held::Pinned { self.pin_groups(buffer, id, start..start + len)?; }
        Value::integer(id as i64)
    }

    /// Pin under ID the saved registers at SAVED, one-based positions in
    /// BUFFER, clamped to the whole text as `set-marker` clamps them.
    fn pin_groups(&mut self, buffer: Value, id: u64, saved: std::ops::Range<usize>) -> Result<()> {
        for at in saved {
            let Some((start, end)) = self.mutator.match_saves.groups[at] else { continue };
            for position in [start, end] {
                let byte = self.match_byte(buffer, position)?;
                self.marker_anchors_mut(buffer)?.pin(id, byte);
            }
        }
        Ok(())
    }

    /// The byte offset in BUFFER of one-based position AT, clamped to 1..=Z.
    /// A register holds a signed position in its bits (`set-match-data`).
    fn match_byte(&self, buffer: Value, at: usize) -> Result<u32> {
        let clamped = |z: usize| (at as i64).clamp(1, z as i64 + 1) as usize - 1;
        let byte = match self.object(buffer)? {
            Object::Buffer(t) => t.byte_of_char(CharOffset(clamped(t.len_chars())))?.0,
            Object::ByteBuffer(b) => clamped(b.bytes.len()),
            _ => return Err("buffer required".into()),
        };
        u32::try_from(byte).map_err(|_| "buffer too large".into())
    }

    /// `save-match-data` ends: the match data the save SAVED (its id) held,
    /// back as `set-match-data` would set it from the saved list. BUFFER is
    /// the match buffer as the save found it.
    pub(crate) fn match_data_restore(&mut self, saved: Value, buffer: Value) -> Result<()> {
        let id = u64::try_from(saved.as_integer()?).map_err(|_| "match data save id")?;
        let Some(saved) = self.mutator.match_saves.take(id) else { return Ok(()) };
        let mut taken = std::mem::take(&mut self.mutator.match_saves.taken);
        taken.clear();
        let found = if saved.held == Held::Pinned { self.take_pins(buffer, id, &mut taken) } else { None };
        match found {
            Some(at) => self.match_positions(at, &mut taken)?,
            None => taken.clear(),
        }
        self.set_saved_groups(saved, found.unwrap_or(Value::NIL), &taken);
        self.mutator.match_saves.taken = taken;
        Ok(())
    }

    /// The pins held under ID, into OUT, from BUFFER's text, or wherever
    /// `buffer-swap-text` took it: the live buffer they are in, or None
    /// when they are in no live buffer (a killed one's markers point
    /// nowhere).
    fn take_pins(&mut self, buffer: Value, id: u64, out: &mut Vec<u32>) -> Option<Value> {
        if self.marker_anchors_mut(buffer).is_ok_and(|tree| tree.take_pins(id, out)) {
            return self.live_buffer_value(buffer).then_some(buffer);
        }
        let live: Vec<Value> = self.buffer_order.iter().collect();
        live.into_iter().find(|&other| self.marker_anchors_mut(other).is_ok_and(|tree| tree.take_pins(id, out)))
    }

    /// AT, offsets in BUFFER's text, as one-based positions.
    fn match_positions(&self, buffer: Value, at: &mut [u32]) -> Result<()> {
        let Object::Buffer(t) = self.object(buffer)? else {
            at.iter_mut().for_each(|byte| *byte += 1);
            return Ok(());
        };
        for byte in at {
            // A pin left inside a character stands at its end, as GNU's
            // markers do after a conversion (advance_to_char_boundary).
            let char_at = (*byte as usize..=t.len_bytes()).find_map(|b| t.char_of_byte(ByteOffset(b)).ok());
            *byte = u32::try_from(char_at.ok_or("match position")?.0 + 1).map_err(|_| "buffer too large")?;
        }
        Ok(())
    }

    /// Set the registers as `set-match-data` sets them from SAVED's list:
    /// its set registers at POSITIONS in turn (a string's as kept; a
    /// register whose marker points nowhere at 0), the rest unset, and
    /// BUFFER, the buffer its markers are in or nil, the match buffer.
    fn set_saved_groups(&mut self, saved: Saved, buffer: Value, positions: &[u32]) {
        let slot = self.names["#:vm2-match-buffer"];
        self.set_var(slot, buffer);
        let crate::mutator::Mutator { regexp, match_saves: saves, .. } = &mut self.mutator;
        let (groups, succeeded) = (&mut regexp.groups, &mut regexp.succeeded);
        *succeeded = true;
        if groups.len() < saved.len { groups.resize(saved.len, None); }
        let mut at = positions.chunks(2).map(|pair| (pair[0] as usize, pair[1] as usize));
        for (register, &group) in groups.iter_mut().zip(&saves.groups[saved.start..]) {
            *register = match (saved.held, group) {
                (_, None) => None,
                (Held::Numbers, kept) => kept,
                (_, Some(_)) => Some(at.next().unwrap_or((0, 0))),
            };
        }
        groups[saved.len..].fill(None);
        saves.groups.truncate(saved.start);
    }
}
