//! Owner turns from Lisp (`crate::owner_heaps`).
use super::{Fault, Leaf};
use crate::Value;

type Out = std::result::Result<Value, Fault>;

impl Leaf<'_> {
    /// `Vm::owner_turn_open`: the turn's heap.
    pub(crate) fn owner_turn_open(&mut self) -> Out {
        let heap = self.vm.owner_turn_open().map_err(Fault::Error)?;
        Value::integer(i64::from(heap)).map_err(Fault::Error)
    }
    /// `Vm::owner_turn_close`.
    pub(crate) fn owner_turn_close(&mut self) -> Out {
        self.vm.owner_turn_close().map_err(Fault::Error)?;
        Ok(Value::NIL)
    }
    /// `Vm::owner_heaps_totals`, as a list.
    pub(crate) fn owner_heaps_totals(&mut self) -> Out {
        let mut list = Value::NIL;
        for n in self.vm.owner_heaps_totals().into_iter().rev() {
            let n = Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(Fault::Error)?;
            list = self.vm.alloc_cons(n, list);
        }
        Ok(list)
    }
}

#[cfg(feature = "owner-heaps-count")]
impl Leaf<'_> {
    /// `owner_census::take`, for Lisp: (SLOTS . WORLD), SLOTS each slot an
    /// owner's turn wrote, as (NAME . WRITES), most written first; WORLD
    /// each kind of world holder its turns stored into, as (KIND HOLDERS
    /// STORES).
    pub(crate) fn owner_census(&mut self) -> Out {
        let (slots, world) = crate::owner_census::take();
        let mut slots: Vec<(String, u64)> = slots.into_iter().map(|(i, n)| (self.vm.symbol_names[i].to_string(), n)).collect();
        slots.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut kinds: std::collections::BTreeMap<&'static str, (u64, u64)> = std::collections::BTreeMap::new();
        for ((table, i), n) in world {
            let kind = match table {
                t if t.ends_with("Object") => crate::prim::type_name(self.vm, Value::reference(i + 1, 0)),
                t if t.ends_with("Closure") => "closure",
                t if t.starts_with('(') => "cons",
                _ => "cell",
            };
            let entry = kinds.entry(kind).or_default();
            entry.0 += 1;
            entry.1 += n;
        }
        let number = |n: u64| Value::integer(i64::try_from(n).unwrap_or(i64::MAX)).map_err(Fault::Error);
        let mut world_list = Value::NIL;
        for (kind, (holders, stores)) in kinds.into_iter().rev() {
            let name = self.vm.make_lisp_string(kind.as_bytes().to_vec(), true);
            let row = [name, number(holders)?, number(stores)?].into_iter().rev().fold(Value::NIL, |tail, v| self.vm.alloc_cons(v, tail));
            world_list = self.vm.alloc_cons(row, world_list);
        }
        let mut slot_list = Value::NIL;
        for (name, n) in slots.into_iter().rev() {
            let name = self.vm.make_lisp_string(name.into_bytes(), true);
            let pair = self.vm.alloc_cons(name, number(n)?);
            slot_list = self.vm.alloc_cons(pair, slot_list);
        }
        Ok(self.vm.alloc_cons(slot_list, world_list))
    }
}
