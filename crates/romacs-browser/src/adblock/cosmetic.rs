//! Per-document cosmetic CSS and main-world scriptlet JS builders.
//!
//! - Cosmetic CSS runs in an isolated world ([`ISOLATED_WORLD`]) using
//!   `document.adoptedStyleSheets`, which works at `document_start` and
//!   bypasses strict `Content-Security-Policy: style-src 'none'`.
//! - Scriptlets run in the page's **main world** (no `worldName`) with a
//!   fresh `scriptletGlobals` scope so `set-constant`, `json-prune`,
//!   `trusted-edit-inbound-object`, `trusted-rpnt`, etc. patch page globals.

use adblock::Engine;

use super::normalize_host;

/// Isolated world name for cosmetic CSS injection.
pub const ISOLATED_WORLD: &str = "romacs-adblock";

/// Host-guarded document-start scripts for one top-level document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageScripts {
    /// Isolated-world CSS injector, if any hide selectors apply.
    pub css_js: Option<String>,
    /// Main-world scriptlet runner, if any scriptlets apply.
    pub scriptlet_js: Option<String>,
}

/// Build the host-guarded cosmetic CSS and main-world scriptlet scripts for `page_url`.
#[must_use]
pub fn build_scripts(engine: &Engine, page_url: &str, host: &str) -> PageScripts {
    let normalized = normalize_host(host);
    if normalized.is_empty() {
        return PageScripts::default();
    }
    let resources = engine.url_cosmetic_resources(page_url);
    let css_js = build_css_js(&normalized, &resources.hide_selectors);
    let scriptlet_js = build_scriptlet_js(&normalized, &resources.injected_script);
    PageScripts { css_js, scriptlet_js }
}

/// Build the isolated-world `adoptedStyleSheets` CSS script for `host`.
#[must_use]
pub fn build_css_js<S: std::hash::BuildHasher>(
    host: &str,
    selectors: &std::collections::HashSet<String, S>,
) -> Option<String> {
    if selectors.is_empty() {
        return None;
    }
    let mut sorted: Vec<&str> = selectors.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    let css: String = sorted
        .into_iter()
        .map(|sel| format!("{sel}{{display:none!important}}"))
        .collect::<Vec<_>>()
        .join("\n");
    let host_json = serde_json::to_string(host).ok()?;
    let css_json = serde_json::to_string(&css).ok()?;
    Some(format!(
        "(()=>{{if(self!==top)return;\
const h=location.hostname.toLowerCase().replace(/\\.$/,'');\
if(h!=={host_json})return;\
const css={css_json};\
try{{let sheet=globalThis.__romacsAdblockSheet;\
if(!sheet){{sheet=new CSSStyleSheet();globalThis.__romacsAdblockSheet=sheet;}}\
sheet.replaceSync(css);\
if(!document.adoptedStyleSheets.includes(sheet))\
document.adoptedStyleSheets=[...document.adoptedStyleSheets,sheet];\
return;}}catch(_){{}}\
const put=()=>{{const r=document.head||document.documentElement;if(!r)return false;\
let s=globalThis.__romacsAdblockStyle;\
if(!s||!s.isConnected){{s=document.createElement('style');\
s.setAttribute('data-romacs-adblock','');globalThis.__romacsAdblockStyle=s;r.appendChild(s);}}\
s.textContent=css;return true;}};\
if(!put()){{const o=new MutationObserver(()=>{{if(put())o.disconnect();}});\
o.observe(document,{{childList:true,subtree:true}});}}}})();"
    ))
}

/// Build an isolated-world script that clears any previously injected
/// cosmetic stylesheet on `host` without reloading the document.
#[must_use]
pub fn build_clear_css_js(host: &str) -> Option<String> {
    let normalized = normalize_host(host);
    if normalized.is_empty() {
        return None;
    }
    let host_json = serde_json::to_string(&normalized).ok()?;
    Some(format!(
        "(()=>{{if(self!==top)return;\
const h=location.hostname.toLowerCase().replace(/\\.$/,'');\
if(h!=={host_json})return;\
const sheet=globalThis.__romacsAdblockSheet;\
if(sheet){{try{{sheet.replaceSync('');}}catch(_){{}}\
document.adoptedStyleSheets=document.adoptedStyleSheets.filter(s=>s!==sheet);}}\
const s=globalThis.__romacsAdblockStyle;\
if(s&&s.isConnected)s.remove();}})();"
    ))
}

/// Build the main-world scriptlet runner for `host`.
#[must_use]
pub fn build_scriptlet_js(host: &str, injected_script: &str) -> Option<String> {
    if injected_script.trim().is_empty() {
        return None;
    }
    let host_json = serde_json::to_string(host).ok()?;
    Some(format!(
        "(()=>{{if(self!==top)return;\
const h=location.hostname.toLowerCase().replace(/\\.$/,'');\
if(h!=={host_json})return;\
const scriptletGlobals={{}};\n{injected_script}\n}})();"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adblock::build_engine;

    #[test]
    fn generates_host_guarded_css_and_main_world_scriptlet() {
        let resources = serde_json::json!([{
            "name": "set-constant.js",
            "aliases": ["set.js"],
            "kind": {"mime": "application/javascript"},
            "content": "ZnVuY3Rpb24gc2V0Q29uc3RhbnQoaSwgdikgeyBzZWxmW2ldID0gdjsgfQ==",
            "dependencies": [],
            "permission": 0
        }])
        .to_string();
        let rules = "example.com##.banner\nexample.com##+js(set-constant, __flag, ok)\n";
        let (engine, _, _, _) = build_engine(&[(rules, false)], Some(&resources)).expect("engine");
        let scripts = build_scripts(&engine, "https://example.com/page", "EXAMPLE.COM");
        let css = scripts.css_js.expect("css");
        assert!(css.contains("if(self!==top)return;"));
        assert!(css.contains(r#"if(h!=="example.com")return;"#));
        assert!(css.contains("adoptedStyleSheets"));
        assert!(css.contains("__romacsAdblockSheet"));
        assert!(css.contains(".banner{display:none!important}"));
        let js = scripts.scriptlet_js.expect("scriptlet");
        assert!(js.contains("if(self!==top)return;"));
        assert!(js.contains(r#"if(h!=="example.com")return;"#));
        assert!(js.contains("const scriptletGlobals={};"));
        assert!(js.contains("setConstant"));
        let clear = build_clear_css_js("EXAMPLE.COM").expect("clear");
        assert!(clear.contains(r#"if(h!=="example.com")return;"#));
        assert!(clear.contains("sheet.replaceSync('')"));
        assert_eq!(build_clear_css_js(""), None);
    }
}
