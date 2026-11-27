//! Per-mutator value cells (`value_cells.rs`).
use super::*;

/// A VM with the special NAME bound globally to 1: its slot.
fn special(name: &str) -> (Vm, usize) {
    let mut vm = Vm::new();
    vm.eval_source_raw(&format!("(defvar {name} 1)")).expect("a special");
    let slot = vm.slot(name);
    (vm, slot)
}

/// Printed result of SOURCE.
fn eval(vm: &mut Vm, source: &str) -> String {
    let v = vm.eval_source_raw(source).expect("evaluates");
    crate::handle::Local::new(vm, v).display().expect("printed")
}

/// Whether SLOT's cell is on in the running mutator.
fn on(vm: &Vm, slot: usize) -> bool {
    let cell = vm.slots[slot].cell() as usize;
    cell != 0 && vm.mutator.value_cells[cell] != NO_CELL
}

/// A `let` binds the mutator's cell: the world's value stays, reads and
/// writes in the `let` are the cell's, a nested `let` binds the same cell,
/// and the outer unbind turns it off with the world's value untouched.
#[test]
fn a_let_binds_the_mutators_cell_not_the_world() {
    let (mut vm, slot) = special("r3b-v");
    let seen = eval(&mut vm, "(let ((r3b-v 2)) (list r3b-v (let ((r3b-v 3)) (setq r3b-v 4) r3b-v) r3b-v (progn (setq r3b-v 5) r3b-v)))");
    assert_eq!(seen, "(2 4 2 5)");
    assert_eq!(vm.slots[slot].raw_value(), Value::fixnum(1).unwrap(), "the world's value never changed");
    assert!(!on(&vm, slot), "off after the outer let");
    assert_eq!(eval(&mut vm, "r3b-v"), "1");
    vm.bind_variable(slot, Value::fixnum(9).unwrap()).expect("bound");
    assert!(on(&vm, slot));
    assert_eq!(vm.var(slot), Value::fixnum(9).unwrap());
    assert_eq!(vm.slots[slot].raw_value(), Value::fixnum(1).unwrap());
    vm.unbind_one().expect("unbound");
    assert!(!on(&vm, slot));
}

/// An escape out of the `let` turns the cell off as the unbind does.
#[test]
fn an_escape_out_of_the_let_turns_the_cell_off() {
    let (mut vm, slot) = special("r3b-e");
    assert_eq!(eval(&mut vm, "(catch 'out (let ((r3b-e 2)) (throw 'out r3b-e)))"), "2");
    assert!(!on(&vm, slot));
    assert_eq!(eval(&mut vm, "r3b-e"), "1");
}

/// `makunbound` in a `let` unbinds the cell, not the world's value.
#[test]
fn makunbound_in_a_let_is_the_cells() {
    let (mut vm, slot) = special("r3b-u");
    assert_eq!(eval(&mut vm, "(let ((r3b-u 2)) (makunbound 'r3b-u) (boundp 'r3b-u))"), "nil");
    assert_eq!(vm.slots[slot].raw_value(), Value::fixnum(1).unwrap());
    assert_eq!(eval(&mut vm, "r3b-u"), "1");
}

/// Under a `let`, the toplevel value is the world's: read as such, and set,
/// which the unbind writes to the world.
#[test]
fn the_toplevel_value_under_a_let_is_the_worlds() {
    let (mut vm, slot) = special("r3b-t");
    let seen = eval(&mut vm, "(let ((r3b-t 2)) (list (default-toplevel-value 'r3b-t) (progn (set-default-toplevel-value 'r3b-t 5) r3b-t)))");
    assert_eq!(seen, "(1 2)");
    assert_eq!(eval(&mut vm, "r3b-t"), "5");
    assert_eq!(vm.slots[slot].raw_value(), Value::fixnum(5).unwrap());
}

/// A `let` of a buffer-local value is the buffer's, as before: no cell.
#[test]
fn a_buffer_locals_let_takes_no_cell() {
    let (mut vm, slot) = special("r3b-l");
    let seen = eval(&mut vm, "(progn (set-buffer (get-buffer-create \"r3b-l\")) (make-local-variable 'r3b-l) (setq r3b-l 7) (let ((r3b-l 8)) r3b-l))");
    assert_eq!(seen, "8");
    assert_eq!(vm.slots[slot].cell(), 0, "a local's let takes no cell");
    assert_eq!(eval(&mut vm, "r3b-l"), "7");
}

/// D5 and row 2: the current buffer and the match data's buffer are the
/// mutator's cells; the world's slots keep their first value.
#[test]
fn the_current_and_match_buffers_are_the_mutators() {
    let mut vm = Vm::new();
    let (buffer, matched) = (vm.buffer_slot, vm.slot("#:vm2-match-buffer"));
    let (buffer_before, matched_before) = (vm.slots[buffer].raw_value(), vm.slots[matched].raw_value());
    let seen = eval(&mut vm, "(progn (set-buffer (get-buffer-create \"r3b-m\")) (insert \"abc\") (goto-char 1) (re-search-forward \"b\") (list (buffer-name) (match-beginning 0)))");
    assert_eq!(seen, "(\"r3b-m\" 2)");
    assert_eq!(vm.slots[buffer].raw_value(), buffer_before, "the world's current-buffer slot is untouched");
    assert_eq!(vm.slots[matched].raw_value(), matched_before, "the world's match-buffer slot is untouched");
    assert_eq!(vm.var(buffer), vm.buffer_cell());
    assert!(vm.var(matched) != Value::NIL, "the match buffer is the mutator's cell");
}

/// A compacting collection rewrites a cell's value with what it holds.
#[test]
fn a_compaction_forwards_the_cells() {
    let (mut vm, slot) = special("r3b-c");
    vm.eval_source_raw("(setq r3b-junk (make-list 500 'x))").expect("junk");
    let held = vm.eval_source_raw("(list 'kept 1 2 3)").expect("a list");
    vm.bind_variable(slot, held).expect("bound");
    vm.eval_source_raw("(setq r3b-junk nil)").expect("dropped");
    vm.collect_compacting();
    assert_eq!(crate::handle::Local::new(&vm, vm.var(slot)).display().unwrap(), "(kept 1 2 3)");
    vm.unbind_one().expect("unbound");
}

/// The first workload's slots (FIRST-BUILD.md): an owner turn that
/// let-binds `case-fold-search`, searches and sets the buffer writes no
/// world slot, by the count arm's census.
#[cfg(feature = "owner-heaps-count")]
#[test]
fn an_owner_turn_of_the_first_workloads_kind_writes_no_world_slot() {
    let mut vm = Vm::new();
    let source = "(progn (set-buffer (get-buffer-create \"r3b-w\")) (insert \"a\\nb\\n\\nc\\n\") (goto-char 1))";
    vm.eval_source_raw(source).expect("a buffer");
    let job = "(let ((case-fold-search nil)) (set-buffer \"r3b-w\") (while (re-search-forward \"^$\" nil t) (replace-match \"x\")) (match-beginning 0))";
    // Compiled and run once outside the turn, so the turn's own run is the
    // job's alone, not its compilation's.
    vm.eval_source_raw(job).expect("runs");
    vm.eval_source_raw("(goto-char 1)").expect("rewound");
    crate::owner_census::take();
    crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Open);
    vm.eval_source_raw(job).expect("runs");
    crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Close);
    let (slots, _) = crate::owner_census::take();
    let names: Vec<&str> = slots.keys().map(|&i| vm.symbol_names[i].as_str()).collect();
    assert!(names.is_empty(), "world slots written in the turn: {names:?}");
}
