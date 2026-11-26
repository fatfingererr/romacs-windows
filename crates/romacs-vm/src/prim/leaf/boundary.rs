//! Segment boundaries from a primitive (`crate::boundary`): the wait pair,
//! an issuance, a take's record point, and the summary.
use super::Leaf;
use crate::Value;
use crate::boundary::Kind;
use crate::host::Class;

impl Leaf<'_> {
    /// `Vm::wait` for a primitive: the pair around F.
    pub(crate) fn wait<R>(&mut self, what: &'static str, f: impl FnOnce() -> R) -> R {
        self.vm.wait(what, f)
    }

    /// `Vm::issue` for a primitive.
    pub(crate) fn issue<T, E>(&mut self, class: Class, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        self.vm.issue(class, f)
    }

    /// Ask for a region collection, as regions under id pressure do
    /// (`romacs--test-attend-both`).
    #[cfg(feature = "test-hooks")]
    pub(crate) fn request_region_collect(&mut self) {
        self.vm.attention |= crate::ATTEND_REGION_COLLECT;
    }

    /// `Vm::take_settled` for a primitive.
    pub(crate) fn take_settled(&mut self) {
        self.vm.take_settled();
    }

    /// `Vm::issue_marked` for a primitive.
    pub(crate) fn issue_marked<T, E>(&mut self, class: Class, f: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        self.vm.issue_marked(class, f)
    }

    /// `issue` of F, which uses the primitive's state (a buffer's text, a
    /// process's channel).
    pub(crate) fn issue_with<T, E>(&mut self, class: Class, f: impl FnOnce(&mut Self) -> Result<T, E>) -> Result<T, E> {
        self.issue_with_proving(class, true, f)
    }

    /// `issue_with` by `Vm::issue_marked`'s rule: only F's marks prove progress.
    pub(crate) fn issue_marked_with<T, E>(&mut self, class: Class, f: impl FnOnce(&mut Self) -> Result<T, E>) -> Result<T, E> {
        self.issue_with_proving(class, false, f)
    }

    fn issue_with_proving<T, E>(&mut self, class: Class, success_proves: bool, f: impl FnOnce(&mut Self) -> Result<T, E>) -> Result<T, E> {
        crate::boundary::issue_through(self, |cx| &mut *cx.vm, class, |result: &Result<T, E>| success_proves && result.is_ok(), f)
    }

    /// `Vm::settle_take` (`romacs--settle-take`).
    pub(crate) fn settle_take(&mut self) {
        self.vm.settle_take();
    }
}

impl Leaf<'_> {
    /// `romacs-turn-log-summary`'s boundary half: a plist of `:on`,
    /// `:segment`, `:start`, `:boundaries`, `:effects`, `:unpaired-waits`,
    /// `:late-escapes` and `:late-takes`; with RESET, the counts start again
    /// after it is made.
    pub(crate) fn turn_log_summary(&mut self, reset: bool) -> Value {
        let b = self.vm.mutator.boundaries.clone();
        let crossings = b.tally.crossings();
        let boundaries: Vec<(&str, u64)> = Kind::ALL.iter().zip(b.counts).map(|(k, n)| (k.name(), n)).collect();
        let effects: Vec<(&str, u64)> = Class::ALL.iter().zip(crossings.effects).map(|(c, n)| (c.name(), n)).collect();
        let start = self.start_record(b.start, &b.wait);
        let rows = [
            (":on", if self.vm.l1() { Value::TRUE } else { Value::NIL }),
            (":segment", count(self.vm.segment())),
            (":start", start),
            (":boundaries", self.counts(&boundaries)),
            (":effects", self.counts(&effects)),
            (":unpaired-waits", count(crossings.unpaired_waits)),
            (":late-escapes", count(crossings.late_escapes)),
            (":late-takes", count(b.late_takes)),
        ];
        if reset {
            let b = &mut self.vm.mutator.boundaries;
            b.counts = [0; 7];
            b.late_takes = 0;
            b.tally.reset();
        }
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
