//! Owner turns on one mutator (`owner_heaps.rs`).
use super::*;
use crate::Value;
use crate::table::{H_BUF, WORLD_HEAP};

/// The cons index V names.
fn cons(v: Value) -> usize {
    v.index_if(3).expect("a cons")
}

/// A VM with a current buffer NAME: a turn's begin resolves it, never makes it.
fn vm_in(name: &str) -> Vm {
    let mut vm = Vm::new();
    vm.eval_source_raw(&format!("(set-buffer (get-buffer-create \"{name}\"))")).expect("a buffer");
    vm
}

/// A turn's begin, as the command loop's boundary makes it: its heap.
fn open(vm: &mut Vm) -> u8 {
    crate::command_loop::boundary(vm, crate::command_loop::Edge::Open);
    vm.owner_open_heap().expect("a turn of the current buffer")
}

/// The turn's commit.
fn close(vm: &mut Vm) {
    crate::command_loop::boundary(vm, crate::command_loop::Edge::Close);
    assert_eq!(vm.owner_open_heap(), None, "committed");
}

/// Printed V.
fn printed(vm: &Vm, v: Value) -> String {
    crate::handle::Local::new(vm, v).display().expect("printed")
}

/// A turn's allocations are its owner's, and its stores into a world cons
/// take the slow path; after it, allocation is the world's again.
#[test]
fn a_turn_allocates_in_its_owner_and_stores_into_the_world_slowly() {
    let mut vm = vm_in("owner-heaps-a");
    let world = vm.alloc_cons(Value::NIL, Value::NIL);
    let heap = open(&mut vm);
    assert!(heap != WORLD_HEAP && heap != H_BUF, "an owner's heap: {heap}");
    let owned: Vec<Value> = (0..200).map(|n| vm.alloc_cons(Value::integer(n).unwrap(), Value::NIL)).collect();
    assert!(owned.iter().all(|&v| vm.conses.heap_of(cons(v)) == heap), "every cons in the owner's cards");
    vm.conses.set_car(cons(owned[3]), Value::TRUE);
    vm.conses.set_car(cons(world), Value::TRUE);
    close(&mut vm);
    let after = vm.alloc_cons(Value::NIL, Value::NIL);
    assert_eq!(vm.conses.heap_of(cons(after)), WORLD_HEAP, "the world's again");
    let [turns, owners, allocs, cards, world_stores, frozen, _, _] = vm.owner_heaps_totals();
    assert_eq!((turns, owners, allocs, frozen), (1, 1, 200, 0));
    assert!(cards >= 4, "200 conses take four cards: {cards}");
    assert_eq!(world_stores, 1, "the world cons alone took the slow path");
    assert_eq!(vm.conses[cons(owned[3])].0, Value::TRUE);
    assert_eq!(vm.conses[cons(world)].0, Value::TRUE);
}

/// A buffer is an `H_BUF` handle, made in a turn or not, and the same
/// buffer's turns share one heap.
#[test]
fn buffers_are_handles_and_a_buffer_keeps_its_heap() {
    let mut vm = vm_in("owner-heaps-b");
    let first = open(&mut vm);
    vm.eval_source("(get-buffer-create \"owner-heaps-other\")").expect("a buffer");
    close(&mut vm);
    let buffer = vm.eval_source_raw("(get-buffer \"owner-heaps-other\")").expect("found");
    let index = buffer.index_if(0).expect("an object") - 1;
    assert_eq!(vm.objects.heap_of(index), H_BUF);
    assert_eq!(open(&mut vm), first, "one buffer, one heap");
    close(&mut vm);
}

/// Before any owner's heap a buffer is the world's (a world build's VM),
/// and once the VM is restored it is an `H_BUF` handle, outside a turn too.
#[test]
fn a_restored_vm_makes_buffers_handles_before_any_turn() {
    let mut vm = Vm::new();
    let index = |vm: &mut Vm, name: &str| {
        let b = vm.eval_source_raw(&format!("(get-buffer-create \"{name}\")")).expect("a buffer");
        b.index_if(0).expect("an object") - 1
    };
    let built = index(&mut vm, "owner-heaps-built");
    assert_eq!(vm.objects.heap_of(built), WORLD_HEAP, "a world build's buffer");
    vm.owner_heaps_restored();
    let made = index(&mut vm, "owner-heaps-restored");
    assert_eq!(vm.objects.heap_of(made), H_BUF, "a restored VM's buffer");
    assert_eq!(vm.owner_open_heap(), None, "no turn opened");
}

