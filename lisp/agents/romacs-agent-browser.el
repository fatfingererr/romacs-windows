;;; romacs-agent-browser.el --- The web browser for agents  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; MCP tools over the browser (lisp/browser), on the user's own profile,
;; logged in as the user is: no profile of the agents' own, no sandbox.
;; An agent opens pages, reads one (romacs-browser-read.el) as little as
;; it needs: an outline, its text, its interactive elements, each a
;; line with a ref, or where some words are; acts on elements by ref,
;; several fields at once; and gets the page once what the act did is
;; in.  A page is any the session's browser buffers show, the user's
;; tabs included, or one an agent opened.  An agent's page has a hidden
;; buffer of its own, as has a page it opens (a popup, a new tab), until
;; it is shown, which makes it one of the user's browser buffers; a
;; hidden one left unused for `romacs-agent-browser-idle-close' seconds
;; closes.  A hidden page's questions (an alert, a confirm) never reach
;; the user: the act answers them as it says, and its answer tells them.
;;
;; Waits are deferred answers, woken by the page's events
;; (`romacs-browser-page-functions'): the editor runs meanwhile.  A load
;; the session asked for (open, navigate, back) ends once the page loaded
;; after it started, or the browser counts that load ended
;; (`romacs-browser-load-ended').  A load an act starts is the page's own:
;; a click says whether it started one or opens a page, and its answer
;; waits for that; a key press cannot say, so its answer waits
;; `romacs-agent-browser--press-start' seconds for a load to start.
;; Then an answer waits until the document had no change for
;; `romacs-agent-browser--quiet' milliseconds, for the title and content
;; its scripts put in, at most `romacs-agent-browser--settle-seconds'.

;;; Code:

(require 'cl-lib)
(require 'romacs-mcp)
(require 'romacs-agent-browser-keys)

(declare-function romacs-browser-open-page "romacs-browser" (url &optional buffer width height scale))
(declare-function romacs-browser-own-page "romacs-browser" (page buffer))
(declare-function romacs-browser-close-page "romacs-browser" (page))
(declare-function romacs-browser-navigate "romacs-browser" (page url))
(declare-function romacs-browser-load-ended "romacs-browser" (page))
(declare-function romacs-browser-call "romacs-browser" (page method &optional params timeout))
(declare-function romacs-browser-asking-error-p "romacs-browser" (err))
(declare-function romacs-browser-answer "romacs-browser" (prompt ok &optional values))
(declare-function romacs-browser-page-buffer "romacs-browser" (page))
(declare-function romacs-browser-pages "romacs-browser" ())
(declare-function romacs-browser-page-state "prims/browser.rs" (id))
(declare-function romacs-browser--go "prims/browser.rs" (id how))
(declare-function romacs-browser--call "prims/browser.rs" (id method params &optional timeout))
(declare-function romacs-browser--hidden "prims/browser.rs" (id flag))
(declare-function romacs-browser-read "romacs-browser-read" (page options))
(declare-function romacs-browser-read-act "romacs-browser-read" (page ref action &optional value))
(declare-function romacs-browser-read-state "romacs-browser-read" (page ref))
(declare-function romacs-browser-read-head "romacs-browser-read" (page))
(declare-function romacs-browser-url-from-input "romacs-browser-url" (input))
(declare-function romacs-browser-show-page-in-buffer "romacs-browser-show" (buffer))
(defvar romacs-browser-page)

(defcustom romacs-agent-browser-idle-close 1800
  "Seconds a page an agent opened, and never showed, may go unused before
it closes."
  :type 'natnum :group 'romacs-browser)

(defconst romacs-agent-browser--load-seconds 30 "Seconds a tool waits for a load before it answers anyway.")
(defconst romacs-agent-browser--click-start 2
  "Seconds a click's load, or the page it opens, has to start once the
click said it would.")
(defconst romacs-agent-browser--press-start 0.2 "Seconds a key press's answer waits for a load to start.")
(defconst romacs-agent-browser--question-start 1
  "Seconds an act a question stopped waits for it, and for a load to
start once it is answered.")
(defconst romacs-agent-browser--answered-start 0.3 "Seconds a load has to start once a hidden page's question is answered.")
(defconst romacs-agent-browser--quiet 150 "Milliseconds a document goes unchanged before an answer counts it settled.")
(defconst romacs-agent-browser--settle-seconds 1.5 "Seconds an answer waits at most for its page to settle.")
(defconst romacs-agent-browser--includes
  '(("both" 3500 . 3000) ("outline" 0 . 0) ("elements" 7000 . 0) ("text" 0 . 7000))
  "What browser_snapshot gives, the first the default: each with the bytes
of elements and characters of text one call gives at most.")
(defconst romacs-agent-browser--find-budget 3500 "Bytes of matching elements one find gives at most.")
(defconst romacs-agent-browser--match-limit 20 "Text matches one find gives at most.")
(defconst romacs-agent-browser--actions '("click" "type" "press" "select") "What browser_act does.")
(defconst romacs-agent-browser--moves '("back" "forward" "reload") "Where browser_navigate goes but a URL.")
(defconst romacs-agent-browser--hidden-questions '(alert confirm prompt before-unload file permission auth)
  "The questions a hidden agent page answers itself: all but a download's.")

(defvar romacs-agent-browser--opened (make-hash-table)
  "The pages agents opened and have not shown: page id to (BUFFER . LAST-USED).")

(defvar romacs-agent-browser--owners (make-hash-table)
  "The pages agents opened, shown or not, and the pages those opened:
page id to the agent that opened it (`romacs-agent-browser--caller').")

(defvar romacs-agent-browser--told (make-hash-table)
  "What each page did that its next answer tells: page id to a plist,
:questions the lines of the questions it answered itself, :opened the
pages it opened.")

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

(defun romacs-agent-browser--check-act (action ref text fill question)
  "Refuse an act ACTION on the element REF with TEXT, after FILL, a hash
table or nil, answering a question as QUESTION says, that cannot be done."
  (when (and fill (not (hash-table-p fill))) (user-error "fill is an object: each ref to its value"))
  (unless (or action fill) (user-error "Give an action, or fields to fill"))
  (when (and action (not (member action romacs-agent-browser--actions)))
    (user-error "action is one of %s" (string-join romacs-agent-browser--actions ", ")))
  (when (and action (not ref) (not (equal action "press"))) (user-error "%s needs the ref of an element" action))
  (when (and (member action '("type" "press" "select")) (not text))
    (user-error "%s needs text: %s" action
                (pcase action ("type" "what to type") ("press" "the keys, as Emacs writes them (RET, TAB, <down>)")
                       (_ "the option's value or text"))))
  (when (and question (not (member question '("accept" "dismiss"))))
    (user-error "dialog is accept or dismiss"))
  (when fill
    (maphash (lambda (key _) (unless (string-match-p "\\`[0-9]+\\'" key) (user-error "fill's keys are refs: %s" key)))
             fill)))

(defun romacs-agent-browser--check-move (url go state)
  "Refuse a move to URL, or GO in history, which a page's STATE cannot make."
  (cond ((and url go) (user-error "Give url or go, not both"))
        ((and (not url) (not (member go romacs-agent-browser--moves)))
         (user-error "Give url, or go: %s" (string-join romacs-agent-browser--moves ", ")))
        ((and (equal go "back") (not (plist-get state :can-go-back))) (user-error "There is no page to go back to"))
        ((and (equal go "forward") (not (plist-get state :can-go-forward))) (user-error "There is no page to go forward to"))))

(defun romacs-agent-browser--fill-value (value)
  "VALUE, a fill's JSON value, as the page takes it: a string, or a boolean."
  (cond ((stringp value) value)
        ((numberp value) (number-to-string value))
        ((memq value '(t :false)) value)
        (t (user-error "A field's value is a string, a number or a boolean: %S" value))))

;;;; Shaping (pure)

(defun romacs-agent-browser--read-object (page state read)
  "PAGE's READ (`romacs-browser-read''s) as an object, whether it loads
as its STATE says; JSON null for what READ has as nil."
  (let ((object (romacs-mcp--object "page" page "url" (plist-get read :url) "title" (plist-get read :title)
                                    "loading" (if (plist-get state :loading) t :false))))
    (cl-loop for (key value) on read by #'cddr
             unless (memq key '(:url :title :mutations :quiet))
             do (puthash (substring (symbol-name key) 1) (if (null value) :null value) object))
    object))

(defun romacs-agent-browser--answer-object (page state head note told before fields)
  "PAGE's answer: its URL and title as its document's HEAD (as
`romacs-browser-read-head' gives it) says them, else as its STATE does,
whether it loads, and NOTE; what it TOLD (`romacs-agent-browser--told');
what changed since the head BEFORE an act, and the act's FIELDS, lines."
  (let ((answer (romacs-mcp--object "page" page
                                    "url" (or (plist-get head :url) (plist-get state :url))
                                    "title" (or (plist-get head :title) (plist-get state :title))
                                    "loading" (if (plist-get state :loading) t :false)))
        (note (if (plist-get state :dead)
                  "The page is dead: its browser could not start, or it crashed (open it again)"
                note)))
    (when before
      (puthash "changed" (cond ((null head) "unknown")
                               ((not (equal (plist-get head :url) (plist-get before :url))) "url")
                               ((/= (plist-get head :mutations) (plist-get before :mutations)) "content")
                               (t "nothing"))
               answer))
    (when fields (puthash "fields" (string-join fields "\n") answer))
    (when (plist-get told :questions) (puthash "dialogs" (string-join (plist-get told :questions) "\n") answer))
    (when (plist-get told :opened) (puthash "opened" (vconcat (plist-get told :opened)) answer))
    (when note (puthash "note" note answer))
    answer))

(defun romacs-agent-browser--question-line (plist ok)
  "The line that tells a page's question PLIST, answered OK or not."
  (format "%s: %s (%s)" (plist-get plist :type)
          (or (plist-get plist :message) (plist-get plist :url) (plist-get plist :origin) "")
          (if ok "accepted" "dismissed")))

(defun romacs-agent-browser--question-answer (plist policy)
  "Whether a hidden page answers its question PLIST yes, by POLICY, an
act's dialog argument or nil: an alert and leaving a page yes, a confirm
and a prompt as POLICY says, no by default, the rest no."
  (pcase (plist-get plist :type)
    ('alert t)
    ('before-unload (not (equal policy "dismiss")))
    ((or 'confirm 'prompt) (equal policy "accept"))))

(defun romacs-agent-browser--heard (watch type plist)
  "WATCH after its page's event TYPE with PLIST: :started once it loads
\(:seen-loading when a state said so, which drops a :loaded heard
before), :loaded once a load ended, :moved once its URL is no longer
the one before the act (WATCH's :before), :gone the event that ended
the page, :asked what it asks the user, :opened once it opened a page."
  (pcase type
    ('state (let ((watch (if (equal (plist-get plist :url) (plist-get (plist-get watch :before) :url)) watch
                           (plist-put watch :moved t))))
              (if (plist-get plist :loading)
                  (plist-put (plist-put (plist-put watch :started t) :seen-loading t) :loaded nil)
                (if (plist-get watch :started) (plist-put watch :loaded t) watch))))
    ((or 'load-finished 'load-failed) (plist-put (plist-put watch :started t) :loaded t))
    ((or 'crashed 'dead 'closed 'start-failed) (plist-put watch :gone type))
    ('prompt (plist-put watch :asked (let ((message (plist-get plist :message)))
                                       (if (and message (not (string-empty-p message))) message
                                         (format "%s" (plist-get plist :type))))))
    ('popup (plist-put watch :opened t))
    (_ watch)))

(defun romacs-agent-browser--verdict (watch now ended)
  "What a wait does with WATCH at NOW: `done', `late' (answer though it
loads), `extend' (wait for the load that started) or `wait'.  ENDED says
the browser counts the session's load ended (a `session' wait's)."
  (cond ((or (plist-get watch :gone) (plist-get watch :asked)) 'done)
        ((eq (plist-get watch :kind) 'session)
         (cond ((and (plist-get watch :loaded) (or ended (plist-get watch :seen-loading))) 'done)
               ((>= now (plist-get watch :until)) 'late)
               (t 'wait)))
        ((plist-get watch :loaded) 'done)
        ((not (plist-get watch :started))
         (if (or (plist-get watch :opened) (plist-get watch :moved) (>= now (plist-get watch :until-start))) 'done 'wait))
        ((>= now (plist-get watch :until)) 'late)
        (t 'extend)))

(defun romacs-agent-browser--note (watch verdict)
  "What the answer to WATCH, ending as VERDICT, says besides the page."
  (cond ((plist-get watch :asked)
         (format "The page asks the user, who answers in Romacs: %s" (plist-get watch :asked)))
        ((eq (plist-get watch :gone) 'closed) "The page closed")
        ((eq verdict 'late) (format "Still loading after %d s" romacs-agent-browser--load-seconds))))

(defun romacs-agent-browser--act-start (action did asked)
  "How long the answer to ACTION, which DID (`romacs-browser-read-act''s
plist), waits for a load to start; ASKED when a question stopped it."
  (cond (asked romacs-agent-browser--question-start)
        ((and (equal action "click") (or (plist-get did :loads) (plist-get did :opens) (plist-get did :routes)))
         romacs-agent-browser--click-start)
        ((equal action "press") romacs-agent-browser--press-start)
        (t 0)))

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
  (romacs-browser-page-buffer page))

(defun romacs-agent-browser--caller ()
  "Who calls the current tool: its agent session's id, else its
connection, else nil."
  (let ((peer (plist-get romacs-mcp--active :peer)))
    (or (and (processp peer) (process-get peer 'romacs-agent-session)) peer)))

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
  (require 'romacs-browser-read)
  (let* ((named (romacs-agent-browser--arg arguments "page"))
         (page (or named (car (romacs-agent-browser--seen))
                   (user-error "The user is looking at no web page; give a page (browser_pages lists them)")))
         (state (and (romacs-agent-browser--buffer page) (romacs-agent-browser--state page))))
    (cond ((null state) (user-error "No page %s; browser_pages lists them" page))
          ((and (plist-get state :dead) (not dead))
           (user-error "Page %s is dead: its browser ended or it crashed; close it, or open it again" page)))
    (when-let* ((kept (gethash page romacs-agent-browser--opened))) (setcdr kept (float-time)))
    page))

(defun romacs-agent-browser--keep (page buffer owner)
  "Keep PAGE, owned by the hidden BUFFER, as OWNER's agent page: its
buffer's end closes it, and it closes once unused for a while."
  (with-current-buffer buffer
    (add-hook 'kill-buffer-hook (lambda () (ignore-errors (romacs-browser-close-page page))) nil t))
  (puthash page (cons buffer (float-time)) romacs-agent-browser--opened)
  (puthash page owner romacs-agent-browser--owners)
  (unless (timerp romacs-agent-browser--timer)
    (setq romacs-agent-browser--timer (run-with-timer 60 60 #'romacs-agent-browser--reap))))

(defun romacs-agent-browser--forget (page)
  "Forget the agent's page PAGE, and kill its hidden buffer."
  (remhash page romacs-agent-browser--owners)
  (remhash page romacs-agent-browser--told)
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

(defun romacs-agent-browser--tell (page key value)
  "Have PAGE's next answer tell VALUE among its KEY, as it happened."
  (let ((told (gethash page romacs-agent-browser--told)))
    (puthash page (plist-put told key (append (plist-get told key) (list value))) romacs-agent-browser--told)))

(defun romacs-agent-browser--claim (opener plist)
  "Keep the page OPENER opened, PLIST's :popup-page, hidden as OPENER is
when OPENER is an agent's hidden page: its buffer, else nil.  A dead
one is an agent's too, for browser_pages to say so."
  (let* ((page (plist-get plist :popup-page))
         (state (romacs-agent-browser--state page)))
    (when (and state (gethash opener romacs-agent-browser--opened))
      (let ((buffer (generate-new-buffer " *agent web*")))
        (romacs-browser-own-page page buffer)
        (romacs-agent-browser--keep page buffer (gethash opener romacs-agent-browser--owners))
        (unless (plist-get state :dead) (romacs-browser--hidden page nil))
        buffer))))

(defun romacs-agent-browser--answers-p (page plist)
  "Whether PAGE answers its question PLIST itself: an agent's hidden
page does, all but a download's."
  (and (gethash page romacs-agent-browser--opened)
       (memq (plist-get plist :type) romacs-agent-browser--hidden-questions)
       t))

(defun romacs-agent-browser--claim-question (page plist)
  "Answer PAGE's question PLIST when PAGE answers it itself, as the act
waiting on PAGE says, and tell it in PAGE's next answer; else nil."
  (when (romacs-agent-browser--answers-p page plist)
    (let* ((watch (cl-find page romacs-agent-browser--watches :key #'car))
           (ok (romacs-agent-browser--question-answer plist (plist-get (cdr watch) :question))))
      (romacs-browser-answer (plist-get plist :prompt) ok
                             (and ok (eq (plist-get plist :type) 'prompt) (list (or (plist-get plist :default) ""))))
      (romacs-agent-browser--tell page :questions (romacs-agent-browser--question-line plist ok))
      (when watch
        (setcdr watch (plist-put (cdr watch) :until-start
                                 (min (plist-get (cdr watch) :until-start)
                                      (+ (float-time) romacs-agent-browser--answered-start))))
        (romacs-mcp-deferred-wake))
      t)))

(defun romacs-agent-browser--hear (page type plist)
  "Tell the waits on PAGE its event TYPE with PLIST; forget it once closed."
  (when (eq type 'closed) (romacs-agent-browser--forget page))
  (when (eq type 'popup) (romacs-agent-browser--tell page :opened (plist-get plist :popup-page)))
  (unless (and (eq type 'prompt) (romacs-agent-browser--answers-p page plist))
    (let ((woken nil))
      (dolist (watch romacs-agent-browser--watches)
        (when (eql (car watch) page)
          (setcdr watch (romacs-agent-browser--heard (cdr watch) type plist))
          (setq woken t)))
      (when woken (romacs-mcp-deferred-wake)))))

(defun romacs-agent-browser--listen ()
  "Hear the pages' events, keep what agents' hidden pages open hidden,
and answer their questions."
  (add-hook 'romacs-browser-page-functions #'romacs-agent-browser--hear)
  (add-hook 'romacs-browser-popup-claim-functions #'romacs-agent-browser--claim)
  (add-hook 'romacs-browser-dialogs-claim-functions #'romacs-agent-browser--claim-question))

(defun romacs-agent-browser--show (page)
  "Make PAGE's buffer a browser buffer and show it beside what the user
is in; the refs it gave stay."
  (require 'romacs-browser-show)
  (remhash page romacs-agent-browser--opened)
  (romacs-browser-show-page-in-buffer (romacs-agent-browser--buffer page)))

;;;; Answers

(defun romacs-agent-browser--head (page)
  "PAGE's document head (`romacs-browser-read-head'), or nil when PAGE is
gone, dead, or held by a question it asks the user."
  (let ((state (romacs-agent-browser--state page)))
    (and state (not (plist-get state :dead))
         (ignore-errors (romacs-browser-read-head page)))))

(defun romacs-agent-browser--reply (watch head note)
  "The answer to WATCH: its page with HEAD and NOTE, else the act's own
note, and what the page told."
  (let* ((page (car watch))
         (told (prog1 (gethash page romacs-agent-browser--told) (remhash page romacs-agent-browser--told))))
    (romacs-agent-browser--answer-object page (romacs-agent-browser--state page) head
                                         (or note (plist-get (cdr watch) :note))
                                         told (plist-get (cdr watch) :before) (plist-get (cdr watch) :fields))))

(defun romacs-agent-browser--next-check (watch at)
  "Have WATCH's wait look again at AT, a `float-time'; nil."
  (setcdr watch (plist-put (cdr watch) :deadline at))
  (romacs-mcp-deferred-retime at)
  nil)

(defun romacs-agent-browser--settle (watch head now)
  "Whether WATCH's page, whose document's HEAD is as it is at NOW, has
settled: t, else when to look again, a `float-time'.  It has once its
document had no change for `romacs-agent-browser--quiet' milliseconds
and, when an act took it to another URL without a load, its title is no
longer the one before (a change wakes the wait); or at WATCH's :settle-by."
  (let ((quiet (plist-get head :quiet))
        (by (plist-get watch :settle-by)))
    (cond ((>= now by) t)
          ((< quiet romacs-agent-browser--quiet) (min by (+ now (/ (- romacs-agent-browser--quiet quiet) 1000.0))))
          ((and (plist-get watch :moved) (not (plist-get watch :started))
                (equal (plist-get head :title) (plist-get (plist-get watch :before) :title)))
           by)
          (t t))))

(defun romacs-agent-browser--settled (watch verdict)
  "The answer to WATCH, whose load wait ended as VERDICT, once its page
settled (`romacs-agent-browser--settle'), in
`romacs-agent-browser--settle-seconds' at most, twice that when the act
took it to another URL without a load; else nil."
  (let* ((now (float-time))
         (note (romacs-agent-browser--note (cdr watch) verdict))
         (head (unless (plist-get (cdr watch) :asked) (romacs-agent-browser--head (car watch)))))
    (unless (plist-get (cdr watch) :settle-by)
      (setcdr watch (plist-put (cdr watch) :settle-by
                               (+ now (* romacs-agent-browser--settle-seconds (if (plist-get (cdr watch) :moved) 2 1))))))
    (let ((settled (or (null head) note (romacs-agent-browser--settle (cdr watch) head now))))
      (if (eq settled t)
          (list (romacs-agent-browser--reply watch head note))
        (romacs-agent-browser--next-check watch settled)))))

(defun romacs-agent-browser--answer (watch)
  "The answer to WATCH, as a list, once its wait is over, else nil."
  (let* ((page (car watch))
         (verdict (romacs-agent-browser--verdict
                   (cdr watch) (float-time)
                   (and (eq (plist-get (cdr watch) :kind) 'session) (plist-get (cdr watch) :loaded)
                        (romacs-browser-load-ended page) t))))
    (pcase verdict
      ('wait (romacs-agent-browser--next-check watch (plist-get (cdr watch) :until-start)))
      ('extend (romacs-agent-browser--next-check watch (plist-get (cdr watch) :until)))
      (_ (romacs-agent-browser--settled watch verdict)))))

(defun romacs-agent-browser--watch (page kind start &rest more)
  "Wait on PAGE's events, with MORE, a plist, in the watch: for a load,
KIND `session' (one the session asked for) or `act' (one an act starts,
which has START seconds to), then for the page to settle."
  (romacs-agent-browser--listen)
  (let* ((now (float-time))
         (watch (cons page (append (list :kind kind :until (+ now romacs-agent-browser--load-seconds)
                                         :until-start (+ now (or start romacs-agent-browser--load-seconds)))
                                   more))))
    (push watch romacs-agent-browser--watches)
    watch))

(defun romacs-agent-browser--wait (watch)
  "WATCH's answer: at once when it is in, else a deferred one."
  (cl-flet ((unwatch () (setq romacs-agent-browser--watches (delq watch romacs-agent-browser--watches))))
    (let ((now (condition-case err (romacs-agent-browser--answer watch)
                 (error (unwatch) (signal (car err) (cdr err))))))
      (if now
          (progn (unwatch) (car now))
        (romacs-mcp-defer (lambda () (romacs-agent-browser--answer watch))
                          (plist-get (cdr watch) :deadline) #'unwatch)))))

;;;; The tools' work

(defun romacs-agent-browser--open (arguments)
  "Open the page ARGUMENTS name, in a hidden buffer unless shown."
  (require 'romacs-browser-read)
  (require 'romacs-browser-url)
  (let* ((url (romacs-browser-url-from-input (romacs-agent-browser--arg arguments "url")))
         (buffer (generate-new-buffer " *agent web*"))
         (page (condition-case err (romacs-browser-open-page url buffer)
                 (error (kill-buffer buffer) (signal (car err) (cdr err))))))
    (if (eq (romacs-agent-browser--arg arguments "show") t)
        (progn (puthash page (romacs-agent-browser--caller) romacs-agent-browser--owners)
               (romacs-agent-browser--show page))
      (romacs-agent-browser--keep page buffer (romacs-agent-browser--caller)))
    (romacs-agent-browser--wait (romacs-agent-browser--watch page 'session nil))))

(defun romacs-agent-browser--pages (_arguments)
  "The pages there are: the user's browser buffers' and agents'."
  (require 'romacs-browser)
  (let ((seen (romacs-agent-browser--seen))
        (caller (romacs-agent-browser--caller)))
    (romacs-mcp--object
     "pages" (vconcat (cl-loop for page in (romacs-browser-pages)
                               for state = (romacs-agent-browser--state page)
                               when state collect
                               (romacs-mcp--object
                                "page" page "url" (plist-get state :url) "title" (plist-get state :title)
                                "shown" (if (memq page seen) t :false)
                                "hidden" (if (gethash page romacs-agent-browser--opened) t :false)
                                "mine" (if (equal (gethash page romacs-agent-browser--owners 'nobody) caller) t :false)
                                "dead" (if (plist-get state :dead) t :false)))))))

(defun romacs-agent-browser--snapshot (arguments)
  "The page ARGUMENTS name, read as they ask."
  (let* ((page (romacs-agent-browser--page arguments))
         (include (or (romacs-agent-browser--arg arguments "include") (caar romacs-agent-browser--includes)))
         (budgets (or (cdr (assoc include romacs-agent-browser--includes))
                      (user-error "include is one of %s" (string-join (mapcar #'car romacs-agent-browser--includes) ", "))))
         (find (romacs-agent-browser--arg arguments "find")))
    (romacs-agent-browser--read-object
     page (romacs-browser-page-state page)
     (romacs-browser-read page (list :include include :find (and find (not (string-empty-p find)) find)
                                     :from (max 0 (or (romacs-agent-browser--arg arguments "from") 0))
                                     :offset (max 0 (or (romacs-agent-browser--arg arguments "offset") 0))
                                     :budget (if find romacs-agent-browser--find-budget (car budgets))
                                     :textLimit (cdr budgets) :matchLimit romacs-agent-browser--match-limit)))))

(defun romacs-agent-browser--fill-one (page ref value)
  "Set PAGE's field REF to VALUE as typing or choosing would, and return
its elements line after."
  (let ((did (romacs-browser-read-act page ref 'fill value)))
    (cond ((plist-get did :gone) (user-error "Element %s is gone: take a new browser_snapshot" ref))
          ((equal (plist-get did :error) "no-option")
           (user-error "Element %s has no option %s: %s" ref value (string-join (plist-get did :options) ", ")))
          ((plist-get did :error) (user-error "Element %s is no field to fill" ref))
          ((plist-get did :type) (romacs-browser-call page "Input.insertText" (list :text value) 5)))
    (plist-get (romacs-browser-read-state page ref) :line)))

(defun romacs-agent-browser--press (page press)
  "Press PRESS, as `romacs-agent-browser-key-press' gives it, on PAGE.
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
  "Do ACTION to PAGE's element REF, with TEXT: a plist of what it did,
`romacs-browser-read-act''s, with :fields, the lines of the fields it
set, and :note."
  (pcase action
    ("click" (let ((did (romacs-browser-read-act page ref 'click)))
               (when (plist-get did :gone) (user-error "Element %s is gone: take a new browser_snapshot" ref))
               did))
    ((or "type" "select") (list :fields (list (romacs-agent-browser--fill-one page ref text))))
    ("press" (let* ((presses (mapcar #'romacs-agent-browser-key-press (romacs-agent-browser-keys text)))
                    (gone (and ref (plist-get (romacs-browser-read-act page ref 'focus) :gone))))
               (dolist (press presses) (romacs-agent-browser--press page press))
               (and gone (list :note (format "Element %s is gone: pressed on the element that has the focus" ref)))))))

(defun romacs-agent-browser--act (arguments)
  "Fill the fields and do the act ARGUMENTS name, and answer once what it
did is in."
  (let* ((page (romacs-agent-browser--page arguments))
         (action (romacs-agent-browser--arg arguments "action"))
         (ref (romacs-agent-browser--arg arguments "ref"))
         (text (romacs-agent-browser--arg arguments "text"))
         (fill (romacs-agent-browser--arg arguments "fill"))
         (question (romacs-agent-browser--arg arguments "dialog")))
    (romacs-agent-browser--check-act action ref text fill question)
    (romacs-agent-browser--listen)
    (let* ((before (romacs-agent-browser--head page))
           (fields nil) (did nil)
           (asked (condition-case err
                      (progn
                        (when fill
                          (maphash (lambda (key value)
                                     (push (romacs-agent-browser--fill-one page (string-to-number key)
                                                                           (romacs-agent-browser--fill-value value))
                                           fields))
                                   fill))
                        (when action (setq did (romacs-agent-browser--perform page action ref text)))
                        nil)
                    (error (unless (romacs-browser-asking-error-p err) (signal (car err) (cdr err)))
                           t))))
      (romacs-agent-browser--wait
       (romacs-agent-browser--watch page 'act (romacs-agent-browser--act-start action did asked)
                                    :before before :question question
                                    :fields (append (nreverse fields) (plist-get did :fields))
                                    :note (plist-get did :note))))))

(defun romacs-agent-browser--navigate (arguments)
  "Load the URL ARGUMENTS name, or go back, forward or reload."
  (require 'romacs-browser-url)
  (let* ((page (romacs-agent-browser--page arguments))
         (url (romacs-agent-browser--arg arguments "url"))
         (go (romacs-agent-browser--arg arguments "go"))
         (watch (progn (romacs-agent-browser--check-move url go (romacs-browser-page-state page))
                       (romacs-agent-browser--watch page 'session nil))))
    (condition-case err
        (if url
            (romacs-browser-navigate page (romacs-browser-url-from-input url))
          (romacs-browser--go page (intern go)))
      (error (setq romacs-agent-browser--watches (delq watch romacs-agent-browser--watches))
             (signal (car err) (cdr err))))
    (romacs-agent-browser--wait watch)))

(defun romacs-agent-browser--show-tool (arguments)
  "Show the page ARGUMENTS name to the user."
  (let ((page (romacs-agent-browser--page arguments)))
    (romacs-agent-browser--show page)
    (romacs-agent-browser--answer-object page (romacs-agent-browser--state page) (romacs-agent-browser--head page)
                                         nil nil nil nil)))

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
    (remhash page romacs-agent-browser--owners)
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
it loaded and settled. url: a URL (data: and about: too), a host, or words to search. Hidden unless show is true, \
which shows it beside what the user does without taking their focus, for them to watch or take over (a captcha, a \
login). Pages it opens stay hidden too; a hidden page's dialogs never reach the user (browser_act answers them)."
  '(("url" . "string") ("show" . "boolean")) '("url") romacs-agent-browser--open)

(romacs-agent-browser--tool "browser_pages"
  "The web pages there are: the user's browser buffers and agents' pages, each with its id (a page another page \
opened has a large one), url, title, whether a window shows it, whether it is an agent's hidden page, and whether \
you opened it (mine)."
  nil nil romacs-agent-browser--pages (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-browser--tool "browser_snapshot"
  (concat "Read a page, as little as you need. include: both (default: a first page of elements and of text), \
outline (its headings, each @offset in the text, and how many elements), elements, or text. find: words, which gives \
instead where the text has them (@offset and the text around) and the elements whose name or link has them: the \
cheapest way to a link or a field. Elements are lines `REF ROLE NAME', with ` -> HREF', ` [x]'/` [ ]' (checked), \
` = VALUE' (a password's never) and ` {OPTIONS}' as they have them; ROLE is link, button, select, or an input's \
type (text, checkbox, radio, email, date...). A ref stays its element's for as long as the document lives. Paging: \
from (next_from: where the rest start, of elementCount) and offset (next: where the rest of the text starts, of \
textLength); null at the end. Headings in the text are marked # as in Markdown. " romacs-agent-browser--which)
  '(("page" . "integer") ("include" . "string") ("find" . "string") ("offset" . "integer") ("from" . "integer"))
  nil romacs-agent-browser--snapshot (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-browser--tool "browser_act"
  (concat "Act on a page's elements by their snapshot refs, as the user would, and answer once what the act loads \
is in and the page settled: its url and title, changed (url, content or nothing), the fields' lines after (fields), \
pages it opened (opened), and the dialogs it answered (dialogs). fill: an object, each ref to its value, set first, \
in order: text for a text field (replaces its text), a date, time, number or color; an option's value or text for \
a select; true or false for a checkbox or radio. action, after: click; type (replaces the field's text with text); \
press (text is keys as Emacs writes them, RET, TAB, <down>, C-a, sent to the element ref focuses, else to the one \
that has the focus); select (the option whose value or text is text). dialog: accept or dismiss a confirm or \
prompt the act brings up on a hidden page (default: alerts accepted, the rest dismissed). "
          romacs-agent-browser--which)
  '(("page" . "integer") ("ref" . "integer") ("action" . "string") ("text" . "string") ("fill" . "object")
    ("dialog" . "string"))
  nil romacs-agent-browser--act)

(romacs-agent-browser--tool "browser_navigate"
  (concat "Load url in a page, or go back, forward or reload, and answer its url and title once loaded and settled. "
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
