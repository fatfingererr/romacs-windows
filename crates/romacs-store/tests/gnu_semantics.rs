//! GNU buffer semantics the store keeps, one test each.

mod support;

use romacs_store::internal::encode;
use romacs_store::ops::{OverlayEdit, PropEdit};
use romacs_store::props::{FaceKey, Sticky, Typed};
use romacs_store::{
    AnchorId, Bias, Buffer, Entry, Insert, Key, Op, Piece, PropSet, Store, UndoEdit,
};
use std::sync::Arc;
use support::{V, insert, text};

const FACE: Key = Key(1);
const REAR: Key = Key(2);
const EVAPORATE: Key = Key(3);

fn id(serial: u32) -> AnchorId {
    AnchorId { origin: 0, serial }
}

fn buffer(s: &str) -> Buffer<V> {
    Buffer::new(&Piece::plain(s), true)
}

fn ok(b: &mut Buffer<V>, op: Op<V>) {
    assert_eq!(b.apply(op), Ok(()));
}

#[test]
fn char_and_byte_positions_multibyte_and_unibyte() {
    let mut bytes = "aé".as_bytes().to_vec();
    bytes.extend(encode(0x3F_FF90).expect("raw byte"));
    bytes.push(b'z');
    let b: Buffer<V> = Buffer::new(&Piece::internal(&bytes).expect("held"), true);
    let t = b.text();
    assert_eq!((t.len_chars(), t.len_bytes()), (4, 6));
    assert_eq!((t.byte_of_char(2), t.char_of_byte(5)), (3, 3));
    assert_eq!(t.code_at(3), Some(0x3F_FF90));
    assert_eq!(t.internal(0..6), bytes);
    let u: Buffer<V> = Buffer::new(&Piece::octets(b"a\xe9z"), false);
    assert!(!u.text().is_multibyte());
    assert_eq!(u.text().len_chars(), 3);
    assert_eq!(u.text().code_at(1), Some(0x3F_FFE9));
}

#[test]
fn marker_insertion_types_and_insert_before_markers() {
    let mut b = buffer("hello");
    ok(
        &mut b,
        Op::Marker {
            id: id(1),
            at: Some((2, Bias::Left)),
        },
    );
    ok(
        &mut b,
        Op::Marker {
            id: id(2),
            at: Some((2, Bias::Right)),
        },
    );
    ok(&mut b, insert(2, "XX", 0));
    assert_eq!(
        (b.markers().resolve(id(1)), b.markers().resolve(id(2))),
        (Some(2), Some(4))
    );
    let before = Op::Insert(Insert {
        at: 2,
        piece: Piece::plain("Y"),
        props: vec![],
        before_markers: true,
        moves_point: false,
        rank: 0,
    });
    ok(&mut b, before);
    assert_eq!(
        (b.markers().resolve(id(1)), b.markers().resolve(id(2))),
        (Some(3), Some(5))
    );
}

#[test]
fn undoing_a_deletion_puts_markers_back() {
    let mut b = buffer("abcdefgh");
    ok(
        &mut b,
        Op::Marker {
            id: id(1),
            at: Some((3, Bias::Left)),
        },
    );
    ok(
        &mut b,
        Op::Marker {
            id: id(2),
            at: Some((5, Bias::Right)),
        },
    );
    ok(&mut b, Op::Delete { range: 2..6 });
    assert_eq!(
        (b.markers().resolve(id(1)), b.markers().resolve(id(2))),
        (Some(2), Some(2))
    );
    let entries: Vec<Entry<V>> = b.undo().entries().cloned().collect();
    assert!(matches!(entries[0], Entry::Deleted { at: 2, .. }));
    assert_eq!(b.undo_entry(&entries, 0), Ok(3));
    assert_eq!(text(&b), "abcdefgh");
    assert_eq!(
        (b.markers().resolve(id(1)), b.markers().resolve(id(2))),
        (Some(3), Some(5))
    );
}

