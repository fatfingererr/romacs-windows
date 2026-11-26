//! L1's heap parts: one image per location and segment, the holder-only
//! kinds, the collector's writes and replay past the hooks, fresh ids and
//! reused symbol slots born, the slot-write seam, and the parts as roots
//! through a compaction.
use super::*;
use crate::Vm;

thread_local! {
    /// Text images zeroed on this thread (`Image::wipe`), for tests.
    pub(super) static WIPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn cons(vm: &mut Vm, car: Value) -> usize {
    vm.alloc_cons(car, Value::NIL).index_if(3).expect("a cons")
}

fn object(v: Value) -> usize {
    v.index_if(0).expect("an object") - 1
}

fn kinds(part: &[(usize, Image)]) -> Vec<(usize, String)> {
    part.iter().map(|(i, image)| (*i, format!("{image:?}"))).collect()
}

fn parts_empty(vm: &mut Vm) -> bool {
    vm.heaps().into_iter().all(|heap| heap.l1_parts().1.part().is_empty())
}

#[test]
fn one_image_per_location_and_segment() {
    let mut vm = Vm::new();
    let old = cons(&mut vm, Value::TRUE);
    vm.set_l1(true);
    let born = cons(&mut vm, Value::NIL);
    vm.conses.set_car(born, Value::TRUE);
    assert!(vm.conses.stamps().part().is_empty(), "a born cons is imaged by nothing");
    vm.conses.set_car(old, Value::NIL);
    vm.conses.set_cdr(old, Value::TRUE);
    let part = vm.conses.stamps().part();
    assert_eq!(part.len(), 1, "the second store into the same cons takes nothing");
    assert!(matches!(part[0], (i, Image::Cons(Value::TRUE, Value::NIL)) if i == old), "the cons as it was");
    vm.segment_boundary();
    assert!(parts_empty(&mut vm), "every boundary empties the parts");
    vm.conses.set_car(old, Value::TRUE);
    assert_eq!(vm.conses.stamps().part().len(), 1, "old again in the next segment");
}

#[test]
fn off_keeps_no_image() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-x (list 1 2)) (setcar hp-x 3) (setq hp-v (make-vector 70 0)) (aset hp-v 69 hp-x) (fset 'hp-f (lambda () 1))")
        .expect("runs");
    assert!(parts_empty(&mut vm));
    assert_eq!(vm.mutator.l1_ordered, crate::stamps::OrderedCalls::default());
}

#[test]
fn holder_only_kinds() {
    let mut vm = Vm::new();
    let small = object(vm.allocate_object(Object::Vector(vec![Value::NIL; SMALL])));
    let big = object(vm.allocate_object(Object::Vector(vec![Value::NIL; SMALL + 1])));
    let record = object(vm.allocate_object(Object::Record(vec![Value::NIL; 2])));
    vm.set_l1(true);
    vm.update_element(small, 0, Value::TRUE).expect("a slot");
    vm.update_element(big, 0, Value::TRUE).expect("a slot");
    vm.update_element(record, 1, Value::TRUE).expect("a slot");
    let part = kinds(vm.objects.stamps().part());
    let want = [(small, "Whole".to_string()), (big, "Holder".to_string()), (record, "Holder".to_string())];
    assert_eq!(part, want, "a small vector whole; a big one and a record hold their place alone");
}

