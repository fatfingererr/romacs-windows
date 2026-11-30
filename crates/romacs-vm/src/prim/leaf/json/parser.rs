//! Build Lisp values from the shared scanner without holding a heap borrow
//! across allocation. A leaf cannot collect or enter Lisp, so its temporary
//! values remain valid until it returns, including across native quit polls.
use super::{ArrayType, Config, Fault, Leaf, ObjectType, Parsed};
use crate::{Value, Vm, data};
use romacs_json::scanner::{Error, ErrorKind, Event, EventKind, NumberKind, Scanner};
use std::hash::BuildHasher;
use std::ops::Range;

/// A string or the accessible suffix of a buffer, still in its owner.
pub(super) enum Input {
    String(Value),
    Buffer(usize, Range<usize>),
}

impl Input {
    fn bytes<'a>(&self, vm: &'a Vm) -> &'a [u8] {
        match self {
            Self::String(value) => match vm.object_if(*value) {
                Some(data::Object::String(text) | data::Object::RawString(text)) => text.bytes(),
                Some(data::Object::Bytes(bytes)) => bytes,
                _ => vm
                    .string_value(*value)
                    .expect("validated JSON image string")
                    .as_bytes(),
            },
            Self::Buffer(index, range) => match &vm.objects[*index] {
                data::Object::Buffer(buffer) => &buffer.bytes()[range.clone()],
                data::Object::ByteBuffer(buffer) => &buffer.bytes[range.clone()],
                _ => unreachable!("validated JSON buffer"),
            },
        }
    }
}

/// Only symbols can be shared this way. Hash table keys are independently
/// allocated mutable Lisp strings. Memoize the raw spelling by span, with a
/// byte comparison on every hit; alternate spellings intern the same symbol.
#[derive(Default)]
struct Keys {
    seed: foldhash::fast::RandomState,
    symbols: crate::HashMap<u64, (Range<usize>, Value)>,
    name: Vec<u8>,
}

struct Parser<'l, 'a> {
    cx: &'l mut Leaf<'a>,
    input: Input,
    multibyte: bool,
    conf: Config,
    scanner: Scanner,
    values: Vec<Value>,
    containers: Vec<usize>,
    keys: Keys,
}

impl Parser<'_, '_> {
    /// json_signal_error: (ERROR LINE nil POSITION) at the cursor the
    /// scanner reached. A multibyte caller's position counts characters.
    fn fail(&mut self, Error { kind, position }: Error) -> Fault {
        let name = match kind {
            ErrorKind::Eof => "json-end-of-file",
            ErrorKind::Syntax => "json-parse-error",
            ErrorKind::Trailing => "json-trailing-content",
            ErrorKind::Utf8 => "json-utf8-decode-error",
            ErrorKind::Escape => "json-escape-sequence-error",
            ErrorKind::Surrogate => "json-invalid-surrogate-error",
            ErrorKind::Depth => "json-object-too-deep",
            ErrorKind::NumberRange => "json-number-out-of-range-error",
        };
        let before = &self.input.bytes(self.cx.vm)[..position];
        let line = before.iter().filter(|&&c| c == b'\n').count() as i64 + 1;
        let position = if self.multibyte {
            before.iter().filter(|&&c| c & 0xc0 != 0x80).count()
        } else {
            before.len()
        } as i64;
        let condition = self.cx.intern(name);
        let data = self
            .cx
            .cons(Value::integer(position).expect("json position"), Value::NIL);
        let data = self.cx.cons(Value::NIL, data);
        let data = self.cx.cons(Value::integer(line).expect("json line"), data);
        Fault::Signal(condition, data)
    }

    fn string(&mut self, event: Event, escaped: bool) -> Value {
        let start = event.start + 1;
        let inside = &self.input.bytes(self.cx.vm)[start..event.end - 1];
        let mut bytes = Vec::with_capacity(inside.len());
        copy_string(inside, escaped, &mut bytes);
        self.cx.make_string(bytes, true)
    }

    fn key(&mut self, event: Event, escaped: bool) -> Value {
        if self.conf.object == ObjectType::HashTable {
            return self.string(event, escaped);
        }
        let span = event.start + 1..event.end - 1;
        let input = self.input.bytes(self.cx.vm);
        let raw = &input[span.clone()];
        let hash = self.keys.seed.hash_one(raw);
        if let Some((old, symbol)) = self.keys.symbols.get(&hash)
            && &input[old.clone()] == raw
        {
            return *symbol;
        }
        self.keys.name.clear();
        if self.conf.object == ObjectType::Plist {
            self.keys.name.push(b':');
        }
        copy_string(raw, escaped, &mut self.keys.name);
        let name = std::str::from_utf8(&self.keys.name).expect("validated JSON key");
        let symbol = self.cx.intern(name);
        self.keys.symbols.insert(hash, (span, symbol));
        symbol
    }

