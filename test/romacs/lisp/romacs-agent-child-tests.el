;;; romacs-agent-child-tests.el --- A session's supervisor as the editor's child, without local sockets -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Where no local socket is made, and where `romacs-agent-host-supervision'
;; is `child' (Windows's default), a session's supervisor is the editor's
;; child over stdio (romacs-agent-detached-tests.el: the other way).  Each test says
;; which world it is in (`romacs-agent-child-tests--sockets'), so both run
;; on every system.
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-claude)
  (require 'romacs-agent-codex)
  (require 'romacs-agent-agy))

(defmacro romacs-agent-child-tests--sockets (made &rest body)
  "BODY where local sockets are MADE (non-nil) or not."
  (declare (indent 1))
  `(cl-letf (((symbol-function 'romacs-agent--local-sockets-p) (lambda () ,made)))
     ,@body))

(defun romacs-agent-child-tests--session (&rest fields)
  "A session for the tests, its directory a fresh temporary one, with FIELDS."
  (apply #'romacs-agent--make :id "c1c1c1c1-0000-4000-8000-000000000000" :harness 'claude :provider "claude"
         :dir (make-temp-file "romacs-child-" t) :cwd temporary-file-directory
         :host-socket "/run/never/host.sock" fields))

(ert-deftest romacs-agent-child-env-words-become-entries ()
  (should (equal (romacs-agent--env-split '("env" "A=1" "-u" "B" "C=x=y" "prog" "D=not-env"))
                 '(("A=1" "B" "C=x=y") "prog" "D=not-env")))
  (should (equal (romacs-agent--env-split '("prog" "A=1")) '(nil "prog" "A=1")))
  (should (equal (romacs-agent--env-split '("env" "prog")) '(nil "prog"))))

(ert-deftest romacs-agent-child-host-command-names-its-transport ()
  ;; How the supervisor runs, not whether sockets exist, names its attachment.
  (let ((session (romacs-agent-child-tests--session)))
    (let ((romacs-agent-host-supervision 'detached))
      (let ((command (romacs-agent--host-command session '("claude" "-p") nil nil)))
        (should (equal (cadr (member "--socket" command)) "/run/never/host.sock"))
        (should-not (member "--stdio" command))))
    (let ((romacs-agent-host-supervision 'child))
      (let ((command (romacs-agent--host-command session '("claude" "-p") nil nil)))
        (should (member "--stdio" command))
        (should-not (member "--socket" command))
        (should (equal (cdr (member "--" command)) '("claude" "-p")))))))

(ert-deftest romacs-agent-child-hold-gives-the-environment-env-would ()
  (let* ((session (romacs-agent-child-tests--session))
         (romacs-agent--child-starts (make-hash-table :test #'equal))
         (process-environment '("PATH=/bin" "CLAUDE_CONFIG_DIR=/elsewhere"))
         (default-directory temporary-file-directory)
         (kill-emacs-query-functions nil))
    (romacs-agent--hold-child session '("host" "--dir" "D" "--stdio" "--" "env" "CLAUDE_CONFIG_DIR=/mine" "-u" "GONE"
                                        "claude" "-p"))
    (pcase-let ((`(,command ,environment ,directory) (gethash (romacs-agent-id session) romacs-agent--child-starts)))
      (should (equal command '("host" "--dir" "D" "--stdio" "--" "claude" "-p")))
      ;; The words' entries come first: the first of a name wins, and a lone one unsets it.
      (should (equal (seq-take environment 2) '("CLAUDE_CONFIG_DIR=/mine" "GONE")))
      (should (equal directory temporary-file-directory)))
    (should (memq #'romacs-agent--children-at-exit kill-emacs-query-functions))))

(ert-deftest romacs-agent-child-mcp-leaves-out-only-romacs ()
  (let ((session (romacs-agent-child-tests--session))
        (romacs-agent-extra-mcp-servers '(("other" "other-server" ("--x") nil))))
    (cl-letf (((symbol-function 'romacs-agent--extra-mcp-servers) (lambda (_) romacs-agent-extra-mcp-servers)))
      (romacs-agent-child-tests--sockets nil
        (let ((claude (romacs-agent--claude-mcp-servers session)))
          (should-not (gethash "romacs" claude))
          (should (gethash "other" claude)))
        (let ((codex (romacs-agent--codex-mcp-words session)))
          (should-not (cl-some (lambda (word) (string-match-p "mcp_servers\\.romacs\\." word)) codex))
          (should (cl-some (lambda (word) (string-match-p "mcp_servers\\.other\\." word)) codex)))
        (should (equal (mapcar (lambda (server) (gethash "name" server)) (romacs-agent--agy-mcp-servers session))
                       '("other"))))
      ;; A world with local sockets has its runtime directory (no user number asked of Windows).
      (let ((process-environment (cons (concat "XDG_RUNTIME_DIR=" temporary-file-directory) process-environment)))
        (romacs-agent-child-tests--sockets t
          (should (gethash "romacs" (romacs-agent--claude-mcp-servers session))))))))

(ert-deftest romacs-agent-child-harness-is-told-the-tools-are-not-there ()
  (let ((session (romacs-agent-child-tests--session)))
    (romacs-agent-child-tests--sockets nil
      (should (string-search romacs-agent--no-tools-note (romacs-agent--instructions session))))
    (romacs-agent-child-tests--sockets t
      (should-not (string-search romacs-agent--no-tools-note (romacs-agent--instructions session))))))

(ert-deftest romacs-agent-child-runtime-root-asks-no-user-number ()
  (let ((process-environment (append '("XDG_RUNTIME_DIR" "LOCALAPPDATA") process-environment)))
    (cl-letf (((symbol-function 'user-uid) (lambda () (error "No user numbers here"))))
      (romacs-agent-child-tests--sockets nil
        (let ((root (romacs-agent--runtime-root)))
          (should root)
          ;; Beside the state, never in it, where each directory is a session's.
          (should-not (string-prefix-p (romacs-agent--state-root) root))))
      ;; Windows's own place for what is this user's and this machine's, HOME's length no matter.
      (let ((system-type 'windows-nt)
            (process-environment (cons "LOCALAPPDATA=/local" process-environment)))
        (should (equal (romacs-agent--runtime-root) (expand-file-name "/local/romacs/agents/")))
        (let ((process-environment (cons "XDG_RUNTIME_DIR=/run/mine" process-environment)))
          (should (equal (romacs-agent--runtime-root) (expand-file-name "/run/mine/romacs/agents/"))))
        ;; An empty one is none, as the XDG rules read it: never the current directory.
        (let ((process-environment (cons "XDG_RUNTIME_DIR=" process-environment)))
          (should (equal (romacs-agent--runtime-root) (expand-file-name "/local/romacs/agents/")))
          (should (file-name-absolute-p (romacs-agent--sessions-base)))
          (should-not (string-prefix-p (expand-file-name default-directory) (romacs-agent--sessions-base))))))))

(ert-deftest romacs-agent-child-said-is-the-last-line-but-the-end ()
  (with-temp-buffer
    (insert "romacs-agent-host: c:/no/harness.exe: not found\n\nProcess romacs-agent-x stderr finished\n")
    (should (equal (romacs-agent--said (current-buffer)) "romacs-agent-host: c:/no/harness.exe: not found")))
  (with-temp-buffer
    (should (equal (romacs-agent--said (current-buffer)) "it said nothing"))))

(ert-deftest romacs-agent-child-exit-asks-while-a-child-works ()
  (let* ((romacs-agent--sessions (make-hash-table :test #'equal))
         (process (make-pipe-process :name "romacs-agent-child-tests" :noquery t))
         (session (romacs-agent-child-tests--session :connection process :state 'running :title "at work"))
         (asked nil))
    (unwind-protect
        (progn
          (puthash (romacs-agent-id session) session romacs-agent--sessions)
          (cl-letf (((symbol-function 'yes-or-no-p) (lambda (prompt) (setq asked prompt) nil)))
            ;; A detached supervisor's attachment is a network process: it outlives the editor.
            (cl-letf (((symbol-function 'process-type) (lambda (_) 'network)))
              (should (romacs-agent--children-at-exit))
              (should-not asked))
            (progn
              (should-not (romacs-agent--children-at-exit))
              (should (string-search "at work" asked))
              (setf (romacs-agent-state session) 'idle)
              (setq asked nil)
              (should (romacs-agent--children-at-exit))
              (should-not asked))))
      (delete-process process))))

;;; Stopping a child supervisor

(defmacro romacs-agent-child-tests--stopping (system attributes &rest body)
  "BODY on SYSTEM with a running `child' session `session', its connection
`process', a subprocess as `process-type' answers it, and its `host.json'
naming a supervisor 4242 that is not this editor's child (the last run's,
say) and harness 4343; `process-attributes' is the function ATTRIBUTES, and
`signal-process' answers 0 and keeps each call, first last, in `signals'."
  (declare (indent 2))
  `(let* ((system-type ,system)
          (romacs-agent-host-supervision 'child)
          (process (make-pipe-process :name "romacs-agent-child-stop" :noquery t))
          (session (romacs-agent-child-tests--session :connection process :state 'running))
          (signals nil))
     (unwind-protect
         (progn
           (with-temp-file (expand-file-name "host.json" (romacs-agent-dir session))
             (insert "{\"pid\": 4242, \"harness\": 4343}"))
           (cl-letf* ((romacs-agent-child-tests--type (symbol-function 'process-type))
                      ((symbol-function 'process-type)
                       (lambda (p) (if (eq p process) 'real (funcall romacs-agent-child-tests--type p))))
                      ((symbol-function 'process-attributes) ,attributes)
                      ((symbol-function 'signal-process) (lambda (target signal) (push (list target signal) signals) 0)))
             ,@body))
       (delete-process process)
       (delete-directory (romacs-agent-dir session) t))))

(defun romacs-agent-child-tests--unlisted (_pid)
  "`process-attributes' as Windows answers it (prims/system_process.rs)."
  (error "The system's processes are not available on Windows yet"))

(ert-deftest romacs-agent-child-stop-ends-the-supervisor-s-job-on-windows ()
  ;; TERM to the editor's own child ends its job: the supervisor, its
  ;; harness and all they started.  No process group is asked for, and no
  ;; number `host.json' gives, which may be another run's.
  (romacs-agent-child-tests--stopping 'windows-nt #'romacs-agent-child-tests--unlisted
    (romacs-agent--stop-harness session)
    (should (equal signals (list (list process 'TERM))))))

(ert-deftest romacs-agent-child-stop-signals-no-connection-that-is-no-subprocess-on-windows ()
  ;; A connection that is a pipe or a network one, as a test's, has no pid,
  ;; and no system can signal it: it is not, and Stop goes on as before the
  ;; Windows clause.  No `host.json' here, as in such a test: upstream's
  ;; clause after it would ask `process-attributes' of its pid, which
  ;; Windows refuses.
  (romacs-agent-child-tests--stopping 'windows-nt #'romacs-agent-child-tests--unlisted
    (delete-file (expand-file-name "host.json" (romacs-agent-dir session)))
    (cl-letf (((symbol-function 'process-type) (lambda (_p) 'pipe)))
      (romacs-agent--stop-harness session))
    (should-not signals)))

(ert-deftest romacs-agent-child-stop-needs-no-host-json-on-windows ()
  ;; A run just launched has not written `host.json' yet.
  (romacs-agent-child-tests--stopping 'windows-nt #'romacs-agent-child-tests--unlisted
    (delete-file (expand-file-name "host.json" (romacs-agent-dir session)))
    (romacs-agent--stop-harness session)
    (should (equal signals (list (list process 'TERM))))))

(ert-deftest romacs-agent-child-stop-still-ends-a-leader-s-group-elsewhere ()
  (romacs-agent-child-tests--stopping 'gnu/linux (lambda (pid) (and (eql pid 4242) '((pgrp . 4242))))
    (romacs-agent--stop-harness session)
    (should (equal (reverse signals) '((-4242 TERM) (4343 TERM))))))

(ert-deftest romacs-agent-child-stop-leaves-a-detached-supervisor-to-its-stop-on-windows ()
  ;; A detached one outlives this editor: it is asked to stop, never signalled.
  (romacs-agent-child-tests--stopping 'windows-nt #'romacs-agent-child-tests--unlisted
    (let ((asked nil))
      (setf (romacs-agent-options session) (list :supervision 'detached))
      (cl-letf (((symbol-function 'romacs-agent--stop-apart) (lambda (stopped &rest _) (push stopped asked))))
        (romacs-agent--stop-harness session))
      (should (equal asked (list session)))
      (should-not signals))))

(ert-deftest romacs-agent-child-relaunch-goes-on-once-stopped-on-windows ()
  ;; A model switch, a relaunch, a rollback and a renewal stop the harness
  ;; this way, then start the next one.
  (romacs-agent-child-tests--stopping 'windows-nt #'romacs-agent-child-tests--unlisted
    (let ((next nil))
      (romacs-agent--stop-then session (lambda () (setq next t)))
      (should next)
      (should (equal signals (list (list process 'TERM)))))))

(ert-deftest romacs-agent-child-stop-is-ended-only-once-its-supervisor-is ()
  ;; Stopped, it reads ended only when its supervisor has gone: here its
  ;; connection still runs, so the TERM's sentinel will say so.
  (romacs-agent-child-tests--stopping 'windows-nt #'romacs-agent-child-tests--unlisted
    (cl-letf (((symbol-function 'romacs-agent-watch-stop) #'ignore)
              ((symbol-function 'romacs-agent--set-stopped) #'ignore))
      (romacs-agent-stop session)
      (should (equal signals (list (list process 'TERM))))
      (should (eq (romacs-agent-state session) 'running)))))

;;; Its editor gone: a child session reopened, stopped, or held (T-ALPHA-AGENT-FINALIZATION)

(defun romacs-agent-child-tests--mark (session how)
  "Mark SESSION stopped as HOW says: `user' (an empty marker, as
`romacs-agent-stop' writes it), `reaped', or nil for none."
  (let ((file (expand-file-name "stopped" (romacs-agent-dir session))))
    (pcase how
      ('user (with-temp-file file))
      ('reaped (with-temp-file file (insert "reaped")))
      (_ (when (file-exists-p file) (delete-file file))))))

(defun romacs-agent-child-tests--write (session item)
  "SESSION's user writes ITEM to it, its harness still there, nothing sent."
  (cl-letf (((symbol-function 'process-live-p) #'always)
            ((symbol-function 'romacs-agent--dispatch) #'ignore))
    (romacs-agent--opened session item)))

(defmacro romacs-agent-child-tests--gone (gone &rest body)
  "BODY with every supervisor's pid GONE (non-nil) or still running, and
every session one a supervisor ran (`romacs-agent--recorded-p')."
  (declare (indent 1))
  `(cl-letf (((symbol-function 'romacs-agent--host-pid-gone-p) (lambda (_) ,gone))
             ((symbol-function 'romacs-agent--recorded-p) #'always))
     ,@body))

(ert-deftest romacs-agent-child-ended-with-its-editor-reads-idle ()
  ;; J-6: a child supervisor ended with its editor; the next editor finds
  ;; nothing to attach to.  Not a live detached session: idle, its
  ;; conversation kept, and not ended, so its next message resumes it.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'detached)))
    (romacs-agent-child-tests--gone t
      (should (romacs-agent--ended-with-editor-p session))
      (should (eq (romacs-agent--unsupervised-state session) 'idle))
      (should-not (romacs-agent--ended-p session))
      (should (eq (romacs-agent-ui--state-key session) 'idle)))))

(ert-deftest romacs-agent-child-ended-with-its-editor-is-resumed-by-a-message ()
  ;; Its next message resumes it, once, and nothing else is asked of it.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'idle))
        (resumed 0))
    (romacs-agent-child-tests--gone t
      (cl-letf (((symbol-function 'romacs-agent-resume) (lambda (_) (cl-incf resumed)))
                ((symbol-function 'romacs-agent--attach) (lambda (&rest _) (error "Nothing to attach to"))))
        (romacs-agent--open session)
        (should (= resumed 1))))))

(ert-deftest romacs-agent-child-supervisor-still-running-is-not-resumed ()
  ;; Another editor's child still runs it: no second supervisor.  It is
  ;; left as it was (not idle), and a message to it is refused.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'detached))
        (resumed 0))
    (romacs-agent-child-tests--gone nil
      (cl-letf (((symbol-function 'romacs-agent-resume) (lambda (_) (cl-incf resumed))))
        (should-not (romacs-agent--ended-with-editor-p session))
        (should (eq (romacs-agent--unsupervised-state session) 'detached))
        (should (romacs-agent--ended-p session))
        (should-error (romacs-agent--open session) :type 'user-error)
        (should (= resumed 0))))))

(ert-deftest romacs-agent-child-only-a-child-or-unstopped-one-ended-with-its-editor ()
  ;; A detached supervisor gone, or a session its user stopped, is not one
  ;; that ended with its editor: each keeps its own way.
  (romacs-agent-child-tests--gone t
    (let ((detached (romacs-agent-child-tests--session :options '(:supervision detached) :state 'detached)))
      (should-not (romacs-agent--ended-with-editor-p detached))
      (should (eq (romacs-agent--unsupervised-state detached) 'detached)))
    (let ((stopped (romacs-agent-child-tests--session :options '(:supervision child) :state 'detached)))
      (romacs-agent-child-tests--mark stopped 'user)
      (should-not (romacs-agent--ended-with-editor-p stopped))
      (should (eq (romacs-agent--unsupervised-state stopped) 'ended)))))

(ert-deftest romacs-agent-child-user-stop-holds-what-waits ()
  ;; Stop by its user: a message waiting for the session is kept, and does
  ;; not resume it once its supervisor has gone.  Put to sleep instead,
  ;; its waiting messages still wake it (romacs#313).
  (let* ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended))
         (resumed 0))
    (cl-letf (((symbol-function 'romacs-agent-resume) (lambda (_) (cl-incf resumed))))
      (setf (romacs-agent-queue session) (list (romacs-agent-item "waiting" :kind 'next :user t)))
      (romacs-agent-child-tests--mark session 'user)
      (should (romacs-agent--stopped-by-user-p session))
      (romacs-agent--resume-promised session)
      (should (= resumed 0))
      (should (equal (mapcar #'romacs-agent-item-text (romacs-agent-queue session)) '("waiting")))
      ;; Put to sleep, what waits wakes it (romacs#313).
      (romacs-agent-child-tests--mark session 'reaped)
      (should-not (romacs-agent--stopped-by-user-p session))
      (romacs-agent--resume-promised session)
      (should (= resumed 1)))))

(ert-deftest romacs-agent-child-user-stop-resumes-for-its-users-message-only ()
  ;; Stopped by its user, it is resumed by its user: a message they write
  ;; opens it; another session's message, a delegated result or a
  ;; delivery no sender keeps waits in its queue.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended))
        (opened 0))
    (romacs-agent-child-tests--mark session 'user)
    (cl-letf (((symbol-function 'romacs-agent--open) (lambda (_) (cl-incf opened)))
              ((symbol-function 'romacs-agent--dispatch) #'ignore))
      (romacs-agent--opened session (romacs-agent-item "from another" :kind 'next :messages (list '(:from "x"))))
      (romacs-agent--opened session)
      (should (= opened 0))
      (romacs-agent--opened session (romacs-agent-item "mine" :kind 'now :user t))
      (should (= opened 1))
      ;; Asleep, not stopped by its user: whatever comes opens it, as before.
      (romacs-agent-child-tests--mark session 'reaped)
      (romacs-agent--opened session)
      (should (= opened 2)))))

(ert-deftest romacs-agent-child-a-cut-turn-is-taken-up-only-when-asked ()
  ;; A resume retries nothing, whatever ended the last run (its user's Stop, a sleep, an end of its own): the
  ;; harness's switch that takes up a turn its run cut short (Claude Code's :resume-environment) goes only with the
  ;; resume its user asked to take it up, once, after saying yes, and a run launched without it says in its note that
  ;; it leaves any cut turn.  A harness without one, a turn that ended, a session running or starting, a no: refused.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended
                                                     :input-seq 5 :completed-seq 3))
        (switch '("CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1")) (taken nil)
        (note (json-serialize (romacs-mcp--object "type" "run"))))
    (cl-letf (((symbol-function 'romacs-agent--harness-get)
               (lambda (_ key) (and (eq key :resume-environment) switch)))
              ((symbol-function 'romacs-agent--check-resume) #'ignore)
              ((symbol-function 'romacs-agent--rehome) #'ignore)
              ((symbol-function 'romacs-agent--refork) #'ignore)
              ((symbol-function 'romacs-agent--changed) #'ignore)
              ((symbol-function 'romacs-agent--driver-anew) #'ignore)
              ((symbol-function 'romacs-agent--read-on-from-seen) #'ignore)
              ((symbol-function 'romacs-agent--attach) #'ignore)
              ((symbol-function 'romacs-agent--argv) #'ignore)
              ((symbol-function 'romacs-agent--conversation-p) #'ignore)
              ((symbol-function 'romacs-agent--launch-attempt) (lambda (_ launch) (funcall launch)))
              ((symbol-function 'romacs-agent--launch)
               (lambda (&rest _)
                 ;; What the harness is given, and what its run note says, from the same environment.
                 (push (list (and (member (car switch) process-environment) t)
                             (and (string-search "\"cut\":\"left\"" (romacs-agent--run-note-leaving session note)) t))
                       taken))))
      (dolist (how '(user reaped nil))
        (romacs-agent-child-tests--mark session how)
        (setf (romacs-agent-state session) 'ended)
        (romacs-agent-resume session))
      ;; No switch, and its run leaves the cut turn.
      (should (equal taken '((nil t) (nil t) (nil t))))
      ;; While it starts (the resume above left it so), nothing is taken up.
      (should (eq (romacs-agent-state session) 'starting))
      (should-error (romacs-agent--continue-turn session) :type 'user-error)
      (setf (romacs-agent-state session) 'ended)
      (cl-letf (((symbol-function 'yes-or-no-p) (lambda (_) nil)))
        (should-error (romacs-agent--continue-turn session) :type 'user-error))
      ;; It moved on while its user read the question (another editor resumed it): nothing taken up.
      (cl-letf (((symbol-function 'yes-or-no-p) (lambda (_) (setf (romacs-agent-state session) 'running) t)))
        (should-error (romacs-agent--continue-turn session) :type 'user-error))
      (setf (romacs-agent-state session) 'ended)
      (should (= (length taken) 3))
      (cl-letf (((symbol-function 'yes-or-no-p) (lambda (_) t)))
        (romacs-agent--continue-turn session))
      ;; Asked: the switch, and its run takes the turn up.
      (should (equal (car taken) '(t nil)))
      (setf (romacs-agent-state session) 'ended)
      (romacs-agent-resume session)
      (should (equal (car taken) '(nil t)))
      (setf (romacs-agent-state session) 'ended)
      (let ((kept switch))
        (setq switch nil)
        (should-error (romacs-agent--continue-turn session) :type 'user-error)
        (setq switch kept))
      (setf (romacs-agent-completed-seq session) 5)
      (should-error (romacs-agent--continue-turn session) :type 'user-error)
      (should (= (length taken) 5)))))

(ert-deftest romacs-agent-child-a-left-cut-turn-ends-where-the-run-starts ()
  ;; A run launched without the switch says in its note that it leaves any cut turn, and a replay ends such a turn
  ;; there only when the records before the note, as applied, leave one: a turn another editor or an unread supervisor
  ;; finished is not ended twice (review 3's H1), and nothing waits for a turn no harness takes up (review 2's).  The
  ;; take-up line shows only while such a turn waits and the session neither runs nor starts.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended
                                                     :input-seq 5 :completed-seq 3))
        (switch '("CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1"))
        (note (json-serialize (romacs-mcp--object "type" "run" "harness" "claude" "approval" "ask"))))
    (cl-letf (((symbol-function 'romacs-agent--harness-get)
               (lambda (_ key) (and (eq key :resume-environment) switch))))
      (let ((left (json-parse-string (romacs-agent--run-note-leaving session note))))
        (should (equal (gethash "cut" left) "left"))
        (let ((process-environment (append switch process-environment)))
          (should (equal (romacs-agent--run-note-leaving session note) note)))
        (should (string-match-p "cut short" (romacs-agent-log-queue--cut-line session)))
        (setf (romacs-agent-state session) 'starting)
        (should (equal (romacs-agent-log-queue--cut-line session) ""))
        (setf (romacs-agent-state session) 'ended)
        ;; Running elsewhere (another editor's child, or its own supervisor still there): not offered (review 4).
        (cl-letf (((symbol-function 'romacs-agent--elsewhere-p) (lambda (_) t)))
          (should (equal (romacs-agent-log-queue--cut-line session) ""))
          (should-error (romacs-agent--continue-turn session) :type 'user-error))
        (cl-letf (((symbol-function 'romacs-agent--harness-unseen-p) (lambda (_) t)))
          (should (equal (romacs-agent-log-queue--cut-line session) "")))
        ;; No session to read: the run alone.
        (should (equal (mapcar (lambda (e) (plist-get e :type)) (romacs-agent--record-note-events left)) '(run)))
        ;; Its records leave a cut turn: the run, then that turn's end.
        (let ((events (romacs-agent--record-note-events left session)))
          (should (equal (mapcar (lambda (e) (plist-get e :type)) events) '(run done)))
          (should (plist-get (cadr events) :interrupted))
          (dolist (event events) (romacs-agent--apply-event session (append event (list :seq 9)))))
        (should-not (romacs-agent--turn-cut-p session))
        (should-not (romacs-agent-interrupted session))
        (should (equal (romacs-agent-log-queue--cut-line session) ""))
        ;; The same note met again, the turn ended (by its own end, or that one): no second end.
        (should (equal (mapcar (lambda (e) (plist-get e :type)) (romacs-agent--record-note-events left session)) '(run)))
        ;; This editor sees no cut turn, yet a run without the switch still says it leaves any: the records it has not
        ;; read (another editor's run, a supervisor it lost) may have cut one, and the replay decides.
        (should (equal (gethash "cut" (json-parse-string (romacs-agent--run-note-leaving session note))) "left"))
        ;; A harness with no switch: its notes say nothing of a cut turn.
        (let ((kept switch))
          (setq switch nil)
          (should (equal (romacs-agent--run-note-leaving session note) note))
          (setq switch kept))))))

(ert-deftest romacs-agent-child-refusal-says-where-it-runs ()
  ;; Two editors: a child session another editor's supervisor still runs
  ;; is refused here with where it runs, not as one that ended.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'detached)))
    (cl-letf (((symbol-function 'romacs-agent--host-pid) (lambda (_) 4242)))
      (romacs-agent-child-tests--gone nil
        (should (romacs-agent--elsewhere-p session))
        (should (string-match-p "runs in another editor" (romacs-agent--ended-text session))))
      (romacs-agent-child-tests--gone t
        (should-not (romacs-agent--elsewhere-p session))
        (should (string-match-p "has ended" (romacs-agent--ended-text session))))
      (romacs-agent-child-tests--mark session 'user)
      (romacs-agent-child-tests--gone nil
        (should-not (romacs-agent--elsewhere-p session))))))

(ert-deftest romacs-agent-child-stopped-chat-says-its-queue-is-held ()
  ;; The line under the messages waiting for a session its user stopped
  ;; says they are held until it is resumed or sent a message; nothing is
  ;; said while it runs, or when nothing waits.
  (require 'romacs-agent-log-queue)
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended)))
    (should (equal (romacs-agent-log-queue--resume-line session) ""))
    (setf (romacs-agent-queue session) (list (romacs-agent-item "waiting" :kind 'next :user t)))
    (romacs-agent-child-tests--mark session 'user)
    (should (string-match-p "stopped: held until it is resumed or sent a message"
                            (substring-no-properties (romacs-agent-log-queue--resume-line session))))
    (cl-letf (((symbol-function 'process-live-p) #'always))
      (should (equal (romacs-agent-log-queue--resume-line session) "")))
    ;; A renewal still holding it: a resume lets them go, not a message.
    (setf (romacs-agent-renewing session) t)
    (let ((line (substring-no-properties (romacs-agent-log-queue--resume-line session))))
      (should (string-match-p "stopped: held until it is resumed" line))
      (should-not (string-match-p "sent a message" line)))
    (setf (romacs-agent-renewing session) nil)
    ;; Ended with its editor, not stopped: held until a resume or its user's message.
    (romacs-agent-child-tests--mark session nil)
    (setf (romacs-agent-state session) 'idle)
    (romacs-agent-child-tests--gone t
      (should (string-match-p "ended with its editor: held until it is resumed or sent a message"
                              (substring-no-properties (romacs-agent-log-queue--resume-line session)))))))

(ert-deftest romacs-agent-child-user-stop-holds-a-task-result-and-an-agent-message ()
  ;; Stopped by its user, a session is not resumed for a delegated task's
  ;; result (`romacs-agent-tools--deliver') nor for its parent agent's
  ;; message (`romacs-agent-tools--next-message'): each is queued, held.
  ;; Put to sleep, it is resumed for them as upstream does.
  (require 'romacs-agent-wake)
  (require 'romacs-agent-task)
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended))
        (continued 0) (queued nil))
    (cl-letf (((symbol-function 'romacs-agent--continue) (lambda (_) (cl-incf continued)))
              ((symbol-function 'romacs-agent-resume) (lambda (_) (error "Not resumed here")))
              ((symbol-function 'romacs-agent--admit) (lambda (_ item &rest _) (push (romacs-agent-item-text item) queued)))
              ((symbol-function 'romacs-agent-send-later) (lambda (_ text &rest _) (push text queued) (romacs-agent-item text))))
      (romacs-agent-child-tests--mark session 'user)
      (romacs-agent-tools--deliver session "a task's result" #'ignore nil (list '(:from "task")))
      (romacs-agent-tools--next-message session "from its parent" nil nil (list '(:from "parent")) nil)
      (should (= continued 0))
      (should (equal (reverse queued) '("a task's result" "from its parent")))
      (romacs-agent-child-tests--mark session 'reaped)
      (romacs-agent-tools--deliver session "another result" #'ignore nil (list '(:from "task")))
      (romacs-agent-tools--next-message session "again from its parent" nil nil (list '(:from "parent")) nil)
      (should (= continued 2)))))

(ert-deftest romacs-agent-child-message-as-it-stops-goes-once-its-harness-has-gone ()
  ;; Its user stops it and writes to it before its harness has gone: once
  ;; it has, it resumes and the message goes.  Their message dropped
  ;; meanwhile, what else waits does not resume it; stopped again before
  ;; then, it is held again: the last Stop wins.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'running))
        (mine (romacs-agent-item "mine" :kind 'next :user t))
        (theirs (romacs-agent-item "a task's result" :kind 'next :messages (list '(:from "task"))))
        (resumed 0))
    (cl-letf (((symbol-function 'romacs-agent-resume) (lambda (_) (cl-incf resumed))))
      (romacs-agent-child-tests--mark session 'user)
      (setf (romacs-agent-queue session) (list mine))
      (romacs-agent-child-tests--write session mine)
      (should (= resumed 0))
      (should (romacs-agent--stopped-by-user-p session))
      (romacs-agent--resume-promised session)
      (should (= resumed 1))
      ;; Dropped: only another's message waits.
      (romacs-agent-child-tests--mark session 'user)
      (setf (romacs-agent-queue session) (list mine theirs))
      (romacs-agent-child-tests--write session mine)
      (setf (romacs-agent-queue session) (list theirs))
      (romacs-agent--resume-promised session)
      (should (= resumed 1))
      ;; Stopped again after writing.
      (romacs-agent-child-tests--mark session 'user)
      (setf (romacs-agent-queue session) (list mine))
      (romacs-agent-child-tests--write session mine)
      (cl-letf (((symbol-function 'romacs-agent--stop-harness) #'ignore)
                ((symbol-function 'romacs-agent-watch-stop) #'ignore))
        (romacs-agent-stop session))
      (romacs-agent--resume-promised session)
      (should (= resumed 1)))))

(ert-deftest romacs-agent-child-user-stop-wins-over-a-selection-restart ()
  ;; A selection that restarts it, its Stop given meanwhile: the selection
  ;; is made, but runs nothing; unstopped, it goes on.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended))
        (resumed 0))
    (cl-letf (((symbol-function 'romacs-agent-resume) (lambda (_) (cl-incf resumed))))
      (setf (romacs-agent-pending-selection session) (list :state 'resuming))
      (romacs-agent-child-tests--mark session 'user)
      (romacs-agent--resume-unless-held session)
      (should (= resumed 0))
      (should-not (romacs-agent-pending-selection session))
      (romacs-agent-child-tests--mark session nil)
      (setf (romacs-agent-pending-selection session) (list :state 'resuming))
      (romacs-agent--resume-unless-held session)
      (should (= resumed 1)))))

(ert-deftest romacs-agent-child-message-during-a-selection-restart-goes-on-the-selection ()
  ;; Its user stops it as a selection restarts it, and writes to it: once
  ;; the selection is made, it goes on with it, their message first.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended))
        (mine (romacs-agent-item "mine" :kind 'next :user t))
        (resumed 0))
    (cl-letf (((symbol-function 'romacs-agent-resume) (lambda (_) (cl-incf resumed))))
      (romacs-agent-child-tests--mark session 'user)
      (setf (romacs-agent-pending-selection session) (list :state 'resuming)
            (romacs-agent-queue session) (list mine))
      (romacs-agent-child-tests--write session mine)
      (should (= resumed 0))
      (romacs-agent--resume-unless-held session)
      (should (= resumed 1))
      (should-not (romacs-agent-pending-selection session)))))

(ert-deftest romacs-agent-child-user-stop-wins-over-a-relaunch ()
  ;; A relaunch (a rollback's, a renewal's), its Stop given meanwhile: what
  ;; it had to do before its resume is done, and it stays stopped.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended))
        (resumed 0) (before 0))
    (cl-letf (((symbol-function 'romacs-agent-resume) (lambda (_) (cl-incf resumed))))
      (unwind-protect
          (progn
            (puthash session t romacs-agent--relaunching)
            (setf (romacs-agent-driver-state session) (list :relaunching t))
            (romacs-agent-child-tests--mark session 'user)
            (romacs-agent--resume-when-gone session 5 (lambda () (cl-incf before)))
            (should (= resumed 0))
            (should (= before 1))
            (should-not (gethash session romacs-agent--relaunching))
            (should-not (plist-get (romacs-agent-driver-state session) :relaunching))
            ;; Its harness gone already as it relaunches (a renewal finished at
            ;; a restart): the same.
            (romacs-agent--relaunch session (lambda () (cl-incf before)))
            (should (= resumed 0))
            (should (= before 2))
            ;; Its user wrote to it since: it goes on.
            (let ((mine (romacs-agent-item "mine" :kind 'next :user t)))
              (setf (romacs-agent-queue session) (list mine))
              (romacs-agent-child-tests--write session mine))
            (romacs-agent--relaunch session (lambda () (cl-incf before)))
            (should (= resumed 1))
            (romacs-agent-child-tests--mark session nil)
            (puthash session t romacs-agent--relaunching)
            (romacs-agent--resume-when-gone session 5 (lambda () (cl-incf before)))
            (should (= resumed 2))
            (should (= before 4)))
        (remhash session romacs-agent--relaunching)))))

(ert-deftest romacs-agent-child-stop-while-starting-is-kept-once-attached ()
  ;; Stopped by its user as it starts: its launch clears the marker after
  ;; the Stop wrote it; once attached, it is written again, then stopped.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'starting))
        (stopped 0) (registered nil))
    (cl-letf (((symbol-function 'romacs-agent--when-attached) (lambda (_ function &rest _) (setq registered function)))
              ((symbol-function 'romacs-agent-watch-stop) #'ignore))
      (romacs-agent-stop session)
      (should registered)
      ;; Its launch (`romacs-agent--before-launch').
      (romacs-agent--set-stopped session nil)
      (cl-letf (((symbol-function 'romacs-agent--stop-harness) (lambda (_) (cl-incf stopped))))
        (funcall registered))
      (should (romacs-agent--stopped-by-user-p session))
      (should (= stopped 1)))))

(ert-deftest romacs-agent-child-stop-while-a-launch-waits-is-kept-for-its-supervisor ()
  ;; Its user resumes it, then stops it while that resume waits (a turn
  ;; parks reading the journal before the launch): the launch keeps the
  ;; Stop's mark, so its supervisor starts no harness.  Without that Stop,
  ;; the launch takes the earlier Stop's mark away, as a resume does.
  (cl-letf (((symbol-function 'romacs-agent--when-attached) #'ignore)
            ((symbol-function 'romacs-agent-watch-stop) #'ignore)
            ((symbol-function 'romacs-agent-relay-claimed) #'ignore))
    (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'starting)))
      (romacs-agent--set-stopped session t)
      (romacs-agent--launch-asked session)
      (romacs-agent-stop session)
      (romacs-agent--before-launch session)
      (should (romacs-agent--stopped-by-user-p session)))
    (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'starting)))
      (romacs-agent--set-stopped session t)
      (romacs-agent--launch-asked session)
      (romacs-agent--before-launch session)
      (should-not (romacs-agent-stopped session)))))

(ert-deftest romacs-agent-child-a-resume-notes-its-ask-before-it-may-wait ()
  ;; The ask is noted before anything of the resume may park a turn: its
  ;; checks read files.
  (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'ended))
        (noted nil))
    (remhash session romacs-agent--launch-marks)
    (cl-letf (((symbol-function 'romacs-agent--check-resume)
               (lambda (s) (setq noted (and (gethash s romacs-agent--launch-marks) t)) (user-error "Checked"))))
      (should-error (romacs-agent-resume session) :type 'user-error))
    (should noted)))

(ert-deftest romacs-agent-child-stop-while-two-launches-wait-is-kept-by-both ()
  ;; Resumed twice before either launches (a second resume, a message),
  ;; then stopped: neither launch takes the Stop's mark away.
  (cl-letf (((symbol-function 'romacs-agent--when-attached) #'ignore)
            ((symbol-function 'romacs-agent-watch-stop) #'ignore)
            ((symbol-function 'romacs-agent-relay-claimed) #'ignore))
    (let ((session (romacs-agent-child-tests--session :options '(:supervision child) :state 'starting)))
      (romacs-agent--launch-asked session)
      (romacs-agent--launch-asked session)
      (romacs-agent-stop session)
      (romacs-agent--before-launch session)
      (should (romacs-agent--stopped-by-user-p session))
      (romacs-agent--before-launch session)
      (should (romacs-agent--stopped-by-user-p session)))))

(provide 'romacs-agent-child-tests)
;;; romacs-agent-child-tests.el ends here
