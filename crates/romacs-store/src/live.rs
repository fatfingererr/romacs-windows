//! A walk over the Lisp values a buffer holds, for tests: the reference
//! the counted handles are checked against. The VM roots a value while a
//! copy of it lives (its handle counts clones and drops), so production
//! walks nothing; the invariant below holds the counts to this walk.
//!
//! A node shared between versions is walked once. The walk holds a copy
//! of what it walked until it ends, so no address it remembers is freed
//! and reused by a node walked later.

use crate::buffer::Buffer;
use crate::ops::{Op, PropEdit};
use crate::props::{PropSet, Value};
use rustc_hash::FxHashSet;

/// The nodes a walk has met, by address.
#[derive(Default)]
pub(crate) struct Seen(FxHashSet<usize>);

impl Seen {
    /// Whether the node at P is new to the walk; it is not, after.
    pub(crate) fn first<T: ?Sized>(&mut self, p: *const T) -> bool {
        self.0.insert(p.cast::<()>().addr())
    }
}

/// One walk: it calls its function on each value it meets, a value of a
/// shared node or set once.
pub(crate) struct LiveWalk<'a, V> {
    nodes: Seen,
    sets: Seen,
    f: &'a mut dyn FnMut(&V),
    held: Vec<Buffer<V>>,
    held_ops: Vec<Op<V>>,
}

impl<'a, V: Value> LiveWalk<'a, V> {
    /// A walk that reports each value to F.
    pub(crate) fn new(f: &'a mut dyn FnMut(&V)) -> Self {
        Self {
            nodes: Seen::default(),
            sets: Seen::default(),
            f,
            held: Vec::new(),
            held_ops: Vec::new(),
        }
    }

    /// The values BUFFER names: its text properties and its log's ops.
    pub(crate) fn buffer(&mut self, buffer: &Buffer<V>) {
        let Self { nodes, sets, f, .. } = self;
        buffer
            .props
            .walk_new(nodes, &mut |set| props(sets, &mut **f, set));
        buffer
            .log
            .walk_new(nodes, &mut |(_, op)| op_values(sets, &mut **f, op));
        self.held.push(buffer.clone());
    }