#[test]
fn the_slot_write_seam() {
    let mut vm = Vm::new();
    let old = object(vm.allocate_object(Object::Vector(vec![Value::NIL; SMALL + 1])));
    vm.set_l1(true);
    let ordered = |vm: &Vm| vm.mutator.l1_ordered.slots;
    vm.update_element(old, 0, Value::TRUE).expect("a slot");
    vm.update_element(old, SMALL, Value::TRUE).expect("a slot");
    assert_eq!(ordered(&vm), 2, "two slots of one old vector");
    vm.update_element(old, 0, Value::NIL).expect("a slot");
    assert_eq!(ordered(&vm), 3, "a repeat reaches the ordered receiver too (its dedupe is L1b's)");
    assert_eq!(vm.update_element(old, SMALL + 1, Value::NIL), Err(crate::table::SlotFault::OutOfRange));
    assert_eq!(ordered(&vm), 3, "a rejected index records nothing");
    assert_eq!(vm.objects.stamps().part().len(), 1, "one Holder for the vector");
    let born = object(vm.allocate_object(Object::Vector(vec![Value::NIL; SMALL + 1])));
    vm.update_element(born, 0, Value::TRUE).expect("a slot");
    assert_eq!(ordered(&vm), 3, "a born vector records nothing");
    vm.eval_source_raw("(setq hp-big (make-vector 70 0))").expect("runs");
    vm.segment_boundary();
    let before = ordered(&vm);
    vm.eval_source_raw("(aset hp-big 3 1)").expect("runs");
    assert_eq!(ordered(&vm), before + 1, "aset's fast path takes the same seam");
}

#[test]
fn a_record_reshape_is_ordered() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-r (record 'hp-tag 1 2))").expect("runs");
    vm.set_l1(true);
    let before = vm.mutator.l1_ordered.clone();
    vm.eval_source_raw("(romacs-records-reshape (list hp-r) 'hp-tag [1 nil] nil)").expect("runs");
    assert_eq!(vm.mutator.l1_ordered.reshapes, before.reshapes + 1, "its old shape, before it is replaced");
    assert_eq!(vm.mutator.l1_ordered.slots, before.slots, "and no slot write besides");
    assert!(kinds(vm.objects.stamps().part()).iter().all(|(_, kind)| kind == "Holder"));
}

#[test]
fn symbols_and_functions() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-s 7) (fset 'hp-g (lambda () 1))").expect("runs");
    vm.set_l1(true);
    let slot = vm.slot("hp-s");
    vm.slots[slot].value = Value::NIL;
    vm.slots[slot].value = Value::TRUE;
    let part = vm.slots.stamps().part();
    assert_eq!(part.len(), 1);
    assert!(matches!(&part[0].1, Image::Sym(old) if old.value == Value::integer(7).unwrap()));
    let id = vm.functions.len() - 1;
    let was = vm.functions[id].clone();
    let fresh = Arc::new(detached(&was));
    drop(was);
    vm.functions.set(id, fresh.clone());
    assert!(matches!(&vm.functions.stamps().part()[0].1, Image::Fn(_)), "a live id's replaced function");
    vm.functions.set(id, fresh);
    assert_eq!(vm.functions.stamps().part().len(), 1);
    vm.segment_boundary();
    vm.functions.set_fresh(id, Arc::new(detached(&vm.functions[id])));
    vm.functions.set(id, Arc::new(detached(&vm.functions[id])));
    assert!(vm.functions.stamps().part().is_empty(), "set_fresh makes the id born: no hook, then or after");
}

#[test]
fn collector_writes_and_replay_pass_the_hooks() {
    let mut vm = Vm::new();
    // What a collection writes: a weak table's prune, a dead symbol's slot.
    vm.eval_source_raw("(setq hp-w (make-hash-table :weakness 'key)) (puthash (list 1) 1 hp-w) (intern \"hp-gone\" (obarray-make))")
        .expect("runs");
    let old = cons(&mut vm, Value::TRUE);
    let held = vm.alloc_cons(Value::NIL, Value::NIL);
    vm.mutator.external_roots.push(Value::reference(old, 3));
    vm.mutator.external_roots.push(held);
    vm.set_l1(true);
    vm.conses.collector_set_cdr(old, Value::NIL);
    assert!(vm.conses.stamps().part().is_empty(), "the collector's own write");
    let s = vm.segment;
    vm.set_replaying(true);
    assert!(vm.l1(), "replaying leaves L1 on");
    vm.conses.set_car(old, Value::NIL);
    assert!(vm.conses.stamps().part().is_empty(), "nothing is recorded while replaying");
    vm.set_replaying(false);
    assert_eq!(vm.segment, s, "replay moves no segment");
    assert_eq!(vm.conses.flags() & crate::table::L1, crate::table::L1, "and gives the L1 bit back");
    vm.collect_garbage();
    vm.allocation.compact = true;
    vm.collect(&mut []);
    assert!(parts_empty(&mut vm), "collections write past the hooks");
}

