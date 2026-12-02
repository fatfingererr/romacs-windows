//! Segment boundaries from a primitive (`crate::boundary`): the wait pair
//! and the summary.
use super::Leaf;
use crate::Value;
use crate::boundary::Kind;

impl Leaf<'_> {
    /// `Vm::wait` for a primitive: the pair around F.
    pub(crate) fn wait<R>(&mut self, what: &'static str, f: impl FnOnce() -> R) -> R {
        self.vm.wait(what, f)
    }

    /// Ask for a region collection, as regions under id pressure do
    /// (`romacs--test-request-collection`).
    #[cfg(feature = "test-hooks")]
    pub(crate) fn request_region_collect(&mut self) {
        self.vm.attention |= crate::ATTEND_REGION_COLLECT;
    }
}

impl Leaf<'_> {
    /// `romacs-turn-log-summary`: a plist of `:on`, `:segment`, `:start` and
    /// `:boundaries`; with RESET, the counts start again after it is made.
    pub(crate) fn turn_log_summary(&mut self, reset: bool) -> Value {
        let b = self.vm.mutator.boundaries.clone();
        let boundaries: Vec<(&str, u64)> = Kind::ALL.iter().zip(b.counts).map(|(k, n)| (k.name(), n)).collect();
        let start = self.start_record(b.start, &b.wait);
        let rows = [
            (":on", if self.vm.l1() { Value::TRUE } else { Value::NIL }),
            (":segment", count(self.vm.segment())),
            (":start", start),
            (":boundaries", self.counts(&boundaries)),
        ];
        if reset { self.vm.mutator.boundaries.counts = [0; 5]; }
        self.plist(&rows)
    }

    /// The start record: `(:kind KIND)`, with `:name` for a wait's.
    fn start_record(&mut self, kind: Kind, wait: &str) -> Value {
        let kind_symbol = self.intern(kind.name());
        if matches!(kind, Kind::WaitEntry | Kind::WaitReturn) {
            let name = self.string(wait);
            self.plist(&[(":kind", kind_symbol), (":name", name)])
        } else {
            self.plist(&[(":kind", kind_symbol)])
        }
    }

    /// ((NAME . N)...), each NAME a symbol.
    fn counts(&mut self, rows: &[(&str, u64)]) -> Value {
        rows.iter().rev().fold(Value::NIL, |tail, &(name, n)| {
            let name = self.intern(name);
            let row = self.cons(name, count(n));
            self.cons(row, tail)
        })
    }
}

/// N as a fixnum, the largest when it is past it.
fn count(n: u64) -> Value {
    Value::fixnum(i64::try_from(n).unwrap_or(Value::MAX_FIXNUM).min(Value::MAX_FIXNUM)).unwrap_or(Value::NIL)
}
