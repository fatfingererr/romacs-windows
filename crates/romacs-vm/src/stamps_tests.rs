//! L1's stamps: off touches none, the three states, the boundary, enabling,
//! exhaustion, and the stamps moving with their entries.
use super::*;
use crate::Value;
use crate::stamps::Heap;
use crate::table::Table;

fn cons_index(v: Value) -> usize {
    v.index_if(3).expect("a cons")
}

#[test]
fn off_touches_no_stamp() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq st-x (list 1 2 3)) (setcar st-x 4) (setq st-v (make-vector 3 nil)) (aset st-v 0 st-x) (fset 'st-f (lambda () st-x)) (setq st-h (make-hash-table)) (puthash 'k st-x st-h) (remhash 'k st-h) (garbage-collect)")
        .expect("runs");
    assert!(!vm.l1());
    for heap in vm.heaps() {
        let (flags, stamps, _) = heap.l1_parts();
        assert_eq!(*flags, 0, "off, a heap's flag byte is 0");
        assert!(stamps.is_empty(), "off, no heap holds a stamp");
    }
}

#[test]
fn three_states() {
    let mut vm = Vm::new();
    let old = cons_index(vm.alloc_cons(Value::NIL, Value::NIL));
    vm.set_l1(true);
    let born = cons_index(vm.alloc_cons(Value::NIL, Value::NIL));
    assert_eq!(vm.conses.stamps().state(old), Some(Stamp::Old), "made before L1 went on");
    assert_eq!(vm.conses.stamps().state(born), Some(Stamp::Born));
    vm.conses.set_car(born, Value::TRUE);
    assert_eq!(vm.conses.stamps().state(born), Some(Stamp::Born), "a store into a born entry logs nothing");
    vm.conses.set_cdr(old, Value::TRUE);
    assert_eq!(vm.conses.stamps().state(old), Some(Stamp::Logged), "the first store into an old one");
    vm.segment_boundary();
    assert_eq!(vm.conses.stamps().state(old), Some(Stamp::Old), "a boundary makes everything old");
    assert_eq!(vm.conses.stamps().state(born), Some(Stamp::Old));
}

#[test]
fn every_heap_is_stamped() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq st-sym 1) (fset 'st-fn (lambda () 1))").expect("runs");
    vm.set_l1(true);
    let slot = vm.slot("st-sym");
    assert_eq!(vm.slots.stamps().state(slot), Some(Stamp::Old));
    vm.slots[slot].value = Value::NIL;
    assert_eq!(vm.slots.stamps().state(slot), Some(Stamp::Logged));
    let fresh = vm.slot("st-fresh-symbol-made-with-l1-on");
    assert_eq!(vm.slots.stamps().state(fresh), Some(Stamp::Born), "a slot pushed while on is born");
    let cell = vm.alloc_cell(Value::NIL);
    assert_eq!(vm.cells.stamps().state(cell), Some(Stamp::Born));
    for heap in vm.heaps() {
        let (_, stamps, len) = heap.l1_parts();
        assert_eq!(stamps.len(), len, "a stamp for every entry while on");
    }
}

#[test]
fn enabling_advances_the_segment() {
    let mut vm = Vm::new();
    let s = vm.segment;
    vm.set_l1(true);
    assert_eq!(vm.segment, s + 1, "enabling is a boundary");
    let i = cons_index(vm.alloc_cons(Value::NIL, Value::NIL));
    assert_eq!(vm.conses.stamps().state(i), Some(Stamp::Born));
    vm.set_l1(false);
    assert!(vm.conses.stamps().is_empty(), "off holds no stamp");
    vm.set_l1(true);
    assert_eq!(vm.segment, s + 3);
    assert_eq!(vm.conses.stamps().state(i), Some(Stamp::Old), "what was born before the enable reads old");
}

#[test]
fn exhaustion_is_checked() {
    assert_eq!(born_stamp(LAST_SEGMENT + 1, 0), Err(SegmentsExhausted), "no wrap");
    assert_eq!(born_stamp(LAST_SEGMENT + 9, 9), Ok(born_stamp(LAST_SEGMENT, 0).expect("fits")));
    assert!(born_stamp(LAST_SEGMENT, 0).expect("fits").checked_add(1).is_some(), "the last segment's logged stamp fits");
    let mut vm = Vm::new();
    vm.set_l1(true);
    vm.segment = LAST_SEGMENT - 1;
    vm.segment_boundary();
    let i = cons_index(vm.alloc_cons(Value::NIL, Value::NIL));
    assert_eq!(vm.conses.stamps().state(i), Some(Stamp::Born));
    // A stamp kept outside the heaps, as `S` itself (L1b's text family's).
    let kept = vm.segment;
    vm.segment_boundary();
    assert_eq!(vm.segment, LAST_SEGMENT + 1, "S goes on rising past the heaps' room");
    assert_ne!(kept, vm.segment, "so what was born before never reads born again");
    assert_eq!(vm.conses.stamps().state(i), Some(Stamp::Old), "every heap stamp reads old");
    let j = cons_index(vm.alloc_cons(Value::NIL, Value::NIL));
    assert_eq!(vm.conses.stamps().state(j), Some(Stamp::Born));
    vm.conses.set_car(i, Value::TRUE);
    assert_eq!(vm.conses.stamps().state(i), Some(Stamp::Logged));
}

