;;; romacs-agent-browser-wait.el --- Agents' browser answers, once in  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; When the agents' browser tools (romacs-agent-browser.el) answer, and
;; what with.  Waits are deferred answers, woken by the page's events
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

(declare-function romacs-browser-load-ended "romacs-browser" (page))
(declare-function romacs-browser-page-state "prims/browser.rs" (id))
(declare-function romacs-browser-read-head "romacs-browser-read" (page &optional timeout))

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

(defconst romacs-agent-browser--settle-seconds 1.5
  "Seconds an answer waits at most for its page to settle, twice that
when a click routed it (`romacs-agent-browser--title-wait').")

(defconst romacs-agent-browser--title-wait 800
  "Milliseconds after its document went quiet an answer waits at most for
the new title of a page a click routed to another URL.")

(defconst romacs-agent-browser--head-seconds 0.5
  "Seconds a wait gives its page to say its head: the editor waits
meanwhile.")

(defconst romacs-agent-browser--look-again 0.1
  "Seconds between two looks at a page that settles.")

(defvar romacs-agent-browser--told (make-hash-table)
  "What each page did that its next answer tells: page id to a plist,
:questions the lines of the questions it answered itself, :opened the
pages it opened, :downloads the files it saved.")

(defvar romacs-agent-browser--watches nil
  "The waits on pages' events: each (PAGE . WATCH), WATCH a plist the
events update (`romacs-agent-browser--heard').")

;;;; Deciding (pure)

(defun romacs-agent-browser--answer-object (page state head note told before fields)
  "PAGE's answer: its URL and title as its document's HEAD (as
`romacs-browser-read-head' gives it) says them, else as its STATE does,
whether it loads, and NOTE; what it TOLD (`romacs-agent-browser--told');
what changed since the head BEFORE an act (a new document with the same
URL is new content), and the act's FIELDS, lines."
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
                               ((not (equal (plist-get head :token) (plist-get before :token))) "content")
                               ((/= (plist-get head :mutations) (plist-get before :mutations)) "content")
                               (t "nothing"))
               answer))
    (when fields (puthash "fields" (string-join fields "\n") answer))
    (when (plist-get told :questions) (puthash "dialogs" (string-join (plist-get told :questions) "\n") answer))
    (when (plist-get told :opened) (puthash "opened" (vconcat (plist-get told :opened)) answer))
    (when (plist-get told :downloads) (puthash "downloads" (string-join (plist-get told :downloads) "\n") answer))
    (when note (puthash "note" note answer))
    answer))

