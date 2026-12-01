//! World builds: the startup phase (`crate::world`).
use super::*;

impl Leaf<'_> {
    pub(crate) fn startup_phase(&mut self, on: bool) {
        self.vm.startup_phase(on);
    }

    /// `symbol-plist`: a read of every property of SYMBOL, which startup
    /// makes an input.
    pub(crate) fn observed_symbol_plist(&mut self, symbol: Value) -> crate::prim::Out {
        if self.vm.tracking.is_some() {
            self.vm.tracked_property(symbol, None, crate::world::Access::Read, None);
        }
        self.symbol_plist(symbol)
    }

    /// The variable NAME's value read past the tracking, by a caller whose
    /// result this value does not decide; nil when void.
    pub(crate) fn untracked_variable(&mut self, name: &str) -> crate::prim::Out {
        let symbol = self.intern(name);
        let slot = self.symbol_slot(symbol)?;
        let value = self.vm.untracked(slot, |vm| vm.variable_value(slot)).map_err(Fault::Error)?;
        Ok(if value == Value::UNBOUND { Value::NIL } else { value })
    }

    /// The environment list NAME as its Rust owners read it: one named
    /// entry, which the host records, not a read of the tracked list.
    pub(crate) fn environment_list(&mut self, name: &str) -> crate::prim::Out {
        let symbol = self.intern(name);
        let slot = self.symbol_slot(symbol)?;
        let value = self.vm.untracked(slot, |vm| vm.variable_value(slot)).map_err(Fault::Error)?;
        if value == Value::UNBOUND { Err(Fault::VoidVariable(symbol)) } else { Ok(value) }
    }
}

/// A plist of ROWS, each key the keyword of its name.
fn plist(cx: &mut Leaf<'_>, rows: &[(&str, Value)]) -> Value {
    rows.iter().rev().fold(Value::NIL, |tail, &(key, value)| {
        let key = cx.intern(&format!(":{key}"));
        let tail = cx.cons(value, tail);
        cx.cons(key, tail)
    })
}

/// N as a fixnum, saturated.
fn count(n: u64) -> Value {
    Value::integer(i64::try_from(n).unwrap_or(i64::MAX).min(1 << 60)).unwrap_or(Value::NIL)
}

