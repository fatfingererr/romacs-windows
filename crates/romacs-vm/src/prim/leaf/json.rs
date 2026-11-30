//! json.c: JSON serialization to UTF-8 and strict parsing from GNU's internal
//! encoding. The parser keeps nesting on an explicit stack, so its 10000-level
//! limit cannot exhaust the native one.
use super::*;
mod reader;
use reader::{Cursor, Number};

#[derive(Clone, Copy, PartialEq)]
enum ObjectType { HashTable, Alist, Plist }

#[derive(Clone, Copy, PartialEq)]
enum ArrayType { Array, List }

/// struct json_configuration.
#[derive(Clone, Copy)]
struct Config { object: ObjectType, array: ArrayType, null: Value, false_: Value }

/// json.c json_plain_char: printable ASCII and DEL, except `"` and `\`.
fn plain(c: u8) -> bool {
    (0x20..=0x7f).contains(&c) && c != b'"' && c != b'\\'
}

fn plain_len(bytes: &[u8]) -> usize {
    bytes.iter().position(|&c| !plain(c)).unwrap_or(bytes.len())
}

/// json_out_string: STRING's internal BYTES from SKIP, quoted and escaped;
/// None when they are not Unicode text.
fn out_string(out: &mut Vec<u8>, bytes: &[u8], multibyte: bool, skip: usize) -> Option<()> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push(b'"');
    let mut p = skip;
    while p < bytes.len() {
        let end = p + plain_len(&bytes[p..]);
        out.extend_from_slice(&bytes[p..end]);
        p = end;
        if p == bytes.len() { break; }
        let c = bytes[p];
        if c > 0x7f {
            if !multibyte || c <= 0xc1 { return None; }
            let n = match c {
                ..=0xdf => 2,
                ..=0xef => {
                    let v = (u32::from(c & 0x0f) << 12) | (u32::from(bytes[p + 1] & 0x3f) << 6) | u32::from(bytes[p + 2] & 0x3f);
                    if (0xd800..=0xdfff).contains(&v) { return None; }
                    3
                }
                ..=0xf7 => {
                    let v = (u32::from(c & 0x07) << 18) | (u32::from(bytes[p + 1] & 0x3f) << 12)
                        | (u32::from(bytes[p + 2] & 0x3f) << 6) | u32::from(bytes[p + 3] & 0x3f);
                    if v > 0x10ffff { return None; }
                    4
                }
                _ => return None,
            };
            out.extend_from_slice(&bytes[p..p + n]);
            p += n;
            continue;
        }
        out.push(b'\\');
        match c {
            b'"' | b'\\' => out.push(c),
            0x08 => out.push(b'b'),
            b'\t' => out.push(b't'),
            b'\n' => out.push(b'n'),
            0x0c => out.push(b'f'),
            b'\r' => out.push(b'r'),
            _ => out.extend_from_slice(&[b'u', b'0', b'0', HEX[usize::from(c >> 4)], HEX[usize::from(c & 0xf)]]),
        }
        p += 1;
    }
    out.push(b'"');
    Some(())
}

fn out_fixnum(out: &mut Vec<u8>, n: i64) {
    let mut digits = [0; 20];
    let mut at = digits.len();
    let mut magnitude = n.unsigned_abs();
    loop {
        at -= 1;
        digits[at] = b'0' + (magnitude % 10) as u8;
        magnitude /= 10;
        if magnitude == 0 { break; }
    }
    if n < 0 {
        at -= 1;
        digits[at] = b'-';
    }
    out.extend_from_slice(&digits[at..]);
}

/// The serializer's nesting budget left, and its values written, for the
/// quit poll.
struct Nest { depth: i32, steps: super::quit_poll::Steps }

/// One open container while parsing.
enum Open {
    Array(Vec<Value>),
    /// Members so far, and the key whose value is being parsed.
    Object(Vec<(Value, Value)>, Value),
}

/// An input remains in its owner. A leaf can neither collect nor run Lisp,
/// and each token finishes borrowing before the parser allocates a value.
enum Input {
    String(Value),
    Buffer(usize, std::ops::Range<usize>),
}

impl Input {
    fn bytes<'a>(&self, vm: &'a Vm) -> &'a [u8] {
        match self {
            Self::String(value) => vm.str_view(*value).map_or_else(
                || unreachable!("validated JSON string"), |view| view.bytes()),
            Self::Buffer(index, range) => match &vm.objects[*index] {
                data::Object::Buffer(buffer) => &buffer.bytes()[range.clone()],
                data::Object::ByteBuffer(buffer) => &buffer.bytes[range.clone()],
                _ => unreachable!("validated JSON buffer"),
            },
        }
    }
}

