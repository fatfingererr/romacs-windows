;;; romacs-agent.el --- Agent sessions that outlive the editor -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; An agent session is a harness (Claude Code's stream-json CLI, or Codex's
;; JSON-RPC `codex app-server') run by its own supervisor, `romacs-agent-host', which owns the harness's stdio and
;; journals every line under $XDG_STATE_HOME/romacs/agents/ID/.  The
;; supervisor is nobody's child (a transient user unit), so the harness
;; and its turn survive a closed window, a server stop and a new build: the
;; next server attaches to the supervisor's socket and replays the journal.
;; The harness reaches Romacs's tools through `romacs-mcp --reconnect', which
;; keeps the harness's MCP session across server restarts.
;;
;; The harness runs with the user's own configuration and permission mode:
;; Romacs passes none.  When the harness asks the user to approve a tool
;; (Claude Code's `can_use_tool' request, Codex's approval requests), the session raises an `approval' event and
;; writes back exactly what the user answered.
;;
;; Events are plists with a :type (session status delta thinking tool
;; compacted approval done error input exit unknown), the session and the journal
;; :seq; `romacs-agent-event-functions' receive them (romacs-agent-ui.el
;; renders them).

;;; Code:
(require 'cl-lib)
(require 'json)
(require 'romacs-mcp)
(require 'romacs-agent-record)
(require 'romacs-agent-driver)
(require 'romacs-agent-usage)
(require 'romacs-agent-core)
(require 'romacs-agent-drivers)
(require 'romacs-agent-providers)
(require 'romacs-agent-transport)
(require 'romacs-agent-journal)
(function-put 'romacs-agent-stopped 'compiler-macro nil)
(declare-function romacs-agent-show "romacs-agent-log")
(defvar romacs-agent-room-check-interval)
(defvar romacs-agent-pools)
(declare-function romacs-agent--note-room "romacs-agent-pools" (session event))
(declare-function romacs-agent-room-of "romacs-agent-pools" (provider))
(declare-function romacs-agent--home-stamp "romacs-agent-pools" (harness config-dir))
(declare-function romacs-agent--valid-stamp-p "romacs-agent-pools" (stamp))
(declare-function romacs-agent--time-text "romacs-agent-pools" (time))
(declare-function romacs-agent--time-of-text "romacs-agent-pools" (text))
(declare-function romacs-agent-sign-in-refuse "romacs-agent-pools" (instance stamp reason))
(declare-function romacs-agent-sign-in-holds "romacs-agent-pools" (instance stamp))
(declare-function romacs-agent-pool "romacs-agent-pools" (harness))
(declare-function romacs-agent-pool-pick "romacs-agent-pools" (harness &optional except))
(declare-function romacs-agent--moved "romacs-agent-pools" (session from to limited))
(declare-function romacs-agent-events-end "romacs-agent-events" (session))
(declare-function romacs-agent-events-last "romacs-agent-events" (session needles predicate &optional end))
(declare-function romacs-agent-events-p "romacs-agent-events" (session))
(declare-function romacs-agent-events-pager "romacs-agent-events" (session &optional from))
(declare-function romacs-agent-events-read "romacs-agent-events" (session function &optional from end skip))
(declare-function romacs-agent-events-seam "romacs-agent-events" (session))
(declare-function romacs-agent-machines-start "romacs-agent-remote" ())
(declare-function romacs-agent-index-session "romacs-agent-index" (id))
(declare-function romacs-agent-item "romacs-agent-queue" (text &rest keys))
(declare-function romacs-agent-item-own "romacs-agent-queue" (item))
(declare-function romacs-agent--held-p "romacs-agent-queue" (session))
(declare-function romacs-agent--turn-under-way-p "romacs-agent-queue" (session))
(declare-function romacs-agent--open-p "romacs-agent-queue" (session token))
(declare-function romacs-agent--pending-renewal-input "romacs-agent-queue" (session))
(declare-function romacs-agent--sent "romacs-agent-queue" (write))
(declare-function romacs-agent--dispatch "romacs-agent-queue" (session))
(declare-function romacs-agent--dispatch-soon "romacs-agent-queue" (session))
(declare-function romacs-agent--message-ended "romacs-agent-queue" (session))
(declare-function romacs-agent--check-message-run "romacs-agent-queue" (session attached))
(declare-function romacs-agent--admit "romacs-agent-queue" (session item &optional first keep))
(declare-function romacs-agent--opened "romacs-agent-queue" (session &optional item))
(declare-function romacs-agent--enqueue-first "romacs-agent-queue" (session item &optional done))
(declare-function romacs-agent--dequeue "romacs-agent-queue" (session item))
(declare-function romacs-agent--recorded-p "romacs-agent-kept" (session))
(declare-function romacs-agent--journal-end "romacs-agent-kept" (session))
(declare-function romacs-agent--journal-after "romacs-agent-kept" (session seq &optional limit))
(declare-function romacs-agent--journal-notes "romacs-agent-kept" (session type &optional end))
(declare-function romacs-agent--load "romacs-agent-kept" (dir))
(declare-function romacs-agent-mark "romacs-agent-fold" (id kind on))
(declare-function romacs-agent--unloaded-p "romacs-agent-fold" (dir &optional listed marked live))
(declare-function romacs-agent-restore-soon "romacs-agent-fold" ())
(declare-function romacs-agent-load-session "romacs-agent-fold" (id))

(defun romacs-agent--release-later ()
  "Set the hold's release timer (`romacs-agent--held'), unless it has one,
due or running (`romacs-agent--releasing'): one a hold, however many
admissions end in it.  One dropped unfired, as with `timer-list' bound
around it, is set again."
  (let ((timer (nth 3 romacs-agent--held)))
    (unless (and timer (or (eq romacs-agent--releasing romacs-agent--held) (memq timer timer-list)))
      (setf (nth 3 romacs-agent--held) (run-at-time 0 nil #'romacs-agent--release)))))

(defun romacs-agent--hand-out (held)
  "Call each callback HELD answers with its answer, oldest first, and
those answered meanwhile after them, each one's error or quit said, not
passed on.  Should a callback leave by a throw, the answers after it
stay held, before those that came meanwhile."
  (while (nth 2 held)
    (let ((answers (reverse (nth 2 held))))
      (setf (nth 2 held) nil)
      (unwind-protect
          (while answers
            (let ((each (pop answers)))
              (romacs-agent--call-guarded "an answer" (car each) (cdr each))))
        (setf (nth 2 held) (nconc (nth 2 held) (nreverse answers)))))))

(defun romacs-agent--release ()
  "Let the hold go (`romacs-agent--held'), from its one timer, unless an
admission is under way (the outermost one's end sets it again).  First
every answer, in the order its admission ended, so an outer draft whose
line admits inner ones is answered after them (`romacs-agent--hand-out'):
a callback's throw, error or quit touches its own answer alone, and
should one leave by a throw, a timer goes on with the rest.  The hold
keeps its timer meanwhile, so what the callbacks set off waits behind
it.  After the last answer, the observers' calls are made, and each
session told it changed, in order (`romacs-agent--run-held')."
  (when-let* ((held romacs-agent--held))
    (let ((romacs-agent--releasing held) (done nil))
      (unwind-protect
          (when (zerop romacs-agent--admitting)
            (romacs-agent--hand-out held)
            (setq romacs-agent--held nil done t)
            (romacs-agent--run-held
             (append (reverse (nth 1 held))
                     (mapcar (lambda (session) (lambda () (romacs-agent--changed session))) (reverse (nth 0 held))))))
        (unless done
          (let ((inhibit-quit t))
            (setf (nth 3 held) nil)
            (when (zerop romacs-agent--admitting) (romacs-agent--release-later))))))))

(declare-function romacs-agent-summary--retime "romacs-agent-summary" (session))

(defun romacs-agent--changed (session)
  "Tell SESSION's views its state changed where no harness event says so
\(a turn launched, a selection armed or in effect, its options set, its
connection gone, its last turn seen): a `changed' event, as settling is
a `settled' one, so every view follows one stream of events.  Whatever
writes a field a view shows outside `romacs-agent--raise' calls this
after the write.  While drafts are admitted and answered, it is said
once, after their answers (`romacs-agent--held'); its summary is stale
at once."
  (romacs-agent--summary-stale (romacs-agent-id session))
  (if romacs-agent--held
      (cl-pushnew session (car romacs-agent--held))
    (romacs-agent--raise session (list :type 'changed))))

(autoload 'romacs-agent-summary "romacs-agent-summary"
  "Session ID's state as plain data, what its views read of it.

\(fn ID &optional SOURCE)")

(defun romacs-agent-get (id &optional row-only)
  "The session ID names, loaded from its record the first time it is asked
for when this process does not have it loaded yet (one a start left a row,
or has not reached): every caller that names a session by its id gets it.
With ROW-ONLY, read the store's row for an unloaded session without
loading its records or attaching.  Nil when none is recorded."
  (or (gethash id romacs-agent--sessions)
      (if row-only (romacs-agent-index-session id) (romacs-agent-load-session id))))

(defun romacs-agent--reparent (session parent wake)
  "Make session id PARENT SESSION's parent, its ends waking it by WAKE:
in its options, its manifest (what a restart and the rows read) and the
lookup tables.  The client request id it was started by was its old
parent's, and goes."
  (romacs-agent--unindex session)
  (romacs-agent--set-options
   session (append (list :parent parent :wake wake)
                   (romacs-agent--without (romacs-agent-options session) '(:parent :wake :request))))
  (romacs-agent--index session))

(defun romacs-agent-requested (parent request)
  "The session PARENT started with client request id REQUEST, or nil;
loaded if a start left it a row."
  (when-let* ((id (or (gethash (cons parent request) romacs-agent--requests)
                      (run-hook-with-args-until-success 'romacs-agent-requested-functions parent request))))
    (romacs-agent-get id)))

(defun romacs-agent--ensure-attached (id)
  "Attach session ID to its supervisor if available.
Return non-nil if there is an attachment connection after the attempt."
  (when-let* ((session (romacs-agent-loaded id)))
    (and (not (romacs-agent-cancelled session))
         (file-exists-p (romacs-agent-host-socket session))
         (processp (romacs-agent--attach session 0)))))

(defun romacs-agent--set-options (session options)
  "Make OPTIONS SESSION's, in its manifest too.  Out of plan mode, it
offers no plan to proceed with."
  (setf (romacs-agent-options session) options)
  (unless (plist-get options :plan) (setf (romacs-agent-plan-offer session) nil))
  (romacs-agent--manifest-put session "options" (romacs-agent--options-object options))
  (romacs-agent--changed session))

(defun romacs-agent--mode-seen (session mode)
  "SESSION's harness says it is in permission MODE.  Live only (on a
replay the options are already the last word): gone into plan mode of
its own, the session is in plan mode; in plan mode, the mode to go back
to is first known."
  (let ((before (romacs-agent-permission-mode session)) (options (romacs-agent-options session)))
    (setf (romacs-agent-permission-mode session) mode)
    (when (romacs-agent--live-p session)
      (cond ((and (equal mode "plan") (not (plist-get options :plan)))
             (romacs-agent--set-options
              session (append (list :plan t) (and before (not (equal before "plan")) (list :plan-from before)) options)))
            ((and (plist-get options :plan) (not (plist-get options :plan-from)) mode (not (equal mode "plan")))
             (romacs-agent--set-options session (append (list :plan-from mode) options)))))))

(defun romacs-agent--check-mode-relaunch (session mode)
  "Refuse a mode relaunch of SESSION to MODE while held, selecting, or busy."
  (when (or (romacs-agent--held-p session) (romacs-agent-pending-selection session))
    (user-error "Session %s is switching, rolling back, or renewing: switch mode after" (romacs-agent-title session)))
  (unless (romacs-agent--harness-free-p session)
    (user-error "Session %s is busy: switch to %s once this turn ends" (romacs-agent-title session) mode)))

(defun romacs-agent-set-mode (session mode)
  "Switch SESSION to harness permission MODE (one of `romacs-agent-modes').
Switching to \"plan\" delegates to `romacs-agent-set-plan' so the prior
mode is kept; any other mode leaves plan mode and asks the driver's
`:set-mode' to apply it live, relaunch the harness when required, or take
effect on the next turn."
  (let* ((modes (romacs-agent-modes session))
         (entry (and modes (assoc mode modes))))
    (when (and modes (not entry))
      (user-error "Mode %s is not offered by %s" mode (romacs-agent-harness session)))
    (if (equal mode "plan")
        (romacs-agent-set-plan session t)
      (let* ((options (romacs-agent-options session))
             (was-plan (plist-get options :plan))
             (now (romacs-agent-permission-mode session)))
        (unless (and (not was-plan) (equal mode now) (equal mode (plist-get options :mode)))
          (romacs-agent--check-note session)
          (let* ((setter (romacs-agent--harness-get session :set-mode))
                 (plan-fn (and was-plan (not setter) (romacs-agent--harness-get session :plan)))
                 (live (process-live-p (romacs-agent-connection session)))
                 (action (cond (setter (funcall setter session mode))
                               (plan-fn (funcall plan-fn session nil mode))))
                 (relaunch (and live (eq action 'restart))))
            (when relaunch (romacs-agent--check-mode-relaunch session mode))
            (romacs-agent--set-options
             session (append (list :mode mode) (romacs-agent--without options '(:plan :plan-from :mode))))
            (when (and live (hash-table-p action)) (romacs-agent--line session action))
            (let ((label (or (and entry (plist-get (cdr entry) :label)) mode)))
              (romacs-agent--note session (romacs-mcp--object "type" "mode" "mode" mode "label" label)))
            (when relaunch (romacs-agent--relaunch session))))))))

(defun romacs-agent-set-plan (session on)
  "Put SESSION in its harness's own plan mode when ON, else back in the
mode it had: what plan mode lets it do is the harness's to say.  A
harness running takes it now (its driver's :plan), else at its next
launch."
  (let* ((options (romacs-agent-options session))
         (now (romacs-agent-permission-mode session))
         ;; The mode to go back to: never plan itself, unknown till the
         ;; harness says (`mode' events fill it in).
         (from (or (plist-get options :plan-from) (and now (not (equal now "plan")) now)
                   (plist-get options :mode))))
    (unless (eq (and (plist-get options :plan) t) (and on t))
      ;; Its note able to go first: never the option changed and its note lost.
      (romacs-agent--check-note session)
      (romacs-agent--set-options
       session (append (and on (list :plan t)) (and on from (list :plan-from from))
                       (romacs-agent--without options '(:plan :plan-from))))
      (when-let* ((line (romacs-agent--harness-get session :plan))
                  ((process-live-p (romacs-agent-connection session)))
                  (object (funcall line session on from)))
        (romacs-agent--line session object))
      (romacs-agent--note session (romacs-mcp--object "type" "plan" "on" (if on t :false))))))

(defun romacs-agent-proceed (id seq)
  "Proceed with the plan session ID offers, its event's SEQ: it leaves
plan mode (`romacs-agent-set-plan'), and its next message carries the
plan out.  Refused unless SEQ is the plan it offers
\(`romacs-agent-plan-offered'): asked first of its row while it is not
loaded, so a stale SEQ loads nothing, then of its loaded record once
every record of it is folded in (`romacs-agent--read-through-p'): an offer
its row or kept state still names may since be replaced, proceeded with
or taken back."
  (cl-flet ((offered (session)
              (unless (and seq session (eql seq (romacs-agent-plan-offered session)))
                (user-error "That plan is no longer offered"))
              session))
    (offered (romacs-agent-get id t))
    (let ((session (romacs-agent-get id)))
      (unless (and session (romacs-agent--read-through-p session))
        (user-error "Its records are still being read: try again once it has caught up"))
      (romacs-agent-set-plan (offered session) nil))))

(defun romacs-agent--answer-unasked (session id)
  "Allow SESSION's request ID that no user is asked, under the `allow'
policy: only while it still waits.  Romacs denies nothing on its user's
behalf: what it does not allow waits on the user."
  (when (and (romacs-agent--live-p session) (gethash id (romacs-agent-approvals session))
             (not (romacs-agent--user-answers-p session id)))
    (condition-case err
        (romacs-agent-respond session id t nil 'policy)
      (error (message "Romacs could not answer %s: %s" id (error-message-string err))))))

(defun romacs-agent-doing (session)
  "What SESSION does now, from its own facts: `waiting' while it says so
or a live request of it is its user's to answer
\(`romacs-agent--user-answers-p'), `working' while it starts or runs a
turn (unless parked waiting on background workers), `failed' when idle
after a turn that failed (until the next), else `idle'.  A chat's
separator says it (`romacs-agent-log--doing')."
  (let ((state (romacs-agent-state session)))
    (cond ((or (eq state 'waiting-approval)
               (cl-loop for id being the hash-keys of (romacs-agent-approvals session)
                        thereis (romacs-agent--user-answers-p session id)))
           'waiting)
          ((and (memq state '(starting running)) (not (romacs-agent--background-waiting-p session))) 'working)
          ((and (eq state 'idle) (romacs-agent-failed session)) 'failed)
          (t 'idle))))

(defun romacs-agent--allow-tool-calls (session)
  "Answer every request SESSION's harness waits on that no user is asked
\(`romacs-agent--answer-unasked'), when its records are the live ones:
what came while no editor was attached, or an answer lost with its
connection, is answered on catching up."
  (when (romacs-agent--live-p session)
    (dolist (id (hash-table-keys (romacs-agent-approvals session)))
      (romacs-agent--answer-unasked session id))))

;;; Places

;; Keep startup's probe available without loading this library.
;;;###autoload
(progn
  (defun romacs-agent--restore-at-startup ()
    "Schedule a restore at GUI startup when supervisors or obligations exist."
    (unless noninteractive
      (let ((root (romacs-agent--runtime-root)) (marks (romacs-agent--marks-dir)))
        (when (or (and (file-directory-p root) (file-expand-wildcards (concat root "*/host.sock")))
                  (and (file-directory-p marks) (romacs-agent--mark-files marks 1)))
          (run-at-time 0 nil (lambda () (require 'romacs-agent) (romacs-agent-restore-soon)))))))

  (add-hook 'after-init-hook #'romacs-agent--restore-at-startup)

  (defun romacs-agent--machines-at-startup ()
    "At GUI startup, take part with the other machines of
`romacs-agent-machines' when it names any (`romacs-agent-machines-start')."
    (when (and (not noninteractive) (bound-and-true-p romacs-agent-machines))
      (run-at-time 0 nil (lambda ()
                           (require 'romacs-agent-remote)
                           (romacs-agent-machines-start)))))

  (add-hook 'after-init-hook #'romacs-agent--machines-at-startup))

;; The endpoint harness relays reach.  A named server serves its own
;; name's socket (romacs-server.el); any other editor serves its own,
;; agents/editor/PID.sock.  Neither outlives its process, so a session's
;; relay names neither: it names the session's own route,
;; agents/route/KEY.sock, a link to the endpoint of the process attached to
;; that session.  Attachment is exclusive at the session's supervisor, so
;; exactly one live process leads each route, and the process attaching
;; after a restart (it restores at startup) leads it to itself.  Two
;; editors attached to different sessions each get their own sessions'
;; tools.  A relay an earlier build started names that editor's
;; romacs/session-PID/server.sock; the process attaching its session leads
;; that path to itself the same way.

(defun romacs-agent--own-socket ()
  "This editor's own endpoint, when it is no named server."
  (expand-file-name (format "editor/%d.sock" (emacs-pid)) (romacs-agent--runtime-root)))

(declare-function warm-restart-pending-file "warm-restart" (server))

(defun romacs-agent--relay-args (session)
  "The arguments of SESSION's relay (romacs-mcp, its harness's Romacs MCP
server): its route, its session, how long a call may take, and, for a
named server, where a restart of it says it is under way, so a call made
meanwhile waits for the successor rather than be refused."
  (append (list "--socket" (romacs-agent--route session) "--reconnect"
                "--session" (romacs-agent-id session)
                "--reply-timeout" (number-to-string romacs-agent-reply-timeout))
          (when-let* ((server (bound-and-true-p romacs-server-name))
                      ((require 'warm-restart nil t)))
            (list "--restart-pending" (warm-restart-pending-file server)))))

(defun romacs-agent--route (session)
  "The path SESSION's relays name: a link to its attached process's endpoint,
named by the session's id (its record's directory name)."
  (expand-file-name (format "route/%s.sock" (romacs-agent-id session)) (romacs-agent--runtime-root)))

(defun romacs-agent--sessions-base ()
  "Where earlier builds kept per-process endpoints: romacs/session-PID/."
  (expand-file-name "romacs/" (or (getenv "XDG_RUNTIME_DIR") temporary-file-directory)))

(defun romacs-agent--endpoint ()
  "This process's endpoint, started when first needed: a named server's,
else this editor's own."
  (unless romacs-mcp--socket
    (let ((own (romacs-agent--own-socket)))
      (romacs-agent--private-directory (file-name-directory own))
      (romacs-mcp-start own)))
  romacs-mcp--socket)

(defun romacs-agent--listening-p (socket)
  "Whether something answers at SOCKET, a link followed."
  (condition-case nil
      (progn (delete-process (make-network-process :name "romacs-agent-probe" :family 'local
                                                   :service socket :noquery t))
             t)
    ;; Refused, absent, or a path no socket can have: nothing answers.
    (error nil)))

(defun romacs-agent--lead (path)
  "Make PATH a link to this process's endpoint, replacing a link there
atomically (rename(2)).  Another node there (a socket) is left alone."
  (let ((temporary (format "%s.%d" path (emacs-pid))) (delete-by-moving-to-trash nil))
    (when (or (file-symlink-p path) (not (file-exists-p path)))
      (when (file-symlink-p temporary) (delete-file temporary))
      (make-symbolic-link (romacs-agent--endpoint) temporary)
      (rename-file temporary path t))))

(defun romacs-agent--legacy-relays (session)
  "The romacs/session-PID/ endpoints SESSION's relays name, from an
earlier build."
  (let ((sockets nil))
    (dolist (file '("mcp.json" "manifest.json"))
      (let ((path (expand-file-name file (romacs-agent-dir session))))
        (when (file-readable-p path)
          (with-temp-buffer
            (let ((coding-system-for-read 'utf-8)) (insert-file-contents path))
            (while (re-search-forward "[^\"\\]*/session-[0-9]+/server\\.sock" nil t)
              (push (match-string 0) sockets))))))
    (delete-dups sockets)))

(defun romacs-agent--socket-pid (socket)
  "The process number an editor's own SOCKET path carries."
  (and (string-match "/\\(?:session-\\([0-9]+\\)/server\\|editor/\\([0-9]+\\)\\)\\.sock\\'" socket)
       (string-to-number (or (match-string 1 socket) (match-string 2 socket)))))

(defun romacs-agent--own-directory-p (directory)
  "Whether DIRECTORY is a private directory of this user, not a link."
  (let ((attributes (file-attributes directory 'integer)))
    (and (eq (file-attribute-type attributes) t)
         (eql (file-attribute-user-id attributes) (user-uid))
         (equal (file-attribute-modes attributes) "drwx------"))))

(defun romacs-agent--stale-p (path)
  "Whether PATH is a socket of ours its process left (that process gone,
nothing listening) or a link of ours to nothing that answers."
  (let ((attributes (file-attributes path 'integer)))
    (and attributes (eql (file-attribute-user-id attributes) (user-uid))
         (or (stringp (file-attribute-type attributes))
             (string-prefix-p "s" (file-attribute-modes attributes)))
         (not (process-attributes (or (romacs-agent--socket-pid path) 0)))
         (not (romacs-agent--listening-p path)))))

(defun romacs-agent--route-here (session)
  "Lead SESSION's relay routes to this editor.
Keep live listeners on legacy paths and replace their stale sockets."
  (romacs-agent--private-directory (file-name-directory (romacs-agent--route session)))
  (romacs-agent--lead (romacs-agent--route session))
  (dolist (socket (romacs-agent--legacy-relays session))
    (when (and (romacs-agent--own-directory-p (file-name-directory socket))
               (not (equal (file-symlink-p socket) romacs-mcp--socket)))
      (let ((delete-by-moving-to-trash nil))
        (when (and (file-exists-p socket) (not (file-symlink-p socket)) (romacs-agent--stale-p socket))
          (delete-file socket))
        (when (or (not (file-exists-p socket)) (romacs-agent--stale-p socket))
          (romacs-agent--lead socket))))))

(defun romacs-agent--drop-relays (id)
  "Session ID is no longer attached here: its relays' connections to this
endpoint close, so they reconnect through its route to the process that
attaches it next."
  (dolist (peer (copy-sequence romacs-mcp--peers))
    (when (equal (process-get peer 'romacs-agent-session) id)
      (romacs-mcp--close peer))))

(defun romacs-agent-relay-claimed (id)
  "Lead loaded session ID's relays to this editor's endpoint."
  (when-let* ((session (romacs-agent-loaded id)))
    (romacs-agent--route-here session)))

(defun romacs-agent-relay-attached (id)
  "Lead session ID's relays here when its supervisor keeps the attachment.
Ignore an unloaded ID."
  (when-let* ((session (romacs-agent-loaded id)))
    (romacs-agent--route-here session)))

(defun romacs-agent-relay-detached (id)
  "Close session ID's relay connections so they reconnect through its route."
  (romacs-agent--drop-relays id))

(defun romacs-agent--kept (session process)
  "PROCESS's first line from SESSION's supervisor that is no refusal: the
attachment is kept (a refusal is the only line a refused attach gets, and
a kept one always gets one: the replay starts at the last record seen, or
the acknowledgement {\"attached\": ID} a supervisor sends).  SESSION's
relays lead here from now."
  (unless (process-get process 'romacs-agent-kept)
    (process-put process 'romacs-agent-kept t)
    (romacs-agent--summary-stale (romacs-agent-id session))
    (when (and (eq (romacs-agent-connection session) process) (process-live-p process))
      (romacs-agent-relay-attached (romacs-agent-id session)))))

(defun romacs-agent--attached-p (id)
  "Whether loaded session ID has a live, acknowledged supervisor connection.
When its chat moves to its own owner, read the session summary's
`:attached' here."
  (when-let* ((session (romacs-agent-loaded id)))
    (let ((connection (romacs-agent-connection session)))
      (and (process-live-p connection) (process-get connection 'romacs-agent-kept)))))

(defun romacs-agent--route-attached ()
  "Redirect attached sessions' relays to the new endpoint
\(a named server took over)."
  (maphash (lambda (id _) (when (romacs-agent--attached-p id) (romacs-agent-relay-claimed id)))
           romacs-agent--sessions))

(defun romacs-agent--sweep ()
  "Remove what ended processes left: routes of sessions gone, other
editors' own sockets, and earlier builds' romacs/session-PID/ directories
no session's relay names.  Only nodes of this user whose process is gone
and that nothing answers at."
  (let ((runtime (romacs-agent--runtime-root))
        (legacy (make-hash-table :test #'equal)) (delete-by-moving-to-trash nil))
    (maphash (lambda (_ session)
               (dolist (socket (romacs-agent--legacy-relays session)) (puthash socket t legacy)))
             romacs-agent--sessions)
    ;; A route whose session's record is gone: its record is made before
    ;; its route (romacs-agent--create, then the launch), so a session
    ;; another process is creating keeps its route.  One that still answers
    ;; stays too: a process with another state root sees no records at all.
    (let ((routes (expand-file-name "route/" runtime)))
      (when (romacs-agent--own-directory-p routes)
        (dolist (route (directory-files routes t "\\.sock\\'"))
          (unless (file-directory-p (expand-file-name (file-name-base route) (romacs-agent--state-root)))
            ;; Another HOME's process sees no record of a live session here.
            (when (and (file-symlink-p route) (romacs-agent--stale-p route)) (delete-file route))))))
    (let ((editor (expand-file-name "editor/" runtime)))
      (when (romacs-agent--own-directory-p editor)
        (dolist (socket (directory-files editor t "\\`[0-9]+\\.sock\\'"))
          (when (and (not (equal socket romacs-mcp--socket)) (romacs-agent--stale-p socket))
            (delete-file socket)))))
    (let ((base (romacs-agent--sessions-base)))
      (dolist (directory (and (file-directory-p base) (directory-files base t "\\`session-[0-9]+\\'")))
        (let ((socket (expand-file-name "server.sock" directory)))
          (when (and (romacs-agent--own-directory-p directory) (not (gethash socket legacy))
                     (not (process-attributes (romacs-agent--socket-pid socket))))
            (when (romacs-agent--stale-p socket) (delete-file socket))
            ;; Only an emptied directory: anything else in it is not ours.
            (unless (or (file-exists-p socket) (file-symlink-p socket))
              (ignore-errors (delete-directory directory)))))))))

;;; Choosing what a session runs on

(defun romacs-agent--picker-rows (&optional accounts)
  "The picker's rows: each harness's (`romacs-agent--instance-rows' of its
pool's selected account, its pool their provider), the default's first; with
ACCOUNTS or `romacs-agent-pick-accounts', each enabled instance's."
  (if (or accounts romacs-agent-pick-accounts) (romacs-agent--account-rows)
    (let* ((default (plist-get (romacs-agent--configured (romacs-agent--default-provider)) :harness))
           (harnesses (delete-dups (cl-loop for i in (romacs-agent-instances)
                                            when (plist-get i :enabled) collect (plist-get i :harness)))))
      (cl-loop for harness in (cons default (remq default harnesses))
               for instance = (romacs-agent-pool-pick harness)
               for label = (romacs-agent--harness-display harness)
               for group = (format "%s%s" label (if (eq harness default) "  default" ""))
               when instance
               append (mapcar (lambda (row) (cons (car row) (plist-put (plist-put (copy-sequence (cdr row)) :provider harness)
                                                                      :group group)))
                              (romacs-agent--instance-rows instance label (eq harness default)))))))

(defun romacs-agent--read-selection (ask-effort &optional accounts)
  "What a new session runs on, as (PROVIDER . OPTIONS): asked for when
more than one harness is enabled (with ACCOUNTS, account), or ASK-EFFORT.
Its effort is asked for with ASK-EFFORT; else it is the harness's own."
  (let* ((rows (romacs-agent--picker-rows accounts))
         ;; Rows come by instance: its first and last differ with several.
         (several (not (equal (plist-get (cdar rows) :provider) (plist-get (cdar (last rows)) :provider))))
         (fields (cdr (if (or ask-effort several)
                          (romacs-agent--pick-row (lambda () (romacs-agent--picker-rows accounts)))
                        (car rows))))
         (provider (plist-get fields :provider))
         (model (plist-get fields :model))
         (efforts (plist-get fields :efforts))
         (own (plist-get (if (symbolp provider) (romacs-agent-pool-pick provider) (romacs-agent--configured provider))
                         :effort))
         (effort (when (and efforts ask-effort)
                   (romacs-agent--read-effort efforts (if (member own efforts) own (plist-get fields :default-effort))))))
    (cons provider (append (and model (list :model model)) (and effort (list :effort effort))))))

;;; Writing to a harness

(defun romacs-agent--line (session object &optional journal)
  "Write OBJECT as one line to SESSION's harness; JOURNAL, when given, is
what the journal keeps of it: a message (`romacs-agent--input'), which
goes on the attachment the dispatcher checked only.  For a control line,
a detached session whose supervisor still runs is attached first; one
whose supervisor ended says so: it resumes with `romacs-agent-resume'."
  (let ((connection (romacs-agent-connection session))
        ;; The harness's line is text inside the envelope: serialized once.
        (line (concat (json-serialize
                       (if journal
                           (romacs-mcp--object "write" (romacs-agent--json object) "journal" (romacs-agent--json journal))
                         (romacs-mcp--object "write" (romacs-agent--json object))))
                      "\n")))
    (cond ((process-live-p connection) (process-send-string connection line))
          ;; A message never attaches (`romacs-agent--may-write-p').
          (journal (user-error "Session %s is not attached: its message waits" (romacs-agent-title session)))
          ;; A stopped supervisor leaves its socket: only a connection says it listens.
          ((and (file-exists-p (romacs-agent-host-socket session)) (processp (romacs-agent--attach session 0)))
           (process-send-string (romacs-agent-connection session) line))
          (t (romacs-agent--message-ended session)))))

;;; Per-turn harnesses

(defvar romacs-agent--parent-reply-line)
(declare-function romacs-agent-tools--wakes-p "romacs-agent-wake")

(defun romacs-agent--turn-answers-p (receiver message)
  "Whether RECEIVER's turn's reply answers MESSAGE: one from its parent,
which a successful reply wakes by RECEIVER's wake rule.  Under the rules
none and failure it does not, so a call answers the message."
  (and receiver (equal (plist-get message :kind) "parent")
       (plist-get (plist-get message :from) :session) (not (plist-get message :wake))
       (romacs-agent-tools--wakes-p receiver (list 0 "reply" nil))
       t))

(defun romacs-agent--message-reply-line (message &optional receiver)
  "The line saying how to answer MESSAGE, which RECEIVER gets, with its
own id or address filled in: never left for the receiver to guess.  One
channel each: the turn's reply when it reaches the sender
\(`romacs-agent--turn-answers-p'), else the call to make."
  (let* ((from (plist-get message :from))
         (address (plist-get from :address))
         (external (and address (romacs-agent--external-reply-line address receiver))))
    (cond ((romacs-agent--turn-answers-p receiver message)
           romacs-agent--parent-reply-line)
          (external external)
          ((plist-get from :session)
           (format "Reply to %s with romacs_task_reply(messageId=\"%s\", text=...)."
                   (if (plist-get message :wake) "this result" "this message")
                   (romacs-agent--attribute (plist-get message :id))))
          (t "Its sender is outside Romacs and has no reply route: it reads only your turn's reply."))))

(defun romacs-agent--message-envelope (message text &optional receiver)
  "TEXT as its harness reads it when it comes from another session:
wrapped in a <romacs-message> naming MESSAGE (`romacs-agent-make-message'),
then the line saying how RECEIVER answers it
\(`romacs-agent--message-reply-line').
The body cannot close the envelope early."
  (let* ((from (plist-get message :from)) (reply (plist-get message :in-reply-to)))
    (concat (format "<romacs-message id=\"%s\" kind=\"%s\" from=\"%s\""
                    (romacs-agent--attribute (plist-get message :id)) (romacs-agent--attribute (plist-get message :kind))
                    (romacs-agent--attribute (or (plist-get from :name) "unknown")))
            (if (plist-get from :session) (format " from-session=\"%s\"" (romacs-agent--attribute (plist-get from :session))) "")
            ;; Its user wrote it, in that session's chat.
            (if (plist-get from :by-user) " by-user=\"true\"" "")
            (if reply (format " in-reply-to=\"%s\"" (romacs-agent--attribute reply)) "")
            ">\n" (replace-regexp-in-string "</romacs-message" "<\\/romacs-message" text t t)
            "\n</romacs-message>\n" (romacs-agent--message-reply-line message receiver))))

(defun romacs-agent--messages-text (messages text &optional receiver)
  "What RECEIVER's harness reads of TEXT, the MESSAGES' delivery: each
message from another session in its envelope; a delegated task's results
\(each with :wake) TEXT as it is, its wakes, then a line saying how to
answer each."
  (if (cl-some (lambda (m) (plist-get m :wake)) messages)
      (concat text "\n\n" (mapconcat (lambda (m) (romacs-agent--message-reply-line m receiver)) messages "\n"))
    (mapconcat (lambda (m) (romacs-agent--message-envelope m (or (plist-get m :text) text) receiver)) messages "\n\n")))

(defun romacs-agent--prepare-prompt (text messages time &optional session)
  "Return (PROMPT . MESSAGES) for TEXT and MESSAGES stamped with TIME, the
prompt as SESSION's harness reads it."
  (let ((stamped (mapcar (lambda (m) (plist-put (plist-put (copy-sequence m)
                                                          :text (or (plist-get m :text) text))
                                               :time time))
                        messages)))
    (cons (if stamped (romacs-agent--messages-text stamped text session) text) stamped)))

(defun romacs-agent--limit-continuation (from to seq)
  "The message a session stopped at FROM's usage limit, its turn end SEQ,
goes on with on TO: the same account, its limit reset, or another its
conversation moved to.  All data, so kept across a restart; its own turn
\=(`romacs-agent--limit-continue'), which answers what the stopped turn
did; named by SEQ, so one made again for that limit is the same one."
  (romacs-agent-item
   (if (equal from to) "Your usage limit has reset; go on from where you were."
     (format "Your last turn stopped at %s's usage limit; you now run on %s, the same conversation. Go on from where you were."
             from to))
   :kind 'next :own romacs-agent--limit-continue :id (format "limit-continue-%d" seq)))

(defun romacs-agent--input-sent (session request answering)
  "Commit a written REQUEST to SESSION, with its ANSWERING message id."
  (when (plist-get request :brief)
    (setf (romacs-agent-brief session) nil))
  ;; The write can return before its echo.  A steer keeps its turn's owner.
  (cond ((not (romacs-agent--turn-under-way-p session))
         (setf (romacs-agent-state session) 'running
               (romacs-agent-answering session) answering
               (romacs-agent-own-turn session) (plist-get request :own))
         (romacs-agent--after-write "romacs-agent--changed" (lambda () (romacs-agent--changed session))))
        ((romacs-agent--background-waiting-p session)
         (when-let* ((clear (romacs-agent--harness-get session :clear-background-waiting)))
           (funcall clear session))
         (romacs-agent--after-write "romacs-agent--changed" (lambda () (romacs-agent--changed session)))))
  (romacs-agent--after-write "romacs-agent-input-functions"
                            (lambda () (romacs-agent--run-hook 'romacs-agent-input-functions
                                                               session (plist-get request :id)))))

(defun romacs-agent--input (session text &optional images messages own queued)
  "Write TEXT to SESSION's persistent harness, with the attached IMAGES.
MESSAGES, when given, are deliveries from other sessions.  OWN names a
prompt Romacs supplies.  QUEUED names the persisted queue entry.
The harness reads the delivery envelopes and any renewal brief.  The
journal keeps the original text, file paths, and metadata for replay.
Both encodings use the same request id and turn uuid."
  (let* ((romacs-agent--message-uuid (romacs-agent--uuid))
         (encode (romacs-agent--harness-get session :input))
         (images (romacs-agent--sendable-images images))
         (id (romacs-agent-request-id session))
         (record (funcall encode session text id))
         (prompt (romacs-agent--prepare-prompt text messages (float-time) session))
         (brief (and (or (not own) (equal own romacs-agent--renew-continuation))
                     (romacs-agent-brief session)))
         (request (list :id id :own own :queued queued :images images :messages (cdr prompt) :brief brief))
         ;; Resolve the parent before handing the request to the transport.
         (answering (romacs-agent--turn-answers own (cdr prompt) (romacs-agent-answering session)))
         (turn-uuid nil))
    (romacs-agent--decorate-input-record record request)
    (let ((wire (let ((romacs-agent--message-images images))
                  (funcall encode session (if brief (concat brief (car prompt)) (car prompt)) id))))
      (setq turn-uuid (romacs-agent--value (gethash "uuid" wire)))
      (romacs-agent--sent (lambda () (romacs-agent--line session wire record))))
    ;; Written: what fails after is said, never a failed write.
    (romacs-agent--after-write
     "romacs-agent--input-sent"
     (lambda ()
       (when (stringp turn-uuid)
         (puthash session turn-uuid romacs-agent--turn-uuids)
         (romacs-agent--romacs-log session (romacs-mcp--object "type" "sent" "request" id "uuid" turn-uuid)))
       (romacs-agent--input-sent session request answering)))))

(defun romacs-agent--turn (session text &optional images messages)
  "Run one turn of SESSION's per-turn harness on prompt TEXT with the
attached IMAGES; MESSAGES as `romacs-agent--input' says.  The supervisor
journals the prompt and gives it to the harness itself, so the turn goes
on whatever becomes of this server."
  (when messages
    ;; Its prompt's record is the supervisor's: the messages' go before
    ;; it, read with it (`romacs-agent--record').
    ;; Named by its prompt: only that prompt takes them (a launch that
    ;; failed leaves them to no later one).
    (pcase-let ((`(,prompt . ,messages) (romacs-agent--prepare-prompt text messages (float-time) session)))
      (romacs-agent--note session (romacs-mcp--object "type" "messages" "text" text
                                                      "prompt" (secure-hash 'sha1 prompt)
                                                      "messages" (vconcat (mapcar #'romacs-agent--message-json messages))))
      (setq text prompt)))
  (romacs-agent--check-session-config session)
  (let ((input (expand-file-name "input" (romacs-agent-dir session)))
        (images (romacs-agent--sendable-images images)))
    (let ((coding-system-for-write 'utf-8-unix))
      (write-region text nil input nil 'silent))
    (set-file-modes input #o600)
    (setf (romacs-agent-state session) 'starting)
    (romacs-agent--changed session)
    (setf (romacs-agent-journal-start session) (romacs-agent--journal-end session))
    (romacs-agent--launch session (let ((romacs-agent--message-images images)) (romacs-agent--argv session t))
                          input images)
    (romacs-agent--attach session romacs-agent--launch-tries)))

;;; Journal records

(defun romacs-agent--apply-input-event (session event)
  "Apply input EVENT to SESSION before telling its observers."
  (let* ((state (romacs-agent-driver-state session))
         (transition (romacs-agent--input-transition event (romacs-agent-input-seq session)
                                                    (romacs-agent-done-seq session) state
                                                    (romacs-agent--idle-compact-prompt session)
                                                    (romacs-agent-answering session)))
         (compacting (plist-get transition :compact-turn))
         (own (plist-get event :own)))
    (unless (eq compacting :absent)
      (setf (romacs-agent-driver-state session) (plist-put state :compact-turn compacting)))
    (when-let* ((messages (plist-get event :messages)))
      (romacs-agent--received session messages))
    (when (plist-get transition :begins)
      (setf (romacs-agent-answering session) (plist-get transition :answering)
            (romacs-agent-own-turn session) own))
    (setf (romacs-agent-state session) 'running
          (romacs-agent-activity session) nil
          (romacs-agent-turn-start session) (plist-get event :time)
          (romacs-agent-input-seq session) (plist-get transition :seq))
    (unless own
      (setf (romacs-agent-brief session) nil (romacs-agent-plan-offer session) nil)
      (when (romacs-agent-title-auto session)
        (romacs-agent--title-from session (plist-get event :text))))))

(defun romacs-agent--apply-completed-turn (session completed)
  "Apply COMPLETED to SESSION and keep its outcome for its parent."
  (let ((seq (plist-get completed :seq)))
    (romacs-agent--set-asks session nil)
    (romacs-agent--set-questions session nil)
    (setf (romacs-agent-state session) 'idle
          (romacs-agent-activity session) nil
          (romacs-agent-reply session) (plist-get completed :reply)
          (romacs-agent-failed session) (plist-get completed :failed)
          (romacs-agent-limited session) (plist-get completed :limited)
          (romacs-agent-turns session) (plist-get completed :turns)
          (romacs-agent-done-seq session) seq
          (romacs-agent-completed-seq session) seq
          (romacs-agent-interrupted session) nil
          (romacs-agent-context-window session) (plist-get completed :context-window)
          (romacs-agent-cost session) (plist-get completed :cost))
    (romacs-agent--note-end session)))

(defun romacs-agent--complete-turn (session event)
  "Finish SESSION's turn from EVENT, then schedule any waiting work."
  (let* ((provider (romacs-agent-provider session))
         (room (and (plist-get event :limit) (not (romacs-agent--replay-copy-p session))
                    (romacs-agent-room-of provider)))
         (before (list :turns (romacs-agent-turns session) :provider provider
                       :model (romacs-agent-model session)
                       :context-window (romacs-agent-context-window session)
                       :cost (romacs-agent-cost session) :limited (romacs-agent-limited session)
                       :attempt-provider (romacs-agent--attempt-provider session))))
    (romacs-agent--apply-completed-turn session (romacs-agent--completed-turn before event room))
    ;; Seen live only: a replay's, a copy's or a worker's fold says nothing now.
    (when (romacs-agent--live-p session)
      (romacs-agent--sign-in-seen session event)))
  ;; In a persistent harness the selection applies before the queued message.
  (when (and (or (romacs-agent-queue session) (romacs-agent-pending-selection session))
             (not (romacs-agent--per-turn-p session))
             (process-live-p (romacs-agent-connection session)))
    (run-at-time 0 nil #'romacs-agent--settle session)))

(defun romacs-agent--sign-in-seen (session event)
  "A live turn end (EVENT) says whether the instance SESSION's run was
launched on (`romacs-agent--attempt-provider') takes the login it was
launched with (`romacs-agent--attempt-stamp'; an unknown one says
nothing): refused, it is kept so (`romacs-agent-sign-in-refuse'); gone
through, a refusal of that login is kept no more
\(`romacs-agent-sign-in-holds')."
  (let ((provider (romacs-agent--attempt-provider session)) (stamp (romacs-agent--attempt-stamp session)))
    (when stamp
      (cond ((eq (plist-get event :failure) 'authentication)
             (romacs-agent-sign-in-refuse provider stamp (or (plist-get event :reason) (plist-get event :text))))
            ((not (plist-get event :error))
             (romacs-agent-sign-in-holds provider stamp))))))

(defun romacs-agent--apply-session-event (session event)
  "Apply the harness identity and permission mode in EVENT to SESSION."
  (let ((native (plist-get event :harness-session))
        (before (romacs-agent-harness-session session)))
    (setf (romacs-agent-model session) (or (plist-get event :model) (romacs-agent-model session))
          (romacs-agent-harness-session session) native
          (romacs-agent-state session) 'running)
    (when (and native (not (equal native before)))
      (condition-case err
          (romacs-agent--put-harness-session session native)
        (file-error (message "Could not keep the harness session for %s: %s"
                             (romacs-agent-id session) (error-message-string err))))))
  (when-let* ((mode (plist-get event :permission-mode)))
    (romacs-agent--mode-seen session mode)))

(defun romacs-agent--apply-selection-event (session event)
  "Apply the selection in EVENT to SESSION: another account leaves its limit."
  (let* ((before (plist-get event :from))
         (after (plist-get event :to))
         (model (plist-get after :model)))
    (unless (equal model (plist-get before :model))
      (setf (romacs-agent-context-window session) nil))
    (unless (equal (plist-get after :provider) (plist-get before :provider))
      (setf (romacs-agent-limited session) nil))
    (when model (setf (romacs-agent-model session) model))))

(defun romacs-agent--run-attempt (_session event)
  "What the run EVENT starts knows of its attempt's sign-in: its note's
instance and credentials stamp (`romacs-agent--run-note'), else nothing."
  (when-let* ((credentials (plist-get event :credentials))
              ((stringp credentials))
              (time (romacs-agent--time-of-text (plist-get event :stamp))))
    (list :credentials-stamp (cons credentials time) :credentials-provider (plist-get event :provider))))

(defun romacs-agent--apply-run-event (session event)
  "Start SESSION's run from EVENT on the currently defined driver: its
harness's, the one EVENT names when it does (`romacs-agent-switch-harness')."
  (when-let* ((harness (plist-get event :harness))) (setf (romacs-agent-harness session) harness))
  (setf (romacs-agent-driver session) nil
        (romacs-agent-renewing session) nil
        (romacs-agent-driver-state session)
        (apply #'romacs-agent--driver-anew session :run (plist-get event :seq) (romacs-agent--run-attempt session event))
        (romacs-agent-permission-mode session) nil
        (romacs-agent-startup-pending session) nil))

(defun romacs-agent--apply-approval-event (session event)
  "Register what the user must answer in EVENT or arrange the policy reply."
  (let ((id (plist-get event :request-id)))
    (if (romacs-agent--auto-answer-p session event)
        (when (romacs-agent--live-p session)
          (run-at-time 0 nil #'romacs-agent--answer-unasked session id))
      (romacs-agent--set-asks session (cons id (romacs-agent-asks session)))
      (when (plist-get event :questions)
        (romacs-agent--set-questions session (cons id (romacs-agent-questions session))))
      (setf (romacs-agent-state session) 'waiting-approval))))

(defun romacs-agent--apply-answered-event (session id)
  "Remove request ID from SESSION's pending user answers."
  (let ((remaining (remove id (romacs-agent-asks session))))
    (romacs-agent--set-asks session remaining)
    (romacs-agent--set-questions session (remove id (romacs-agent-questions session)))
    (setf (romacs-agent-state session) (if remaining 'waiting-approval 'running))))

(defun romacs-agent--apply-unstarted-event (session event)
  "Record the failure to launch SESSION from EVENT."
  (setf (romacs-agent-state session) 'unstarted (romacs-agent-failed session) t
        (romacs-agent-reply session) (plist-get event :text)
        (romacs-agent-done-seq session) (plist-get event :seq))
  (romacs-agent--note-end session))

(declare-function romacs-agent-tools--forget-ask "romacs-agent-wake" (session request-id))

(defun romacs-agent--apply-exit-event (session event)
  "End SESSION's run from EVENT and keep any failed turn for its parent."
  (setf (romacs-agent-driver-state session) (romacs-agent--driver-anew session)
        (romacs-agent-startup-pending session) nil)
  (maphash (lambda (id _) (romacs-agent-tools--forget-ask session id)) (romacs-agent-approvals session))
  (clrhash (romacs-agent-approvals session))
  (let ((transition (romacs-agent--exit-transition event (romacs-agent-state session)
                                                   (romacs-agent-input-seq session)
                                                   (romacs-agent-completed-seq session)
                                                   (romacs-agent--per-turn-p session))))
    (setf (romacs-agent-interrupted session) (plist-get transition :interrupted))
    (when-let* ((failure (plist-get transition :failure)))
      (setf (romacs-agent-failed session) t
            (romacs-agent-reply session) failure
            (romacs-agent-done-seq session) (plist-get transition :seq))
      (romacs-agent--note-end session)))
  (setf (romacs-agent-state session) (romacs-agent--ended-state session)))

(defun romacs-agent--apply-mode-refused (session event)
  "Clear a refused plan or permission mode from SESSION's options when live."
  (when (romacs-agent--live-p session)
    (let ((options (romacs-agent-options session)))
      (pcase (plist-get event :type)
        ('plan-refused (romacs-agent--set-options session (romacs-agent--without options '(:plan :plan-from))))
        ('mode-refused
         (let ((refused (plist-get event :mode)))
           (when (or (null refused) (equal (plist-get options :mode) refused))
             (romacs-agent--set-options session (romacs-agent--without options '(:mode))))))))))

(defun romacs-agent--apply-event (session event)
  "Apply a public EVENT to SESSION."
  (pcase (plist-get event :type)
    ('session (romacs-agent--apply-session-event session event))
    ('usage (setf (romacs-agent-context-used session) (plist-get event :context-used)))
    ('incoming (setf (romacs-agent-incoming session)
                     (list :text (plist-get event :text) :prompt (plist-get event :prompt)
                           :messages (plist-get event :messages))))
    ('cache (romacs-agent--apply-driver-state
             session (list :cache-expires
                           (and (plist-get event :ttl) (plist-get event :time)
                                (+ (plist-get event :time) (plist-get event :ttl))))))
    ('renewed (when (and (plist-get event :switch)
                         (> (or (romacs-agent-input-seq session) 0) (romacs-agent-completed-seq session)))
                ;; A turn the old harness was cut off in is left with it:
                ;; the new one has no such turn to finish or steer.
                (setf (romacs-agent-input-seq session) nil (romacs-agent-interrupted session) nil))
              (setf (romacs-agent-harness-session session) (plist-get event :to)
                    ;; A cleared conversation has no brief to carry.
                    (romacs-agent-brief session) (let ((brief (plist-get event :brief)))
                                                   (and (stringp brief) (not (string-empty-p brief)) brief))
                    (romacs-agent-renewing session) (or (plist-get event :seq) t)))
    ('forked (setf (romacs-agent-options session)
                   (plist-put (copy-sequence (romacs-agent-options session))
                              :forked (list (plist-get event :from) (plist-get event :seq-from)))))
    ('selection (romacs-agent--apply-selection-event session event))
    ('run (romacs-agent--apply-run-event session event))
    ('handshake (romacs-agent--apply-driver-state session (plist-get event :state)))
    ('input (romacs-agent--apply-input-event session event))
    ;; A plan offered to proceed with is a fact of the session, kept with
    ;; it: a replayed one counts, as a restart brings it back.
    ('plan (when (and (plist-get event :proceed) (plist-get (romacs-agent-options session) :plan))
             (setf (romacs-agent-plan-offer session) (plist-get event :seq))))
    ('plan-switch (unless (plist-get event :on) (setf (romacs-agent-plan-offer session) nil)))
    ;; A rollback takes the offered plan back with its turns.
    ('rolled-back (setf (romacs-agent-plan-offer session) nil))
    ('approval (romacs-agent--apply-approval-event session event))
    ('mode (romacs-agent--mode-seen session (plist-get event :permission-mode)))
    ('tool (when (and (eq (plist-get event :state) 'started) (not (plist-get event :parent)))
             (setf (romacs-agent-activity session) (plist-get event :name))))
    ((or 'plan-refused 'mode-refused) (romacs-agent--apply-mode-refused session event))
    ('answered (romacs-agent--apply-answered-event session (plist-get event :request-id)))
    ('rate-limit (when (romacs-agent-caught-up session) (romacs-agent--note-room session event)))
    ('done (romacs-agent--complete-turn session event))
    ('unstarted (romacs-agent--apply-unstarted-event session event))
    ('exit (romacs-agent--apply-exit-event session event))))

(defun romacs-agent--raise (session event)
  "Apply EVENT to SESSION's state and give it to the event functions.
A usage report is no activity of SESSION's: a session asked its
account's usage while idle stays as idle (its reaper, its place on the
board).  SESSION's summary is made again when next read, except after a
stream's increment (`romacs-agent--increments'), which only retimes it."
  (when-let* ((time (plist-get event :time))
              ((not (eq (plist-get event :type) 'rate-limit))))
    (setf (romacs-agent-last-time session) time))
  (romacs-agent--apply-event session event)
  (if (memq (plist-get event :type) romacs-agent--increments)
      (romacs-agent-summary--retime session)
    (romacs-agent--summary-stale (romacs-agent-id session)))
  (romacs-agent--run-hook 'romacs-agent-event-functions session event))

(defun romacs-agent--title-from (session text)
  "Name SESSION, whose title was generated, after its first prompt TEXT."
  (let ((line (romacs-agent--task-line text)))
    (unless (string-empty-p line)
      (setf (romacs-agent-title session) (truncate-string-to-width line 60 nil nil t)
            (romacs-agent-title-auto session) nil)
      (romacs-agent--update-manifest session))))

(declare-function romacs-agent-ui--batch "romacs-agent-ui" ())

(defun romacs-agent-rename (id title)
  "Name session ID TITLE, its own name from now on, in its manifest and
its row too; its views follow."
  (let ((session (or (romacs-agent-get id) (user-error "No session %s" id))))
    (setf (romacs-agent-title session) title (romacs-agent-title-auto session) nil)
    ;; Those of a session not loaded read its row: drawn again once it says it.
    (romacs-agent--update-manifest session #'romacs-agent-ui--batch)
    (romacs-agent--changed session)
    (romacs-agent-ui--batch)))

(defun romacs-agent-mark-seen (session)
  "SESSION's last turn end has been shown, in its manifest too."
  (unless (eql (romacs-agent-seen-seq session) (romacs-agent-done-seq session))
    (setf (romacs-agent-seen-seq session) (romacs-agent-done-seq session))
    (romacs-agent--manifest-put session "seenSeq" (romacs-agent-seen-seq session))
    (romacs-agent--changed session)))

(defun romacs-agent--seen-caught-up (session)
  "SESSION was recorded before its turn ends were kept as seen: what it
caught up with counts as seen, not news."
  (unless (romacs-agent-seen-seq session) (romacs-agent-mark-seen session)))

(defun romacs-agent--keep-settlement (session undo)
  "Keep SESSION's settlement in its manifest and record."
  (let ((seen (romacs-agent-done-seq session))
        (settled (unless undo romacs-agent--inactive-settlement))
        (copy (romacs-agent--replay-copy-p session)))
    (apply #'romacs-agent--manifest-put session "seenSeq" seen "settledSeq" (or settled :null)
           (when settled (list "resumeAt" :null "switch" :null)))
    (setf (romacs-agent-seen-seq session) seen
          (romacs-agent-settled-seq session) settled)
    (when (and settled (not copy)) (romacs-agent-mark (romacs-agent-id session) 'resume nil))))

(defvar romacs-agent--quiet)

(defun romacs-agent-settle (session &optional undo)
  "Settle SESSION until explicitly brought back, or bring it back with UNDO.
Settled, it no longer goes on from a usage limit: that message goes."
  (romacs-agent--keep-settlement session undo)
  (unless undo
    (dolist (item (cl-remove romacs-agent--limit-continue (romacs-agent-queue session)
                             :key #'romacs-agent-item-own :test-not #'equal))
      (romacs-agent--dequeue session item)))
  (when (and (not undo) (not (eq (plist-get (romacs-agent-pending-selection session) :state) 'resuming)))
    (romacs-agent--cancel-select session)
    (setf (romacs-agent-pending-selection session) nil))
  ;; Its views follow, as they follow its events.
  (romacs-agent--raise session (list :type 'settled)))

(defun romacs-agent-settle-recorded (id &optional undo)
  "Settle the thread ID without loading it, or bring it back with UNDO.
What is asked is done, whatever the thread says now: a view passes what
the user saw, never a toggle of state that may be a moment ahead of its
draw.  Return nil when the thread is gone."
  (let* ((live (gethash id romacs-agent--sessions))
         (session (or live (romacs-agent-index-session id))))
    (when (and session (or live (file-readable-p (expand-file-name "manifest.json" (romacs-agent-dir session)))))
      (if live (romacs-agent-settle live undo)
        (romacs-agent--keep-settlement session undo)
        (unless undo (remhash id romacs-agent--quiet))
        (romacs-agent--raise session (list :type 'settled))
        (when (and undo (not (gethash id romacs-agent--sessions)))
          (romacs-agent--unloaded-p (romacs-agent-dir session))))
      t)))

(defun romacs-agent--note-end (session)
  "Keep SESSION's turn end for its parent, when it has one.
Exclude Romacs's maintenance turns, but report work after a handoff or a
usage limit.
Each end is (SEQ RESULT FAILED ANSWERS), ANSWERS the id of the message
the turn began with."
  (when (and (plist-get (romacs-agent-options session) :parent)
             (romacs-agent--work-turn-p (romacs-agent-own-turn session)))
    (push (list (romacs-agent-done-seq session) (romacs-agent-reply session) (romacs-agent-failed session)
                (romacs-agent-answering session))
          (romacs-agent-ends session))))

(defun romacs-agent--apply-record-event (session event &optional next)
  "Apply EVENT's bookkeeping and return its public event, if any.
SESSION owns the bookkeeping.  NEXT names the parent of a streamed delta."
  (pcase (plist-get event :type)
    ('record-state (romacs-agent--apply-record-state session (plist-get event :state) (plist-get next :parent)) nil)
    ('record-status (list :type 'status :text (romacs-agent--format-record-status event)))
    ('cwd (romacs-agent--apply-cwd-event session event))
    ('selection-ack
     (romacs-agent--select-answered session (plist-get event :request-id) (plist-get event :ok))
     nil)
    ('model-inventory
     (when (romacs-agent--live-p session)
       (romacs-agent--keep-models (romacs-agent--instance (romacs-agent-provider session)
                                                         (romacs-agent-harness session))
                                  (plist-get event :models)))
     nil)
    ('approval
     (if-let* ((wire (plist-get event :approval-wire)))
         (progn
           (puthash (plist-get event :request-id) wire (romacs-agent-approvals session))
           (romacs-agent--without event '(:approval-wire)))
       event))
    ('approval-withdrawn
     (let ((id (plist-get event :request-id)))
       (remhash id (romacs-agent-approvals session))
       (romacs-agent-tools--forget-ask session id))
     nil)
    ('answered
     (remhash (plist-get event :request-id) (romacs-agent-approvals session))
     event)
    ('tool
     (when (eq (plist-get event :state) 'started)
       (puthash (plist-get event :id) (or (plist-get event :parent) t) (romacs-agent-tools session)))
     event)
    ((or 'done 'exit)
     (romacs-agent--retire-parser-ids session (eq (plist-get event :type) 'exit))
     event)
    (_ event)))

(defun romacs-agent--apply-record-events (session events)
  "Apply EVENTS' bookkeeping before notifying SESSION's observers.
Return the public events in their original order."
  (cl-loop for (event . rest) on events
           for public = (romacs-agent--apply-record-event session event (car rest))
           when public collect public))

(defun romacs-agent--deliver-record-events (session events seq time)
  "Deliver EVENTS in order, annotated with record SEQ and TIME."
  (cl-loop for (event . rest) on events
           do (romacs-agent--raise session (append event (list :seq seq :last (null rest) :time time)))))

(defun romacs-agent--after-record (session _seq _ends)
  "Advance a caught-up SESSION after a journal record."
  (when (romacs-agent-caught-up session)
    (romacs-agent--step session)
    (when (eq (romacs-agent-loaded (romacs-agent-id session)) session)
      (romacs-agent--dispatch-soon session))))

(defun romacs-agent--record (session record)
  "Apply one journal RECORD of SESSION.
The original session acknowledges held notes during catch-up."
  (romacs-agent--held-echoed session record)
  (let ((seq (gethash "seq" record)))
    (when (and (integerp seq) (gethash session romacs-agent--unplaced))
      (romacs-agent--place session (romacs-agent--harness-at session seq)))
    (when (and (integerp seq) (> seq (romacs-agent-seq session)))
      (setf (romacs-agent-seq session) seq)
      (let ((cursor (romacs-agent--record-cursor record))
            (input (gethash "in" record :absent)))
        (when cursor
          (romacs-agent--apply-driver-state session cursor))
        (unless (eq input :absent)
          (romacs-agent--record-echo session input))
        (let* ((decoded (romacs-agent--record-events session record input))
               (events (romacs-agent--apply-record-events session decoded))
               (time (gethash "t" record))
               (ends (cl-some (lambda (event) (memq (plist-get event :type) '(done exit))) events)))
          ;; Its bookkeeping (a request withdrawn) raises no event.
          (unless (romacs-agent--increments-only-p record cursor decoded)
            (romacs-agent--summary-stale (romacs-agent-id session)))
          (romacs-agent--deliver-record-events session events seq time)
          (romacs-agent--after-record session seq ends))))))

(defun romacs-agent--mark-ready (session)
  "Mark SESSION's driver ready and dispatch what was waiting for startup."
  (unless (plist-get (romacs-agent-driver-state session) :ready)
    (romacs-agent--apply-driver-state session '(:ready t))
    (let* ((before (romacs-agent-state session))
           (after (romacs-agent--ready-state before (romacs-agent-input-seq session)
                                             (romacs-agent-completed-seq session)))
           (became-idle (and (eq after 'idle) (not (eq before after)))))
      (when became-idle (setf (romacs-agent-state session) 'idle))
      (unwind-protect (romacs-agent--dispatch session)
        ;; The reply to startup and the first queued send share one view update.
        (when (and became-idle (eq (romacs-agent-state session) 'idle))
          (romacs-agent--changed session))))))

(defun romacs-agent--step (session)
  "Advance SESSION's driver after catch-up and the last line's journal echo."
  (when-let* (((romacs-agent--live-p session))
              (next (romacs-agent--harness-get session :next))
              ((not (romacs-agent-startup-pending session)))
              ((process-live-p (romacs-agent-connection session)))
              (step (funcall next session)))
    (if (eq step :ready)
        (romacs-agent--mark-ready session)
      (setf (romacs-agent-startup-pending session) (romacs-agent--step-id step))
      (romacs-agent--line session step))))

(defun romacs-agent--harness-at (session seq)
  "The harness SESSION's record SEQ ran under: the one its last run note
up to SEQ names, else the one its records began in; for a session that
never switched harness (`romacs-agent-switch-harness'), its own."
  (if-let* ((start (romacs-agent--switched-from session)))
      (or (when-let* ((record (romacs-agent--journal-last
                               session '("\"type\":\"run\"")
                               (lambda (record)
                                 (and (<= (gethash "seq" record 0) seq) (romacs-agent--note-p record "run")
                                      (stringp (gethash "harness" (gethash "note" record))))))))
            (intern (gethash "harness" (gethash "note" record))))
          (intern start))
    (romacs-agent-harness session)))

(declare-function romacs-agent-events-note-seq "romacs-agent-events" (session type end))

(defun romacs-agent-replay-copy (session from &optional harness)
  "A copy of SESSION to replay its records from place FROM into
\(`romacs-agent--scratch'), its harness's run as it was at FROM: the
seq of the last run note before it in the store, else the live
session's.  HARNESS, when given, is the one its first record ran under,
not looked for in its records (`romacs-agent--harness-at').  Every
reader of a session's history replays into one."
  (let ((scratch (romacs-agent--scratch session)))
    (when harness (romacs-agent--place scratch harness))
    (setf (romacs-agent-driver-state scratch)
          (list :run (or (and from (romacs-agent-events-p session) (romacs-agent-events-note-seq session "run" from))
                         (plist-get (romacs-agent-driver-state session) :run))))
    scratch))

(defun romacs-agent-replay-record (copy record)
  "Fold RECORD into COPY (`romacs-agent-replay-copy'), as a view's replay
does: nothing of the live session's is written (its manifest), nor, as
for any copy, let go (`romacs-agent--held-echoed')."
  (unless (romacs-agent--replay-copy-p copy)
    (error "Replay requires a copy of the session"))
  (romacs-agent--record copy record))

(defconst romacs-agent--events-page 2000
  "The seqs of SQLite's records `romacs-agent-events' reads at a time: each
page a short read, so a long replay holds no snapshot of the store.")

(defun romacs-agent-events (session &optional end from)
  "SESSION's journal as the events it raised, in order, replayed on a
copy (`romacs-agent--scratch'): SESSION is left as it is.  From place
FROM to place END (`romacs-agent--journal-end'), each when given.
Records in SQLite are read a page of seqs at a time
\(`romacs-agent--events-page')."
  (let* ((scratch (romacs-agent--scratch session)) (events nil)
         (romacs-agent-event-functions (list (lambda (_ event) (push event events))))
         (fold (lambda (record) (romacs-agent--record scratch record))))
    (if (not (romacs-agent-events-p session))
        (romacs-agent--read-journal session fold from end)
      ;; Its journal's records past them read at once.
      (let ((end (or end (romacs-agent--journal-end session))) (seam (car (romacs-agent-events-seam session))))
        (cl-loop for page from (or from 0) below (min end seam) by romacs-agent--events-page
                 do (romacs-agent--read-journal session fold page (min end seam (+ page romacs-agent--events-page))))
        (when (< (max (or from 0) seam) end)
          (romacs-agent--read-journal session fold (max (or from 0) seam) end))))
    (nreverse events)))

(defun romacs-agent-events-async (session then &optional batch fail)
  "Call THEN with SESSION's journal as the events it raised (as
`romacs-agent-events' gives them), replayed BATCH records (200 by default)
at a time between the editor's other work: a long journal never holds it,
and is read a slice at a time, never whole, as its records are when the
replay begins.  FAIL, when given, is called with the error's message
instead should reading or replaying fail in a step; else the error is
signalled."
  (let* ((scratch (romacs-agent--scratch session)) (events nil)
         ;; Its pages as they are now: what it gains meanwhile is not waited for.
         (pager (romacs-agent--journal-pager session))
         (offset 0) (lines nil) (step nil))
    (setq step (lambda ()
                 (let ((scheduled nil) (failed nil))
                   ;; Its pages let go of unless another step is to read them:
                   ;; done, or a quit or an error in this one.
                   (unwind-protect
                       (condition-case err
                           (progn
                             (let ((romacs-agent-event-functions (list (lambda (_ event) (push event events)))))
                               (dotimes (_ (or batch 200))
                                 (when (and (null lines) offset)
                                   (pcase (funcall (car pager) offset)
                                     (`(,read . ,next) (setq lines read offset next))
                                     (_ (setq offset nil))))
                                 (when lines
                                   (let ((record (ignore-errors (json-parse-string (pop lines) :object-type 'hash-table
                                                                                   :null-object :null :false-object :false))))
                                     (when (hash-table-p record) (romacs-agent--record scratch record))))))
                             (when (or lines offset)
                               (run-at-time 0 nil step)
                               (setq scheduled t)))
                         (error (if (not fail) (signal (car err) (cdr err))
                                  (setq failed t)
                                  (funcall fail (error-message-string err)))))
                     (unless scheduled (funcall (cdr pager))))
                   (unless (or scheduled failed) (funcall then (nreverse events))))))
    (funcall step)))

;; The journal reader below (this pager, `romacs-agent--read-journal-file'
;; and the `romacs-agent--journal-file-*' functions) reads a session's
;; journal.jsonl, as its host writes it.

(defun romacs-agent--journal-pager (session)
  "SESSION's records a page at a time, as they are now: (FETCH . CLOSE),
FETCH called with a place giving (LINES . NEXT) as
`romacs-agent--journal-lines' does, CLOSE when done."
  (if (romacs-agent-events-p session) (romacs-agent-events-pager session)
    (let* ((journal (expand-file-name "journal.jsonl" (romacs-agent-dir session)))
           (end (file-attribute-size (file-attributes journal))))
      (cons (lambda (offset) (and end (file-readable-p journal) (romacs-agent--journal-lines journal offset end)))
            #'ignore))))

(defun romacs-agent--journal-records (session)
  "SESSION's journal records, oldest first."
  (let ((records nil))
    (romacs-agent--read-journal session (lambda (record) (push record records)))
    (nreverse records)))

(defun romacs-agent--journal-last (session needles predicate)
  "The last record of SESSION's records that PREDICATE holds for, or nil.
Only a record holding one of NEEDLES, strings, is parsed: from SQLite
\(`romacs-agent-events-last') or a journal (`romacs-agent--journal-file-last')."
  (if-let* ((seam (romacs-agent-events-seam session)))
      (or (and (cdr seam) (romacs-agent--journal-file-last session needles predicate (cdr seam)))
          (romacs-agent-events-last session needles predicate (car seam)))
    (romacs-agent--journal-file-last session needles predicate)))

(defun romacs-agent--read-journal (session function &optional from end skip)
  "Call FUNCTION with each of SESSION's records, in order, from place FROM
\(a record's) when given, to place END (after a record) when given:
places as its records' readers give them (bytes of a journal, seqs of
SQLite, `romacs-agent-events-p'), passed on without looking inside.
SKIP, called in a buffer of the records read, one a line, returns a
function of a line's start and end, or nil: the lines it says yes to are
passed over, unparsed."
  (if-let* ((seam (romacs-agent-events-seam session)))
      ;; SQLite's records before its seam, then its journal's, places seqs still.
      (let ((floor (max (or from 0) (car seam))))
        (romacs-agent-events-read session function from (if end (min end (car seam)) (car seam)) skip)
        (when (and (cdr seam) (or (null end) (< floor end)))
          (romacs-agent--read-journal-file
           session (lambda (record)
                     (let ((seq (gethash "seq" record)))
                       (when (and (integerp seq) (>= seq floor) (or (null end) (< seq end))) (funcall function record))))
           (cdr seam) nil skip)))
    (romacs-agent--read-journal-file session function from end skip)))

(defun romacs-agent--filter (process frames)
  "Handle the records PROCESS's supervisor sent, FRAMES the lines read last
\(PROCESS is framed in lines, `romacs-agent--frame').  Lines wait in a
queue, oldest first; lines that come while records are handled (a
handler waiting on a process) wait behind them, so records are handled
once each, in the order they were sent; `romacs-agent--drain' handles
them, a turn's slice at a time: with one taken, the next is its timer's."
  (when frames
    (if (process-get process 'frames)
        (setcdr (process-get process 'frames-tail) frames)
      (process-put process 'frames frames))
    (process-put process 'frames-tail (last frames))
    (unless (process-get process 'drain-timer) (romacs-agent--drain process))))

(defun romacs-agent--frame (process)
  "Frame PROCESS, an attachment, in lines (`set-process-framing'), so its
filter is called with whole records: a long one costs its length."
  (set-process-framing process 'lines)
  process)

(defconst romacs-agent--drain-turn 0.025
  "Seconds of a supervisor's records the editor handles at a time: the
rest a turn of the command loop later.  An attachment's replay can hold
thousands of records, and is read as fast as it comes (a supervisor
whose writes block lets the attachment go).")

(defun romacs-agent--drain (process)
  "Handle PROCESS's whole lines waiting, `romacs-agent--drain-turn' seconds
of them, the rest from a timer (`romacs-agent--drain-later').  Never
inside itself.  Its end, once seen, waits for them
\(`romacs-agent--sentinel')."
  (when (romacs-agent--let-go-p process)
    ;; What replaced it is replayed them, from the last record seen.
    (process-put process 'frames nil)
    (process-put process 'frames-tail nil))
  (unless (process-get process 'draining)
    (process-put process 'draining t)
    (let ((until (+ (float-time) romacs-agent--drain-turn)))
      (unwind-protect
          (romacs-agent--filter-lines process until)
        (process-put process 'draining nil)
        ;; What is left goes on, however the slice ended (a quit in a handler).
        (when (or (romacs-agent--output-waits-p process) (process-get process 'ended))
          (romacs-agent--drain-soon process))))
    (when (and (process-get process 'ended) (not (romacs-agent--output-waits-p process)))
      (process-put process 'ended nil)
      (romacs-agent--sentinel process nil))))

(defun romacs-agent--output-waits-p (process)
  "Whether a line of PROCESS's output waits to be handled."
  (and (process-get process 'frames) t))

(defun romacs-agent--let-go-p (process)
  "Whether PROCESS is an attachment this editor let go: ended, and another
in its place (or none).  One its supervisor ended is its session's still
until its end is handled."
  (and (not (process-live-p process)) (not (process-get process 'notes-only))
       (not (eq (romacs-agent-connection (process-get process 'romacs-agent)) process))))

(defun romacs-agent--drain-soon (process)
  "`romacs-agent--drain' PROCESS from a timer, a turn of the command loop
from now, unless one is set."
  (unless (process-get process 'drain-timer)
    (process-put process 'drain-timer (run-at-time 0 nil #'romacs-agent--drain-later process))))

(defun romacs-agent--drain-later (process)
  "`romacs-agent--drain' PROCESS from its timer, which, unlike a filter,
keeps no match data of its own."
  (process-put process 'drain-timer nil)
  (save-match-data (romacs-agent--drain process)))

(defun romacs-agent--record-failed (session err)
  "Report ERR, raised handling one of SESSION's records, at once: in its
chat as an error line and in *Messages*, never left silent (a startup
answer not handled leaves its session starting)."
  (let ((text (format "Handling a record failed: %s" (error-message-string err))))
    (message "romacs-agent: %s: %s" (romacs-agent-id session) text)
    (with-demoted-errors "romacs-agent: reporting a record's failure: %S"
      (romacs-agent--raise session (list :type 'error :text text)))))

(defun romacs-agent--supervisor-attached (session process &optional record)
  "Finish SESSION's replay from PROCESS (with ack RECORD) and let work go."
  (romacs-agent--kept session process)
  (romacs-agent--send-held session process)
  (remhash session romacs-agent--reattaching)
  (let ((ring (romacs-agent--apply-ring-attached session process record)))
    (when (eq (romacs-agent-state session) 'detached)
      (setf (romacs-agent-state session)
            (or (car ring)
                (romacs-agent--attached-state (> (hash-table-count (romacs-agent-approvals session)) 0)
                                              (romacs-agent-input-seq session)
                                              (romacs-agent-completed-seq session))))
      (romacs-agent--raise session (list :type 'status :text "attached")))
    (when (cdr ring)
      (romacs-agent--raise session (cdr ring))))
  (setf (romacs-agent-caught-up session) t)
  (romacs-agent--run-hook 'romacs-agent-caught-up-functions session)
  (romacs-agent--seen-caught-up session)
  (romacs-agent--allow-tool-calls session)
  (romacs-agent--step session)
  (romacs-agent--dispatch session)
  (when (romacs-agent-pending-selection session)
    (romacs-agent--settle session)))

(defun romacs-agent--apply-attachment-record (session process record)
  "Handle RECORD from PROCESS, one of SESSION's attachment connections."
  (let ((notes-only (process-get process 'notes-only)))
    (pcase (romacs-agent--attachment-record-kind record notes-only)
      ('journal
       (unless notes-only (romacs-agent--kept session process))
       (romacs-agent--record session record))
      ('notes-refused (delete-process process))
      ('notes-attached
       (process-put process 'attached t)
       (romacs-agent--send-held session process)
       (romacs-agent--notes-written session))
      ('refused
       (romacs-agent--raise session (list :type 'error :text "another server is attached")))
      ('unexpected-notes-host
       ;; End the notes host so it releases the lock for the supervisor.
       (when (eq (romacs-agent-connection session) process)
         (setf (romacs-agent-connection session) nil))
       (delete-process process)
       (run-at-time 0.1 nil #'romacs-agent--attach session romacs-agent--launch-tries))
      ('attached (romacs-agent--supervisor-attached session process record)))))

(defun romacs-agent--filter-lines (process until)
  "Handle the lines waiting from PROCESS until time UNTIL, one at least,
each on its own: one whose handling signals is reported and the next
handled, so no error loses the records after it.  A line is taken off
before it is handled: a handler that exits nonlocally (a quit) leaves
the lines after it waiting."
  (let ((session (process-get process 'romacs-agent))
        ;; One line at least, whatever the turn's budget.
        (first t))
    (while (and (process-get process 'frames) (or first (< (float-time) until)))
      (setq first nil)
      (let* ((frames (process-get process 'frames))
             (line (car frames)))
        (process-put process 'frames (cdr frames))
        ;; Nothing waits: no record is kept by the queue's tail.
        (unless (cdr frames) (process-put process 'frames-tail nil))
        (let ((record (and (stringp line)
                           (ignore-errors
                             ;; JSON false and null are kept, so a tool's input
                             ;; written back (an approval) is the one the harness sent.
                             (json-parse-string (decode-coding-string line 'utf-8)
                                                :object-type 'hash-table :null-object :null :false-object :false)))))
          (condition-case err
              (romacs-agent--apply-attachment-record session process record)
            (error (romacs-agent--record-failed session err))))))))

(defun romacs-agent--sentinel (process _event)
  "PROCESS, an attachment, ended: once its records waiting are handled
\(`romacs-agent--drain'), its session is detached, or its run ends."
  (cond
   ((process-live-p process))
   ;; Its end comes after its records, as they were sent.
   ((or (process-get process 'draining) (romacs-agent--output-waits-p process))
    (process-put process 'ended t)
    (romacs-agent--drain-soon process))
   (t
    (let ((session (process-get process 'romacs-agent)))
      (when (eq (romacs-agent-connection session) process)
        ;; Ended before it acknowledged, the supervisor launched for it is
        ;; no longer awaited; what follows may launch the next.
        (remhash (romacs-agent-id session) romacs-agent--launched)
        (setf (romacs-agent-connection session) nil)
        (romacs-agent-relay-detached (romacs-agent-id session))
        ;; A run so short its supervisor left before answering the
        ;; attachment: its journal has what was not sent.
        (when (and (romacs-agent--per-turn-p session) (not (eq (romacs-agent-state session) 'idle)))
          (romacs-agent--caught-up-p session))
        (if (and (romacs-agent--per-turn-p session) (eq (romacs-agent-state session) 'idle))
            (romacs-agent--run-ended session)
          (unless (eq (romacs-agent-state session) 'ended)
            (setf (romacs-agent-state session) (if (romacs-agent-stopped session) (romacs-agent--ended-state session) 'detached)))
          (romacs-agent--raise session (list :type 'status :text (cond ((romacs-agent-reaped-p session) "asleep")
                                                                        ((romacs-agent-stopped session) "stopped")
                                                                        (t "detached"))))
          ;; Spoken to while it stopped: resumed to take it.  Not when a
          ;; selection restarted it: that resumes it once the selection is
          ;; in effect, below, and a resume now would run the old one.
          (when (and (romacs-agent-stopped session) (romacs-agent-queue session)
                     (not (romacs-agent-pending-selection session))
                     ;; A relaunch resumes it.
                     (not (gethash session romacs-agent--relaunching)))
            (romacs-agent-resume session))
          (romacs-agent--reattach-later session)
          ;; The harness gone (a turn cut, a restart asked for): a selection
          ;; waiting for it takes effect.
          (when (romacs-agent-pending-selection session) (romacs-agent--settle session)))
        ;; Notes it did not write: through whatever comes next, or another
        ;; host.
        (romacs-agent--held-host session))))))

(defconst romacs-agent--reattach-delays '(1 2 4 8 15 30 60)
  "Seconds before each look for a supervisor that still listens after its
attachment ended: another server leaving it (a restart's predecessor), or
its writes timing out on a server too busy to read (a restart's replay of
every journal at once).")

(defvar romacs-agent--reattaching (make-hash-table :test #'eq :weakness 'key)
  "How many times each session has looked for its supervisor again since
its attachment ended (`romacs-agent--reattach-later').  Kept beside the
session record, not in it: records made by an earlier definition of it
\(a live load) work here the same.")

(defun romacs-agent--reattach-later (session)
  "Attach SESSION again a moment from now, when its supervisor still
listens and it has looked fewer times than `romacs-agent--reattach-delays'
says: one that has ended its journal, or been cancelled, is left as it is."
  (let* ((tries (gethash session romacs-agent--reattaching 0))
         (delay (nth tries romacs-agent--reattach-delays)))
    (when (and delay (not (romacs-agent--per-turn-p session)) (not (romacs-agent-cancelled session))
               (not (eq (romacs-agent-state session) 'ended)) (not (romacs-agent-stopped session))
               (file-exists-p (romacs-agent-host-socket session)))
      (puthash session (1+ tries) romacs-agent--reattaching)
      (run-at-time delay nil #'romacs-agent--reattach session))))

(defun romacs-agent--reattach (session)
  "Attach SESSION again, unless something has meanwhile."
  (when (and (eq (romacs-agent-loaded (romacs-agent-id session)) session)
             (not (romacs-agent-cancelled session))
             (not (process-live-p (romacs-agent-connection session)))
             (eq (romacs-agent-state session) 'detached))
    (romacs-agent--attach session 0)))

(defun romacs-agent--attach (session &optional tries steal)
  "Attach to SESSION's supervisor and replay what this server has not seen.
Retried for a while: a new supervisor takes a moment to listen.  Never a
second time while it is attached (a retry come late, another caller): a
second attachment is refused by its supervisor, and the first, no longer
known, would go on unseen; STEAL takes it over, the first let go.
One a worker folds still attaches once it is folded, and this is nil:
its supervisor would replay to the editor every record past its kept
state, which may be most of its history."
  (if (and (not steal) (process-live-p (romacs-agent-connection session)))
      (romacs-agent-connection session)
    (romacs-agent--connect session tries steal)))

(defun romacs-agent--connect (session tries steal)
  "Connect to SESSION's supervisor and ask to attach, TRIES more times
while it does not yet listen; the connection it replaces is let go."
  (condition-case nil
      (let ((old (romacs-agent-connection session))
            (process (romacs-agent--frame (make-network-process
                      :name (format "romacs-agent-%s" (romacs-agent--key (romacs-agent-id session)))
                      :family 'local :service (romacs-agent-host-socket session)
                      :coding 'no-conversion :noquery t
                      :filter #'romacs-agent--filter :sentinel #'romacs-agent--sentinel))))
        (process-put process 'romacs-agent session)
        (setf (romacs-agent-connection session) process (romacs-agent-caught-up session) nil)
        (process-send-string
         process (concat (json-serialize
                          (romacs-mcp--object "attach" (romacs-mcp--object "from" (romacs-agent--attach-from session)
                                                                           "steal" (if steal t :false))))
                         "\n"))
        (when (and (processp old) (process-live-p old)) (delete-process old))
        process)
    (file-error
     (cond ;; Stopped here, its socket left behind: ended, not lost, whatever
           ;; an earlier run's journaled exit replays as.
           ((romacs-agent-stopped session)
            (romacs-agent--caught-up-p session)
            (setf (romacs-agent-state session) (romacs-agent--ended-state session))
            (romacs-agent--changed session)
            (romacs-agent--no-supervisor session)
            nil)
           ((romacs-agent--caught-up-p session)
            ;; It ended before this server attached: its journal says it all.
            ;; The run's end may launch the next, which takes its notes; else
            ;; they find another host.
            (remhash (romacs-agent-id session) romacs-agent--launched)
            (prog1 (romacs-agent--run-ended session)
              (romacs-agent--held-host session)))
           ((> (or tries 0) 0)
            (run-at-time 0.1 nil #'romacs-agent--attach session (1- tries) steal))
           ;; Not a record from any supervisor: none ever ran.
           ((not (romacs-agent--recorded-p session))
            (romacs-agent--raise session (list :type 'unstarted :seq (1+ (romacs-agent-seq session))
                                               :text "its supervisor never started"))
            (romacs-agent--no-supervisor session)
            nil)
           (t (setf (romacs-agent-state session) 'detached)
              (romacs-agent--raise session (list :type 'status :text "supervisor not reachable"))
              ;; No socket at all: no supervisor of it runs, and its notes
              ;; go through a notes-only host; one there may yet answer,
              ;; and they wait for it.
              (unless (file-exists-p (romacs-agent-host-socket session))
                (romacs-agent--no-supervisor session))
              ;; Tried again a while, as a lost attachment is, while its
              ;; socket is there: no view's opening comes to retry it.
              (romacs-agent--reattach-later session)
              nil)))))

(defun romacs-agent--no-supervisor (session)
  "Stop awaiting SESSION's supervisor and send held notes through another host."
  (remhash (romacs-agent-id session) romacs-agent--launched)
  (romacs-agent--held-host session))

(defun romacs-agent--held-host (session)
  "A host for SESSION's held notes, when it has any (`romacs-agent--ensure-host')."
  (when (gethash (romacs-agent-id session) romacs-agent--held-notes)
    (romacs-agent--ensure-host session)))

(defun romacs-agent--supervisor-listens-p (session)
  "Whether SESSION's supervisor answers at its socket, as a server's load
of its record asks.  A socket of this user's nothing answers at is one an
ended supervisor left (a unit stop ends it before it removes its socket):
it is dead, and removed, so SESSION and every later start load from what
it kept, as with no socket, instead of replaying its whole journal each
time.  One a supervisor starting now has bound there since it was looked
at is another file, and stays.  A session whose attachment just ended
looks again by the socket's presence (`romacs-agent--reattach-later'): its
supervisor may be starting again."
  (let* ((socket (romacs-agent-host-socket session))
         (seen (file-attributes socket 'integer)))
    (cond ((null seen) nil)
          ((romacs-agent--listening-p socket) t)
          (t (let ((now (file-attributes socket 'integer)) (delete-by-moving-to-trash nil))
               (when (and now (eql (file-attribute-inode-number now) (file-attribute-inode-number seen))
                          (eql (file-attribute-user-id now) (user-uid))
                          (string-prefix-p "s" (file-attribute-modes now)))
                 (ignore-errors (delete-file socket))))
             nil))))

(defun romacs-agent--caught-up-p (session)
  "Replay what SESSION's last supervisor journaled since it started, unseen
here; non-nil when that ends with the harness's exit.  While a launch of
SESSION waits for its supervisor, only an exit after a `run' note past
what it had seen as it launched counts: an earlier run's exit is no end
of the one launched.
What the replay folded is kept, so the next start reads on from there."
  (when (romacs-agent-journal-start session)
    (let* ((launching (gethash (romacs-agent-id session) romacs-agent--launched))
           ;; Its run's records follow the seq seen as it launched, however
           ;; many tries have read some of them since.
           (seen (if (integerp launching) launching (romacs-agent-seq session)))
           (ran nil) (ended nil))
      (romacs-agent--read-journal
       session (lambda (record)
                 (cond ((and launching (romacs-agent--note-p record "run") (> (or (gethash "seq" record) 0) seen))
                        (setq ran t ended nil))
                       ((and (not (eq (gethash "exit" record :absent) :absent)) (or ran (not launching)))
                        (setq ended t)))
                 (romacs-agent--record session record))
       (romacs-agent-journal-start session))
      (when (and (not ended)
                 (let ((status (romacs-agent--read-status session)))
                   (and status (equal (gethash "state" status) "exited")
                        (or (not launching) (> (or (gethash "seq" status) 0) seen)))))
        (let ((status (romacs-agent--read-status session)))
          (romacs-agent--apply-status session status)
          (setf (romacs-agent-state session) (romacs-agent--ended-state session))
          (setq ended t)))
      ended)))

(defun romacs-agent--run-ended (session)
  "A per-turn harness's run ended: a new selection applies, then the next
waiting message starts a turn."
  (when (and (romacs-agent--per-turn-p session) (eq (romacs-agent-state session) 'idle))
    (romacs-agent--settle session)))

;;; A new model or effort

(defun romacs-agent--selection-object (selection)
  (romacs-mcp--object "model" (or (plist-get selection :model) :null)
                      "effort" (or (plist-get selection :effort) :null)
                      "provider" (or (plist-get selection :provider) :null)))

(defun romacs-agent--selection (session)
  "SESSION's model, effort and instance now, as a plist."
  (let ((options (romacs-agent-options session)))
    (list :model (plist-get options :model) :effort (plist-get options :effort)
          :provider (romacs-agent-provider session))))

(defun romacs-agent--wanted (session)
  "SESSION's selection to come: the one waiting, else the one running."
  (let ((switch (romacs-agent-pending-selection session)))
    (if switch (list :model (plist-get switch :model) :effort (plist-get switch :effort)
                     :provider (or (plist-get switch :provider) (romacs-agent-provider session)))
      (romacs-agent--selection session))))

(defun romacs-agent--efforts (session)
  "The efforts SESSION's instance offers the model it is to run."
  (let ((wanted (romacs-agent--wanted session)))
    (romacs-agent--efforts-of (romacs-agent--instance (plist-get wanted :provider) (romacs-agent-harness session))
                              (or (plist-get wanted :model)
                                  (and (equal wanted (romacs-agent--selection session)) (romacs-agent-model session))))))

(defun romacs-agent--switch-object (session)
  "SESSION's waiting selection for its manifest, or null.  One that took
effect and only holds messages until the harness is back waits for nothing
a restart must do."
  (let ((switch (romacs-agent-pending-selection session)))
    (if (and switch (not (eq (plist-get switch :state) 'resuming)))
        (romacs-agent--selection-object switch)
      :null)))

(defun romacs-agent--keep-switch (session)
  "Write SESSION's waiting selection to its manifest: it survives a restart."
  (romacs-agent--manifest-put session "switch" (romacs-agent--switch-object session)))

(defun romacs-agent--retarget-switch (current switch target)
  "Compute waiting selection for TARGET from CURRENT and SWITCH."
  (pcase (plist-get switch :state)
    ((and 'armed (guard (equal target current))) nil)
    ('restarting
     (let ((next (copy-sequence switch)))
       (dolist (key '(:model :effort :provider) next)
         (setq next (plist-put next key (plist-get target key))))))
    (_ (cons :state (cons 'armed target)))))

(defun romacs-agent-select (session model effort &optional provider)
  "Run SESSION on MODEL at EFFORT from its next turn on, under instance
PROVIDER when given (one of its harness: the same conversation goes on
there, `romacs-agent--move-conversation'); nil for model or effort leaves
it to the harness.  A running turn ends as it began, and messages wait
until the change is in effect.  The last selection asked for wins.
Return whether anything changes.  Refused while a rollback or a renewal
holds SESSION: its harness is run anew by those."
  (when (romacs-agent--held-p session)
    (user-error "Session %s is rolling back or renewing: change it after" (romacs-agent-title session)))
  (let* ((provider (or provider (plist-get (romacs-agent--wanted session) :provider)))
         (target (progn (romacs-agent--check-move session provider)
                        (list :model model :effort effort :provider provider)))
         (switch (romacs-agent-pending-selection session))
         (state (plist-get switch :state)))
    (unless (equal target (romacs-agent--wanted session))
      (romacs-agent--cancel-select session)
      (setf (romacs-agent-pending-selection session)
            (romacs-agent--retarget-switch (romacs-agent--selection session) switch target))
      (romacs-agent--keep-switch session)
      (romacs-agent--raise session (list :type 'status :text "selection armed"))
      ;; Requests already sent leave the harness between the two: only a
      ;; new one is sure to be on this selection.
      (if (eq state 'applying) (romacs-agent--restart session) (romacs-agent--settle session))
      t)))

(defun romacs-agent--harness-live-p (session)
  "Whether SESSION's persistent harness runs and is attached here."
  (and (not (romacs-agent--per-turn-p session)) (not (eq (romacs-agent-state session) 'ended))
       (process-live-p (romacs-agent-connection session))))

(defun romacs-agent--harness-unseen-p (session)
  "Whether SESSION's persistent harness may run with no attachment here:
its supervisor still listens.  A selection only recorded would leave it
on the old one, and only a new harness is sure to take it."
  (and (not (romacs-agent--per-turn-p session)) (not (eq (romacs-agent-state session) 'ended))
       (not (romacs-agent-stopped session))
       (not (process-live-p (romacs-agent-connection session)))
       (when-let* ((socket (romacs-agent-host-socket session))) (file-exists-p socket))))

(defun romacs-agent--harness-free-p (session)
  "Whether nothing stands between SESSION's harness and a new selection:
no turn runs, a per-turn harness's run has retired, and a supervisor that
may run has been heard from."
  (let ((live (process-live-p (romacs-agent-connection session))))
    (pcase (romacs-agent-state session)
      ((or 'running 'waiting-approval) nil)
      ;; Waiting for its first message, unless it is taking up a cut turn.
      ('starting (and live (romacs-agent-caught-up session) (not (romacs-agent--per-turn-p session))
                      (not (romacs-agent-interrupted session))))
      ('detached (not (or live (file-exists-p (romacs-agent-host-socket session)))))
      (_ (if live (and (romacs-agent-caught-up session) (not (romacs-agent--per-turn-p session))) t)))))

(defun romacs-agent--settle (session)
  "A point where SESSION's new selection may apply; with none waiting, its
next message goes."
  (let ((switch (romacs-agent-pending-selection session)))
    (pcase (plist-get switch :state)
      ('nil (romacs-agent--dispatch session))
      ('armed (when (romacs-agent--harness-free-p session) (romacs-agent--apply-switch session)))
      ('restarting (romacs-agent--restarted session))
      ;; Attached to the new harness: what waited goes, after a cut turn
      ;; it takes up, if any.
      ('resuming (setf (romacs-agent-pending-selection session) nil)
                 (romacs-agent--changed session)
                 (romacs-agent--dispatch session)))))

(defun romacs-agent--selection-attachment (session)
  "Read SESSION's supervisor state for deciding how to apply a selection."
  (cond ((romacs-agent--harness-unseen-p session)
         (if (romacs-agent-unit session) 'unseen-managed 'unseen-unmanaged))
        ((romacs-agent--harness-live-p session) 'attached)
        (t 'offline)))

(defun romacs-agent--switch-route (attachment same-provider select)
  "Choose a selection's route from ATTACHMENT, SAME-PROVIDER and SELECT.
Return nil to commit it, or `wait', `restart' or `driver'."
  (pcase attachment
    ;; Only an unseen supervisor under a unit can be stopped surely.
    ('unseen-unmanaged 'wait)
    ('unseen-managed 'restart)
    ('offline nil)
    ('attached (if (and same-provider select) 'driver 'restart))))

(defun romacs-agent--write-switch (session switch requests)
  "Arm confirmation of SWITCH, then write its REQUESTS to SESSION."
  (setf (romacs-agent-pending-selection session)
        (append (list :state 'applying :waiting (mapcar #'car requests)
                      :timer (run-at-time romacs-agent-select-timeout nil #'romacs-agent--restart session))
                (romacs-agent--without switch '(:state))))
  (romacs-agent--changed session)
  (dolist (request requests) (romacs-agent--line session (cdr request))))

(defun romacs-agent--apply-switch (session)
  "Put SESSION's armed selection in effect."
  (let* ((switch (romacs-agent-pending-selection session))
         (select (romacs-agent--harness-get session :select))
         (provider (romacs-agent-provider session))
         (route (romacs-agent--switch-route (romacs-agent--selection-attachment session)
                                            (equal (or (plist-get switch :provider) provider) provider) select))
         (how (if (eq route 'driver)
                  (funcall select session (plist-get switch :model) (plist-get switch :effort))
                route)))
    (pcase how
      ('wait t)
      ('nil (romacs-agent--commit-switch session))
      ('restart (romacs-agent--restart session))
      (_ (romacs-agent--write-switch session switch how)))))

(defun romacs-agent--select-answered (session id ok)
  "The harness answered ID of SESSION's selection, confirming it when OK;
return whether ID was one.  A refusal restarts SESSION on the selection."
  (let ((switch (romacs-agent-pending-selection session)))
    (when (member id (plist-get switch :waiting))
      (if (not ok)
          (romacs-agent--restart session)
        (let ((waiting (remove id (plist-get switch :waiting))))
          (setf (romacs-agent-pending-selection session) (plist-put switch :waiting waiting))
          (romacs-agent--changed session)
          (unless waiting (romacs-agent--commit-switch session))))
      t)))

(defun romacs-agent--cancel-select (session)
  (when-let* ((timer (plist-get (romacs-agent-pending-selection session) :timer)))
    (cancel-timer timer)))

(defun romacs-agent--commit-switch (session)
  "SESSION's selection is in effect: recorded, noted, and its messages go.
Asked to another account while at its limit, it goes on there first
\=(`romacs-agent--moved')."
  (romacs-agent--cancel-select session)
  (let* ((from (romacs-agent--selection session))
         (switch (romacs-agent-pending-selection session))
         (to (list :model (plist-get switch :model) :effort (plist-get switch :effort)
                   :provider (or (plist-get switch :provider) (romacs-agent-provider session))))
         (limited (romacs-agent-limited session))
         (options (romacs-agent-options session)))
    ;; Its conversation goes first: a move that fails leaves it where it was.
    (unless (equal (plist-get to :provider) (romacs-agent-provider session))
      (condition-case err (romacs-agent--move-conversation session (plist-get to :provider))
        (error (romacs-agent--raise session (list :type 'error :text (format "Not moved to %s: %s" (plist-get to :provider)
                                                                            (error-message-string err))))
               (setq to (plist-put to :provider (romacs-agent-provider session))))))
    (setf (romacs-agent-options session)
          (append (cl-loop for key in '(:model :effort)
                           when (plist-get to key) append (list key (plist-get to key)))
                  (cl-loop for (key value) on options by #'cddr
                           unless (memq key '(:model :effort)) append (list key value)))
          (romacs-agent-pending-selection session) nil)
    (when (and (plist-get switch :provider) (not (equal (plist-get switch :provider) (plist-get from :provider))))
      (romacs-agent--moved session (plist-get from :provider) (plist-get to :provider) limited))
    ;; One write: a stop before it leaves the selection to apply again.
    (when (and (romacs-agent-segments session) (romacs-agent-harness-session session))
      (romacs-agent--record-segment session (romacs-agent-harness session)
                                    (romacs-agent-config-dir session)
                                    (romacs-agent-harness-session session)))
    (apply #'romacs-agent--manifest-put session
           "options" (romacs-agent--options-object (romacs-agent-options session))
           "switch" :null "provider" (romacs-agent-provider session)
           "configDir" (or (romacs-agent-config-dir session) :null)
           (when (romacs-agent-segments session)
             (list "segments" (romacs-agent--segments-object (romacs-agent-segments session)))))
    (romacs-agent--changed session)
    (romacs-agent--note session (romacs-mcp--object "type" "selection"
                                                    "from" (romacs-agent--selection-object from)
                                                    "to" (romacs-agent--selection-object to)))
    (romacs-agent--dispatch session)))

;;; Another instance of its harness

(defun romacs-agent--check-move (session provider)
  "Signal a `user-error' unless SESSION may go on under instance PROVIDER:
one of its own harness, enabled, its directory there."
  (unless (equal provider (romacs-agent-provider session))
    (let ((instance (or (romacs-agent--configured provider) (user-error "No agent provider %s" provider))))
      (unless (eq (plist-get instance :harness) (romacs-agent-harness session))
        (user-error "%s runs %s, not %s: hand the thread off instead" provider (plist-get instance :harness)
                    (romacs-agent-harness session)))
      (unless (plist-get instance :enabled) (user-error "Agent provider %s is disabled" provider))
      (romacs-agent--check-config-dir provider (romacs-agent--config-dir instance))
      ;; Its first run forks its source, which stays in the old directory.
      (when (funcall (or (romacs-agent--harness-get session :forks) #'ignore) session)
        (user-error "Session %s is a fork with nothing of its own yet: send it a message, then move it"
                    (romacs-agent-title session))))))

(defun romacs-agent--move-conversation (session provider)
  "Carry SESSION's conversation into instance PROVIDER's directory, the
harness's own files of it (its driver's :conversation-files), and run it
there from now on: the same session, its id, title, tasks and records.
Kept in its manifest as its selection is (`romacs-agent--commit-switch'):
a stop before that copies it again."
  (romacs-agent--check-move session provider)
  (let* ((instance (romacs-agent--configured provider))
         (config-dir (romacs-agent--config-dir instance))
         (from (romacs-agent--home (romacs-agent-harness session) (romacs-agent-config-dir session)))
         (to (romacs-agent--home (romacs-agent-harness session) config-dir)))
    (unless (equal from to)
      (dolist (file (funcall (or (romacs-agent--harness-get session :conversation-files) #'ignore) from session))
        (let ((source (expand-file-name file from)) (target (expand-file-name file to)))
          (make-directory (file-name-directory (directory-file-name target)) t)
          (if (file-directory-p source)
              (copy-directory source target t t t)
            (copy-file source target t t)))))
    (setf (romacs-agent-provider session) provider (romacs-agent-config-dir session) config-dir
          (romacs-agent-limited session) nil)
    (romacs-agent--changed session)))

;;; Its directory gone

;; A task's directory can go while the task lives on: a worktree removed
;; once its branch merged.  Its harness then runs again from the nearest
;; of that directory's parents that exists: always there, closest to the
;; work it did, and no other writer's checkout it was not already in.

(defun romacs-agent--nearest-directory (directory exists)
  "DIRECTORY, or the nearest of its parents EXISTS (a predicate of a
directory) says is there, as an absolute name without its slash: the
root, when none is."
  (let ((dir (directory-file-name (expand-file-name directory))))
    (while (not (or (funcall exists dir)
                    (equal dir (directory-file-name (file-name-directory dir)))))
      (setq dir (directory-file-name (file-name-directory dir))))
    dir))

(defun romacs-agent--cwd-note (from to lost)
  "What a task's next message is told first once its directory FROM is
gone and it runs from TO.  LOST: its conversation could not be put where
its harness looks for it from TO."
  (concat (format "Romacs: this task's directory %s no longer exists, so it now runs from %s instead."
                  from to)
          (if lost " Its conversation could not follow it there: you may start fresh, without the turns before this one." "")
          "\n\n"))

(defun romacs-agent--with-note (brief note)
  "BRIEF with NOTE after it, once: a BRIEF holding NOTE already is BRIEF."
  (if (and brief (string-search note brief)) brief (concat brief note)))

(defun romacs-agent--cwd-gone-p (session)
  "Whether SESSION's directory, when it has one, no longer exists."
  (when-let* ((cwd (romacs-agent-cwd session))) (not (file-directory-p cwd))))

(defun romacs-agent--copy-once (copies)
  "Make each of COPIES, (SOURCE . TARGET), absolute, a file or a whole
directory, unless TARGET exists: copied under a temporary name beside
TARGET and renamed to it, so a TARGET there is a whole copy, kept as it
is.  A copy that fails leaves nothing.  SOURCE is never changed."
  (pcase-dolist (`(,source . ,target) copies)
    (unless (file-exists-p target)
      (make-directory (file-name-directory (directory-file-name target)) t)
      (let ((temporary (make-temp-name (concat (directory-file-name target) ".romacs-"))))
        (condition-case err
            (progn (if (file-directory-p source)
                       (copy-directory source temporary t nil t)
                     (copy-file source temporary nil t))
                   (rename-file temporary target))
          (error (if (file-directory-p temporary) (delete-directory temporary t)
                   (ignore-errors (delete-file temporary)))
                 ;; Made meanwhile, whole: kept.
                 (unless (eq (car err) 'file-already-exists) (signal (car err) (cdr err)))))))))

(defun romacs-agent--rehome (session)
  "When SESSION's directory is gone, make the nearest of its parents that
exists its directory before its harness runs again: its conversation
copied where the harness looks for it from there (its driver's
:cwd-copies), or, when it cannot be, begun anew there under a new id
\(its driver's :renew); its manifest names both, the move is journaled
with the conversation it leaves, and its next message tells it
\(`romacs-agent-brief').  A worktree task must stay in its recorded directory."
  (when (romacs-agent--cwd-gone-p session)
    (when-let* ((options (romacs-agent-options session))
                (worktree (plist-get options :worktree)))
      (user-error "Cannot resume from the missing directory %s. Restore worktree %s (branch %s) or relocate the session explicitly"
                  (romacs-agent-cwd session) worktree (or (plist-get options :branch) "unrecorded")))
    (let* ((from (expand-file-name (romacs-agent-cwd session)))
           (nearest (romacs-agent--nearest-directory from #'file-directory-p))
           (to (file-truename nearest))
           ;; Where it ran, its links resolved as the harness saw them.
           (physical (expand-file-name (file-relative-name from nearest) to))
           (home (romacs-agent--home (romacs-agent-harness session) (romacs-agent-config-dir session)))
           (copies (funcall (or (romacs-agent--harness-get session :cwd-copies) #'ignore)
                            home session (delete-dups (list physical from)) to))
           (lost (and (eq copies 'lost) (romacs-agent--conversation-p session)))
           (conversation (romacs-agent--native-id session)))
      (if (not lost) (romacs-agent--copy-once (and (listp copies) copies))
        ;; Begun anew where it now runs, from its start, under a new id as a
        ;; renewal's: two conversations never share one, and it is no fork.
        (setf (romacs-agent-harness-session session)
              (funcall (or (romacs-agent--harness-get session :renew) #'ignore) session)
              (romacs-agent-options session) (romacs-agent--without (romacs-agent-options session) '(:fork)))
        (romacs-agent--manifest-put session "options" (romacs-agent--options-object (romacs-agent-options session)))
        (romacs-agent--apply-driver-state session (list :rolled-back t :resume-at nil)))
      (setf (romacs-agent-cwd session) to
            (romacs-agent-brief session) (romacs-agent--with-note (romacs-agent-brief session)
                                                                  (romacs-agent--cwd-note from to lost)))
      (romacs-agent--put-harness-session session (romacs-agent-harness-session session) "cwd" to)
      (romacs-agent--note session (romacs-mcp--object "type" "cwd" "from" from "to" to "lost" (if lost t :false)
                                                      "conversation" conversation
                                                      "anew" (if lost (or (romacs-agent-harness-session session) :null) :null)))
      (romacs-agent--changed session))))

(defun romacs-agent--apply-cwd-event (session event)
  "Fold a `cwd' EVENT, SESSION's move from a directory gone: a conversation
begun anew is its conversation from here, in its manifest too, whatever
an earlier run named; replayed, not live, its note waits again for the
next message, unless an input since took it (`romacs-agent--rehome' gave
it live).  Its status line."
  (when-let* ((anew (plist-get event :anew))
              ((not (equal anew (romacs-agent-harness-session session)))))
    (setf (romacs-agent-harness-session session) anew)
    (romacs-agent--put-harness-session session anew))
  (unless (romacs-agent-caught-up session)
    (setf (romacs-agent-brief session)
          (romacs-agent--with-note (romacs-agent-brief session)
                                   (romacs-agent--cwd-note (plist-get event :from) (plist-get event :to)
                                                           (plist-get event :lost)))))
  (list :type 'status :text (format "runs from %s: %s is gone" (plist-get event :to) (plist-get event :from))))

(defun romacs-agent--stranded-p (session)
  "Whether SESSION's live harness would take its next message now in a
directory removed since it started: it runs again first, elsewhere."
  (and (or (romacs-agent-queue session) (romacs-agent--pending-renewal-input session))
       (not (romacs-agent--per-turn-p session))
       (romacs-agent--cwd-gone-p session)
       (not (romacs-agent--turn-under-way-p session))
       (romacs-agent--open-p session nil)))

(defun romacs-agent--enqueue-kept (session item)
  "Put ITEM first in SESSION's queue; return a function of THEN, which
calls THEN with the write's answer (`romacs-agent--keep-item') once ITEM
is kept, at once when it is already."
  (let ((answer nil) (waiting nil))
    (romacs-agent--enqueue-first session item (lambda (written)
                                                (setq answer written)
                                                (mapc (lambda (then) (funcall then written)) (nreverse waiting))))
    (lambda (then) (if answer (funcall then answer) (push then waiting)))))

(defun romacs-agent--go-on (session)
  "SESSION, moved on at its usage limit, goes on: what lets its
continuation go is started (`romacs-agent--opened'), a harness the move
stopped resumed, as when a restart applied the move as it loaded.  A
selection's restart under way brings it back itself."
  (when (and (eq (romacs-agent-loaded (romacs-agent-id session)) session)
             (romacs-agent--goes-on-p session))
    (condition-case err (romacs-agent--opened session)
      (error (romacs-agent--raise session (list :type 'error :text (error-message-string err)))))))

(defun romacs-agent--check-note (session)
  "Refuse (`user-error') a note for SESSION its journal cannot take here:
detached, its supervisor perhaps running, the journal is that
supervisor's, numbered by it; this server writes it nothing until
attached (another may be)."
  (when (and (eq (romacs-agent-state session) 'detached)
             (not (process-live-p (romacs-agent-connection session)))
             (not (romacs-agent--per-turn-p session))
             ;; What answers at its socket may be the notes-only host
             ;; started here for it, which takes the note.
             (not (gethash (romacs-agent-id session) romacs-agent--note-hosts))
             (romacs-agent-host-socket session) (romacs-agent--supervisor-listens-p session))
    (user-error "Session %s is detached: attach to it (show its chat) first" (romacs-agent-title session))))

(defun romacs-agent--flush-batch-notes ()
  "In `--batch', wait for held notes to echo through their host before exiting.
Interactive sessions and warm restarts never install or run this hook."
  (when (and noninteractive (> (romacs-agent-held-notes-count) 0))
    (romacs-agent--held-hosts)
    (let ((deadline (+ (float-time) 10.0)))
      (while (and (> (romacs-agent-held-notes-count) 0)
                  (romacs-agent-held-notes-live-p)
                  (< (float-time) deadline))
        (accept-process-output nil 0.05)))
    (when (> (romacs-agent-held-notes-count) 0)
      (romacs-agent--held-given-up))))

(defun romacs-agent--note (session note)
  "Record NOTE in SESSION's records, through the host that writes them: its
supervisor, or a notes-only host started for it
\(`romacs-agent--ensure-host').  The note is held until its record comes
back (`romacs-agent--held-echoed'), so one a stolen or ended attachment
never wrote goes again through the next.  This server never numbers or
writes a session's records itself.  Refused while detached from a
supervisor that may run (`romacs-agent--check-note')."
  (romacs-agent--check-note session)
  (let ((connection (romacs-agent-connection session)) (held (copy-hash-table note)))
    ;; Known by its id when its record comes back: let go then.
    ;; Unique across editors: a note an earlier one held, journaled, is
    ;; never taken for this one's echo.
    (puthash "romacsNote" (romacs-agent--uuid) held)
    (puthash (romacs-agent-id session)
             (append (gethash (romacs-agent-id session) romacs-agent--held-notes) (list held))
             romacs-agent--held-notes)
    (when noninteractive
      (add-hook 'kill-emacs-hook #'romacs-agent--flush-batch-notes 89))
    (if-let* ((host (if (process-live-p connection) connection (romacs-agent--notes-attached session))))
        (process-send-string host (concat (json-serialize (romacs-mcp--object "note" held)) "\n"))
      (romacs-agent--ensure-host session))))

(defvar romacs-agent--note-hosts (make-hash-table :test #'equal)
  "Each session id to the connection to the notes-only host started for
it, or t while that host starts.  Its own, never the session's
connection: the session has no supervisor attached, whatever it says.")

(defun romacs-agent--notes-attached (session)
  "The connection to SESSION's notes-only host once that host has
acknowledged it, else nil."
  (let ((host (gethash (romacs-agent-id session) romacs-agent--note-hosts)))
    (and (processp host) (process-live-p host) (process-get host 'attached) host)))

(defun romacs-agent--ensure-host (session)
  "A host to write SESSION's held notes: its supervisor, attached when one
may run, else a notes-only host started off the main VM.  Nothing while
a host is on its way: it takes them as it attaches."
  (let ((id (romacs-agent-id session)))
    (cond ((process-live-p (romacs-agent-connection session)))
          ((gethash id romacs-agent--launched))
          ((gethash id romacs-agent--note-hosts))
          ((romacs-agent--supervisor-may-run-p session)
           (romacs-agent--attach session romacs-agent--launch-tries))
          ;; Its directory removed: the session is gone, and its notes
          ;; with it; no host makes it again.
          ((not (file-directory-p (romacs-agent-dir session)))
           (remhash id romacs-agent--held-notes))
          ((null (gethash id romacs-agent--held-notes)))
          (t (funcall romacs-agent--notes-host session)))))

(defvar romacs-agent--notes-host #'romacs-agent--launch-notes
  "Start a notes-only host for a session: the real one, a process.  A
test puts in its place one that writes the held notes and echoes them.")

(defun romacs-agent--launch-notes (session)
  "Start a notes-only host for SESSION, asynchronously, and attach to it:
it journals the notes held for SESSION, numbered on from its last seq,
and ends as this server lets go."
  (let* ((id (romacs-agent-id session))
         (command (append (list (romacs-agent--program "romacs-agent-host") "--dir" (romacs-agent-dir session)
                                "--socket" (romacs-agent-host-socket session))
                          (romacs-agent--seq-floor session)
                          (list "--notes-only"))))
    (make-directory (file-name-directory (romacs-agent-host-socket session)) t)
    (puthash id t romacs-agent--note-hosts)
    (make-process :name (format "romacs-agent-notes-%s" (romacs-agent--key id)) :noquery t
                  :connection-type 'pipe :buffer nil :command (cons "setsid" (cons "--fork" command))
                  :sentinel #'ignore)
    (romacs-agent--notes-connect session romacs-agent--launch-tries)))

(defun romacs-agent--notes-connect (session tries)
  "Connect to SESSION's notes-only host, TRIES more times 0.1 s apart
while it does not yet listen; given up, its notes stay held."
  (let ((id (romacs-agent-id session)))
    (when (eq (gethash id romacs-agent--note-hosts) t)
      (condition-case nil
          (let ((host (romacs-agent--frame
                       (make-network-process
                        :name (format "romacs-agent-notes-%s" (romacs-agent--key id))
                        :family 'local :service (romacs-agent-host-socket session)
                        :coding 'no-conversion :noquery t
                        :filter #'romacs-agent--filter :sentinel #'romacs-agent--notes-sentinel))))
            (process-put host 'romacs-agent session)
            (process-put host 'notes-only t)
            (puthash id host romacs-agent--note-hosts)
            (process-send-string
             host (concat (json-serialize (romacs-mcp--object "attach" (romacs-mcp--object "from" (max 1 (romacs-agent-seq session))
                                                                                          "steal" :false)))
                          "\n")))
        (file-error
         (if (> tries 0) (run-at-time 0.1 nil #'romacs-agent--notes-connect session (1- tries))
           (remhash id romacs-agent--note-hosts)
           (romacs-agent--notes-again session)))))))

(defun romacs-agent--notes-sentinel (process _event)
  "A connection to a notes-only host ended: that host ends with it; notes
it did not write go through another (`romacs-agent--notes-again')."
  (unless (process-live-p process)
    (let ((session (process-get process 'romacs-agent)))
      (when (eq (gethash (romacs-agent-id session) romacs-agent--note-hosts) process)
        (remhash (romacs-agent-id session) romacs-agent--note-hosts)
        (romacs-agent--notes-again session)))))

(defconst romacs-agent--notes-tries 5
  "How many notes-only hosts in a row a session's held notes are tried
through, a second apart, before they wait for its next note or a drain.")

(defvar romacs-agent--notes-retrying (make-hash-table :test #'equal)
  "The ids of the sessions whose held notes wait a moment for another
notes-only host (`romacs-agent--notes-again').")

(defvar romacs-agent--notes-tried (make-hash-table :test #'equal)
  "Each session id to how many notes-only hosts in a row ended with its
notes still held.")

(defun romacs-agent--notes-again (session)
  "SESSION's notes-only host is gone with notes still held: another is
started for them a second later, a few times in a row."
  (let ((id (romacs-agent-id session)))
    (if (null (gethash id romacs-agent--held-notes)) (remhash id romacs-agent--notes-tried)
      (when (and (< (gethash id romacs-agent--notes-tried 0) romacs-agent--notes-tries)
                 (not (gethash id romacs-agent--notes-retrying)))
        (puthash id (1+ (gethash id romacs-agent--notes-tried 0)) romacs-agent--notes-tried)
        ;; On its way meanwhile: a drain waits for it.
        (puthash id t romacs-agent--notes-retrying)
        (run-at-time 1 nil (lambda ()
                             (remhash id romacs-agent--notes-retrying)
                             (romacs-agent--ensure-host session)))))))

(defun romacs-agent--held-hosts ()
  "Start a host for each session's held notes that none is on its way
to: a batch process's exit then waits for them
\(`romacs-agent--flush-batch-notes')."
  (maphash (lambda (id _notes)
             (when-let* ((session (romacs-agent-loaded id)))
               (remhash id romacs-agent--notes-tried)
               (romacs-agent--ensure-host session)))
           (copy-hash-table romacs-agent--held-notes)))

(defun romacs-agent--held-given-up ()
  "A batch process ends with notes still held: name each session's, by
their types, in the log and the usage log."
  (maphash (lambda (id notes)
             (let ((types (mapcar (lambda (note) (format "%s" (gethash "type" note))) notes)))
               (message "romacs-agent: %d notes of session %s not saved: %s" (length notes) id (string-join types ", "))
               (when (fboundp 'romacs-usage-log-note)
                 (romacs-usage-log-note "agent-notes-not-saved" :session id :notes (vconcat types)))))
           romacs-agent--held-notes))

(defun romacs-agent--end-notes-host (session)
  "Let SESSION's notes-only host go, starting or attached: it ends, and
frees the session's lock, once let go (or, never attached, a moment
later).  An attachment that meets it where a supervisor is looked for
lets it go and looks again; notes it did not echo stay held."
  (let ((host (gethash (romacs-agent-id session) romacs-agent--note-hosts)))
    (remhash (romacs-agent-id session) romacs-agent--note-hosts)
    (when (and (processp host) (process-live-p host)) (delete-process host))))

(defun romacs-agent--notes-written (session)
  "SESSION's notes-only host has written every note held: let it go, so it
ends."
  (when-let* (((null (gethash (romacs-agent-id session) romacs-agent--held-notes)))
              (host (gethash (romacs-agent-id session) romacs-agent--note-hosts))
              ((processp host)))
    (run-at-time 0 nil (lambda ()
                         ;; A note made meanwhile went to it: kept.
                         (when (and (process-live-p host) (null (gethash (romacs-agent-id session) romacs-agent--held-notes)))
                           (delete-process host))))))

(defvar romacs-agent--held-notes (make-hash-table :test #'equal)
  "Each session id to its notes waiting for its supervisor, oldest first,
each with its `romacsNote' id: one runs, or starts, and is not attached
here.  Sent through it each time it acknowledges this server's
attachment, and let go once its record of the note comes back
\(`romacs-agent--held-echoed'); never numbered here.")

(defun romacs-agent--held-echoed (session record)
  "RECORD, SESSION's, is a held note come back from its supervisor: let
it go.  Never for a replay's copy (`romacs-agent--copies'): it shares
the session's id, and an old note there may share a held one's."
  (when-let* (((not (romacs-agent--replay-copy-p session)))
              (note (gethash "note" record))
              ((hash-table-p note))
              (id (gethash "romacsNote" note))
              (held (gethash (romacs-agent-id session) romacs-agent--held-notes)))
    (let ((rest (cl-remove-if (lambda (h) (equal (gethash "romacsNote" h) id)) held)))
      (if rest (puthash (romacs-agent-id session) rest romacs-agent--held-notes)
        (remhash (romacs-agent-id session) romacs-agent--held-notes)
        (romacs-agent--notes-written session)))))

(defvar romacs-agent--launched (make-hash-table :test #'equal)
  "The ids of the sessions whose supervisor this server launched and has
not attached to, or seen fail, yet, each to the seq it had seen as it
launched: the launched run's records come after it.")

(defun romacs-agent--supervisor-may-run-p (session)
  "Whether a supervisor of SESSION may be running, not attached here: one
launched here and not yet attached or failed, or one answering at its
socket."
  (or (gethash (romacs-agent-id session) romacs-agent--launched)
      (and (romacs-agent-host-socket session) (file-exists-p (romacs-agent-host-socket session))
           (romacs-agent--supervisor-listens-p session))))

(defun romacs-agent--send-held (session process)
  "Send SESSION's held notes through its supervisor's PROCESS, in order,
as it acknowledges this server's attachment: kept until each comes back
\(`romacs-agent--held-echoed'), so one a refused or stolen attachment
never wrote goes again with the next.  The replay before the
acknowledgement has let go of the ones written already.  A PROCESS
gone meanwhile (its attachment stolen, its host ended) takes none: they
stay held for the next host, and nothing is signalled in the filter
this runs from, whose records after the acknowledgement would be lost."
  (remhash (romacs-agent-id session) romacs-agent--launched)
  (let ((lines (mapcar (lambda (note) (concat (json-serialize (romacs-mcp--object "note" note)) "\n"))
                       (gethash (romacs-agent-id session) romacs-agent--held-notes))))
    (condition-case nil
        (dolist (line lines) (process-send-string process line))
      ;; Its pipe closed as it was written to.
      (error nil))))

(defun romacs-agent-held-notes-count ()
  "How many notes wait for a supervisor that is not attached here."
  (let ((count 0))
    (maphash (lambda (_id notes) (cl-incf count (length notes))) romacs-agent--held-notes)
    count))

(defun romacs-agent-held-notes-live-p ()
  "Whether a host is on its way for some held notes: launched here,
attached, or to start once its session is moved."
  (catch 'live
    (maphash (lambda (id _notes)
               (when (or (gethash id romacs-agent--launched)
                         (gethash id romacs-agent--note-hosts)
                         (gethash id romacs-agent--notes-retrying)
                         (when-let* ((session (romacs-agent-loaded id))) (process-live-p (romacs-agent-connection session))))
                 (throw 'live t)))
             romacs-agent--held-notes)
    nil))

(defun romacs-agent--restart (session)
  "Stop SESSION's harness to go on with its selection in a new one."
  (romacs-agent--cancel-select session)
  (let ((restart (list 'restart)))
    (setf (romacs-agent-pending-selection session)
          (plist-put (plist-put (plist-put (romacs-agent-pending-selection session) :state 'restarting)
                                :waiting nil)
                     :restart restart))
    (romacs-agent--changed session)
    (romacs-agent--stop-then
     session (lambda ()
               (let ((switch (romacs-agent-pending-selection session)))
                 (when (eq (plist-get switch :restart) restart)
                   (setf (romacs-agent-pending-selection session) (plist-put switch :stopped t))
                   (romacs-agent--changed session)
                   (romacs-agent--restarted session)))))))

(defvar romacs-agent--attempts (make-hash-table :test #'eq :weakness 'key)
  "Each session launching to its attempt, (TOKEN TIMER RAN): TIMER the
attempt's deadline (`romacs-agent-start-deadline'), nil until it
launches; RAN non-nil once its run began.  One at a time: a new attempt
replaces an earlier one.")

(defun romacs-agent--attempt (session)
  "Begin a launch attempt of SESSION: its token."
  (romacs-agent--attempt-over session)
  (let ((token (list 'attempt)))
    (puthash session (list token nil nil) romacs-agent--attempts)
    token))

(defun romacs-agent--attempt-current-p (session token)
  "Whether TOKEN is SESSION's launch attempt still: no other began since,
and its deadline has not ended it."
  (eq (car (gethash session romacs-agent--attempts)) token))

(defun romacs-agent--attempt-over (session &optional _event)
  "SESSION's launch attempt is over: its deadline disarmed."
  (when-let* ((attempt (gethash session romacs-agent--attempts)))
    (when (timerp (nth 1 attempt)) (cancel-timer (nth 1 attempt)))
    (remhash session romacs-agent--attempts)))

(defun romacs-agent--attempt-ended (session event)
  "Its launch failed (EVENT): SESSION's attempt is over.  A run of it began:
its deadline now waits for the run to come up."
  (pcase (plist-get event :type)
    ('unstarted (romacs-agent--attempt-over session))
    ('run (when-let* ((attempt (gethash session romacs-agent--attempts))) (setf (nth 2 attempt) t)))))

(add-hook 'romacs-agent-event-functions #'romacs-agent--attempt-ended)

(defun romacs-agent--attempt-due (session token)
  "The deadline of SESSION's launch attempt TOKEN.  Still `starting', or
`detached' with no run begun (its new supervisor never attached: a
session with records of an earlier run is taken for detached), it ends
failed.  A run that began and never came up is said failed and left
running: stopped here, its queue would resume it at once, and it may yet
come up."
  (when (romacs-agent--attempt-current-p session token)
    (let ((ran (nth 2 (gethash session romacs-agent--attempts))))
      (romacs-agent--attempt-over session)
      (when (or (eq (romacs-agent-state session) 'starting)
                (and (eq (romacs-agent-state session) 'detached) (not ran)))
        (remhash (romacs-agent-id session) romacs-agent--resuming)
        (romacs-agent--unstarted
         session (format (if ran "its harness began but did not come up within %s s of its launch: stop it to try again"
                           "no run of its harness began within %s s of its launch")
                         romacs-agent-start-deadline)
         ran)))))

(defun romacs-agent--unstarted (session why &optional running)
  "End SESSION unstarted and failed, WHY its reason: shown in its view,
logged (`romacs-agent-issues-record', the usage log), its held notes
sent through another host, unless its supervisor is RUNNING."
  (romacs-agent--raise session (list :type 'unstarted :seq (1+ (romacs-agent-seq session)) :text why))
  (when (fboundp 'romacs-usage-log-note)
    (romacs-usage-log-note "agent-unstarted" :session (romacs-agent-id session) :reason why))
  (unless running (romacs-agent--no-supervisor session)))

(defun romacs-agent--launch-attempt (session launch)
  "Call LAUNCH, which launches SESSION, as one launch attempt with a
deadline (`romacs-agent-start-deadline', from the launch:
`romacs-agent--attempted')."
  (romacs-agent--attempted session (romacs-agent--attempt session) t launch))

(defun romacs-agent--attempted (session token now launch)
  "Call LAUNCH, SESSION's launch attempt TOKEN, unless the attempt is over
\(its deadline passed, another began).  An error or a quit in it ends
SESSION unstarted and failed, saying why, while it is `starting', as a
supervisor that never came up does: no attach is left to, and what waits
for its start would wait for ever.  NOW, called from where the attempt
began: the error then reaches that caller too."
  (when (romacs-agent--attempt-current-p session token)
    ;; Its deadline from now, the launch's start.
    (setf (nth 1 (gethash session romacs-agent--attempts))
          (run-at-time romacs-agent-start-deadline nil #'romacs-agent--attempt-due session token))
    (condition-case err (funcall launch)
      ((error quit)
       (when (eq (romacs-agent-state session) 'starting)
         (romacs-agent--unstarted session (format "its supervisor could not start: %s" (error-message-string err))))
       (when now (signal (car err) (cdr err)))))))

(defun romacs-agent--stop-then (session then)
  "Stop SESSION's harness, then call THEN: once its unit is gone, as the
next run takes the unit's name; at once when it ran detached."
  (if-let* ((unit (romacs-agent-unit session)))
      (make-process :name "romacs-agent-restart" :noquery t :connection-type 'pipe
                    :command (list "systemctl" "--user" "stop" unit)
                    :sentinel (lambda (process _event) (unless (process-live-p process) (funcall then))))
    (romacs-agent--stop-harness session)
    (funcall then)))

(defvar romacs-agent--relaunching (make-hash-table :test #'eq :weakness 'key)
  "The sessions a relaunch stopped and resumes once their run is gone
\(`romacs-agent--resume-when-gone'): the first resume takes one from here
\(`romacs-agent--resume-now'), and its old run's end resumes none
\(`romacs-agent--sentinel').")

(defun romacs-agent--relaunch (session &optional before)
  "Run SESSION's harness anew, its conversation where its journal now has
it (a rollback's, a renewal's): stopped first when it runs.  BEFORE, when
given, is called just before the resume."
  (if (not (process-live-p (romacs-agent-connection session)))
      (progn (when before (funcall before)) (romacs-agent-resume session))
    ;; Held from here: nothing more goes to the run it ends, attached still
    ;; while it stops (its exit, or the resume, starts the next run's state).
    (setf (romacs-agent-driver-state session) (plist-put (romacs-agent-driver-state session) :relaunching t))
    (puthash session t romacs-agent--relaunching)
    (condition-case err
        (romacs-agent--stop-then session (lambda () (romacs-agent--resume-when-gone session 50 before)))
      ;; Its stop not even started: held still, as for one that does not stop.
      (error (remhash session romacs-agent--relaunching)
             (romacs-agent--not-stopped session)
             (signal (car err) (cdr err))))))

(defun romacs-agent--not-stopped (session)
  "SESSION's old run did not stop for its relaunch: held still, so nothing
goes to the conversation it left; a stop and a resume go on."
  (romacs-agent--raise session (list :type 'error :text "Its harness did not stop for the relaunch: stop it, then resume it")))

(defun romacs-agent--resume-when-gone (session tries &optional before)
  "Resume SESSION once its connection to the stopped supervisor is gone,
looking again for TRIES tenths of a second; BEFORE as `romacs-agent--relaunch'.
Not once it was resumed meanwhile, nor cancelled: nothing runs then.  A
settled one goes on, as a message to it does."
  (cond ((not (gethash session romacs-agent--relaunching)))
        ((romacs-agent-cancelled session) (remhash session romacs-agent--relaunching))
        ((not (process-live-p (romacs-agent-connection session)))
         (remhash session romacs-agent--relaunching)
         (when before (funcall before))
         (romacs-agent-resume session))
        ((> tries 0) (run-at-time 0.1 nil #'romacs-agent--resume-when-gone session (1- tries) before))
        (t (remhash session romacs-agent--relaunching)
           (romacs-agent--not-stopped session))))

(defun romacs-agent--restarted (session)
  "Resume SESSION on its selection, once its harness and its unit are gone;
not one cancelled or settled meanwhile."
  (when (and (plist-get (romacs-agent-pending-selection session) :stopped)
             (not (process-live-p (romacs-agent-connection session)))
             (romacs-agent--goes-on-p session))
    ;; Its unit stopped, confirmed: ended, whatever socket it left, so its
    ;; journal is this server's to note the switch in.
    (when (eq (romacs-agent-state session) 'detached) (setf (romacs-agent-state session) 'ended))
    (romacs-agent--commit-switch session)
    ;; Messages go on waiting until the new supervisor is there to take them.
    (setf (romacs-agent-pending-selection session) (list :state 'resuming))
    (romacs-agent--changed session)
    (romacs-agent-resume session)))

;;; Lifecycle

(defun romacs-agent--derive-legacy-segments (session)
  "Derive exact segments for legacy SESSION from `manifest.json' and `renew' notes.
Returns nil when SESSION switched harnesses (`startHarness' or `run' note),
lost its conversation on rehome, or has a `renew' note with a null id."
  (or (romacs-agent-segments session)
      (let* ((manifest (romacs-agent--manifest-of session))
             (start (or (and manifest (romacs-agent--value (gethash "startHarness" manifest)))
                        (romacs-agent--switched-from session)))
             (harness-name (and manifest (romacs-agent--value (gethash "harness" manifest))))
             (harness (if (and (stringp harness-name) (not (string-empty-p harness-name)))
                          (intern harness-name)
                        (romacs-agent-harness session)))
             (config-dir (or (and manifest (romacs-agent--value (gethash "configDir" manifest)))
                             (romacs-agent-config-dir session)))
             (current-id (or (and manifest (romacs-agent--value (gethash "harnessSession" manifest)))
                             (romacs-agent-harness-session session))))
        (when (and (not start) harness (stringp current-id) (not (string-empty-p current-id)))
          (require 'romacs-agent-kept)
          (unless (or (cl-some (lambda (n) (eq (gethash "lost" n) t))
                               (romacs-agent--journal-notes session "cwd"))
                      (cl-some (lambda (n)
                                 (let ((h (romacs-agent--value (gethash "harness" n))))
                                   (and (stringp h) (not (eq (intern h) harness)))))
                               (romacs-agent--journal-notes session "run")))
            (romacs-agent--legacy-chain
             (romacs-agent--journal-notes session "renew") harness config-dir current-id))))))

(defun romacs-agent--seed-segments (session)
  "Seed SESSION's segments from on-disk `manifest.json' or exact `renew' notes."
  (unless (romacs-agent-segments session)
    (when-let* ((manifest (romacs-agent--manifest-of session)))
      (if-let* ((existing (romacs-agent--segments-of (gethash "segments" manifest))))
          (romacs-agent--set-segments session existing)
        (when-let* ((derived (romacs-agent--derive-legacy-segments session)))
          (romacs-agent--set-segments session derived))))))

(defun romacs-agent--put-harness-session (session native &rest extra)
  "Write NATIVE as SESSION's `harnessSession' (and any EXTRA manifest fields),
seeding exact legacy segments and recording NATIVE in `segments'."
  (romacs-agent--seed-segments session)
  (when (and native (not (romacs-agent--legacy-incomplete-p session)))
    (romacs-agent--record-segment session (romacs-agent-harness session)
                                  (romacs-agent-config-dir session) native))
  (apply #'romacs-agent--manifest-put session
         "harnessSession" (or native :null)
         (append (when (romacs-agent-segments session)
                   (list "segments" (romacs-agent--segments-object (romacs-agent-segments session))))
                 extra)))

(defun romacs-agent--session-segments (session)
  "SESSION's exact harness segments, oldest first: each (:harness :config-dir :id).
Returns explicit `segments' from the manifest when present; otherwise
derives them from `renew' notes (`romacs-agent--derive-legacy-segments')."
  (romacs-agent--derive-legacy-segments session))

(defun romacs-agent--live-host-p (session)
  "Whether SESSION has a live supervisor connection or listening host socket."
  (or (process-live-p (romacs-agent-connection session))
      (and (romacs-agent-host-socket session)
           (romacs-agent--supervisor-listens-p session))))

(defun romacs-agent--manifest (session argv)
  (romacs-agent--seed-segments session)
  (when (and (romacs-agent-harness-session session)
             (not (romacs-agent--legacy-incomplete-p session)))
    (romacs-agent--record-segment session (romacs-agent-harness session)
                                  (romacs-agent-config-dir session)
                                  (romacs-agent-harness-session session)))
  (romacs-agent--write-json
   (expand-file-name "manifest.json" (romacs-agent-dir session))
   (romacs-mcp--object "id" (romacs-agent-id session) "harness" (symbol-name (romacs-agent-harness session))
                       "provider" (romacs-agent-provider session)
                       "configDir" (or (romacs-agent-config-dir session) :null)
                       "cwd" (romacs-agent-cwd session) "title" (romacs-agent-title session)
                       "titleAuto" (if (romacs-agent-title-auto session) t :false)
                       "imported" (let ((imported (romacs-agent-imported session)))
                                    (if imported (apply #'romacs-mcp--object "path" (plist-get imported :path)
                                                        "size" (plist-get imported :size)
                                                        (and (plist-get imported :harness)
                                                             (list "harness" (symbol-name (plist-get imported :harness)))))
                                      :null))
                       ;; Once it switched harness, the one its records began in: kept.
                       "startHarness" (or (romacs-agent--switched-from session) :null)
                       ;; A per-turn harness's thread, known before any turn when imported.
                       "harnessSession" (or (romacs-agent-harness-session session) :null)
                       "segments" (if (romacs-agent-segments session)
                                      (romacs-agent--segments-object (romacs-agent-segments session))
                                    :null)
                       "created" (float-time) "argv" (vconcat argv)
                       "unit" (or (romacs-agent-unit session) :null)
                       "options" (romacs-agent--options-object (romacs-agent-options session))
                       "switch" (romacs-agent--switch-object session)
                       "seenSeq" (or (romacs-agent-seen-seq session) :null)
                       "settledSeq" (or (romacs-agent-settled-seq session) :null)
                       ;; Read by builds before `romacs-agent--host-socket', a
                       ;; rollback to one among them.
                       "hostSocket" (romacs-agent-host-socket session))))

(defun romacs-agent--before-launch (session)
  "Make SESSION ready for its supervisor's launch (`romacs-agent--launch')."
  ;; A notes-only host of it is let go: this supervisor takes the lock as
  ;; it ends, and is the one attached.
  (romacs-agent--end-notes-host session)
  ;; The process launching it attaches it: its relays lead here from the start.
  (romacs-agent-relay-claimed (romacs-agent-id session))
  (romacs-agent--set-stopped session nil))

(defun romacs-agent--run-note (session)
  "The note SESSION's supervisor journals first, where its run's records
start: the instance it is launched on, and the credentials stamp its
launch finds by its harness's driver in the directory the harness gets
\(`romacs-agent--home-stamp'): a refusal or a turn gone through in this
run is of that login (`romacs-agent--attempt-stamp')."
  (let ((stamp (romacs-agent--home-stamp (romacs-agent-harness session) (romacs-agent-config-dir session))))
    (json-serialize
     (romacs-mcp--object "type" "run" "provider" (romacs-agent-provider session)
                         "harness" (symbol-name (romacs-agent-harness session))
                         ;; Its two parts: the file, and its time to the nanosecond.
                         "credentials" (if (romacs-agent--valid-stamp-p stamp) (car stamp) :null)
                         "stamp" (if (romacs-agent--valid-stamp-p stamp) (romacs-agent--time-text (cdr stamp)) :null)))))

(defun romacs-agent--seq-floor (session)
  "`--seq-floor' and SESSION's last seq, for a host to number on from, or
nil at none: its records in SQLite (`romacs-agent-events-p') included,
which no host reads, so its journal or ring goes on from them."
  (let ((seq (max (romacs-agent-seq session)
                  (if (romacs-agent-events-p session) (1- (romacs-agent-events-end session)) 0))))
    (and (> seq 0) (list "--seq-floor" (number-to-string seq)))))

(defun romacs-agent--host-command (session argv input images)
  "Build `romacs-agent-host' argv for SESSION running ARGV with INPUT/IMAGES.
Uses memory-only `--ring' mode (with `--log' when known) for ring-capable
harnesses, its journal otherwise, numbered on from its last seq
\(`romacs-agent--seq-floor')."
  (let* ((host (romacs-agent--program "romacs-agent-host"))
         (ring (romacs-agent--ring-launch-p session)))
    (append (list host "--dir" (romacs-agent-dir session)
                  "--socket" (romacs-agent-host-socket session)
                  "--note" (romacs-agent--run-note session))
            (romacs-agent--seq-floor session)
            (and ring (cons "--ring" (and (stringp ring) (list "--log" ring))))
            (and input (list "--input" input))
            (and images (list "--input-images" (json-serialize (vconcat images))))
            (cons "--" argv))))

(defun romacs-agent--launch (session argv &optional input images)
  "Run SESSION's supervisor with harness ARGV, as a user unit when a user
manager answers, else detached.  INPUT is a file the supervisor gives the
harness as its whole stdin, and IMAGES what the journal keeps as attached
to it."
  (romacs-agent--before-launch session)
  (let* ((command (romacs-agent--host-command session argv input images))
         (unit (format "romacs-agent-%s" (romacs-agent--key (romacs-agent-id session))))
         (default-directory (file-name-as-directory (romacs-agent-cwd session))))
    (make-directory (file-name-directory (romacs-agent-host-socket session)) t)
    (set-file-modes (file-name-directory (romacs-agent-host-socket session)) #o700)
    ;; Arguments (paths, a directory) go out as UTF-8, whatever the locale:
    ;; the supervisor reads UTF-8.  The harness gets the editor's
    ;; environment but for the editor's own launch variables.
    (if (zerop (let* ((coding-system-for-write 'utf-8-unix)
                      ;; Named from the editor's environment, before it is cleared.
                      (dropped (romacs-agent--dropped-variables))
                      (process-environment (romacs-agent--harness-environment)))
                 (apply #'call-process "systemd-run" nil nil nil
                      (append (list "--user" "--quiet" "--collect" (concat "--unit=" unit)
                                    "--slice=romacs-agents.slice"
                                    (concat "--working-directory=" (expand-file-name default-directory)))
                              (mapcar (lambda (p) (concat "--property=" p)) romacs-agent-unit-properties)
                              ;; Nor from the user manager's own environment.
                              (list (concat "--property=UnsetEnvironment="
                                            (string-join dropped " ")))
                              (romacs-agent--environment-arguments)
                              (cons "--" command)))))
        (setf (romacs-agent-unit session) unit)
      ;; A session the agents service started is tracked, or not started:
      ;; said as a launch that failed is.
      (when (plist-get (romacs-agent-options session) :tracked)
        (error "Session %s is not started: no user unit could be made for its host" (romacs-agent-title session)))
      (let ((coding-system-for-write 'utf-8-unix)
            (process-environment (romacs-agent--harness-environment)))
        (apply #'call-process "setsid" nil 0 nil "--fork" command))
      (setf (romacs-agent-unit session) nil))
    ;; It numbers its records from now on: notes wait for it to attach.
    (puthash (romacs-agent-id session) (romacs-agent-seq session) romacs-agent--launched)
    (romacs-agent--manifest session argv)))

(defun romacs-agent--project-default ()
  "The directory a new session works in by default: the current
project's root, else `default-directory'.  The harness's own
configuration directory comes from its instance, never from here."
  (let ((project (project-current nil)))
    (if project (project-root project) default-directory)))

(defun romacs-agent--start-arguments (directory)
  "`romacs-agent-start''s arguments, asked for, DIRECTORY offered.
A chat opens with no initial prompt."
  (let* ((cwd (read-directory-name "Project directory: " directory))
         (selection (romacs-agent--read-selection current-prefix-arg (equal current-prefix-arg '(16)))))
    (list cwd nil nil (car selection) (cdr selection))))

(defun romacs-agent--start-instance (provider)
  "The instance a session started under PROVIDER runs on: PROVIDER an
instance's name, or a harness (a symbol) whose pool picks one
\(`romacs-agent-pool-pick'); nil, `romacs-agent-default-provider', else the
first enabled instance's harness's pool.  A `user-error' says why none can
start there: unknown, disabled, or its configuration directory missing."
  (let* ((name (or provider (romacs-agent--default-provider-name)
                   (plist-get (romacs-agent--configured (romacs-agent--default-provider)) :harness)))
         (pool (and (symbolp name) name))
         (instance (or (and pool (romacs-agent-pool-pick pool))
                       (and pool (romacs-agent-pool pool)
                            (user-error "Every %s account's sign-in is refused: sign in again" pool))
                       (romacs-agent--configured name)
                       (user-error "No agent provider %s; configured: %s" name
                                   (mapconcat #'identity (cl-loop for i in (romacs-agent-instances)
                                                                  when (plist-get i :enabled) collect (plist-get i :name))
                                              ", ")))))
    (unless (plist-get instance :enabled)
      (user-error "Agent provider %s is disabled" (plist-get instance :name)))
    ;; The directory as configured: the harness's default too, when named.
    (romacs-agent--check-config-dir (plist-get instance :name) (plist-get instance :config-dir))
    (romacs-agent--check-companions)
    instance))

;;;###autoload
(defun romacs-agent-start (cwd &optional prompt title provider options known)
  "Start a session working in the project directory CWD under instance
PROVIDER (a name in `romacs-agent-providers', by default
`romacs-agent-default-provider'), sending PROMPT when given.  OPTIONS is a plist: :model and :effort for
the harness, :role, :parent (the delegating session's id) and :request
\(its client request id) for the record, :id its id when it is made
before it.  KNOWN, when given, is called
with the session before its harness starts.  Return the session.
Interactively, open the chat without sending an initial prompt."
  (interactive (romacs-agent--start-arguments (romacs-agent--project-default)))
  (let* ((instance (romacs-agent--start-instance provider))
         ;; A T3 id names its instance.
         (name (plist-get instance :name))
         (session (progn
                    (romacs-agent--create
                     :id (or (plist-get options :id) (romacs-agent--uuid)) :harness (plist-get instance :harness) :provider name
                     :options (romacs-agent--instance-options instance (cl-loop for (key value) on options by #'cddr
                                                                                unless (eq key :id) append (list key value)))
                     :config-dir (romacs-agent--config-dir instance) :cwd (expand-file-name cwd)
                     ;; The project's name until the first prompt names it.
                     :title (or title (file-name-nondirectory (directory-file-name (expand-file-name cwd))))
                     :title-auto (null title)))))
    (when known (funcall known session))
    (let ((prompt (and prompt (not (string-empty-p prompt)) prompt)))
      (if (romacs-agent--per-turn-p session)
          ;; No harness runs until a prompt starts a turn.
          (progn (setf (romacs-agent-state session) 'idle)
                 (romacs-agent--changed session)
                 (romacs-agent--manifest session nil)
                 (when prompt (romacs-agent-send session prompt)))
        (romacs-agent--launch-attempt
         session
         (lambda ()
           (romacs-agent--launch session (romacs-agent--argv session nil))
           (romacs-agent--attach session romacs-agent--launch-tries)
           ;; Its first prompt goes once its harness is ready.
           (when prompt (romacs-agent-send session prompt))))))
    (when (called-interactively-p 'any) (romacs-agent-show session))
    session))

(defun romacs-agent--create (&rest fields)
  "A new session of FIELDS (`romacs-agent--make''s, :id among them),
known, with its private directory."
  (let* ((id (plist-get fields :id))
         (session (apply #'romacs-agent--make
                         :dir (expand-file-name id (romacs-agent--state-root))
                         :host-socket (romacs-agent--host-socket id)
                         fields)))
    (make-directory (romacs-agent-dir session) t)
    (set-file-modes (romacs-agent-dir session) #o700)
    (puthash id session romacs-agent--sessions)
    (romacs-agent--index session)
    session))

(defun romacs-agent--conversation (harness config-dir thread)
  "The session going on with HARNESS's conversation THREAD in CONFIG-DIR,
known or recorded (and loaded then), or nil.  Sessions are named by the
conversation's identity: one directory per conversation, so every server
finds the one that goes on with it.  Sessions imported before took
THREAD itself as their id."
  (let ((legacy (expand-file-name thread (romacs-agent--state-root))))
    (or (romacs-agent--native-session harness config-dir thread)
        ;; Loaded by the name its conversation's identity gave it: still that
        ;; conversation, unless it moved to another instance since.
        (and (romacs-agent--load (expand-file-name (romacs-agent--import-id harness config-dir thread)
                                                   (romacs-agent--state-root)))
             (romacs-agent--native-session harness config-dir thread))
        (and (file-directory-p legacy) (romacs-agent--load legacy)
             (romacs-agent--native-session harness config-dir thread)))))

(defun romacs-agent-import (harness thread transcript cwd title provider config-dir &optional options)
  "A session going on with HARNESS's own conversation THREAD, kept in its
TRANSCRIPT, in CWD, titled TITLE, under instance PROVIDER run with
CONFIG-DIR (nil: the harness's default), started with OPTIONS as
`romacs-agent-start' takes them (a delegated task's :parent, :wake and
:request among them).  A persistent harness resumes THREAD at once; a
per-turn one with its first message.  Romacs only reads TRANSCRIPT.  A
session already going on with THREAD is continued, OPTIONS unused.  An
import that fails before its supervisor starts leaves nothing behind:
its directory would otherwise tell every later import that another
Romacs is resuming THREAD.  Once started, the supervisor owns it."
  (unless (funcall (or (plist-get (romacs-agent--driver-of harness) :native-id-p) #'stringp) thread)
    (user-error "Not a conversation id: %s" thread))
  ;; Its transcript is what it goes on from: none, nothing is made.
  (unless (and (stringp transcript) (file-readable-p transcript))
    (user-error "No transcript of conversation %s to go on from: %s" thread (or transcript "none given")))
  (romacs-agent--check-config-dir provider config-dir)
  (romacs-agent--check-companions)
  (let ((id (romacs-agent--import-id harness config-dir thread))
        (existing (romacs-agent--conversation harness config-dir thread)))
    (if existing
        (romacs-agent--continue existing)
      (make-directory (romacs-agent--state-root) t)
      (let ((dir (expand-file-name id (romacs-agent--state-root))) (session nil))
        ;; Made once: a second server importing it meanwhile is told so.
        (condition-case nil (make-directory dir)
          (file-already-exists (user-error "Another Romacs is resuming this conversation: try again")))
        (unwind-protect
            (progn
              (setq session (romacs-agent--create
                             :id id :harness harness :provider provider :config-dir config-dir :cwd cwd :title title
                             :harness-session thread :options options
                             :imported (list :path transcript :size (file-attribute-size (file-attributes transcript)))))
              (if (romacs-agent--per-turn-p session)
                  (romacs-agent--manifest session nil)
                (let ((argv (romacs-agent--argv session t)))
                  ;; Its supervisor's from here.
                  (setq dir nil)
                  (romacs-agent--launch-attempt
                   session (lambda ()
                             (romacs-agent--launch session argv)
                             (romacs-agent--attach session romacs-agent--launch-tries)))))
              (setq dir nil)
              (when (romacs-agent--per-turn-p session)
                (setf (romacs-agent-state session) 'idle)
                (romacs-agent--changed session))
              session)
          ;; Failed before: no session, no request naming it, and no
          ;; directory claiming one.
          (when dir
            (remhash id romacs-agent--sessions)
            (when (plist-get options :request)
              (remhash (cons (plist-get options :parent) (plist-get options :request)) romacs-agent--requests))
            (delete-directory dir t)))))))

(defun romacs-agent-fork (session)
  "Start a session going on from SESSION's conversation as it stands, in
its directory, on its instance, model and effort, by its harness's own
fork: SESSION's harness and its transcript are not touched, and both go
on apart.  Its first record says what it was forked from, so its chat
shows SESSION's transcript to there.  Refused while SESSION's harness is
busy, or after it ended in the middle of a turn: half a turn is no state
to go on from.  A delegating session's fork has none of its tasks: they
go on reporting to SESSION.  A delegated task's fork works in its
directory, the task's worktree, but has no :worktree or :branch of its
own: the task's parent merges the task's.  Return the new session."
  (unless (romacs-agent--harness-get session :forks)
    (user-error "%s cannot fork a session" (romacs-agent--harness-get session :display)))
  (unless (romacs-agent--harness-free-p session)
    (user-error "Session %s is busy: fork it when it is idle" (romacs-agent-title session)))
  (when (romacs-agent-interrupted session)
    (user-error "Session %s ended in the middle of a turn: resume it, then fork it when it is idle"
                (romacs-agent-title session)))
  (unless (or (> (romacs-agent-turns session) 0) (romacs-agent-input-seq session) (romacs-agent-imported session))
    (user-error (if (plist-get (romacs-agent-options session) :fork)
                    "Session %s is a fork with nothing of its own yet: send it a message first"
                  "Session %s has no conversation to fork yet")
                (romacs-agent-title session)))
  (let ((instance (romacs-agent--configured (romacs-agent-provider session))))
    ;; The harness finds the conversation in the directory it was kept in.
    (unless (and instance (equal (romacs-agent--config-dir instance) (romacs-agent-config-dir session)))
      (user-error "Session %s's instance %s no longer keeps its conversations where it did"
                  (romacs-agent-title session) (romacs-agent-provider session))))
  (romacs-agent-start (romacs-agent-cwd session) nil
                      (format "%s (fork)" (string-remove-suffix " (fork)" (romacs-agent-title session)))
                      (romacs-agent-provider session)
                      (append (romacs-agent--wanted session) (list :fork (romacs-agent--native-id session)))
                      ;; Journaled before its supervisor's first record, which follows on from it.
                      (lambda (fork) (romacs-agent--note fork (romacs-agent--fork-note session 0)))))

(defun romacs-agent--fork-note (source after)
  "The note saying a fork goes on from SOURCE as it stands now; AFTER is
the seq of SOURCE's the fork's last such note took it to, 0 for none."
  (romacs-mcp--object "type" "fork" "from" (romacs-agent-id source) "title" (romacs-agent-title source)
                      "seq" (romacs-agent-seq source) "turns" (romacs-agent-turns source) "after" after))

(defun romacs-agent--refork (session)
  "SESSION's next run forks its source again: when the source went on since
SESSION's last fork note, a new one says how far the fork now goes."
  (when-let* ((forking (romacs-agent--harness-get session :forks))
              ((funcall forking session))
              (forked (plist-get (romacs-agent-options session) :forked))
              (source (romacs-agent-get (car forked)))
              ((> (romacs-agent-seq source) (cadr forked))))
    (romacs-agent--note session (romacs-agent--fork-note source (cadr forked)))))

(defun romacs-agent--continuation (session)
  "Choose how SESSION can continue, without starting or attaching it."
  (cond ((romacs-agent--per-turn-p session) 'turn)
        ((process-live-p (romacs-agent-connection session)) 'attached)
        ((eq (plist-get (romacs-agent-pending-selection session) :state) 'restarting) 'restart)
        ((when-let* ((socket (romacs-agent-host-socket session))) (file-exists-p socket)) 'attach)
        (t 'resume)))

(defun romacs-agent--check-continuation (session)
  "Check SESSION's continuation prerequisites without changing the session."
  (unless (eq (romacs-agent-state session) 'starting)
    (pcase (romacs-agent--continuation session)
      ('turn (romacs-agent--check-session-config session))
      ('attached (unless (romacs-agent-stopped session)
                   (romacs-agent--check-message-run session t))
                 ;; Its directory gone, it is resumed elsewhere.
                 (when (romacs-agent--cwd-gone-p session)
                   (romacs-agent--check-resume session)))
      ('attach (unless (romacs-agent--listening-p (romacs-agent-host-socket session))
                 (romacs-agent--check-resume session)))
      ('resume (romacs-agent--check-resume session)))))

(defun romacs-agent--continue (session)
  "SESSION, going on: attached to its supervisor when one runs, else
resumed; a per-turn harness goes on with its next message.  One a
worker folds still goes on once it is folded."
  (pcase (romacs-agent--continuation session)
    ;; A stopped supervisor leaves its socket behind.
    ('attach (unless (processp (romacs-agent--attach session 0))
               (romacs-agent-resume session)))
    ('resume (romacs-agent-resume session)))
  session)

(defun romacs-agent--when-attached (session function &optional tries)
  "Call FUNCTION once SESSION is attached, if it is within a launch's
window (`romacs-agent--launch-tries'), as long as attaching is tried."
  (if (process-live-p (romacs-agent-connection session))
      (funcall function)
    (let ((tries (or tries romacs-agent--launch-tries)))
      (when (> tries 0)
        (run-at-time 0.1 nil #'romacs-agent--when-attached session function (1- tries))))))

(defun romacs-agent-send (session text &optional delivered valid images messages user)
  "Send TEXT to SESSION's harness as the user's next message, then call
DELIVERED, when given: at once when it may go (`romacs-agent--may-write-p'),
into the turn under way when its harness takes that, else once it may.
VALID, when given, is asked as it goes: nil drops it.  IMAGES are the
files the user attached to it.  MESSAGES: it comes from other sessions
\(`romacs-agent--input').  USER: its user wrote it, theirs to change
while it waits.  `user-error' when its harness ended: resume it."
  (romacs-agent--admit session (romacs-agent-item text :images images :messages messages
                                                  :delivered delivered :valid valid :user user)))

(defun romacs-agent-interrupt (session)
  "Interrupt SESSION's turn; queued messages stay.  A per-turn harness's
run ends (its supervisor journals the exit): the next message continues
its thread."
  (let ((how (funcall (romacs-agent--harness-get session :interrupt) session)))
    (pcase how
      ;; The harness alone: the supervisor goes on to journal its exit.
      ('signal (when-let* (((process-live-p (romacs-agent-connection session)))
                           (pid (romacs-agent-harness-pid session)))
                 (signal-process pid 'TERM)))
      ('nil (user-error "Session %s has no turn to interrupt yet" (romacs-agent-title session)))
      (_ (romacs-agent--line session how)))))

(defun romacs-agent-respond (session request-id allow &optional message by)
  "Answer SESSION's approval REQUEST-ID: ALLOW, as a driver's :respond
takes it, allows (t, or a plist of :answers or :always), else it is denied
with MESSAGE.  BY is who answered: `user' or `policy' (this editor's), or
an actor, a plist of :kind (`user' or `policy'), :login and :client.  A
note says so in SESSION's records first, so every view shows who decided
\(doc/agent-protocol.org, Attribution).  A request is
answered once in its run, by whoever answers first: an editor's user,
its policy, or another machine's through its service."
  (unless (gethash request-id (romacs-agent-approvals session)) (user-error "No such approval request"))
  (when (member request-id (plist-get (romacs-agent-driver-state session) :answered))
    (user-error "That request is answered"))
  (let ((plan (when-let* ((plan-p (romacs-agent--harness-get session :presented-plan-p)))
                (funcall plan-p session request-id))))
    ;; Claimed before anything is written, which may wait on the host:
    ;; let go of only should its answer not be written.
    (setf (romacs-agent-driver-state session)
          (plist-put (romacs-agent-driver-state session) :answered
                     (cons request-id (plist-get (romacs-agent-driver-state session) :answered))))
    (condition-case err
        (romacs-agent--answer session request-id (if (and plan allow) t allow) message by)
      ((error quit)
       (setf (romacs-agent-driver-state session)
             (plist-put (romacs-agent-driver-state session) :answered
                        (delete request-id (plist-get (romacs-agent-driver-state session) :answered))))
       (signal (car err) (cdr err))))
    ;; Written: whatever follows, it stays answered.  Its presented plan
    ;; allowed: the harness back in the mode it had before plan mode, as
    ;; its own client does.
    (when (and plan allow) (romacs-agent-set-plan session nil))))

(defun romacs-agent--answer (session request-id allow message by)
  "Write SESSION's answer ALLOW (MESSAGE) to REQUEST-ID, BY's note first.
A presented plan is allowed once: its ALLOW is t, no rule for the session."
  (let ((line (funcall (romacs-agent--harness-get session :respond) session request-id allow message)))
    (when-let* ((actor (romacs-agent--actor by)))
      (let ((note (romacs-mcp--object
                   "type" "answer" "request" request-id "by" (symbol-name (plist-get actor :kind))
                   "login" (or (plist-get actor :login) :null) "client" (or (plist-get actor :client) :null)
                   "decision" (if allow "allow" "deny")
                   "scope" (if (and (consp allow) (plist-get allow :always)) "session" "once")
                   "reason" (or message :null)
                   "answers" (let ((object (romacs-mcp--object)))
                               (pcase-dolist (`(,question . ,answer) (and (consp allow) (plist-get allow :answers)))
                                 (puthash question answer object))
                               object))))
        (romacs-agent--note session note)
        (when-let* ((turn-uuid (gethash session romacs-agent--turn-uuids)))
          (let ((copy (copy-hash-table note)))
            (puthash "turnUuid" turn-uuid copy)
            (romacs-agent--romacs-log session copy)))))
    (romacs-agent--line session line)))

(defun romacs-agent--unsupervised-state (session)
  "The state SESSION reads with no supervisor to attach to, its records'
state given: nil when that stands (`ended', or `idle' between a per-turn
harness's runs); else ended if stopped here (`romacs-agent--ended-state'),
detached if a supervisor ever ran it or its harness runs per turn, and
unstarted if none did."
  (let ((state (romacs-agent-state session)) (per-turn (romacs-agent--per-turn-p session)))
    (unless (or (eq state 'ended) (and per-turn (eq state 'idle)))
      (cond ((romacs-agent-stopped session) (romacs-agent--ended-state session))
            ((or per-turn (romacs-agent--recorded-p session)) 'detached)
            (t 'unstarted)))))

(declare-function romacs-agent-watch-stop "romacs-agent-watch" (session))

(defun romacs-agent-stop (session &optional reaped)
  "End SESSION: its unit stops, ending the harness and everything it started.
It reads ended, not detached: its supervisor, stopped too, journals no end.
REAPED: its task is done and it only sleeps (`romacs-agent-reaped-p'); it
reads idle, and its next message resumes it."
  (unless reaped (romacs-agent-watch-stop session))
  (romacs-agent--set-stopped session (if reaped 'reaped t))
  (prog1 (romacs-agent--stop-harness session)
    (unless (or reaped (process-live-p (romacs-agent-connection session))
                (eq (romacs-agent-state session) 'starting))
      (setf (romacs-agent-state session) 'ended)
      (romacs-agent--raise session (list :type 'status :text "stopped")))))

(defun romacs-agent--stop-harness (session)
  "Stop SESSION's current harness without changing its stop or watch records."
  (cond ((romacs-agent-unit session)
         (call-process "systemctl" nil 0 nil "--user" "stop" (romacs-agent-unit session)))
        ;; Detached, only while attached: the pids are then the live
        ;; supervisor's, not ones an ended one left for others to reuse.
        ((process-live-p (romacs-agent-connection session))
         (when-let* ((pid (romacs-agent--host-pid session))) (signal-process pid 'TERM))
         (when-let* ((pid (romacs-agent-harness-pid session))) (signal-process pid 'TERM)))
        ;; Just launched: stopped once attached.
        ((eq (romacs-agent-state session) 'starting)
         (romacs-agent--when-attached session (lambda () (romacs-agent--stop-harness session))))))

(declare-function romacs-agent-history-conversation-log-p "romacs-agent-history" (session))

(defun romacs-agent--conversation-p (session)
  "Whether SESSION's harness has a conversation to resume: one imported or
forked, one a message was sent to, or one with a non-empty segment log."
  (or (romacs-agent-imported session) (plist-get (romacs-agent-options session) :fork)
      (romacs-agent-input-seq session) (> (romacs-agent-turns session) 0)
      (and (or (romacs-agent-segments session) (romacs-agent-harness-session session))
           (progn (require 'romacs-agent-history)
                  (romacs-agent-history-conversation-log-p session)))))

(defvar romacs-agent--resuming (make-hash-table :test #'equal)
  "The ids of the sessions resumed whose launch waits for their move.")

(defconst romacs-agent--resume-reach (* 4 1024 1024)
  "How far back from its journal's end a resume looks for the last record
it has seen (`romacs-agent--journal-after'): further, it reads on from
where its last run began.")

(defun romacs-agent--read-on-from-seen (session)
  "What SESSION's last supervisor journaled is read on, as it attaches,
from the last record it has seen, not from where that run began: a long
run is not read again.  Its records' place now, moved or not."
  (when-let* ((from (and (> (romacs-agent-seq session) 0)
                         (romacs-agent--journal-after session (romacs-agent-seq session) romacs-agent--resume-reach)))
              ((integerp from)))
    (setf (romacs-agent-journal-start session) from)))

(defun romacs-agent-resume (session)
  "Run SESSION's harness again on its conversation, after it ended, in the
configuration directory its instance had when it started: the harness
keeps the conversation there."
  (when (process-live-p (romacs-agent-connection session))
    (user-error "Session %s is still attached" (romacs-agent-title session)))
  (when (romacs-agent--per-turn-p session)
    (user-error "Session %s continues with its next message" (romacs-agent-title session)))
  ;; Resumed already, waiting for its move: that launch drains the queue.
  (unless (gethash (romacs-agent-id session) romacs-agent--resuming)
    (romacs-agent--resume-now session)))

(defun romacs-agent--check-resume (session)
  "Check SESSION's configuration directory and launch companions."
  (romacs-agent--check-session-config session)
  (romacs-agent--check-companions))

(defun romacs-agent--resume-now (session)
  "Resume SESSION (`romacs-agent-resume'), its launch once it is moved."
  (romacs-agent--check-resume session)
  (remhash session romacs-agent--relaunching)
  (romacs-agent--rehome session)
  (romacs-agent--refork session)
  (setf (romacs-agent-state session) 'starting (romacs-agent-driver-state session) (romacs-agent--driver-anew session)
        (romacs-agent-startup-pending session) nil)
  (romacs-agent--changed session)
  ;; A turn the harness's end cut short goes on (Claude Code's own switch).
  (let ((environment (append (romacs-agent--harness-get session :resume-environment) process-environment)))
    ;; A launch that fails, is quit or never runs ends it failed
    ;; (`romacs-agent--launch-attempt').
    (puthash (romacs-agent-id session) t romacs-agent--resuming)
    (romacs-agent--launch-attempt
     session
     (lambda ()
       (remhash (romacs-agent-id session) romacs-agent--resuming)
       (romacs-agent--read-on-from-seen session)
       (let ((process-environment environment))
         ;; A conversation that never began (its first run never started) is
         ;; begun, under its own id: there is none to resume.
         (romacs-agent--launch session (romacs-agent--argv session (romacs-agent--conversation-p session))))
       ;; What waited goes once it is ready, after a turn its harness's end
       ;; cut, which it takes up (`romacs-agent--may-write-p').
       (romacs-agent--attach session romacs-agent--launch-tries)))))

;;; One question

(defvar romacs-agent--asks (make-hash-table :test #'equal)
  "A one-shot session's id to its `romacs-agent-ask' handler.")

(defun romacs-agent-ask (prompt resolve reject &rest options)
  "Ask PROMPT of a one-shot session; call RESOLVE with its reply, or
REJECT with why it has none, once.  OPTIONS: :provider (an instance of
`romacs-agent-providers'), :model and :effort (the instance's and the
harness's own defaults when absent), :cwd (default a private empty
directory, removed after) and :title.  The session stops once its first
turn ends.  Return a function that cancels: it stops the session, and
neither callback runs after it."
  (let* ((own (not (plist-get options :cwd)))
         (cwd (or (plist-get options :cwd) (make-temp-file "romacs-agent-ask-" t)))
         (session nil) (settled nil))
    (cl-flet ((settle (function value)
                (unless settled
                  (setq settled t)
                  (when session
                    (remhash (romacs-agent-id session) romacs-agent--asks)
                    (ignore-errors (romacs-agent-stop session)))
                  (when own (ignore-errors (delete-directory cwd t)))
                  (when function (funcall function value)))))
      (let ((handler (lambda (event)
                       (pcase (plist-get event :type)
                         ('done (if (or (plist-get event :error) (not (stringp (plist-get event :text))))
                                    (settle reject (or (plist-get event :text) "the harness answered nothing"))
                                  (settle resolve (plist-get event :text))))
                         ('exit (settle reject (format "the harness exited (%s) before answering"
                                                       (plist-get event :status))))))))
        (condition-case err
            (romacs-agent-start cwd prompt (or (plist-get options :title) "ask") (plist-get options :provider)
                                (list :model (plist-get options :model) :effort (plist-get options :effort)
                                      :role "ask")
                                ;; Known before it launches: a fast run's end is not missed.
                                (lambda (new)
                                  (setq session new)
                                  (puthash (romacs-agent-id new) handler romacs-agent--asks)))
          (error (settle nil nil) (signal (car err) (cdr err)))))
      (lambda () (settle nil nil)))))

(defun romacs-agent--ask-event (session event)
  (when-let* ((handler (gethash (romacs-agent-id session) romacs-agent--asks)))
    (funcall handler event)))

(add-hook 'romacs-agent-event-functions #'romacs-agent--ask-event)

(romacs-mcp-register-method
 "romacs/hello"
 (lambda (peer params)
   (let ((id (gethash "session" params)))
     (process-put peer 'romacs-agent-session id)
     ;; Its incarnation: a resumed harness's relay numbers its calls anew.
     (process-put peer 'romacs-agent-relay (gethash "relay" params))
     (when-let* ((session (romacs-agent-get id)))
       (romacs-mcp-own-peer peer)
       ;; A session another process is attached to: its relay belongs
       ;; there, through its route, and retries until the route leads there.
       (unless (process-live-p (romacs-agent-connection session))
         (when (romacs-agent--ensure-attached id)
           (run-at-time 0 nil (lambda () (when (memq peer romacs-mcp--peers) (romacs-mcp--close peer))))))))
   (romacs-mcp--object)))

(provide 'romacs-agent)

(require 'romacs-agent-queue)
(require 'romacs-agent-pools)
(require 'romacs-agent-kept)
(require 'romacs-agent-fold)
;; The harnesses Romacs runs.
(require 'romacs-agent-claude)
(require 'romacs-agent-codex)
(require 'romacs-agent-agy)
(require 'romacs-agent-ui)
(require 'romacs-agent-tools)
(require 'romacs-agent-limits-view)
(require 'romacs-agent-watch)
(require 'romacs-agent-store)
(require 'romacs-agent-events)
;;; romacs-agent.el ends here
