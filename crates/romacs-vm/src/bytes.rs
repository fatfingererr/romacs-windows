//! Binary edge storage is not text and never validates or decodes UTF-8.
use crate::{Result, Value, anchors::AnchorTree, coordinates::ByteOffset};
use romacs_store::{Buffer as StoreBuffer, Insert, Op, Piece, Place, PropSet, Slice};
use std::{borrow::Cow, collections::BTreeMap, ops::Range, sync::Arc};
/// Non-Lisp buffer identity and modification state; contains no moving Values.
#[derive(Clone, Debug, romacs_snapshot::Snapshot)]
pub(crate) struct BufferState {
    pub(crate) name: Option<String>,
    /// The slot registering it under NAME (`#:vm2-buffer:NAME`), while live.
    pub(crate) name_slot: Option<usize>,
    /// Session-local identity in the host's window snapshots, assigned on use.
    #[snapshot(fresh)]
    pub(crate) display_id: u64,
    pub(crate) live: bool,
    pub(crate) inhibit_buffer_hooks: bool,
    /// A window has named this buffer: shown it, held it in its previous or
    /// next buffers, or in a `quit-restore` parameter (`Vm::note_window_named`).
    /// Deliberately sticky: never cleared, so a buffer once named takes the
    /// full `replace-buffer-in-windows` at its kill, a conservative choice.
    /// A kill that skips that walk for an unnamed buffer is safe only while no
    /// other Rust path makes a window name a buffer.
    pub(crate) window_named: bool,
    /// Its node in the buffer list's order (`Vm::buffer_order`), while it is
    /// in that list.
    pub(crate) order_node: Option<u32>,
    /// Shared with the buffer's indirect buffers, as GNU's MODIFF and
    /// SAVE_MODIFF are in their shared text.
    // CELL(Plain)
    pub(crate) modification: crate::indirect::Shared<crate::modification::Modification>,
    /// syntax.c's find_start_* cache, tagged with `Vm::defun_start_epoch`
    /// when this buffer wrote it: GNU keeps one cache for the last buffer.
    pub(crate) defun_start: Option<(u64, crate::syntax_scan::DefunStart)>,
    /// The terminal session this buffer shows, where it shows one.
    pub(crate) terminal: Option<u64>,
}
impl Default for BufferState {
    fn default() -> Self {
        Self { name: None, name_slot: None, display_id: 0, live: true, inhibit_buffer_hooks: false, window_named: false, order_node: None, modification: Default::default(), defun_start: None, terminal: None }
    }
}
impl BufferState {
    pub(crate) fn modified(&self) -> bool { self.modiff > self.save_modiff }
    pub(crate) fn record_change(&mut self, chars: bool) {
        self.modification.changed(1, chars);
    }
    pub(crate) fn record_text_change(&mut self, len: usize) {
        if len == 0 { return; }
        self.modification.changed(len, true);
    }
    pub(crate) fn kill(&mut self) { self.live = false; self.name = None; self.name_slot = None; }
    pub(crate) fn storage_bytes(&self, capacity: bool) -> usize {
        self.name.as_ref().map_or(0, |n| if capacity { n.capacity() } else { n.len() })
    }
}
impl std::ops::Deref for BufferState {
    type Target = crate::modification::Modification;
    fn deref(&self) -> &Self::Target { &*self.modification }
}
impl std::ops::DerefMut for BufferState {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut *self.modification }
}
#[derive(Clone, romacs_snapshot::Snapshot)]
// GC_PUBLIC: buffer accessors
pub(crate) struct ByteBuffer {
    pub(crate) state: BufferState,
    store: StoreBuffer<()>,
    #[snapshot(fresh)]
    search: crate::text::SearchView,
    pub syntax_table: Value,
    /// The buffer's category table; nil means the standard one (category.c).
    pub category_table: Value,
    pub(crate) case_tables: [Value; 4],
    /// The buffer's local keymap (`use-local-map'), as a text buffer's.
    pub local_keymap: Value,
    pub point: ByteOffset,
    pub restriction: Range<ByteOffset>,
    /// The markers in this buffer, at byte offsets, which here are its
    /// characters (insdel.c adjust_markers_for_*); as a text buffer's.
    pub anchors: AnchorTree,
    pub properties: ByteProperties,
    /// GNU keeps a buffer's interval tree once it had a property.
    pub had_intervals: bool,
    /// GNU's per-buffer variable slots (`struct buffer`, forwarded.rs).
    pub per_buffer: crate::forwarded::PerBuffer,
    /// The empty multibyte buffer, with its markers and overlays, while
    /// insert-file-contents holds it unibyte to decide the coding
    /// (fileio.c decide_coding_unwind); its anchors all stay at BEG.
    pub(crate) held: Option<Box<crate::annotations::AnnotatedBuffer>>,
    /// What a window shows of these bytes (`shown'), once one has.
    pub(crate) mirror: Option<Box<Mirror>>,
}

