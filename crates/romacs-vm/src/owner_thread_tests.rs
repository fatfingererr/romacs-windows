//! Shared mode's refusals on one mutator (`owner_thread.rs`). A refusal ends
//! the process, so each is checked in a child of this test binary: it must
//! abort, its line in the diagnostic file naming what it refused. What the
//! mode allows is checked here.
use super::*;
use crate::Value;

/// A VM with DEFINITIONS evaluated, then WARM, outside the mode: a bare VM
/// interns names as its paths first use them (`intern`'s `obarray`), which
/// the mode refuses as it would a new symbol, so a twin is warmed the same
/// way, by a serial run before the mode. Its zero-argument call trampoline is
/// made too (`Vm::reader_call`), so a call in the mode compiles nothing.
/// Then a turn of the current buffer opens, the mode's home, with `CARDS`
/// cards claimed for it in every table.
fn vm_warm(definitions: &str, warm: &str) -> Vm {
    let mut vm = Vm::new();
    // As a restored world's VM: a buffer takes an `H_BUF` card from the start.
    vm.owner_heaps_restored();
    vm.eval_source_raw("(fset 'p1-nop (lambda () nil)) (set-buffer (get-buffer-create \"p1-home\"))").expect("p1-nop");
    vm.eval_source_raw(definitions).expect("the definitions");
    if !warm.is_empty() { vm.eval_source_raw(warm).expect("the warm forms"); }
    let nop = vm.intern("p1-nop");
    vm.reader_call(nop, &[]).expect("the trampoline");
    crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Open);
    vm.preclaim_home(CARDS);
    vm
}

/// Cards a warm VM claims for its home heap in every table.
const CARDS: usize = 16;

/// One test at a time of those that enter the mode: its count is the
/// process's, which the string memo reads. In the parent, an unexpected
/// refusal's line goes to a file of its own (`romacs-p1-parent-PID` in the
/// temporary directory), which the check prints.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    if std::env::var_os(CHILD).is_none() {
        let _ = open_diagnostic(&std::env::temp_dir().join(format!("romacs-p1-parent-{}", std::process::id())));
    }
    crate::gc_mark::test::alone()
}

/// Call the function NAME in shared mode; the mode ends after it.
fn call_shared(vm: &mut Vm, name: &str) -> crate::Result<Value> {
    let f = vm.intern(name);
    vm.enter_shared();
    let value = vm.reader_call(f, &[]);
    vm.leave_shared();
    value
}

/// Printed V.
fn printed(vm: &Vm, v: Value) -> String {
    crate::handle::Local::new(vm, v).display().expect("printed")
}

const CHILD: &str = "ROMACS_P1_REFUSAL_CHILD";
const DIAGNOSTIC: &str = "ROMACS_P1_REFUSAL_DIAGNOSTIC";

/// TEST runs BODY in a child of this test binary, which must abort with
/// EXPECTED in its diagnostic file. In the child, BODY runs with the abort
/// hook and the diagnostic file set, as a rig sets them.
fn aborts_with(test: &str, expected: &str, body: impl FnOnce()) {
    let line = aborted(test, body);
    assert!(line.contains(expected), "{test}: {line:?} names {expected:?}");
}

/// What a child's line before its refusal notes (`note_name`).
const NOTED: &str = "(noted ";

/// In a child, note NAME, which only the child knows, as what its refusal
/// must name (`aborts_naming`).
fn note_name(name: &str) {
    use std::io::Write as _;
    let path = std::env::var_os(DIAGNOSTIC).expect("a diagnostic file");
    let mut file = std::fs::OpenOptions::new().append(true).open(path).expect("the diagnostic file");
    writeln!(file, "{NOTED}{name})").expect("noted");
}

/// As `aborts_with`, the refusal of KIND naming what the child noted.
fn aborts_naming(test: &str, kind: &str, body: impl FnOnce()) {
    let line = aborted(test, body);
    let noted = line.lines().find_map(|l| l.strip_prefix(NOTED)?.strip_suffix(')')).unwrap_or_else(|| panic!("{test}: {line:?} notes a name"));
    let expected = format!("(owner-refused {kind} {noted:?})");
    assert!(line.contains(&expected), "{test}: {line:?} names {expected:?}");
}

/// TEST runs BODY in a child of this test binary, set up as `aborts_with`'s,
/// which must end cleanly: no refusal, no panic, its diagnostic file empty.
fn runs_cleanly(test: &str, body: impl FnOnce()) {
    if std::env::var_os(CHILD).is_some_and(|child| child == test) {
        install_abort_hook();
        open_diagnostic(std::path::Path::new(&std::env::var_os(DIAGNOSTIC).expect("a diagnostic file"))).expect("opened");
        body();
        std::process::exit(0);
    }
    let (out, line) = child(test);
    assert!(out.status.success() && line.is_empty(), "{test} ran cleanly: {out:?}, its diagnostic {line:?}");
}

