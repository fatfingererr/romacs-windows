;;; romacs-browser-hint.el --- Keyboard hints over a page's elements  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Hints label a page's interactive elements so a key or two acts on one.
;;
;; Three separate pieces:
;; - the element index: one `Runtime.evaluate' in an isolated world (the
;;   page's scripts and CSP cannot see or stop it) lists the interactive
;;   elements in the viewport as plain data, ref, role, name, href and
;;   rect, and keeps a ref -> element map in that world;
;; - the drawing: a `popover' host with a closed shadow root, styled
;;   `all:initial', so it sits above the page's own top layer and the
;;   page's CSS cannot reach it, coloured from theme faces;
;; - the input: a `read-key' loop over prefix-free labels, which follows
;;   a label as soon as it is typed whole.  The overlay goes away however
;;   the loop ends, in a call bounded to a fraction of a second, which
;;   C-g may cut short; a page that navigates under the loop ends it.
;;
;; The world lives as long as the page's document: a pushState or a
;; fragment change keeps it, a navigation destroys it, and the next index
;; makes another.
;;
;; The same world reads a page for what drives it without the user's
;; keys (the agents' browser tools): `romacs-browser-snapshot' gives the
;; whole document's elements with their fields' values (never a
;; password's) and its text in one call, and `romacs-browser-hint-act'
;; also fills a field and chooses an option, and says when a click
;; starts loading another document.

;;; Code:

(require 'romacs-browser)

(defcustom romacs-browser-hint-chars "asdfghjkl"
  "Characters hint labels are made of, in the order they are used."
  :type 'string
  :group 'romacs-browser)

(defface romacs-browser-hint
  '((t :inherit highlight :weight bold))
  "Face of a hint label over a page; its colours are the label's."
  :group 'romacs-browser)

(defface romacs-browser-hint-typed
  '((t :inherit shadow))
  "Face of the part of a hint label already typed."
  :group 'romacs-browser)

(defconst romacs-browser--hint-world-script
  "(() => {
  if (window.__romacsHints) return true;
  const selectors = {
    links: 'a[href], area[href]',
    inputs: 'input:not([type=hidden]):not([disabled]), textarea:not([disabled]), select:not([disabled]), [contenteditable=\"\"], [contenteditable=true]',
    all: 'a[href], area[href], button, input:not([type=hidden]), textarea, select, summary, label[for], [contenteditable=\"\"], [contenteditable=true], [onclick], [role=button], [role=link], [role=checkbox], [role=tab], [role=menuitem], [tabindex]:not([tabindex=\"-1\"])'
  };
  const visibleRect = (el) => {
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return null;
    if (r.bottom < 0 || r.right < 0 || r.top > innerHeight || r.left > innerWidth) return null;
    const s = getComputedStyle(el);
    if (s.visibility === 'hidden' || s.display === 'none' || Number(s.opacity) === 0) return null;
    return [Math.max(0, r.left), Math.max(0, r.top), r.width, r.height];
  };
  const buttonLike = (el) => el.tagName === 'INPUT' && /^(button|submit|reset)$/i.test(el.type);
  const name = (el) => (el.getAttribute('aria-label') || (el.tagName === 'SELECT' ? '' : el.innerText) ||
    (buttonLike(el) ? el.value : '') || el.title || el.alt || el.placeholder ||
    (el.labels && el.labels[0] ? el.labels[0].innerText : '') || el.getAttribute('name') || '').trim().slice(0, 200);
  const clip = (text, n) => text.length > n ? text.slice(0, n - 1) + '\\u2026' : text;
  const field = (el) => {
    if (el.tagName === 'SELECT')
      return {value: clip(el.selectedOptions[0] ? el.selectedOptions[0].text.trim() : '', 80),
              options: [...el.options].slice(0, 30).map((o) => clip(o.text.trim(), 80))};
    if (/^(checkbox|radio)$/i.test(el.type)) return {checked: el.checked};
    if (el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && !buttonLike(el) && !/^password$/i.test(el.type)))
      return {value: clip(el.value, 200)};
    return {};
  };
  const shown = (el) => el.checkVisibility ? el.checkVisibility({checkOpacity: true, checkVisibilityCSS: true}) : el.getClientRects().length > 0;
  const bytes = new TextEncoder();
  const choose = (el, value) => {
    if (el.tagName !== 'SELECT') return 'not-select';
    const option = [...el.options].find((o) => o.value === value) || [...el.options].find((o) => o.text.trim() === value);
    if (!option) return 'no-option';
    el.value = option.value;
    el.dispatchEvent(new Event('input', {bubbles: true}));
    el.dispatchEvent(new Event('change', {bubbles: true}));
    return true;
  };
  const submits = (e) => {
    if (!e || e.defaultPrevented) return false;
    const target = (e.submitter && e.submitter.getAttribute('formtarget')) || e.target.getAttribute('target');
    return !target || target === '_self';
  };
  const clickLoads = (el) => {
    let navigated = null, submitted = null;
    const hear = (e) => { if (!e.destination.sameDocument && !e.downloadRequest) navigated = e; };
    const submit = (e) => { submitted = e; };
    if (window.navigation) navigation.addEventListener('navigate', hear);
    addEventListener('submit', submit, true);
    try { el.click(); } finally {
      if (window.navigation) navigation.removeEventListener('navigate', hear);
      removeEventListener('submit', submit, true);
    }
    return (!!navigated && !navigated.defaultPrevented) || submits(submitted);
  };
  const role = (el) => el.getAttribute('role') || el.tagName.toLowerCase();
  const typesText = (el) => !!el && (el.isContentEditable || el.tagName === 'TEXTAREA' ||
    (el.tagName === 'INPUT' && !/^(button|checkbox|color|file|hidden|image|radio|range|reset|submit)$/i.test(el.type)));
  let refs = [], host = null, labels = [];
  window.__romacsHints = {
    index(group) {
      refs = [];
      const out = [];
      for (const el of document.querySelectorAll(selectors[group] || selectors.all)) {
        const rect = visibleRect(el);
        if (!rect) continue;
        refs.push(el);
        out.push({ref: refs.length - 1, role: role(el), name: name(el), href: el.href || null, rect});
      }
      return out;
    },
    draw(items, colors) {
      this.remove();
      host = document.createElement('div');
      host.setAttribute('popover', 'manual');
      host.setAttribute('data-romacs-hints', '');
      host.style.cssText = 'all:initial !important; position:fixed !important; inset:0 !important; width:100vw !important; height:100vh !important; margin:0 !important; padding:0 !important; border:0 !important; background:transparent !important; overflow:visible !important; pointer-events:none !important; z-index:2147483647 !important; display:block !important;';
      const root = host.attachShadow({mode: 'closed'});
      const style = 'all:initial; position:fixed; font:bold 12px monospace; line-height:1; padding:1px 3px; border-radius:3px; box-shadow:0 1px 3px rgba(0,0,0,.4); white-space:pre;';
      labels = items.map(([ref, label]) => {
        const [x, y] = refs[ref] ? visibleRect(refs[ref]) || [0, 0] : [0, 0];
        const span = document.createElement('span');
        span.style.cssText = style + `left:${x}px; top:${y}px; color:${colors.fg}; background:${colors.bg};`;
        const typed = document.createElement('span');
        typed.style.cssText = `all:initial; font:inherit; color:${colors.typed};`;
        const rest = document.createElement('span');
        rest.style.cssText = 'all:initial; font:inherit; color:inherit;';
        rest.textContent = label;
        span.append(typed, rest);
        root.append(span);
        return {label, span, typed, rest};
      });
      document.documentElement.append(host);
      if (host.showPopover) host.showPopover();
      return labels.length;
    },
    filter(prefix) {
      for (const l of labels) {
        const on = l.label.startsWith(prefix);
        l.span.style.display = on ? 'inline' : 'none';
        l.typed.textContent = on ? prefix : '';
        l.rest.textContent = on ? l.label.slice(prefix.length) : l.label;
      }
      return labels.length;
    },
    remove() {
      for (const node of document.querySelectorAll('[data-romacs-hints]')) node.remove();
      host = null; labels = [];
      return true;
    },
    act(ref, action, value) {
      const el = refs[ref];
      if (!el || !el.isConnected) return false;
      if (action === 'select') return choose(el, value);
      const loads = action === 'follow' && clickLoads(el);
      if (action !== 'follow' || el.matches(selectors.inputs)) el.focus();
      if (action === 'fill') {
        if (el.select) el.select();
        else if (el.isContentEditable) getSelection().selectAllChildren(el);
      }
      return loads ? 'loads' : typesText(document.activeElement) ? 'editable' : true;
    },
    snapshot(from, budget, offset, textLimit) {
      if (from === 0 || !refs.length) refs = [...document.querySelectorAll(selectors.all)].filter(shown);
      const elements = [];
      let used = 0, at = from;
      for (; at < refs.length; at++) {
        const el = refs[at];
        const item = {ref: at, role: role(el), name: clip(name(el), 100), ...(el.href ? {href: clip(el.href, 200)} : {}), ...field(el)};
        const size = bytes.encode(JSON.stringify(item)).length;
        if (elements.length && used + size > budget) break;
        used += size;
        elements.push(item);
      }
      const text = document.body ? document.body.innerText : '';
      return {url: location.href, title: document.title, elements, next: at < refs.length ? at : null,
              text: text.slice(offset, offset + textLimit), textLength: text.length};
    }
  };
  return true;
})()"
  "The hint functions, installed once in the hint world as
`window.__romacsHints': `index', `draw', `filter', `remove', `act' and
`snapshot'.")

(defvar-local romacs-browser--hint-context nil
  "This buffer's hint world, its execution context id: valid while the
page shows the document it was made in, a pushState or fragment change
included; a call in it fails once a navigation replaced that document.")

(defconst romacs-browser--hint-cleanup-seconds 0.2
  "How long removing the labels as a hint read ends may wait for the page.")

;;;; The element index (data)

(defun romacs-browser--hint-new-world (page)
  "Make an isolated world in PAGE's main frame with the hint functions
installed, and return its execution context id."
  (let* ((tree (romacs-browser-call page "Page.getFrameTree" nil 10))
         (frame (plist-get (plist-get (plist-get tree :frameTree) :frame) :id))
         (world (romacs-browser-call page "Page.createIsolatedWorld"
                                     (list :frameId frame :worldName "romacs-hints") 10))
         (context (plist-get world :executionContextId)))
    (romacs-browser--hint-eval page context romacs-browser--hint-world-script)
    context))

(defun romacs-browser--hint-eval (page context expression &optional timeout gesture)
  "Evaluate EXPRESSION in PAGE's world CONTEXT and return its value,
waiting TIMEOUT seconds at most (10 when nil), as the user's own act
when GESTURE: Chromium's back then stops at the page it left, as for a
real click.  Signals an error with the page's message when it throws."
  (let* ((reply (romacs-browser-call page "Runtime.evaluate"
                                     (append (list :expression expression :contextId context :returnByValue t)
                                             (and gesture '(:userGesture t)))
                                     (or timeout 10)))
         (thrown (plist-get reply :exceptionDetails)))
    (when thrown
      (error "Page script failed: %s"
             (or (plist-get (plist-get thrown :exception) :description) (plist-get thrown :text))))
    (plist-get (plist-get reply :result) :value)))

(defun romacs-browser--hint-expression (function args)
  "The expression that calls the hint world's FUNCTION with ARGS, JSON values."
  (format "__romacsHints.%s(%s)" function (mapconcat (lambda (arg) (json-serialize arg)) args ",")))

(defun romacs-browser--hint-invoke (page gesture function args)
  "Call the hint world's FUNCTION in PAGE with ARGS, JSON values, as the
user's own act when GESTURE, and return its value.  Signals an error
when PAGE has no hint world, or its document is gone."
  (unless romacs-browser--hint-context (error "No hint world in this page"))
  (romacs-browser--hint-eval page romacs-browser--hint-context (romacs-browser--hint-expression function args)
                             nil gesture))

(defun romacs-browser--hint-call (page function &rest args)
  "Call the hint world's FUNCTION in PAGE with ARGS, JSON values, and
return its value (`romacs-browser--hint-invoke')."
  (romacs-browser--hint-invoke page nil function args))

(defun romacs-browser-hint-world-gone-p (err)
  "Whether ERR, an error a hint world's call signalled, says the world
is gone with its document, or was never made."
  (string-match-p "No hint world\\|Cannot find context\\|context was destroyed" (error-message-string err)))

(defun romacs-browser--hint-ensure (page function args)
  "Call the hint world's FUNCTION in PAGE with ARGS, JSON values, and
return its value; a world gone with its document, or not made yet, is
made first.  Any other failure (a page that does not answer, or asks
the user a question) is the call's error."
  (condition-case err
      (romacs-browser--hint-invoke page nil function args)
    (error (unless (romacs-browser-hint-world-gone-p err) (signal (car err) (cdr err)))
           (setq romacs-browser--hint-context (romacs-browser--hint-new-world page))
           (romacs-browser--hint-invoke page nil function args))))

(defun romacs-browser-elements (page group)
  "The interactive elements of GROUP in PAGE's viewport, as plists
\(:ref N :role R :name S :href URL :rect [X Y W H]), in document order.
GROUP is `links', `inputs' or `all'.  Each :ref names its element in the
hint world until the next index."
  (append (romacs-browser--hint-ensure page "index" (list (symbol-name group))) nil))

(defun romacs-browser-snapshot (page from budget offset text-limit)
  "PAGE's document as a plist: its :url and :title; its interactive
:elements, the whole document's in document order, each (:ref N :role R
:name S), with :href for a link, :value for a field (never a
password's), :options for a list and :checked for a box, from the FROMth
on while their JSON takes BUDGET bytes at most, and :next, the index of
the rest, or nil; and TEXT-LIMIT characters of the :text it shows from
OFFSET, of :textLength in all.  FROM 0 indexes the document afresh; a
later FROM goes on with that index, so refs stay the same."
  (romacs-browser--hint-ensure page "snapshot" (list from budget offset text-limit)))

(defun romacs-browser--hint-remove (page)
  "Remove the labels from PAGE, waiting
`romacs-browser--hint-cleanup-seconds' at most; C-g stops the wait, and
a page that does not answer keeps its labels until its next hints."
  (when romacs-browser--hint-context
    (with-local-quit
      (ignore-errors
        (romacs-browser--hint-eval page romacs-browser--hint-context (romacs-browser--hint-expression "remove" nil)
                                   romacs-browser--hint-cleanup-seconds)))))

;;;; Labels (pure)

(defun romacs-browser-hint-labels (count chars)
  "COUNT distinct prefix-free labels over the distinct characters of
CHARS: all of one length, the shortest that has COUNT of them, in CHARS's
order.  A `user-error' when CHARS has too few characters to make them:
none, or one for more than one label."
  (let* ((chars (concat (seq-uniq chars)))
         (base (length chars)))
    (when (or (zerop base) (and (= base 1) (> count 1)))
      (user-error "`romacs-browser-hint-chars' needs two different characters"))
    (let ((width 1) (room base) (labels nil))
      (while (< room count) (setq width (1+ width) room (* room base)))
      (dotimes (n count)
        (let ((label (make-string width ?\s)) (rest n))
          (dotimes (i width)
            (aset label (- width i 1) (aref chars (% rest base)))
            (setq rest (/ rest base)))
          (push label labels)))
      (nreverse labels))))

(defun romacs-browser--hint-matches (labels typed)
  "The LABELS that start with TYPED."
  (seq-filter (lambda (label) (string-prefix-p typed label)) labels))

(defun romacs-browser--hint-step (typed key chars)
  "The hint input after KEY with TYPED so far: the new typed text,
`cancel' for C-g or ESC, or nil for a key that changes nothing.  DEL
drops a character; a character of CHARS is added."
  (cond ((memq key '(7 27 escape)) 'cancel)
        ((memq key '(127 backspace)) (if (string-empty-p typed) typed (substring typed 0 -1)))
        ((and (characterp key) (seq-contains-p chars key)) (concat typed (string key)))))

;;;; Drawing

(defun romacs-browser--face-color (face attribute fallback)
  "FACE's ATTRIBUTE colour as CSS #rrggbb, else FALLBACK."
  (let* ((name (face-attribute face attribute nil t))
         (rgb (and (stringp name) (color-name-to-rgb name))))
    (if rgb (apply #'format "#%02x%02x%02x" (mapcar (lambda (c) (round (* 255 c))) rgb)) fallback)))

(defun romacs-browser--hint-colors ()
  "The hint labels' colours, from `romacs-browser-hint' and
`romacs-browser-hint-typed': (:fg C :bg C :typed C)."
  (list :fg (romacs-browser--face-color 'romacs-browser-hint :foreground "#000000")
        :bg (romacs-browser--face-color 'romacs-browser-hint :background "#ffd75f")
        :typed (romacs-browser--face-color 'romacs-browser-hint-typed :foreground "#808080")))

(defun romacs-browser--hint-draw (page elements labels)
  "Draw LABELS over ELEMENTS in PAGE, pairwise."
  (romacs-browser--hint-call page "draw"
                             (vconcat (seq-mapn (lambda (element label) (vector (plist-get element :ref) label))
                                                elements labels))
                             (romacs-browser--hint-colors)))

;;;; Input

(defun romacs-browser--hint-filter (page typed)
  "Show only the labels starting with TYPED in PAGE: whether its labels
are still there (a navigation took them with their document)."
  (let ((shown (ignore-errors (romacs-browser--hint-call page "filter" typed))))
    (and (natnump shown) (> shown 0))))

(defun romacs-browser--hint-read (page labels)
  "Read hint keys until one of LABELS is typed whole, and return it, or
nil once cancelled or once PAGE navigated away from the labels.  The
overlay in PAGE shows what was typed."
  (let ((typed "") (chosen nil) (done nil))
    (while (not done)
      (let ((step (romacs-browser--hint-step typed (read-key (format "Hint: %s" typed)) romacs-browser-hint-chars)))
        (cond ((eq step 'cancel) (setq done t))
              ((null step))
              ((null (romacs-browser--hint-matches labels step)))
              ((not (romacs-browser--hint-filter page step))
               (message "The page changed; hints ended")
               (setq done t))
              (t (setq typed step)
                 (when (member typed labels) (setq chosen typed done t))))))
    chosen))

(defun romacs-browser-hint-select (page group)
  "Label PAGE's elements of GROUP, read a label, and return its element's
plist (as `romacs-browser-elements' gives it), or nil when cancelled.
The labels are removed however the read ends."
  (let* ((elements (romacs-browser-elements page group))
         (labels (romacs-browser-hint-labels (length elements) romacs-browser-hint-chars)))
    (cond ((null elements) (user-error "No %s in view" group) nil)
          (t (unwind-protect
                 (progn (romacs-browser--hint-draw page elements labels)
                        (let ((label (romacs-browser--hint-read page labels)))
                          (and label (nth (seq-position labels label) elements))))
               (romacs-browser--hint-remove page))))))

(defun romacs-browser-hint-act (page element action &optional value)
  "Do ACTION to ELEMENT of PAGE as the user's own act: `follow' clicks it,
`focus' focuses it, `fill' focuses it with its text selected, so what is
typed next replaces it, and `select' chooses its option whose value or
text is VALUE.  Returns `loads' when the click started loading another
document, `editable' when the page's focus is then in a text field, nil
when the element is gone, `not-select' or `no-option' when it has no
option to choose, else t."
  (let ((result (romacs-browser--hint-invoke page t "act" (list (plist-get element :ref) (symbol-name action)
                                                                  (or value :null)))))
    (pcase result
      ("loads" 'loads)
      ("editable" 'editable)
      ("not-select" 'not-select)
      ("no-option" 'no-option)
      (_ result))))

(provide 'romacs-browser-hint)
;;; romacs-browser-hint.el ends here
