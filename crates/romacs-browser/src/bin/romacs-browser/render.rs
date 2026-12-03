//! The helper as Chromium's render process: it tells the browser process
//! where each page's focus went, whatever moved it (a click, a key, a
//! script's `.focus()`, `autofocus`), as cefclient tracks editable focus.

use cef::*;

/// The message a render process sends when a page's focus moves: one
/// bool argument, whether the focused node takes text.
pub const FOCUS: &str = "romacs-focus";

/// The render process's handler.
pub fn handler() -> RenderProcessHandler { Focus::new() }

/// Whether MESSAGE is a [`FOCUS`] message, and its editable flag.
pub fn focus_message(message: &ProcessMessage) -> Option<bool> {
    (CefString::from(&message.name()).to_string() == FOCUS).then(|| message.argument_list().is_some_and(|args| args.bool(0) != 0))
}

wrap_render_process_handler! {
    struct Focus;
    impl RenderProcessHandler {
        fn on_focused_node_changed(&self, browser: Option<&mut Browser>, frame: Option<&mut Frame>, node: Option<&mut Domnode>) {
            let editable = node.is_some_and(|node| node.is_editable() != 0);
            let frame = frame.map(|frame| frame.clone()).or_else(|| browser.and_then(|browser| browser.main_frame()));
            let (Some(frame), Some(mut message)) = (frame, cef::process_message_create(Some(&CefString::from(FOCUS)))) else { return };
            if let Some(args) = message.argument_list() {
                args.set_bool(0, i32::from(editable));
            }
            frame.send_process_message(ProcessId::BROWSER, Some(&mut message));
        }
    }
}