/// TEST's child run, as this test binary's own: its output and its
/// diagnostic file's lines.
fn child(test: &str) -> (std::process::Output, String) {
    let file = std::env::temp_dir().join(format!("romacs-p1-diagnostic-{}-{test}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let exe = std::env::current_exe().expect("this test binary");
    let out = std::process::Command::new(exe)
        .args(["--exact", &format!("owner_thread::tests::{test}"), "--test-threads=1", "--nocapture"])
        .env(CHILD, test).env(DIAGNOSTIC, &file).output().expect("a child");
    let line = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(&file);
    (out, line)
}

/// TEST's child, which must abort: its diagnostic file's lines.
fn aborted(test: &str, body: impl FnOnce()) -> String {
    if std::env::var_os(CHILD).is_some_and(|child| child == test) {
        install_abort_hook();
        open_diagnostic(std::path::Path::new(&std::env::var_os(DIAGNOSTIC).expect("a diagnostic file"))).expect("opened");
        body();
        std::process::exit(3);
    }
    let (out, line) = child(test);
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(out.status.signal(), Some(libc::SIGABRT), "{test} aborted: {out:?}, its line {line:?}");
    line
}

/// A child's body: a warm VM, then FUNCTION called in the mode, which must
/// not return.
fn refused_call(definitions: &str, warm: &str, function: &str) -> impl FnOnce() {
    let (definitions, warm, function) = (definitions.to_owned(), warm.to_owned(), function.to_owned());
    move || {
        let mut vm = vm_warm(&definitions, &warm);
        let result = call_shared(&mut vm, &function).map(|v| printed(&vm, v));
        eprintln!("{function} returned {result:?}");
    }
}

/// A child's body: a warm VM, SYMBOL's slot noted, then FUNCTION called in
/// the mode, which must be refused at that slot's write.
fn refused_slot_write(definitions: &str, warm: &str, function: &str, symbol: &str) -> impl FnOnce() {
    let (definitions, warm, function, symbol) = (definitions.to_owned(), warm.to_owned(), function.to_owned(), symbol.to_owned());
    move || {
        let mut vm = vm_warm(&definitions, &warm);
        note_name(&vm.slot(&symbol).to_string());
        let result = call_shared(&mut vm, &function).map(|v| printed(&vm, v));
        eprintln!("{function} returned {result:?}");
    }
}

/// A warm VM's definitions with a buffer of its own current, its
/// per-buffer defaults read, as a unit's buffer is before the mode.
const IN_BUFFER: &str = "(set-buffer (get-buffer-create \"p1-b\")) (insert \"p1\") tab-width";

#[test]
fn a_load_is_refused_naming_its_file() {
    let path = std::env::temp_dir().join("romacs-p1-load.el");
    let file = path.to_str().expect("a UTF-8 path").to_owned();
    if std::env::var_os(CHILD).is_none() { std::fs::write(&path, "nil\n").expect("a file to load"); }
    let load = format!("(load {file:?} nil t t)");
    aborts_with("a_load_is_refused_naming_its_file", &format!("(owner-refused load {file:?})"),
        refused_call(&format!("(fset 'p1-load (lambda () {load}))"), &load, "p1-load"));
}

#[test]
fn a_new_symbol_is_refused_and_an_old_one_is_found() {
    {
        let _alone = alone();
        let mut vm = vm_warm("(fset 'p1-old (lambda () (intern \"car\")))", "(intern \"cdr\")");
        let car = call_shared(&mut vm, "p1-old").expect("found");
        assert_eq!(printed(&vm, car), "car");
    }
    aborts_with("a_new_symbol_is_refused_and_an_old_one_is_found", "(owner-refused intern \"p1-never-seen\")",
        refused_call("(fset 'p1-new (lambda () (intern \"p1-never-seen\")))", "(intern \"cdr\")", "p1-new"));
}

#[test]
fn make_symbol_is_refused() {
    aborts_with("make_symbol_is_refused", "(owner-refused intern \"#:vm2-temp-",
        refused_call("(fset 'p1-u (lambda () (make-symbol \"p1-u\")))", "(make-symbol \"p1-warm\")", "p1-u"));
}

#[test]
fn a_symbol_in_another_obarray_is_refused() {
    aborts_with("a_symbol_in_another_obarray_is_refused", "(owner-refused intern \"p1-in-ob\")",
        refused_call("(setq p1-ob (obarray-make)) (fset 'p1-ob-intern (lambda () (intern \"p1-in-ob\" p1-ob)))",
            "(intern \"p1-warm\" p1-ob)", "p1-ob-intern"));
}

#[test]
fn a_lookup_of_an_absent_buffer_makes_nothing_and_its_making_is_refused() {
    {
        let _alone = alone();
        let mut vm = vm_warm("(fset 'p1-lookup (lambda () (get-buffer \"p1-absent\")))", "(get-buffer \"p1-warm-absent\")");
        let slots = vm.slots.len();
        assert_eq!(call_shared(&mut vm, "p1-lookup").expect("looked up"), Value::NIL);
        assert_eq!(vm.slots.len(), slots, "the lookup made no slot");
    }
    aborts_with("a_lookup_of_an_absent_buffer_makes_nothing_and_its_making_is_refused", "(owner-refused buffer \"p1-absent\")",
        refused_call("(fset 'p1-make (lambda () (get-buffer-create \"p1-absent\")))", "(get-buffer \"p1-warm-absent\")", "p1-make"));
}

#[test]
fn killing_a_buffer_is_refused() {
    aborts_with("killing_a_buffer_is_refused", "(owner-refused buffer \"kill-buffer\")",
        refused_call("(get-buffer-create \"p1-here\") (fset 'p1-kill (lambda () (kill-buffer \"p1-here\")))", "", "p1-kill"));
}

#[test]
fn a_collection_is_refused_and_an_automatic_one_waits() {
    {
        let _alone = alone();
        let mut vm = vm_warm("", "(setq gc-cons-threshold 80000)");
        for _ in 0..20_000 { vm.alloc_cons(Value::NIL, Value::NIL); }
        assert!(vm.collection_due(), "due outside the mode");
        vm.enter_shared();
        assert!(!vm.collection_due(), "deferred in the mode");
        vm.leave_shared();
    }
    aborts_with("a_collection_is_refused_and_an_automatic_one_waits", "(owner-refused collect \"garbage-collect\")",
        refused_call("(fset 'p1-gc (lambda () (garbage-collect)))", "", "p1-gc"));
}

#[test]
fn tree_sitter_is_refused() {
    aborts_with("tree_sitter_is_refused", "(owner-refused treesit \"treesit\")",
        refused_call("(fset 'p1-ts (lambda () (treesit-node-p 1)))", "", "p1-ts"));
}

#[test]
fn sqlite_is_refused() {
    aborts_with("sqlite_is_refused", "(owner-refused sqlite \"sqlite\")",
        refused_call("(fset 'p1-sqlitep (lambda () (sqlitep 1)))", "", "p1-sqlitep"));
}

#[test]
fn a_new_function_id_is_refused() {
    aborts_with("a_new_function_id_is_refused", "(owner-refused function \"new function ",
        refused_call("(fset 'p1-compile (lambda () (eval '(lambda () 1) t)))", "", "p1-compile"));
}

#[test]
fn a_turn_boundary_is_refused() {
    aborts_with("a_turn_boundary_is_refused", "(owner-refused owner \"boundary\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Open);
    });
}

#[test]
fn shared_mode_needs_a_home_turn() {
    aborts_with("shared_mode_needs_a_home_turn", "(owner-refused owner \"no home turn\")", || {
        let mut vm = Vm::new();
        vm.enter_shared();
    });
}

#[test]
fn a_thread_owner_refuses_its_host_calls() {
    aborts_with("a_thread_owner_refuses_its_host_calls", "(owner-refused host \"clock\")", || {
        let mut vm = vm_warm("(fset 'p1-clock (lambda () (current-time)))", "(current-time)");
        set_thread_owner(true);
        let _ = call_shared(&mut vm, "p1-clock");
    });
}

#[test]
fn a_panic_in_the_phase_ends_the_process() {
    aborts_with("a_panic_in_the_phase_ends_the_process", "(owner-panicked ", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        panic!("p1: a panic in the phase");
    });
}

#[test]
fn no_string_memo_is_written_in_shared_mode() {
    let _alone = alone();
    let mut vm = vm_warm("(setq p1-s (make-string 64 ?é)) (fset 'p1-aref (lambda () (aref p1-s 40)))", "");
    let s = vm.eval_source_raw("p1-s").expect("the string");
    let memo = |vm: &Vm| match vm.object_if(s) { Some(crate::data::Object::String(string)) => string.memo(), _ => panic!("a string") };
    let before = memo(&vm);
    let read = call_shared(&mut vm, "p1-aref").expect("read");
    assert_eq!(read, Value::integer('é' as i64).unwrap());
    assert_eq!(memo(&vm), before, "the memo is untouched in the mode");
    let f = vm.intern("p1-aref");
    vm.reader_call(f, &[]).expect("read outside");
    assert_ne!(memo(&vm), before, "outside the mode the memo moves");
}

