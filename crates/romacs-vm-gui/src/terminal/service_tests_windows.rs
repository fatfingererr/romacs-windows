//! A helper that does not answer as one: the session says so, and no more.
use super::*;
use std::time::Instant;

/// Attach to what is at the other end of CONTROL, and wait until that has failed: why.
fn failed(service: &mut Service, control: UnixStream, child: Option<Owned>) -> String {
    let id = service.attach(control, None, 80, 24, child).unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    while service.input_state(id).unwrap().attach_state != TerminalAttachStatus::Failed {
        assert!(Instant::now() < deadline, "the failure was not seen");
        let _ = service.ready().recv_timeout(Duration::from_millis(20));
    }
    assert!(!service.input_state(id).unwrap().running);
    let why = service.attach_error(id).expect("why it failed");
    service.close(id).unwrap();
    why
}

#[test]
fn an_end_that_is_closed_is_a_failed_attach() {
    let (ours, theirs) = UnixStream::pair().unwrap();
    drop(theirs);
    assert!(!failed(&mut Service::new(), ours, None).is_empty());
}

#[test]
fn a_helper_that_says_nothing_is_ended() {
    // It waits for a signal that never comes, and says nothing.
    let silent = std::path::Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("waitfor.exe");
    let (helper, input, output) = romacs_vm::host::start_helper(&silent, &["RomacsNeverSent", "/t", "60"], "c:/").unwrap();
    let helper = Arc::new(helper);
    let begun = Instant::now();
    let control = UnixStream::new(output, input, Some(helper.clone()));
    assert!(failed(&mut Service::new(), control, Some(Owned(Some(helper.clone())))).contains("handshake"));
    assert!(begun.elapsed() >= Duration::from_secs(9), "it was given no time");
    assert!(helper.ended(Duration::from_secs(5)), "it was left running");
}
