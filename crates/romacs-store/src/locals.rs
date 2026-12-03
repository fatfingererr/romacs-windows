//! Buffer-local variables: a map from symbol to value, transactional like
//! the rest of the buffer. Values are Lisp handles; the few the core reads
//! also come typed, lowered by the VM when they are set.

use crate::props::{InvisibleKey, Key};
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// `buffer-invisibility-spec` lowered: t, or which `invisible` values hide
/// text and whether with an ellipsis.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InvisibilitySpec {
    pub all: bool,
    pub keys: Arc<FxHashMap<InvisibleKey, bool>>,
}

impl InvisibilitySpec {
    /// Whether text whose `invisible` value is KEY is hidden, and if so
    /// whether with an ellipsis (GNU's `TEXT_PROP_MEANS_INVISIBLE`).
    #[must_use]
    pub fn hides(&self, key: InvisibleKey) -> Option<bool> {
        if self.all {
            Some(false)
        } else {
            self.keys.get(&key).copied()
        }
    }
}

/// What the core reads of a local, when it reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum TypedLocal {
    #[default]
    None,
    ReadOnly(bool),
    TruncateLines(bool),
    WordWrap(bool),
    TabWidth(u32),
    InvisibilitySpec(InvisibilitySpec),
    /// `text-property-default-nonsticky`: (property, nonsticky).
    DefaultNonsticky(Arc<[(Key, bool)]>),
}

/// A local's value and its typed reading.
#[derive(Clone, Debug)]
pub struct LocalValue<V> {
    pub value: V,
    pub typed: TypedLocal,
}

/// The typed locals, kept beside the map so a read is O(1).
#[derive(Clone, Debug, Default)]
struct Typed {
    read_only: Option<bool>,
    truncate_lines: Option<bool>,
    word_wrap: Option<bool>,
    tab_width: Option<u32>,
    invisibility_spec: Option<InvisibilitySpec>,
    default_nonsticky: Option<Arc<[(Key, bool)]>>,
}

impl Typed {
    fn set(&mut self, typed: &TypedLocal, on: bool) {
        match typed {
            TypedLocal::None => {}
            TypedLocal::ReadOnly(b) => self.read_only = on.then_some(*b),
            TypedLocal::TruncateLines(b) => self.truncate_lines = on.then_some(*b),
            TypedLocal::WordWrap(b) => self.word_wrap = on.then_some(*b),
            TypedLocal::TabWidth(w) => self.tab_width = on.then_some(*w),
            TypedLocal::InvisibilitySpec(spec) => self.invisibility_spec = on.then(|| spec.clone()),
            TypedLocal::DefaultNonsticky(d) => self.default_nonsticky = on.then(|| d.clone()),
        }
    }
}

/// A buffer's locals.
#[derive(Clone, Debug)]
pub struct Locals<V> {
    values: FxHashMap<Key, LocalValue<V>>,
    typed: Typed,
}

impl<V> Default for Locals<V> {
    fn default() -> Self {
        Self {
            values: FxHashMap::default(),
            typed: Typed::default(),
        }
    }
}

impl<V: Clone> Locals<V> {
    /// KEY's local value.
    #[must_use]
    pub fn get(&self, key: Key) -> Option<&LocalValue<V>> {
        self.values.get(&key)
    }

    /// The locals, in no order.
    pub fn iter(&self) -> impl Iterator<Item = (Key, &LocalValue<V>)> {
        self.values.iter().map(|(k, v)| (*k, v))
    }

    pub(crate) fn set(&mut self, key: Key, value: Option<LocalValue<V>>) {
        if let Some(old) = self.values.remove(&key) {
            self.typed.set(&old.typed, false);
        }
        if let Some(v) = value {
            self.typed.set(&v.typed, true);
            self.values.insert(key, v);
        }
    }

    /// `buffer-read-only`, when local.
    #[must_use]
    pub fn read_only(&self) -> Option<bool> {
        self.typed.read_only
    }

    /// `truncate-lines`, when local.
    #[must_use]
    pub fn truncate_lines(&self) -> Option<bool> {
        self.typed.truncate_lines
    }

    /// `word-wrap`, when local.
    #[must_use]
    pub fn word_wrap(&self) -> Option<bool> {
        self.typed.word_wrap
    }

    /// `tab-width`, when local.
    #[must_use]
    pub fn tab_width(&self) -> Option<u32> {
        self.typed.tab_width
    }

    /// `buffer-invisibility-spec`, when local.
    #[must_use]
    pub fn invisibility_spec(&self) -> Option<&InvisibilitySpec> {
        self.typed.invisibility_spec.as_ref()
    }

    /// `text-property-default-nonsticky`, when local.
    #[must_use]
    pub fn default_nonsticky(&self) -> Option<Arc<[(Key, bool)]>> {
        self.typed.default_nonsticky.clone()
    }
}
