//! CEF integration for the `adblock-rust` blocker.
//!
//! - Network requests are checked lock-free on `TID_IO` through
//!   [`ResourceRequests`], reading the shared [`ArcSwap<BlockerState>`] and
//!   per-page `page_host`.
//! - Cosmetic CSS (isolated world `romacs-adblock`) and scriptlets (main world)
//!   are registered on `TID_UI` via internal `Page.addScriptToEvaluateOnNewDocument`
//!   calls tracked separately from Lisp's `helper.calls`.
//! - `Romacs.adblock.{configure,status,refresh}` RPCs are handled in-process.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use arc_swap::ArcSwap;
// cef-rs's wrap macros name its traits and types unqualified.
use cef::*;
use romacs_browser::adblock::cosmetic::{self, ISOLATED_WORLD};
use romacs_browser::adblock::{BlockerState, ConfigureParams, host_of_url, normalize_host, site_disabled};
use romacs_browser_proto::Push;
use serde_json::{Value, json};

use crate::state;

/// Which per-document adblock script an internal CDP add-script call registers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScriptKind {
    Css,
    Scriptlet,
}

/// Internal CDP call owned by the helper (never forwarded to Lisp's `calls`).
pub enum InternalCall {
    Ignore(u64),
    Bootstrap(u64),
    AdblockScript { page: u64, kind: ScriptKind, seq: u64, bootstrap: bool },
    LiveCssFrameTree { page: u64, seq: u64, css_js: String },
    LiveCssWorld { page: u64, seq: u64, css_js: String },
}

impl InternalCall {
    /// Page owning this internal CDP call.
    #[must_use]
    pub const fn page(&self) -> u64 {
        match *self {
            Self::Ignore(page)
            | Self::Bootstrap(page)
            | Self::AdblockScript { page, .. }
            | Self::LiveCssFrameTree { page, .. }
            | Self::LiveCssWorld { page, .. } => page,
        }
    }
}

/// Per-page cosmetic registration state owned by the UI thread.
#[derive(Default)]
pub struct PageCosmetics {
    pub prepared_host: String,
    pub prepared_generation: u64,
    pub css_script_id: Option<String>,
    pub scriptlet_script_id: Option<String>,
    pub seq: u64,
    pub page_enabled: bool,
}

impl PageCosmetics {
    /// Reset script registrations after the `DevTools` agent detaches.
    pub fn reset(&mut self) {
        self.prepared_host.clear();
        self.prepared_generation = 0;
        self.css_script_id = None;
        self.scriptlet_script_id = None;
        self.seq = self.seq.saturating_add(1);
        self.page_enabled = false;
    }
}

/// Whether `url` is an `http://` or `https://` URL.
#[must_use]
pub fn is_web_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Map a CEF [`ResourceType`] to `adblock-rust`'s content-policy type string.
#[must_use]
pub fn resource_type(kind: ResourceType) -> &'static str {
    match kind {
        ResourceType::MAIN_FRAME | ResourceType::NAVIGATION_PRELOAD_MAIN_FRAME => "document",
        ResourceType::SUB_FRAME | ResourceType::NAVIGATION_PRELOAD_SUB_FRAME => "subdocument",
        ResourceType::STYLESHEET => "stylesheet",
        ResourceType::SCRIPT
        | ResourceType::WORKER
        | ResourceType::SHARED_WORKER
        | ResourceType::SERVICE_WORKER => "script",
        ResourceType::IMAGE | ResourceType::FAVICON => "image",
        ResourceType::FONT_RESOURCE => "font",
        ResourceType::OBJECT | ResourceType::PLUGIN_RESOURCE => "object",
        ResourceType::MEDIA => "media",
        ResourceType::XHR => "xmlhttprequest",
        ResourceType::PING => "ping",
        ResourceType::CSP_REPORT => "csp_report",
        _ => "other",
    }
}

fn is_main_resource(kind: ResourceType) -> bool {
    matches!(kind, ResourceType::MAIN_FRAME | ResourceType::NAVIGATION_PRELOAD_MAIN_FRAME)
}