#[test]
fn a_global_setq_is_refused_naming_its_slot() {
    aborts_naming("a_global_setq_is_refused_naming_its_slot", "slot",
        refused_slot_write("(defvar p1-g 1) (fset 'p1-setq (lambda () (setq p1-g 2)))", "", "p1-setq", "p1-g"));
}

#[test]
fn an_fset_is_refused_naming_its_slot() {
    aborts_naming("an_fset_is_refused_naming_its_slot", "slot",
        refused_slot_write("(fset 'p1-target 'cdr) (fset 'p1-fset (lambda () (fset 'p1-target 'car)))", "", "p1-fset", "p1-target"));
}

/// A `put` on an empty plist writes the slot's plist. One on a key already
/// there changes the plist's cons in place, a heap write the table-side rule
/// refuses.
#[test]
fn a_put_is_refused_naming_its_slot() {
    aborts_naming("a_put_is_refused_naming_its_slot", "slot",
        refused_slot_write("(intern \"p1-pl\") (fset 'p1-put (lambda () (put 'p1-pl 'k 1)))", "", "p1-put", "p1-pl"));
}

#[test]
fn a_let_of_a_special_binds_the_mutators_cell() {
    let _alone = alone();
    let mut vm = vm_warm("(defvar p1-d 1) (fset 'p1-let (lambda () (let ((p1-d 5)) (setq p1-d (1+ p1-d)) p1-d)))", "(p1-let)");
    let bound = call_shared(&mut vm, "p1-let").expect("bound");
    assert_eq!(bound, Value::integer(6).unwrap(), "the let's own value, written in the mode");
    let world = vm.eval_source_raw("p1-d").expect("the world's");
    assert_eq!(world, Value::integer(1).unwrap(), "the world's value is untouched");
}

#[test]
fn a_let_bound_forwarded_global_and_default_are_written() {
    let _alone = alone();
    let mut vm = vm_warm(&format!("{IN_BUFFER} (fset 'p1-fwd (lambda () (list (let ((inhibit-modification-hooks t)) (setq inhibit-modification-hooks nil) inhibit-modification-hooks) (let ((tab-width 3)) (setq tab-width 5) tab-width))))"), "(p1-fwd)");
    let bound = call_shared(&mut vm, "p1-fwd").expect("bound");
    assert_eq!(printed(&vm, bound), "(nil 5)");
    let world = vm.eval_source_raw("(list inhibit-modification-hooks (default-value 'tab-width))").expect("the world's");
    assert_eq!(printed(&vm, world), "(nil 8)", "each binding undone");
}

#[test]
fn a_bare_setq_of_a_forwarded_global_is_refused() {
    aborts_with("a_bare_setq_of_a_forwarded_global_is_refused", "(owner-refused forwarded \"inhibit-modification-hooks\")",
        refused_call("(fset 'p1-imh (lambda () (setq inhibit-modification-hooks t)))", "inhibit-modification-hooks", "p1-imh"));
}

#[test]
fn a_set_default_of_a_per_buffer_variable_is_refused() {
    aborts_with("a_set_default_of_a_per_buffer_variable_is_refused", "(owner-refused forwarded \"tab-width\")",
        refused_call(&format!("{IN_BUFFER} (fset 'p1-default (lambda () (set-default 'tab-width 4)))"), "", "p1-default"));
}

#[test]
fn a_cold_forwarded_fill_is_refused() {
    aborts_naming("a_cold_forwarded_fill_is_refused", "forwarded", || {
        let mut vm = vm_warm("", "");
        let name = vm.forwarded.cold_object_name().expect("a forwarded object variable still cold");
        vm.eval_source_raw(&format!("(fset 'p1-cold (lambda () {name}))")).expect("defined");
        note_name(&format!("fill {name}"));
        let result = call_shared(&mut vm, "p1-cold").map(|v| printed(&vm, v));
        eprintln!("p1-cold ({name}) returned {result:?}");
    });
}

#[test]
fn unintern_is_refused() {
    aborts_with("unintern_is_refused", "(owner-refused obarray \"unintern\")",
        refused_call("(intern \"p1-gone\") (fset 'p1-unintern (lambda () (unintern \"p1-gone\" obarray)))", "", "p1-unintern"));
}

#[test]
fn obarray_clear_is_refused() {
    aborts_with("obarray_clear_is_refused", "(owner-refused obarray \"obarray-clear\")",
        refused_call("(setq p1-ob (obarray-make)) (intern \"p1-in\" p1-ob) (fset 'p1-clear (lambda () (obarray-clear p1-ob)))", "", "p1-clear"));
}

#[test]
fn renaming_a_buffer_is_refused() {
    aborts_with("renaming_a_buffer_is_refused", "(owner-refused buffer \"rename-buffer\")",
        refused_call(&format!("{IN_BUFFER} (fset 'p1-rename (lambda () (rename-buffer \"p1-renamed\")))"), "(get-buffer \"p1-renamed\")", "p1-rename"));
}

#[test]
fn burying_a_buffer_is_refused() {
    aborts_with("burying_a_buffer_is_refused", "(owner-refused buffer \"bury-buffer\")",
        refused_call(&format!("{IN_BUFFER} (fset 'p1-bury (lambda () (bury-buffer-internal (current-buffer))))"), "", "p1-bury"));
}

#[test]
fn swapping_buffer_text_is_refused() {
    aborts_with("swapping_buffer_text_is_refused", "(owner-refused buffer \"buffer-swap-text\")",
        refused_call(&format!("{IN_BUFFER} (fset 'p1-swap (lambda () (buffer-swap-text (current-buffer))))"), "", "p1-swap"));
}

#[test]
fn set_buffer_multibyte_is_refused() {
    aborts_with("set_buffer_multibyte_is_refused", "(owner-refused buffer \"set-buffer-multibyte\")",
        refused_call(&format!("{IN_BUFFER} (fset 'p1-unibyte (lambda () (set-buffer-multibyte nil)))"), "", "p1-unibyte"));
}

#[test]
fn an_indirect_buffer_is_refused_before_it_shares_text() {
    aborts_with("an_indirect_buffer_is_refused_before_it_shares_text", "(owner-refused buffer \"make-indirect-buffer\")",
        refused_call(&format!("{IN_BUFFER} (fset 'p1-indirect (lambda () (make-indirect-buffer (current-buffer) \"p1-ind\")))"), "(get-buffer \"p1-ind\")", "p1-indirect"));
}

#[test]
fn a_thread_owners_random_draw_is_refused() {
    aborts_with("a_thread_owners_random_draw_is_refused", "(owner-refused host \"random\")", || {
        let mut vm = vm_warm("(fset 'p1-random (lambda () (random 10)))", "(random 10)");
        set_thread_owner(true);
        let _ = call_shared(&mut vm, "p1-random");
    });
}

#[test]
fn a_function_change_is_refused() {
    aborts_with("a_function_change_is_refused", "(owner-refused function \"change function 0\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        let _ = vm.functions.change(0);
    });
}

#[test]
fn a_full_collection_is_refused() {
    // `collect` goes through `collect_until_key`, whose guard comes first.
    aborts_with("a_full_collection_is_refused", "(owner-refused collect \"collection\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        vm.collect(&mut []);
    });
}