#[test]
fn overlay_advance_evaporation_and_order() {
    let mut b = buffer("0123456789");
    let make = |range, front_advance, rear_advance| OverlayEdit::Make {
        range,
        front_advance,
        rear_advance,
    };
    ok(
        &mut b,
        Op::Overlay {
            id: id(1),
            edit: make(2..5, false, true),
        },
    );
    ok(
        &mut b,
        Op::Overlay {
            id: id(2),
            edit: make(2..8, true, false),
        },
    );
    ok(&mut b, insert(2, "a", 0));
    ok(&mut b, insert(6, "b", 0));
    assert_eq!(b.overlays().range(id(1)), Some(2..7));
    assert_eq!(b.overlays().range(id(2)), Some(3..10));
    assert_eq!(b.overlays().overlays_in(0, 12, 12), vec![id(1), id(2)]);
    let put = OverlayEdit::Put {
        key: EVAPORATE,
        value: V::N(1),
        typed: Typed::Evaporate,
    };
    ok(
        &mut b,
        Op::Overlay {
            id: id(1),
            edit: put,
        },
    );
    ok(&mut b, Op::Delete { range: 1..8 });
    assert_eq!(b.overlays().get(id(1)).map(|_| ()), None);
    assert_eq!(b.overlays().range(id(2)), Some(1..3));
}

#[test]
fn insert_and_inherit_follows_stickiness() {
    let mut b = buffer("abcd");
    let face = PropEdit::Put {
        key: FACE,
        value: V::N(7),
        typed: Typed::Face(FaceKey(7)),
    };
    ok(
        &mut b,
        Op::Props {
            range: 0..2,
            edit: face,
        },
    );
    ok(&mut b, Op::Point { at: 2 });
    let sticky = b.insert_op(Piece::plain("X"), None, true, 0);
    ok(&mut b, sticky);
    assert_eq!(b.props_at(2).face(), Some(FaceKey(7)));
    let plain = b.insert_op(Piece::plain("Y"), None, false, 0);
    ok(&mut b, plain);
    assert!(b.props_at(3).is_empty());
    let rear = PropEdit::Put {
        key: REAR,
        value: V::List(vec![FACE]),
        typed: Typed::RearNonsticky(Sticky::Keys(Arc::from([FACE]))),
    };
    ok(
        &mut b,
        Op::Props {
            range: 0..3,
            edit: rear,
        },
    );
    ok(&mut b, Op::Point { at: 3 });
    let nonsticky = b.insert_op(Piece::plain("Z"), None, true, 0);
    ok(&mut b, nonsticky);
    assert_eq!(b.props_at(3).face(), None);
}

#[test]
fn narrowing_moves_with_edits_and_bounds_point() {
    let mut b = buffer("0123456789");
    ok(&mut b, Op::Narrow { range: 2..6 });
    ok(&mut b, Op::Point { at: 6 });
    ok(&mut b, insert(6, "ab", 0));
    assert_eq!(b.accessible(), 2..8);
    ok(&mut b, insert(1, "c", 0));
    assert_eq!(b.accessible(), 3..9);
    ok(&mut b, Op::Delete { range: 0..5 });
    assert_eq!(b.accessible(), 0..4);
    ok(&mut b, Op::Narrow { range: 0..1 });
    assert_eq!(b.point(), 1);
}

#[test]
fn undo_entry_forms() {
    let mut b = buffer("hello");
    ok(&mut b, Op::Point { at: 5 });
    b.begin_command();
    ok(&mut b, insert(0, "a", 0));
    ok(&mut b, insert(1, "b", 0));
    ok(&mut b, Op::Delete { range: 5..7 });
    let face = PropEdit::Put {
        key: FACE,
        value: V::N(1),
        typed: Typed::None,
    };
    ok(
        &mut b,
        Op::Props {
            range: 0..2,
            edit: face,
        },
    );
    let got: Vec<String> = b.undo().entries().map(|e| format!("{e:?}")).collect();
    assert_eq!(
        got[0],
        "Prop { key: Key(1), value: Nil, typed: None, start: 0, end: 2 }"
    );
    assert!(
        got[1].starts_with("Deleted { at: 5, text: Piece { text: \"lo\""),
        "{}",
        got[1]
    );
    assert_eq!(got[2], "Inserted { start: 0, end: 2 }");
    assert_eq!(got[3], "Point(5)");
}

#[test]
fn a_group_undoes_to_the_original() {
    let mut b = buffer("hello world");
    let face = PropEdit::Put {
        key: FACE,
        value: V::N(1),
        typed: Typed::None,
    };
    ok(
        &mut b,
        Op::Props {
            range: 0..5,
            edit: face,
        },
    );
    ok(&mut b, Op::Undo(UndoEdit::Boundary));
    let before = (text(&b), b.props_at(1));
    ok(&mut b, insert(5, ",", 0));
    ok(&mut b, Op::Delete { range: 0..2 });
    let recolor = PropEdit::Put {
        key: FACE,
        value: V::N(2),
        typed: Typed::None,
    };
    ok(
        &mut b,
        Op::Props {
            range: 0..3,
            edit: recolor,
        },
    );
    let entries: Vec<Entry<V>> = b.undo().entries().cloned().collect();
    let mut at = 0;
    while !matches!(entries[at], Entry::Boundary) {
        at += b.undo_entry(&entries[at..], 0).expect("undoable");
    }
    assert_eq!((text(&b), b.props_at(1)), before);
}

