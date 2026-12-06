;;; romacs-browser-read.el --- A page read and driven as data  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; What reads a page and acts on it for a program rather than the user's
;; keys (the agents' browser tools, lisp/agents/romacs-agent-browser.el),
;; in an isolated world of its own: the page's scripts and CSP cannot see
;; or stop it, and the user's hints (romacs-browser-hint.el) keep theirs.
;;
;; - Elements: the document's interactive elements that show, each a
;;   line `REF ROLE NAME' with ` -> HREF', ` [x]', ` = VALUE' and
;;   ` {OPTION|...}' as it has them; a password's value never.  A ref
;;   is the element's for as long as the world lives: a later read gives
;;   an element it gave before the same ref.  Nameless elements, a link
;;   to where an earlier one goes, and footnote marks are left out.
;; - Text: the text the document shows, its main part's when it marks
;;   one, its headings marked `#' as in Markdown, and its outline: each
;;   heading with its offset in it; a read-only text area's text (a code
;;   view's) follows it.  Elements in the main part come
;;   first.
;; - Find: where words occur in that text, each with the text around
;;   it, and the elements whose name or link has them.
;; - Acts: a click says whether it starts loading another document, opens
;;   a page, or has the page's own script go to another URL; a fill sets a field as typing or choosing would and
;;   says its value after.
;; - Quiet: how long since the document last changed, for an answer
;;   that waits until a page's own scripts are done with it.
;;
;; The world lives as long as the page's document.  A call in a world
;; gone with its document, or in a context that is no longer it (an id
;; a new process reused), makes a new one.

;;; Code:

(require 'cl-lib)
(require 'romacs-browser)

(defconst romacs-browser--read-script
  "(() => {
  if (window.__romacsRead) return window.__romacsRead.token;
  const ROLES = ['button', 'link', 'checkbox', 'radio', 'switch', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio',
                 'option', 'treeitem', 'combobox', 'textbox', 'searchbox', 'slider', 'spinbutton'];
  const SELECTOR = 'a[href], area[href], button, input:not([type=hidden]), textarea, select, summary, ' +
    '[contenteditable=\"\"], [contenteditable=true], [onclick], [tabindex]:not([tabindex=\"-1\"]), ' +
    ROLES.map((r) => `[role=${r}]`).join(', ');
  const TEXT_ROLES = new Set(ROLES);
  const SETTABLE = /^(date|datetime-local|month|week|time|number|range|color)$/;
  const squash = (s) => (s || '').replace(/\\s+/g, ' ').trim();
  const clip = (s, n) => s.length > n ? s.slice(0, n - 1) + '\\u2026' : s;
  const firstLine = (s) => squash((s || '').trim().split('\\n')[0]);
  const shown = (el) => el.checkVisibility ? el.checkVisibility({checkOpacity: true, checkVisibilityCSS: true})
                                            : el.getClientRects().length > 0;
  const buttonLike = (el) => el.tagName === 'INPUT' && /^(button|submit|reset|image)$/.test(el.type);
  const field = (el) => /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) && !buttonLike(el);
  const textField = (el) => el.tagName === 'TEXTAREA' || el.isContentEditable ||
    (el.tagName === 'INPUT' && !buttonLike(el) && !SETTABLE.test(el.type) && !/^(checkbox|radio|file)$/.test(el.type));
  const role = (el) => {
    const r = el.getAttribute('role');
    if (r && TEXT_ROLES.has(r)) return r;
    switch (el.tagName) {
      case 'A': case 'AREA': return 'link';
      case 'INPUT': return el.type;
      case 'TEXTAREA': return 'textarea';
      case 'SELECT': return 'select';
      case 'BUTTON': return 'button';
      case 'SUMMARY': return 'summary';
    }
    return el.isContentEditable ? 'textbox' : 'clickable';
  };
  const textOf = (node) => node ? (node.innerText || node.textContent || '') : '';
  const labelText = (label) => {
    const copy = label.cloneNode(true);
    copy.querySelectorAll('input, select, textarea, button').forEach((n) => n.remove());
    return squash(copy.textContent);
  };
  const name = (el) => {
    const by = el.getAttribute('aria-labelledby');
    const labelled = by && squash(by.split(/\\s+/).map((id) => textOf(document.getElementById(id))).join(' '));
    if (labelled) return labelled;
    const aria = squash(el.getAttribute('aria-label'));
    if (aria) return aria;
    if (buttonLike(el) && squash(el.value || el.alt)) return squash(el.value || el.alt);
    const label = el.labels && el.labels.length ? labelText(el.labels[0]) : '';
    if (label) return label;
    if (/^(A|AREA|BUTTON|SUMMARY)$/.test(el.tagName) || TEXT_ROLES.has(el.getAttribute('role'))) {
      const text = firstLine(el.innerText);
      if (text) return text;
    }
    const img = el.querySelector('img[alt]');
    if (img && squash(img.alt)) return squash(img.alt);
    const title = el.querySelector('svg title');
    if (title && squash(title.textContent)) return squash(title.textContent);
    return squash(el.getAttribute('title') || el.getAttribute('placeholder') || el.getAttribute('alt') ||
                  (field(el) ? el.getAttribute('name') : ''));
  };
  const state = (el) => {
    if (el.tagName === 'SELECT')
      return {value: clip(squash(el.selectedOptions[0] ? el.selectedOptions[0].text : ''), 60),
              options: [...el.options].slice(0, 20).map((o) => clip(squash(o.text), 40))};
    if (el.tagName === 'INPUT' && /^(checkbox|radio)$/.test(el.type)) return {checked: el.checked};
    if (el.tagName === 'INPUT' && el.type === 'password') return {value: el.value ? `(${el.value.length} characters)` : ''};
    if (field(el)) return {value: clip(el.value, 100)};
    if (el.isContentEditable) return {value: clip(squash(el.innerText), 100)};
    const checked = el.getAttribute('aria-checked');
    return checked ? {checked: checked === 'true'} : {};
  };
  const footnote = (el, text) => /^(\\[[^\\]]{1,6}\\]|\\^|\\u2191|[a-z])$/i.test(text) && (el.getAttribute('href') || '').startsWith('#');
  const ids = new WeakMap(), elements = new Map();
  let nextId = 0;
  const refOf = (el) => {
    if (!ids.has(el)) { ids.set(el, nextId); elements.set(nextId, new WeakRef(el)); nextId++; }
    return ids.get(el);
  };
  const elementOf = (ref) => {
    const el = elements.has(ref) && elements.get(ref).deref();
    return el && el.isConnected ? el : null;
  };
  const items = () => {
    const out = [], hrefs = new Set();
    for (const el of document.querySelectorAll(SELECTOR)) {
      if (!shown(el)) continue;
      const r = role(el), n = clip(name(el), 80);
      if (!n && !field(el) && !el.isContentEditable) continue;
      let href = null;
      if (r === 'link' && el.href && !/^javascript:/i.test(el.href)) {
        const key = `${el.href} ${el.getAttribute('target') || ''}`;
        if (footnote(el, n) || hrefs.has(key)) continue;
        hrefs.add(key);
        href = el.href;
      }
      out.push({el, role: r, name: n, href, disabled: el.disabled || el.getAttribute('aria-disabled') === 'true'});
    }
    const root = main();
    return root === document.body ? out : [...out.filter((item) => root.contains(item.el)),
                                           ...out.filter((item) => !root.contains(item.el))];
  };
  const short = (href) => {
    try { const u = new URL(href); return u.origin === location.origin ? u.pathname + u.search + u.hash : href; }
    catch (e) { return href; }
  };
  const line = (item) => {
    const s = state(item.el);
    let text = `${refOf(item.el)} ${item.role}`;
    if (item.name) text += ` ${item.name}`;
    if (item.href) text += ` -> ${clip(short(item.href), 120)}`;
    if ('checked' in s) text += s.checked ? ' [x]' : ' [ ]';
    if ('value' in s) text += ` = ${s.value}`;
    if (s.options) text += ` {${s.options.join('|')}}`;
    if (item.disabled) text += ' (disabled)';
    return text;
  };
  const encoder = new TextEncoder();
  const pack = (out, list, from, budget) => {
    const lines = [];
    let used = 0, at = from;
    for (; at < list.length; at++) {
      const text = line(list[at]), size = encoder.encode(text).length + 1;
      if (lines.length && used + size > budget) break;
      used += size;
      lines.push(text);
    }
    out.elements = lines.join('\\n');
    out.elementCount = list.length;
    out.next_from = at < list.length ? at : null;
  };
  const bare = (s) => s.replace(/[\\s\\[\\]|()]/g, '');
  const besides = (h) => h.parentElement ?
    [...h.parentElement.querySelectorAll('a, button')].filter((x) => !h.contains(x)).map(textOf).join('') : '';
  const main = () => {
    const root = document.querySelector('main, [role=main]');
    return root && root.innerText.trim().length > 200 ? root : document.body;
  };
  const reading = () => {
    const root = main();
    const text = root ? root.innerText : '';
    const pieces = [], outline = [];
    let at = 0, length = 0;
    const put = (piece) => { pieces.push(piece); length += piece.length; };
    const lineEnd = (i) => { const end = text.indexOf('\\n', i); return end < 0 ? text.length : end; };
    for (const h of root ? [...root.querySelectorAll('h1, h2, h3, h4, h5, h6')].slice(0, 400) : []) {
      const heading = squash(h.innerText);
      if (!heading) continue;
      const alone = (i) => {
        const rest = text.slice(i + heading.length, lineEnd(i));
        return (i === 0 || text[i - 1] === '\\n') && (!rest.trim() || bare(rest) === bare(besides(h)));
      };
      let i = text.indexOf(heading, at);
      while (i >= 0 && !alone(i)) i = text.indexOf(heading, i + 1);
      if (i < 0) continue;
      const level = Number(h.tagName[1]);
      put(text.slice(at, i));
      outline.push(`@${length} ${'#'.repeat(level)} ${heading}`);
      put(`${'#'.repeat(level)} ${heading}`);
      at = lineEnd(i);
    }
    put(text.slice(at));
    for (const area of root ? root.querySelectorAll('textarea[readonly], textarea[aria-readonly=true]') : []) if (area.value) put(`\\n\\n${area.value}`);
    return {text: pieces.join(''), outline: outline.join('\\n')};
  };
  const find = (out, words, limit, from, budget, list, text) => {
    const needle = words.toLowerCase(), lower = text.toLowerCase(), matches = [];
    let count = 0;
    for (let i = lower.indexOf(needle); needle && i >= 0; i = lower.indexOf(needle, i + needle.length)) {
      if (count++ >= limit) continue;
      const a = Math.max(0, i - 60), b = Math.min(text.length, i + needle.length + 60);
      matches.push(`@${i} ${a > 0 ? '\\u2026' : ''}${squash(text.slice(a, b))}${b < text.length ? '\\u2026' : ''}`);
    }
    out.matches = matches.join('\\n');
    out.matchCount = count;
    pack(out, list.filter((item) => `${item.name} ${item.href || ''}`.toLowerCase().includes(needle)), from, budget);
  };
  let mutations = 0, last = performance.now();
  const loaded = performance.getEntriesByType('navigation')[0];
  if (loaded && loaded.loadEventEnd > 0) last = loaded.loadEventEnd;
  new MutationObserver((records) => { mutations += records.length; last = performance.now(); })
    .observe(document, {childList: true, subtree: true, characterData: true});
  const head = () => ({url: location.href, title: document.title, mutations, quiet: Math.round(performance.now() - last)});
  const opensPage = (target) => !!target && !/^_(self|top|parent)$/i.test(target);
  const page = (url) => url.split('#')[0];
  const click = (el) => {
    let navigated = null, submitted = null, clicked = null;
    const hear = (e) => { if (!e.destination.sameDocument && !e.downloadRequest) navigated = e; };
    const submit = (e) => { submitted = e; };
    const press = (e) => { clicked = e; };
    if (window.navigation) navigation.addEventListener('navigate', hear);
    addEventListener('submit', submit, true);
    addEventListener('click', press, true);
    try { el.click(); } finally {
      if (window.navigation) navigation.removeEventListener('navigate', hear);
      removeEventListener('submit', submit, true);
      removeEventListener('click', press, true);
    }
    const link = el.closest('a[href], area[href]');
    const sent = submitted && !submitted.defaultPrevented;
    const target = sent ? (submitted.submitter && submitted.submitter.getAttribute('formtarget')) ||
                          submitted.target.getAttribute('target')
                        : link && link.getAttribute('target');
    const loads = (!!navigated && !navigated.defaultPrevented) || (!!sent && !opensPage(target));
    const routes = !loads && !!link && !!clicked && clicked.defaultPrevented && page(link.href) !== page(location.href);
    return {loads, opens: opensPage(target) && (sent || (!!clicked && !clicked.defaultPrevented)), routes};
  };
  const setValue = (el, value) => {
    const prototype = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype
          : el.tagName === 'SELECT' ? HTMLSelectElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(prototype, 'value').set.call(el, value);
    el.dispatchEvent(new Event('input', {bubbles: true}));
    el.dispatchEvent(new Event('change', {bubbles: true}));
  };
  const choose = (el, value) => {
    const option = [...el.options].find((o) => o.value === value) || [...el.options].find((o) => squash(o.text) === value);
    if (!option) return {error: 'no-option', ...state(el)};
    setValue(el, option.value);
    return state(el);
  };
  const fill = (el, value) => {
    if (el.tagName === 'SELECT') return choose(el, String(value));
    if (el.tagName === 'INPUT' && /^(checkbox|radio)$/.test(el.type)) {
      const want = value === true || /^(true|on|yes|1|checked)$/i.test(String(value));
      if (el.checked !== want) el.click();
      return state(el);
    }
    if (el.tagName === 'INPUT' && SETTABLE.test(el.type)) { setValue(el, String(value)); return state(el); }
    if (!textField(el)) return {error: 'not-a-field'};
    el.focus();
    if (value === '') {
      if (el.isContentEditable) { el.textContent = ''; el.dispatchEvent(new Event('input', {bubbles: true})); }
      else setValue(el, '');
      return state(el);
    }
    if (el.select) el.select(); else getSelection().selectAllChildren(el);
    return {type: true};
  };
  const token = Math.random().toString(36).slice(2);
  window.__romacsRead = {
    token,
    read(o) {
      const out = head();
      const list = (o.find || o.include !== 'text') ? items() : [];
      const doc = (o.find || o.include !== 'elements') ? reading() : null;
      if (o.find) {
        find(out, o.find, o.matchLimit, o.from, o.budget, list, doc.text);
        return out;
      }
      if (o.include === 'elements' || o.include === 'both') pack(out, list, o.from, o.budget);
      if (o.include === 'text' || o.include === 'both') {
        out.text = doc.text.slice(o.offset, o.offset + o.textLimit);
        out.offset = o.offset;
        out.next = o.offset + o.textLimit < doc.text.length ? o.offset + o.textLimit : null;
      }
      if (o.include === 'outline') { out.outline = doc.outline; out.elementCount = list.length; }
      if (doc) out.textLength = doc.text.length;
      return out;
    },
    act(ref, action, value) {
      const el = elementOf(ref);
      if (!el) return {gone: true};
      if (action === 'click') return click(el);
      if (action === 'focus') { el.focus(); return {}; }
      return fill(el, value);
    },
    state(ref) {
      const el = elementOf(ref);
      return el ? {line: line({el, role: role(el), name: clip(name(el), 80)})} : {gone: true};
    },
    head
  };
  return token;
})()"
  "The read world's functions, installed once in it as
`window.__romacsRead': `read', `act', `state' and `head'.  Returns the
world's token, which its callers check it still has.")

(defvar romacs-browser--read-worlds (make-hash-table)
  "Each page's read world: page id to (CONTEXT . TOKEN), its execution
context id and the token its functions answer to.")

(defun romacs-browser--read-new-world (page)
  "Make a read world in PAGE's main frame, and return (CONTEXT . TOKEN)."
  (let* ((tree (romacs-browser-call page "Page.getFrameTree" nil 10))
         (frame (plist-get (plist-get (plist-get tree :frameTree) :frame) :id))
         (context (plist-get (romacs-browser-call page "Page.createIsolatedWorld"
                                                  (list :frameId frame :worldName "romacs-read") 10)
                             :executionContextId))
         (token (romacs-browser--read-eval page context romacs-browser--read-script nil)))
    (puthash page (cons context token) romacs-browser--read-worlds)))

(defun romacs-browser--read-eval (page context expression gesture)
  "Evaluate EXPRESSION in PAGE's CONTEXT and return its value, as the
user's own act when GESTURE.  Signals an error with the page's message
when it throws."
  (let* ((reply (romacs-browser-call page "Runtime.evaluate"
                                     (append (list :expression expression :contextId context :returnByValue t)
                                             (and gesture '(:userGesture t)))
                                     10))
         (thrown (plist-get reply :exceptionDetails)))
    (when thrown
      (error "Page script failed: %s"
             (or (plist-get (plist-get thrown :exception) :description) (plist-get thrown :text))))
    (plist-get (plist-get reply :result) :value)))

(defun romacs-browser--read-expression (token function args)
  "The expression that calls the read world FUNCTION with ARGS, JSON
values, in the world whose token is TOKEN, and fails in any other."
  (format "(window.__romacsRead && __romacsRead.token === %s) ? __romacsRead.%s(%s) : (() => { throw new Error('No read world'); })()"
          (json-serialize token) function (mapconcat #'json-serialize args ",")))

(defun romacs-browser--read-gone-p (err)
  "Whether ERR, a read call's error, says its world is not the page's."
  (string-match-p "No read world\\|Cannot find context\\|context was destroyed\\|__romacsRead is not defined"
                  (error-message-string err)))

(defun romacs-browser--read-call (page gesture function &rest args)
  "Call the read world FUNCTION in PAGE with ARGS, JSON values, as the
user's own act when GESTURE, and return its value: a world gone, or not
made yet, is made first.  Any other failure (a page that does not
answer, or asks the user a question) is the call's error."
  (cl-flet ((call (world) (romacs-browser--read-eval page (car world)
                                                     (romacs-browser--read-expression (cdr world) function args)
                                                     gesture)))
    (let ((world (gethash page romacs-browser--read-worlds)))
      (condition-case err
          (if world (call world) (error "No read world"))
        (error (unless (romacs-browser--read-gone-p err) (signal (car err) (cdr err)))
               (call (romacs-browser--read-new-world page)))))))

(defun romacs-browser-read (page options)
  "PAGE's document as OPTIONS, a plist, ask, as a plist: its :url, :title,
:mutations and :quiet (`romacs-browser-read-head'), and as :include
says, \"elements\", \"text\", \"both\" or \"outline\":
- :elements, lines from the :from-th on while they take :budget bytes,
  :elementCount in all, :next_from the index of the rest or nil;
- :text, :textLimit characters from :offset, :textLength in all, :next
  the offset of the rest or nil;
- :outline, a line `@OFFSET # HEADING' a heading, and :elementCount.
With :find, words: :matches, a line `@OFFSET TEXT' each of the first
:matchLimit, :matchCount in all, and the :elements whose name or link
has them, paged as above."
  (romacs-browser--read-call page nil "read" (romacs-browser--read-options options)))

(defun romacs-browser--read-options (options)
  "OPTIONS, a plist, as the JSON object `read' takes."
  (let ((object (make-hash-table :test #'equal)))
    (cl-loop for (key value) on options by #'cddr
             do (puthash (substring (symbol-name key) 1) (if (null value) :null value) object))
    object))

(defun romacs-browser-read-act (page ref action &optional value)
  "Do ACTION to PAGE's element REF as the user's own act, and return what
it did as a plist: `click' gives :loads when another document starts
loading, :opens when a page opens, and :routes when the page took over
a link to another URL (as a script that routes in the page does);
`focus' nothing; `fill' sets it to VALUE as typing or choosing would:
:type when VALUE is for the caller to type now (the field focused, its
text selected), else its :value or :checked after, or :error.  :gone
when there is no element REF any more."
  (romacs-browser--read-call page (eq action 'click) "act" ref (symbol-name action) (or value :null)))

(defun romacs-browser-read-state (page ref)
  "PAGE's element REF as an elements line, (:line LINE), or (:gone t)."
  (romacs-browser--read-call page nil "state" ref))

(defun romacs-browser-read-head (page)
  "PAGE's :url and :title as its document says them, how many changes
the document had (:mutations) and for how many milliseconds it has had
none (:quiet)."
  (romacs-browser--read-call page nil "head"))

(provide 'romacs-browser-read)
;;; romacs-browser-read.el ends here