#[test]
fn a_minor_collection_is_refused() {
    aborts_with("a_minor_collection_is_refused", "(owner-refused collect \"minor\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        let _ = vm.collect_minor(&[]);
    });
}

#[test]
fn a_mark_only_is_refused() {
    aborts_with("a_mark_only_is_refused", "(owner-refused collect \"mark-only\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        let _ = vm.mark_only(&[], false);
    });
}

#[test]
fn a_request_boundary_defers_its_collection() {
    let _alone = alone();
    let mut vm = vm_warm("(fset 'p1-alloc (lambda () (let ((n 0)) (while (< n 20000) (cons n n) (setq n (1+ n))) n)))", "(setq gc-cons-threshold 80000) (p1-alloc)");
    vm.preclaim_home(20_000 / crate::table::CARD + 1);
    let before = vm.gc_stats.collections;
    call_shared(&mut vm, "p1-alloc").expect("ran");
    assert_eq!(vm.gc_stats.collections, before, "no collection in the mode");
}

/// The undo list starts empty: an insert amalgamates into the head entry
/// with a store into its cons (`record_insert`), and this setup's own insert
/// made that cons in the world, before the turn. A rig's home buffer has its
/// undo head made in its own heap, by the prewarm's turns.
#[test]
fn a_home_buffer_is_edited_in_the_mode() {
    let _alone = alone();
    let mut vm = vm_warm(&format!("{IN_BUFFER} (fset 'p1-edit (lambda () (goto-char (point-max)) (insert \"-twin\") (buffer-string)))"), "(setq buffer-undo-list nil)");
    let text = call_shared(&mut vm, "p1-edit").expect("edited");
    assert_eq!(printed(&vm, text), "\"p1-twin\"");
}

#[test]
fn a_store_into_a_world_cons_is_refused() {
    aborts_with("a_store_into_a_world_cons_is_refused", "(owner-refused owner \"store heap 0 entry ",
        refused_call("(put 'p1-world 'k 0) (fset 'p1-put-old (lambda () (put 'p1-world 'k 1)))", "", "p1-put-old"));
}

#[test]
fn a_world_handle_is_refused() {
    aborts_with("a_world_handle_is_refused", "(owner-refused owner \"world handle\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        let _ = vm.objects.alloc_handle(crate::table::WORLD_HEAP, crate::data::Object::Float(0.0), false);
    });
}

#[test]
fn a_card_claim_past_the_preclaimed_is_refused() {
    aborts_with("a_card_claim_past_the_preclaimed_is_refused", "(owner-refused owner \"card-claim ",
        refused_call(&format!("(fset 'p1-many (lambda () (let ((n 0)) (while (< n {}) (cons n n) (setq n (1+ n))) n)))", (CARDS + 2) * crate::table::CARD), "", "p1-many"));
}

#[test]
fn a_push_is_refused() {
    aborts_with("a_push_is_refused", "(owner-refused owner \"push\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        let _ = vm.conses.push((Value::NIL, Value::NIL));
    });
}

#[test]
fn recording_a_buffer_is_refused() {
    aborts_with("recording_a_buffer_is_refused", "(owner-refused buffer \"record-buffer\")", || {
        let mut vm = vm_warm("", "");
        let buffer = vm.buffer_cell();
        vm.enter_shared();
        vm.record_buffer_model(buffer);
    });
}

#[test]
fn leading_the_buffer_order_is_refused() {
    aborts_with("leading_the_buffer_order_is_refused", "(owner-refused buffer \"buffer-order\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        vm.lead_buffer_order(&[]);
    });
}

#[test]
fn a_thread_owners_buffer_name_draw_is_refused() {
    aborts_with("a_thread_owners_buffer_name_draw_is_refused", "(owner-refused host \"random\")", || {
        let mut vm = vm_warm("(rename-buffer \" p1-sp\") (fset 'p1-name (lambda () (generate-new-buffer-name \" p1-sp\")))", "(generate-new-buffer-name \" p1-sp\")");
        set_thread_owner(true);
        let result = call_shared(&mut vm, "p1-name").map(|v| printed(&vm, v));
        eprintln!("p1-name returned {result:?}");
    });
}

#[test]
fn a_cold_per_buffer_default_fill_is_refused() {
    aborts_naming("a_cold_per_buffer_default_fill_is_refused", "forwarded", || {
        let mut vm = vm_warm("", "");
        let name = vm.forwarded.cold_default_name().expect("a per-buffer default still cold");
        vm.eval_source_raw(&format!("(fset 'p1-cold-default (lambda () (default-value '{name})))")).expect("defined");
        note_name(&format!("fill {name}"));
        let result = call_shared(&mut vm, "p1-cold-default").map(|v| printed(&vm, v));
        eprintln!("p1-cold-default ({name}) returned {result:?}");
    });
}

#[test]
fn a_function_replacement_is_refused() {
    aborts_with("a_function_replacement_is_refused", "(owner-refused function \"change function 0\")", || {
        let mut vm = vm_warm("", "");
        let same = vm.functions[0].clone();
        vm.enter_shared();
        vm.functions.set(0, same);
    });
}

#[test]
fn a_bare_setq_of_a_stream_variable_is_refused() {
    aborts_with("a_bare_setq_of_a_stream_variable_is_refused", "(owner-refused forwarded \"this-command\")",
        refused_call("(fset 'p1-this (lambda () (setq this-command 'p1)))", "this-command", "p1-this"));
}

#[test]
fn a_new_local_declaration_is_refused() {
    aborts_with("a_new_local_declaration_is_refused", "(owner-refused slot \"declare-local p1-loc\")",
        refused_call(&format!("(defvar p1-loc 1) {IN_BUFFER} (fset 'p1-local (lambda () (make-local-variable 'p1-loc)))"), "", "p1-local"));
}

/// A thread owner's own run reaches no guarded host access: a loop long
/// enough to poll, allocation in its home heap, and an edit of its home
/// buffer, all in shared mode.
#[test]
fn a_thread_owners_own_run_is_never_refused() {
    runs_cleanly("a_thread_owners_own_run_is_never_refused", || {
        let mut vm = vm_warm(&format!("{IN_BUFFER} (fset 'p1-own (lambda () (let ((n 0) (l nil)) \
            (while (< n 300) (setq l (cons n l) n (1+ n))) (goto-char (point-max)) (insert \"-own\") (length l))))"),
            "(setq buffer-undo-list nil)");
        set_thread_owner(true);
        let n = call_shared(&mut vm, "p1-own").expect("ran");
        set_thread_owner(false);
        assert_eq!(n, Value::integer(300).unwrap());
    });
}

