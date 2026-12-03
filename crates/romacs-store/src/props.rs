//! Text property sets: GNU's interval plists, with Lisp values as handles
//! and the display subset the core reads as typed data.

use std::fmt::Debug;
use std::sync::Arc;

/// A Lisp value the store holds for its owner: a handle the owning VM's
/// collector traces. The store compares values with `==` (GNU's `eq`) and
/// asks two things of them.
pub trait Value: Clone + PartialEq + Debug + Send + Sync + 'static {
    /// Whether the value is nil.
    fn is_nil(&self) -> bool;
    /// A list of the symbols KEYS (an inherited `front-sticky` or
    /// `rear-nonsticky` value).
    fn key_list(keys: &[Key]) -> Self;
    /// nil: the empty list.
    #[must_use]
    fn nil() -> Self {
        Self::key_list(&[])
    }
}

/// A symbol, by the owning VM's number for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(pub u32);

/// The face a property names, interned by the VM's face-spec table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceKey(pub u32);

/// An `invisible` value, interned by the VM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InvisibleKey(pub u32);

/// A `display` value, interned by the VM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DisplayKey(pub u32);

/// Which properties a `front-sticky` or `rear-nonsticky` value names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sticky {
    /// t: every property.
    All,
    /// A list of property names.
    Keys(Arc<[Key]>),
}

impl Sticky {
    /// GNU's TMEM: whether KEY is named.
    #[must_use]
    pub fn names(&self, key: Key) -> bool {
        match self {
            Sticky::All => true,
            Sticky::Keys(keys) => keys.contains(&key),
        }
    }
}

/// What the core reads of a property's value, set by the VM when the
/// property is (`Typed::None` for anything else).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Typed {
    #[default]
    None,
    Face(FaceKey),
    Invisible(InvisibleKey),
    Display(DisplayKey),
    /// A non-nil `read-only`.
    ReadOnly,
    /// `modification-hooks`, `insert-in-front-hooks`, `insert-behind-hooks`.
    Hooks,
    /// A non-nil `evaporate` (overlays).
    Evaporate,
    FrontSticky(Sticky),
    RearNonsticky(Sticky),
}

/// One property.
#[derive(Clone, Debug)]
pub struct Prop<V> {
    pub key: Key,
    pub value: V,
    pub typed: Typed,
}

/// The properties of a run of text, in GNU's plist order (newest first).
#[derive(Clone, Debug)]
pub struct PropSet<V>(Option<Arc<[Prop<V>]>>);

impl<V> Default for PropSet<V> {
    fn default() -> Self {
        Self(None)
    }
}

impl<V: Value> PartialEq for PropSet<V> {
    /// GNU's `intervals_equal`: the same keys with `eq` values, any order.
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = (self.props(), other.props());
        a.len() == b.len()
            && a.iter()
                .all(|p| other.get(p.key).is_some_and(|q| q.value == p.value))
    }
}

impl<V: Value> PropSet<V> {
    fn of(props: Vec<Prop<V>>) -> Self {
        if props.is_empty() {
            Self(None)
        } else {
            Self(Some(Arc::from(props)))
        }
    }