/// Live owner entries survive a full, stay where they are, and no
/// compaction runs once an owner's card exists.
#[test]
fn owner_entries_never_move() {
    let mut vm = vm_in("owner-heaps-c");
    open(&mut vm);
    vm.eval_source("(setq owner-heaps-kept (make-list 300 'x))").expect("a list");
    close(&mut vm);
    let before = vm.eval_source_raw("owner-heaps-kept").expect("kept");
    assert!(!vm.will_compact() || !vm.has_owned_cards(), "no compaction past an owner's cards");
    vm.collect_compacting();
    let after = vm.eval_source_raw("owner-heaps-kept").expect("kept");
    assert_eq!(before, after, "not moved");
    assert_eq!(vm.eval_source("(length owner-heaps-kept)").expect("a length").display().unwrap(), "300");
}

/// A sweep while a turn is open and its card is partly filled frees the
/// dead behind the bump cursor and leaves the live where they are; the
/// turn's allocation goes on past the card's end, takes the freed entries
/// back, and writes over no live one.
#[test]
fn a_sweep_in_a_turn_keeps_the_live_under_the_cursor() {
    use crate::table::CARD;
    let mut vm = vm_in("owner-heaps-sweep");
    // Freed entries reusable at once, never quarantined (`ROMACS_GC_VERIFY`).
    vm.set_gc_verify(false);
    let heap = open(&mut vm);
    let list = vm.eval_source_raw("(setq owner-heaps-live (list 1 2 3 4 5 6 7 8 9 10))").expect("a list");
    let mut live = Vec::new();
    let mut at = list;
    while let Some(i) = at.index_if(3) {
        live.push(i);
        at = vm.conses[i].1;
    }
    assert!(live.iter().all(|&i| vm.conses.heap_of(i) == heap), "the live list is the owner's");
    // Dead conses, to halfway through the owner's current card.
    let mut dead = Vec::new();
    loop {
        let i = cons(vm.alloc_cons(Value::NIL, Value::NIL));
        dead.push(i);
        if (i + 1) % CARD == CARD / 2 { break; }
    }
    vm.collect_garbage();
    assert_eq!(vm.owner_open_heap(), Some(heap), "the turn stays open");
    let made: Vec<usize> = (0..3 * CARD as i64).map(|n| cons(vm.alloc_cons(Value::integer(n).unwrap(), Value::NIL))).collect();
    assert!(made.iter().all(|&i| vm.conses.heap_of(i) == heap), "every new cons the owner's");
    assert!(made.iter().all(|i| !live.contains(i)), "no live entry handed out again");
    assert!(made.iter().any(|i| dead.contains(i)), "the swept dead taken back");
    assert!(made.iter().any(|&i| i / CARD != dead[dead.len() - 1] / CARD), "past the card's end");
    for (n, &i) in made.iter().enumerate() {
        assert_eq!(vm.conses[i].0, Value::integer(n as i64).unwrap(), "each new cons keeps its value");
    }
    close(&mut vm);
    let kept = vm.eval_source("owner-heaps-live").expect("kept").display().unwrap();
    assert_eq!(kept, "(1 2 3 4 5 6 7 8 9 10)");
}

/// A turn's begin makes no buffer: with none current the segment is the
/// world's, and nothing is allocated.
#[test]
fn a_turn_needs_a_current_buffer_and_makes_none() {
    let mut vm = Vm::new();
    let objects = vm.objects.len();
    crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Open);
    assert_eq!(vm.owner_open_heap(), None, "no owner's turn");
    assert_eq!(vm.objects.len(), objects, "nothing made");
}

