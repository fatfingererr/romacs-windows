//! The timer lists' indexes: each cell by when its timer fires, the cell
//! before it, and each timer's cell, so `timer--activate` finds its place
//! and `cancel-timer` its cell in a lookup. Made only of a list that is
//! sorted, of distinct timers in private cells; any other list is walked as
//! GNU walks it. The cells and the timers are watched: a store into one, a
//! new time say, makes the index again; a slot no index orders by, the
//! triggered flag say, is set through `timer_flags_kept`.
use super::{Kind, Stamp};
use crate::data::Object;
use crate::{Value, Vm};
use std::collections::{BTreeMap, HashMap};

/// When the timer of FIELDS, a `timer.el` vector's, fires, in picoseconds
/// since the epoch: its (HIGH LOW USEC PSEC) exactly, as
/// `timer--time-less-p` compares them, its triggered flag aside. None for
/// anything but a timer of fixnum fields, of 10 slots or an old `.elc`'s 9
/// (`timerp`).
pub(crate) fn timer_picos(fields: &[Value]) -> Option<i128> {
    if !(9..=10).contains(&fields.len()) {
        return None;
    }
    let field = |k: usize| fields[k].integer_value().map(i128::from);
    let seconds = field(1)?.checked_mul(65536)?.checked_add(field(2)?)?;
    seconds.checked_mul(1_000_000)?.checked_add(field(3)?)?.checked_mul(1_000_000)?.checked_add(field(8)?)
}

pub(crate) struct TimerIndex {
    head: Value,
    stamp: Stamp,
    /// Each cell by (picoseconds, place among the timers firing then).
    order: BTreeMap<(i128, i64), Value>,
    /// Each cell's key in `order`, and the cell before it (nil for the head).
    cells: HashMap<u64, ((i128, i64), Value)>,
    /// Each timer's cell.
    timers: HashMap<u64, Value>,
    watched: Vec<Value>,
}

/// What the index of `timer-idle-list` when IDLE, else `timer-list`, watches as.
fn kind(idle: bool) -> Kind {
    if idle { Kind::IdleTimers } else { Kind::Timers }
}