#[test]
fn parts_are_roots_through_a_compaction() {
    // The target is held by its part alone: were parts not marked, the
    // compaction would free it (or refuse to rewrite an unmarked root).
    let mut vm = Vm::new();
    for _ in 0..200 {
        cons(&mut vm, Value::NIL);
    }
    let young = vm.alloc_cons(Value::TRUE, Value::TRUE);
    let tag = Value::integer(7_777).unwrap();
    let at = vm.alloc_cons(young, tag).index_if(3).expect("a cons");
    vm.set_l1(true);
    vm.conses.set_car(at, Value::NIL);
    vm.allocation.compact = true;
    vm.collect(&mut []);
    let part = vm.conses.stamps().part();
    assert_eq!(part.len(), 1);
    let (moved, Image::Cons(car, _)) = &part[0] else { panic!("a cons image") };
    assert!(*moved < at, "the garbage below it went");
    assert_eq!(vm.conses[*moved], (Value::NIL, tag), "the target moved with its entry, kept by its part");
    let car = car.index_if(3).expect("the old car, kept alive by the part");
    assert_eq!(vm.conses[car], (Value::TRUE, Value::TRUE));
}

#[test]
fn a_reused_symbol_slot_is_born() {
    // P22: collect, then reuse the same slot index, with L1 on.
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-ob (obarray-make)) (intern \"hp-dead\" hp-ob) (setq hp-ob (obarray-make))").expect("runs");
    vm.set_l1(true);
    vm.collect_garbage();
    assert!(vm.slots.stamps().part().is_empty(), "the collector reset the dead slot past the hooks");
    let free = *vm.obarray_free_slots.last().expect("a dead symbol's slot freed");
    let before = vm.mutator.l1_ordered.born;
    vm.eval_source_raw("(intern \"hp-new\" hp-ob)").expect("runs");
    assert!(!vm.obarray_free_slots.contains(&free), "the freed slot was reused");
    assert_eq!(vm.slots.stamps().state(free), Some(crate::stamps::Stamp::Born), "the reused symbol reads born");
    assert_eq!(vm.mutator.l1_ordered.born, before + 1, "with its Born record");
    vm.slots[free].value = Value::TRUE;
    assert!(vm.slots.stamps().part().iter().all(|(i, _)| *i != free), "no image of the dead slot");
}

#[test]
fn a_puthash_records_its_holder_once() {
    // S12: a hash table's store takes the flagged holder test, below which
    // `hash_mut` hands out the table.
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-h (make-hash-table :test 'eq)) (puthash 'hp-k 1 hp-h)").expect("runs");
    let table = vm.eval_source_raw("hp-h").expect("runs");
    let table = object(table);
    vm.set_l1(true);
    let holders = |vm: &Vm| kinds(vm.objects.stamps().part()).iter().filter(|(i, _)| *i == table).count();
    vm.eval_source_raw("(puthash 'hp-k 2 hp-h) (puthash 'hp-j 3 hp-h) (remhash 'hp-k hp-h)").expect("runs");
    assert_eq!(holders(&vm), 1, "one Holder for the table, however many operations");
    assert!(matches!(vm.objects.stamps().part().iter().find(|(i, _)| *i == table), Some((_, Image::Holder))));
    vm.segment_boundary();
    vm.eval_source_raw("(puthash 'hp-k 4 hp-h)").expect("runs");
    assert_eq!(holders(&vm), 1, "and once again in the next segment");
}