/// struct json_parser over one contiguous input.
struct Parser<'l, 'a> {
    cx: &'l mut Leaf<'a>,
    input: Input,
    at: usize,
    multibyte: bool,
    depth: i32,
    conf: Config,
    /// Values parsed, for the quit poll.
    steps: super::quit_poll::Steps,
}

type Parsed<T> = std::result::Result<T, Fault>;

impl Parser<'_, '_> {
    /// json_signal_error: (ERROR LINE nil POSITION) at the byte just read.
    fn fail(&mut self, condition: &str) -> Fault {
        let before = &self.input.bytes(self.cx.vm)[..self.at];
        let line = before.iter().filter(|&&c| c == b'\n').count() as i64 + 1;
        let position = if self.multibyte { before.iter().filter(|&&c| c & 0xc0 != 0x80).count() } else { before.len() } as i64;
        let condition = self.cx.intern(condition);
        let data = self.cx.cons(Value::integer(position).expect("json position"), Value::NIL);
        let data = self.cx.cons(Value::NIL, data);
        let data = self.cx.cons(Value::integer(line).expect("json line"), data);
        Fault::Signal(condition, data)
    }
    fn read<T>(&mut self, scan: impl FnOnce(&mut Cursor<'_>) -> std::result::Result<T, &'static str>) -> Parsed<T> {
        let mut cursor = Cursor { input: self.input.bytes(self.cx.vm), at: self.at };
        let result = scan(&mut cursor);
        self.at = cursor.at;
        result.map_err(|kind| self.fail(kind))
    }

    fn get_if_possible(&mut self) -> Option<u8> {
        let byte = self.input.bytes(self.cx.vm).get(self.at).copied()?;
        self.at += 1;
        Some(byte)
    }

    fn skip_whitespace(&mut self) -> Parsed<u8> {
        self.read(|cursor| cursor.skip_whitespace())
    }

    fn number(&mut self, first: u8) -> Parsed<Value> {
        Ok(match self.read(|cursor| cursor.number(first))? {
            Number::Fixnum(value) => value,
            Number::Integer(value) => self.cx.bigint(value),
            Number::Float(value) => self.cx.float(value),
        })
    }
    /// The literal LITERAL after its first letter, as RESULT. A following
    /// token character makes it a parse error.
    fn literal(&mut self, rest: &[u8], result: Value) -> Option<Value> {
        for &expected in rest {
            if self.get_if_possible() != Some(expected) { return None; }
        }
        match self.get_if_possible() {
            Some(c) if c.is_ascii_alphanumeric() || c == b'-' => None,
            Some(_) => { self.at -= 1; Some(result) }
            None => Some(result),
        }
    }
    /// An object key, after its opening quote, as the configured type wants.
    fn key(&mut self) -> Parsed<Value> {
        let bytes = self.read(|cursor| cursor.string())?;
        if self.conf.object == ObjectType::HashTable {
            return Ok(self.cx.make_string(bytes, true));
        }
        let name = std::str::from_utf8(&bytes).expect("validated UTF-8");
        Ok(if self.conf.object == ObjectType::Plist {
            self.cx.intern(&format!(":{name}"))
        } else {
            self.cx.intern(name)
        })
    }
    /// json_parse_object_member_value up to the value's first character.
    fn member_value(&mut self) -> Parsed<u8> {
        if self.skip_whitespace()? != b':' { return Err(self.fail("json-parse-error")); }
        self.skip_whitespace()
    }
    fn enter(&mut self) -> Parsed<()> {
        self.depth -= 1;
        if self.depth < 0 { return Err(self.fail("json-object-too-deep")); }
        Ok(())
    }
    fn array(&mut self, items: Vec<Value>) -> Value {
        match self.conf.array {
            ArrayType::Array => self.cx.vector_from(items),
            ArrayType::List => items.into_iter().rev().fold(Value::NIL, |tail, item| self.cx.cons(item, tail)),
        }
    }
    fn object(&mut self, members: Vec<(Value, Value)>) -> Parsed<Value> {
        Ok(match self.conf.object {
            ObjectType::HashTable => {
                let table = crate::hash::HashTable::new(crate::hash::Test::Equal, crate::hash::Weakness::None, members.len());
                let table = self.cx.vm.allocate_object(data::Object::HashTable(Box::new(table)));
                // A repeated key keeps its first slot and its last value.
                for (key, value) in members {
                    self.cx.vm.declaration_hash_put(table, key, value).map_err(Fault::Error)?;
                }
                table
            }
            ObjectType::Alist => members.into_iter().rev().fold(Value::NIL, |tail, (key, value)| {
                let pair = self.cx.cons(key, value);
                self.cx.cons(pair, tail)
            }),
            ObjectType::Plist => members.into_iter().rev().fold(Value::NIL, |tail, (key, value)| {
                let tail = self.cx.cons(value, tail);
                self.cx.cons(key, tail)
            }),
        })
    }
    fn scalar(&mut self, first: u8) -> Parsed<Value> {
        match first {
            b'"' => {
                let bytes = self.read(|cursor| cursor.string())?;
                Ok(self.cx.make_string(bytes, true))
            }
            b'0'..=b'9' | b'-' => self.number(first),
            b't' => self.literal(b"rue", Value::TRUE).ok_or_else(|| self.fail("json-parse-error")),
            b'f' => self.literal(b"alse", self.conf.false_).ok_or_else(|| self.fail("json-parse-error")),
            b'n' => self.literal(b"ull", self.conf.null).ok_or_else(|| self.fail("json-parse-error")),
            _ => Err(self.fail("json-parse-error")),
        }
    }
    /// json_parse: one value from the next non-whitespace character.
    fn parse(&mut self) -> Parsed<Value> {
        let mut open: Vec<Open> = Vec::new();
        let mut c = self.skip_whitespace()?;
        loop {
            // A quit drops the values parsed so far: nothing else holds them.
            if self.steps.tick() { self.cx.native_poll()?; }
            // A complete value, or None after opening a container.
            let value = match c {
                b'{' => {
                    c = self.skip_whitespace()?;
                    if c == b'}' {
                        Some(self.object(Vec::new())?)
                    } else {
                        self.enter()?;
                        if c != b'"' { return Err(self.fail("json-parse-error")); }
                        let key = self.key()?;
                        open.push(Open::Object(Vec::new(), key));
                        c = self.member_value()?;
                        None
                    }
                }
                b'[' => {
                    c = self.skip_whitespace()?;
                    if c == b']' {
                        Some(self.array(Vec::new()))
                    } else {
                        self.enter()?;
                        open.push(Open::Array(Vec::new()));
                        None
                    }
                }
                first => Some(self.scalar(first)?),
            };
            let Some(mut value) = value else { continue };
            // Hand the value to its container; close every container it ends.
            loop {
                let Some(top) = open.last_mut() else { return Ok(value) };
                match top {
                    Open::Array(items) => items.push(value),
                    Open::Object(members, key) => members.push((*key, value)),
                }
                c = self.skip_whitespace()?;
                let close = match open.last() { Some(Open::Array(_)) => b']', _ => b'}' };
                if c == close {
                    self.depth += 1;
                    value = match open.pop() {
                        Some(Open::Array(items)) => self.array(items),
                        Some(Open::Object(members, _)) => self.object(members)?,
                        None => unreachable!("open container"),
                    };
                    continue;
                }
                if c != b',' { return Err(self.fail("json-parse-error")); }
                c = self.skip_whitespace()?;
                if matches!(open.last(), Some(Open::Object(..))) {
                    if c != b'"' { return Err(self.fail("json-parse-error")); }
                    let next = self.key()?;
                    if let Some(Open::Object(_, key)) = open.last_mut() { *key = next; }
                    c = self.member_value()?;
                }
                break;
            }
        }
    }
}

impl Leaf<'_> {
    /// json_parse_args: keyword/value pairs, the first occurrence winning.
    fn json_config(&mut self, args: &[Value], object_types: bool) -> std::result::Result<Config, Fault> {
        let mut conf = Config { object: ObjectType::HashTable, array: ArrayType::Array, null: self.intern(":null"), false_: self.intern(":false") };
        if args.len() % 2 != 0 {
            let list = args.iter().rev().fold(Value::NIL, |tail, &v| self.cons(v, tail));
            return Err(Fault::Wrong("plistp", list));
        }
        let choice = |cx: &mut Self, message: &str, value: Value| {
            let error = cx.intern("error");
            let message = cx.string(message);
            let data = cx.cons(value, Value::NIL);
            Fault::Signal(error, cx.cons(message, data))
        };
        for pair in args.chunks(2).rev() {
            let (key, value) = (pair[0], pair[1]);
            if object_types && key == self.intern(":object-type") {
                conf.object = if value == self.intern("hash-table") { ObjectType::HashTable }
                    else if value == self.intern("alist") { ObjectType::Alist }
                    else if value == self.intern("plist") { ObjectType::Plist }
                    else { return Err(choice(self, "One of hash-table, alist or plist should be specified", value)) };
            } else if object_types && key == self.intern(":array-type") {
                conf.array = if value == self.intern("array") { ArrayType::Array }
                    else if value == self.intern("list") { ArrayType::List }
                    else { return Err(choice(self, "One of array or list should be specified", value)) };
            } else if key == self.intern(":null-object") {
                conf.null = value;
            } else if key == self.intern(":false-object") {
                conf.false_ = value;
            } else if object_types {
                return Err(choice(self, "One of :object-type, :array-type, :null-object or :false-object should be specified", value));
            } else {
                return Err(choice(self, "One of :null-object or :false-object should be specified", value));
            }
        }
        Ok(conf)
    }

