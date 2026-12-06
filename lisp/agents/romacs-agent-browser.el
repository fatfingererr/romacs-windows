;;; romacs-agent-browser.el --- The web browser for agents  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; MCP tools over the browser (lisp/browser), on the user's own profile:
;; an agent opens pages, reads one as its text and its interactive
;; elements, each a ref, acts on an element by its ref, and waits for
;; what the act loads.  A page is any the session's browser buffers show,
;; the user's tabs included, or one an agent opened.  An agent's page has
;; a hidden buffer of its own until it is shown, which makes it one of
;; the user's browser buffers; a hidden one left unused for
;; `romacs-agent-browser-idle-close' seconds closes.
;;
;; A load the session asks for (open, navigate, back) is awaited as the
;; browser awaits it (`romacs-browser-load-ended'); one an act starts (a
;; link, a form's Enter) is heard by the page's own navigation events
;; (`romacs-browser-arm-navigation'): the answer waits until the new
;; document is in and loaded, or, when the act starts none, for
;; `romacs-agent-browser--grace' seconds, for a page's script that
;; navigates a moment later.  Every wait is a deferred answer: the editor
;; runs meanwhile.

;;; Code:

(require 'cl-lib)
(require 'romacs-mcp)

(declare-function romacs-browser-open-page "romacs-browser" (url &optional buffer width height scale))
(declare-function romacs-browser-close-page "romacs-browser" (page))
(declare-function romacs-browser-navigate "romacs-browser" (page url))
(declare-function romacs-browser-load-ended "romacs-browser" (page))
(declare-function romacs-browser-call "romacs-browser" (page method &optional params timeout))
(declare-function romacs-browser-page-state "prims/browser.rs" (id))
(declare-function romacs-browser--go "prims/browser.rs" (id how))
(declare-function romacs-browser--call "prims/browser.rs" (id method params &optional timeout))
(declare-function romacs-browser-elements "romacs-browser-hint" (page group &optional whole))
(declare-function romacs-browser-page-text "romacs-browser-hint" (page offset limit))
(declare-function romacs-browser-hint-act "romacs-browser-hint" (page element action &optional value))
(declare-function romacs-browser-arm-navigation "romacs-browser-hint" (page))
(declare-function romacs-browser-navigation "romacs-browser-hint" (page world))
(declare-function romacs-browser-url-from-input "romacs-browser-url" (input))
(declare-function romacs-browser-mode "romacs-browser-mode" ())
(declare-function romacs-browser-view-attach "romacs-browser-view" (page))
(declare-function romacs-browser--on-own-event "romacs-browser-mode" (type plist))
(declare-function romacs-browser--sync-views "romacs-browser-view" (&rest _))
(defvar romacs-browser--buffers)
(defvar romacs-browser-page)

(defcustom romacs-agent-browser-idle-close 1800
  "Seconds a page an agent opened, and never showed, may go unused before
it closes."
  :type 'natnum :group 'romacs-browser)

(defconst romacs-agent-browser--load-seconds 30 "Seconds a tool waits for a load before it answers anyway.")
(defconst romacs-agent-browser--grace 0.3 "Seconds an act listens for a navigation it starts late.")
(defconst romacs-agent-browser--text-limit 6000 "Characters of a page's text one snapshot gives.")
(defconst romacs-agent-browser--element-limit 200 "Elements one snapshot gives.")
(defconst romacs-agent-browser--name-limit 100 "Characters of an element's name a snapshot gives.")
(defconst romacs-agent-browser--href-limit 200 "Characters of a link's URL a snapshot gives.")
(defconst romacs-agent-browser--actions '("click" "type" "press" "select") "What browser_act does.")
(defconst romacs-agent-browser--moves '("back" "forward" "reload") "Where browser_navigate goes but a URL.")

(defconst romacs-agent-browser--named-keys
  '((return "Enter" 13 "\r") (tab "Tab" 9 "\t") (escape "Escape" 27) (backspace "Backspace" 8)
    (delete "Delete" 46) (up "ArrowUp" 38) (down "ArrowDown" 40) (left "ArrowLeft" 37) (right "ArrowRight" 39)
    (home "Home" 36) (end "End" 35) (prior "PageUp" 33) (next "PageDown" 34) (insert "Insert" 45))
  "The keys a press names, by Emacs's name: the page's name of each, its
Windows key code, and the text it types.")

(defconst romacs-agent-browser--character-keys '((13 . return) (9 . tab) (27 . escape) (127 . backspace))
  "The characters Emacs writes for named keys: RET, TAB, ESC, DEL.")

(defvar romacs-agent-browser--opened (make-hash-table)
  "The pages agents opened and have not shown: page id to when last used.")

(defvar romacs-agent-browser--timer nil
  "The timer that closes agents' unused pages, while there are any.")

;;;; Checking (pure)

(defun romacs-agent-browser--arg (arguments name)
  "ARGUMENTS' NAME, JSON null as nil."
  (let ((value (gethash name arguments)))
    (unless (eq value :null) value)))

(defun romacs-agent-browser--check-act (action ref text)
  "Refuse an act ACTION on the element REF with TEXT that cannot be done."
  (unless (member action romacs-agent-browser--actions)
    (user-error "action is one of %s" (string-join romacs-agent-browser--actions ", ")))
  (unless (or ref (equal action "press")) (user-error "%s needs the ref of an element" action))
  (when (and (member action '("type" "press" "select")) (not text))
    (user-error "%s needs text: %s" action
                (pcase action ("type" "what to type") ("press" "the keys, as Emacs writes them (RET, TAB, <down>)")
                       (_ "the option's value or text")))))

(defun romacs-agent-browser--check-move (url go state)
  "Refuse a move to URL, or GO in history, which PAGE's STATE cannot make."
  (cond ((and url go) (user-error "Give url or go, not both"))
        ((and (not url) (not (member go romacs-agent-browser--moves)))
         (user-error "Give url, or go: %s" (string-join romacs-agent-browser--moves ", ")))
        ((and (equal go "back") (not (plist-get state :can-go-back))) (user-error "There is no page to go back to"))
        ((and (equal go "forward") (not (plist-get state :can-go-forward))) (user-error "There is no page to go forward to"))))

(defun romacs-agent-browser--keys (text)
  "The events of TEXT, keys as Emacs writes them, or a `user-error'."
  (let ((keys (condition-case nil (key-parse text) (error nil))))
    (if (and keys (> (length keys) 0)) (append keys nil) (user-error "Not keys as Emacs writes them: %s" text))))

(defun romacs-agent-browser--key-press (event)
  "EVENT, a key, as a page's key press: (KEY CODE TEXT MODIFIERS), KEY
the page's name of it, CODE its Windows key code, TEXT what it types or
nil, MODIFIERS DevTools' bits; or a `user-error' for a key pages lack."
  (let* ((event (alist-get event romacs-agent-browser--character-keys event))
         (modifiers (event-modifiers event))
         (base (or (event-basic-type event)
                   (intern (replace-regexp-in-string "\\`\\(?:[ACHMSs]-\\)+" "" (symbol-name event)))))
         (mask (apply #'logior 0 (mapcar (lambda (modifier) (pcase modifier ('meta 1) ('control 2) ('super 4) ('shift 8) (_ 0)))
                                         modifiers)))
         (plain (zerop (logand mask 7)))
         (named (assq base romacs-agent-browser--named-keys)))
    (cond (named (list (nth 1 named) (nth 2 named) (and plain (nth 3 named)) mask))
          ((characterp base)
           (let ((char (if (memq 'shift modifiers) (upcase base) base)))
             (list (string char) (cond ((<= ?a (downcase char) ?z) (upcase char)) ((<= ?0 char ?9) char) (t 0))
                   (and plain (string char)) mask)))
          (t (user-error "Pages have no key %s" (single-key-description event))))))

;;;; Shaping (pure)

(defun romacs-agent-browser--element (element)
  "ELEMENT, as `romacs-browser-elements' gives it, as an object: its ref,
role and name, and what it has of a link, a value, options, a check."
  (let ((object (romacs-mcp--object "ref" (plist-get element :ref) "role" (plist-get element :role)
                                    "name" (truncate-string-to-width (or (plist-get element :name) "")
                                                                     romacs-agent-browser--name-limit nil nil "…"))))
    (when-let* ((href (plist-get element :href)))
      (puthash "href" (truncate-string-to-width href romacs-agent-browser--href-limit nil nil "…") object))
    (dolist (key '(:value :options))
      (when-let* ((value (plist-get element key)))
        (puthash (substring (symbol-name key) 1) value object)))
    (when (plist-member element :checked)
      (puthash "checked" (if (plist-get element :checked) t :false) object))
    object))

(defun romacs-agent-browser--snapshot-object (head elements from text offset)
  "HEAD with the page's ELEMENTS from the FROMth on, and its TEXT,
\(STRING . LENGTH), from OFFSET."
  (let* ((shown (take romacs-agent-browser--element-limit (nthcdr from elements)))
         (past (+ from (length shown)))
         (end (+ offset (length (car text)))))
    (puthash "elements" (vconcat (mapcar #'romacs-agent-browser--element shown)) head)
    (puthash "next_from" (if (< past (length elements)) past :null) head)
    (puthash "text" (car text) head)
    (puthash "offset" offset head)
    (puthash "next" (if (< end (cdr text)) end :null) head)
    head))

(defun romacs-agent-browser--head-object (page state document note)
  "PAGE's head: its URL and title as DOCUMENT, [URL TITLE] or nil, says
them, else as its STATE does, whether it loads, and NOTE when there is
one, or why a dead page is."
  (let ((head (romacs-mcp--object "page" page
                                  "url" (if document (aref document 0) (plist-get state :url))
                                  "title" (if document (aref document 1) (plist-get state :title))
                                  "loading" (if (plist-get state :loading) t :false)))
        (note (if (plist-get state :dead)
                  "The page is dead: its browser could not start, or it crashed (browser_pages; open it again)"
                note)))
    (when note (puthash "note" note head))
    head))

(defun romacs-agent-browser--settled-p (navigation loading graced)
  "Whether the load an act started is over: NAVIGATION is what its page
heard since (`romacs-browser-navigation'), LOADING whether the page
loads, GRACED whether the time to hear a late navigation is past."
  (pcase navigation
    ('gone (not loading))
    ('cross nil)
    (_ (and graced (not loading)))))

(defun romacs-agent-browser--idle (opened now limit)
  "The pages of OPENED, an alist (PAGE . LAST-USED), unused for LIMIT
seconds at NOW."
  (cl-loop for (page . used) in opened when (>= (- now used) limit) collect page))

;;;; Pages and buffers

(defun romacs-agent-browser--buffer (page)
  "The live buffer that owns PAGE, or nil."
  (let ((buffer (gethash page romacs-browser--buffers)))
    (and (buffer-live-p buffer) buffer)))

(defun romacs-agent-browser--seen ()
  "The pages the windows show, the selected window's first."
  (delete-dups
   (cl-loop for window in (cons (selected-window)
                                (cl-mapcan (lambda (frame) (window-list frame 'no-minibuffer)) (visible-frame-list)))
            for page = (buffer-local-value 'romacs-browser-page (window-buffer window))
            when (and page (romacs-agent-browser--buffer page)) collect page)))

(defun romacs-agent-browser--page (arguments)
  "The page ARGUMENTS name, or the one the user looks at."
  (require 'romacs-browser-hint)
  (let ((page (romacs-agent-browser--arg arguments "page")))
    (cond ((null page) (or (car (romacs-agent-browser--seen))
                           (user-error "The user is looking at no web page; give a page (browser_pages lists them)")))
          ((romacs-agent-browser--buffer page)
           (when (gethash page romacs-agent-browser--opened) (puthash page (float-time) romacs-agent-browser--opened))
           page)
          (t (user-error "No page %s; browser_pages lists them" page)))))

(defun romacs-agent-browser--keep (page)
  "Keep PAGE as an agent's, closed once unused for a while."
  (puthash page (float-time) romacs-agent-browser--opened)
  (unless (timerp romacs-agent-browser--timer)
    (setq romacs-agent-browser--timer (run-with-timer 60 60 #'romacs-agent-browser--reap))))

(defun romacs-agent-browser--reap ()
  "Close the agents' pages unused for `romacs-agent-browser-idle-close' seconds."
  (let ((opened nil))
    (maphash (lambda (page used) (push (cons page used) opened)) romacs-agent-browser--opened)
    (dolist (page (append (romacs-agent-browser--idle opened (float-time) romacs-agent-browser-idle-close)
                          (cl-remove-if #'romacs-agent-browser--buffer (mapcar #'car opened))))
      (remhash page romacs-agent-browser--opened)
      (when-let* ((buffer (romacs-agent-browser--buffer page))) (kill-buffer buffer))))
  (when (zerop (hash-table-count romacs-agent-browser--opened))
    (cancel-timer romacs-agent-browser--timer)
    (setq romacs-agent-browser--timer nil)))

(defun romacs-agent-browser--show (page)
  "Make PAGE's buffer a browser buffer and show it beside what the user is in."
  (require 'romacs-browser-mode)
  (let ((buffer (romacs-agent-browser--buffer page)))
    (with-current-buffer buffer
      (unless (derived-mode-p 'romacs-browser-mode)
        (romacs-browser-mode)
        (romacs-browser-view-attach page)
        (romacs-browser--on-own-event 'state (romacs-browser-page-state page))))
    (remhash page romacs-agent-browser--opened)
    (unless (get-buffer-window buffer 'visible)
      (save-selected-window
        (display-buffer buffer '((display-buffer-reuse-window display-buffer-use-some-window display-buffer-pop-up-window)
                                 (inhibit-same-window . t)))))
    (romacs-browser--sync-views)))

;;;; Waiting

(defun romacs-agent-browser--head (page &optional note)
  "PAGE's head, its URL and title as its document says them, with NOTE.
A document that cannot answer (a question it asks the user holds it)
gives the state's, and why as the note."
  (let ((document (condition-case err
                      (plist-get (plist-get (romacs-browser-call page "Runtime.evaluate"
                                                                 '(:expression "[location.href, document.title]"
                                                                   :returnByValue t)
                                                                 2)
                                            :result)
                                 :value)
                    (error (setq note (or note (error-message-string err))) nil))))
    (romacs-agent-browser--head-object page (romacs-browser-page-state page) document note)))

(defun romacs-agent-browser--wait (page ended)
  "A deferred answer: PAGE's head once ENDED, a function, says its load
ended, the page died, or `romacs-agent-browser--load-seconds' passed."
  (let ((until (+ (float-time) romacs-agent-browser--load-seconds)))
    (romacs-mcp-defer
     (lambda ()
       (when (or (plist-get (romacs-browser-page-state page) :dead)
                 (condition-case nil (funcall ended) (error t))
                 (>= (float-time) until))
         (list (romacs-agent-browser--head page)))))))

(defun romacs-agent-browser--wait-load (page)
  "A deferred answer: PAGE's head once the load the session asked for ended."
  (romacs-agent-browser--wait page (lambda () (romacs-browser-load-ended page))))

(defun romacs-agent-browser--wait-act (page world)
  "A deferred answer: PAGE's head once the load an act started in the
document whose hint world is WORLD ended, or none started."
  (let ((graced (+ (float-time) romacs-agent-browser--grace)))
    (romacs-agent-browser--wait
     page (lambda () (romacs-agent-browser--settled-p (romacs-browser-navigation page world)
                                                      (plist-get (romacs-browser-page-state page) :loading)
                                                      (>= (float-time) graced))))))

;;;; The tools' work

(defun romacs-agent-browser--open (arguments)
  "Open the page ARGUMENTS name, in a hidden buffer unless shown."
  (require 'romacs-browser-hint)
  (require 'romacs-browser-url)
  (let* ((url (romacs-browser-url-from-input (romacs-agent-browser--arg arguments "url")))
         (buffer (generate-new-buffer " *agent web*"))
         (page (romacs-browser-open-page url buffer)))
    (with-current-buffer buffer
      (add-hook 'kill-buffer-hook (lambda () (ignore-errors (romacs-browser-close-page page))) nil t))
    (romacs-agent-browser--keep page)
    (when (eq (romacs-agent-browser--arg arguments "show") t) (romacs-agent-browser--show page))
    (romacs-agent-browser--wait-load page)))

(defun romacs-agent-browser--pages (_arguments)
  "The pages there are: the user's browser buffers' and agents'."
  (require 'romacs-browser)
  (let ((seen (romacs-agent-browser--seen)) (pages nil))
    (maphash (lambda (page buffer) (when (buffer-live-p buffer) (push page pages))) romacs-browser--buffers)
    (romacs-mcp--object
     "pages" (vconcat (cl-loop for page in (sort pages #'<)
                               for state = (romacs-browser-page-state page)
                               collect (romacs-mcp--object
                                        "page" page "url" (plist-get state :url) "title" (plist-get state :title)
                                        "shown" (if (memq page seen) t :false)
                                        "hidden" (if (gethash page romacs-agent-browser--opened) t :false)
                                        "dead" (if (plist-get state :dead) t :false)))))))

(defun romacs-agent-browser--snapshot (arguments)
  "The page ARGUMENTS name: its head, its elements and its text."
  (let* ((page (romacs-agent-browser--page arguments))
         (offset (max 0 (or (romacs-agent-browser--arg arguments "offset") 0)))
         (from (max 0 (or (romacs-agent-browser--arg arguments "from") 0))))
    (with-current-buffer (romacs-agent-browser--buffer page)
      (let ((elements (romacs-browser-elements page 'all t))
            (text (romacs-browser-page-text page offset romacs-agent-browser--text-limit)))
        (romacs-agent-browser--snapshot-object (romacs-agent-browser--head page) elements from text offset)))))

(defun romacs-agent-browser--element-act (page ref action &optional value)
  "Do ACTION to PAGE's element REF with VALUE, refusing what cannot be done."
  (pcase (romacs-browser-hint-act page (list :ref ref) action value)
    ('nil (user-error "Element %s is gone: take a new browser_snapshot" ref))
    ('not-select (user-error "Element %s is no list of options" ref))
    ('no-option (user-error "Element %s has no option %s" ref value))
    (result result)))

(defun romacs-agent-browser--perform (page action ref text)
  "Do ACTION to PAGE's element REF, with TEXT."
  (pcase action
    ("click" (romacs-agent-browser--element-act page ref 'follow))
    ("type" (romacs-agent-browser--element-act page ref 'fill)
     (romacs-browser-call page "Input.insertText" (list :text text) 5))
    ("press" (let ((presses (mapcar #'romacs-agent-browser--key-press (romacs-agent-browser--keys text))))
               (when ref (romacs-agent-browser--element-act page ref 'focus))
               (mapc (lambda (press) (romacs-agent-browser--press page press)) presses)))
    ("select" (romacs-agent-browser--element-act page ref 'select text))))

(defun romacs-agent-browser--press (page press)
  "Press PRESS, as `romacs-agent-browser--key-press' gives it, on PAGE.
Through DevTools, as the browser's own keys are not: a page the session
hides holds those until it paints."
  (pcase-let ((`(,key ,code ,text ,modifiers) press))
    (romacs-browser-call page "Input.dispatchKeyEvent"
                         (append (list :type (if text "keyDown" "rawKeyDown") :key key
                                       :windowsVirtualKeyCode code :modifiers modifiers)
                                 (and text (list :text text :unmodifiedText text)))
                         5)
    (romacs-browser-call page "Input.dispatchKeyEvent"
                         (list :type "keyUp" :key key :windowsVirtualKeyCode code :modifiers modifiers) 5)))

(defun romacs-agent-browser--act (arguments)
  "Do the act ARGUMENTS name, and answer once what it loads is in."
  (let* ((page (romacs-agent-browser--page arguments))
         (action (romacs-agent-browser--arg arguments "action"))
         (ref (romacs-agent-browser--arg arguments "ref"))
         (text (romacs-agent-browser--arg arguments "text")))
    (romacs-agent-browser--check-act action ref text)
    (with-current-buffer (romacs-agent-browser--buffer page)
      (let ((world (romacs-browser-arm-navigation page)))
        (romacs-agent-browser--perform page action ref text)
        (romacs-agent-browser--wait-act page world)))))

(defun romacs-agent-browser--navigate (arguments)
  "Load the URL ARGUMENTS name, or go back, forward or reload."
  (require 'romacs-browser-url)
  (let ((page (romacs-agent-browser--page arguments))
        (url (romacs-agent-browser--arg arguments "url"))
        (go (romacs-agent-browser--arg arguments "go")))
    (romacs-agent-browser--check-move url go (romacs-browser-page-state page))
    (if url
        (romacs-browser-navigate page (romacs-browser-url-from-input url))
      (romacs-browser--go page (intern go)))
    (romacs-agent-browser--wait-load page)))

(defun romacs-agent-browser--show-tool (arguments)
  "Show the page ARGUMENTS name to the user."
  (let ((page (romacs-agent-browser--page arguments)))
    (romacs-agent-browser--show page)
    (romacs-agent-browser--head page)))

(defun romacs-agent-browser--screenshot (arguments)
  "A PNG of what the page ARGUMENTS name shows: its file."
  (let* ((page (romacs-agent-browser--page arguments))
         (shot (romacs-browser-call page "Page.captureScreenshot" '(:format "png") 10))
         (file (make-temp-file "romacs-web-" nil ".png")))
    (let ((coding-system-for-write 'binary))
      (write-region (base64-decode-string (plist-get shot :data)) nil file nil 'silent))
    (romacs-mcp--object "page" page "path" file)))

(defun romacs-agent-browser--call (page method params timeout)
  "Call the DevTools METHOD on PAGE with PARAMS, an object, and return its
result as one, waiting TIMEOUT seconds at most."
  (json-parse-string (romacs-browser--call page method (json-serialize params) timeout)
                     :object-type 'hash-table :null-object :null :false-object :false))

(defun romacs-agent-browser--eval (arguments)
  "The value of the page's script ARGUMENTS give."
  (let* ((page (romacs-agent-browser--page arguments))
         (reply (romacs-agent-browser--call
                 page "Runtime.evaluate"
                 (romacs-mcp--object "expression" (romacs-agent-browser--arg arguments "expression")
                                     "returnByValue" t "awaitPromise" t "userGesture" t)
                 10))
         (thrown (gethash "exceptionDetails" reply)))
    (when thrown
      (user-error "The script threw: %s" (let ((exception (gethash "exception" thrown)))
                                           (or (and (hash-table-p exception) (gethash "description" exception))
                                               (gethash "text" thrown)))))
    (romacs-mcp--object "value" (gethash "value" (gethash "result" reply) :null))))

(defun romacs-agent-browser--cdp (arguments)
  "The result of the DevTools call ARGUMENTS give."
  (let ((page (romacs-agent-browser--page arguments)))
    (romacs-agent-browser--call page (romacs-agent-browser--arg arguments "method")
                                (or (romacs-agent-browser--arg arguments "params") (romacs-mcp--object))
                                10)))

(defun romacs-agent-browser--close (arguments)
  "Close the page ARGUMENTS name, and its buffer."
  (let ((page (romacs-agent-browser--page arguments)))
    (remhash page romacs-agent-browser--opened)
    (kill-buffer (romacs-agent-browser--buffer page))
    (romacs-mcp--object "page" page "closed" t)))

;;;; The tools

(defmacro romacs-agent-browser--tool (name description properties required function &rest annotations)
  "Register browser tool NAME, which FUNCTION answers."
  (declare (indent 1))
  `(romacs-mcp-register-tool
    ,name ,description
    (romacs-mcp--schema (append '(("instance" . "string")) ,properties) ,required)
    (lambda (arguments) (romacs-mcp--instance arguments) (,function arguments))
    ,@annotations))

(defconst romacs-agent-browser--which
  "page: its id (browser_pages); none: the page the user looks at."
  "How a tool's description says which page it acts on.")

(romacs-agent-browser--tool "browser_open"
  "Open a web page in the user's browser, logged in as the user is, and answer its page id, url and title once \
it loaded. url: a URL, a host, or words to search. Hidden unless show is true, which shows it beside what the user \
does without taking their focus, for them to watch or take over (a captcha, a login)."
  '(("url" . "string") ("show" . "boolean")) '("url") romacs-agent-browser--open)

(romacs-agent-browser--tool "browser_pages"
  "The web pages there are: the user's browser buffers and agents' pages, each with its id, url, title, whether \
a window shows it and whether it is an agent's hidden page."
  nil nil romacs-agent-browser--pages (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-browser--tool "browser_snapshot"
  (concat "A page as an agent reads it: url, title, the interactive elements of the whole document (links, \
buttons, fields with their values, lists with their options), each with the ref browser_act takes, from the \
from-th on (next_from: where the rest start), and the text it shows, from offset (next: where the rest starts); \
null at the end. Refs last until the next snapshot or a new document. " romacs-agent-browser--which)
  '(("page" . "integer") ("offset" . "integer") ("from" . "integer")) nil romacs-agent-browser--snapshot
  (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-browser--tool "browser_act"
  (concat "Act on an element of a page by its snapshot ref, as the user would, and answer the page's url and \
title once what the act loads is in. action: click; type (replaces the field's text with text); press (text is \
keys as Emacs writes them, RET, TAB, <down>, C-a, sent to the element ref focuses, else to the page); select \
(chooses the list's option whose value or text is text). " romacs-agent-browser--which)
  '(("page" . "integer") ("ref" . "integer") ("action" . "string") ("text" . "string")) '("action")
  romacs-agent-browser--act)

(romacs-agent-browser--tool "browser_navigate"
  (concat "Load url in a page, or go back, forward or reload, and answer its url and title once loaded. "
          romacs-agent-browser--which)
  '(("page" . "integer") ("url" . "string") ("go" . "string")) nil romacs-agent-browser--navigate)

(romacs-agent-browser--tool "browser_show"
  (concat "Show a page to the user beside what they do, without taking their focus: for them to watch, or to \
take over (a captcha, a login). Once shown it is theirs, as any browser buffer. " romacs-agent-browser--which)
  '(("page" . "integer")) nil romacs-agent-browser--show-tool)

(romacs-agent-browser--tool "browser_screenshot"
  (concat "Make a PNG of what a page shows and answer its path, for you to look at. " romacs-agent-browser--which)
  '(("page" . "integer")) nil romacs-agent-browser--screenshot (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-browser--tool "browser_eval"
  (concat "The JSON value of a JavaScript expression in a page, a promise's once it settles. "
          romacs-agent-browser--which)
  '(("page" . "integer") ("expression" . "string")) '("expression") romacs-agent-browser--eval)

(romacs-agent-browser--tool "browser_cdp"
  (concat "Call a Chrome DevTools Protocol method on a page with params, and answer its result. "
          romacs-agent-browser--which)
  '(("page" . "integer") ("method" . "string") ("params" . "object")) '("method") romacs-agent-browser--cdp)

(romacs-agent-browser--tool "browser_close"
  "Close a page, and its buffer."
  '(("page" . "integer")) '("page") romacs-agent-browser--close)

(provide 'romacs-agent-browser)
;;; romacs-agent-browser.el ends here
