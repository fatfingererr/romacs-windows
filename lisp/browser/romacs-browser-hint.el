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
;;   the loop ends.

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
  const name = (el) => (el.getAttribute('aria-label') || el.innerText || el.value || el.title || el.alt || el.placeholder || '').trim().slice(0, 200);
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
      return true;
    },
    remove() {
      if (host) host.remove();
      host = null; labels = [];
      return true;
    },
    act(ref, action) {
      const el = refs[ref];
      if (!el || !el.isConnected) return false;
      if (action !== 'focus') el.click();
      if (action === 'focus' || el.matches(selectors.inputs)) el.focus();
      return typesText(document.activeElement) ? 'editable' : true;
    }
  };
  return true;
})()"
  "The hint functions, installed once in the hint world as
`window.__romacsHints': `index', `draw', `filter', `remove' and `act'.")

(defvar-local romacs-browser--hint-context nil
  "This buffer's hint world: (URL . CONTEXT-ID), CONTEXT-ID valid while
the page shows URL's document.")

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

(defun romacs-browser--hint-context (page)
  "The hint world's context id in PAGE, made anew when its URL changed."
  (let ((url (plist-get (romacs-browser-page-state page) :url)))
    (if (equal (car romacs-browser--hint-context) url)
        (cdr romacs-browser--hint-context)
      (cdr (setq romacs-browser--hint-context (cons url (romacs-browser--hint-new-world page)))))))

(defun romacs-browser--hint-eval (page context expression &optional gesture)
  "Evaluate EXPRESSION in PAGE's world CONTEXT and return its value, as
the user's own act when GESTURE: Chromium's back then stops at the page
it left, as for a real click.  Signals an error with the page's message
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

(defun romacs-browser--hint-invoke (page gesture function args)
  "Call the hint world's FUNCTION in PAGE with ARGS, JSON values, as the
user's own act when GESTURE, and return its value.  A world gone with
its document is made again once."
  (let ((expression (format "__romacsHints.%s(%s)" function
                            (mapconcat (lambda (arg) (json-serialize arg)) args ","))))
    (condition-case nil
        (romacs-browser--hint-eval page (romacs-browser--hint-context page) expression gesture)
      (error (setq romacs-browser--hint-context nil)
             (romacs-browser--hint-eval page (romacs-browser--hint-context page) expression gesture)))))

(defun romacs-browser--hint-call (page function &rest args)
  "Call the hint world's FUNCTION in PAGE with ARGS, JSON values, and
return its value."
  (romacs-browser--hint-invoke page nil function args))

(defun romacs-browser-elements (page group)
  "The interactive elements of GROUP in PAGE's viewport, as plists
\(:ref N :role R :name S :href URL :rect [X Y W H]), in document order.
GROUP is `links', `inputs' or `all'.  Each :ref names its element in the
hint world until the next index."
  (append (romacs-browser--hint-call page "index" (symbol-name group)) nil))

;;;; Labels (pure)

(defun romacs-browser-hint-labels (count chars)
  "COUNT prefix-free labels over the characters of CHARS: all of one
length, the shortest that has COUNT of them, in CHARS's order."
  (let* ((base (length chars))
         (width (if (< base 2) (max 1 count)
                  (let ((width 1) (room base))
                    (while (< room count) (setq width (1+ width) room (* room base)))
                    width))))
    (if (< base 2)
        (make-list count (make-string width (if (zerop base) ?a (aref chars 0))))
      (let ((labels nil))
        (dotimes (n count)
          (let ((label (make-string width ?\s)) (rest n))
            (dotimes (i width)
              (aset label (- width i 1) (aref chars (% rest base)))
              (setq rest (/ rest base)))
            (push label labels)))
        (nreverse labels)))))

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

(defun romacs-browser--hint-read (page labels)
  "Read hint keys until one of LABELS is typed whole, and return it, or
nil once cancelled.  The overlay in PAGE shows what was typed."
  (let ((typed "") (chosen nil) (done nil))
    (while (not done)
      (let ((step (romacs-browser--hint-step typed (read-key (format "Hint: %s" typed)) romacs-browser-hint-chars)))
        (cond ((eq step 'cancel) (setq done t))
              ((null step))
              ((null (romacs-browser--hint-matches labels step)))
              (t (setq typed step)
                 (romacs-browser--hint-call page "filter" typed)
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
               (ignore-errors (romacs-browser--hint-call page "remove")))))))

(defun romacs-browser-hint-act (page element action)
  "Do ACTION to ELEMENT of PAGE: `follow' clicks it, `focus' focuses it,
as the user's own act.  Returns `editable' when the page's focus is
then in a text field, nil when the element is gone, else t."
  (let ((result (romacs-browser--hint-invoke page t "act" (list (plist-get element :ref) (symbol-name action)))))
    (if (equal result "editable") 'editable result)))

(provide 'romacs-browser-hint)
;;; romacs-browser-hint.el ends here