(defun romacs-agent-browser--heard (watch type plist)
  "WATCH after its page's event TYPE with PLIST: :started once it loads
\(:seen-loading when a state said so, which drops a :loaded heard
before), :loaded once a load ended, :moved once its URL is no longer
the one before the act (WATCH's :before), :gone the event that ended
the page, :asked what it asks the user, :opened once it opened a page."
  (pcase type
    ('state (let* ((before (plist-get (plist-get watch :before) :url))
                   (url (plist-get plist :url))
                   (watch (if (and before url (not (equal url before))) (plist-put watch :moved t) watch)))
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

(defun romacs-agent-browser--wake-at (watch verdict now)
  "When a wait whose WATCH is VERDICT (`wait' or `extend') at NOW looks
again, a `float-time' past NOW: once an act's load had time to start,
else once a load had time to end."
  (max (+ now 0.01)
       (if (and (eq verdict 'wait) (eq (plist-get watch :kind) 'act))
           (plist-get watch :until-start)
         (plist-get watch :until))))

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
        ((and (equal action "click")
              (or (plist-get did :loads) (plist-get did :opens) (plist-get did :routes) (plist-get did :downloads)))
         romacs-agent-browser--click-start)
        ((equal action "press") romacs-agent-browser--press-start)
        (t 0)))

(defun romacs-agent-browser--routed-p (watch head)
  "Whether a click WATCH waits for routed its page to another URL, its
document's HEAD's, without a load: another page, not another fragment."
  (let ((before (plist-get (plist-get watch :before) :url)))
    (and (plist-get watch :routes) (not (plist-get watch :started)) before
         (not (equal (car (split-string (plist-get head :url) "#")) (car (split-string before "#")))))))

(defun romacs-agent-browser--settle (watch head now)
  "Whether WATCH's page, whose document's HEAD is as it is at NOW, has
settled: t, else when to look again, a `float-time'.  It has once its
document had no change for `romacs-agent-browser--quiet' milliseconds
and, when a click routed it (`romacs-agent-browser--routed-p'), its
title is no longer the one before, or the document was quiet for
`romacs-agent-browser--title-wait' milliseconds more; or at WATCH's
:settle-by."
  (let ((quiet (plist-get head :quiet))
        (by (plist-get watch :settle-by)))
    (cond ((>= now by) t)
          ((< quiet romacs-agent-browser--quiet) (min by (+ now (/ (- romacs-agent-browser--quiet quiet) 1000.0))))
          ((and (romacs-agent-browser--routed-p watch head)
                (equal (plist-get head :title) (plist-get (plist-get watch :before) :title))
                (< quiet (+ romacs-agent-browser--quiet romacs-agent-browser--title-wait)))
           (min by (+ now romacs-agent-browser--look-again)))
          (t t))))

;;;; Waiting

(defun romacs-agent-browser--state (page)
  "PAGE's state, or nil once the browser forgot it."
  (ignore-errors (romacs-browser-page-state page)))

(defun romacs-agent-browser--tell (page key value)
  "Have PAGE's next answer tell VALUE among its KEY, as it happened."
  (let ((told (gethash page romacs-agent-browser--told)))
    (puthash page (plist-put told key (append (plist-get told key) (list value))) romacs-agent-browser--told)))

(defun romacs-agent-browser--head (page &optional timeout)
  "PAGE's document head (`romacs-browser-read-head'), in TIMEOUT seconds
at most (`romacs-agent-browser--head-seconds' when nil), or nil when
PAGE is gone, dead, held by a question it asks the user, or slow."
  (let ((state (romacs-agent-browser--state page)))
    (and state (not (plist-get state :dead))
         (ignore-errors (romacs-browser-read-head page (or timeout romacs-agent-browser--head-seconds))))))

(defun romacs-agent-browser--reply (watch head note)
  "The answer to WATCH: its page with HEAD, NOTE and the act's own note,
and what the page told."
  (let* ((page (car watch))
         (told (prog1 (gethash page romacs-agent-browser--told) (remhash page romacs-agent-browser--told)))
         (notes (delq nil (list note (plist-get (cdr watch) :note)))))
    (romacs-agent-browser--answer-object page (romacs-agent-browser--state page) head
                                         (and notes (string-join notes ". "))
                                         told (plist-get (cdr watch) :before) (plist-get (cdr watch) :fields))))

(defun romacs-agent-browser--next-check (watch at)
  "Have WATCH's wait look again at AT, a `float-time'; nil."
  (setcdr watch (plist-put (cdr watch) :deadline at))
  (romacs-mcp-deferred-retime at)
  nil)

(defun romacs-agent-browser--settled (watch verdict now)
  "The answer to WATCH, whose load wait ended as VERDICT at NOW, once its
page settled (`romacs-agent-browser--settle'), in
`romacs-agent-browser--settle-seconds' at most; else nil.  An answer
with a note (the page closed, asks the user, still loads) does not ask
the page."
  (let ((note (romacs-agent-browser--note (cdr watch) verdict)))
    (unless (plist-get (cdr watch) :settle-by)
      (setcdr watch (plist-put (cdr watch) :settle-by
                               (+ now (* romacs-agent-browser--settle-seconds
                                         (if (plist-get (cdr watch) :routes) 2 1))))))
    (let* ((head (and (not note) (romacs-agent-browser--head (car watch))))
           (settled (or (null head) (romacs-agent-browser--settle (cdr watch) head now))))
      (if (eq settled t)
          (list (romacs-agent-browser--reply watch head note))
        (let ((at (max settled (+ now 0.01))))
          (setcdr watch (plist-put (cdr watch) :look-at at))
          (romacs-agent-browser--next-check watch at))))))

(defun romacs-agent-browser--early-p (watch now)
  "Whether a settling WATCH is woken at NOW before the time it set to
look at its page again (:look-at), and nothing ended or stopped the
page: an event, as every page's wakes every wait, which a settling wait
does not need."
  (and (plist-get watch :look-at) (not (plist-get watch :gone)) (not (plist-get watch :asked))
       (< now (- (plist-get watch :look-at) 0.005))))

(defun romacs-agent-browser--answer (watch)
  "The answer to WATCH, as a list, once its wait is over, else nil."
  (let* ((page (car watch))
         (now (float-time))
         (verdict (romacs-agent-browser--verdict
                   (cdr watch) now
                   (and (eq (plist-get (cdr watch) :kind) 'session) (plist-get (cdr watch) :loaded)
                        (romacs-browser-load-ended page) t))))
    (pcase verdict
      ((or 'wait 'extend)
       (setcdr watch (plist-put (cdr watch) :look-at nil))
       (romacs-agent-browser--next-check watch (romacs-agent-browser--wake-at (cdr watch) verdict now)))
      ((guard (romacs-agent-browser--early-p (cdr watch) now)) nil)
      (_ (romacs-agent-browser--settled watch verdict now)))))

(defun romacs-agent-browser--watch (page kind start &rest more)
  "Wait on PAGE's events, with MORE, a plist, in the watch: for a load,
KIND `session' (one the session asked for) or `act' (one an act starts,
which has START seconds to), then for the page to settle."
  (let* ((now (float-time))
         (watch (cons page (append (list :kind kind :until (+ now romacs-agent-browser--load-seconds)
                                         :until-start (+ now (or start romacs-agent-browser--load-seconds)))
                                   more))))
    (push watch romacs-agent-browser--watches)
    watch))

(defun romacs-agent-browser--unwatch (watch)
  "Stop WATCH's wait."
  (setq romacs-agent-browser--watches (delq watch romacs-agent-browser--watches)))

(defun romacs-agent-browser--wait (watch)
  "WATCH's answer: at once when it is in, else a deferred one.  C-g
while the editor waits on the page ends the wait: a deferred one
answers what it has."
  (let ((now (condition-case err (romacs-agent-browser--answer watch)
               ((error quit) (romacs-agent-browser--unwatch watch) (signal (car err) (cdr err))))))
    (if now
        (progn (romacs-agent-browser--unwatch watch) (car now))
      (romacs-mcp-defer (lambda ()
                          (condition-case nil (romacs-agent-browser--answer watch)
                            (quit (list (romacs-agent-browser--reply watch nil "The user quit the wait (C-g)")))))
                        (plist-get (cdr watch) :deadline)
                        (lambda () (romacs-agent-browser--unwatch watch))))))

(provide 'romacs-agent-browser-wait)
;;; romacs-agent-browser-wait.el ends here
