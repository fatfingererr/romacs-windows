//! The symbols `type-of` and `cl-type-of` answer. GNU makes each once
//! (data.c's Qinteger and the rest); here each slot is resolved on first
//! use, so a call interns nothing.
use super::*;

#[cfg(test)]
#[path = "type_names_tests.rs"]
mod tests;

macro_rules! type_names {
    ($($variant:ident = $name:literal,)*) => {
        /// A type `type-of` or `cl-type-of` names.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum TypeName { $($variant,)* }
        pub(crate) const TYPE_NAME_COUNT: usize = [$($name),*].len();
        const TYPE_NAMES: [&str; TYPE_NAME_COUNT] = [$($name),*];
    };
}

type_names! {
    Integer = "integer",
    Fixnum = "fixnum",
    Bignum = "bignum",
    Symbol = "symbol",
    Null = "null",
    Boolean = "boolean",
    Float = "float",
    Cons = "cons",
    String = "string",
    Vector = "vector",
    BoolVector = "bool-vector",
    Buffer = "buffer",
    Marker = "marker",
    Overlay = "overlay",
    HashTable = "hash-table",
    Obarray = "obarray",
    CharTable = "char-table",
    SubCharTable = "sub-char-table",
    Window = "window",
    Frame = "frame",
    Terminal = "terminal",
    WindowConfiguration = "window-configuration",
    Sqlite = "sqlite",
    Process = "process",
    Finalizer = "finalizer",
    Thread = "thread",
    Backing = "frozen-backing",
    TreesitParser = "treesit-parser",
    TreesitNode = "treesit-node",
    TreesitQuery = "treesit-compiled-query",
    Subr = "subr",
    SpecialForm = "special-form",
    PrimitiveFunction = "primitive-function",
    InterpretedFunction = "interpreted-function",
}

impl TypeName {
    pub(crate) fn name(self) -> &'static str { TYPE_NAMES[self as usize] }
}

impl Vm {
    /// The symbol T names, interned in the initial obarray on first use.
    pub(crate) fn type_symbol(&mut self, t: TypeName) -> Value {
        let mut slot = self.type_slots[t as usize];
        if slot == usize::MAX {
            slot = self.slot(t.name());
            self.type_slots[t as usize] = slot;
        }
        Value::reference(slot + 1, 7)
    }
}