/// A nested `Open` commits the open turn and begins the next; its `Close`
/// commits that and reopens the outer owner; a `Close` with none open
/// does nothing.
#[test]
fn boundaries_nest_and_close_idempotently() {
    let mut vm = vm_in("owner-heaps-nest");
    let heap = open(&mut vm);
    assert_eq!(open(&mut vm), heap, "the same owner, a new turn");
    crate::command_loop::boundary(&mut vm, crate::command_loop::Edge::Close);
    assert_eq!(vm.owner_open_heap(), Some(heap), "the outer turn's owner again");
    close(&mut vm);
    close(&mut vm);
    assert_eq!(vm.owner_heaps_totals()[0], 3, "the outer turn's two segments and the nested turn committed");
}

/// P0B-5: a command whose body runs a nested dispatched turn (the nil
/// prologue, as a recursive edit's entry runs it) in another buffer, a
/// wait's segment boundary, and a nested turn a throw to `top-level`
/// leaves, keeps its owner: its next allocation is the owner's, and its
/// store into a world cons takes the `WORLD` check.
#[test]
fn a_nested_turn_and_a_wait_leave_the_outer_owner_standing() {
    // The prologue runs a non-nil `post-command-hook` through
    // `romacs--safe-run-hooks`, the prelude's (vm/hooks.el).
    let mut vm = Vm::new();
    vm.install_lisp_prelude().expect("the prelude");
    vm.eval_source_raw("(set-buffer (get-buffer-create \"owner-heaps-outer\"))").expect("a buffer");
    let world = vm.alloc_cons(Value::NIL, Value::NIL);
    let heap = open(&mut vm);
    vm.eval_source_raw("(save-current-buffer (set-buffer (get-buffer-create \"owner-heaps-inner\")) (romacs--command-loop-prologue nil))")
        .expect("a nested prologue");
    assert_eq!(vm.owner_open_heap(), Some(heap), "the outer owner after the nested turn");
    vm.segment_boundary();
    assert_eq!(vm.owner_open_heap(), Some(heap), "the outer owner after a wait's boundary");
    vm.eval_source_raw("(setq post-command-hook (list (lambda () (throw 'top-level 'escaped))))").expect("a hook that throws");
    let thrown = vm.eval_source_raw("(catch 'top-level (save-current-buffer (set-buffer \"owner-heaps-inner\") (romacs--command-loop-prologue nil)))")
        .expect("the throw caught");
    vm.eval_source_raw("(setq post-command-hook nil)").expect("the hook cleared");
    assert_eq!(printed(&vm, thrown), "escaped", "the nested turn left by the throw");
    assert_eq!(vm.owner_open_heap(), Some(heap), "the outer owner after an escape out of the nested turn");
    let after = vm.alloc_cons(Value::NIL, Value::NIL);
    assert_eq!(vm.conses.heap_of(cons(after)), heap, "the outer owner's allocation");
    let stores = vm.owner_heaps_totals()[4];
    vm.conses.set_car(cons(world), Value::TRUE);
    assert_eq!(vm.owner_heaps_totals()[4], stores + 1, "the world store took the WORLD check");
    close(&mut vm);
}

/// P0B-1: a thaw in a turn, with the owner's card partly filled, places the
/// graph where it predicted: `push` and `extend` append.
#[test]
fn a_thaw_in_a_turn_lands_where_it_predicts() {
    let mut vm = vm_in("owner-heaps-thaw");
    let original = vm.eval_source_raw("(list 1 (vector 2 \"three\") (cons 4 5) \"six\")").expect("a graph");
    let Ok(frozen) = vm.freeze(original) else { panic!("frozen") };
    open(&mut vm);
    // Part of the owner's first card, with free entries left after.
    for n in 0..5 {
        vm.alloc_cons(Value::integer(n).unwrap(), Value::NIL);
    }
    let Ok(thawed) = vm.thaw(frozen) else { panic!("thawed") };
    close(&mut vm);
    assert_eq!(printed(&vm, thawed), printed(&vm, original));
    assert_eq!(printed(&vm, thawed), "(1 [2 \"three\"] (4 . 5) \"six\")");
}