#[test]
fn a_function_image_roots_the_code_it_names() {
    // P0A-7: a request function its closure site names, held by an Fn image
    // alone: the image roots it as the table function did, through a full
    // collection, so it is neither retired nor its id reused until the
    // boundary drops the image.
    let mut vm = Vm::new();
    vm.set_gc_stress(0);
    vm.eval_source_raw("(defun hp-outer () (lambda (x) (+ x 1)))").expect("runs");
    let slot = vm.slot("hp-outer");
    let closure = vm.slots[slot].function.index_if(4).expect("a closure");
    let outer = vm.closures[closure].function;
    let child = vm.functions[outer].code.iter()
        .find_map(|op| if let crate::Op::Closure(_, child, _) = op { Some(*child) } else { None })
        .expect("a closure site");
    assert!(vm.request_code.live[child] && !vm.request_code.permanent[child], "the child is request code");
    vm.set_l1(true);
    let mut without = detached(&vm.functions[outer]);
    without.code.retain(|op| !matches!(op, crate::Op::Closure(..)));
    vm.functions.set(outer, Arc::new(without));
    assert_eq!(vm.functions.images().count(), 1, "the old function is in the part");
    vm.gc_stress.verify = true;
    vm.collect(&mut []);
    assert!(vm.request_code.live[child], "the code the image names lives");
    vm.allocation.compact = true;
    vm.collect(&mut []);
    assert!(vm.request_code.live[child], "through a compaction too");
    assert!(!vm.request_code.is_free(child), "and its id is not free for reuse");
    vm.segment_boundary();
    vm.collect(&mut []);
    assert!(!vm.request_code.live[child], "and is retired once the boundary drops the image");
}

#[test]
fn a_reverse_gives_every_old_slot_to_the_write_log() {
    // P0A-1: an old 65-slot vector with distinct elements, reversed.
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-rev (let ((v (make-vector 65 0))) (dotimes (i 65) (aset v i i)) v))").expect("runs");
    let i = object(vm.eval_source_raw("hp-rev").expect("runs"));
    vm.set_l1(true);
    vm.eval_source_raw("(nreverse hp-rev)").expect("runs");
    let log: Vec<(usize, Value)> = vm.mutator.l1_ordered.slot_log.iter().filter(|e| e.0 == i).map(|e| (e.1, e.2)).collect();
    let want: Vec<(usize, Value)> = (0..65).map(|k| (k, Value::integer(k as i64).unwrap())).collect();
    assert_eq!(log, want, "every slot with its old value, before the write");
    assert_eq!(vm.eval_source_raw("(aref hp-rev 0)").expect("runs"), Value::integer(64).unwrap());
}

