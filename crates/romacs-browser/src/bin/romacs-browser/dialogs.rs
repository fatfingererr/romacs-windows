//! A page's questions to the user: its scripts' dialogs, its file
//! choosers, its permission requests and HTTP credentials. Each handler
//! turns CEF's arguments into an [`Ask`] and hands its callback to the
//! prompt seam (`prompts.rs`); each returns 1, the answer being the
//! session's, never CEF's own window.

// cef-rs's wrap macros name its traits and types unqualified.
use cef::*;
use romacs_browser_proto::prompt::bounded;
use romacs_browser_proto::{Ask, Dialog, FileMode};

use crate::prompts::{self, Callback, Which};

/// The script dialog handler of the page the session calls PAGE.
pub fn scripts(page: u64) -> JsdialogHandler { Scripts::new(page) }

/// The file chooser handler of PAGE.
pub fn files(page: u64) -> DialogHandler { Files::new(page) }

/// The permission handler of PAGE.
pub fn permissions(page: u64) -> PermissionHandler { Permissions::new(page) }

fn text(value: Option<&CefString>) -> String { bounded(&value.map(ToString::to_string).unwrap_or_default()) }

fn dialog(kind: JsdialogType) -> Dialog {
    match *kind.as_ref() {
        sys::cef_jsdialog_type_t::JSDIALOGTYPE_CONFIRM => Dialog::Confirm,
        sys::cef_jsdialog_type_t::JSDIALOGTYPE_PROMPT => Dialog::Prompt,
        _ => Dialog::Alert,
    }
}

fn file_mode(mode: FileDialogMode) -> FileMode {
    match *mode.as_ref() {
        sys::cef_file_dialog_mode_t::FILE_DIALOG_OPEN_MULTIPLE => FileMode::OpenMultiple,
        sys::cef_file_dialog_mode_t::FILE_DIALOG_OPEN_FOLDER => FileMode::Folder,
        sys::cef_file_dialog_mode_t::FILE_DIALOG_SAVE => FileMode::Save,
        _ => FileMode::Open,
    }
}

/// LIST's strings, taken from CEF's list without copying the list.
fn strings(list: Option<&mut CefStringList>) -> Vec<String> {
    list.map(|list| std::mem::take(list).into_iter().map(|item| bounded(&item)).collect()).unwrap_or_default()
}

/// HTTP credentials for PAGE, asked on CEF's IO thread: the question is
/// posted to the UI thread, where the prompts live.
pub fn auth(page: u64, ask: Ask, callback: &AuthCallback) {
    cef::post_task(ThreadId::UI, Some(&mut AskAuth::new(page, ask, callback.clone())));
}

wrap_task! {
    struct AskAuth { page: u64, ask: Ask, callback: AuthCallback }
    impl Task {
        fn execute(&self) { prompts::ask(self.page, Callback::Auth(self.callback.clone()), self.ask.clone()); }
    }
}

wrap_jsdialog_handler! {
    struct Scripts { page: u64 }
    impl JsdialogHandler {
        fn on_jsdialog(&self, _browser: Option<&mut Browser>, origin_url: Option<&CefString>, dialog_type: JsdialogType,
                       message_text: Option<&CefString>, default_prompt_text: Option<&CefString>,
                       callback: Option<&mut JsdialogCallback>, _suppress_message: Option<&mut ::std::os::raw::c_int>) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            let ask = Ask::Script { dialog: dialog(dialog_type), origin: text(origin_url), message: text(message_text), default: text(default_prompt_text) };
            prompts::ask(self.page, Callback::Script(callback.clone()), ask);
            1
        }
        fn on_before_unload_dialog(&self, _browser: Option<&mut Browser>, message_text: Option<&CefString>,
                                   is_reload: ::std::os::raw::c_int, callback: Option<&mut JsdialogCallback>) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            let ask = Ask::Unload { message: text(message_text), reload: is_reload != 0 };
            prompts::ask(self.page, Callback::Unload { callback: callback.clone(), page: self.page }, ask);
            1
        }
        /// The page moved on: its dialogs' answers go nowhere.
        fn on_reset_dialog_state(&self, _browser: Option<&mut Browser>) { prompts::cancel(self.page, Which::Dialogs); }
    }
}

wrap_dialog_handler! {
    struct Files { page: u64 }
    impl DialogHandler {
        fn on_file_dialog(&self, _browser: Option<&mut Browser>, mode: FileDialogMode, title: Option<&CefString>,
                          default_file_path: Option<&CefString>, accept_filters: Option<&mut CefStringList>,
                          _accept_extensions: Option<&mut CefStringList>, _accept_descriptions: Option<&mut CefStringList>,
                          callback: Option<&mut FileDialogCallback>) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            let ask = Ask::File { mode: file_mode(mode), title: text(title), default: text(default_file_path), accept: strings(accept_filters) };
            prompts::ask(self.page, Callback::File(callback.clone()), ask);
            1
        }
    }
}

wrap_permission_handler! {
    struct Permissions { page: u64 }
    impl PermissionHandler {
        fn on_request_media_access_permission(&self, _browser: Option<&mut Browser>, _frame: Option<&mut Frame>,
                                              requesting_origin: Option<&CefString>, requested_permissions: u32,
                                              callback: Option<&mut MediaAccessCallback>) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            let ask = Ask::Permission { origin: text(requesting_origin), permissions: romacs_browser::permissions::media(requested_permissions) };
            prompts::ask(self.page, Callback::Media { callback: callback.clone(), requested: requested_permissions }, ask);
            1
        }
        fn on_show_permission_prompt(&self, _browser: Option<&mut Browser>, prompt_id: u64, requesting_origin: Option<&CefString>,
                                     requested_permissions: u32, callback: Option<&mut PermissionPromptCallback>) -> ::std::os::raw::c_int {
            let Some(callback) = callback else { return 0 };
            let ask = Ask::Permission { origin: text(requesting_origin), permissions: romacs_browser::permissions::prompt(requested_permissions) };
            prompts::ask(self.page, Callback::Permission { callback: callback.clone(), prompt: prompt_id }, ask);
            1
        }
        /// CEF dropped the prompt itself (a navigation, say).
        fn on_dismiss_permission_prompt(&self, _browser: Option<&mut Browser>, prompt_id: u64, _result: PermissionRequestResult) {
            prompts::cancel(self.page, Which::Permission(prompt_id));
        }
    }
}
