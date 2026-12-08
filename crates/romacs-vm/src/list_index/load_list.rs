//! `current-load-list`'s cursor: whether the list ends in a file's name,
//! known below the head last asked about. The list grows only at its head,
//! so only the cells consed on since are walked, where GNU walks the whole
//! list each time; its cells are watched, so a `setcar` or `setcdr` into
//! one walks it whole again.
use super::{Kind, Stamp};
use crate::{Value, Vm};

pub(crate) struct LoadList {
    head: Value,
    ends_in_file: bool,
    stamp: Stamp,
    cells: Vec<Value>,
}

impl Vm {
    /// Whether LIST, `current-load-list`, ends in a file's name: outside a
    /// load, a `require` is a dependency only then.
    pub(crate) fn load_list_ends_in_file(&mut self, list: Value) -> bool {
        let stamp = self.list_stamp(Kind::LoadList);
        let (mut cursor, current) = match self.list_indexes.load_list.take() {
            Some(cursor) if cursor.stamp == stamp => (cursor, true),
            stale => {
                let mut cells = stale.map(|cursor| cursor.cells).unwrap_or_default();
                self.unwatch_values(&mut cells, Kind::LoadList);
                (LoadList { head: Value::NIL, ends_in_file: false, stamp, cells }, false)
            }
        };
        let (mut tail, mut ends_in_file) = (list, false);
        for _ in 0..self.list_limit() {
            if current && tail == cursor.head && tail != Value::NIL {
                ends_in_file = cursor.ends_in_file;
                break;
            }
            let Some((entry, rest)) = self.cons_pair_if(tail) else { break };
            self.watch_value(tail, Kind::LoadList);
            cursor.cells.push(tail);
            ends_in_file = rest == Value::NIL && self.source_string(entry).is_ok();
            tail = rest;
        }
        (cursor.head, cursor.ends_in_file, cursor.stamp) = (list, ends_in_file, self.list_stamp(Kind::LoadList));
        self.list_indexes.load_list = Some(cursor);
        ends_in_file
    }
}