/// Rule 3: with the implicit debugger off, an ordinary `condition-case`
/// catches its error with `debug-on-error` set and `signal-hook-function`
/// bound, calls no hook and reads no variable on the way; with it on, the
/// same call runs the hook (the test's own control).
#[test]
fn the_implicit_debugger_off_catches_an_error_and_reads_no_name() {
    let _alone = alone();
    let mut vm = vm_warm("(defvar p1-hooked nil) (setq debug-on-error t) \
        (fset 'p1-hook (lambda (_condition _data) (setq p1-hooked t))) \
        (fset 'p1-catch (lambda () (let ((signal-hook-function 'p1-hook)) (condition-case nil (car 1) (error 'caught)))))", "");
    let caught = |vm: &mut Vm| {
        let reads = crate::variable_runtime::variable_reads();
        let f = vm.intern("p1-catch");
        let v = vm.reader_call(f, &[]).expect("caught");
        (printed(vm, v), crate::variable_runtime::variable_reads() - reads)
    };
    vm.set_implicit_debug_off(true);
    let (value, reads) = caught(&mut vm);
    assert_eq!(value, "caught");
    let hooked = vm.eval_source_raw("p1-hooked").expect("read");
    assert_eq!(printed(&vm, hooked), "nil", "no hook ran");
    vm.set_implicit_debug_off(false);
    let (value, control) = caught(&mut vm);
    assert_eq!(value, "caught");
    let hooked = vm.eval_source_raw("p1-hooked").expect("read");
    assert_eq!(printed(&vm, hooked), "t", "the control's hook ran");
    assert!(reads < control, "off reads fewer names than on: {reads} against {control}");
}

/// A warm VM (DEFINITIONS) with a second owner: a turn of buffer `p1-other`,
/// made once handles take `H_BUF`'s cards, left a cons in that owner's heap,
/// held by `p1-cell`; then the home turn (`p1-home`'s) opened again, its cards
/// claimed. The other buffer's handle is the value returned beside the VM.
fn vm_with_another_owner(definitions: &str) -> (Vm, Value) {
    use crate::command_loop::{Edge, boundary};
    let mut vm = vm_warm(&format!("(defvar p1-cell nil) {definitions}"), "");
    let other = vm.eval_source_raw("(get-buffer-create \"p1-other\")").expect("the other buffer");
    boundary(&mut vm, Edge::Close);
    vm.eval_source_raw("(set-buffer \"p1-other\")").expect("current");
    boundary(&mut vm, Edge::Open);
    vm.eval_source_raw("(setq p1-cell (list 1 2))").expect("the other owner's cons");
    boundary(&mut vm, Edge::Close);
    vm.eval_source_raw("(set-buffer \"p1-home\")").expect("home again");
    boundary(&mut vm, Edge::Open);
    vm.preclaim_home(CARDS);
    (vm, other)
}

#[test]
fn a_store_into_another_buffers_handle_is_refused() {
    aborts_with("a_store_into_another_buffers_handle_is_refused", "(owner-refused owner \"store heap 255 entry ", || {
        let (mut vm, other) = vm_with_another_owner("");
        let index = other.index(0).expect("a buffer") - 1;
        vm.enter_shared();
        let _ = vm.objects.entry_mut(index);
    });
}

#[test]
fn wiping_a_world_string_is_refused() {
    aborts_with("wiping_a_world_string_is_refused", "(owner-refused owner \"wipe entry ",
        refused_call("(setq p1-secret (copy-sequence \"hunter2\")) (fset 'p1-wipe (lambda () (clear-string p1-secret)))", "", "p1-wipe"));
}

#[test]
fn a_referrers_rebuild_is_refused_and_a_filled_cache_is_read() {
    {
        let _alone = alone();
        let mut vm = vm_warm("", "");
        let _ = vm.referrers();
        vm.enter_shared();
        let _ = vm.referrers();
        vm.leave_shared();
    }
    aborts_with("a_referrers_rebuild_is_refused_and_a_filled_cache_is_read", "(owner-refused owner \"referrers\")", || {
        let mut vm = vm_warm("", "");
        vm.referrers = None;
        vm.enter_shared();
        let _ = vm.referrers();
    });
}

