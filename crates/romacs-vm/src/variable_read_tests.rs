//! What a native read of a variable costs: GNU reads a plain global through
//! its symbol's value cell, a load or two.
use crate::*;

const N: u32 = 100_000;

/// Instructions per run of READ, warmed.
fn per_call(vm: &mut Vm, mut read: impl FnMut(&mut Vm)) -> f64 {
    for _ in 0..10 {
        read(vm);
    }
    let before = crate::host::thread_instructions().expect("an instruction counter");
    for _ in 0..N {
        read(vm);
    }
    let total = crate::host::thread_instructions().expect("an instruction counter") - before;
    total as f64 / f64::from(N)
}

/// Over the loop's own cost, a bare slot load's. A test build counts each
/// read (`variable_reads`), about 20 of it; the general way took 200.
#[test]
fn a_plain_global_reads_in_a_few_dozen_instructions() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(defvar rd-plain 7)").unwrap();
    let slot = vm.slot("rd-plain");
    assert_eq!(vm.variable_value(slot).unwrap(), Value::integer(7).unwrap());
    let read = per_call(&mut vm, |vm| { std::hint::black_box(vm.variable_value(std::hint::black_box(slot)).unwrap()); });
    let load = per_call(&mut vm, |vm| { std::hint::black_box(vm.var(std::hint::black_box(slot))); });
    let cost = read - load;
    eprintln!("a plain global read: {cost:.0} instructions over a slot load");
    assert!(cost <= 60.0, "a plain global read costs {cost:.0} instructions over a slot load");
}
