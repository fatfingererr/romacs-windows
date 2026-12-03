//! Browser primitives (lisp/browser/romacs-browser.el) that never wait:
//! Lisp's values checked and turned into the host's (`crate::browser_host`),
//! and the host's answers made plain lists. The waits are in
//! `browser_wait.rs`.
use super::{Fault, Leaf, Value};
use crate::browser_host::{BrowserEvent, BrowserGo, BrowserKey, BrowserOpen, BrowserPageState, BrowserStatus};
use crate::prim::Out;
use std::path::PathBuf;

type R<T> = std::result::Result<T, Fault>;

/// VALUE as a page id.
pub(crate) fn page_id(value: Value) -> R<u64> {
    value.integer_value().and_then(|n| u64::try_from(n).ok()).ok_or_else(|| Fault::Wrong("natnump", value))
}

fn dimension(value: Value) -> R<u32> {
    value.integer_value().and_then(|n| u32::try_from(n).ok()).map(|n| n.max(1)).ok_or_else(|| Fault::Wrong("natnump", value))
}

impl Leaf<'_> {
    fn browser_scale(&self, value: Value) -> R<f32> {
        #[expect(clippy::cast_precision_loss, clippy::cast_possible_truncation, reason = "a window's scale is small")]
        let scale = value.integer_value().map(|n| n as f32).map_or_else(|| self.float_value(value).map(|x| x as f32), Ok);
        scale.ok().filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| Fault::Wrong("numberp", value))
    }

    /// The value of KEY in PLIST, nil when absent.
    fn browser_plist_get(&mut self, plist: Value, key: &str) -> R<Value> {
        let items = self.vm.list_values(plist).map_err(|_| Fault::Wrong("listp", plist))?;
        let key = self.intern(key);
        Ok(items.chunks(2).find(|pair| pair[0] == key).and_then(|pair| pair.get(1).copied()).unwrap_or(Value::NIL))
    }

    fn browser_path(&self, value: Value) -> R<Option<PathBuf>> {
        if value == Value::NIL { return Ok(None) }
        Ok(Some(PathBuf::from(self.string_text(value)?)))
    }

    /// `romacs-browser--open`'s PLIST: `:cef-path`, `:profile`, `:helper`.
    fn browser_open_plist(&mut self, plist: Value) -> R<(Vec<PathBuf>, Option<PathBuf>, Option<PathBuf>)> {
        let dirs = self.browser_plist_get(plist, ":cef-path")?;
        let dirs = self.vm.list_values(dirs).map_err(|_| Fault::Wrong("listp", dirs))?;
        let cef_path = dirs.into_iter().map(|dir| self.string_text(dir).map(PathBuf::from)).collect::<R<_>>()?;
        let profile = self.browser_plist_get(plist, ":profile")?;
        let helper = self.browser_plist_get(plist, ":helper")?;
        Ok((cef_path, self.browser_path(profile)?, self.browser_path(helper)?))
    }

    /// `romacs-browser--open` URL WIDTH HEIGHT SCALE HIDDEN PLIST: the new page's id.
    pub(crate) fn browser_open(&mut self, url: Value, size: (Value, Value), scale: Value, hidden: Value, plist: Value) -> Out {
        let (cef_path, profile, helper) = self.browser_open_plist(plist)?;
        let open = BrowserOpen { url: self.string_text(url)?, width: dimension(size.0)?, height: dimension(size.1)?,
                                 scale: self.browser_scale(scale)?, hidden: hidden != Value::NIL, cef_path, profile, helper };
        let id = self.vm.with_browser_host(|host| host.open(&open)).map_err(Fault::Error)?.map_err(Fault::Error)?;
        Value::integer(i64::try_from(id).map_err(|e| Fault::Error(e.to_string()))?).map_err(Fault::Error)
    }

    /// F on the browser host, its error signalled; nil.
    pub(crate) fn browser_do(&mut self, f: impl FnOnce(&mut dyn crate::BrowserHost) -> Result<(), String>) -> Out {
        self.vm.with_browser_host(|host| f(host)).map_err(Fault::Error)?.map_err(Fault::Error)?;
        Ok(Value::NIL)
    }

    pub(crate) fn browser_navigate(&mut self, id: Value, url: Value) -> Out {
        let (page, url) = (page_id(id)?, self.string_text(url)?);
        self.browser_do(|host| host.navigate(page, &url))
    }

    /// `romacs-browser--go` ID HOW, HOW one of back, forward, reload, stop.
    pub(crate) fn browser_go(&mut self, id: Value, how: Value) -> Out {
        let page = page_id(id)?;
        let go = match self.symbol_name_ref(how)? {
            "back" => BrowserGo::Back,
            "forward" => BrowserGo::Forward,
            "reload" => BrowserGo::Reload,
            "stop" => BrowserGo::Stop,
            _ => return Err(Fault::Error("How to go is one of back, forward, reload or stop".into())),
        };
        self.browser_do(|host| host.go(page, go))
    }

    /// EVENT, a Lisp input event, as a press on a page (`browser_keys`):
    /// none for a key that stays Romacs's.
    fn browser_event_key(&mut self, event: Value) -> R<Option<BrowserKey>> {
        use crate::terminal_keys::{character_event, symbol_event};
        if let Ok(code) = event.as_integer() {
            let key = character_event(code).ok_or_else(|| Fault::Error("Invalid character event".into()))?;
            return crate::browser_keys::page_key(key).map_err(Fault::Error);
        }
        if event.tag() == 7 || event == Value::NIL || event == Value::TRUE {
            let name = self.symbol_name(event)?;
            return crate::browser_keys::page_key(symbol_event(&name)).map_err(Fault::Error);
        }
        Err(Fault::Error("A page key is a character or a key symbol".into()))
    }

    /// `romacs-browser--key` ID EVENT: press EVENT's key on the page.
    pub(crate) fn browser_key(&mut self, id: Value, event: Value) -> Out {
        let (page, key) = (page_id(id)?, self.browser_event_key(event)?);
        let Some(key) = key else { return Ok(Value::NIL) };
        self.browser_do(|host| host.key(page, &key))
    }

    /// `romacs-browser--bind-surface` ID: a fresh surface on the open
    /// display that page ID's paints draw as, or nil with no display.
    pub(crate) fn browser_bind_surface(&mut self, id: Value) -> Out {
        let page = page_id(id)?;
        let surface = self.vm.with_display(|display| -> R<Option<u32>> {
            if !display.open { return Ok(None) }
            let surface = display.surfaces.allocate();
            display.host.bind_browser_surface(page, surface).map_err(Fault::Error)?;
            display.surfaces.insert(surface, 0);
            Ok(Some(surface))
        }).transpose()?.flatten();
        surface.map_or(Ok(Value::NIL), |surface| Value::integer(i64::from(surface)).map_err(Fault::Error))
    }

    /// `romacs-browser--unbind-surface` ID SURFACE: page ID's paints are
    /// dropped and SURFACE freed.
    pub(crate) fn browser_unbind_surface(&mut self, id: Value, surface: Value) -> Out {
        let page = page_id(id)?;
        let surface = surface.integer_value().and_then(|n| u32::try_from(n).ok()).ok_or(Fault::Wrong("natnump", surface))?;
        self.vm.with_display(|display| {
            if display.surfaces.remove(surface) {
                display.host.unbind_browser_surface(page);
            }
        });
        Ok(Value::NIL)
    }

    /// `romacs-browser--text` ID STRING: type STRING into the page.
    pub(crate) fn browser_type_text(&mut self, id: Value, text: Value) -> Out {
        let (page, text) = (page_id(id)?, self.string_text(text)?);
        self.browser_do(|host| host.text(page, &text))
    }

    pub(crate) fn browser_resize(&mut self, id: Value, width: Value, height: Value, scale: Value) -> Out {
        let (page, width, height, scale) = (page_id(id)?, dimension(width)?, dimension(height)?, self.browser_scale(scale)?);
        self.browser_do(|host| host.resize(page, width, height, scale))
    }

    /// `romacs-browser-page-state` ID: the mirror's plist, never waiting.
    pub(crate) fn browser_page_state(&mut self, id: Value) -> Out {
        let page = page_id(id)?;
        let state = self.vm.with_browser_host(|host| host.page_state(page)).map_err(Fault::Error)?.map_err(Fault::Error)?;
        Ok(self.browser_state_plist(&state))
    }

    fn browser_text(&mut self, text: &str) -> Value {
        self.make_string(text.as_bytes().to_vec(), !text.is_ascii())
    }

    fn browser_plist(&mut self, pairs: Vec<(&str, Value)>) -> Value {
        let items: Vec<Value> = pairs.into_iter().flat_map(|(key, value)| [self.intern(key), value]).collect();
        self.vm.list_value(&items)
    }

    pub(crate) fn browser_state_plist(&mut self, state: &BrowserPageState) -> Value {
        let flag = |on: bool| if on { Value::TRUE } else { Value::NIL };
        let (url, title, progress) = (self.browser_text(&state.url), self.browser_text(&state.title), self.float(f64::from(state.progress)));
        self.browser_plist(vec![(":url", url), (":title", title), (":loading", flag(state.loading)), (":progress", progress),
                                (":can-go-back", flag(state.can_go_back)), (":can-go-forward", flag(state.can_go_forward)),
                                (":editable-focus", flag(state.editable_focus)), (":dead", flag(state.dead))])
    }

    fn browser_event_value(&mut self, event: &BrowserEvent) -> R<Value> {
        let id = Value::integer(i64::try_from(event.page).map_err(|e| Fault::Error(e.to_string()))?).map_err(Fault::Error)?;
        let kind = self.intern(event.kind.name());
        let plist = if let Some(state) = &event.state { self.browser_state_plist(state) } else {
            let status = Value::integer(event.status).map_err(Fault::Error)?;
            self.browser_plist(vec![(":status", status)])
        };
        let tail = self.cons(kind, plist);
        Ok(self.cons(id, tail))
    }

    /// `romacs-browser--take-events`: each queued event (ID TYPE . PLIST), drained.
    pub(crate) fn browser_take_events(&mut self) -> Out {
        let events = self.vm.with_browser_host(crate::BrowserHost::take_events).unwrap_or_default();
        let values = events.iter().map(|event| self.browser_event_value(event)).collect::<R<Vec<_>>>()?;
        Ok(self.vm.list_value(&values))
    }

    /// `romacs-browser-status`: the helper as the session knows it.
    #[expect(clippy::unnecessary_wraps, reason = "a primitive's body, whose caller takes an Out")]
    pub(crate) fn browser_status(&mut self) -> Out {
        let status = self.vm.with_browser_host(crate::BrowserHost::status)
            .unwrap_or_else(|error| BrowserStatus { error: Some(error), ..BrowserStatus::default() });
        let mut text = |value: &Option<String>| value.as_deref().map_or(Value::NIL, |text| self.browser_text(text));
        let (dir, version, note, error) = (text(&status.cef_dir), text(&status.cef_version), text(&status.note), text(&status.error));
        let running = if status.running { Value::TRUE } else { Value::NIL };
        Ok(self.browser_plist(vec![(":running", running), (":cef-dir", dir), (":cef-version", version), (":note", note), (":error", error)]))
    }
}
