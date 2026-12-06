;;; romacs-agent-browser.el --- The web browser for agents  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; MCP tools over the browser (lisp/browser), on the user's own profile,
;; logged in as the user is: no profile of the agents' own, no sandbox.
;; An agent opens pages, reads one as its text and its interactive
;; elements, each a ref, acts on an element by its ref, and gets the page
;; once what the act loads is in.  A page is any the session's browser
;; buffers show, the user's tabs included, or one an agent opened.  An
;; agent's page has a hidden buffer of its own, as has a page it opens
;; (a popup, a new tab), until it is shown, which makes it one of the
;; user's browser buffers; a hidden one left unused for
;; `romacs-agent-browser-idle-close' seconds closes.
;;
;; Waits are deferred answers, woken by the page's events
;; (`romacs-browser-page-functions'): the editor runs meanwhile, and
;; nothing asks the page anything until the answer.  A load the session
;; asked for (open, navigate, back) ends as the browser counts its loads
;; (`romacs-browser-load-ended').  A load an act starts is the page's own:
;; a click says whether it started one, and its answer waits for that
;; load's events; a key press cannot say, so its answer waits
;; `romacs-agent-browser--press-start' seconds for a load to start.

;;; Code:

(require 'cl-lib)
(require 'romacs-mcp)

(declare-function romacs-browser-open-page "romacs-browser" (url &optional buffer width height scale))
(declare-function romacs-browser-own-page "romacs-browser" (page buffer))
(declare-function romacs-browser-close-page "romacs-browser" (page))
(declare-function romacs-browser-navigate "romacs-browser" (page url))
(declare-function romacs-browser-load-ended "romacs-browser" (page))
(declare-function romacs-browser-call "romacs-browser" (page method &optional params timeout))
(declare-function romacs-browser-asking-error-p "romacs-browser" (err))
(declare-function romacs-browser-page-state "prims/browser.rs" (id))
(declare-function romacs-browser--go "prims/browser.rs" (id how))
(declare-function romacs-browser--call "prims/browser.rs" (id method params &optional timeout))
(declare-function romacs-browser--hidden "prims/browser.rs" (id flag))
(declare-function romacs-browser-snapshot "romacs-browser-hint" (page from budget offset text-limit))
(declare-function romacs-browser-hint-act "romacs-browser-hint" (page element action &optional value))
(declare-function romacs-browser-hint-world-gone-p "romacs-browser-hint" (err))
(declare-function romacs-browser-url-from-input "romacs-browser-url" (input))
(declare-function romacs-browser-mode "romacs-browser-mode" ())
(declare-function romacs-browser-view-attach "romacs-browser-view" (page))
(declare-function romacs-browser--on-own-event "romacs-browser-mode" (type plist))
(declare-function romacs-browser--sync-views "romacs-browser-view" (&rest _))
(defvar romacs-browser--buffers)
(defvar romacs-browser-page)
(defvar romacs-browser--hint-context)

(defcustom romacs-agent-browser-idle-close 1800
  "Seconds a page an agent opened, and never showed, may go unused before
it closes."
  :type 'natnum :group 'romacs-browser)

(defconst romacs-agent-browser--load-seconds 30 "Seconds a tool waits for a load before it answers anyway.")
(defconst romacs-agent-browser--click-start 2 "Seconds a click's load has to start, once the click said it would.")
(defconst romacs-agent-browser--press-start 0.2 "Seconds a key press's answer waits for a load to start.")
(defconst romacs-agent-browser--text-limit 6000 "Characters of a page's text one snapshot gives.")
(defconst romacs-agent-browser--element-budget 24000 "Bytes of elements one snapshot gives at most.")
(defconst romacs-agent-browser--actions '("click" "type" "press" "select") "What browser_act does.")
(defconst romacs-agent-browser--moves '("back" "forward" "reload") "Where browser_navigate goes but a URL.")

(defconst romacs-agent-browser--named-keys
  '((return "Enter" 13 "\r") (tab "Tab" 9 "\t") (backtab "Tab" 9 "\t") (escape "Escape" 27)
    (backspace "Backspace" 8) (delete "Delete" 46) (deletechar "Delete" 46) (insert "Insert" 45)
    (prior "PageUp" 33) (next "PageDown" 34) (end "End" 35) (home "Home" 36)
    (left "ArrowLeft" 37) (up "ArrowUp" 38) (right "ArrowRight" 39) (down "ArrowDown" 40))
  "The keys a press names, by Emacs's name: the page's name of each, its
Windows key code and the text it types, as browser_keys.rs has them.")

(defconst romacs-agent-browser--character-keys '((9 . tab) (13 . return) (27 . escape) (127 . backspace))
  "The characters Emacs reads for named keys: TAB, RET, ESC, DEL.")

(defconst romacs-agent-browser--punctuation
  '((?\; ?: #xBA) (?= ?+ #xBB) (?, ?< #xBC) (?- ?_ #xBD) (?. ?> #xBE) (?/ ?? #xBF) (?` ?~ #xC0)
    (?\[ ?{ #xDB) (?\\ ?| #xDC) (?\] ?} #xDD) (?' ?\" #xDE))
  "The US layout's punctuation keys: the plain character, the shifted
one, the key code.")

(defvar romacs-agent-browser--opened (make-hash-table)
  "The pages agents opened and have not shown: page id to (BUFFER . LAST-USED).")

(defvar romacs-agent-browser--timer nil
  "The timer that closes agents' unused pages, while there are any.")

(defvar romacs-agent-browser--watches nil
  "The waits on pages' events: each (PAGE . WATCH), WATCH a plist the
events update (`romacs-agent-browser--heard').")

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
  "Refuse a move to URL, or GO in history, which a page's STATE cannot make."
  (cond ((and url go) (user-error "Give url or go, not both"))
        ((and (not url) (not (member go romacs-agent-browser--moves)))
         (user-error "Give url, or go: %s" (string-join romacs-agent-browser--moves ", ")))
        ((and (equal go "back") (not (plist-get state :can-go-back))) (user-error "There is no page to go back to"))
        ((and (equal go "forward") (not (plist-get state :can-go-forward))) (user-error "There is no page to go forward to"))))

(defun romacs-agent-browser--keys (text)
  "The events of TEXT, keys as Emacs writes them, or a `user-error'."
  (let ((keys (condition-case nil (key-parse text) (error nil))))
    (if (and keys (> (length keys) 0)) (append keys nil) (user-error "Not keys as Emacs writes them: %s" text))))

(defun romacs-agent-browser--character-code (char)
  "The Windows key code of the US-layout key that types CHAR, and whether
it takes Shift: (CODE . SHIFTED); 0 for a character no key types."
  (let ((punctuation (cl-find-if (lambda (entry) (memq char (take 2 entry))) romacs-agent-browser--punctuation))
        (digit (cl-position char ")!@#$%^&*(")))
    (cond ((<= ?a char ?z) (cons (- char 32) nil))
          ((or (<= ?A char ?Z) (<= ?0 char ?9) (= char ?\s)) (cons char (<= ?A char ?Z)))
          (digit (cons (+ ?0 digit) t))
          (punctuation (cons (nth 2 punctuation) (eq char (nth 1 punctuation))))
          (t (cons 0 nil)))))

(defun romacs-agent-browser--event-parts (event)
  "EVENT as (BASE . MODIFIERS): BASE a character or a key's name, a
control character its letter with `control'."
  (if (integerp event)
      (let ((char (logand event #x3fffff))
            (modifiers (cl-loop for (bit . modifier) in '((#x8000000 . meta) (#x4000000 . control) (#x2000000 . shift)
                                                         (#x1000000 . hyper) (#x800000 . super) (#x400000 . alt))
                                when (/= 0 (logand event bit)) collect modifier)))
        (cond ((alist-get char romacs-agent-browser--character-keys)
               (cons (alist-get char romacs-agent-browser--character-keys) modifiers))
              ((= char 0) (cons ?\s (cons 'control modifiers)))
              ((<= 1 char 26) (cons (+ char 96) (cons 'control modifiers)))
              ((<= 28 char 31) (cons (+ char 64) (cons 'control modifiers)))
              (t (cons char modifiers))))
    (cons (or (event-basic-type event)
              (intern (replace-regexp-in-string "\\`\\(?:[ACHMSs]-\\)+" "" (symbol-name event))))
          (event-modifiers event))))

(defun romacs-agent-browser--key-press (event)
  "EVENT, a key, as a page's key press, as browser_keys.rs presses it:
\(KEY CODE TEXT MODIFIERS), KEY the page's name of it, CODE its Windows
key code, TEXT what it types or nil, MODIFIERS DevTools' bits (1 Alt for
Meta, 2 Control, 8 Shift); or a `user-error' for a key pages lack."
  (pcase-let* ((`(,base . ,modifiers) (romacs-agent-browser--event-parts event))
               (function-key (and (symbolp base) (string-match "\\`f\\([0-9]+\\)\\'" (symbol-name base))
                                  (string-to-number (match-string 1 (symbol-name base)))))
               (named (and (symbolp base) (assq base romacs-agent-browser--named-keys)))
               (types (not (or (memq 'control modifiers) (memq 'meta modifiers)))))
    (when (cl-intersection modifiers '(super hyper alt))
      (user-error "Pages have no key %s: it stays Romacs's" (single-key-description event)))
    (let ((shift (or (memq 'shift modifiers) (eq base 'backtab))))
      (cl-flet ((bits (shifted) (logior (if (memq 'meta modifiers) 1 0) (if (memq 'control modifiers) 2 0)
                                        (if (or shift shifted) 8 0))))
        (cond (named (list (nth 1 named) (nth 2 named) (and types (nth 3 named)) (bits nil)))
              ((and function-key (<= 1 function-key 24))
               (list (format "F%d" function-key) (+ #x6F function-key) nil (bits nil)))
              ((characterp base)
               (let* ((char (if (and shift (<= ?a base ?z)) (upcase base) base))
                      (code (romacs-agent-browser--character-code char)))
                 (list (string char) (car code) (and types (string char)) (bits (cdr code)))))
              (t (user-error "Pages have no key %s" (single-key-description event))))))))

;;;; Shaping (pure)

(defun romacs-agent-browser--element (element)
  "ELEMENT, as `romacs-browser-snapshot' gives it, as an object."
  (let ((object (romacs-mcp--object "ref" (plist-get element :ref) "role" (plist-get element :role)
                                    "name" (plist-get element :name))))
    (dolist (key '(:href :value :options))
      (when-let* ((value (plist-get element key)))
        (puthash (substring (symbol-name key) 1) value object)))
    (when (plist-member element :checked)
      (puthash "checked" (if (plist-get element :checked) t :false) object))
    object))

(defun romacs-agent-browser--snapshot-object (page state snapshot offset)
  "PAGE's SNAPSHOT (`romacs-browser-snapshot''s) of its text from OFFSET
as an object, whether it loads as its STATE says."
  (let ((end (+ offset (length (plist-get snapshot :text)))))
    (romacs-mcp--object
     "page" page "url" (plist-get snapshot :url) "title" (plist-get snapshot :title)
     "loading" (if (plist-get state :loading) t :false)
     "elements" (vconcat (mapcar #'romacs-agent-browser--element (plist-get snapshot :elements)))
     "next_from" (or (plist-get snapshot :next) :null)
     "text" (plist-get snapshot :text) "offset" offset
     "next" (if (< end (plist-get snapshot :textLength)) end :null))))

(defun romacs-agent-browser--head-object (page state document note)
  "PAGE's head: its URL and title as DOCUMENT, [URL TITLE] or nil, says
them, else as its STATE does, whether it loads, and NOTE when there is
one, or why a dead page is."
  (let ((head (romacs-mcp--object "page" page
                                  "url" (if document (aref document 0) (plist-get state :url))
                                  "title" (if document (aref document 1) (plist-get state :title))
                                  "loading" (if (plist-get state :loading) t :false)))
        (note (if (plist-get state :dead)
                  "The page is dead: its browser could not start, or it crashed (open it again)"
                note)))
    (when note (puthash "note" note head))
    head))

(defun romacs-agent-browser--heard (watch type plist)
  "WATCH after its page's event TYPE with PLIST: :started once it loads,
:loaded once a load ended, :gone the event that ended the page, :asked
what it asks the user."
  (pcase type
    ('state (if (plist-get plist :loading)
                (plist-put watch :started t)
              (if (plist-get watch :started) (plist-put watch :loaded t) watch)))
    ((or 'load-finished 'load-failed) (plist-put (plist-put watch :started t) :loaded t))
    ((or 'crashed 'dead 'closed 'start-failed) (plist-put watch :gone type))
    ('prompt (plist-put watch :asked (or (plist-get plist :message) (format "%s" (plist-get plist :type)))))
    (_ watch)))

(defun romacs-agent-browser--verdict (watch now ended)
  "What a wait does with WATCH at NOW: `done', `late' (answer though it
loads), `extend' (wait for the load that started) or `wait'.  ENDED says
the browser counts the session's load ended (a `session' wait's)."
  (cond ((or (plist-get watch :gone) (plist-get watch :asked)) 'done)
        ((eq (plist-get watch :kind) 'session)
         (cond ((and (plist-get watch :loaded) ended) 'done)
               ((>= now (plist-get watch :until)) 'late)
               (t 'wait)))
        ((plist-get watch :loaded) 'done)
        ((not (plist-get watch :started)) (if (>= now (plist-get watch :until-start)) 'done 'wait))
        ((>= now (plist-get watch :until)) 'late)
        (t 'extend)))

(defun romacs-agent-browser--note (watch verdict)
  "What the answer to WATCH, ending as VERDICT, says besides the page."
  (cond ((plist-get watch :asked) (format "The page asks the user, who answers in Romacs: %s" (plist-get watch :asked)))
        ((eq (plist-get watch :gone) 'closed) "The page closed")
        ((eq verdict 'late) (format "Still loading after %d s" romacs-agent-browser--load-seconds))))

(defun romacs-agent-browser--act-start (action result)
  "How long the answer to ACTION, which did RESULT, waits for a load to
start: nil for none."
  (pcase action
    ("click" (and (eq result 'loads) romacs-agent-browser--click-start))
    ("press" romacs-agent-browser--press-start)))

(defun romacs-agent-browser--idle (opened now limit)
  "The pages of OPENED, an alist (PAGE . LAST-USED), unused for LIMIT
seconds at NOW."
  (cl-loop for (page . used) in opened when (>= (- now used) limit) collect page))

;;;; Pages and buffers

(defun romacs-agent-browser--state (page)
  "PAGE's state, or nil once the browser forgot it."
  (ignore-errors (romacs-browser-page-state page)))

(defun romacs-agent-browser--buffer (page)
  "The live buffer that owns PAGE, or nil."
  (let ((buffer (gethash page romacs-browser--buffers)))
    (and (buffer-live-p buffer) buffer)))

(defun romacs-agent-browser--seen ()
  "The pages the windows show, the one the user works in first."
  (let ((selected (if (minibuffer-window-active-p (selected-window)) (minibuffer-selected-window) (selected-window))))
    (delete-dups
     (cl-loop for window in (cons selected (cl-mapcan (lambda (frame) (window-list frame 'no-minibuffer))
                                                      (cons (selected-frame) (visible-frame-list))))
              for page = (and (window-live-p window) (buffer-local-value 'romacs-browser-page (window-buffer window)))
              when (and page (romacs-agent-browser--buffer page)) collect page))))

(defun romacs-agent-browser--page (arguments &optional dead)
  "The page ARGUMENTS name, or the one the user looks at; a dead one
only when DEAD."
  (require 'romacs-browser-hint)
  (let* ((named (romacs-agent-browser--arg arguments "page"))
         (page (or named (car (romacs-agent-browser--seen))
                   (user-error "The user is looking at no web page; give a page (browser_pages lists them)")))
         (state (and (romacs-agent-browser--buffer page) (romacs-agent-browser--state page))))
    (cond ((null state) (user-error "No page %s; browser_pages lists them" page))
          ((and (plist-get state :dead) (not dead))
           (user-error "Page %s is dead: its browser ended or it crashed; close it, or open it again" page)))
    (when-let* ((kept (gethash page romacs-agent-browser--opened))) (setcdr kept (float-time)))
    page))

(defun romacs-agent-browser--keep (page buffer)
  "Keep PAGE, owned by the hidden BUFFER, as an agent's: its buffer's end
closes it, and it closes once unused for a while."
  (with-current-buffer buffer
    (add-hook 'kill-buffer-hook (lambda () (ignore-errors (romacs-browser-close-page page))) nil t))
  (puthash page (cons buffer (float-time)) romacs-agent-browser--opened)
  (unless (timerp romacs-agent-browser--timer)
    (setq romacs-agent-browser--timer (run-with-timer 60 60 #'romacs-agent-browser--reap))))

(defun romacs-agent-browser--forget (page)
  "Forget the agent's page PAGE, and kill its hidden buffer."
  (when-let* ((kept (gethash page romacs-agent-browser--opened)))
    (remhash page romacs-agent-browser--opened)
    (when (buffer-live-p (car kept)) (kill-buffer (car kept)))))

(defun romacs-agent-browser--reap ()
  "Close the agents' pages unused for `romacs-agent-browser-idle-close'
seconds, and forget those whose buffer is gone."
  (let ((opened nil))
    (maphash (lambda (page kept) (push (cons page (if (buffer-live-p (car kept)) (cdr kept) 0)) opened))
             romacs-agent-browser--opened)
    (mapc #'romacs-agent-browser--forget
          (romacs-agent-browser--idle opened (float-time) romacs-agent-browser-idle-close)))
  (when (zerop (hash-table-count romacs-agent-browser--opened))
    (cancel-timer romacs-agent-browser--timer)
    (setq romacs-agent-browser--timer nil)))

(defun romacs-agent-browser--claim (opener plist)
  "Keep the page OPENER opened, PLIST's :popup-page, hidden as OPENER is
when OPENER is an agent's hidden page: its buffer, else nil."
  (let ((page (plist-get plist :popup-page)))
    (when (and (gethash opener romacs-agent-browser--opened) (romacs-agent-browser--state page))
      (let ((buffer (generate-new-buffer " *agent web*")))
        (romacs-browser-own-page page buffer)
        (romacs-agent-browser--keep page buffer)
        (romacs-browser--hidden page nil)
        buffer))))

(defun romacs-agent-browser--hear (page type plist)
  "Tell the waits on PAGE its event TYPE with PLIST; forget it once closed."
  (when (eq type 'closed) (romacs-agent-browser--forget page))
  (let ((woken nil))
    (dolist (watch romacs-agent-browser--watches)
      (when (eql (car watch) page)
        (setcdr watch (romacs-agent-browser--heard (cdr watch) type plist))
        (setq woken t)))
    (when woken (romacs-mcp-deferred-wake))))

(defun romacs-agent-browser--listen ()
  "Hear the pages' events, and keep the pages agents' pages open."
  (add-hook 'romacs-browser-page-functions #'romacs-agent-browser--hear)
  (add-hook 'romacs-browser-popup-claim-functions #'romacs-agent-browser--claim))

(defun romacs-agent-browser--show (page)
  "Make PAGE's buffer a browser buffer and show it beside what the user
is in; the refs of its last snapshot stay."
  (require 'romacs-browser-mode)
  (let ((buffer (romacs-agent-browser--buffer page)))
    (with-current-buffer buffer
      (unless (derived-mode-p 'romacs-browser-mode)
        (let ((world romacs-browser--hint-context))
          (rename-buffer (generate-new-buffer-name "*web*"))
          (romacs-browser-mode)
          (setq romacs-browser--hint-context world)
          (romacs-browser-view-attach page)
          (romacs-browser--on-own-event 'state (romacs-browser-page-state page)))))
    (remhash page romacs-agent-browser--opened)
    (unless (get-buffer-window buffer 'visible)
      (save-selected-window
        (display-buffer buffer '((display-buffer-reuse-window display-buffer-use-some-window display-buffer-pop-up-window)
                                 (inhibit-same-window . t)))))
    (romacs-browser--sync-views)))

;;;; Answers

(defun romacs-agent-browser--head (page &optional note)
  "PAGE's head, its URL and title as its document says them, with NOTE.
A page gone, dead, or held by a question it asks the user gives its
state's, and why as the note."
  (let ((state (romacs-agent-browser--state page)))
    (if (null state)
        (romacs-mcp--object "page" page "note" (or note "The page closed"))
      (let ((document (unless (plist-get state :dead)
                        (condition-case err
                            (plist-get (plist-get (romacs-browser-call page "Runtime.evaluate"
                                                                       '(:expression "[location.href, document.title]"
                                                                         :returnByValue t)
                                                                       2)
                                                  :result)
                                       :value)
                          (error (setq note (or note (if (romacs-agent-browser--state page)
                                                         (error-message-string err)
                                                       "The page closed")))
                                 nil)))))
        (romacs-agent-browser--head-object page state document note)))))

(defun romacs-agent-browser--watch (page kind start)
  "Wait on PAGE's events for a load: KIND `session' (one the session
asked for) or `act' (one an act starts, which has START seconds to)."
  (romacs-agent-browser--listen)
  (let* ((now (float-time))
         (watch (cons page (list :kind kind :until (+ now romacs-agent-browser--load-seconds)
                                 :until-start (+ now (or start romacs-agent-browser--load-seconds))))))
    (push watch romacs-agent-browser--watches)
    watch))

(defun romacs-agent-browser--answer (watch)
  "The answer to WATCH once its wait is over, else nil."
  (let* ((page (car watch))
         (verdict (romacs-agent-browser--verdict
                   (cdr watch) (float-time)
                   (and (eq (plist-get (cdr watch) :kind) 'session) (plist-get (cdr watch) :loaded)
                        (romacs-browser-load-ended page) t))))
    (pcase verdict
      ('wait nil)
      ('extend (romacs-mcp-deferred-retime (plist-get (cdr watch) :until)) nil)
      (_ (list (romacs-agent-browser--head page (romacs-agent-browser--note (cdr watch) verdict)))))))

(defun romacs-agent-browser--wait (watch)
  "A deferred answer: WATCH's page's head once its wait is over."
  (romacs-mcp-defer (lambda () (romacs-agent-browser--answer watch))
                    (plist-get (cdr watch) :until-start)
                    (lambda () (setq romacs-agent-browser--watches (delq watch romacs-agent-browser--watches)))))

;;;; The tools' work

(defun romacs-agent-browser--open (arguments)
  "Open the page ARGUMENTS name, in a hidden buffer unless shown."
  (require 'romacs-browser-hint)
  (require 'romacs-browser-url)
  (let* ((url (romacs-browser-url-from-input (romacs-agent-browser--arg arguments "url")))
         (buffer (generate-new-buffer " *agent web*"))
         (page (condition-case err (romacs-browser-open-page url buffer)
                 (error (kill-buffer buffer) (signal (car err) (cdr err))))))
    (romacs-agent-browser--keep page buffer)
    (prog1 (romacs-agent-browser--wait (romacs-agent-browser--watch page 'session nil))
      (when (eq (romacs-agent-browser--arg arguments "show") t) (romacs-agent-browser--show page)))))

(defun romacs-agent-browser--pages (_arguments)
  "The pages there are: the user's browser buffers' and agents'."
  (require 'romacs-browser)
  (let ((seen (romacs-agent-browser--seen)) (pages nil))
    (maphash (lambda (page buffer)
               (when-let* (((buffer-live-p buffer)) (state (romacs-agent-browser--state page)))
                 (push (cons page state) pages)))
             romacs-browser--buffers)
    (romacs-mcp--object
     "pages" (vconcat (cl-loop for (page . state) in (sort pages (lambda (a b) (< (car a) (car b))))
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
      (romacs-agent-browser--snapshot-object
       page (romacs-browser-page-state page)
       (romacs-browser-snapshot page from romacs-agent-browser--element-budget offset romacs-agent-browser--text-limit)
       offset))))

(defun romacs-agent-browser--element-act (page ref action &optional value)
  "Do ACTION to PAGE's element REF with VALUE, refusing what cannot be done."
  (pcase (condition-case err (romacs-browser-hint-act page (list :ref ref) action value)
           (error (if (romacs-browser-hint-world-gone-p err) nil (signal (car err) (cdr err)))))
    ('nil (user-error "Element %s is gone: take a new browser_snapshot" ref))
    ('not-select (user-error "Element %s is no list of options" ref))
    ('no-option (user-error "Element %s has no option %s" ref value))
    (result result)))

(defun romacs-agent-browser--press (page press)
  "Press PRESS, as `romacs-agent-browser--key-press' gives it, on PAGE.
Through DevTools, as the browser's own keys are not: a page the session
hides holds those until it is shown."
  (pcase-let ((`(,key ,code ,text ,modifiers) press))
    (romacs-browser-call page "Input.dispatchKeyEvent"
                         (append (list :type (if text "keyDown" "rawKeyDown") :key key
                                       :windowsVirtualKeyCode code :modifiers modifiers)
                                 (and text (list :text text :unmodifiedText text)))
                         5)
    (romacs-browser-call page "Input.dispatchKeyEvent"
                         (list :type "keyUp" :key key :windowsVirtualKeyCode code :modifiers modifiers) 5)))

(defun romacs-agent-browser--perform (page action ref text)
  "Do ACTION to PAGE's element REF, with TEXT, and return what it did."
  (pcase action
    ("click" (romacs-agent-browser--element-act page ref 'follow))
    ("type" (romacs-agent-browser--element-act page ref 'fill)
     (if (string-empty-p text)
         (romacs-agent-browser--press page (romacs-agent-browser--key-press 'backspace))
       (romacs-browser-call page "Input.insertText" (list :text text) 5)))
    ("press" (let ((presses (mapcar #'romacs-agent-browser--key-press (romacs-agent-browser--keys text))))
               (when ref (romacs-agent-browser--element-act page ref 'focus))
               (dolist (press presses) (romacs-agent-browser--press page press))))
    ("select" (romacs-agent-browser--element-act page ref 'select text))))

(defun romacs-agent-browser--act (arguments)
  "Do the act ARGUMENTS name, and answer once what it loads is in."
  (let* ((page (romacs-agent-browser--page arguments))
         (action (romacs-agent-browser--arg arguments "action"))
         (ref (romacs-agent-browser--arg arguments "ref"))
         (text (romacs-agent-browser--arg arguments "text")))
    (romacs-agent-browser--check-act action ref text)
    (with-current-buffer (romacs-agent-browser--buffer page)
      (let* ((asked nil)
             (result (condition-case err (romacs-agent-browser--perform page action ref text)
                       (error (unless (romacs-browser-asking-error-p err) (signal (car err) (cdr err)))
                              (setq asked "The act ran, and the page asks the user a question, which they answer in Romacs"))))
             (start (and (not asked) (romacs-agent-browser--act-start action result))))
        (if start
            (romacs-agent-browser--wait (romacs-agent-browser--watch page 'act start))
          (romacs-agent-browser--head page asked))))))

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
    (romacs-agent-browser--wait (romacs-agent-browser--watch page 'session nil))))

(defun romacs-agent-browser--show-tool (arguments)
  "Show the page ARGUMENTS name to the user."
  (let ((page (romacs-agent-browser--page arguments)))
    (romacs-agent-browser--show page)
    (romacs-agent-browser--head page)))

(defun romacs-agent-browser--screenshot (arguments)
  "A PNG of what the page ARGUMENTS name shows: its file."
  (let* ((page (romacs-agent-browser--page arguments))
         (data (or (plist-get (romacs-browser-call page "Page.captureScreenshot" '(:format "png") 10) :data)
                   (error "The page gave no picture")))
         (file (make-temp-file "romacs-web-" nil ".png")))
    (condition-case err
        (let ((coding-system-for-write 'binary))
          (write-region (base64-decode-string data) nil file nil 'silent))
      (error (delete-file file) (signal (car err) (cdr err))))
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
         (thrown (gethash "exceptionDetails" reply))
         (result (gethash "result" reply)))
    (when thrown
      (user-error "The script threw: %s" (let ((exception (gethash "exception" thrown)))
                                           (or (and (hash-table-p exception) (gethash "description" exception))
                                               (gethash "text" thrown)))))
    (romacs-mcp--object "value" (or (gethash "unserializableValue" result) (gethash "value" result :null)))))

(defun romacs-agent-browser--cdp (arguments)
  "The result of the DevTools call ARGUMENTS give."
  (let ((page (romacs-agent-browser--page arguments)))
    (romacs-agent-browser--call page (romacs-agent-browser--arg arguments "method")
                                (or (romacs-agent-browser--arg arguments "params") (romacs-mcp--object))
                                10)))

(defun romacs-agent-browser--close (arguments)
  "Close the page ARGUMENTS name, and its buffer."
  (let ((page (romacs-agent-browser--page arguments t)))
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
does without taking their focus, for them to watch or take over (a captcha, a login). Pages it opens stay hidden too."
  '(("url" . "string") ("show" . "boolean")) '("url") romacs-agent-browser--open)

(romacs-agent-browser--tool "browser_pages"
  "The web pages there are: the user's browser buffers and agents' pages, each with its id, url, title, whether \
a window shows it and whether it is an agent's hidden page."
  nil nil romacs-agent-browser--pages (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-browser--tool "browser_snapshot"
  (concat "A page as an agent reads it, in one call: url, title, the interactive elements of the whole document \
(links, buttons, fields with their values but passwords', lists with their options), each with the ref browser_act \
takes, from the from-th on (next_from: where the rest start, the same refs), and the text it shows, from offset \
(next: where the rest starts); null at the end. A snapshot from 0 makes new refs; a new document drops them. "
          romacs-agent-browser--which)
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
  (concat "The JSON value of a JavaScript expression in a page, a promise's once it settles; NaN, Infinity, -0 \
and big integers as their text. " romacs-agent-browser--which)
  '(("page" . "integer") ("expression" . "string")) '("expression") romacs-agent-browser--eval)

(romacs-agent-browser--tool "browser_cdp"
  (concat "Call a Chrome DevTools Protocol method on a page with params, and answer its result. "
          romacs-agent-browser--which)
  '(("page" . "integer") ("method" . "string") ("params" . "object")) '("method") romacs-agent-browser--cdp)

(romacs-agent-browser--tool "browser_close"
  "Close a page, dead or alive, and its buffer."
  '(("page" . "integer")) '("page") romacs-agent-browser--close)

(provide 'romacs-agent-browser)
;;; romacs-agent-browser.el ends here