/// Create the lock-free `TID_IO` resource request handler for one request.
pub fn resource_handler(
    page: u64,
    blocker: Arc<ArcSwap<BlockerState>>,
    page_host: Arc<ArcSwap<String>>,
    blocked_count: Arc<AtomicU64>,
    initiator: String,
) -> ResourceRequestHandler {
    ResourceRequests::new(page, blocker, page_host, blocked_count, initiator)
}

wrap_task! {
    struct RedirectCosmetics { page: u64, host: String, url: String }
    impl Task {
        fn execute(&self) {
            let current = state::with(|helper| {
                helper.pages.get(&self.page).map(|entry| entry.host.load().as_str().to_owned())
            })
            .flatten();
            if current.as_deref() == Some(self.host.as_str()) {
                prepare_cosmetics(self.page, &self.host, &self.url, false);
            }
        }
    }
}

wrap_task! {
    struct ReprepareAll;
    impl Task {
        fn execute(&self) {
            reprepare_all_pages();
        }
    }
}

/// Schedule [`reprepare_all_pages`] on CEF's UI thread (safe from any thread).
pub fn post_reprepare_all() {
    cef::post_task(ThreadId::UI, Some(&mut ReprepareAll::new()));
}

wrap_task! {
    struct RefreshDone { page: u64, request: u64, result: Result<(), String> }
    impl Task {
        fn execute(&self) {
            match &self.result {
                Ok(()) => {
                    reprepare_all_pages();
                    let body = state::with(|helper| status_json(helper, self.page))
                        .unwrap_or_else(|| "{}".into());
                    state::with(|helper| {
                        helper.push(&Push::Reply { request: self.request, ok: true, result: body });
                    });
                }
                Err(err) => {
                    state::with(|helper| {
                        helper.push(&Push::Reply {
                            request: self.request,
                            ok: false,
                            result: err.clone(),
                        });
                    });
                }
            }
        }
    }
}

wrap_resource_request_handler! {
    struct ResourceRequests {
        page: u64,
        blocker: Arc<ArcSwap<BlockerState>>,
        page_host: Arc<ArcSwap<String>>,
        blocked_count: Arc<AtomicU64>,
        initiator: String,
    }
    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let Some(request) = request else { return ReturnValue::CONTINUE };
            let rtype = request.resource_type();
            if matches!(rtype, ResourceType::XHR) {
                crate::network::started(self.page, request.identifier());
            }
            if is_main_resource(rtype) {
                return ReturnValue::CONTINUE;
            }
            let url = CefString::from(&request.url()).to_string();
            if !is_web_url(&url) {
                return ReturnValue::CONTINUE;
            }
            let state = self.blocker.load();
            let host = self.page_host.load();
            if state.is_site_disabled(host.as_str()) {
                return ReturnValue::CONTINUE;
            }
            let source = resolve_source(&self.initiator, request, frame, host.as_str(), &url);
            let method = CefString::from(&request.method()).to_string();
            if state.check_network(&url, &source, resource_type(rtype), &method, host.as_str()) {
                self.blocked_count.fetch_add(1, Ordering::Relaxed);
                ReturnValue::CANCEL
            } else {
                ReturnValue::CONTINUE
            }
        }

        fn on_resource_load_complete(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _response: Option<&mut Response>,
            _status: UrlrequestStatus,
            _received_content_length: i64,
        ) {
            if let Some(request) = request {
                crate::network::ended(self.page, request.identifier());
            }
        }

        fn on_resource_redirect(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _response: Option<&mut Response>,
            new_url: Option<&mut CefString>,
        ) {
            if !request.is_some_and(|r| is_main_resource(r.resource_type())) {
                return;
            }
            let Some(new_url) = new_url else { return };
            let next_url = new_url.to_string();
            let host = host_of_url(&next_url).unwrap_or_default();
            self.page_host.store(Arc::new(host.clone()));
            cef::post_task(
                ThreadId::UI,
                Some(&mut RedirectCosmetics::new(self.page, host, next_url)),
            );
        }
    }
}

