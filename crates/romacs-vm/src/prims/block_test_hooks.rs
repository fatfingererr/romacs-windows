//! Test-only, compiled under the `test-hooks` feature alone (build.rs
//! `source_gate`) and never shipped. Not in GNU.
use super::*;

// (romacs--test-block SECONDS READY): write the file READY, then sleep
// SECONDS in Rust, polling nothing and retrying a signal's EINTR. It exists
// only to give the termination-alarm test (tests/isolate_zygotes.rs) a wait
// no signal can end, entered once READY exists: every real wait in a worker
// hears its interrupt and termination.
defsubr! { name = "romacs--test-block", gnu = "romacs:test", effect = Global,
fn romacs_test_block(cx, seconds: Integer, ready: Value) {
    let ready = cx.string_text(ready)?;
    crate::host::test_block(std::path::Path::new(&ready), u64::try_from(seconds.0).unwrap_or(0))
        .map_err(|e| Fault::Error(format!("romacs--test-block: {ready}: {e}")))?;
    Ok(Value::NIL)
}}

// (romacs--test-issue-then-fail FIRST): an escape that issues part of its
// work (a `host::crossing`) and then fails, as a `write-region` cut short
// does. With FIRST nil the primitive's own step fails; else it first issues
// an escape that succeeds, calls FIRST, and fails in the step that resumes
// after it. The L1b-0 drain tests (tests/l1b_escapes.rs) read the segment
// FIRST and the error's handler run in.
defsubr! { name = "romacs--test-issue-then-fail", gnu = "romacs:test", effect = Global,
fn romacs_test_issue_then_fail(cx, first: Value) -> Step {
    if first == Value::NIL { return issue_then_fail(cx, Value::NIL, &[]) }
    let _ = cx.issue_marked(crate::host::Class::Escape, || {
        crate::host::crossing(crate::host::Class::Escape);
        Ok::<(), ()>(())
    });
    Ok(Step::Call { f: first, args: vec![], then: issue_then_fail, saved: vec![] })
}}

/// An issuance that marks progress, then fails.
fn issue_then_fail(cx: &mut Leaf<'_>, _: Value, _: &[Value]) -> Next {
    let failed = cx.issue_marked(crate::host::Class::Escape, || {
        crate::host::crossing(crate::host::Class::Escape);
        Err::<(), _>("after partial issuance")
    });
    failed.map_err(|reason| Fault::Error(reason.into()))?;
    Ok(Step::Done(Value::NIL))
}

// (romacs--test-attend-both): ask for a region collection, as regions under
// id pressure do, and issue an escape, in one primitive step: the step's
// exit finds both reasons in `Vm::attention` at once (src/boundary_tests.rs).
defsubr! { name = "romacs--test-attend-both", gnu = "romacs:test", effect = Global,
fn romacs_test_attend_both(cx) {
    cx.request_region_collect();
    cx.issue(crate::host::Class::Escape, || Ok::<(), ()>(())).map_err(|()| Fault::Error("romacs--test-attend-both".into()))?;
    Ok(Value::NIL)
}}

// (romacs--test-issue-then-call FIRST SECOND): call FIRST; the step that
// resumes after it issues an escape, marking progress, and calls SECOND
// (a resumed `Step::Call`). The L1b-0 drain test reads, in SECOND, that the
// escape committed before it ran (tests/l1b_escapes.rs).
defsubr! { name = "romacs--test-issue-then-call", gnu = "romacs:test", effect = Global,
fn romacs_test_issue_then_call(cx, first: Value, second: Value) -> Step {
    Ok(Step::Call { f: first, args: vec![], then: issue_then_call, saved: vec![second] })
}}

/// The resumed step: an issuance that marks progress, then SECOND called.
#[expect(clippy::unnecessary_wraps, reason = "a `Step::Call` continuation's type")]
fn issue_then_call(cx: &mut Leaf<'_>, _: Value, saved: &[Value]) -> Next {
    let Ok(()) = cx.issue_marked(crate::host::Class::Escape, || {
        crate::host::crossing(crate::host::Class::Escape);
        Ok::<(), std::convert::Infallible>(())
    });
    Ok(Step::Call { f: saved[0], args: vec![], then: |_, value, _| Ok(Step::Done(value)), saved: vec![] })
}