#[test]
fn undo_compaction_passes_the_hooks() {
    // P0A-2: a collection cuts an undo list over its limits and notes the
    // buffer compacted, past the hooks, with L1 on.
    let mut vm = Vm::new();
    vm.eval_source_raw("(with-current-buffer (get-buffer-create \"hp-undo\") (buffer-enable-undo)
       (set (make-local-variable 'undo-limit) 200) (set (make-local-variable 'undo-strong-limit) 400)
       (set (make-local-variable 'undo-outer-limit) 100000)
       (dotimes (i 300) (insert \"xyzzy\") (undo-boundary)))").expect("runs");
    let buffer = vm.eval_source_raw("(get-buffer \"hp-undo\")").expect("runs");
    vm.set_l1(true);
    vm.collect_garbage();
    assert!(parts_empty(&mut vm), "the collector's note took no image");
    // Read through a read-only accessor, which takes no image of its own.
    let state = vm.buffer_state(buffer).expect("a buffer");
    assert_eq!(state.compact, state.modiff, "the collection noted the cut");
}

#[test]
fn stamps_follow_the_tables_through_a_replay() {
    // P0A-3: allocation and compaction across a replay transition.
    let mut vm = Vm::new();
    let old = cons(&mut vm, Value::TRUE);
    vm.mutator.external_roots.push(Value::reference(old, 3));
    vm.set_l1(true);
    vm.set_replaying(true);
    let during: Vec<Value> = (0..300).map(|_| vm.alloc_cons(Value::NIL, Value::NIL)).collect();
    vm.mutator.external_roots.extend(&during);
    vm.set_replaying(false);
    let after = cons(&mut vm, Value::NIL);
    assert_eq!(vm.conses.stamps().len(), vm.conses.len(), "a stamp an entry, replaying or not");
    assert_eq!(vm.conses.stamps().state(after), Some(crate::stamps::Stamp::Born));
    vm.set_replaying(true);
    vm.allocation.compact = true;
    vm.collect(&mut []);
    vm.set_replaying(false);
    assert_eq!(vm.conses.stamps().len(), vm.conses.len(), "and through a compaction while replaying");
    let old = vm.mutator.external_roots[0].index_if(3).expect("a cons");
    vm.segment_boundary();
    vm.conses.set_car(old, Value::NIL);
    assert!(matches!(vm.conses.stamps().part(), [(i, Image::Cons(Value::TRUE, _))] if *i == old), "recording resumes");
}

/// S24: one Whole image of OBJECT's first write in the segment, whatever its
/// writes do to its size after.
fn one_whole_of(vm: &Vm, object: usize) -> Object {
    let images: Vec<&Image> = vm.objects.stamps().part().iter().filter(|(i, _)| *i == object).map(|(_, image)| image).collect();
    let [Image::Whole(old)] = images[..] else { panic!("one Whole image, not {images:?}") };
    (**old).clone()
}

#[test]
fn strings_bool_vectors_and_byte_arrays_are_whole_at_any_size() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-s (string-to-multibyte (make-string 20 ?a)) hp-l (string-to-multibyte (make-string 80 ?b))
       hp-b (make-bool-vector 100 nil) hp-y (unibyte-string 255 254 253 252))").expect("runs");
    let [s, l, b, y] = ["hp-s", "hp-l", "hp-b", "hp-y"].map(|name| object(vm.eval_source_raw(name).expect("runs")));
    assert!(matches!(vm.objects[y], Object::Bytes(_)), "a byte array");
    vm.set_l1(true);
    // 20 bytes first written, then grown past SMALL: four bytes a character.
    vm.eval_source_raw("(dotimes (i 20) (aset hp-s i ?🙂)) (dotimes (i 80) (aset hp-l i ?c)) (dotimes (i 100) (aset hp-b i t)) (dotimes (i 4) (aset hp-y i 1))").expect("runs");
    assert_eq!(vm.eval_source_raw("(string-bytes hp-s)").expect("runs"), Value::integer(80).unwrap(), "grown past SMALL");
    let Object::String(old) = one_whole_of(&vm, s) else { panic!("a string") };
    assert_eq!(old.bytes(), [b'a'; 20], "the string as it was");
    let Object::String(old) = one_whole_of(&vm, l) else { panic!("a string") };
    assert_eq!(old.bytes(), [b'b'; 80], "a string over SMALL at its first write, as it was");
    let Object::BoolVector(old) = one_whole_of(&vm, b) else { panic!("a bool vector") };
    assert!(old.bytes.iter().all(|&byte| byte == 0), "the bool vector as it was");
    let Object::Bytes(old) = one_whole_of(&vm, y) else { panic!("a byte array") };
    assert_eq!(old, [255, 254, 253, 252], "the byte array as it was");
}

/// P0A-8: no image in any part holds SECRET.
fn no_image_holds(vm: &mut Vm, secret: &[u8]) -> bool {
    vm.objects.stamps().part().iter().all(|(_, image)| match image {
        Image::Whole(object) => match &**object {
            Object::String(s) | Object::RawString(s) => !s.bytes().windows(secret.len()).any(|w| w == secret),
            Object::Bytes(bytes) => !bytes.windows(secret.len()).any(|w| w == secret),
            _ => true,
        },
        _ => true,
    })
}

#[test]
fn clear_string_leaves_no_copy_of_the_secret() {
    // P0A-8: a string over SMALL and a byte array, cleared at their first
    // write, and after an ordinary write that imaged them.
    let mut vm = Vm::new();
    let secret = "s3cret-".repeat(10);
    vm.eval_source_raw(&format!("(setq hp-p1 (copy-sequence \"{secret}\") hp-p2 (copy-sequence \"{secret}\")
       hp-y1 (unibyte-string 200 201 202 203 204 205) hp-y2 (unibyte-string 200 201 202 203 204 205))")).expect("runs");
    let [p1, p2, y1, y2] = ["hp-p1", "hp-p2", "hp-y1", "hp-y2"].map(|name| object(vm.eval_source_raw(name).expect("runs")));
    vm.set_l1(true);
    vm.eval_source_raw("(clear-string hp-p1) (clear-string hp-y1)").expect("runs");
    let imaged = |vm: &Vm, i: usize| vm.objects.stamps().part().iter().any(|(at, _)| *at == i);
    assert!(!imaged(&vm, p1) && !imaged(&vm, y1), "a first-write clear takes no image");
    vm.eval_source_raw("(aset hp-p2 0 ?x) (aset hp-y2 0 1)").expect("runs");
    assert!(imaged(&vm, p2) && imaged(&vm, y2), "an ordinary write imaged them");
    vm.eval_source_raw("(clear-string hp-p2) (clear-string hp-y2)").expect("runs");
    assert!(no_image_holds(&mut vm, secret.as_bytes()), "the string's earlier image is zeroed");
    assert!(no_image_holds(&mut vm, &[201, 202, 203, 204, 205]), "and the byte array's");
}

#[test]
fn clear_string_wipes_an_imaged_secret_before_its_escape_drains() {
    // L1b-0a: the wipe of a string an ordinary write imaged is an issued
    // escape; no copy of the secret remains once it returns, before the step
    // path drains the escape and commits its segment.
    let mut vm = Vm::new();
    let secret = "s3cret-".repeat(10);
    vm.eval_source_raw(&format!("(setq hp-w (copy-sequence \"{secret}\"))")).expect("runs");
    vm.set_l1(true);
    vm.eval_source_raw("(aset hp-w 0 ?x)").expect("runs");
    let string = vm.eval_source_raw("hp-w").expect("runs");
    assert!(vm.objects.stamps().part().iter().any(|(at, _)| *at == object(string)), "an image is present");
    crate::prim::Leaf::new(&mut vm).clear_string(string).unwrap_or_else(|_| panic!("clears"));
    assert_eq!(vm.mutator.boundaries.tally.span(), crate::host::Span::Out, "the escape waits for its drain");
    assert!(no_image_holds(&mut vm, &secret.as_bytes()[1..]), "no copy remains before it drains");
}

#[test]
fn a_text_image_is_zeroed_whichever_path_drops_it() {
    // P0A-8 across boundaries: an old string's image, dropped by a boundary,
    // then by switching L1 off, is zeroed as it goes.
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq hp-k (copy-sequence (make-string 70 ?k)))").expect("runs");
    vm.set_l1(true);
    let wiped = || WIPED.get();
    vm.eval_source_raw("(aset hp-k 0 ?x)").expect("runs");
    let before = wiped();
    vm.segment_boundary();
    assert!(wiped() > before, "the boundary zeroed the image it dropped");
    vm.eval_source_raw("(aset hp-k 1 ?x)").expect("runs");
    let before = wiped();
    vm.set_l1(false);
    assert!(wiped() > before, "switching L1 off zeroed it too");
}