fn resolve_source(
    initiator: &str,
    request: &mut Request,
    frame: Option<&mut Frame>,
    page_host: &str,
    fallback_url: &str,
) -> String {
    if is_web_url(initiator) {
        return initiator.to_owned();
    }
    let referrer = CefString::from(&request.referrer_url()).to_string();
    if is_web_url(&referrer) {
        return referrer;
    }
    if let Some(frame_url) = frame.map(|f| CefString::from(&f.url()).to_string()).filter(|u| is_web_url(u)) {
        return frame_url;
    }
    if !page_host.is_empty() {
        return format!("https://{page_host}/");
    }
    fallback_url.to_owned()
}

/// Send METHOD with PARAMS to HOST's page as the helper's own call: its
/// result goes to CALL, never to the session. Returns `true` when CEF
/// accepted the message.
pub fn send_internal(host: &BrowserHost, method: &str, params: &Value, call: InternalCall) -> bool {
    let Some(id) = state::with(state::Helper::call_id) else { return false };
    let Ok(message) = romacs_browser::cdp::message(id, method, &params.to_string()) else { return false };
    state::with(|helper| {
        helper.internal_calls.insert(id, call);
    });
    if host.send_dev_tools_message(Some(message.as_bytes())) == 0 {
        state::with(|helper| {
            helper.internal_calls.remove(&id);
        });
        return false;
    }
    true
}

fn adjust_bootstrap_pending(page: u64, delta: i32) {
    state::with(|helper| {
        if let Some(entry) = helper.pages.get_mut(&page) {
            if delta > 0 {
                entry.bootstrap_pending = entry.bootstrap_pending.saturating_add(delta.unsigned_abs());
            } else {
                entry.bootstrap_pending = entry.bootstrap_pending.saturating_sub(delta.unsigned_abs());
            }
        }
    });
}

/// Register a document-start script during two-step `"about:blank"` bootstrap
/// and track its ack so the target URL loads only after registration completes.
pub fn send_bootstrap_script(page: u64, host: &BrowserHost, source: &str) {
    adjust_bootstrap_pending(page, 1);
    let sent = send_internal(
        host,
        "Page.addScriptToEvaluateOnNewDocument",
        &json!({ "source": source }),
        InternalCall::Bootstrap(page),
    );
    if !sent {
        adjust_bootstrap_pending(page, -1);
    }
}

/// Enable the CDP `Page` domain once per page for document-start scripts.
pub fn enable_page(page: u64) {
    let browser = state::with(|helper| {
        let entry = helper.pages.get_mut(&page)?;
        if entry.cosmetics.page_enabled {
            return None;
        }
        entry.cosmetics.page_enabled = true;
        entry.browser.clone()
    })
    .flatten();
    if let Some(host) = browser.and_then(|b| b.host()) {
        let _ = send_internal(&host, "Page.enable", &json!({}), InternalCall::Ignore(page));
    }
}

/// Update `Page.addScriptToEvaluateOnNewDocument` registrations for `page`
/// whenever its host or the blocker's generation changed. When `inject_live`
/// is true and `page` is not bootstrapping, also injects cosmetic CSS into
/// the currently loaded document in [`ISOLATED_WORLD`].
pub fn prepare_cosmetics(page: u64, host: &str, page_url: &str, inject_live: bool) {
    let normalized = normalize_host(host);
    let plan = state::with(|helper| plan_cosmetics(helper, page, &normalized, page_url)).flatten();
    let Some(plan) = plan else { return };
    let Some(host_handle) = plan.browser.host() else { return };
    if plan.need_enable {
        let _ = send_internal(&host_handle, "Page.enable", &json!({}), InternalCall::Ignore(page));
    }
    for old_id in plan.old_ids {
        let _ = send_internal(
            &host_handle,
            "Page.removeScriptToEvaluateOnNewDocument",
            &json!({ "identifier": old_id }),
            InternalCall::Ignore(page),
        );
    }
    if let Some(css_js) = plan.scripts.css_js {
        let live_css = (inject_live && !plan.bootstrap && !plan.bootstrap_blank).then(|| css_js.clone());
        send_adblock_script(
            &host_handle,
            page,
            ScriptKind::Css,
            plan.seq,
            plan.bootstrap,
            &json!({ "worldName": ISOLATED_WORLD, "source": css_js }),
        );
        if let Some(js) = live_css {
            inject_live_css(page, &host_handle, plan.seq, js);
        }
    } else if inject_live && !plan.bootstrap && !plan.bootstrap_blank
        && let Some(clear_js) = cosmetic::build_clear_css_js(&normalized)
    {
        inject_live_css(page, &host_handle, plan.seq, clear_js);
    }
    if let Some(scriptlet_js) = plan.scripts.scriptlet_js {
        send_adblock_script(
            &host_handle,
            page,
            ScriptKind::Scriptlet,
            plan.seq,
            plan.bootstrap,
            &json!({ "source": scriptlet_js }),
        );
    }
}