    /// The properties, newest first.
    #[must_use]
    pub fn props(&self) -> &[Prop<V>] {
        self.0.as_deref().unwrap_or(&[])
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// KEY's property.
    #[must_use]
    pub fn get(&self, key: Key) -> Option<&Prop<V>> {
        self.props().iter().find(|p| p.key == key)
    }

    /// The set with KEY bound to VALUE: in place when present, else first.
    #[must_use]
    pub fn put(&self, key: Key, value: &V, typed: &Typed) -> Self {
        let mut props = self.props().to_vec();
        if let Some(p) = props.iter_mut().find(|p| p.key == key) {
            p.value = value.clone();
            p.typed = typed.clone();
        } else {
            props.insert(
                0,
                Prop {
                    key,
                    value: value.clone(),
                    typed: typed.clone(),
                },
            );
        }
        Self::of(props)
    }

    /// The set without KEYS.
    #[must_use]
    pub fn without(&self, keys: &[Key]) -> Self {
        Self::of(
            self.props()
                .iter()
                .filter(|p| !keys.contains(&p.key))
                .cloned()
                .collect(),
        )
    }

    /// The first property whose typed value F picks.
    pub fn find_typed<T>(&self, f: impl Fn(&Typed) -> Option<T>) -> Option<T> {
        self.props().iter().find_map(|p| f(&p.typed))
    }

    /// The face the set names.
    #[must_use]
    pub fn face(&self) -> Option<FaceKey> {
        self.find_typed(|t| {
            if let Typed::Face(f) = t {
                Some(*f)
            } else {
                None
            }
        })
    }

    /// The `invisible` value the set holds.
    #[must_use]
    pub fn invisible(&self) -> Option<InvisibleKey> {
        self.find_typed(|t| {
            if let Typed::Invisible(i) = t {
                Some(*i)
            } else {
                None
            }
        })
    }

    /// The `display` value the set holds.
    #[must_use]
    pub fn display(&self) -> Option<DisplayKey> {
        self.find_typed(|t| {
            if let Typed::Display(d) = t {
                Some(*d)
            } else {
                None
            }
        })
    }

    /// Whether the text is read-only or hooked: the core sends a key there
    /// to Lisp (design section 3).
    #[must_use]
    pub fn guarded(&self) -> bool {
        self.props()
            .iter()
            .any(|p| matches!(p.typed, Typed::ReadOnly | Typed::Hooks))
    }

    fn front_sticky(&self) -> Option<(&Prop<V>, &Sticky)> {
        self.props().iter().find_map(|p| {
            if let Typed::FrontSticky(s) = &p.typed {
                Some((p, s))
            } else {
                None
            }
        })
    }

    fn rear_nonsticky(&self) -> Option<(&Prop<V>, &Sticky)> {
        self.props().iter().find_map(|p| {
            if let Typed::RearNonsticky(s) = &p.typed {
                Some((p, s))
            } else {
                None
            }
        })
    }

    fn sticky_meta(&self, key: Key) -> bool {
        self.get(key)
            .is_some_and(|p| matches!(p.typed, Typed::FrontSticky(_) | Typed::RearNonsticky(_)))
    }
}

/// `text-property-default-nonsticky` lowered: (key, nonsticky).
pub type DefaultNonsticky = [(Key, bool)];

fn tmem(set: Option<(&Prop<impl Value>, &Sticky)>, key: Key) -> bool {
    set.is_some_and(|(_, s)| s.names(key))
}

fn default_of(defaults: &DefaultNonsticky, key: Key) -> Option<bool> {
    defaults
        .iter()
        .find(|(k, _)| *k == key)
        .map(|&(_, nonsticky)| nonsticky)
}

/// What an inserted character inherits between LEFT and RIGHT (GNU's
/// `merge_properties_sticky`, intervals.c), for `insert-and-inherit`.
#[must_use]
pub fn inherit<V: Value>(
    left: &PropSet<V>,
    right: &PropSet<V>,
    defaults: &DefaultNonsticky,
) -> PropSet<V> {
    let mut merge = Merge {
        left,
        right,
        defaults,
        props: Vec::new(),
        front: Vec::new(),
        rear: Vec::new(),
    };
    merge.right_side();
    merge.left_side();
    merge.finish()
}

struct Merge<'a, V> {
    left: &'a PropSet<V>,
    right: &'a PropSet<V>,
    defaults: &'a DefaultNonsticky,
    props: Vec<Prop<V>>,
    front: Vec<Key>,
    rear: Vec<Key>,
}

