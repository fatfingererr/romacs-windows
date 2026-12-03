//! What a transaction holds: its edits are its own until it commits, so an
//! abandoned one frees them (S15), and forking a log shares what earlier
//! ops carry (S16). `H` counts its holders by its `Arc`.

use romacs_store::rows::follow;
use romacs_store::{
    Buffer, Insert, Key, Op, Piece, PropEdit, PropSet, Store, TextId, Typed, Value,
};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
struct H(Option<Arc<()>>);

impl PartialEq for H {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl Value for H {
    fn is_nil(&self) -> bool {
        self.0.is_none()
    }
    fn key_list(_: &[Key]) -> Self {
        Self::default()
    }
    fn fixnum(_: u64) -> Self {
        Self::default()
    }
}

const ID: TextId = TextId(1);
const KEY: Key = Key(1);

fn head(s: &Store<H>) -> &Buffer<H> {
    s.head(ID).expect("held")
}

fn store() -> Store<H> {
    let mut s = Store::default();
    s.insert(
        ID,
        Buffer::new(&Piece::plain("abcdefghijklmnopqrstuvwxyz"), true),
    );
    s
}

fn apply(s: &mut Store<H>, op: Op<H>) {
    let mut p = head(s).whole();
    assert!(s.apply(ID, op, &mut p).is_some_and(|r| r.is_ok()));
}

fn put(h: &Arc<()>) -> Op<H> {
    Op::Props {
        range: 0..1,
        edit: PropEdit::Put {
            key: KEY,
            value: H(Some(Arc::clone(h))),
            typed: Typed::None,
        },
    }
}

fn insert(at: usize, piece: Piece, with: Option<&Arc<()>>) -> Op<H> {
    let len = piece.text.len();
    let props: Vec<_> = with
        .map(|h| {
            (
                len,
                PropSet::default().put(KEY, &H(Some(Arc::clone(h))), &Typed::None),
            )
        })
        .into_iter()
        .collect();
    Op::Insert(Insert {
        at,
        piece,
        props: props.into(),
        before_markers: false,
        moves_point: false,
    })
}

fn empty() -> Op<H> {
    Op::Props {
        range: 0..0,
        edit: PropEdit::Remove {
            keys: Arc::from([]),
        },
    }
}

/// Holders of H besides the test's own.
fn holders(h: &Arc<()>) -> usize {
    Arc::strong_count(h) - 1
}

/// Some edits first, so the open chunk the transaction shares is partly
/// written; then, with and without a snapshot of the idle head held, an
/// abandoned put leaves no holder of its value.
#[test]
fn an_abandoned_transaction_frees_its_values() {
    for snapshot in [false, true] {
        let mut s = store();
        for _ in 0..5 {
            apply(&mut s, empty());
        }
        let snap = snapshot.then(|| s.snapshot(ID));
        let h = Arc::new(());
        let mut t = s.begin(ID, head(&s).whole()).expect("begins");
        assert!(t.apply(put(&h)).is_ok());
        assert!(t.buffer().props_at(0).get(KEY).is_some());
        drop(t);
        assert_eq!(holders(&h), 0, "snapshot held: {snapshot}");
        assert!(head(&s).since(5).is_some_and(|ops| ops.is_empty()));
        apply(&mut s, empty());
        assert_eq!(holders(&h), 0, "after the head's next edit");
        drop((s, snap));
    }
}

/// A 4 MiB insert abandoned: nothing keeps its text, snapshot or not.
#[test]
fn an_abandoned_bulk_insert_keeps_no_page() {
    for snapshot in [false, true] {
        let mut s = store();
        apply(&mut s, empty());
        let snap = snapshot.then(|| s.snapshot(ID));
        let piece = Piece::plain(&"x".repeat(4 << 20));
        let page = Arc::downgrade(&piece.text);
        let mut t = s.begin(ID, head(&s).whole()).expect("begins");
        assert!(t.apply(insert(0, piece, None)).is_ok());
        drop(t);
        assert_eq!(head(&s).text().len_bytes(), 26);
        assert_eq!(page.strong_count(), 0, "snapshot held: {snapshot}");
        drop((s, snap));
    }
}

/// A committed transaction's edits become the head's; a rejected one's
/// are freed; an empty one leaves the head as it was.
#[test]
fn a_commit_keeps_its_edits_and_a_conflict_frees_them() {
    let mut s = store();
    let (won, lost) = (Arc::new(()), Arc::new(()));
    let mut t = s.begin(ID, head(&s).whole()).expect("begins");
    let mut u = s.begin(ID, head(&s).whole()).expect("begins");
    let idle = s.begin(ID, head(&s).whole()).expect("begins");
    assert_eq!(s.commit(idle), Ok(0));
    assert!(t.apply(put(&won)).is_ok());
    assert!(u.apply(put(&lost)).is_ok());
    assert_eq!(s.commit(t), Ok(1));
    assert!(s.commit(u).is_err());
    assert_eq!((holders(&won) > 0, holders(&lost)), (true, 0));
    assert!(head(&s).props_at(0).get(KEY).is_some());
}

/// Two transactions from one version, the second committed: `follow`
/// stays exact on each branch and on the head through the next trim.
#[test]
fn forks_keep_follow_exact_through_a_conflict_and_a_trim() {
    let mut s = store();
    apply(&mut s, insert(0, Piece::plain("x"), None));
    for _ in 1..4158 {
        apply(&mut s, empty());
    }
    let v = head(&s).version();
    let snap = s.snapshot(ID).expect("held");
    let (first, winner) = (Arc::new(()), Arc::new(()));
    let mut t = s.begin(ID, head(&s).whole()).expect("begins");
    let mut u = s.begin(ID, head(&s).whole()).expect("begins");
    assert!(
        t.apply(insert(1, Piece::plain("abc"), Some(&first)))
            .is_ok()
    );
    assert!(
        u.apply(insert(2, Piece::plain("YZ"), Some(&winner)))
            .is_ok()
    );
    assert_eq!(follow(&snap, v, 5), Some(5));
    assert_eq!(follow(t.buffer(), v, 5), Some(8));
    assert_eq!(follow(u.buffer(), v, 5), Some(7));
    assert_eq!(follow(head(&s), v, 5), Some(5));
    assert_eq!(s.commit(u), Ok(v + 1));
    assert!(s.commit(t).is_err());
    assert_eq!(holders(&first), 0);
    apply(&mut s, empty());
    apply(&mut s, empty());
    assert_eq!(head(&s).dropped_since(0), Some((0, 64)));
    assert_eq!(follow(head(&s), 64, 5), Some(7));
    assert_eq!(follow(head(&s), v, 5), Some(7));
    assert_eq!(follow(&snap, 0, 5), Some(6));
    drop(snap);
    assert!(holders(&winner) > 0);
    drop(s);
    assert_eq!(holders(&winner), 0);
}

/// A transaction's first push copies the open chunk's prefix; a removal
/// there of 1, 1K or 100K keys is shared, not copied.
#[test]
fn a_fork_shares_an_earlier_removals_keys() {
    for n in [1_u32, 1_000, 100_000] {
        let mut s = store();
        apply(&mut s, put(&Arc::new(())));
        let keys: Arc<[Key]> = (1..=n).map(Key).collect();
        apply(
            &mut s,
            Op::Props {
                range: 0..1,
                edit: PropEdit::Remove {
                    keys: Arc::clone(&keys),
                },
            },
        );
        let mut t = s.begin(ID, head(&s).whole()).expect("begins");
        assert!(t.apply(empty()).is_ok());
        let logged = |b: &Buffer<H>| match b.since(1).as_deref() {
            Some(
                [
                    Op::Props {
                        edit: PropEdit::Remove { keys },
                        ..
                    },
                    ..,
                ],
            ) => Arc::clone(keys),
            _ => panic!("no removal logged"),
        };
        assert!(Arc::ptr_eq(&logged(t.buffer()), &keys), "{n} keys copied");
        assert!(Arc::ptr_eq(&logged(head(&s)), &keys));
    }
}
