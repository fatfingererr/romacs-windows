//! Which Lisp values the store holds, for the VM's major collection: what
//! a head, its op log, an open transaction or a live snapshot names. A
//! node shared between versions is walked once, so the cost is the heads'
//! runs plus what changed since the oldest live snapshot.
//!
//! The VM frees a handle the walk did not report only when it was made
//! before the walk began: an op not applied yet may hold a newer one. A
//! buffer the store did not hand out through `Store::snapshot` or
//! `Rows::publish` (a plain clone, a removed head) and the sets in a
//! `Delta` the VM keeps are the holder's to walk, with `LiveWalk::buffer`.

use crate::buffer::Buffer;
use crate::ops::{Op, PropEdit};
use crate::props::{PropSet, Value};
use rustc_hash::FxHashSet;
use std::sync::{Arc, Weak};

/// The nodes a walk has met, by address, and how many it touched.
#[derive(Default)]
pub(crate) struct Seen {
    nodes: FxHashSet<usize>,
    touched: usize,
}

impl Seen {
    /// Whether the node at P is new to the walk; it is not, after.
    pub(crate) fn first<T: ?Sized>(&mut self, p: *const T) -> bool {
        self.touched += 1;
        self.nodes.insert(p.cast::<()>().addr())
    }
}

/// One walk over what the store holds: it calls its function on each
/// value it meets, a value of a shared node or set once.
pub struct LiveWalk<'a, V> {
    nodes: Seen,
    sets: Seen,
    f: &'a mut dyn FnMut(&V),
    /// The snapshots walked, held until the walk ends: an address it keeps
    /// must not be freed and reused by a node walked later.
    held: Vec<Arc<Buffer<V>>>,
}

impl<'a, V: Value> LiveWalk<'a, V> {
    /// A walk that reports each value to F.
    pub fn new(f: &'a mut dyn FnMut(&V)) -> Self {
        Self {
            nodes: Seen::default(),
            sets: Seen::default(),
            f,
            held: Vec::new(),
        }
    }

    /// How many nodes and sets the walk touched: what it cost.
    #[must_use]
    pub fn visits(&self) -> usize {
        self.nodes.touched + self.sets.touched
    }

    /// The values BUFFER names: its text properties and its log's ops.
    pub fn buffer(&mut self, buffer: &Buffer<V>) {
        let Self { nodes, sets, f, .. } = self;
        buffer
            .props
            .walk_new(nodes, &mut |set| props(sets, &mut **f, set));
        buffer
            .log
            .walk_new(nodes, &mut |(_, op)| op_values(sets, &mut **f, op));
    }

    /// The values OP carries.
    pub fn op(&mut self, op: &Op<V>) {
        op_values(&mut self.sets, &mut *self.f, op);
    }
}

fn op_values<V: Value>(sets: &mut Seen, f: &mut dyn FnMut(&V), op: &Op<V>) {
    match op {
        Op::Insert(ins) => ins.props.iter().for_each(|(_, set)| props(sets, f, set)),
        Op::Props {
            edit: PropEdit::Put { value, .. },
            ..
        } => f(value),
        Op::Props {
            edit: PropEdit::Set { runs },
            ..
        } => runs.iter().for_each(|(_, set)| props(sets, f, set)),
        _ => {}
    }
}

/// SET's values, unless the walk met its shared slice before.
fn props<V: Value>(sets: &mut Seen, f: &mut dyn FnMut(&V), set: &PropSet<V>) {
    if set.shared().is_some_and(|p| sets.first(p)) {
        set.props().iter().for_each(|p| f(&p.value));
    }
}

/// The snapshots handed out, held weakly: a live one's values are live.
pub(crate) struct Snapshots<V>(Vec<Weak<Buffer<V>>>);

impl<V> Default for Snapshots<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V: Value> Snapshots<V> {
    /// Hold SNAP weakly; the dead are dropped as the list doubles.
    pub(crate) fn register(&mut self, snap: &Arc<Buffer<V>>) {
        if self.0.len() == self.0.capacity() {
            self.0.retain(|w| w.strong_count() > 0);
        }
        self.0.push(Arc::downgrade(snap));
    }

