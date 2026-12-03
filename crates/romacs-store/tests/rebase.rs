//! A transaction's commit over concurrent typing: any interleaving gives
//! the documented result, "the transaction, then the keys", and the
//! overlap rules hold.

mod support;

use proptest::prelude::*;
use romacs_store::ops::PropEdit;
use romacs_store::props::Typed;
use romacs_store::store::rebase;
use romacs_store::{Bias, Buffer, BufferId, Key, Op, Piece, Store};
use support::{V, insert, text};

const MARK: Key = Key(5);
const TYPED: char = 'z';

/// One edit drawn as numbers, placed against the text it meets.
#[derive(Clone, Debug)]
enum Draw {
    Insert(u16, u8),
    Delete(u16, u8),
    Mark(u16, u8),
}

fn draw() -> impl Strategy<Value = Draw> {
    prop_oneof![
        (any::<u16>(), 1u8..4).prop_map(|(a, n)| Draw::Insert(a, n)),
        (any::<u16>(), 1u8..6).prop_map(|(a, n)| Draw::Delete(a, n)),
        (any::<u16>(), 1u8..6).prop_map(|(a, n)| Draw::Mark(a, n)),
    ]
}

/// DRAW as an op on a text of LEN bytes (all ASCII), made by the
/// transaction's key, rank 1.
fn op_of(draw: &Draw, len: usize, serial: u32) -> Op<V> {
    let at = |a: u16| usize::from(a) % (len + 1);
    match *draw {
        Draw::Insert(a, n) => insert(at(a), &"X".repeat(usize::from(n)), 1),
        Draw::Delete(a, n) => {
            let start = at(a);
            Op::Delete {
                range: start..(start + usize::from(n)).min(len),
            }
        }
        Draw::Mark(a, n) => {
            let start = at(a);
            let edit = PropEdit::Put {
                key: MARK,
                value: V::N(serial),
                typed: Typed::None,
            };
            Op::Props {
                range: start..(start + usize::from(n)).min(len),
                edit,
            }
        }
    }
}

fn props_of(b: &Buffer<V>) -> Vec<Option<V>> {
    (0..b.text().len_bytes())
        .map(|i| b.props_at(i).get(MARK).map(|p| p.value.clone()))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn a_commit_is_the_transaction_then_the_keys(
        base in "[abc]{0,30}",
        ours in prop::collection::vec(draw(), 1..10),
        keys in prop::collection::vec(any::<u16>(), 0..8),
    ) {
        let mut store: Store<V> = Store::default();
        let id = BufferId(1);
        store.insert(id, Buffer::new(&Piece::plain(&base), true));
        let mut txn = store.begin(id, 1).expect("buffer");
        for (i, d) in ours.iter().enumerate() {
            let op = op_of(d, txn.buffer().text().len_bytes(), u32::try_from(i).unwrap_or(0));
            prop_assert_eq!(txn.apply(op), Ok(()));
        }
        let txn_ops = txn.ops().to_vec();
        let mut typed = Vec::new();
        for (i, k) in keys.iter().enumerate() {
            let len = store.head(id).expect("head").text().len_bytes();
            let op = insert(usize::from(*k) % (len + 1), &TYPED.to_string(), 2 + i as u64);
            typed.push(op.clone());
            prop_assert_eq!(store.apply(id, op).map(|r| r.is_ok()), Some(true));
        }
        prop_assert!(store.commit(txn).is_ok());
        let head = store.head(id).expect("head");

        // Rule 1: every typed character survives, and none took a property
        // the transaction set.
        let got = text(head);
        prop_assert_eq!(got.matches(TYPED).count(), keys.len());
        let props = props_of(head);
        for (i, ch) in got.char_indices() {
            if ch == TYPED { prop_assert_eq!(&props[i], &None); }
        }

        // The result equals the transaction applied first, then the keys
        // rebased over it.
        let mut reference: Buffer<V> = Buffer::new(&Piece::plain(&base), true);
        for op in &txn_ops { prop_assert_eq!(reference.apply(op.clone()), Ok(())); }
        let ours_changes: Vec<_> = txn_ops.iter().filter_map(Op::change).collect();
        let none = |_| (Bias::Left, Bias::Right);
        for op in rebase(typed, ours_changes, &none) { prop_assert_eq!(reference.apply(op), Ok(())); }
        prop_assert_eq!(text(&reference), got);
        prop_assert_eq!(props_of(&reference), props);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn deletions_on_both_sides_converge(
        base in "[abc]{0,30}",
        ours in prop::collection::vec(draw(), 1..10),
        theirs in prop::collection::vec((any::<u16>(), any::<bool>()), 0..8),
    ) {
        let mut store: Store<V> = Store::default();
        let id = BufferId(1);
        store.insert(id, Buffer::new(&Piece::plain(&base), true));
        let mut txn = store.begin(id, 1).expect("buffer");
        for (i, d) in ours.iter().enumerate() {
            let op = op_of(d, txn.buffer().text().len_bytes(), u32::try_from(i).unwrap_or(0));
            prop_assert_eq!(txn.apply(op), Ok(()));
        }
        let txn_ops = txn.ops().to_vec();
        let mut core = Vec::new();
        for (i, (k, delete)) in theirs.iter().enumerate() {
            let len = store.head(id).expect("head").text().len_bytes();
            let at = usize::from(*k) % (len + 1);
            let op = if *delete && at > 0 { Op::Delete { range: at - 1..at } } else { insert(at, "z", 2 + i as u64) };
            core.push(op.clone());
            prop_assert_eq!(store.apply(id, op).map(|r| r.is_ok()), Some(true));
        }
        prop_assert!(store.commit(txn).is_ok());
        let mut reference: Buffer<V> = Buffer::new(&Piece::plain(&base), true);
        for op in &txn_ops { prop_assert_eq!(reference.apply(op.clone()), Ok(())); }
        let ours_changes: Vec<_> = txn_ops.iter().filter_map(Op::change).collect();
        let none = |_| (Bias::Left, Bias::Right);
        for op in rebase(core, ours_changes, &none) { prop_assert_eq!(reference.apply(op), Ok(())); }
        let head = store.head(id).expect("head");
        prop_assert_eq!(text(&reference), text(head));
        prop_assert_eq!(props_of(&reference), props_of(head));
    }
}

#[test]
fn inserts_at_one_place_go_in_key_order() {
    let mut store: Store<V> = Store::default();
    let id = BufferId(1);
    store.insert(id, Buffer::new(&Piece::plain("ab"), true));
    let mut txn = store.begin(id, 5).expect("buffer");
    assert_eq!(txn.apply(insert(1, "L", 5)), Ok(()));
    assert_eq!(store.apply(id, insert(1, "k", 6)), Some(Ok(1)));
    assert_eq!(store.apply(id, insert(0, "e", 4)), Some(Ok(2)));
    assert!(store.commit(txn).is_ok());
    assert_eq!(text(store.head(id).expect("head")), "eaLkb");
}

#[test]
fn a_deletion_spares_text_typed_inside_it() {
    let mut store: Store<V> = Store::default();
    let id = BufferId(1);
    store.insert(id, Buffer::new(&Piece::plain("0123456789"), true));
    let mut txn = store.begin(id, 1).expect("buffer");
    assert_eq!(txn.apply(Op::Delete { range: 2..8 }), Ok(()));
    assert_eq!(store.apply(id, insert(5, "zz", 2)), Some(Ok(1)));
    assert!(store.commit(txn).is_ok());
    assert_eq!(text(store.head(id).expect("head")), "01zz89");
}