/// The text of a unibyte buffer as display reads it: each byte one
/// character, so its positions are the buffer's, a byte above 127 the
/// raw-byte character GNU shows as an escape. Every edit of the bytes edits
/// it, and it holds the buffer's overlays.
#[derive(Clone, romacs_snapshot::Snapshot)]
pub(crate) struct Mirror {
    text: crate::annotations::AnnotatedBuffer,
}
impl Mirror {
    /// The byte range of the mirror's text that R, of the buffer's bytes, is.
    fn range(&self, r: &Range<ByteOffset>) -> Result<Range<ByteOffset>> {
        let byte = |at: ByteOffset| self.text.byte_of_char(crate::coordinates::CharOffset(at.0));
        Ok(byte(r.start)?..byte(r.end)?)
    }
    /// As the bytes' `replace_with_bias': a replacement inserts before the
    /// markers at its end and then deletes (adjust_markers_for_replace).
    fn replace(&mut self, r: &Range<ByteOffset>, inserted: &[u8], before_markers: bool) -> Result<()> {
        let range = self.range(r)?;
        let text = crate::text::octets_to_multibyte(inserted);
        if range.is_empty() { return self.text.replace_with_bias(range, &text, before_markers); }
        self.text.replace_with_bias(range.end..range.end, &text, true)?;
        self.text.replace_with_bias(range, b"", false)
    }
}
/// A unibyte buffer's or insertion's text properties, by byte.
pub(crate) type ByteProperties = BTreeMap<ByteOffset, crate::properties::Values>;

/// Borrow the raw bytes of a unibyte slice.
fn slice_octets(slice: Slice<'_>) -> &[u8] {
    match slice {
        Slice::Utf8(s) => s.as_bytes(),
        Slice::Raw(b) | Slice::Verbatim(b) => b,
    }
}

/// Borrow R directly if one chunk of unibyte TEXT covers it.
fn single_unibyte_slice(text: &romacs_store::Text, r: Range<usize>) -> Option<&[u8]> {
    if r.is_empty() {
        return Some(&[]);
    }
    let (slice, start) = text.cursor().slice_at(r.start)?;
    let bytes = slice_octets(slice);
    if r.end <= start + bytes.len() {
        Some(&bytes[r.start - start..r.end - start])
    } else {
        None
    }
}

/// Shift unibyte text properties after replacing R with INSERTED_LEN bytes.
fn shift_properties_for_replace(
    properties: ByteProperties,
    r: Range<ByteOffset>,
    inserted_len: usize,
) -> ByteProperties {
    let removed = r.end.0 - r.start.0;
    properties
        .into_iter()
        .filter_map(|(p, v)| {
            if r.contains(&p) {
                None
            } else {
                Some((
                    if p >= r.end {
                        ByteOffset(p.0 - removed + inserted_len)
                    } else {
                        p
                    },
                    v,
                ))
            }
        })
        .collect()
}