impl Vm {
    fn timer_time(&self, timer: Value) -> Option<i128> {
        match self.object_if(timer) {
            Some(Object::Vector(fields)) => timer_picos(fields),
            _ => None,
        }
    }
    /// The index of LIST, `timer-idle-list` when IDLE else `timer-list`,
    /// made again unless current; None when LIST cannot have one.
    fn timer_index(&mut self, idle: bool, list: Value) -> Option<&mut TimerIndex> {
        let slot = usize::from(idle);
        let index = match self.list_indexes.timers[slot].take() {
            Some(index) if index.stamp == self.list_stamp(kind(idle)) && index.head == list => Some(index),
            stale => self.index_timers(kind(idle), list, stale),
        };
        self.list_indexes.timers[slot] = index;
        self.list_indexes.timers[slot].as_mut()
    }
    fn index_timers(&mut self, kind: Kind, list: Value, stale: Option<TimerIndex>) -> Option<TimerIndex> {
        let mut watched = stale.map(|index| index.watched).unwrap_or_default();
        self.unwatch_values(&mut watched, kind);
        let mut index = TimerIndex { head: list, stamp: Stamp::default(), order: BTreeMap::new(), cells: HashMap::new(), timers: HashMap::new(), watched };
        let (mut tail, mut previous, mut latest) = (list, Value::NIL, i128::MIN);
        for place in 0..=i64::try_from(self.list_limit()).ok()? {
            if tail == Value::NIL {
                for &v in &index.watched { self.watch_value(v, kind); }
                index.stamp = self.list_stamp(kind);
                return Some(index);
            }
            let (timer, rest) = self.cons_pair_if(tail)?;
            let time = self.timer_time(timer).filter(|&time| time >= latest)?;
            if self.watched_entry(tail).is_none() || index.timers.insert(timer.0, tail).is_some() {
                return None;
            }
            index.order.insert((time, place), tail);
            index.cells.insert(tail.0, ((time, place), previous));
            index.watched.extend([tail, timer]);
            (previous, latest, tail) = (tail, time, rest);
        }
        None
    }
    /// Where TIMER goes in LIST (see `timer_index`): the cell of the last
    /// timer firing before it, nil when it goes first; None when LIST has
    /// no index or TIMER is no timer.
    pub(crate) fn timer_place(&mut self, idle: bool, list: Value, timer: Value) -> Option<Value> {
        let time = self.timer_time(timer)?;
        let index = self.timer_index(idle, list)?;
        Some(index.order.range(..(time, i64::MIN)).next_back().map_or(Value::NIL, |(_, &cell)| cell))
    }
    /// TIMER went into CELL, after PREVIOUS and before NEXT, at `timer_place`:
    /// HEAD is the list now.
    pub(crate) fn timer_inserted(&mut self, idle: bool, timer: Value, [cell, previous, next, head]: [Value; 4]) {
        let Some(time) = self.timer_time(timer) else { return };
        self.watch_value(cell, kind(idle));
        self.watch_value(timer, kind(idle));
        let stamp = self.list_stamp(kind(idle));
        let Some(index) = self.list_indexes.timers[usize::from(idle)].as_mut() else { return };
        let place = index.order.range((time, i64::MIN)..=(time, i64::MAX)).next().map_or(0, |(&(_, place), _)| place - 1);
        index.order.insert((time, place), cell);
        index.cells.insert(cell.0, ((time, place), previous));
        if let Some(after) = index.cells.get_mut(&next.0) { after.1 = cell; }
        index.timers.insert(timer.0, cell);
        index.watched.extend([cell, timer]);
        (index.head, index.stamp) = (head, stamp);
    }
    /// TIMER's cell in LIST and the cell before it (nil when the head),
    /// both nil when TIMER is not in LIST; None when LIST has no index.
    pub(crate) fn timer_cell(&mut self, idle: bool, list: Value, timer: Value) -> Option<(Value, Value)> {
        let index = self.timer_index(idle, list)?;
        let Some(&cell) = index.timers.get(&timer.0) else { return Some((Value::NIL, Value::NIL)) };
        Some((cell, index.cells[&cell.0].1))
    }
    /// TIMER's CELL, before NEXT, left the list at `timer_cell`: HEAD is
    /// the list now.
    pub(crate) fn timer_removed(&mut self, idle: bool, timer: Value, [cell, next, head]: [Value; 3]) {
        self.unwatch_values(&mut vec![cell, timer], kind(idle));
        let stamp = self.list_stamp(kind(idle));
        let Some(index) = self.list_indexes.timers[usize::from(idle)].as_mut() else { return };
        let Some((key, previous)) = index.cells.remove(&cell.0) else { return };
        index.order.remove(&key);
        index.timers.remove(&timer.0);
        if let Some(after) = index.cells.get_mut(&next.0) { after.1 = previous; }
        (index.head, index.stamp) = (head, stamp);
    }
    /// Whether the indexes of `timer-list` and `timer-idle-list` are
    /// current, for `timer_flags_kept`.
    pub(crate) fn timer_indexes_current(&self) -> [bool; 2] {
        [false, true].map(|idle| {
            let index = self.list_indexes.timers[usize::from(idle)].as_ref();
            index.is_some_and(|index| index.stamp == self.list_stamp(kind(idle)))
        })
    }
    /// A store into a timer's slot that no index orders by was made: the
    /// indexes CURRENT before it stay current.
    pub(crate) fn timer_flags_kept(&mut self, current: [bool; 2]) {
        for idle in [false, true] {
            let stamp = self.list_stamp(kind(idle));
            if let Some(index) = self.list_indexes.timers[usize::from(idle)].as_mut().filter(|_| current[usize::from(idle)]) {
                index.stamp = stamp;
            }
        }
    }
}