fn send_adblock_script(
    host: &BrowserHost,
    page: u64,
    kind: ScriptKind,
    seq: u64,
    bootstrap: bool,
    params: &Value,
) {
    if bootstrap {
        adjust_bootstrap_pending(page, 1);
    }
    let sent = send_internal(
        host,
        "Page.addScriptToEvaluateOnNewDocument",
        params,
        InternalCall::AdblockScript { page, kind, seq, bootstrap },
    );
    if bootstrap && !sent {
        adjust_bootstrap_pending(page, -1);
    }
}

fn inject_live_css(page: u64, host: &BrowserHost, seq: u64, css_js: String) {
    let _ = send_internal(
        host,
        "Page.getFrameTree",
        &json!({}),
        InternalCall::LiveCssFrameTree { page, seq, css_js },
    );
}

struct CosmeticPlan {
    browser: Browser,
    need_enable: bool,
    bootstrap: bool,
    bootstrap_blank: bool,
    old_ids: Vec<String>,
    seq: u64,
    scripts: cosmetic::PageScripts,
}

fn plan_cosmetics(
    helper: &mut state::Helper,
    page: u64,
    host: &str,
    page_url: &str,
) -> Option<CosmeticPlan> {
    let blocker_state = helper.blocker.state().load_full();
    let entry = helper.pages.get_mut(&page)?;
    let browser = entry.browser.clone()?;
    if entry.cosmetics.prepared_host == host
        && entry.cosmetics.prepared_generation == blocker_state.generation
    {
        return None;
    }
    let need_enable = !entry.cosmetics.page_enabled;
    entry.cosmetics.page_enabled = true;
    let mut old_ids = Vec::new();
    if let Some(id) = entry.cosmetics.css_script_id.take() {
        old_ids.push(id);
    }
    if let Some(id) = entry.cosmetics.scriptlet_script_id.take() {
        old_ids.push(id);
    }
    host.clone_into(&mut entry.cosmetics.prepared_host);
    entry.cosmetics.prepared_generation = blocker_state.generation;
    entry.cosmetics.seq = entry.cosmetics.seq.saturating_add(1);
    let seq = entry.cosmetics.seq;
    let bootstrap = entry.bootstrap_url.is_some();
    let bootstrap_blank = entry.bootstrap_blank;
    let scripts = if host.is_empty() || blocker_state.is_site_disabled(host) {
        cosmetic::PageScripts::default()
    } else {
        cosmetic::build_scripts(&blocker_state.engine, page_url, host)
    };
    Some(CosmeticPlan { browser, need_enable, bootstrap, bootstrap_blank, old_ids, seq, scripts })
}

fn bootstrap_acked(page: u64) {
    let ready = state::with(|helper| {
        let entry = helper.pages.get_mut(&page)?;
        entry.bootstrap_pending = entry.bootstrap_pending.saturating_sub(1);
        Some(entry.bootstrap_pending == 0 && entry.bootstrap_url.is_some())
    })
    .flatten();
    if ready == Some(true) {
        crate::requests::launch_bootstrap(page);
    }
}