impl ByteBuffer {
    /// Underlying store text.
    pub(crate) fn store_text(&self) -> &romacs_store::Text {
        self.store.text()
    }
    /// Number of raw bytes stored.
    pub(crate) fn len_bytes(&self) -> usize {
        self.store.text().len_bytes()
    }
    /// Whether no bytes are stored.
    pub(crate) fn is_empty(&self) -> bool {
        self.len_bytes() == 0
    }
    /// The byte at offset AT, or None at/past EOF.
    pub(crate) fn byte_at(&self, at: usize) -> Option<u8> {
        let (slice, start) = self.store.text().cursor().slice_at(at)?;
        slice_octets(slice).get(at - start).copied()
    }
    /// Checked byte slice R.
    pub(crate) fn slice_bytes(&self, r: Range<usize>) -> Result<Cow<'_, [u8]>> {
        if r.start > r.end || r.end > self.len_bytes() {
            return Err("index out of range".into());
        }
        Ok(self.store.text().bytes(r))
    }
    /// All bytes of the buffer.
    pub(crate) fn all_bytes(&self) -> Cow<'_, [u8]> {
        self.store.text().bytes(0..self.len_bytes())
    }
    /// Contiguous bytes from AT to the end of its chunk; empty at EOF.
    pub(crate) fn chunk_from(&self, at: usize) -> &[u8] {
        let Some((slice, start)) = self.store.text().cursor().slice_at(at) else {
            return &[];
        };
        slice_octets(slice).get(at - start..).unwrap_or(&[])
    }
    /// Contiguous bytes of the chunk holding the byte before END, up to END,
    /// and its start offset.
    pub(crate) fn chunk_before(&self, end: usize) -> (&[u8], usize) {
        if end == 0 || end > self.len_bytes() {
            return (&[], end);
        }
        let Some((slice, start)) = self.store.text().cursor().slice_at(end - 1) else {
            return (&[], end);
        };
        (&slice_octets(slice)[..end - start], start)
    }
    /// A search window covering NEED within BOUNDS without mutating `&self`.
    pub(crate) fn clean_search_window(&self, need: Range<usize>, bounds: Range<usize>) -> Option<Range<usize>> {
        if bounds.is_empty() {
            return Some(bounds);
        }
        if let Some(window) = self.search.clean_window(need, bounds.clone()) {
            return Some(window);
        }
        if self.search.0.is_none() && single_unibyte_slice(self.store.text(), bounds.clone()).is_some() {
            return Some(bounds);
        }
        None
    }
    /// A contiguous search window covering NEED within BOUNDS, building the
    /// lazy search view only when needed.
    pub(crate) fn search_window(&mut self, need: Range<usize>, bounds: Range<usize>) -> Range<usize> {
        let view = match &mut self.search.0 {
            Some(view) => view,
            empty => empty.insert(crate::text::GapText::from_store(self.store.text())),
        };
        view.window(need, bounds)
    }
    /// Borrow the contiguous bytes of WINDOW returned by `search_window` or
    /// `clean_search_window`.
    pub(crate) fn search_bytes(&self, window: Range<usize>) -> &[u8] {
        match &self.search.0 {
            Some(view) => view.slice(window),
            None => single_unibyte_slice(self.store.text(), window).unwrap_or(&[]),
        }
    }
    /// Apply a delete+insert edit to the underlying store.
    fn apply_store_replace(&mut self, r: Range<usize>, piece: Piece) -> Result<()> {
        let len = self.store.text().len_bytes();
        let after = len
            .checked_sub(r.len())
            .and_then(|n| n.checked_add(piece.len()))
            .ok_or("buffer too large")?;
        if after > romacs_store::buffer::MAX_LEN {
            return Err("buffer too large".into());
        }
        let mut place = Place::whole(len);
        if !r.is_empty() {
            self.store
                .apply(Op::Delete { range: r.clone(), keep: false }, &mut place)
                .map_err(|_| "index out of range".to_owned())?;
        }
        if !piece.is_empty() {
            let props = Arc::from([(piece.len(), PropSet::default())]);
            self.store
                .apply(
                    Op::Insert(Insert {
                        at: r.start,
                        piece,
                        props,
                        before_markers: false,
                        moves_point: false,
                    }),
                    &mut place,
                )
                .map_err(|e| match e {
                    romacs_store::Error::TooLong(_) => "buffer too large".to_owned(),
                    _ => "index out of range".to_owned(),
                })?;
        }
        Ok(())
    }
    /// Bring the mirror to the bytes, narrowing and point now.
    pub(crate) fn mirror_now(&mut self) -> Result<()> {
        if self.mirror.is_none() {
            let all = self.all_bytes();
            let text = crate::text::Text::new(&crate::text::octets_to_multibyte(&all))?;
            self.mirror = Some(Box::new(Mirror { text: text.into() }));
        }
        let (restriction, point, state) = (self.restriction.clone(), self.point, self.state.clone());
        let Some(mirror) = &mut self.mirror else { unreachable!("just built") };
        mirror.text.state = state;
        let byte = |text: &crate::annotations::AnnotatedBuffer, at: ByteOffset| text.byte_of_char(crate::coordinates::CharOffset(at.0));
        // Point may stand past ZV, where redisplay's restore leaves it as
        // GNU's does; the display copy shows it at the nearest edge.
        let point = point.clamp(restriction.start, restriction.end);
        let view = (byte(&mirror.text, restriction.start)?..byte(&mirror.text, restriction.end)?, byte(&mirror.text, point)?);
        mirror.text.set_view(view.0, view.1);
        Ok(())
    }
    /// The first byte after AT, at most END, whose properties differ from
    /// AT's (`next_change' of a text buffer's).
    pub(crate) fn next_property_change(&self, at: ByteOffset, end: ByteOffset) -> ByteOffset {
        if at >= end { return end; }
        let here = self.properties.get(&at);
        let mut expected = at.0 + 1;
        for (&p, values) in self.properties.range(ByteOffset(at.0 + 1)..end) {
            if p.0 != expected && here.is_some() { return ByteOffset(expected); }
            if Some(values) != here { return p; }
            expected = p.0 + 1;
        }
        if here.is_some() { ByteOffset(expected).min(end) } else { end }
    }
    /// The last byte before AT, at least START, where the properties of the
    /// byte before it differ from those of the byte before AT.
    pub(crate) fn previous_property_change(&self, at: ByteOffset, start: ByteOffset) -> ByteOffset {
        if at <= start { return start; }
        let here = self.properties.get(&ByteOffset(at.0 - 1));
        let mut expected = at.0 - 1;
        for (&p, values) in self.properties.range(start..ByteOffset(at.0 - 1)).rev() {
            if p.0 + 1 != expected && here.is_some() { return ByteOffset(expected); }
            if Some(values) != here { return ByteOffset(p.0 + 1); }
            expected = p.0;
        }
        if here.is_some() { ByteOffset(expected).max(start) } else { start }
    }
    /// The mirror, once a window has shown these bytes.
    pub(crate) fn shown(&self) -> Option<&crate::annotations::AnnotatedBuffer> {
        self.mirror.as_ref().map(|m| &m.text)
    }
    pub(crate) fn shown_mut(&mut self) -> Option<&mut crate::annotations::AnnotatedBuffer> {
        self.mirror.as_mut().map(|m| &mut m.text)
    }
    /// The byte at AT is now BYTE: no marker moves.
    pub(crate) fn set_byte(&mut self, at: usize, byte: u8) -> Result<()> {
        if at >= self.len_bytes() {
            return Err("index out of range".into());
        }
        let one = [byte];
        self.apply_store_replace(at..at + 1, Piece::octets(&one))?;
        self.search.overwrite(at..at + 1, || Cow::Borrowed(&one));
        self.edited(at..at + 1, 1);
        let Some(mirror) = &mut self.mirror else { return Ok(()) };
        let range = mirror.range(&(ByteOffset(at)..ByteOffset(at + 1)))?;
        mirror.text.rewrite_character(range, &crate::text::octets_to_multibyte(&one))
    }
    /// Overwrite R in place with REPLACEMENT of the same byte length: no marker moves.
    pub(crate) fn overwrite(&mut self, r: Range<ByteOffset>, replacement: &[u8]) -> Result<()> {
        if r.start > r.end || r.end.0 > self.len_bytes() {
            return Err("index out of range".into());
        }
        if replacement.len() != r.end.0 - r.start.0 {
            return Err("overwrite length differs".into());
        }
        if replacement.is_empty() {
            return Ok(());
        }
        if self.mirror.is_none() {
            self.apply_store_replace(r.start.0..r.end.0, Piece::octets(replacement))?;
            self.search.overwrite(r.start.0..r.end.0, || Cow::Borrowed(replacement));
            self.edited(r.start.0..r.end.0, replacement.len());
            return Ok(());
        }
        for (i, &byte) in replacement.iter().enumerate() {
            self.set_byte(r.start.0 + i, byte)?;
        }
        Ok(())
    }
    /// PIECE becomes the empty buffer's text, every marker staying at BEG.
    pub(crate) fn fill_piece(&mut self, piece: Piece) -> Result<()> {
        debug_assert!(self.is_empty());
        let len = piece.len();
        self.apply_store_replace(0..0, piece)?;
        self.search.0 = None;
        self.edited(0..0, len);
        self.point = ByteOffset(0);
        self.restriction = ByteOffset(0)..ByteOffset(len);
        if self.mirror.is_some() {
            let bytes = self.all_bytes().into_owned();
            if let Some(mirror) = &mut self.mirror {
                mirror.replace(&(ByteOffset(0)..ByteOffset(0)), &bytes, false)?;
            }
        }
        Ok(())
    }
    /// BYTES become the empty buffer's text, every marker staying at BEG.
    #[cfg(test)]
    pub(crate) fn fill(&mut self, bytes: &[u8]) -> Result<()> {
        self.fill_piece(Piece::octets(bytes))
    }
    /// PROPERTIES, by offset from AT, onto the bytes just inserted there.
    pub(crate) fn graft_properties(&mut self, at: ByteOffset, properties: ByteProperties) {
        self.had_intervals |= !properties.is_empty();
        self.properties.extend(properties.into_iter().map(|(p, values)| (ByteOffset(at.0 + p.0), values)));
    }
    /// make_buffer_string_both with properties for R: its bytes, as a
    /// unibyte string holding R's text properties when it has any.
    pub(crate) fn text_object(&self, r: Range<ByteOffset>) -> crate::data::Object {
        let bytes = self.store.text().bytes(r.start.0..r.end.0).into_owned();
        let properties: ByteProperties = self.properties.range(r.clone())
            .filter(|(_, values)| !values.is_empty())
            .map(|(&at, values)| (ByteOffset(at.0 - r.start.0), values.clone())).collect();
        if properties.is_empty() { return crate::data::unibyte_object(bytes); }
        let mut string = crate::data::LispString::from_bytes(bytes, false);
        string.properties.set(crate::properties::Properties::from_map(&properties));
        crate::data::string_object(string)
    }
    /// A unibyte buffer holding BYTES, with STATE and PER_BUFFER.
    pub(crate) fn from_bytes(state: BufferState, per_buffer: crate::forwarded::PerBuffer, bytes: &[u8]) -> Self {
        let len = bytes.len();
        let anchor_extent = u32::try_from(len).unwrap_or(u32::MAX);
        ByteBuffer {
            state,
            store: StoreBuffer::new(&Piece::octets(bytes), false),
            search: Default::default(),
            syntax_table: Value::NIL,
            category_table: Value::NIL,
            case_tables: [Value::NIL; 4],
            local_keymap: Value::NIL,
            point: ByteOffset(0),
            restriction: ByteOffset(0)..ByteOffset(len),
            anchors: AnchorTree::new(anchor_extent),
            properties: Default::default(),
            had_intervals: false,
            per_buffer,
            held: None,
            mirror: None,
        }
    }
    /// An empty buffer's storage, with STATE.
    pub(crate) fn empty(state: BufferState, per_buffer: crate::forwarded::PerBuffer) -> Self {
        Self::from_bytes(state, per_buffer, &[])
    }
    pub fn replace(&mut self, r: Range<ByteOffset>, inserted: &[u8]) -> Result<()> {
        self.replace_with_bias(r, inserted, false)
    }
    /// Replace R with INSERTED; with BEFORE_MARKERS an insertion leaves
    /// every marker at it after the new bytes, as insert-before-markers does.
    pub(crate) fn replace_with_bias(&mut self, r: Range<ByteOffset>, inserted: &[u8], before_markers: bool) -> Result<()> {
        if r.start > r.end || r.end.0 > self.len_bytes() {
            return Err("index out of range".into());
        }
        if r.is_empty() && inserted.is_empty() {
            return Ok(());
        }
        self.replace_piece(r, Piece::octets(inserted), before_markers)
    }
    /// Replace R with PIECE (unibyte); with BEFORE_MARKERS an insertion leaves
    /// every marker at it after the new bytes.
    pub(crate) fn replace_piece(&mut self, r: Range<ByteOffset>, piece: Piece, before_markers: bool) -> Result<()> {
        let inserted_len = piece.len();
        if r.start > r.end || r.end.0 > self.len_bytes() {
            return Err("index out of range".into());
        }
        if r.is_empty() && inserted_len == 0 {
            return Ok(());
        }
        let changed_bytes = (r.end.0 - r.start.0).checked_add(inserted_len).ok_or("buffer too large")?;
        let (a, b) = (u32::try_from(r.start.0).map_err(|_| "buffer too large")?, u32::try_from(r.end.0).map_err(|_| "buffer too large")?);
        let len = u32::try_from(inserted_len).map_err(|_| "buffer too large")?;
        self.anchors.extent().checked_sub(b - a).and_then(|n| n.checked_add(len)).ok_or("buffer too large")?;
        self.apply_store_replace(r.start.0..r.end.0, piece)?;
        let shift = |p: ByteOffset| ByteOffset(if p < r.start { p.0 } else if p <= r.end { r.start.0 + inserted_len } else { p.0 - (r.end.0 - r.start.0) + inserted_len });
        self.properties = shift_properties_for_replace(std::mem::take(&mut self.properties), r.clone(), inserted_len);
        self.point = shift(self.point);
        let old = self.restriction.clone();
        self.restriction = (if old.start <= r.start { old.start } else { shift(old.start) })..shift(old.end);
        let store = &self.store;
        self.search.replace(r.start.0..r.end.0, || store.text().bytes(r.start.0..r.start.0 + inserted_len));
        self.edited(r.start.0..r.end.0, inserted_len);
        if self.mirror.is_some() {
            let bytes = self.store.text().bytes(r.start.0..r.start.0 + inserted_len).into_owned();
            if let Some(mirror) = &mut self.mirror { mirror.replace(&r, &bytes, before_markers)?; }
        }
        if a == b {
            assert!(self.anchors.insert(a, len, before_markers));
        } else {
            assert!(self.anchors.insert(b, len, true));
            assert!(self.anchors.delete(a, b));
        }
        self.state.record_text_change(changed_bytes);
        Ok(())
    }
    /// The one report of every edit of the bytes, made by each editor
    /// (`replace_with_bias`, `set_byte`, `fill`) as soon as the bytes
    /// change: the bytes that were at OLD are now the INSERTED bytes from
    /// its start, as `Text::ts_record` reports a multibyte edit. It is where
    /// crash-recovery capture of unibyte text goes, as `ts_record` is for
    /// multibyte text.
    fn edited(&self, old: Range<usize>, inserted: usize) {
        debug_assert!(old.start + inserted <= self.len_bytes(), "an edit past the end: {old:?}+{inserted}");
        #[cfg(test)]
        {
            let bytes = self.store.text().bytes(old.start..old.start + inserted);
            tests::report(old, &bytes);
        }
    }
    /// insert_before_markers: INSERTED at point, after every marker there
    /// (adjust_markers_for_insert with BEFORE_MARKERS).
    #[cfg(test)]
    pub fn insert_before_markers(&mut self, inserted: &[u8]) -> Result<()> {
        let at = self.point;
        self.replace_with_bias(at..at, inserted, true)
    }
    pub(crate) fn visit_values(&mut self, reading: crate::properties::Reading, visit: &mut impl FnMut(&mut Value)) {
        self.visit_values_but(reading, None, visit);
    }
    /// A live buffer's undo list is weak (`Vm::undo_round`).
    pub(crate) fn owns_undo_list(&self) -> bool {
        self.state.live
    }
    /// `visit_values`, passing over per-buffer slot SKIP.
    pub(crate) fn visit_values_but(&mut self, reading: crate::properties::Reading, skip: Option<u16>, visit: &mut impl FnMut(&mut Value)) {
        visit(&mut self.syntax_table);
        visit(&mut self.category_table);
        for root in &mut self.case_tables { visit(root); }
        visit(&mut self.local_keymap);
        self.per_buffer.visit_values_but(skip, visit);
        if let Some(held) = &mut self.held { held.visit_values(reading, visit); }
        if let Some(mirror) = &mut self.mirror { mirror.text.visit_values(reading, visit); }
        for props in self.properties.values_mut() {
            props.visit_values(visit);
        }
    }
    pub fn storage_bytes(&self, capacity: bool) -> usize {
        self.state.storage_bytes(capacity)
            + self.anchors.storage_bytes(capacity)
            + self.per_buffer.locals_storage_bytes(capacity)
            + self.len_bytes()
            + self.search.storage_bytes(capacity)
            + self
                .properties
                .values()
                .map(|p| {
                    size_of::<ByteOffset>()
                        + size_of::<crate::properties::Values>()
                        + p.len() * (size_of::<crate::properties::Key>() + size_of::<Value>())
                })
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::{BufferState, ByteBuffer};
    use crate::{coordinates::ByteOffset, forwarded::PerBuffer};
    use std::{cell::RefCell, ops::Range};

    thread_local! {
        /// What `ByteBuffer::edited` reported on this thread.
        static REPORTS: RefCell<Vec<(Range<usize>, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn report(old: Range<usize>, inserted: &[u8]) {
        REPORTS.with(|r| r.borrow_mut().push((old, inserted.to_vec())));
    }

    /// Replaying what the editors reported onto the bytes as they were
    /// gives the bytes as they are: no editor changes them unreported.
    fn replayed(before: &[u8]) -> Vec<u8> {
        let mut bytes = before.to_vec();
        for (old, inserted) in REPORTS.with(|r| std::mem::take(&mut *r.borrow_mut())) {
            bytes.splice(old, inserted);
        }
        bytes
    }

    #[test]
    fn every_edit_of_the_bytes_is_reported() {
        type Editor = fn(&mut ByteBuffer);
        /// What an editor must report: (OLD, INSERTED).
        type Report = (Range<usize>, &'static [u8]);
        let edits: [(Editor, Report); 5] = [
            // As `fileio_fill_raw` does: the markers grow to the bytes first.
            (|b| { assert!(b.anchors.grow(7)); b.fill(b"abc\xffdef").unwrap(); }, (0..0, b"abc\xffdef")),
            (|b| b.set_byte(1, 0x80).unwrap(), (1..2, b"\x80")),
            (|b| b.replace(ByteOffset(2)..ByteOffset(5), b"\x00\x01").unwrap(), (2..5, b"\x00\x01")),
            (|b| b.replace(ByteOffset(0)..ByteOffset(1), b"").unwrap(), (0..1, b"")),
            (|b| { b.point = ByteOffset(2); b.insert_before_markers(b"zz").unwrap(); }, (2..2, b"zz")),
        ];
        for mirrored in [false, true] {
            let mut b = ByteBuffer::empty(BufferState::default(), PerBuffer::default());
            if mirrored { b.mirror_now().unwrap(); }
            REPORTS.with(|r| r.borrow_mut().clear());
            for (edit, (old, inserted)) in &edits {
                let before = b.all_bytes().into_owned();
                edit(&mut b);
                let reports = REPORTS.with(|r| r.borrow().clone());
                assert_eq!(reports, [(old.clone(), inserted.to_vec())], "mirrored: {mirrored}");
                assert_eq!(replayed(&before), b.all_bytes().as_ref(), "mirrored: {mirrored}");
            }
            assert_eq!(b.all_bytes().as_ref(), b"\x80\x00zz\x01ef");
        }
    }
}