    /// json_out_nest: at most 50 open containers.
    fn json_nest(Nest { depth, .. }: &mut Nest) -> std::result::Result<(), Fault> {
        *depth -= 1;
        if *depth < 0 { return Err(Fault::Error("Maximum JSON serialization depth exceeded".into())); }
        Ok(())
    }

    fn json_out_string(&self, out: &mut Vec<u8>, string: Value, skip: usize) -> std::result::Result<(), Fault> {
        let view = self.vm.str_view(string).ok_or_else(|| Fault::Wrong("stringp", string))?;
        out_string(out, view.bytes(), view.is_multibyte(), skip).ok_or_else(|| Fault::Wrong("json-value-p", string))
    }

    /// json_out_something.
    fn json_out(&mut self, out: &mut Vec<u8>, depth: &mut Nest, conf: &Config, v: Value) -> std::result::Result<(), Fault> {
        // A quit drops the bytes written so far: nothing else holds them.
        if depth.steps.tick() { self.native_poll()?; }
        if v == conf.null { out.extend_from_slice(b"null"); return Ok(()); }
        if v == conf.false_ { out.extend_from_slice(b"false"); return Ok(()); }
        if v == Value::TRUE { out.extend_from_slice(b"true"); return Ok(()); }
        if v == Value::NIL { out.extend_from_slice(b"{}"); return Ok(()); }
        if let Some(n) = v.integer_value() {
            out_fixnum(out, n);
            return Ok(());
        }
        match self.kind(v) {
            Kind::Bignum => {
                let Some(data::Object::Bignum(n)) = self.vm.object_if(v) else { unreachable!("bignum") };
                out.extend_from_slice(n.to_string().as_bytes());
            }
            Kind::String | Kind::Bytes => self.json_out_string(out, v, 0)?,
            Kind::Cons => self.json_out_cons(out, depth, conf, v)?,
            Kind::Float => {
                let Some(data::Object::Float(x)) = self.vm.object_if(v) else { unreachable!("float") };
                let x = *x;
                if !x.is_finite() {
                    let error = self.intern("error");
                    let message = self.string("JSON does not allow Inf or NaN");
                    let data = self.cons(v, Value::NIL);
                    return Err(Fault::Signal(error, self.cons(message, data)));
                }
                out.extend_from_slice(crate::numbers::print_float(x).as_bytes());
            }
            Kind::HashTable => self.json_out_table(out, depth, conf, v)?,
            Kind::Vector => self.json_out_vector(out, depth, conf, v)?,
            _ => return Err(Fault::Wrong("json-value-p", v)),
        }
        Ok(())
    }