fn handle_adblock_script(page: u64, kind: ScriptKind, seq: u64, bootstrap: bool, ok: bool, result: &str) {
    if ok {
        let identifier = serde_json::from_str::<Value>(result)
            .ok()
            .and_then(|val| val.get("identifier").and_then(Value::as_str).map(str::to_owned));
        if let Some(identifier) = identifier {
            let stale_browser = state::with(|helper| {
                let entry = helper.pages.get_mut(&page)?;
                if entry.cosmetics.seq == seq {
                    match kind {
                        ScriptKind::Css => entry.cosmetics.css_script_id = Some(identifier.clone()),
                        ScriptKind::Scriptlet => entry.cosmetics.scriptlet_script_id = Some(identifier.clone()),
                    }
                    None
                } else {
                    entry.browser.clone()
                }
            })
            .flatten();
            if let Some(host) = stale_browser.and_then(|b| b.host()) {
                let _ = send_internal(
                    &host,
                    "Page.removeScriptToEvaluateOnNewDocument",
                    &json!({ "identifier": identifier }),
                    InternalCall::Ignore(page),
                );
            }
        }
    }
    if bootstrap {
        bootstrap_acked(page);
    }
}

fn browser_if_seq(page: u64, seq: u64) -> Option<Browser> {
    state::with(|helper| {
        let entry = helper.pages.get(&page)?;
        (entry.cosmetics.seq == seq).then(|| entry.browser.clone()).flatten()
    })
    .flatten()
}

fn handle_live_css_tree(page: u64, seq: u64, css_js: String, result: &str) {
    let frame_id = serde_json::from_str::<Value>(result)
        .ok()
        .and_then(|v| v.pointer("/frameTree/frame/id").and_then(Value::as_str).map(str::to_owned));
    let Some(frame_id) = frame_id else { return };
    let Some(host) = browser_if_seq(page, seq).and_then(|b| b.host()) else { return };
    let _ = send_internal(
        &host,
        "Page.createIsolatedWorld",
        &json!({ "frameId": frame_id, "worldName": ISOLATED_WORLD }),
        InternalCall::LiveCssWorld { page, seq, css_js },
    );
}

fn handle_live_css_world(page: u64, seq: u64, css_js: &str, result: &str) {
    let context_id = serde_json::from_str::<Value>(result)
        .ok()
        .and_then(|v| v.get("executionContextId").and_then(Value::as_i64));
    let Some(context_id) = context_id else { return };
    let Some(host) = browser_if_seq(page, seq).and_then(|b| b.host()) else { return };
    let _ = send_internal(
        &host,
        "Runtime.evaluate",
        &json!({ "contextId": context_id, "expression": css_js }),
        InternalCall::Ignore(page),
    );
}

/// Handle a `DevTools` method result if `message_id` belongs to `internal_calls`.
pub fn on_internal_result(message_id: i32, ok: bool, result: &str) -> bool {
    let Some(call) = state::with(|helper| helper.internal_calls.remove(&message_id)).flatten() else {
        return false;
    };
    match call {
        InternalCall::Bootstrap(page) => bootstrap_acked(page),
        InternalCall::AdblockScript { page, kind, seq, bootstrap } => {
            handle_adblock_script(page, kind, seq, bootstrap, ok, result);
        }
        InternalCall::LiveCssFrameTree { page, seq, css_js } if ok => {
            handle_live_css_tree(page, seq, css_js, result);
        }
        InternalCall::LiveCssWorld { page, seq, css_js } if ok => {
            handle_live_css_world(page, seq, &css_js, result);
        }
        InternalCall::Ignore(_) | InternalCall::LiveCssFrameTree { .. } | InternalCall::LiveCssWorld { .. } => {}
    }
    true
}

/// Re-prepare cosmetics for every open page whose host is known, and
/// immediately inject updated cosmetic CSS into already-loaded documents.
pub fn reprepare_all_pages() {
    let targets: Vec<(u64, String, String)> = state::with(|helper| {
        helper
            .pages
            .iter()
            .filter_map(|(&id, entry)| {
                let host = entry.host.load().as_str().to_owned();
                let url = if entry.state.url.is_empty() && !host.is_empty() {
                    format!("https://{host}/")
                } else {
                    entry.state.url.clone()
                };
                (!host.is_empty()).then_some((id, host, url))
            })
            .collect()
    })
    .unwrap_or_default();
    for (id, host, url) in targets {
        prepare_cosmetics(id, &host, &url, true);
    }
}

