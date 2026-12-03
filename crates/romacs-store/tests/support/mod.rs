//! A Lisp value stand-in and op builders for the store's tests.

use romacs_store::{Insert, Key, Op, Piece, Value};

/// nil, a number, or a list of symbols.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Nil,
    N(u32),
    List(Vec<Key>),
}

impl Value for V {
    fn is_nil(&self) -> bool {
        *self == V::Nil || *self == V::List(Vec::new())
    }
    fn key_list(keys: &[Key]) -> Self {
        if keys.is_empty() {
            V::Nil
        } else {
            V::List(keys.to_vec())
        }
    }
}

/// An insertion of S at AT that leaves point alone unless it is there.
pub fn insert(at: usize, s: &str, rank: u64) -> Op<V> {
    Op::Insert(Insert {
        at,
        piece: Piece::plain(s),
        props: vec![],
        before_markers: false,
        moves_point: false,
        rank,
    })
}

/// The buffer's whole text.
pub fn text(b: &romacs_store::Buffer<V>) -> String {
    b.text().contiguous(0..b.text().len_bytes()).into_owned()
}