/// A table of N entries with L1 on, the odd ones then stored into.
fn stamped(n: usize) -> Table<Value> {
    let mut t = Table::default();
    let (flags, stamps, _) = t.l1_parts();
    *flags = L1;
    stamps.open(born_stamp(5, 0).expect("fits"));
    stamps.enable(true, 0);
    // With owner heaps a store tests its heap's copy of the byte, which
    // `Vm::set_l1` keeps; a raw write keeps it here.
    #[cfg(feature = "owner-heaps")]
    t.sync_heap_flags();
    for _ in 0..n {
        t.push(Value::NIL);
    }
    t.l1_parts().1.open(born_stamp(6, 0).expect("fits"));
    for i in (1..n).step_by(2) {
        t.set(i, Value::TRUE);
    }
    t
}

#[test]
fn stamps_move_with_their_entries() {
    let mut t = stamped(6);
    let states = |t: &Table<Value>| (0..t.len()).map(|i| t.stamps().state(i).expect("a stamp")).collect::<Vec<_>>();
    assert_eq!(states(&t), [Stamp::Old, Stamp::Logged, Stamp::Old, Stamp::Logged, Stamp::Old, Stamp::Logged]);
    // Entries 0 and 3 die; the rest move down in order.
    let map = [usize::MAX, 0, 1, usize::MAX, 2, 3];
    t.collector_compact(&map, |_| {});
    assert_eq!(states(&t), [Stamp::Logged, Stamp::Old, Stamp::Old, Stamp::Logged]);
    t.collector_prepend(2, || Value::NIL);
    assert_eq!(states(&t), [Stamp::Old, Stamp::Old, Stamp::Logged, Stamp::Old, Stamp::Old, Stamp::Logged], "fillers are old");
    let i = t.alloc(Value::NIL);
    assert_eq!(t.stamps().len(), t.len());
    assert_eq!(t.stamps().state(i), Some(Stamp::Born), "a reused or pushed entry is born");
}

#[test]
fn an_empty_heap_with_l1_on_keeps_its_stamps() {
    let mut t = stamped(0);
    t.collector_prepend(3, || Value::NIL);
    assert_eq!(t.stamps().len(), 3, "fillers in front of nothing are stamped while on");
    t.collector_compact(&[0, usize::MAX, 1], |_| {});
    assert_eq!(t.stamps().len(), 2);
    let i = t.alloc(Value::NIL);
    assert_eq!(t.stamps().state(i), Some(Stamp::Born));
}

/// The instructions a boundary costs in Rust, off and on (L1b-0 runs one at
/// every turn's open and close and every wait): a counted loop, its figures
/// printed. Run with `--ignored --nocapture`.
#[test]
#[ignore = "a measurement: run it alone, with --ignored --nocapture"]
fn boundary_cost() {
    const N: u64 = 100_000;
    let Some(_) = crate::host::thread_instructions() else { return };
    let mut vm = Vm::new();
    let per = |vm: &mut Vm| {
        let start = crate::host::thread_instructions().expect("a counter");
        for _ in 0..N {
            vm.segment_boundary();
        }
        (crate::host::thread_instructions().expect("a counter") - start) / N
    };
    let off = per(&mut vm);
    vm.set_l1(true);
    let on = per(&mut vm);
    let held = cons_index(vm.alloc_cons(Value::NIL, Value::NIL));
    let start = crate::host::thread_instructions().expect("a counter");
    for _ in 0..N {
        vm.segment_boundary();
        vm.conses.set_car(held, Value::NIL);
    }
    let one_image = (crate::host::thread_instructions().expect("a counter") - start) / N;
    println!("segment_boundary: off {off}, on {on}, on with one image to drop (and its store) {one_image} instructions");
    assert!(off <= 10, "off, a boundary is S += 1: {off}");
}