impl Leaf<'_> {
    /// Ask for live images in DIR of the world WORLD (`world::save`).
    pub(crate) fn live_image_start(&mut self, dir: std::path::PathBuf, world: [u8; 32]) {
        self.vm.live_image_ask(dir, world);
    }

    /// The live images' state, as `romacs--live-image-state' says it.
    pub(crate) fn live_image_state(&mut self) -> crate::prim::Out {
        self.vm.live_image_poll();
        let (asked, running, abandoned, why, last) = self.vm.live_image_state();
        let (why, last) = (why.map(str::to_owned), last.cloned());
        let why = why.map_or(Value::NIL, |why| self.string(&why));
        let last = match last {
            None => Value::NIL,
            Some(written) => self.written_plist(&written),
        };
        let flag = |on: bool| if on { Value::TRUE } else { Value::NIL };
        Ok(plist(self, &[("asked", flag(asked)), ("running", flag(running)), ("abandoned", count(abandoned)), ("why", why), ("last", last)]))
    }

    /// WRITTEN as a plist: its file, generation, key, length and pass.
    fn written_plist(&mut self, written: &crate::world::save::Written) -> Value {
        let quantiles = |times: &[u32]| {
            let mut times = times.to_vec();
            times.sort_unstable();
            let at = |q: f64| times.get(((times.len() as f64 - 1.0) * q).round() as usize).copied().map_or(Value::NIL, |us| count(u64::from(us)));
            [at(0.5), at(0.99), at(1.0)]
        };
        let steps = &written.pass.steps;
        let [p50, p99, max] = quantiles(steps);
        let [cpu50, cpu99, cpumax] = quantiles(&written.pass.cpu);
        let total: u64 = steps.iter().map(|&us| u64::from(us)).sum();
        let file = self.string(&written.path.to_string_lossy());
        let key: String = written.key.iter().map(|b| format!("{b:02x}")).collect();
        let key = self.string(&key);
        let slowest: Vec<Value> = written.pass.slowest.iter().map(|(us, began, ended)| {
            let mut path = |path: &[usize]| path.iter().rev().fold(Value::NIL, |tail, &at| self.cons(count(at as u64), tail));
            let (began, ended) = (path(began), path(ended));
            let tail = self.cons(ended, Value::NIL);
            let tail = self.cons(began, tail);
            self.cons(count(u64::from(*us)), tail)
        }).collect();
        let slowest = slowest.into_iter().rev().fold(Value::NIL, |tail, row| self.cons(row, tail));
        let pass = plist(self, &[("steps", count(steps.len() as u64)), ("slowest", slowest), ("copy-us", count(total)), ("p50-us", p50), ("p99-us", p99),
            ("max-us", max), ("cpu-p50-us", cpu50), ("cpu-p99-us", cpu99), ("cpu-max-us", cpumax), ("elapsed-ms", count(written.pass.elapsed.as_millis() as u64)),
            ("arena-used", count(written.pass.arena.0 as u64)), ("arena-held", count(written.pass.arena.1)),
            ("shared", count(written.pass.shared as u64)), ("tombstones", count(written.pass.tombstones.0 as u64)),
            ("tombstone-bytes", count(written.pass.tombstones.1 as u64)), ("write-ms", count(written.pass.written.as_millis() as u64))]);
        let at = written.at.duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64());
        let at = self.float(at);
        plist(self, &[("file", file), ("at", at), ("generation", count(u64::from(written.generation))), ("key", key),
            ("bytes", count(written.bytes as u64)), ("pass", pass)])
    }

    /// The symbols written since the write generation GENERATION ended
    /// (`Slots::advance`), but those EXCLUDE lists.
    pub(crate) fn live_image_written(&mut self, generation: u32, exclude: Value) -> crate::prim::Out {
        let mut excluded = std::collections::HashSet::new();
        let mut tail = exclude;
        while let Some((symbol, rest)) = self.pair(tail) {
            if let Some(slot) = self.symbol_index(symbol) { excluded.insert(slot); }
            tail = rest;
        }
        let written: Vec<usize> = self.vm.slots.iter().enumerate()
            .filter(|&(slot, cell)| cell.written_after(generation) && !excluded.contains(&slot)).map(|(slot, _)| slot).collect();
        Ok(written.into_iter().rev().fold(Value::NIL, |tail, slot| self.cons(Value::reference(slot + 1, 7), tail)))
    }
}

impl Leaf<'_> {
    /// `romacs--live-image-delta': (written SYMBOL...) or (stale SYMBOL WHY),
    /// nil without an image.
    pub(crate) fn live_image_delta(&mut self, exclude: Value) -> crate::prim::Out {
        let mut excluded = std::collections::HashSet::new();
        let mut tail = exclude;
        while let Some((symbol, rest)) = self.pair(tail) {
            if let Some(slot) = self.symbol_index(symbol) { excluded.insert(slot); }
            tail = rest;
        }
        self.vm.live_image_poll();
        let symbol = |slot: usize| Value::reference(slot + 1, 7);
        Ok(match self.vm.live_image_delta(&excluded) {
            None => Value::NIL,
            Some(Ok(slots)) => {
                let list = slots.into_iter().rev().fold(Value::NIL, |tail, slot| self.cons(symbol(slot), tail));
                let head = self.intern("written");
                self.cons(head, list)
            }
            Some(Err((slot, why))) => {
                let why = self.intern(match why {
                    crate::world::save::Stale::Function => "function",
                    crate::world::save::Stale::Local => "local",
                    crate::world::save::Stale::Special => "special",
                });
                let tail = self.cons(why, Value::NIL);
                let tail = self.cons(symbol(slot), tail);
                let head = self.intern("stale");
                self.cons(head, tail)
            }
        })
    }
}
