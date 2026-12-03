//! Instruction counts for the LIFO pair exchange and its command consumer.
use super::*;
use crate::CommandEvent;
use std::hint::black_box;

const SAMPLES: usize = 256;

fn counter() -> u64 {
    crate::host::instruction_count().expect("retired user instructions PMU")
}

fn count(mut body: impl FnMut()) -> u64 {
    let before = counter();
    for _ in 0..SAMPLES { body(); }
    counter() - before
}

fn fixture() -> (Vm, Value) {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.set_frame_geometry(1000, 700, 20, 10).unwrap();
    let owner = vm.create_named_buffer("turn-meter", false).unwrap();
    vm.set_gc_moving(false);
    vm.eval_source_raw("(setq gc-cons-threshold 1000000000) (setq gc-cons-percentage 1000.0)").unwrap();
    (vm, owner)
}

fn bindings(vm: &mut Vm, depth: usize) {
    for n in 0..depth {
        let name = format!("turn-meter-{n}");
        vm.eval_source_raw(&format!("(defvar {name} nil)")).unwrap();
        let slot = vm.slot(&name);
        vm.bind_variable(slot, Value::TRUE).unwrap();
    }
}

#[test]
#[ignore = "requires an instruction PMU and an isolated lane run"]
fn retired_instructions() {
    for depth in [0, 2, 10, 50] {
        let (mut vm, owner) = fixture();
        bindings(&mut vm, depth);
        let plain = |vm: &mut Vm| { black_box(vm); };
        let nested = |vm: &mut Vm| vm.with_nested_turn(owner, None, plain).unwrap();
        for _ in 0..64 { nested(&mut vm); }
        for round in 0..4 {
            let (base, swap) = if round % 2 == 0 {
                (count(|| plain(&mut vm)), count(|| nested(&mut vm)))
            } else {
                let swap = count(|| nested(&mut vm));
                (count(|| plain(&mut vm)), swap)
            };
            eprintln!("turn-pmu depth={depth} round={round} n={SAMPLES} plain={base} swap={swap}");
        }
        vm.unbind(depth).unwrap();
    }
    let (mut vm, owner) = fixture();
    vm.eval_source_raw("(defun turn-meter-command () (interactive) (1+ 41)) (global-set-key [f5] 'turn-meter-command)").unwrap();
    let window = vm.selected_window_value().unwrap();
    let selected = vm.window(window).unwrap().buffer;
    assert_ne!(selected, owner, "the selected window belongs to a different owner");
    let command = CommandEvent::Named("f5".into());
    let run = |vm: &mut Vm| {
        let out = black_box(vm.command_event(command.clone()).unwrap());
        assert_eq!(out.command.as_deref(), Some("turn-meter-command"), "{out:?}");
        assert!(out.signal.is_none());
    };
    // A parked caller must not claim the buffer whose command is measured.
    let nested = |vm: &mut Vm| {
        vm.set_buffer_cell(owner);
        vm.owner_turns.owner = Some(owner);
        vm.with_nested_turn(selected, None, run).unwrap();
        vm.owner_turns.owner = None;
    };
    for _ in 0..64 { run(&mut vm); nested(&mut vm); }
    for round in 0..4 {
        let (base, nested) = if round % 2 == 0 {
            (count(|| run(&mut vm)), count(|| nested(&mut vm)))
        } else {
            let nested = count(|| nested(&mut vm));
            (count(|| run(&mut vm)), nested)
        };
        eprintln!("command-pmu round={round} n={SAMPLES} plain={base} nested={nested}");
    }
    for round in 0..12 {
        vm.owner_turns.spare.clear();
        vm.set_buffer_cell(owner);
        vm.owner_turns.owner = Some(owner);
        let (first, second) = vm.with_nested_turn(selected, None, |vm| {
            let start = counter();
            run(vm);
            let middle = counter();
            run(vm);
            (middle - start, counter() - middle)
        }).unwrap();
        eprintln!("first-command-pmu round={round} first={first} second={second}");
    }
}
