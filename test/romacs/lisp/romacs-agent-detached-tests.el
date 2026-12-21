;;; romacs-agent-detached-tests.el --- Supervisors that outlive the editor: how one ran, where it listens, whether it runs -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; What a detached supervisor needs of its editor on every system, and on
;; Windows, which has no user manager, no /proc and no signals: its own
;; record, its socket's name, its lock, its stop.
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent))

(defconst romacs-agent-detached-tests--id "d1d1d1d1-0000-4000-8000-000000000000")

(defun romacs-agent-detached-tests--session (directory &rest fields)
  "A session recorded in DIRECTORY, with FIELDS."
  (apply #'romacs-agent--make :id romacs-agent-detached-tests--id :harness 'claude :provider "claude"
         :dir directory :cwd temporary-file-directory :host-socket (expand-file-name (concat "host" romacs-mcp-endpoint-suffix) directory) fields))

(defmacro romacs-agent-detached-tests--in (directory &rest body)
  "BODY with DIRECTORY a fresh directory, removed after."
  (declare (indent 1))
  `(let ((,directory (file-name-as-directory (make-temp-file "romacs-detached-" t))))
     (unwind-protect (progn ,@body) (delete-directory ,directory t))))

(ert-deftest romacs-agent-detached-a-manifest-keeps-how-its-supervisor-ran ()
  (dolist (how '(detached child))
    (let ((kept (romacs-agent--options-of (json-parse-string (romacs-agent--json (romacs-agent--options-object (list :supervision how :model "m")))
                                                             :object-type 'hash-table))))
      (should (eq (plist-get kept :supervision) how))
      (should (equal (plist-get kept :model) "m"))))
  ;; One a build that kept none recorded: what that build ran on this system.
  (should (eq (plist-get (romacs-agent--options-of (make-hash-table :test #'equal)) :supervision)
              (if (eq system-type 'windows-nt) 'child 'detached))))

(ert-deftest romacs-agent-detached-a-record-outweighs-the-option-until-a-launch ()
  (romacs-agent-detached-tests--in directory
    (let ((romacs-agent-host-supervision 'child) (launched nil) (options (list :model "m" :supervision 'detached)))
      (let ((session (romacs-agent-detached-tests--session directory :options options)))
        (should (romacs-agent--detached-p session))
        (cl-letf (((symbol-function 'romacs-agent--before-launch) #'ignore)
                  ((symbol-function 'romacs-agent--host-command) (lambda (&rest _) '("host" "--" "prog")))
                  ((symbol-function 'romacs-agent--hold-child) (lambda (&rest _) (setq launched 'child)))
                  ((symbol-function 'romacs-agent--manifest) #'ignore))
          (romacs-agent--launch session '("prog")))
        ;; Its next supervisor runs as the option says now, in its own record.
        (should (eq launched 'child))
        (should-not (romacs-agent--detached-p session))
        (should (equal options '(:model "m" :supervision detached)))))))

(ert-deftest romacs-agent-detached-is-refused-where-it-would-not-outlive-the-editor ()
  (let ((romacs-agent-host-supervision 'detached))
    (cl-letf (((symbol-function 'romacs-agent--local-sockets-p) (lambda () t)))
      (cl-letf (((symbol-function 'romacs--children-outlive-p) (lambda () nil)))
        (should-error (romacs-agent--check-supervision) :type 'user-error))
      (cl-letf (((symbol-function 'romacs--children-outlive-p) (lambda () t)))
        (should-not (romacs-agent--check-supervision))))))

(ert-deftest romacs-agent-detached-a-socket-name-too-long-is-said-before-a-session-is-made ()
  (cl-flet ((checked (base) (let ((process-environment (cons (concat "XDG_RUNTIME_DIR=" base) process-environment)))
                              (condition-case err (progn (romacs-agent--check-socket-names) 'fits) (user-error (cadr err))))))
    (let* ((root (file-name-as-directory (expand-file-name "/")))
           (room (- 107 (string-bytes (expand-file-name "romacs/agents/00000000-00000000/host.sock" root)) 1)))
      (should (eq (checked (concat root (make-string room ?a))) 'fits))
      ;; Where a pipe's file is the endpoint, it may have any name, so nothing is too long there.
      (when (equal romacs-mcp-endpoint-suffix ".pipe")
        (cl-letf (((symbol-function 'romacs-agent--host-socket) (lambda (_) (concat root (make-string 900 ?a) "/host.pipe"))))
          (should (eq (checked root) 'fits))))
      (when (equal romacs-mcp-endpoint-suffix ".sock")
        (should (string-search "108 bytes" (checked (concat root (make-string (1+ room) ?a)))))
        ;; Bytes count, not characters.
        (should (stringp (checked (concat root (make-string (1+ (/ room 3)) ?專)))))))))

(ert-deftest romacs-agent-detached-an-ended-supervisor-s-socket-alone-is-removed ()
  (romacs-agent-detached-tests--in directory
    (let ((left (expand-file-name "left" directory)))
      ;; No supervisor ever ran: nothing runs, and nothing is taken away.
      (write-region "someone's" nil left nil 'silent)
      (should (romacs--agent-host-gone-p directory left))
      (should (file-exists-p left))
      ;; One ran and ended: its lock is free.  What is no socket stays all the same.
      (write-region "" nil (expand-file-name "host.lock" directory) nil 'silent)
      (should (romacs--agent-host-gone-p directory))
      (should (romacs--agent-host-gone-p directory left))
      (should (file-exists-p left))
      (when (romacs-agent--local-sockets-p)
        (let ((socket (expand-file-name (concat "s" romacs-mcp-endpoint-suffix) directory)))
          (delete-process (make-network-process :name "left" :family (romacs-mcp-endpoint-family socket) :service socket :server t :noquery t))
          (should (file-exists-p socket))
          (should (romacs--agent-host-gone-p directory))
          (should (file-exists-p socket))
          (should (romacs--agent-host-gone-p directory socket))
          (should-not (file-exists-p socket)))))))

(ert-deftest romacs-agent-detached-another-user-s-endpoint-is-let-be ()
  ;; Windows: what guards a socket is its directory's owner and access.
  (when (and (eq system-type 'windows-nt) (romacs-agent--local-sockets-p))
    (romacs-agent-detached-tests--in directory
      (set-file-modes directory #o700)
      (let* ((session (romacs-agent-detached-tests--session directory)) (socket (romacs-agent-host-socket session))
             (server (make-network-process :name "theirs" :family (romacs-mcp-endpoint-family socket) :service socket :server t :noquery t)))
        (write-region "" nil (expand-file-name "host.lock" directory) nil 'silent)
        (should (romacs-agent--supervisor-listens-p session))
        ;; The same endpoint to another user: not attached to while it answers, nor removed once dead.
        (cl-letf (((symbol-function 'romacs-user-id) (lambda () "S-1-5-21-1-2-3-1001")))
          (should-not (romacs-agent--supervisor-listens-p session))
          ;; Nor when its chat is opened.
          (setf (romacs-agent-options session) '(:supervision detached))
          (should-error (romacs-agent--open-attachment session) :type 'file-error)
          (delete-process server)
          (should-not (romacs-agent--supervisor-listens-p session))
          (should-not (romacs-agent--stale-p socket))
          (should (file-exists-p socket)))
        ;; To this one, its owner, it is an ended supervisor's, and goes.
        (should-not (romacs-agent--supervisor-listens-p session))
        (should-not (file-exists-p socket))))))

(ert-deftest romacs-agent-detached-a-process-number-is-asked-of-everywhere ()
  ;; Windows lists no processes yet: a dead editor's endpoint is judged all the same.
  (should (romacs-agent--pid-lives-p (emacs-pid)))
  (should-not (romacs-agent--pid-lives-p 0)))

(defun romacs-agent-detached-tests--supervisor (session heard)
  "A server at SESSION's socket that calls HEARD with each line it is sent."
  (make-network-process :name "supervisor" :family (romacs-mcp-endpoint-family (romacs-agent-host-socket session))
                        :service (romacs-agent-host-socket session) :server t :noquery t :filter (lambda (_ text) (funcall heard text))))

(defun romacs-agent-detached-tests--until (predicate)
  "Wait, at most 10 s, for PREDICATE; its value."
  (let ((end (+ (float-time) 10)) value)
    (while (and (not (setq value (funcall predicate))) (< (float-time) end)) (accept-process-output nil 0.05))
    value))

(defmacro romacs-agent-detached-tests--stopping (session &rest body)
  "BODY with SESSION a detached one of Windows's, its lock held (LOCKED),
and what its supervisor was told in HEARD; what runs on, in RAN-ON."
  (declare (indent 1))
  `(when (romacs-agent--local-sockets-p)
     (romacs-agent-detached-tests--in directory
       (set-file-modes directory #o700)
       (let* ((system-type 'windows-nt) (heard nil) (ran-on nil) (locked t) (romacs-agent--stops (make-hash-table :test #'eq))
              (romacs-agent--runs-on-function (lambda (s) (push s ran-on)))
              (,session (romacs-agent-detached-tests--session directory :options '(:supervision detached) :state 'detached)))
         (cl-letf (((symbol-function 'signal-process) (lambda (&rest _) (error "No process is signalled by its number here")))
                   ((symbol-function 'romacs--agent-host-gone-p) (lambda (&rest _) (not locked))))
           (unwind-protect (progn ,@body) (romacs-agent--drop-stop ,session)))))))

(ert-deftest romacs-agent-detached-a-stop-is-asked-of-the-supervisor ()
  ;; Over a connection of its own, attached or not.
  (romacs-agent-detached-tests--stopping session
    (let ((server (romacs-agent-detached-tests--supervisor session (lambda (text) (push text heard)))))
      (unwind-protect
          (progn (romacs-agent--stop-harness session)
                 (should (romacs-agent-detached-tests--until (lambda () heard)))
                 (should (equal heard '("{\"stop\":true}\n")))
                 (should-not (gethash session romacs-agent--stops)))
        (delete-process server)))
    ;; It runs and does not answer: asked again, and in the end not called stopped.
    (romacs-agent--stop-harness session)
    (should (timerp (car (gethash session romacs-agent--stops))))
    (should-not ran-on)
    (romacs-agent--stop-apart session nil 0)
    (should (equal ran-on (list session)))
    ;; Its lock free, it has ended.
    (setq locked nil ran-on nil)
    (romacs-agent--stop-harness session)
    (should-not (or ran-on (gethash session romacs-agent--stops)))))

(ert-deftest romacs-agent-detached-a-stop-while-it-starts-waits-for-it ()
  ;; No lock is held yet and none listens: not up, rather than ended.
  (romacs-agent-detached-tests--stopping session
    (setf (romacs-agent-state session) 'starting)
    (setq locked nil)
    (romacs-agent--stop-harness session)
    (should (timerp (car (gethash session romacs-agent--stops))))
    ;; Said to have ended meanwhile, and stopped again: it is still waited for, once.
    (setf (romacs-agent-state session) 'ended)
    (romacs-agent--stop-harness session)
    (should (timerp (car (gethash session romacs-agent--stops))))
    ;; A notes-only host that answers meanwhile is not the one to stop.
    (let ((record (expand-file-name "host.json" directory))
          (server (romacs-agent-detached-tests--supervisor session (lambda (text) (push text heard)))))
      (unwind-protect
          (progn (write-region "{\"notesOnly\":true}" nil record nil 'silent)
                 (accept-process-output nil 0.5)
                 (should-not heard)
                 (should (gethash session romacs-agent--stops))
                 (write-region "{\"pid\":1}" nil record nil 'silent)
                 (should (romacs-agent-detached-tests--until (lambda () heard)))
                 (accept-process-output nil 0.5)
                 (should (= (length heard) 1))
                 (should-not (gethash session romacs-agent--stops)))
        (delete-process server)))))

(ert-deftest romacs-agent-detached-a-stop-is-never-the-next-run-s ()
  (romacs-agent-detached-tests--stopping session
    (romacs-agent--stop-harness session)
    (should (timerp (car (gethash session romacs-agent--stops))))
    ;; Resumed meanwhile: the supervisor that answers next is not stopped.
    (romacs-agent--attempt session)
    (let ((server (romacs-agent-detached-tests--supervisor session (lambda (text) (push text heard)))))
      (unwind-protect (progn (accept-process-output nil 0.6) (should-not heard))
        (delete-process server)))
    (should-not ran-on)
    ;; Nor a per-turn harness's next turn.
    (romacs-agent--stop-harness session)
    (should (gethash session romacs-agent--stops))
    (cl-letf (((symbol-function 'romacs-agent--check-session-config) #'ignore) ((symbol-function 'romacs-agent--changed) #'ignore)
              ((symbol-function 'romacs-agent--launch) #'ignore) ((symbol-function 'romacs-agent--argv) #'ignore)
              ((symbol-function 'romacs-agent--attach) #'ignore) ((symbol-function 'romacs-agent--journal-end) #'ignore))
      (romacs-agent--turn session "next"))
    (should-not (gethash session romacs-agent--stops))))

(ert-deftest romacs-agent-detached-one-that-took-no-stop-is-not-said-to-have-ended ()
  (romacs-agent-detached-tests--in directory
    (let ((session (romacs-agent-detached-tests--session directory :state 'ended)) (raised nil) (again nil))
      (romacs-agent--set-stopped session t)
      (cl-letf (((symbol-function 'romacs-agent--raise) (lambda (_ event) (push event raised)))
                ((symbol-function 'romacs-agent--reattach-later) (lambda (_) (setq again t))))
        (romacs-agent--runs-on session))
      (should (eq (romacs-agent-state session) 'detached))
      (should-not (romacs-agent-stopped session))
      (should (and again (eq (plist-get (car raised) :type) 'error))))))

(ert-deftest romacs-agent-detached-a-child-is-no-unit-s-any-more ()
  ;; A session that ran as a user unit and now runs as this editor's child:
  ;; a stop is the child's, not the old unit's.
  (romacs-agent-detached-tests--in directory
    (let ((session (romacs-agent-detached-tests--session directory :unit "romacs-agent-old")) (kill-emacs-query-functions nil)
          (romacs-agent--child-starts (make-hash-table :test #'equal)))
      (romacs-agent--hold-child session '("host" "--dir" "d" "--" "prog"))
      (should-not (romacs-agent-unit session)))))

(ert-deftest romacs-agent-detached-a-host-s-directory-is-private-before-it-starts ()
  (when (romacs-agent--local-sockets-p)
    (romacs-agent-detached-tests--in directory
      (let ((session (romacs-agent-detached-tests--session directory)) (seen nil))
        (setf (romacs-agent-host-socket session) (expand-file-name "run/key/host.sock" directory))
        (cl-letf (((symbol-function 'call-process)
                   (lambda (&rest args) (setq seen (list args (file-attribute-modes (file-attributes (expand-file-name "run/key" directory))))))))
          (romacs-agent--run-apart session '("host" "--dir" "d")))
        (should (equal seen '(("host" nil 0 nil "--dir" "d") "drwx------")))))))

(ert-deftest romacs-agent-detached-an-ended-harness-is-not-started-a-conversation ()
  ;; Its supervisor journals the exit and goes: a line written then is refused.
  (romacs-agent-detached-tests--in directory
    (let* ((lines nil) (romacs-agent--sessions (make-hash-table :test #'equal))
           (session (romacs-agent-detached-tests--session directory :connection 'attached :caught-up t)))
      (puthash (romacs-agent-id session) session romacs-agent--sessions)
      (cl-letf (((symbol-function 'process-live-p) (lambda (_) t))
                ((symbol-function 'romacs-agent--line) (lambda (_ line) (push line lines))))
        (setf (romacs-agent-state session) 'ended)
        (romacs-agent--step session)
        (should-not lines)
        ;; A run begun since has one to start.
        (setf (romacs-agent-driver-state session) (romacs-agent--driver-anew session :run 7))
        (romacs-agent--step session)
        (should (= (length lines) 1))))))

(provide 'romacs-agent-detached-tests)
;;; romacs-agent-detached-tests.el ends here