    fn number(&mut self, event: Event, kind: NumberKind) -> Parsed<Value> {
        let bytes = &self.input.bytes(self.cx.vm)[event.start..event.end];
        if kind == NumberKind::Integer {
            return Ok(if let Some(value) = fixnum(bytes) {
                value
            } else {
                self.cx.bigint(
                    num_bigint::BigInt::parse_bytes(bytes, 10).expect("validated JSON integer"),
                )
            });
        }
        let text = std::str::from_utf8(bytes).expect("validated JSON number");
        let value: f64 = text.parse().expect("validated JSON float");
        if !value.is_finite() {
            return Err(self.fail(Error {
                kind: ErrorKind::NumberRange,
                position: event.end,
            }));
        }
        Ok(self.cx.float(value))
    }

    fn array(&mut self, start: usize) -> Value {
        match self.conf.array {
            ArrayType::Array if start == self.values.len() => self.cx.json_empty_vector(),
            ArrayType::Array => self.cx.vector(&self.values[start..]),
            ArrayType::List => self.values[start..]
                .iter()
                .rev()
                .fold(Value::NIL, |tail, &item| self.cx.cons(item, tail)),
        }
    }

    fn object(&mut self, start: usize) -> Parsed<Value> {
        let (members, _) = self.values[start..].as_chunks::<2>();
        Ok(match self.conf.object {
            ObjectType::HashTable => {
                let table = self
                    .cx
                    .vm
                    .table_from_json(members)
                    .map_err(|fault| match fault {
                        crate::hash::HashFault::Internal(message) => Fault::Error(message),
                        _ => unreachable!("equality of JSON strings"),
                    })?;
                self.cx
                    .vm
                    .allocate_object(data::Object::HashTable(Box::new(table)))
            }
            ObjectType::Alist => members
                .iter()
                .rev()
                .fold(Value::NIL, |tail, &[key, value]| {
                    let pair = self.cx.cons(key, value);
                    self.cx.cons(pair, tail)
                }),
            ObjectType::Plist => members
                .iter()
                .rev()
                .fold(Value::NIL, |tail, &[key, value]| {
                    let tail = self.cx.cons(value, tail);
                    self.cx.cons(key, tail)
                }),
        })
    }

    fn add(&mut self, event: Event) -> Parsed<()> {
        let value = match event.kind {
            EventKind::ArrayStart | EventKind::ObjectStart => {
                self.containers.push(self.values.len());
                return Ok(());
            }
            EventKind::ArrayEnd | EventKind::ObjectEnd => {
                let start = self.containers.pop().expect("scanner's open container");
                let result = if event.kind == EventKind::ArrayEnd {
                    self.array(start)
                } else {
                    self.object(start)?
                };
                self.values.truncate(start);
                result
            }
            EventKind::Key(flags) => self.key(event, flags.escaped),
            EventKind::String(flags) => self.string(event, flags.escaped),
            EventKind::Number(kind) => self.number(event, kind)?,
            EventKind::True => Value::TRUE,
            EventKind::False => self.conf.false_,
            EventKind::Null => self.conf.null,
        };
        self.values.push(value);
        Ok(())
    }

    fn parse(&mut self, whole: bool) -> Parsed<(Value, usize)> {
        let mut steps = super::super::quit_poll::Steps::default();
        loop {
            if steps.tick() {
                self.cx.native_poll()?;
            }
            let event = self
                .scanner
                .next(self.input.bytes(self.cx.vm))
                .map_err(|error| self.fail(error))?;
            let Some(event) = event else { break };
            self.add(event)?;
        }
        if whole {
            self.scanner
                .finish(self.input.bytes(self.cx.vm))
                .map_err(|error| self.fail(error))?;
        }
        Ok((
            self.values.pop().expect("one scanned value"),
            self.scanner.position(),
        ))
    }
}

fn copy_string(inside: &[u8], escaped: bool, output: &mut Vec<u8>) {
    if escaped {
        romacs_json::strings::decode_string(inside, output).expect("validated JSON string");
    } else {
        output.extend_from_slice(inside);
    }
}

fn fixnum(bytes: &[u8]) -> Option<Value> {
    let (negative, digits) = bytes
        .strip_prefix(b"-")
        .map_or((false, bytes), |digits| (true, digits));
    let mut n: i64 = 0;
    for &digit in digits {
        n = n.checked_mul(10)?.checked_add(i64::from(digit - b'0'))?;
    }
    Value::fixnum(if negative { -n } else { n })
}

pub(super) fn parse(
    cx: &mut Leaf<'_>,
    input: Input,
    multibyte: bool,
    conf: Config,
    whole: bool,
) -> Parsed<(Value, usize)> {
    Parser {
        cx,
        input,
        multibyte,
        conf,
        scanner: Scanner::new(10_000),
        values: Vec::with_capacity(16),
        containers: Vec::new(),
        keys: Keys::default(),
    }
    .parse(whole)
}