/// Handle `Romacs.adblock.{configure,status,refresh}` calls in-process.
pub fn handle_rpc(page: u64, request: u64, method: &str, params: &str) {
    match method {
        "Romacs.adblock.configure" => rpc_configure(page, request, params),
        "Romacs.adblock.status" => rpc_status(page, request, params),
        "Romacs.adblock.refresh" => rpc_refresh(page, request, params),
        _ => reply_err(request, format!("{method}: unknown adblock method")),
    }
}

fn rpc_configure(page: u64, request: u64, params: &str) {
    let parsed: ConfigureParams = if params.trim().is_empty() {
        ConfigureParams::default()
    } else {
        match serde_json::from_str(params) {
            Ok(val) => val,
            Err(err) => {
                reply_err(request, format!("Romacs.adblock.configure: {err}"));
                return;
            }
        }
    };
    let Some(blocker) = state::with(|helper| Arc::clone(&helper.blocker)) else { return };
    if let Err(err) = blocker.configure(&parsed) {
        reply_err(request, format!("Romacs.adblock.configure: {err}"));
        return;
    }
    reprepare_all_pages();
    let body = state::with(|helper| status_json(helper, page)).unwrap_or_else(|| "{}".into());
    reply_ok(request, body);
}

fn rpc_status(page: u64, request: u64, params: &str) {
    let target_page = if params.trim().is_empty() {
        page
    } else {
        match serde_json::from_str::<Value>(params) {
            Ok(val) => val.get("page").and_then(Value::as_u64).unwrap_or(page),
            Err(err) => {
                reply_err(request, format!("Romacs.adblock.status: {err}"));
                return;
            }
        }
    };
    let body = state::with(|helper| status_json(helper, target_page)).unwrap_or_else(|| "{}".into());
    reply_ok(request, body);
}

fn rpc_refresh(page: u64, request: u64, params: &str) {
    let wait = if params.trim().is_empty() {
        false
    } else {
        match serde_json::from_str::<Value>(params) {
            Ok(val) => val.get("wait").and_then(Value::as_bool).unwrap_or(false),
            Err(err) => {
                reply_err(request, format!("Romacs.adblock.refresh: {err}"));
                return;
            }
        }
    };
    let Some(blocker) = state::with(|helper| Arc::clone(&helper.blocker)) else { return };
    if wait {
        blocker.trigger_refresh(Some(Box::new(move |result| {
            cef::post_task(ThreadId::UI, Some(&mut RefreshDone::new(page, request, result)));
        })));
    } else {
        blocker.trigger_refresh(None);
        let body = state::with(|helper| status_json(helper, page)).unwrap_or_else(|| "{}".into());
        reply_ok(request, body);
    }
}

fn status_json(helper: &state::Helper, page: u64) -> String {
    let st = helper.blocker.state().load_full();
    let (blocked, host) = helper.pages.get(&page).map_or((0, String::new()), |entry| {
        (entry.blocked_count.load(Ordering::Relaxed), entry.host.load().as_str().to_owned())
    });
    let mut disabled_sites: Vec<&str> = st.disabled_sites.iter().map(String::as_str).collect();
    disabled_sites.sort_unstable();
    json!({
        "enabled": st.enabled,
        "ready": st.meta.ready,
        "updating": helper.blocker.is_updating(),
        "blocked": blocked,
        "siteDisabled": site_disabled(&host, &st.disabled_sites),
        "networkRules": st.meta.network_rules,
        "cosmeticRules": st.meta.cosmetic_rules,
        "resources": st.meta.resources,
        "lastUpdated": st.meta.last_updated,
        "lists": st.meta.lists,
        "error": st.meta.error,
        "disabledSites": disabled_sites,
    })
    .to_string()
}

fn reply_ok(request: u64, result: String) {
    state::with(|helper| helper.push(&Push::Reply { request, ok: true, result }));
}

fn reply_err(request: u64, result: String) {
    state::with(|helper| helper.push(&Push::Reply { request, ok: false, result }));
}