    /// Walk the live snapshots and drop the dead. WALK holds each until
    /// it ends, so no address it keeps is freed meanwhile.
    pub(crate) fn walk(&mut self, walk: &mut LiveWalk<'_, V>) {
        let live: Vec<Arc<Buffer<V>>> = self.0.iter().filter_map(Weak::upgrade).collect();
        self.0.retain(|w| w.strong_count() > 0);
        for snap in &live {
            walk.buffer(snap);
        }
        walk.held.extend(live);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::Op;
    use crate::props::tests::V;
    use crate::props::{Key, Typed};
    use crate::store::{Store, TextId};
    use crate::text::Piece;

    const ID: TextId = TextId(1);

    /// A store holding one text of LEN bytes.
    fn store(len: usize) -> Store<V> {
        let mut store = Store::default();
        store.insert(ID, Buffer::new(&Piece::plain(&"x".repeat(len)), true));
        store
    }

    fn put(store: &mut Store<V>, at: usize, n: u32) {
        let op = Op::Props {
            range: at..at + 1,
            edit: PropEdit::Put {
                key: Key(1),
                value: V::N(n),
                typed: Typed::None,
            },
        };
        let mut place = store.head(ID).map(Buffer::whole).expect("held");
        assert!(matches!(store.apply(ID, op, &mut place), Some(Ok(_))));
    }

    /// Enough ops elsewhere that the log drops what came before.
    fn push_out_of_the_log(store: &mut Store<V>) {
        for k in 0..9_000 {
            put(store, 1, 1_000 + k % 7);
        }
    }

    fn reported(store: &mut Store<V>) -> (Vec<V>, usize) {
        let mut out = Vec::new();
        let mut report = |v: &V| out.push(v.clone());
        let mut walk = LiveWalk::new(&mut report);
        store.live_handles(&mut walk);
        let visits = walk.visits();
        (out, visits)
    }

    #[test]
    fn every_value_the_head_or_its_log_holds_is_reported() {
        let mut s = store(8);
        put(&mut s, 0, 1);
        put(&mut s, 0, 2);
        put(&mut s, 3, 3);
        let (values, _) = reported(&mut s);
        for n in [1, 2, 3] {
            assert!(values.contains(&V::N(n)), "{n}");
        }
        push_out_of_the_log(&mut s);
        let (values, _) = reported(&mut s);
        assert!(
            !values.contains(&V::N(1)),
            "overwritten, and out of the log"
        );
        assert!(values.contains(&V::N(2)) && values.contains(&V::N(3)));
    }

    #[test]
    fn a_value_only_a_dropped_snapshot_held_is_not_reported() {
        let mut s = store(8);
        put(&mut s, 0, 5);
        push_out_of_the_log(&mut s);
        let snap = s.snapshot(ID);
        put(&mut s, 0, 6);
        let (values, _) = reported(&mut s);
        assert!(values.contains(&V::N(5)) && values.contains(&V::N(6)));
        drop(snap);
        let (values, _) = reported(&mut s);
        assert!(!values.contains(&V::N(5)));
        assert!(values.contains(&V::N(6)));
    }

    #[test]
    fn nodes_two_snapshots_share_are_visited_once() {
        let mut s = store(20_000);
        for at in (0..20_000).step_by(2) {
            put(&mut s, at, u32::try_from(at).unwrap_or(0));
        }
        let (_, head) = reported(&mut s);
        let snaps: Vec<_> = (0..8)
            .map(|k| {
                put(&mut s, 2 * k + 1, 7);
                s.snapshot(ID)
            })
            .collect();
        let (_, all) = reported(&mut s);
        assert!(head > 10_000, "{head}");
        assert!(all - head < 8 * 100, "{head} alone, {all} with 8 snapshots");
        drop(snaps);
    }
}
