//! An edit's holds as bindings (`change_hold.rs`): a position held moves
//! with the text and goes when released, and a reset fires only armed.
use crate::{Value, Vm};

#[test]
fn an_anchor_fits_a_fixnum_both_ways() {
    let anchor = crate::anchors::Anchor::from_bits((((1u64 << 30) - 1) << 32) | u64::from(u32::MAX));
    let bits = anchor.bits() as i64 - crate::change_hold::FIXNUM_OFFSET;
    assert!(Value::integer(bits).is_ok());
    assert_eq!(crate::anchors::Anchor::from_bits((bits + crate::change_hold::FIXNUM_OFFSET) as u64), anchor);
}

#[test]
fn a_held_position_moves_with_the_text_and_goes_when_released() {
    let mut vm = Vm::new();
    vm.eval_source_raw(r#"(progn (set-buffer (get-buffer-create "hold")) (insert "abcdef"))"#).unwrap();
    let at = vm.hold_position(4).unwrap().expect("a multibyte buffer holds");
    vm.eval_source_raw(r#"(progn (goto-char 1) (insert "xy"))"#).unwrap();
    assert_eq!(vm.held_position(at).unwrap(), 6);
    vm.mutator.step_bound = 0;
    vm.unbind_one().unwrap();
    assert!(vm.mutator.dynamic.is_empty());
}

#[test]
fn an_armed_reset_clears_its_hook_and_a_disarmed_one_does_not() {
    let mut vm = Vm::new();
    vm.eval_source_raw("(setq edit-hook '(a))").unwrap();
    let hook = vm.eval_source_raw("'edit-hook").unwrap();
    vm.hold_reset(hook);
    vm.unbind_one().unwrap();
    assert_eq!(vm.eval_source_raw("edit-hook").unwrap(), Value::NIL);
    vm.eval_source_raw("(setq edit-hook '(a))").unwrap();
    let at = vm.hold_reset(hook);
    vm.disarm_reset(at);
    vm.unbind_one().unwrap();
    assert_ne!(vm.eval_source_raw("edit-hook").unwrap(), Value::NIL);
    vm.mutator.step_bound = 0;
}