/// The finding-by-running pass's recording: each refusal is recorded, not
/// made, and the run goes on; the same guard twice counts twice, once listed.
#[test]
fn a_recording_lists_each_refusal_and_runs_on() {
    let _alone = alone();
    let mut vm = vm_warm("(defvar p1-r 0) (fset 'p1-twice (lambda () (setq p1-r 1) (setq p1-r 2) (intern \"p1-recorded-new\") p1-r))", "(intern \"p1-warm\")");
    let path = std::env::temp_dir().join(format!("romacs-p1-record-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let twice = vm.intern("p1-twice");
    vm.enter_shared();
    vm.start_recording(&path).expect("recording");
    let value = vm.reader_call(twice, &[]).expect("ran on");
    let kinds = vm.stop_recording();
    vm.leave_shared();
    let text = std::fs::read_to_string(&path).expect("the record");
    let _ = std::fs::remove_file(&path);
    assert_eq!(value, Value::integer(2).unwrap(), "the writes went ahead");
    // The setqs' slot guard, listed once (the new symbol's own slot writes
    // come through the same guard), and the intern's.
    assert_eq!(kinds, 2, "a slot's guard and an intern's: {text}");
    assert_eq!(text.matches("(owner-recorded slot ").count(), 1, "{text}");
    assert!(text.contains("(owner-recorded intern \"p1-recorded-new\""), "{text}");
    assert!(text.lines().any(|l| l.starts_with("(owner-count slot \"N\" ")), "a slot's number, one N: {text}");
    assert!(text.lines().any(|l| l.starts_with("(owner-count intern \"pN-recorded-new\" ")), "{text}");
}

#[test]
fn a_thread_owner_reaches_no_process() {
    aborts_with("a_thread_owner_reaches_no_process", "(owner-refused host \"process\")", || {
        let mut vm = vm_warm("(fset 'p1-processp (lambda () (processp nil)))", "");
        set_thread_owner(true);
        let result = call_shared(&mut vm, "p1-processp").map(|v| printed(&vm, v));
        eprintln!("p1-processp returned {result:?}");
    });
}

#[test]
fn a_char_table_holding_a_world_node_is_refused() {
    aborts_with("a_char_table_holding_a_world_node_is_refused", "(owner-refused owner \"char-table node of entry ", || {
        let literal = format!("#^^[3 0 {}]", vec!["a"; 128].join(" "));
        let mut vm = vm_warm(&format!("(setq p1-sub (car (read-from-string {literal:?})))"), "");
        let sub = vm.eval_source_raw("p1-sub").expect("the world's sub-char-table");
        vm.enter_shared();
        let _ = vm.literal_table_slot(sub);
    });
}

/// TEST runs BODY in a child of this test binary armed as an embedder's start
/// arms it (`crate::process_start`, the panic hook) and nothing else: no
/// diagnostic file, as a rig's process starts. BODY gets the
/// diagnostic file's name to hand to the rig's own entry
/// (`romacs--owner-shared-begin`), and must abort with EXPECTED in it.
fn aborts_through_the_rig(test: &str, expected: &str, body: impl FnOnce(&str)) {
    if std::env::var_os(CHILD).is_some_and(|child| child == test) {
        let path = std::env::var(DIAGNOSTIC).expect("a diagnostic file");
        crate::process_start();
        body(&path);
        std::process::exit(3);
    }
    let (out, line) = child(test);
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(out.status.signal(), Some(libc::SIGABRT), "{test} aborted: {out:?}, its line {line:?}");
    assert!(line.contains(expected), "{test}: {line:?} names {expected:?}");
}

/// A VM whose current buffer is `p1-rig`, DEFINITIONS evaluated and the
/// call trampoline made, with no turn open: the rig opens its own.
fn vm_for_the_rig(definitions: &str) -> Vm {
    let mut vm = Vm::new();
    vm.owner_heaps_restored();
    vm.eval_source_raw("(fset 'p1-nop (lambda () nil)) (set-buffer (get-buffer-create \"p1-rig\"))").expect("the buffer");
    vm.eval_source_raw(definitions).expect("the definitions");
    let nop = vm.intern("p1-nop");
    vm.reader_call(nop, &[]).expect("the trampoline");
    vm
}

/// The rig's own entry arms the failure path and turns the implicit debugger
/// off: a refusal's line reaches the file it names, and a prebound
/// `signal-hook-function` does not run (its `setq` would be refused first).
#[test]
fn the_rig_entry_arms_the_failure_path_and_the_debugger_off() {
    aborts_through_the_rig("the_rig_entry_arms_the_failure_path_and_the_debugger_off", "(owner-refused intern \"p1-rig-new\")", |path| {
        let mut vm = vm_for_the_rig("(intern \"p1-warm\") (setq signal-hook-function nil) (defvar p1-hooked nil) (fset 'p1-hook (lambda (_c _d) (setq p1-hooked t))) \
            (fset 'p1-rig (lambda (diagnostic) (romacs--owner-boundary t) (romacs--owner-shared-begin nil 8 nil diagnostic) \
              (let ((signal-hook-function 'p1-hook)) (condition-case nil (car 1) (error nil))) (intern \"p1-rig-new\")))");
        let diagnostic = vm.make_lisp_string(path.as_bytes().to_vec(), false);
        let f = vm.intern("p1-rig");
        let _ = vm.reader_call(f, &[diagnostic]);
    });
}

/// A panic after the rig's entry ends the process through the hook it
/// installed, its line in the file it named.
#[test]
fn a_panic_after_the_rig_entry_ends_the_process() {
    aborts_through_the_rig("a_panic_after_the_rig_entry_ends_the_process", "(owner-panicked ", |path| {
        let mut vm = vm_for_the_rig("(fset 'p1-begin (lambda (diagnostic) (romacs--owner-boundary t) (romacs--owner-shared-begin nil 8 nil diagnostic)))");
        let diagnostic = vm.make_lisp_string(path.as_bytes().to_vec(), false);
        let f = vm.intern("p1-begin");
        vm.reader_call(f, &[diagnostic]).expect("began");
        panic!("p1: a panic in the rig's phase");
    });
}

#[test]
fn a_native_collection_is_refused_before_it_profiles() {
    aborts_with("a_native_collection_is_refused_before_it_profiles", "(owner-refused collect \"collection\")", || {
        let mut vm = vm_warm("", "");
        vm.enter_shared();
        vm.collect_until_key(&mut [], false);
    });
}

#[test]
fn make_finalizer_is_refused() {
    aborts_with("make_finalizer_is_refused", "(owner-refused collect \"make-finalizer\")",
        refused_call("(fset 'p1-fin (lambda () (make-finalizer #'p1-nop)))", "", "p1-fin"));
}

#[test]
fn a_variable_alias_is_refused_before_it_changes_a_declaration() {
    aborts_with("a_variable_alias_is_refused_before_it_changes_a_declaration", "(owner-refused slot \"alias p1-a2\")",
        refused_call("(intern \"p1-a2\") (intern \"p1-b2\") (fset 'p1-alias (lambda () (defvaralias 'p1-a2 'p1-b2)))", "", "p1-alias"));
}

#[test]
fn undoing_a_variable_alias_is_refused() {
    aborts_with("undoing_a_variable_alias_is_refused", "(owner-refused slot \"unalias p1-al\")",
        refused_call("(defvar p1-base 1) (defvaralias 'p1-al 'p1-base) (fset 'p1-unalias (lambda () (makunbound 'p1-al)))", "", "p1-unalias"));
}

/// A table holding a node another entry holds too, made before the mode (a
/// reader's alias), is refused its write in the mode.
#[test]
fn a_write_through_a_char_table_node_shared_before_the_mode_is_refused() {
    aborts_with("a_write_through_a_char_table_node_shared_before_the_mode_is_refused", "(owner-refused owner \"char-table node shared with another entry\")", || {
        let literal = format!("#^^[1 0 {}]", vec!["a"; 16].join(" "));
        let mut vm = vm_warm(&format!("(defvar p1-ct nil) (setq p1-sub (car (read-from-string {literal:?}))) (fset 'p1-aset (lambda () (aset p1-ct 0 'z)))"), "");
        let sub = vm.eval_source_raw("p1-sub").expect("the sub-char-table");
        let mut fields = vec![Value::NIL; 68];
        fields[4] = sub;
        let table = vm.char_table_from_literal(&fields).expect("the table");
        let slot = vm.slot("p1-ct");
        vm.set_var(slot, table);
        let result = call_shared(&mut vm, "p1-aset").map(|v| printed(&vm, v));
        eprintln!("p1-aset returned {result:?}");
    });
}

#[test]
fn a_grammar_lookup_is_refused_at_tree_sitters_entry() {
    aborts_with("a_grammar_lookup_is_refused_at_tree_sitters_entry", "(owner-refused treesit \"treesit\")",
        refused_call("(fset 'p1-ts-lang (lambda () (treesit-language-available-p 'c)))", "", "p1-ts-lang"));
}

#[test]
fn the_early_parses_readiness_is_refused() {
    aborts_with("the_early_parses_readiness_is_refused", "(owner-refused treesit \"treesit\")",
        refused_call("(fset 'p1-ts-ready (lambda () (romacs--treesit-parsing-p)))", "", "p1-ts-ready"));
}

#[test]
fn a_thread_owners_locale_is_refused() {
    aborts_with("a_thread_owners_locale_is_refused", "(owner-refused host \"locale\")", || {
        let mut vm = vm_warm("(fset 'p1-locale (lambda () (locale-info 'codeset)))", "");
        set_thread_owner(true);
        let result = call_shared(&mut vm, "p1-locale").map(|v| printed(&vm, v));
        eprintln!("p1-locale returned {result:?}");
    });
}

#[test]
fn shared_mode_reads_the_regex_settings_first() {
    let _alone = alone();
    let mut vm = vm_warm("", "");
    vm.enter_shared();
    assert!(romacs_regex::process_settings_resolved(), "resolved before the phase");
    vm.leave_shared();
}

#[test]
fn a_thread_owners_background_compile_is_refused_before_it_changes_state() {
    aborts_with("a_thread_owners_background_compile_is_refused_before_it_changes_state", "(owner-refused host \"background-compile\")", || {
        set_thread_owner(true);
        crate::compiled_lisp::stop_background();
    });
}

#[test]
fn a_thread_owner_reaches_no_inotify() {
    aborts_with("a_thread_owner_reaches_no_inotify", "(owner-refused host \"inotify\")", || {
        let mut vm = vm_warm("(fset 'p1-inotify (lambda () (romacs--inotify-close)))", "");
        set_thread_owner(true);
        let _ = call_shared(&mut vm, "p1-inotify");
    });
}

#[test]
fn a_thread_owner_reaches_no_keeper() {
    aborts_with("a_thread_owner_reaches_no_keeper", "(owner-refused host \"keeper\")", || {
        let mut vm = vm_warm("(fset 'p1-keeper (lambda () (romacs--keeper-call 'attached)))", "(intern \"attached\")");
        set_thread_owner(true);
        let _ = call_shared(&mut vm, "p1-keeper");
    });
}

#[test]
fn a_thread_owner_reaches_no_terminal_host() {
    aborts_with("a_thread_owner_reaches_no_terminal_host", "(owner-refused host \"terminal-host\")", || {
        let mut vm = vm_warm("", "");
        set_thread_owner(true);
        let _ = vm.with_terminal_host(|_| ());
    });
}

#[test]
fn reading_another_owners_entry_is_refused() {
    aborts_with("reading_another_owners_entry_is_refused", "(owner-refused owner \"read heap 2 entry ", || {
        let (mut vm, _) = vm_with_another_owner("(fset 'p1-read-other (lambda () (car p1-cell)))");
        let result = call_shared(&mut vm, "p1-read-other").map(|v| printed(&vm, v));
        eprintln!("p1-read-other returned {result:?}");
    });
}

#[test]
fn reading_another_buffers_handle_is_refused() {
    aborts_with("reading_another_buffers_handle_is_refused", "(owner-refused owner \"read heap 255 entry ", || {
        let (mut vm, other) = vm_with_another_owner("(defvar p1-other-buffer nil) (fset 'p1-name (lambda () (buffer-name p1-other-buffer)))");
        let slot = vm.slot("p1-other-buffer");
        vm.set_var(slot, other);
        let result = call_shared(&mut vm, "p1-name").map(|v| printed(&vm, v));
        eprintln!("p1-name returned {result:?}");
    });
}

/// A shared mode's tables park their entries first and restore them last
/// (`set_shared` asserts the order at each step); stores work after.
#[test]
fn shared_mode_parks_the_entries_first_and_restores_them_last() {
    let mut vm = vm_warm("(defvar p1-c (cons 1 2))", "");
    vm.enter_shared();
    vm.leave_shared();
    assert!(vm.tables_exclusive(), "every table inline again");
    let car = vm.eval_source_raw("(progn (setcar p1-c 3) (car p1-c))").expect("the store");
    assert_eq!(printed(&vm, car), "3");
}

/// TEST runs BODY in a child of this test binary, which must exit normally:
/// the lines BODY wrote to its diagnostic file (`note_name`).
fn ran_in_child(test: &str, body: impl FnOnce(&str)) -> String {
    if std::env::var_os(CHILD).is_some_and(|child| child == test) {
        let path = std::env::var(DIAGNOSTIC).expect("a diagnostic file");
        // Made here: BODY may note a name before any phase opens it.
        std::fs::OpenOptions::new().create(true).append(true).open(&path).expect("the diagnostic file");
        body(&path);
        std::process::exit(3);
    }
    let (out, line) = child(test);
    assert_eq!(out.status.code(), Some(3), "{test} ran to its end: {out:?}, its lines {line:?}");
    line
}

/// The rig's entry refuses before entry without the hook the embedder
/// installs at its start, a refusing phase without a diagnostic file, and a
/// second phase naming another diagnostic file (Sol S2 recheck, finding 4).
#[test]
fn the_rig_entry_needs_the_embedders_hook_and_one_diagnostic_file() {
    let lines = ran_in_child("the_rig_entry_needs_the_embedders_hook_and_one_diagnostic_file", |path| {
        let mut vm = vm_for_the_rig("(intern \"p1-warm\") \
            (fset 'p1-begin (lambda (d) (romacs--owner-boundary t) (condition-case e (progn (romacs--owner-shared-begin nil 8 nil d) 'began) (error (car (cdr e)))))) \
            (fset 'p1-end (lambda () (romacs--owner-shared-end)))");
        let (begin, end) = (vm.intern("p1-begin"), vm.intern("p1-end"));
        let file = vm.make_lisp_string(path.as_bytes().to_vec(), false);
        let other = vm.make_lisp_string(format!("{path}-other").into_bytes(), false);
        let mut call = |vm: &mut Vm, arg: Value| { let v = vm.reader_call(begin, &[arg]).expect("called"); note_name(&printed(vm, v)) };
        call(&mut vm, file);
        crate::process_start();
        call(&mut vm, Value::NIL);
        call(&mut vm, file);
        vm.reader_call(end, &[]).expect("ended");
        call(&mut vm, other);
    });
    let noted: Vec<&str> = lines.lines().filter_map(|l| l.strip_prefix(NOTED)?.strip_suffix(')')).collect();
    assert_eq!(noted.len(), 4, "four begins: {lines:?}");
    assert!(noted[0].contains("panic hook"), "no hook: {noted:?}");
    assert!(noted[1].contains("needs a DIAGNOSTIC"), "no file: {noted:?}");
    assert_eq!(noted[2], "began", "{noted:?}");
    assert!(noted[3].contains("diagnostic file already"), "another file: {noted:?}");
}

/// A rig VM dropped during its phase takes back its thread-owner mark and
/// the process's count of thread owners (Sol S2 recheck, follow-up).
#[test]
fn a_rig_vm_dropped_in_its_phase_takes_back_its_thread_owner_mark() {
    let lines = ran_in_child("a_rig_vm_dropped_in_its_phase_takes_back_its_thread_owner_mark", |path| {
        crate::process_start();
        let before = thread_owners();
        let mut vm = vm_for_the_rig("(intern \"p1-warm\") \
            (fset 'p1-begin (lambda (d) (romacs--owner-boundary t) (romacs--owner-shared-begin nil 8 t d)))");
        let begin = vm.intern("p1-begin");
        let file = vm.make_lisp_string(path.as_bytes().to_vec(), false);
        vm.reader_call(begin, &[file]).expect("began");
        let marked = (thread_owner(), thread_owners());
        drop(vm);
        note_name(&format!("{before} {marked:?} {} {}", thread_owner(), thread_owners()));
    });
    let noted = lines.lines().find_map(|l| l.strip_prefix(NOTED)?.strip_suffix(')')).unwrap_or_else(|| panic!("noted: {lines:?}"));
    let parts: Vec<&str> = noted.split(' ').collect();
    assert_eq!(parts[1], "(true,", "marked in the phase: {noted}");
    assert_eq!(parts[3], "false", "the mark taken back: {noted}");
    assert_eq!(parts[0], parts[4], "the count back where it was: {noted}");
}

/// A home buffer whose handle sits in a world card (made before any
/// owner's heap) is refused shared mode's admission (Sol S2 recheck, 2a).
#[test]
fn a_home_buffer_in_a_world_card_is_refused_admission() {
    aborts_with("a_home_buffer_in_a_world_card_is_refused_admission", "(owner-refused owner \"home buffer outside H_BUF\")", || {
        let mut vm = Vm::new();
        vm.eval_source_raw("(set-buffer (get-buffer-create \"p1-world\"))").expect("a buffer before any owner's heap");
        crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Open);
        vm.preclaim_home(CARDS);
        vm.enter_shared();
    });
}

/// A buffer in a world card is no side: shared mode refuses its read, by
/// its being a buffer, not by its card (Sol S2 recheck, 2b).
#[test]
fn reading_a_buffer_in_a_world_card_is_refused() {
    aborts_with("reading_a_buffer_in_a_world_card_is_refused", "(owner-refused owner \"read world buffer ", || {
        let mut vm = Vm::new();
        vm.eval_source_raw("(defvar p1-wb (get-buffer-create \"p1-world\"))").expect("a buffer before any owner's heap");
        vm.owner_heaps_restored();
        vm.eval_source_raw("(fset 'p1-nop (lambda () nil)) (fset 'p1-read (lambda () (buffer-live-p p1-wb))) \
            (set-buffer (get-buffer-create \"p1-home\"))").expect("the home");
        for name in ["p1-nop", "p1-read"] { let f = vm.intern(name); let _ = vm.reader_call(f, &[]); }
        crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Open);
        vm.preclaim_home(CARDS);
        let result = call_shared(&mut vm, "p1-read").map(|v| printed(&vm, v));
        eprintln!("p1-read returned {result:?}");
    });
}