    fn json_out_table(&mut self, out: &mut Vec<u8>, depth: &mut Nest, conf: &Config, object: Value) -> Parsed<()> {
        Self::json_nest(depth)?;
        out.push(b'{');
        let mut next = 0;
        loop {
            let Some(data::Object::HashTable(table)) = self.vm.object_if(object) else { unreachable!("hash table") };
            let Some(index) = table.next_used(next) else { break };
            let Some((key, value)) = table.entry(index) else { unreachable!("occupied hash slot") };
            if next > 0 { out.push(b','); }
            self.json_out_string(out, key, 0)?;
            out.push(b':');
            self.json_out(out, depth, conf, value)?;
            next = index + 1;
        }
        out.push(b'}');
        depth.depth += 1;
        Ok(())
    }

    fn json_out_vector(&mut self, out: &mut Vec<u8>, depth: &mut Nest, conf: &Config, object: Value) -> Parsed<()> {
        Self::json_nest(depth)?;
        out.push(b'[');
        for i in 0..self.vector_len(object)? {
            let Some(data::Object::Vector(items)) = self.vm.object_if(object) else { unreachable!("vector") };
            let item = items[i];
            if i > 0 { out.push(b','); }
            self.json_out(out, depth, conf, item)?;
        }
        out.push(b']');
        depth.depth += 1;
        Ok(())
    }