impl<V: Value> Merge<'_, V> {
    fn right_side(&mut self) {
        let (lfront, lrear) = (self.left.front_sticky(), self.left.rear_nonsticky());
        let (rfront, rrear) = (self.right.front_sticky(), self.right.rear_nonsticky());
        for p in self.right.props() {
            if self.right.sticky_meta(p.key) {
                continue;
            }
            let l = self.left.get(p.key);
            let default = default_of(self.defaults, p.key);
            let mut use_left = l.is_some() && !(tmem(lrear, p.key) || default == Some(true));
            let mut use_right = tmem(rfront, p.key) || default == Some(false);
            if use_left && use_right {
                if l.is_some_and(|l| l.value.is_nil()) {
                    use_left = false;
                } else if p.value.is_nil() {
                    use_right = false;
                }
            }
            if let (true, Some(l)) = (use_left, l) {
                self.take(l, lfront, lrear);
            } else if use_right {
                self.take(p, rfront, rrear);
            }
        }
    }

    fn take(
        &mut self,
        p: &Prop<V>,
        front: Option<(&Prop<V>, &Sticky)>,
        rear: Option<(&Prop<V>, &Sticky)>,
    ) {
        self.props.push(p.clone());
        if tmem(front, p.key) {
            self.front.push(p.key);
        }
        if tmem(rear, p.key) {
            self.rear.push(p.key);
        }
    }

    fn left_side(&mut self) {
        let (lfront, lrear) = (self.left.front_sticky(), self.left.rear_nonsticky());
        let (rfront, rrear) = (self.right.front_sticky(), self.right.rear_nonsticky());
        for p in self.left.props() {
            if self.left.sticky_meta(p.key) || self.right.get(p.key).is_some() {
                continue;
            }
            let default = default_of(self.defaults, p.key);
            if !(tmem(lrear, p.key) || default == Some(true)) {
                self.props.push(p.clone());
                if tmem(lfront, p.key) {
                    self.front.push(p.key);
                }
            } else if tmem(rfront, p.key) || default == Some(false) {
                self.front.push(p.key);
                if tmem(rrear, p.key) {
                    self.rear.push(p.key);
                }
            }
        }
    }

    fn meta_key(&self, front: bool) -> Option<Key> {
        let found = if front {
            self.left
                .front_sticky()
                .or_else(|| self.right.front_sticky())
        } else {
            self.left
                .rear_nonsticky()
                .or_else(|| self.right.rear_nonsticky())
        };
        found.map(|(p, _)| p.key)
    }

    fn finish(mut self) -> PropSet<V> {
        let mut props = Vec::new();
        for (front, keys) in [
            (true, std::mem::take(&mut self.front)),
            (false, std::mem::take(&mut self.rear)),
        ] {
            if let (false, Some(key)) = (keys.is_empty(), self.meta_key(front)) {
                let sticky = Sticky::Keys(Arc::from(keys.as_slice()));
                let typed = if front {
                    Typed::FrontSticky(sticky)
                } else {
                    Typed::RearNonsticky(sticky)
                };
                props.push(Prop {
                    key,
                    value: V::key_list(&keys),
                    typed,
                });
            }
        }
        props.append(&mut self.props);
        PropSet::of(props)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A test value: nil, a symbol-like number, or a list of keys.
    #[derive(Clone, Debug, PartialEq)]
    pub(crate) enum V {
        Nil,
        N(u32),
        List(Vec<Key>),
    }

    impl Value for V {
        fn is_nil(&self) -> bool {
            *self == V::Nil
        }
        fn key_list(keys: &[Key]) -> Self {
            V::List(keys.to_vec())
        }
    }

    const FACE: Key = Key(1);
    const MOUSE: Key = Key(2);
    const FRONT: Key = Key(10);
    const REAR: Key = Key(11);

    fn set(props: &[(Key, V, Typed)]) -> PropSet<V> {
        props
            .iter()
            .rev()
            .fold(PropSet::default(), |s, (k, v, t)| s.put(*k, v, t))
    }

    #[test]
    fn rear_sticky_by_default_and_front_sticky_by_request() {
        let left = set(&[(FACE, V::N(1), Typed::Face(FaceKey(1)))]);
        let right = set(&[(MOUSE, V::N(2), Typed::None)]);
        let got = inherit(&left, &right, &[]);
        assert_eq!(got, set(&[(FACE, V::N(1), Typed::None)]));
        let front = Typed::FrontSticky(Sticky::Keys(Arc::from([MOUSE])));
        let right = set(&[
            (MOUSE, V::N(2), Typed::None),
            (FRONT, V::List(vec![MOUSE]), front),
        ]);
        let got = inherit(&left, &right, &[]);
        assert_eq!(got.get(MOUSE).map(|p| p.value.clone()), Some(V::N(2)));
        assert_eq!(
            got.get(FRONT).map(|p| p.value.clone()),
            Some(V::List(vec![MOUSE]))
        );
    }

    #[test]
    fn rear_nonsticky_and_the_default_alist() {
        let rear = Typed::RearNonsticky(Sticky::All);
        let left = set(&[(FACE, V::N(1), Typed::None), (REAR, V::N(99), rear)]);
        assert!(inherit(&left, &PropSet::default(), &[]).is_empty());
        let left = set(&[(FACE, V::N(1), Typed::None)]);
        assert!(inherit(&left, &PropSet::default(), &[(FACE, true)]).is_empty());
    }

    #[test]
    fn equality_ignores_order_and_compares_values() {
        let a = set(&[(FACE, V::N(1), Typed::None), (MOUSE, V::N(2), Typed::None)]);
        let b = set(&[(MOUSE, V::N(2), Typed::None), (FACE, V::N(1), Typed::None)]);
        assert_eq!(a, b);
        assert_ne!(a, a.put(FACE, &V::N(3), &Typed::None));
        assert_eq!(a.put(FACE, &V::N(3), &Typed::None).props()[0].key, FACE);
    }
}