/// `optimize-char-table` takes the holder test before any node: a world char
/// table is refused as a store (Sol S2 recheck, finding 3), and not at the
/// first comparison of its nodes' values, conses of another owner's whose
/// read would be refused first had a node been reached.
#[test]
fn optimizing_a_world_char_table_is_refused_before_any_node() {
    aborts_with("optimizing_a_world_char_table_is_refused_before_any_node", "(owner-refused owner \"store heap 0 entry ", || {
        let (mut vm, _) = vm_with_another_owner("(defvar p1-ct (make-char-table 'p1)) (fset 'p1-opt (lambda () (optimize-char-table p1-ct)))");
        // Two unequal conses of the other owner's in one leaf: comparing them reads both.
        vm.eval_source_raw("(aset p1-ct 0 p1-cell) (aset p1-ct 1 (cdr p1-cell))").expect("the table's values");
        let result = call_shared(&mut vm, "p1-opt").map(|v| printed(&vm, v));
        eprintln!("p1-opt returned {result:?}");
    });
}

/// The bundled grammars' list is refused at its entry (Sol S2 recheck,
/// finding 5).
#[test]
fn the_bundled_grammars_list_is_refused() {
    aborts_with("the_bundled_grammars_list_is_refused", "(owner-refused treesit \"romacs-treesit-bundled-grammars\")",
        refused_call("(fset 'p1-tsb (lambda () (romacs-treesit-bundled-grammars)))", "", "p1-tsb"));
}