/// P0B-2: switching L1, and replaying, inside an open turn keep the turn's
/// bits: allocation stays the owner's and a world store stays slow.
#[test]
fn l1_switches_in_a_turn_keep_the_turn() {
    let mut vm = vm_in("owner-heaps-l1");
    let world = vm.alloc_cons(Value::NIL, Value::NIL);
    let heap = open(&mut vm);
    for (step, switch) in [(1, 0), (2, 1), (3, 2), (4, 3)] {
        match switch {
            0 => vm.set_l1(true),
            1 => vm.set_replaying(true),
            2 => vm.set_replaying(false),
            _ => vm.set_l1(false),
        }
        let owned = vm.alloc_cons(Value::NIL, Value::NIL);
        assert_eq!(vm.conses.heap_of(cons(owned)), heap, "step {step}: the owner's");
        vm.conses.set_car(cons(world), Value::integer(step).unwrap());
        assert_eq!(vm.owner_heaps_totals()[4], step as u64, "step {step}: the world store is slow");
    }
    close(&mut vm);
}

/// P0B-3: a compaction before the owner has a card moves its buffer, and
/// the buffer keeps its heap; another buffer does not take it.
#[test]
fn an_owner_buffer_keeps_its_heap_through_a_compaction() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq owner-heaps-junk nil) (let ((i 0)) (while (< i 2000) (setq owner-heaps-junk (cons (copy-sequence \"x\") owner-heaps-junk)) (setq i (1+ i))))")
        .expect("junk objects");
    vm.eval_source_raw("(set-buffer (get-buffer-create \"owner-heaps-moved\"))").expect("a buffer");
    vm.eval_source_raw("(get-buffer-create \"owner-heaps-other\")").expect("another");
    let index = |vm: &mut Vm, name: &str| {
        let b = vm.eval_source_raw(&format!("(get-buffer \"{name}\")")).expect("found");
        b.index_if(0).expect("an object") - 1
    };
    let before = index(&mut vm, "owner-heaps-moved");
    let heap = open(&mut vm);
    close(&mut vm);
    assert!(!vm.has_owned_cards(), "the empty turn claimed no card");
    vm.eval_source_raw("(setq owner-heaps-junk nil)").expect("dropped");
    vm.collect_compacting();
    assert!(index(&mut vm, "owner-heaps-moved") < before, "the compaction moved the buffer");
    assert_eq!(open(&mut vm), heap, "its heap followed it");
    close(&mut vm);
    vm.eval_source_raw("(set-buffer \"owner-heaps-other\")").expect("the other");
    assert_ne!(open(&mut vm), heap, "another buffer's own heap");
    close(&mut vm);
}

/// P0B-3: no image is captured of an open turn, or of owners' cards.
#[test]
fn a_capture_refuses_owner_state() {
    for left_open in [true, false] {
        let mut vm = vm_in("owner-heaps-capture");
        open(&mut vm);
        vm.alloc_cons(Value::NIL, Value::NIL);
        if !left_open {
            close(&mut vm);
        }
        let path = std::env::temp_dir().join(format!("romacs-owner-capture-{}-{left_open}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        let refused = crate::world::image::capture(vm, (), &file, [0; 32]).unwrap_err();
        let written = file.metadata().unwrap().len();
        let _ = std::fs::remove_file(&path);
        assert!(refused.contains("owner heaps"), "{refused}");
        assert_eq!(written, 0, "nothing written");
    }
}

/// P0B-4: with free entries only in owners' cards, world allocations search
/// once a sweep, not once each: what they cross is the owners' cards once,
/// whatever the number of allocations.
#[test]
fn world_allocation_does_not_rescan_owner_cards() {
    for cards in [4u64, 64] {
        let mut t: crate::table::Table<u64> = crate::table::Table::default();
        t.open_owner(1);
        for n in 0..cards * 64 {
            t.alloc(n);
        }
        t.close_owner();
        // Every owner entry dies: free entries in owners' cards alone.
        let freed = t.sweep(false, |entry| *entry = u64::MAX);
        assert_eq!(freed as u64, cards * 64);
        let before = t.heaps_searched();
        for n in 0..1000 {
            t.alloc(n);
        }
        // One search, one card each: not 1000 times that.
        assert!(t.heaps_searched() - before <= cards + 1, "searched {} cards for {cards} owner cards", t.heaps_searched() - before);
    }
}