    /// The values OP carries.
    pub(crate) fn op(&mut self, op: &Op<V>) {
        op_values(&mut self.sets, &mut *self.f, op);
        self.held_ops.push(op.clone());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Place;
    use crate::ops::{Insert, Op};
    use crate::props::{Key, Typed};
    use crate::rows::{Item, Row, Rows, load};
    use crate::store::{Store, TextId, Txn};
    use crate::text::Piece;
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    const ID: TextId = TextId(1);
    const KEY: Key = Key(1);
    /// The twin's handles: its id, plus this.
    const TWIN: u32 = 1_000;

    thread_local! {
        /// Live copies of each handle on this thread.
        static COUNTS: RefCell<Vec<i64>> = RefCell::new(vec![0; 2 * TWIN as usize]);
        /// Handle clones on this thread.
        static CLONES: Cell<usize> = const { Cell::new(0) };
    }

    /// A counted handle, as the VM's: making or cloning one adds a live
    /// copy, dropping one takes it away.
    #[derive(Debug, PartialEq)]
    enum H {
        Imm(u64),
        Keys(Vec<Key>),
        Handle(u32),
    }

    fn bump(id: u32, by: i64) {
        COUNTS.with(|c| c.borrow_mut()[id as usize] += by);
    }

    fn count(id: u32) -> i64 {
        COUNTS.with(|c| c.borrow()[id as usize])
    }

    fn clones() -> usize {
        CLONES.with(Cell::get)
    }

    /// The handles with a live copy, those below TWIN or the twin's.
    fn counted(twin: bool) -> Vec<u32> {
        let ids = if twin { TWIN..2 * TWIN } else { 0..TWIN };
        ids.filter(|&id| count(id) > 0).collect()
    }

    impl H {
        fn new(id: u32) -> Self {
            bump(id, 1);
            H::Handle(id)
        }
    }

    impl Clone for H {
        fn clone(&self) -> Self {
            match self {
                H::Imm(n) => H::Imm(*n),
                H::Keys(k) => H::Keys(k.clone()),
                H::Handle(id) => {
                    CLONES.with(|c| c.set(c.get() + 1));
                    H::new(*id)
                }
            }
        }
    }

    impl Drop for H {
        fn drop(&mut self) {
            if let H::Handle(id) = self {
                bump(*id, -1);
            }
        }
    }

    impl Value for H {
        fn is_nil(&self) -> bool {
            matches!(self, H::Keys(k) if k.is_empty())
        }
        fn key_list(keys: &[Key]) -> Self {
            H::Keys(keys.to_vec())
        }
        fn fixnum(n: u64) -> Self {
            H::Imm(n)
        }
    }

    fn set(id: u32) -> PropSet<H> {
        PropSet::default().put(KEY, &H::new(id), &Typed::None)
    }

    /// The handles WALKING reports, the walk dropped before they are read.
    fn walked(walking: impl FnOnce(&mut LiveWalk<'_, H>)) -> Vec<u32> {
        let mut ids = Vec::new();
        let mut report = |v: &H| {
            if let H::Handle(id) = v {
                ids.push(*id);
            }
        };
        walking(&mut LiveWalk::new(&mut report));
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// A deterministic stream of numbers below N.
    fn stream(seed: u64) -> impl FnMut(usize) -> usize {
        let mut s = seed;
        move |n| {
            s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(s >> 33).unwrap_or(0) % n
        }
    }

    /// A random edit, its handles OFF past their ids.
    fn random_op(next: &mut impl FnMut(usize) -> usize, len: usize, off: u32) -> Op<H> {
        let id = u32::try_from(next(40)).unwrap_or(0) + off;
        let a = next(len);
        let b = a + 1 + next((len - a).min(8));
        match next(4) {
            0 => Op::Props {
                range: a..b,
                edit: PropEdit::Put {
                    key: KEY,
                    value: H::new(id),
                    typed: Typed::None,
                },
            },
            1 => Op::Props {
                range: a..b,
                edit: PropEdit::Set {
                    runs: vec![(b - a, set(id))],
                },
            },
            2 => Op::Insert(Insert {
                at: a,
                piece: Piece::plain("yy"),
                props: vec![(2, set(id))],
                before_markers: false,
                moves_point: false,
            }),
            _ => Op::Delete {
                range: a..(a + 1).min(len),
                keep: false,
            },
        }
    }

    /// A store of one text, 64 bytes.
    fn store() -> Store<H> {
        let mut store = Store::default();
        store.insert(ID, Buffer::new(&Piece::plain(&"x".repeat(64)), true));
        store
    }

    fn whole(store: &Store<H>) -> Place {
        store.head(ID).map_or(Place::whole(0), Buffer::whole)
    }

    fn apply(store: &mut Store<H>, op: Op<H>) {
        let mut place = whole(store);
        assert!(matches!(store.apply(ID, op, &mut place), Some(Ok(_))));
    }

    /// What the walk finds in the store, its snapshots and an open
    /// transaction is exactly what the counts keep live.
    fn check(store: &Store<H>, snaps: &[Arc<Buffer<H>>], txn: Option<&Txn<H>>, twin: bool) {
        let found = walked(|w| {
            store
                .head(ID)
                .into_iter()
                .chain(snaps.iter().map(|s| &**s))
                .for_each(|b| w.buffer(b));
            if let Some(txn) = txn {
                w.buffer(txn.buffer());
                txn.ops().iter().for_each(|op| w.op(op));
            }
        });
        assert_eq!(counted(twin), found);
    }

    /// One random step on STORE (snapshots and transactions too) and the
    /// same edit on TWIN, which takes neither.
    fn step(
        next: &mut impl FnMut(usize) -> usize,
        (store, twin): (&mut Store<H>, &mut Store<H>),
        snaps: &mut Vec<Arc<Buffer<H>>>,
    ) {
        let len = store.head(ID).map_or(1, |b| b.text().len_bytes()).max(2) - 1;
        let seed = next(1 << 30) as u64;
        let op = |off| random_op(&mut stream(seed), len, off);
        match next(10) {
            0 => snaps.extend(store.snapshot(ID)),
            1 if !snaps.is_empty() => drop(snaps.swap_remove(next(snaps.len()))),
            2 => {
                let mut txn = store.begin(ID, whole(store)).expect("held");
                assert!(txn.apply(op(0)).is_ok());
                check(store, snaps, Some(&txn), false);
                if next(2) == 0 {
                    assert!(store.commit(txn).is_ok());
                    apply(twin, op(TWIN));
                }
            }
            3 => {
                for k in 0..3_000_u32 {
                    let n = k % 3;
                    let put = |off| Op::Props {
                        range: 0..1,
                        edit: PropEdit::Put {
                            key: KEY,
                            value: H::new(39 - n + off),
                            typed: Typed::None,
                        },
                    };
                    apply(store, put(0));
                    apply(twin, put(TWIN));
                }
            }
            _ => {
                apply(store, op(0));
                apply(twin, op(TWIN));
            }
        }
    }

    /// The counts keep live exactly what the walk finds, through edits,
    /// snapshots, transactions and log trims; with the snapshots gone they
    /// are a twin's that never took one, and with everything gone, zero.
    #[test]
    fn counted_handles_keep_live_exactly_what_the_store_holds() {
        let (mut main, mut twin) = (store(), store());
        let mut snaps = Vec::new();
        let mut next = stream(11);
        for _ in 0..300 {
            step(&mut next, (&mut main, &mut twin), &mut snaps);
            check(&main, &snaps, None, false);
            check(&twin, &[], None, true);
        }
        snaps.clear();
        for id in 0..TWIN {
            assert_eq!(count(id), count(id + TWIN), "handle {id}");
        }
        drop((main, twin));
        assert!(counted(false).is_empty() && counted(true).is_empty());
    }

    /// A walk keeps alive what it walked, until it ends: a buffer it was
    /// lent and dropped after cannot be freed and its address reused.
    #[test]
    fn a_walk_holds_what_it_walked_until_it_ends() {
        let mut b = Buffer::new(&Piece::plain("ab"), true);
        let mut place = b.whole();
        let op = Op::Props {
            range: 0..1,
            edit: PropEdit::Set {
                runs: vec![(1, set(7))],
            },
        };
        assert!(b.apply(op, &mut place).is_ok());
        let mut report = |_: &H| {};
        let mut walk = LiveWalk::new(&mut report);
        walk.buffer(&b);
        drop(b);
        assert!(count(7) > 0);
        drop(walk);
        assert_eq!(count(7), 0);
    }

    fn row(text: &str, id: u32, token: u64) -> Item<H> {
        Item::Row(Row {
            text: text.to_owned(),
            runs: vec![(1, set(id))],
            token: Some(token),
        })
    }

    /// A reader's text keeps its values live past a log trim, the slot's
    /// replacement and the writer's teardown, whether it loaded before or
    /// first loads after; once every reader lets go, nothing is.
    #[test]
    fn a_reader_keeps_its_values_past_the_writers_teardown() {
        let mut rows = Rows::open(Key(30), &[row("started", 5, 1)]).expect("opens");
        let slot = rows.slot();
        let before = load(&slot);
        rows.replace(1, &[row("ended", 6, 1)]).expect("row 1");
        for k in 0..9_000 {
            rows.append(&[row("x", 7 + k % 2, 2 + u64::from(k))])
                .expect("appends");
        }
        assert!(rows.head().since(before.version()).is_none(), "trimmed");
        rows.publish();
        let both = |after: &Buffer<H>| {
            walked(|w| {
                w.buffer(&before);
                w.buffer(after);
            })
        };
        assert_eq!(counted(false), both(rows.head()));
        drop(rows);
        let after = load(&slot);
        assert_eq!(counted(false), both(&after));
        assert!(count(5) > 0 && count(6) > 0);
        drop((before, after, slot));
        assert!(counted(false).is_empty());
    }

    /// What a snapshot, a publish and a put under a held snapshot clone:
    /// no handle for the first two, and for the put only the sets it
    /// makes, whatever the text's runs.
    #[test]
    fn a_handle_is_cloned_only_when_a_set_or_an_op_is_made() {
        let mut s = Store::default();
        s.insert(ID, Buffer::new(&Piece::plain(&"x".repeat(20_000)), true));
        for at in (0..20_000).step_by(2) {
            let op = Op::Props {
                range: at..at + 1,
                edit: PropEdit::Set {
                    runs: vec![(1, set(u32::try_from(at % 900).unwrap_or(0)))],
                },
            };
            apply(&mut s, op);
        }
        let before = clones();
        let snap = s.snapshot(ID);
        assert_eq!(clones(), before, "a snapshot");
        let put = |at| Op::Props {
            range: at..at + 1,
            edit: PropEdit::Put {
                key: Key(2),
                value: H::new(901),
                typed: Typed::None,
            },
        };
        apply(&mut s, put(4_000));
        assert!(clones() - before <= 2, "{} for one put", clones() - before);
        drop(snap);
        let mut rows = Rows::open(Key(30), &[row("a", 5, 1)]).expect("opens");
        rows.append(&[row("b", 6, 2)]).expect("appends");
        let before = clones();
        rows.publish();
        assert_eq!(clones(), before, "a publish");
    }
}