/// A diagnostic file that is a FIFO, its reader there or not, is refused by
/// name and never published: a regular one is accepted after it.
#[test]
fn a_diagnostic_file_that_is_no_regular_file_is_refused() {
    let lines = ran_in_child("a_diagnostic_file_that_is_no_regular_file_is_refused", |path| {
        use rustix::fs::{CWD, FileType, Mode, OFlags};
        let fifo = format!("{path}-fifo");
        rustix::fs::mknodat(CWD, &fifo, FileType::Fifo, Mode::from_raw_mode(0o600), 0).expect("a FIFO");
        let unread = open_diagnostic(std::path::Path::new(&fifo)).is_err();
        let reader = rustix::fs::open(&fifo, OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty()).expect("its reader");
        let read = open_diagnostic(std::path::Path::new(&fifo)).map_err(|e| e.to_string());
        let regular = open_diagnostic(std::path::Path::new(path)).map_err(|e| e.to_string());
        drop(reader);
        std::fs::remove_file(&fifo).expect("the FIFO removed");
        note_name(&format!("{unread} {read:?} {regular:?}"));
    });
    let noted = lines.lines().find_map(|l| l.strip_prefix(NOTED)?.strip_suffix(')')).unwrap_or_else(|| panic!("noted: {lines:?}"));
    assert!(noted.starts_with("true Err(") && noted.contains("-fifo is not a regular file"), "the FIFO refused by name: {noted}");
    assert!(noted.ends_with(" Ok(())"), "nothing was published: {noted}");
}

/// VM in a recorded phase, its record's file open and unlinked.
fn recorded_phase(vm: &mut Vm, name: &str) {
    let path = std::env::temp_dir().join(format!("romacs-p1-{name}-{}", std::process::id()));
    vm.enter_shared();
    vm.start_recording(&path).expect("recording");
    std::fs::remove_file(&path).expect("unlinked");
}

/// A VM whose `p1-set` writes a plain global's slot.
fn vm_setting_a_global() -> Vm {
    vm_warm("(defvar p1-r 0) (fset 'p1-set (lambda () (setq p1-r 1)))", "")
}

/// A VM dropped while its phase was recorded leaves no recording behind: the
/// next VM's refusing phase refuses (Sol S2, the recorder's lifetime).
#[test]
fn a_refusing_phase_after_a_dropped_recording_refuses() {
    aborts_with("a_refusing_phase_after_a_dropped_recording_refuses", "(owner-refused slot ", || {
        let mut recorded = vm_warm("", "");
        recorded_phase(&mut recorded, "dropped");
        drop(recorded);
        let mut vm = vm_setting_a_global();
        let result = call_shared(&mut vm, "p1-set").map(|v| printed(&vm, v));
        eprintln!("p1-set returned {result:?}");
    });
}

/// A dropped phase's recording is released: none is on, and another phase's
/// may begin.
#[test]
fn a_dropped_phase_releases_its_recording() {
    let _alone = alone();
    let mut vm = vm_warm("", "");
    recorded_phase(&mut vm, "released");
    assert_ne!(recording(), 0, "recorded in its phase");
    drop(vm);
    assert_eq!(recording(), 0, "released with it");
    let mut next = vm_warm("", "");
    recorded_phase(&mut next, "next");
    next.leave_shared();
    assert_eq!(recording(), 0, "and at a phase's end");
}

/// A phase that refuses beside another VM's recorded one still refuses: the
/// recorder is its phase's alone.
#[test]
fn a_refusing_phase_beside_a_recorded_one_refuses() {
    aborts_with("a_refusing_phase_beside_a_recorded_one_refuses", "(owner-refused slot ", || {
        let mut recorded = vm_warm("", "");
        let mut vm = vm_setting_a_global();
        recorded_phase(&mut recorded, "beside");
        let result = call_shared(&mut vm, "p1-set").map(|v| printed(&vm, v));
        eprintln!("p1-set returned {result:?}");
    });
}
