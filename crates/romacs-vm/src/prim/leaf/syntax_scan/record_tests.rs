//! A forward list scan records a leaf's summaries from its own plain read
//! of the leaf (`crate::syntax_index::forward`): nothing is read to make
//! a summary, and nothing twice.
use crate::Vm;

/// Whether this process is the one the test NAME (its path under
/// `prim::leaf::syntax_scan`) runs its body in, running it alone in a
/// child otherwise: a test of what a later call reuses reads a context the
/// char-table writes of any other test in the process would invalidate.
pub(super) fn own_process(name: &str) -> bool {
    const CHILD: &str = "ROMACS_SYNTAX_RECORD_CHILD";
    let own = format!("prim::leaf::syntax_scan::{name}");
    if std::env::var(CHILD).is_ok_and(|child| child == own) {
        return true;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &own, "--nocapture"]).env(CHILD, &own).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
    false
}

/// The syntax reads and the value of SCAN in a fresh buffer TEXT inserts,
/// with the summaries inhibited or not, and the leaves the indexed one
/// summarized.
fn reads(text: &str, scan: &str, inhibited: bool) -> (usize, String, i64) {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source_raw(&format!("(progn (set-buffer (get-buffer-create \"reads\")) {text} (setq romacs-inhibit-syntax-summaries {}))",
                                if inhibited { "t" } else { "nil" })).unwrap();
    let before = super::READS.with(std::cell::Cell::get);
    let value = vm.eval_source_raw(&format!("(condition-case err {scan} (error err))")).unwrap();
    let reads = super::READS.with(std::cell::Cell::get) - before;
    let value = vm.display(value).unwrap();
    let scans = vm.eval_source_raw("(plist-get (romacs-syntax-summaries-stats) :leaf-scans)").unwrap().integer_value().unwrap_or(0);
    (reads, value, scans)
}

/// fontify-el chunk 137's shape: a COUNT 1 `scan-sexps' from an opener
/// whose match lies past the first leaf boundary after the scan's handover
/// to the index, 827 characters into its leaf, and a variant with the
/// match on the leaf's last byte. The indexed scan reads what the plain one
/// reads, but for the checks of a few cuts: the leaf the match ends in is
/// read once and recorded by no one, so the leaves recorded are at most the
/// whole ones before it.
#[test]
fn a_match_inside_a_leaf_is_read_once() {
    for closer in [5 * 1024 + 827, 6 * 1024 - 1] {
        // Words of one letter, so the scan takes a step a character or two.
        let pairs = (closer - 1) / 2;
        let pad = closer - 1 - 2 * pairs;
        let text = format!("(insert \"(\" (apply #'concat (make-list {pairs} \"a \")) (make-string {pad} ?a) \")\" (make-string 20000 ?b))");
        let scan = "(scan-sexps 1 1)";
        let (plain, value, _) = reads(&text, scan, true);
        let (indexed, served, scans) = reads(&text, scan, false);
        assert_eq!(served, value, "the closer at offset {closer}");
        assert_eq!(value, (closer + 2).to_string(), "the match");
        assert!(indexed <= plain + 80, "the closer at offset {closer}: {indexed} syntax reads indexed, {plain} plain");
        let before = i64::try_from(closer / crate::syntax_index::LEAF).unwrap();
        assert!(scans <= before, "the closer at offset {closer}: {scans} leaves recorded, of {before} whole ones before its leaf");
    }
}

/// A floor assignment of `last_good' that stores the value it had: one
/// opener, then 6,000 word characters. `(scan-lists 1 10000 0)' reads the
/// opener at the floor, setting `last_good' to 1, which it was already;
/// `(scan-lists 0 10000 0)' starts with `last_good' 0 at the same key. Both
/// signal the same error as the plain scanner, the second folding the
/// first leaf on what the first recorded (Sol's S1c B1).
#[test]
fn a_floor_assignment_is_recorded_even_where_it_keeps_the_value() {
    if !own_process("record_tests::a_floor_assignment_is_recorded_even_where_it_keeps_the_value") {
        return;
    }
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    let shown = |vm: &mut Vm, source: &str| {
        let value = vm.eval_source_raw(source).unwrap();
        vm.display(value).unwrap()
    };
    shown(&mut vm, "(progn (set-buffer (get-buffer-create \"floor\")) (insert \"(\" (make-string 6000 ?a)))");
    let error = "(scan-error \"Unbalanced parentheses\" 1 6002)";
    assert_eq!(shown(&mut vm, "(condition-case err (scan-lists 1 10000 0) (scan-error err))"), error);
    let skipped = shown(&mut vm, "(plist-get (romacs-syntax-summaries-stats) :skipped)");
    assert_eq!(shown(&mut vm, "(condition-case err (scan-lists 0 10000 0) (scan-error err))"), error);
    let folded = shown(&mut vm, "(plist-get (romacs-syntax-summaries-stats) :skipped)");
    assert!(folded.parse::<i64>().unwrap() - skipped.parse::<i64>().unwrap() >= 1024, "the second call folded the first leaf: {skipped} then {folded}");
}