    /// json_out_object_cons: an alist or plist with symbol keys; for a
    /// repeated key the first value counts.
    fn json_out_cons(&mut self, out: &mut Vec<u8>, depth: &mut Nest, conf: &Config, object: Value) -> std::result::Result<(), Fault> {
        Self::json_nest(depth)?;
        out.push(b'{');
        let alist = self.pair(object).is_some_and(|(car, _)| self.pair(car).is_some());
        let mut seen = std::collections::HashSet::new();
        let mut walk = crate::annotations::TailWalk::new(object);
        let mut tail = object;
        while let Some((car, cdr)) = self.pair(tail) {
            let (key, value, next) = if alist {
                let (key, value) = self.pair(car).ok_or_else(|| Fault::Wrong("consp", car))?;
                (key, value, cdr)
            } else {
                let (value, next) = self.pair(cdr).ok_or_else(|| Fault::Wrong("consp", cdr))?;
                (car, value, next)
            };
            if self.kind(key) != Kind::Symbol { return Err(Fault::Wrong("symbolp", key)); }
            if seen.insert(key.0) {
                if seen.len() > 1 { out.push(b','); }
                let name = self.symbol_name(key)?;
                // A plist key's leading colon is elided.
                let skip = usize::from(!alist && name.len() > 1 && name.starts_with(':'));
                out_string(out, name.as_bytes(), true, skip).ok_or_else(|| Fault::Wrong("json-value-p", key))?;
                out.push(b':');
                self.json_out(out, depth, conf, value)?;
            }
            tail = next;
            if walk.cycle(tail) { return Err(Fault::Circular(tail)); }
        }
        if tail != Value::NIL { return Err(Fault::Wrong("listp", object)); }
        out.push(b'}');
        depth.depth += 1;
        Ok(())
    }

    /// json_serialize: OBJECT as UTF-8 bytes.
    pub fn json_serialize_bytes(&mut self, object: Value, args: &[Value]) -> std::result::Result<Vec<u8>, Fault> {
        let conf = self.json_config(args, false)?;
        let mut out = Vec::new();
        self.json_out(&mut out, &mut Nest { depth: 50, steps: super::quit_poll::Steps::default() }, &conf, object)?;
        Ok(out)
    }

    /// Parse INPUT, GNU internal bytes; the value and the bytes it used.
    fn json_parse(&mut self, input: Input, multibyte: bool, args: &[Value], whole: bool) -> std::result::Result<(Value, usize), Fault> {
        let conf = self.json_config(args, true)?;
        let mut parser = Parser { cx: self, input, at: 0, multibyte, depth: 10000, conf, steps: super::quit_poll::Steps::default() };
        let value = parser.parse()?;
        if whole && parser.read(|cursor| Ok(cursor.skip_whitespace_if_possible()))?.is_some() {
            return Err(parser.fail("json-trailing-content"));
        }
        Ok((value, parser.at))
    }

    pub fn json_parse_string(&mut self, string: Value, args: &[Value]) -> super::super::Out {
        let view = self.vm.str_view(string).ok_or_else(|| Fault::Wrong("stringp", string))?;
        Ok(self.json_parse(Input::String(string), view.is_multibyte(), args, true)?.0)
    }

    /// Fjson_parse_buffer: from point to the end of the accessible region;
    /// point moves past the value only on success.
    pub fn json_parse_buffer(&mut self, args: &[Value]) -> super::super::Out {
        let index = self.vm.buffer_index().map_err(Fault::Error)?;
        let (point, end, multibyte) = match &self.vm.objects[index] {
            data::Object::Buffer(b) => (b.point.0, b.accessible().end.0, true),
            data::Object::ByteBuffer(b) => (b.point.0, b.restriction.end.0, false),
            _ => unreachable!("buffer_index validates"),
        };
        let (value, used) = self.json_parse(Input::Buffer(index, point..end), multibyte, args, false)?;
        self.set_point_byte(point + used)?;
        Ok(value)
    }
}