#[test]
fn the_first_change_after_a_save_and_lisp_entries() {
    let mut b = buffer("x");
    b.mark_saved(Some(V::N(42)));
    ok(&mut b, insert(0, "y", 0));
    assert!(b.modified());
    let entries: Vec<Entry<V>> = b.undo().entries().cloned().collect();
    assert!(matches!(entries[1], Entry::FirstChange(V::N(42))));
    for at in 0..entries.len() {
        let _ = b.undo_entry(&entries[at..=at], 0);
    }
    assert!(!b.modified());
    ok(
        &mut b,
        Op::Undo(UndoEdit::Set(Some(vec![
            Entry::Lisp(V::N(9)),
            Entry::Boundary,
        ]))),
    );
    let kept: Vec<Entry<V>> = b.undo().entries().cloned().collect();
    assert_eq!(b.undo_entry(&kept, 0), Ok(0));
    ok(&mut b, Op::Undo(UndoEdit::Set(None)));
    ok(&mut b, insert(0, "q", 0));
    assert!(!b.undo().enabled() && b.undo().is_empty());
}

#[test]
fn locals_are_typed_and_transactional() {
    use romacs_store::locals::{LocalValue, TypedLocal};
    let mut store: Store<V> = Store::default();
    let bid = romacs_store::BufferId(1);
    store.insert(bid, buffer("x"));
    let mut txn = store.begin(bid, 1).expect("buffer");
    let tab = LocalValue {
        value: V::N(4),
        typed: TypedLocal::TabWidth(4),
    };
    assert_eq!(
        txn.apply(Op::Local {
            key: Key(30),
            value: Some(tab)
        }),
        Ok(())
    );
    assert_eq!(store.head(bid).and_then(|h| h.locals().tab_width()), None);
    assert_eq!(txn.buffer().locals().tab_width(), Some(4));
    assert!(store.commit(txn).is_ok());
    assert_eq!(
        store.head(bid).and_then(|h| h.locals().tab_width()),
        Some(4)
    );
}

#[test]
fn a_commit_is_one_undo_group_and_keeps_its_markers() {
    let mut store: Store<V> = Store::default();
    let bid = romacs_store::BufferId(1);
    store.insert(bid, buffer("abc"));
    let mut txn = store.begin(bid, 1).expect("buffer");
    let mark = txn.new_id();
    assert_eq!(txn.apply(insert(0, "x", 1)), Ok(()));
    assert_eq!(txn.apply(insert(4, "y", 1)), Ok(()));
    assert_eq!(
        txn.apply(Op::Marker {
            id: mark,
            at: Some((2, Bias::Left))
        }),
        Ok(())
    );
    assert_eq!(store.apply(bid, insert(3, "T", 2)), Some(Ok(1)));
    assert!(store.commit(txn).is_ok());
    let head = store.head(bid).expect("head");
    assert_eq!(text(head), "xabcyT");
    assert_eq!(head.markers().resolve(mark), Some(2));
    let groups = head
        .undo()
        .entries()
        .filter(|e| matches!(e, Entry::Boundary))
        .count();
    assert_eq!(groups, 1);
    assert_eq!(head.props_at(5), PropSet::default());
}

#[test]
fn a_property_change_after_a_save_records_the_first_change_once() {
    let mut b = buffer("abcdef");
    let face = |n| PropEdit::Put {
        key: FACE,
        value: V::N(n),
        typed: Typed::None,
    };
    ok(
        &mut b,
        Op::Props {
            range: 2..4,
            edit: face(1),
        },
    );
    b.mark_saved(Some(V::N(42)));
    ok(
        &mut b,
        Op::Props {
            range: 0..6,
            edit: face(2),
        },
    );
    let firsts = b
        .undo()
        .entries()
        .filter(|e| matches!(e, Entry::FirstChange(_)))
        .count();
    let props = b
        .undo()
        .entries()
        .filter(|e| matches!(e, Entry::Prop { .. }))
        .count();
    assert_eq!((firsts, props), (1, 4));
    assert!(b.modified());
    ok(
        &mut b,
        Op::Props {
            range: 0..6,
            edit: face(2),
        },
    );
    assert_eq!(
        b.undo()
            .entries()
            .filter(|e| matches!(e, Entry::Prop { .. }))
            .count(),
        4
    );
}
