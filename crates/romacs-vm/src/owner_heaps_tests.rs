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
    let heap = vm.owner_turn_open().expect("a turn");
    assert!(heap != WORLD_HEAP && heap != H_BUF, "an owner's heap: {heap}");
    let owned: Vec<Value> = (0..200).map(|n| vm.alloc_cons(Value::integer(n).unwrap(), Value::NIL)).collect();
    assert!(owned.iter().all(|&v| vm.conses.heap_of(cons(v)) == heap), "every cons in the owner's cards");
    vm.conses.set_car(cons(owned[3]), Value::TRUE);
    vm.conses.set_car(cons(world), Value::TRUE);
    vm.owner_turn_close().expect("closed");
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
    let first = vm.owner_turn_open().expect("a turn");
    vm.eval_source("(get-buffer-create \"owner-heaps-other\")").expect("a buffer");
    vm.owner_turn_close().expect("closed");
    let buffer = vm.eval_source_raw("(get-buffer \"owner-heaps-other\")").expect("found");
    let index = buffer.index_if(0).expect("an object") - 1;
    assert_eq!(vm.objects.heap_of(index), H_BUF);
    assert_eq!(vm.owner_turn_open().expect("again"), first, "one buffer, one heap");
    vm.owner_turn_close().expect("closed");
}

/// Live owner entries survive a full, stay where they are, and no
/// compaction runs once an owner's card exists.
#[test]
fn owner_entries_never_move() {
    let mut vm = vm_in("owner-heaps-c");
    vm.owner_turn_open().expect("a turn");
    vm.eval_source("(setq owner-heaps-kept (make-list 300 'x))").expect("a list");
    vm.owner_turn_close().expect("closed");
    let before = vm.eval_source_raw("owner-heaps-kept").expect("kept");
    assert!(!vm.will_compact() || !vm.has_owned_cards(), "no compaction past an owner's cards");
    vm.collect_compacting();
    let after = vm.eval_source_raw("owner-heaps-kept").expect("kept");
    assert_eq!(before, after, "not moved");
    assert_eq!(vm.eval_source("(length owner-heaps-kept)").expect("a length").display().unwrap(), "300");
}

/// A turn's begin makes no buffer: with none current it is refused.
#[test]
fn a_turn_needs_a_current_buffer_and_makes_none() {
    let mut vm = Vm::new();
    let objects = vm.objects.len();
    assert!(vm.owner_turn_open().unwrap_err().contains("current buffer"));
    assert_eq!(vm.objects.len(), objects, "nothing made");
}

/// P0B-1: a thaw in a turn, with the owner's card partly filled, places the
/// graph where it predicted: `push` and `extend` append.
#[test]
fn a_thaw_in_a_turn_lands_where_it_predicts() {
    let mut vm = vm_in("owner-heaps-thaw");
    let original = vm.eval_source_raw("(list 1 (vector 2 \"three\") (cons 4 5) \"six\")").expect("a graph");
    let Ok(frozen) = vm.freeze(original) else { panic!("frozen") };
    vm.owner_turn_open().expect("a turn");
    // Part of the owner's first card, with free entries left after.
    for n in 0..5 {
        vm.alloc_cons(Value::integer(n).unwrap(), Value::NIL);
    }
    let Ok(thawed) = vm.thaw(frozen) else { panic!("thawed") };
    vm.owner_turn_close().expect("closed");
    assert_eq!(printed(&vm, thawed), printed(&vm, original));
    assert_eq!(printed(&vm, thawed), "(1 [2 \"three\"] (4 . 5) \"six\")");
}

/// P0B-2: switching L1, and replaying, inside an open turn keep the turn's
/// bits: allocation stays the owner's and a world store stays slow.
#[test]
fn l1_switches_in_a_turn_keep_the_turn() {
    let mut vm = vm_in("owner-heaps-l1");
    let world = vm.alloc_cons(Value::NIL, Value::NIL);
    let heap = vm.owner_turn_open().expect("a turn");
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
    vm.owner_turn_close().expect("closed");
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
    let heap = vm.owner_turn_open().expect("an empty turn");
    vm.owner_turn_close().expect("closed");
    assert!(!vm.has_owned_cards(), "the empty turn claimed no card");
    vm.eval_source_raw("(setq owner-heaps-junk nil)").expect("dropped");
    vm.collect_compacting();
    assert!(index(&mut vm, "owner-heaps-moved") < before, "the compaction moved the buffer");
    assert_eq!(vm.owner_turn_open().expect("again"), heap, "its heap followed it");
    vm.owner_turn_close().expect("closed");
    vm.eval_source_raw("(set-buffer \"owner-heaps-other\")").expect("the other");
    assert_ne!(vm.owner_turn_open().expect("the other's"), heap, "another buffer's own heap");
    vm.owner_turn_close().expect("closed");
}

/// P0B-3: no image is captured of an open turn, or of owners' cards.
#[test]
fn a_capture_refuses_owner_state() {
    for open in [true, false] {
        let mut vm = vm_in("owner-heaps-capture");
        vm.owner_turn_open().expect("a turn");
        vm.alloc_cons(Value::NIL, Value::NIL);
        if !open {
            vm.owner_turn_close().expect("closed");
        }
        let path = std::env::temp_dir().join(format!("romacs-owner-capture-{}-{open}", std::process::id()));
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
