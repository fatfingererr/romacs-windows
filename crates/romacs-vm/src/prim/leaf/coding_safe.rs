//! coding.c's safe-coding search: which coding systems can encode a text,
//! as `select-safe-coding-system' asks before writing or hashing.
use super::*;
use crate::coordinates::CharOffset;

/// Text a primitive scans: internal bytes, their character count, and
/// whether they are multibyte.
pub(crate) struct TextSpan { pub bytes: Vec<u8>, pub chars: usize, pub multibyte: bool }

impl TextSpan {
    /// Only ASCII: what needs no encoding and has only the ascii charset.
    pub(crate) fn ascii(&self) -> bool { if self.multibyte { self.chars == self.bytes.len() } else { self.bytes.is_ascii() } }
    pub(crate) fn view(&self) -> crate::lstring::StrView<'_> {
        crate::lstring::StrView { bytes: &self.bytes, chars: self.chars, multibyte: self.multibyte }
    }
}

impl Leaf<'_> {
    /// get_translation_table (ATTRS, true) as translate_char applies it: its
    /// char-tables in order, none when translation is off. A nil own table
    /// leaves the standard value as it is; otherwise the own table (a symbol
    /// read through its `translation-table' property, or a list whose symbol
    /// elements are) comes first, then the standard one if a char-table.
    pub(crate) fn coding_encode_translation(&mut self, attrs: Value) -> std::result::Result<Vec<Value>, Fault> {
        let enabled = self.intern("enable-character-translation");
        if self.variable_value(enabled)?.unwrap_or(Value::NIL) == Value::NIL { return Ok(Vec::new()); }
        let standard = self.intern("standard-translation-table-for-encode");
        let standard = self.variable_value(standard)?.unwrap_or(Value::NIL);
        let own = self.vector_get(attrs, Value::integer(7).expect("index"))?;
        let property = self.intern("translation-table");
        let table_of = |leaf: &mut Self, v: Value| -> std::result::Result<Value, Fault> {
            if leaf.kind(v) == Kind::Symbol && v != Value::NIL { leaf.vm.symbol_property(v, property).map_err(Fault::Error) } else { Ok(v) }
        };
        let mut tables = Vec::new();
        if own == Value::NIL {
            tables.push(standard);
        } else {
            if self.pair(own).is_some() {
                for v in self.coding_items(own)? { tables.push(table_of(self, v)?); }
            } else {
                tables.push(table_of(self, own)?);
            }
            if self.kind(standard) == Kind::CharTable { tables.push(standard); }
        }
        let mut out = Vec::new();
        let mut seen = HashSet::default();
        for table in tables { self.translation_char_tables(table, &mut seen, &mut out)?; }
        Ok(out)
    }
    /// translate_char's walk: a char-table, or the tables of each element
    /// of a list; anything else translates nothing.
    pub(crate) fn translation_char_tables(&self, table: Value, seen: &mut HashSet<u64>, out: &mut Vec<Value>) -> std::result::Result<(), Fault> {
        if self.kind(table) == Kind::CharTable { out.push(table); return Ok(()); }
        let mut tail = table;
        while let Some((car, cdr)) = self.pair(tail) {
            if !seen.insert(tail.0) { return Err(Fault::Circular(table)); }
            self.translation_char_tables(car, seen, out)?;
            tail = cdr;
        }
        Ok(())
    }
    /// char_encodable_p: some charset of the coding system encodes C after
    /// translation (CHAR_CHARSET_P is encodability).
    fn coding_encodable(&mut self, charsets: &[usize], tables: &[Value], c: u32) -> std::result::Result<bool, Fault> {
        let mut c = c;
        for &table in tables {
            let to = self.vm.char_table_get(table, c as usize).map_err(Fault::Error)?;
            if let Some(to) = to.integer_value().filter(|to| (0..=i64::from(crate::lstring::MAX_CHAR)).contains(to)) { c = to as u32; }
        }
        for &id in charsets {
            let record = self.vm.charsets.ids[id];
            if self.charset_encode(record, c)?.is_some() { return Ok(true); }
        }
        Ok(false)
    }
    /// A string START's text, or the current buffer's from START to END, as
    /// internal bytes; END before START is out of range unless SWAP
    /// (validate_region's order).
    pub(crate) fn text_span(&mut self, start: Value, end: Value, swap: bool) -> std::result::Result<TextSpan, Fault> {
        if let Some(view) = self.vm.str_view(start) {
            return Ok(TextSpan { bytes: view.bytes().to_vec(), chars: view.chars, multibyte: view.multibyte });
        }
        let (s, e) = (self.vm.text_property_position(start)?, self.vm.text_property_position(end)?);
        let (s, e) = if swap { (s.min(e), s.max(e)) } else { (s, e) };
        // validate_region's error names the buffer; the coding search's
        // args_out_of_range only the positions.
        let buffer = if swap { Some(self.current_buffer()?) } else { None };
        let out_of_range = || buffer.map_or_else(|| Fault::Range(start, end), |b| Fault::Range3(b, start, end));
        if s > e { return Err(out_of_range()); }
        let text = self.vm.current_text().map_err(Fault::Error)?;
        if !(1 <= s && e <= text.len_chars() as i64 + 1) { return Err(out_of_range()); }
        let from = text.byte_of_char(CharOffset(s as usize - 1)).map_err(Fault::Error)?;
        let to = text.byte_of_char(CharOffset(e as usize - 1)).map_err(Fault::Error)?;
        Ok(TextSpan {
            bytes: text.internal_bytes(from..to).map_err(Fault::Error)?.into_owned(),
            chars: (e - s) as usize,
            multibyte: text.multibyte(),
        })
    }
    /// One side of compare-buffer-substrings (editfns.c:1752): BUFFER (nil,
    /// a buffer or its name) from START to END, each nil for that end of its
    /// accessible text and in either order, as character codes; a unibyte
    /// buffer's bytes above 127 are raw-byte characters (make_char_multibyte).
    pub(crate) fn buffer_substring_codes(&mut self, buffer: Value, start: Value, end: Value) -> std::result::Result<Vec<u32>, Fault> {
        let buffer = if buffer == Value::NIL { self.current_buffer()? } else {
            let found = self.lifecycle_get(buffer)?;
            if found == Value::NIL {
                return Err(Fault::Error(match self.vm.str_view(buffer) {
                    Some(_) => format!("No buffer named {}", self.string_text(buffer)?),
                    None => "Invalid buffer argument".into(),
                }));
            }
            if !self.lifecycle_live_p(found) { return Err(Fault::Error("Selecting deleted buffer".into())); }
            found
        };
        let position = |leaf: &Self, v: Value, default: i64| if v == Value::NIL { Ok(default) } else { leaf.fix_position(v) };
        let text = self.vm.text(buffer).map_err(Fault::Error)?;
        let (begv, zv) = text.bounds().map_err(Fault::Error)?;
        let (s, e) = (position(self, start, begv)?, position(self, end, zv)?);
        let (s, e) = (s.min(e), s.max(e));
        if !(begv <= s && e <= zv) { return Err(Fault::Range(start, end)); }
        let from = text.byte_of_char(CharOffset(s as usize - 1)).map_err(Fault::Error)?;
        let to = text.byte_of_char(CharOffset(e as usize - 1)).map_err(Fault::Error)?;
        text.char_codes(from..to).map_err(Fault::Error)
    }
    /// Validate buffer positions START..END and return `(from_byte, to_byte, from_char_1based, multibyte, is_ascii)`
    /// without copying buffer bytes.
    fn buffer_byte_range(&mut self, start: Value, end: Value, swap: bool) -> std::result::Result<(usize, usize, i64, bool, bool), Fault> {
        let (s, e) = (self.vm.text_property_position(start)?, self.vm.text_property_position(end)?);
        let (s, e) = if swap { (s.min(e), s.max(e)) } else { (s, e) };
        let buffer = if swap { Some(self.current_buffer()?) } else { None };
        let out_of_range = || buffer.map_or_else(|| Fault::Range(start, end), |b| Fault::Range3(b, start, end));
        if s > e { return Err(out_of_range()); }
        let text = self.vm.current_text().map_err(Fault::Error)?;
        if !(1 <= s && e <= text.len_chars() as i64 + 1) { return Err(out_of_range()); }
        let from = text.byte_of_char(CharOffset(s as usize - 1)).map_err(Fault::Error)?.0;
        let to = text.byte_of_char(CharOffset(e as usize - 1)).map_err(Fault::Error)?.0;
        let multibyte = text.multibyte();
        let is_ascii = !multibyte || (to - from) == (e - s) as usize;
        Ok((from, to, s, multibyte, is_ascii))
    }

    /// Collect distinct non-ASCII character codes in buffer byte range `from..to`
    /// without copying the whole buffer.
    fn collect_buffer_non_ascii(&mut self, from: usize, to: usize) -> std::result::Result<Vec<u32>, Fault> {
        let mut seen = std::collections::HashSet::new();
        let mut distinct = Vec::new();
        let mut at = from;
        while at < to {
            let mut next_at = to;
            {
                let text = self.vm.current_text().map_err(Fault::Error)?;
                let chunks = text.store_text().chunks(at..to).map_err(|e| Fault::Error(format!("{e:?}")))?;
                for (i, (slice, pos)) in chunks.enumerate() {
                    if i >= 16 { break; }
                    match slice {
                        romacs_store::Slice::Utf8(s) => {
                            if !s.is_ascii() {
                                for c in s.chars() {
                                    let u = c as u32;
                                    if u >= 0x80 && seen.insert(u) { distinct.push(u); }
                                }
                            }
                            next_at = pos + s.len();
                        }
                        romacs_store::Slice::Raw(b) => {
                            let mut gnu = 0usize;
                            for &x in b {
                                if x >= 0x80 {
                                    let u = crate::lstring::BYTE8_OFFSET + u32::from(x);
                                    if seen.insert(u) { distinct.push(u); }
                                    gnu += 2;
                                } else {
                                    gnu += 1;
                                }
                            }
                            next_at = pos + gnu;
                        }
                        romacs_store::Slice::Verbatim(b) => {
                            for u in (crate::lstring::StrView { bytes: b, chars: 0, multibyte: true }).chars() {
                                if u >= 0x80 && seen.insert(u) { distinct.push(u); }
                            }
                            next_at = pos + b.len();
                        }
                    }
                }
            }
            if next_at <= at { break; }
            at = next_at;
            self.native_poll()?;
        }
        Ok(distinct)
    }

    /// Scan buffer byte range `from..to` chunk-by-chunk for up to `wanted` unencodable
    /// character positions, without copying the whole buffer.
    fn unencodable_in_buffer(
        &mut self,
        from: usize,
        to: usize,
        mut char_pos: i64,
        ascii_compatible: bool,
        charsets: &[usize],
        tables: &[Value],
        mut wanted: i64,
    ) -> std::result::Result<Vec<Value>, Fault> {
        let mut positions = Vec::new();
        let mut at = from;
        while at < to && wanted > 0 {
            let chunk_chars: Vec<u32>;
            let next_at: usize;
            {
                let text = self.vm.current_text().map_err(Fault::Error)?;
                let mut chunks = text.store_text().chunks(at..to).map_err(|e| Fault::Error(format!("{e:?}")))?;
                let Some((slice, pos)) = chunks.next() else { break };
                match slice {
                    romacs_store::Slice::Utf8(s) => {
                        next_at = pos + s.len();
                        if ascii_compatible && s.is_ascii() {
                            char_pos += s.len() as i64;
                            at = next_at;
                            continue;
                        }
                        chunk_chars = s.chars().map(u32::from).collect();
                    }
                    romacs_store::Slice::Raw(b) => {
                        let mut gnu = 0usize;
                        let mut v = Vec::with_capacity(b.len());
                        for &x in b {
                            if x < 0x80 { v.push(u32::from(x)); gnu += 1; }
                            else { v.push(crate::lstring::BYTE8_OFFSET + u32::from(x)); gnu += 2; }
                        }
                        next_at = pos + gnu;
                        chunk_chars = v;
                    }
                    romacs_store::Slice::Verbatim(b) => {
                        next_at = pos + b.len();
                        chunk_chars = (crate::lstring::StrView { bytes: b, chars: 0, multibyte: true }).chars().collect();
                    }
                }
            }
            for c in chunk_chars {
                if !((c < 0x80 && ascii_compatible) || self.coding_encodable(charsets, tables, c)?) {
                    positions.push(Value::integer(char_pos).map_err(Fault::Error)?);
                    wanted -= 1;
                    if wanted == 0 { break; }
                }
                char_pos += 1;
            }
            if next_at <= at { break; }
            at = next_at;
            self.native_poll()?;
        }
        Ok(positions)
    }

    /// Funencodable_char_position (coding.c:9209) once CODING is defined:
    /// the positions of the first COUNT characters (one when COUNT is nil,
    /// then the position alone) of the current buffer's START..END, or of
    /// STRING's START..END as `substring' takes them, that CODING cannot
    /// encode; nil for raw-text, unibyte text, or ASCII text in an
    /// ASCII-compatible coding.
    pub(crate) fn unencodable_char_position(&mut self, start: Value, end: Value, coding: Value, count: Value, string: Value) -> super::super::Out {
        self.coding_check(coding)?;
        let coding = if coding == Value::NIL { self.intern("undecided") } else { coding };
        let spec = self.coding_spec(coding)?;
        let field = |leaf: &mut Self, v: Value, i: i64| leaf.vector_get(v, Value::integer(i).expect("index"));
        let attrs = field(self, spec, 0)?;
        if field(self, attrs, 3)? == self.intern("raw-text") { return Ok(Value::NIL); }
        let ascii_compatible = field(self, attrs, 5)? != Value::NIL;
        let charsets = field(self, attrs, 4)?;
        let charsets: Vec<usize> = self.coding_items(charsets)?.iter().filter_map(|id| id.integer_value()).map(|id| id as usize).collect();
        let tables = self.coding_encode_translation(attrs)?;
        let wanted = if count == Value::NIL { 1 } else {
            count.integer_value().filter(|&n| n >= 0).ok_or_else(|| Fault::Wrong("wholenump", count))?
        };
        let positions = if string == Value::NIL {
            let (from, to, char_pos, multibyte, is_ascii) = self.buffer_byte_range(start, end, true)?;
            if !multibyte || (ascii_compatible && is_ascii) || wanted == 0 { return Ok(Value::NIL); }
            self.unencodable_in_buffer(from, to, char_pos, ascii_compatible, &charsets, &tables, wanted)?
        } else {
            let (size, multibyte) = self.string_shape(string)?;
            let size = size as i64;
            let index = |v: Value, default: i64| -> std::result::Result<i64, Fault> {
                if v == Value::NIL { return Ok(default); }
                let n = v.integer_value().ok_or_else(|| Fault::Wrong("integerp", v))?;
                Ok(if n < 0 { n + size } else { n })
            };
            let (f, t) = (index(start, 0)?, index(end, size)?);
            if !(0 <= f && f <= t && t <= size) { return Err(Fault::Range3(string, start, end)); }
            if !multibyte || wanted == 0 { return Ok(Value::NIL); }
            let codes: Vec<u32> = self.string_view_from(string, f as usize)?.chars().take((t - f) as usize).collect();
            if ascii_compatible && codes.iter().all(|&c| c < 0x80) { return Ok(Value::NIL); }
            let mut left = wanted;
            let mut out = Vec::new();
            for (i, &c) in codes.iter().enumerate() {
                if (c < 0x80 && ascii_compatible) || self.coding_encodable(&charsets, &tables, c)? { continue; }
                out.push(Value::integer(f + i as i64).map_err(Fault::Error)?);
                left -= 1;
                if left == 0 { break; }
            }
            out
        };
        Ok(if count == Value::NIL { positions.first().copied().unwrap_or(Value::NIL) } else { self.coding_list(&positions) })
    }
    /// Ffind_coding_systems_region_internal: t when the text needs no
    /// encoding (unibyte or ASCII), else the base coding systems of
    /// `coding-system-list', less EXCLUDE, that encode every character,
    /// then `raw-text' and `no-conversion'.
    pub(crate) fn find_coding_systems_region(&mut self, start: Value, end: Value, exclude: Value) -> super::super::Out {
        let distinct = if let Some(view) = self.vm.str_view(start) {
            if !view.multibyte || view.chars == view.bytes.len() { return Ok(Value::TRUE); }
            let mut seen = std::collections::HashSet::new();
            let mut out = Vec::new();
            for c in view.chars() {
                if c >= 0x80 && seen.insert(c) { out.push(c); }
            }
            out
        } else {
            let (from, to, _, multibyte, is_ascii) = self.buffer_byte_range(start, end, false)?;
            if !multibyte || is_ascii { return Ok(Value::TRUE); }
            self.collect_buffer_non_ascii(from, to)?
        };
        if distinct.is_empty() { return Ok(Value::TRUE); }
        let list = self.intern("coding-system-list");
        let names = self.variable_value(list)?.unwrap_or(Value::NIL);
        let excluded = if exclude == Value::NIL { Vec::new() } else { self.coding_items(exclude)? };
        let mut candidates = Vec::new();
        for name in self.coding_items(names)? {
            if excluded.contains(&name) { continue; }
            let spec = self.coding_spec(name)?;
            if spec == Value::NIL { continue; }
            let attrs = self.vector_get(spec, Value::integer(0).expect("index"))?;
            if self.vector_get(attrs, Value::integer(0).expect("index"))? != name { continue; }
            let charsets = self.vector_get(attrs, Value::integer(4).expect("index"))?;
            let charsets = self.coding_items(charsets)?.iter().filter_map(|id| id.integer_value()).map(|id| id as usize).collect::<Vec<_>>();
            let tables = self.coding_encode_translation(attrs)?;
            candidates.push((name, charsets, tables));
        }
        for c in distinct {
            let mut kept = Vec::with_capacity(candidates.len());
            for candidate in std::mem::take(&mut candidates) {
                if self.coding_encodable(&candidate.1, &candidate.2, c)? { kept.push(candidate); }
            }
            candidates = kept;
            self.native_poll()?;
        }
        let mut result = vec![];
        result.extend(candidates.iter().map(|(name, _, _)| *name));
        result.push(self.intern("raw-text"));
        result.push(self.intern("no-conversion"));
        Ok(self.coding_list(&result))
    }
    /// Ffind_operation_coding_system up to calling a function entry: the
    /// answer, or Err with the function to call with the argument list.
    pub(crate) fn find_operation_coding(&mut self, args: &[Value]) -> std::result::Result<std::result::Result<Value, Value>, Fault> {
        self.coding_init()?;
        if args.len() < 2 { return Err(Fault::Error("Too few arguments".into())); }
        let operation = args[0];
        let target_idx = self.intern("target-idx");
        let index = if self.kind(operation) == Kind::Symbol {
            self.vm.symbol_property(operation, target_idx).map_err(Fault::Error)?.integer_value().filter(|&n| n >= 0)
        } else { None };
        let Some(index) = index.map(|n| n as usize) else { return Err(Fault::Error("Invalid first argument".into())) };
        let name = self.symbol_name(operation)?;
        if args.len() <= 1 + index {
            return Err(Fault::Error(format!("Too few arguments for operation ‘{name}’")));
        }
        let (insert, network) = (self.intern("insert-file-contents"), self.intern("open-network-stream"));
        let mut target = args[index + 1];
        let string = |leaf: &Self, v: Value| leaf.vm.str_view(v).is_some();
        let valid = string(self, target)
            || (operation == insert && self.pair(target).is_some_and(|(file, buffer)| string(self, file) && matches!(self.kind(buffer), Kind::Buffer | Kind::ByteBuffer)))
            || (operation == network && (target.integer_value().is_some() || target == Value::TRUE));
        if !valid { return Err(Fault::Error(format!("Invalid argument {} of operation ‘{name}’", index + 1))); }
        if let Some((file, _)) = self.pair(target) { target = file; }
        let alist = if operation == insert || operation == self.intern("write-region") { "file-coding-system-alist" }
            else if operation == network { "network-coding-system-alist" } else { "process-coding-system-alist" };
        let alist = self.intern(alist);
        let mut chain = self.variable_value(alist)?.unwrap_or(Value::NIL);
        while let Some((element, rest)) = self.pair(chain) {
            chain = rest;
            let Some((key, val)) = self.pair(element) else { continue };
            // fast_string_match: no match data, no case folding.
            let hit = if string(self, target) {
                string(self, key) && self.vm.string_match_no_data(key, target, crate::regexp::Translation::None, None)?.is_some()
            } else {
                target.integer_value().is_some() && key == target
            };
            if !hit { continue; }
            if self.pair(val).is_some() { return Ok(Ok(val)); }
            if self.kind(val) != Kind::Symbol { return Ok(Ok(Value::NIL)); }
            if self.coding_p(val)? != Value::NIL { return Ok(Ok(self.cons(val, val))); }
            if val != Value::NIL && self.fboundp(val) { return Ok(Err(val)); }
            return Ok(Ok(Value::NIL));
        }
        Ok(Ok(Value::NIL))
    }
    /// What a file-coding-system-alist function's VAL means: a pair, a
    /// coding system as (VAL . VAL), else nil.
    pub(crate) fn operation_coding_pair(&mut self, val: Value) -> super::super::Out {
        if self.pair(val).is_some() { return Ok(val); }
        if self.kind(val) == Kind::Symbol && self.coding_p(val)? != Value::NIL { return Ok(self.cons(val, val)); }
        Ok(Value::NIL)
    }
}
