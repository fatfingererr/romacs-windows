use super::*;
#[test]
fn latest_frame_mode_is_selected_only_when_supported() {
    use wgpu::PresentMode::*;
    assert_eq!(
        select_present_mode(&[Fifo, Immediate, Mailbox], None),
        Mailbox
    );
    assert_eq!(select_present_mode(&[Fifo, Immediate], None), Fifo);
    assert_eq!(select_present_mode(&[Fifo], None), Fifo);
}

#[test]
fn benchmark_modes_are_explicit_and_fail_closed() {
    use wgpu::PresentMode::*;
    assert_eq!(select_present_mode(&[Fifo, Mailbox], Some("fifo")), Fifo);
    assert_eq!(
        select_present_mode(&[Fifo, Mailbox], Some("mailbox")),
        Mailbox
    );
    assert!(std::panic::catch_unwind(|| select_present_mode(&[Fifo], Some("mailbox"))).is_err());
    assert!(std::panic::catch_unwind(|| select_present_mode(&[Fifo], Some("typo"))).is_err());
}

#[test]
fn only_modes_that_replace_a_queued_image_let_a_key_draw_ahead() {
    use wgpu::PresentMode::*;
    assert!(replaces_queued(Mailbox));
    assert!(replaces_queued(Immediate));
    // Auto modes name no queue until wgpu resolves them: not known to replace.
    for mode in [Fifo, FifoRelaxed, AutoVsync, AutoNoVsync] {
        assert!(!replaces_queued(mode), "{mode:?} queues a second present behind the first");
    }
}
