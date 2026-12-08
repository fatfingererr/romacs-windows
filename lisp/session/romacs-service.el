;;; romacs-service.el --- Shared client, registry, and lifecycle for external services  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Effectful shell over `romacs-service-core' implementing the CONTRACT.md
;; external service boundary: private AF_UNIX socket directory (`0700'),
;; non-blocking line-framed NDJSON / JSON-RPC 2.0 transport, `hello'
;; handshake and optional async `:on-hello' gate, optional supervision via
;; `romacs-keeper' or detached spawn, bounded exponential reconnect, and
;; service introspection.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-service-core)

(declare-function romacs-keeper-attached-p "romacs-keeper" ())
(declare-function romacs-keeper-attach "romacs-keeper" (&optional name))
(declare-function romacs-keeper-spawn "romacs-keeper" (kind version argv &rest options))
(declare-function romacs-keeper-close "romacs-keeper" (handle &optional signal))

(defgroup romacs-service nil
  "External Romacs services over private Unix domain sockets."
  :group 'processes)

(defcustom romacs-service-socket-directory nil
  "Override directory for private Romacs service sockets, or nil for default.
When nil, defaults to `$XDG_RUNTIME_DIR/romacs/services' (falling back to
`/tmp/romacs-UID/romacs/services')."
  :type '(choice (const :tag "Default runtime directory" nil) directory))

(defcustom romacs-service-spawn-retry-delay 0.15
  "Seconds to wait after spawning a supervised service before connecting."
  :type 'number)

(defvar romacs-service-change-hook nil
  "Hook run after a service changes phase.
Each function is called with `(SERVICE OLD-PHASE NEW-PHASE)'.")

(defvar romacs-service--registry (make-hash-table :test #'eq)
  "Registered external services, mapping symbol name to `romacs-service' struct.")

(cl-defstruct (romacs-service (:constructor romacs-service--make) (:copier nil))
  "Runtime handle for one registered external service."
  spec
  state
  process
  child-process
  keeper-handle
  (generation 0)
  (next-id 0)
  pending
  queue
  reconnect-timer)

;;; Helpers and introspection

(defun romacs-service-object (&rest pairs)
  "Build a JSON object hash table from alternating key-value PAIRS."
  (apply #'romacs-service-core-object pairs))

(defun romacs-service-socket-dir ()
  "Return the resolved directory where private service sockets live."
  (if (and (stringp romacs-service-socket-directory)
           (not (string-empty-p romacs-service-socket-directory)))
      (expand-file-name romacs-service-socket-directory)
    (romacs-service-core-socket-dir (getenv "XDG_RUNTIME_DIR") (user-uid))))

(defun romacs-service-ensure-socket-dir ()
  "Create the private service socket directory with mode 0700 and return it."
  (let ((dir (romacs-service-socket-dir)))
    (unless (file-directory-p dir)
      (make-directory dir t))
    (set-file-modes dir #o700)
    dir))

(defun romacs-service--resolve (name-or-svc)
  "Return the `romacs-service' instance for NAME-OR-SVC, or signal an error."
  (cond ((romacs-service-p name-or-svc) name-or-svc)
        ((symbolp name-or-svc)
         (or (gethash name-or-svc romacs-service--registry)
             (error "Unknown Romacs service: %S" name-or-svc)))
        (t (error "Invalid service designator: %S" name-or-svc))))

(defun romacs-service--option-value (opt)
  "Read user option or function OPT, returning a string or nil."
  (cond ((functionp opt) (funcall opt))
        ((and (symbolp opt) (boundp opt)) (symbol-value opt))
        (t nil)))

(defun romacs-service-socket-path (name-or-svc)
  "Return the resolved Unix socket path for NAME-OR-SVC."
  (let* ((svc (romacs-service--resolve name-or-svc))
         (spec (romacs-service-spec svc))
         (opt-val (romacs-service--option-value (romacs-service-spec-socket-option spec)))
         (env-name (romacs-service-spec-socket-env spec))
         (env-val (and (stringp env-name) (getenv env-name))))
    (cond ((and (stringp opt-val) (not (string-empty-p opt-val))) (expand-file-name opt-val))
          ((and (stringp env-val) (not (string-empty-p env-val))) (expand-file-name env-val))
          (t (expand-file-name (romacs-service-spec-socket-name spec) (romacs-service-socket-dir))))))

(defun romacs-service-find-program (name-or-svc)
  "Find an executable program for NAME-OR-SVC following CONTRACT.md order."
  (let* ((svc (romacs-service--resolve name-or-svc))
         (spec (romacs-service-spec svc))
         (prog (romacs-service-spec-program spec))
         (opt-val (romacs-service--option-value (romacs-service-spec-program-option spec)))
         (path-match (and (stringp prog) (executable-find prog)))
         (xdg-home (or (getenv "XDG_DATA_HOME") (expand-file-name "~/.local/share")))
         (xdg-dirs (split-string (or (getenv "XDG_DATA_DIRS") "/usr/local/share:/usr/share") ":" t))
         (candidates (romacs-service-core-program-candidates spec opt-val path-match (cons xdg-home xdg-dirs))))
    (cl-find-if #'file-executable-p candidates)))

;;; Registry

(defun romacs-service-register (name &rest plist)
  "Register or replace external service NAME with specification PLIST.
Return the `romacs-service' handle.  If NAME was already registered, its
existing connection is closed first."
  (let ((existing (gethash name romacs-service--registry)))
    (when existing (romacs-service-close existing)))
  (let* ((spec (romacs-service-core-make-spec name plist))
         (svc (romacs-service--make
               :spec spec
               :state (romacs-service-state-make)
               :pending (make-hash-table :test #'eql))))
    (puthash name svc romacs-service--registry)
    svc))

(defun romacs-service-unregister (name)
  "Close and remove service NAME from the registry."
  (when-let* ((svc (gethash name romacs-service--registry)))
    (romacs-service-close svc)
    (remhash name romacs-service--registry)
    t))

(defun romacs-service-get (name)
  "Return the registered `romacs-service' for NAME, or nil."
  (gethash name romacs-service--registry))

(defun romacs-service-list ()
  "Return all registered `romacs-service' handles sorted by name."
  (let ((items nil))
    (maphash (lambda (_k svc) (push svc items)) romacs-service--registry)
    (sort items (lambda (a b)
                  (string< (symbol-name (romacs-service-spec-name (romacs-service-spec a)))
                           (symbol-name (romacs-service-spec-name (romacs-service-spec b))))))))

(defun romacs-service-status (name-or-svc)
  "Return an inspection plist describing NAME-OR-SVC."
  (let* ((svc (romacs-service--resolve name-or-svc))
         (spec (romacs-service-spec svc))
         (st (romacs-service-state svc)))
    (list :name (romacs-service-spec-name spec)
          :description (romacs-service-spec-description spec)
          :phase (romacs-service-state-phase st)
          :socket (or (romacs-service-state-socket st) (romacs-service-socket-path svc))
          :epoch (romacs-service-state-epoch st)
          :protocol (romacs-service-state-protocol st)
          :version (romacs-service-state-version st)
          :capabilities (romacs-service-state-capabilities st)
          :supervise (romacs-service-spec-supervise spec)
          :pending-count (hash-table-count (romacs-service-pending svc))
          :queued-count (length (romacs-service-queue svc))
          :attempt (romacs-service-state-attempt st)
          :last-error (romacs-service-state-last-error st)
          :connected-at (romacs-service-state-connected-at st))))

(defun romacs-service-connected-p (name-or-svc)
  "Return non-nil when NAME-OR-SVC is in phase `ready' on a live socket."
  (let ((svc (romacs-service--resolve name-or-svc)))
    (and (eq (romacs-service-state-phase (romacs-service-state svc)) 'ready)
         (processp (romacs-service-process svc))
         (process-live-p (romacs-service-process svc)))))

(defun romacs-service-epoch (name-or-svc)
  "Return the latest server epoch string for NAME-OR-SVC, or nil."
  (romacs-service-state-epoch (romacs-service-state (romacs-service--resolve name-or-svc))))

(defun romacs-service-capabilities (name-or-svc)
  "Return the list of capability strings reported by NAME-OR-SVC."
  (romacs-service-state-capabilities (romacs-service-state (romacs-service--resolve name-or-svc))))

(defun romacs-service-hello (name-or-svc)
  "Return the raw hello hash table received from NAME-OR-SVC, or nil."
  (romacs-service-state-hello (romacs-service-state (romacs-service--resolve name-or-svc))))

;;; Effect execution

(defun romacs-service--safe-call (fn &rest args)
  "Call FN with ARGS, demoting any error so transport loops never abort."
  (when (functionp fn)
    (with-demoted-errors "romacs-service callback error: %S"
      (apply fn args))))

(defun romacs-service--cancel-timers (svc)
  "Cancel any pending reconnect timer on SVC."
  (when-let* ((timer (romacs-service-reconnect-timer svc)))
    (cancel-timer timer)
    (setf (romacs-service-reconnect-timer svc) nil)))

(defun romacs-service--close-socket (svc)
  "Close SVC's current network process and advance its generation."
  (cl-incf (romacs-service-generation svc))
  (when-let* ((proc (romacs-service-process svc)))
    (setf (romacs-service-process svc) nil)
    (set-process-filter proc nil)
    (set-process-sentinel proc nil)
    (when (process-live-p proc)
      (delete-process proc))))

(defun romacs-service--fail-entries (entries kind message)
  "Invoke error callbacks on pending or queued ENTRIES with KIND and MESSAGE."
  (let ((err (list :kind kind :message message)))
    (dolist (entry entries)
      (when-let* ((timer (plist-get entry :timer)))
        (cancel-timer timer))
      (romacs-service--safe-call (plist-get entry :on-err) err))))

(defun romacs-service--drain-pending (svc kind message include-queue)
  "Remove and fail pending (and optionally queued) requests on SVC."
  (let ((items nil)
        (table (romacs-service-pending svc)))
    (maphash (lambda (_id entry) (push entry items)) table)
    (clrhash table)
    (when include-queue
      (setq items (append (nreverse items) (romacs-service-queue svc)))
      (setf (romacs-service-queue svc) nil))
    (romacs-service--fail-entries items kind message)))

(defun romacs-service--apply-effect (svc effect)
  "Execute one pure state-machine EFFECT on SVC."
  (pcase effect
    (`(cancel-timers) (romacs-service--cancel-timers svc))
    (`(close-socket) (romacs-service--close-socket svc))
    (`(start-socket) (romacs-service--open-socket svc))
    (`(spawn-service) (romacs-service--spawn svc))
    (`(run-on-hello ,hello) (romacs-service--run-on-hello svc hello))
    (`(flush-queue) (romacs-service--flush-queue svc))
    (`(fail-pending ,kind ,msg) (romacs-service--drain-pending svc kind msg nil))
    (`(fail-all ,kind ,msg) (romacs-service--drain-pending svc kind msg t))
    (`(schedule-reconnect ,delay) (romacs-service--schedule-reconnect svc delay))
    (`(notify-state ,old ,new) (romacs-service--notify-state svc old new))))

(defun romacs-service--step (svc event)
  "Feed EVENT into SVC's pure state machine and execute resulting effects."
  (let* ((result (romacs-service-core-transition
                  (romacs-service-state svc) event (romacs-service-spec svc) (float-time)))
         (next-state (car result))
         (effects (cdr result)))
    (setf (romacs-service-state svc) next-state)
    (dolist (effect effects)
      (romacs-service--apply-effect svc effect))
    next-state))

(defun romacs-service--notify-state (svc old new)
  "Run `:on-state' and `romacs-service-change-hook' for OLD -> NEW on SVC."
  (let ((spec (romacs-service-spec svc)))
    (romacs-service--safe-call (romacs-service-spec-on-state spec) svc old new)
    (dolist (fn romacs-service-change-hook)
      (romacs-service--safe-call fn svc old new))))

(defun romacs-service--schedule-reconnect (svc delay)
  "Schedule a reconnect attempt for SVC after DELAY seconds."
  (romacs-service--cancel-timers svc)
  (let ((gen (romacs-service-generation svc)))
    (setf (romacs-service-reconnect-timer svc)
          (run-at-time delay nil
                       (lambda ()
                         (setf (romacs-service-reconnect-timer svc) nil)
                         (when (and (eql gen (romacs-service-generation svc))
                                    (eq (romacs-service-state-phase (romacs-service-state svc))
                                        'reconnecting))
                           (romacs-service-connect svc)))))))

(defun romacs-service--run-on-hello (svc hello)
  "Invoke `:on-hello' gate with HELLO on SVC, guarded by connection generation."
  (let ((gen (romacs-service-generation svc))
        (settled nil)
        (fn (romacs-service-spec-on-hello (romacs-service-spec svc))))
    (romacs-service--safe-call
     fn svc hello
     (lambda (ok &optional reason)
       (when (and (not settled) (eql gen (romacs-service-generation svc)))
         (setq settled t)
         (if ok
             (romacs-service--step svc '(configured))
           (romacs-service--step svc (cons 'fail (cons 'configure-failed
                                                       (or reason "Service configuration failed"))))))))))

;;; Transport and supervision

(defun romacs-service--spawn (svc)
  "Launch SVC's program via keeper or detached subprocess, then connect."
  (let* ((spec (romacs-service-spec svc))
         (socket (romacs-service-state-socket (romacs-service-state svc)))
         (program (romacs-service-find-program svc)))
    (if (null program)
        (romacs-service--step
         svc (cons 'fail (cons 'missing-program (romacs-service-core-missing-message spec socket))))
      (condition-case err
          (let ((argv (cons program (romacs-service-core-argv spec socket))))
            (pcase (romacs-service-spec-supervise spec)
              ('keeper (romacs-service--spawn-keeper svc argv))
              ('detached (romacs-service--spawn-detached svc argv)))
            (romacs-service--schedule-post-spawn svc))
        (error (romacs-service--step
                svc (cons 'fail (cons 'spawn-failed (error-message-string err)))))))))

(defun romacs-service--spawn-keeper (svc argv)
  "Spawn ARGV under `romacs-keeper' as a kept handle owned by SVC."
  (require 'romacs-keeper)
  (unless (romacs-keeper-attached-p)
    (romacs-keeper-attach))
  (let* ((name (symbol-name (romacs-service-spec-name (romacs-service-spec svc))))
         (res (romacs-keeper-spawn "service" 1 argv
                                   :kept t
                                   :session t
                                   :metadata name
                                   :environment process-environment
                                   :descriptors '((0 . null) (1 . null) (2 . null)))))
    (setf (romacs-service-keeper-handle svc) (plist-get res :handle))))

(defun romacs-service--spawn-detached (svc argv)
  "Spawn ARGV as a detached background process for SVC."
  (let* ((name (format "romacs-service-%s-proc" (romacs-service-spec-name (romacs-service-spec svc))))
         (cmd (if (executable-find "setsid") (cons "setsid" argv) argv)))
    (setf (romacs-service-child-process svc)
          (make-process :name name :command cmd :connection-type 'pipe :noquery t))))

(defun romacs-service--schedule-post-spawn (svc)
  "Schedule connecting SVC's socket after spawning its server."
  (romacs-service--cancel-timers svc)
  (let ((gen (romacs-service-generation svc)))
    (setf (romacs-service-reconnect-timer svc)
          (run-at-time romacs-service-spawn-retry-delay nil
                       (lambda ()
                         (setf (romacs-service-reconnect-timer svc) nil)
                         (when (and (eql gen (romacs-service-generation svc))
                                    (eq (romacs-service-state-phase (romacs-service-state svc))
                                        'starting))
                           (romacs-service--step
                            svc (cons 'connect (romacs-service-state-socket (romacs-service-state svc))))))))))

(defun romacs-service--open-socket (svc)
  "Open a non-blocking framed Unix socket process for SVC."
  (romacs-service--close-socket svc)
  (let* ((spec (romacs-service-spec svc))
         (socket (romacs-service-state-socket (romacs-service-state svc)))
         (proc-name (format "romacs-service-%s" (romacs-service-spec-name spec))))
    (condition-case err
        (let ((proc (make-network-process
                     :name proc-name
                     :family 'local
                     :service socket
                     :coding 'binary
                     :nowait t
                     :noquery t
                     :filter (lambda (p frames) (romacs-service--on-frames svc p frames))
                     :sentinel (lambda (p event) (romacs-service--on-sentinel svc p event)))))
          (set-process-framing proc 'lines (romacs-service-spec-message-limit spec))
          (setf (romacs-service-process svc) proc)
          (when (eq (process-status proc) 'open)
            (romacs-service--step svc '(connected))))
      (error (romacs-service--handle-connect-error svc (error-message-string err))))))

(defun romacs-service--handle-connect-error (svc message)
  "Handle a socket open failure with MESSAGE on SVC."
  (let* ((spec (romacs-service-spec svc))
         (supervise (romacs-service-spec-supervise spec))
         (socket (romacs-service-state-socket (romacs-service-state svc))))
    (cond ((and (eq supervise 'external)
                (= (romacs-service-state-attempt (romacs-service-state svc)) 0)
                (not (file-exists-p socket)))
           (romacs-service--step
            svc (cons 'fail (cons 'not-running (romacs-service-core-missing-message spec socket)))))
          ((and (not (eq supervise 'external))
                (null (romacs-service-keeper-handle svc))
                (null (romacs-service-child-process svc)))
           (romacs-service--step svc (cons 'spawn socket)))
          (t (romacs-service--step svc (cons 'disconnect message))))))

(defun romacs-service--on-sentinel (svc proc event)
  "Handle process status change EVENT from PROC on SVC."
  (when (eq proc (romacs-service-process svc))
    (let ((trimmed (string-trim event)))
      (cond ((string-prefix-p "open" trimmed)
             (romacs-service--step svc '(connected)))
            ((not (process-live-p proc))
             (setf (romacs-service-process svc) nil)
             (romacs-service--step svc (cons 'disconnect trimmed)))))))

(defun romacs-service--on-frames (svc proc frames)
  "Handle framed NDJSON lines FRAMES received on PROC for SVC."
  (when (eq proc (romacs-service-process svc))
    (if (memq 'over frames)
        (romacs-service--step
         svc (cons 'fail (cons 'frame-too-large "Incoming service message exceeded size limit")))
      (dolist (line frames)
        (when (and (eq proc (romacs-service-process svc))
                   (stringp line)
                   (not (string-empty-p line)))
          (when-let* ((msg (romacs-service-core-parse-line line)))
            (romacs-service--dispatch-message svc msg)))))))

(defun romacs-service--dispatch-message (svc msg)
  "Dispatch one parsed JSON hash table MSG on SVC."
  (pcase (romacs-service-core-classify msg)
    (`(hello . ,payload) (romacs-service--handle-hello svc payload))
    (`(reply ,id ,ok ,payload) (romacs-service--handle-reply svc id ok payload))
    (`(event ,method ,params)
     (romacs-service--safe-call (romacs-service-spec-on-event (romacs-service-spec svc))
                                svc method params))))

(defun romacs-service--handle-hello (svc payload)
  "Validate hello PAYLOAD and advance SVC's state machine."
  (let* ((spec (romacs-service-spec svc))
         (checked (romacs-service-core-validate-hello
                   payload
                   (romacs-service-spec-protocol-min spec)
                   (romacs-service-spec-protocol-max spec))))
    (if (eq (car checked) 'ok)
        (romacs-service--step svc (cons 'hello (cdr checked)))
      (romacs-service--step svc (cons 'fail (cons 'incompatible-protocol (cdr checked)))))))

(defun romacs-service--handle-reply (svc id ok payload)
  "Settle pending request ID on SVC with OK flag and PAYLOAD."
  (when-let* ((entry (gethash id (romacs-service-pending svc))))
    (remhash id (romacs-service-pending svc))
    (when-let* ((timer (plist-get entry :timer)))
      (cancel-timer timer))
    (if ok
        (romacs-service--safe-call (plist-get entry :on-ok) payload)
      (romacs-service--safe-call (plist-get entry :on-err) payload))))

;;; Outbound sending and request queue

(defun romacs-service--write-line (svc line)
  "Send encoded NDJSON LINE on SVC without blocking; return non-nil on success."
  (let ((proc (romacs-service-process svc))
        (limit (romacs-service-spec-queue-limit (romacs-service-spec svc))))
    (when (and (processp proc) (process-live-p proc))
      (condition-case err
          (progn
            (romacs-process-send-nowait proc line)
            (if (and (process-live-p proc) (> (romacs-process-unsent-bytes proc) limit))
                (progn
                  (romacs-service--step svc (cons 'disconnect "Outbound service queue overflow"))
                  nil)
              (eq proc (romacs-service-process svc))))
        (error
         (romacs-service--step svc (cons 'disconnect (error-message-string err)))
         nil)))))

(defun romacs-service--outbound-limit (svc)
  "Return the effective outbound NDJSON byte limit for SVC.
Respects both SPEC's `:message-limit' and any smaller `max_line' advertised
in the server's `hello'."
  (let ((spec-limit (romacs-service-spec-message-limit (romacs-service-spec svc)))
        (peer-limit (romacs-service-state-max-line (romacs-service-state svc))))
    (if (and (integerp peer-limit) (> peer-limit 0))
        (min spec-limit peer-limit)
      spec-limit)))

(defun romacs-service--send-request-now (svc method params on-ok on-err timeout)
  "Immediately encode and transmit a JSON-RPC request on SVC."
  (let* ((id (cl-incf (romacs-service-next-id svc)))
         (encoded (romacs-service-core-encode-request
                   id method params (romacs-service--outbound-limit svc))))
    (if (eq (car encoded) 'error)
        (progn (romacs-service--safe-call on-err (list :kind 'encode-error :message (cdr encoded))) nil)
      (let* ((timer (when (and timeout (> timeout 0))
                      (run-at-time timeout nil #'romacs-service--timeout-request svc id timeout)))
             (entry (list :id id :on-ok on-ok :on-err on-err :timer timer)))
        (puthash id entry (romacs-service-pending svc))
        (unless (romacs-service--write-line svc (cdr encoded))
          (when (gethash id (romacs-service-pending svc))
            (remhash id (romacs-service-pending svc))
            (when timer (cancel-timer timer))
            (romacs-service--safe-call on-err (list :kind 'send-failed :message "Failed to write service request"))))
        id))))

(defun romacs-service--timeout-request (svc id timeout)
  "Expire pending request ID on SVC after TIMEOUT seconds."
  (when-let* ((entry (gethash id (romacs-service-pending svc))))
    (remhash id (romacs-service-pending svc))
    (romacs-service--safe-call
     (plist-get entry :on-err)
     (list :kind 'timeout :message (format "Service request %s timed out after %.1fs" id timeout)))))

(defun romacs-service--flush-queue (svc)
  "Transmit all requests queued on SVC while waiting for `ready'."
  (let ((queued (romacs-service-queue svc))
        (rest nil))
    (setf (romacs-service-queue svc) nil)
    (while queued
      (let ((item (pop queued)))
        (if (romacs-service-connected-p svc)
            (romacs-service--send-request-now
             svc (plist-get item :method) (plist-get item :params)
             (plist-get item :on-ok) (plist-get item :on-err) (plist-get item :timeout))
          (setq rest (cons item queued) queued nil))))
    (when rest
      (if (eq (romacs-service-state-phase (romacs-service-state svc)) 'reconnecting)
          (setf (romacs-service-queue svc) (append rest (romacs-service-queue svc)))
        (romacs-service--fail-entries rest 'disconnected "Service disconnected while flushing queue")))))

;;; Public lifecycle and RPC commands

(defun romacs-service-connect (name-or-svc)
  "Connect NAME-OR-SVC, spawning it first when configured and not listening."
  (let* ((svc (romacs-service--resolve name-or-svc))
         (spec (romacs-service-spec svc))
         (phase (romacs-service-state-phase (romacs-service-state svc))))
    (if (memq phase '(starting connecting handshaking configuring ready))
        (romacs-service-state svc)
      (let ((socket (romacs-service-socket-path svc)))
        (when (string-prefix-p (file-name-as-directory (romacs-service-socket-dir)) socket)
          (romacs-service-ensure-socket-dir))
        (if (or (file-exists-p socket) (eq (romacs-service-spec-supervise spec) 'external))
            (romacs-service--step svc (cons 'connect socket))
          (romacs-service--step svc (cons 'spawn socket)))))))

(defun romacs-service-close (name-or-svc &optional stop-process)
  "Close NAME-OR-SVC's socket, fail pending calls, and stop reconnecting.
With non-nil STOP-PROCESS, also terminate a supervised keeper handle or
detached child process."
  (let ((svc (romacs-service--resolve name-or-svc)))
    (romacs-service--step svc '(close))
    (when stop-process
      (when-let* ((handle (romacs-service-keeper-handle svc)))
        (setf (romacs-service-keeper-handle svc) nil)
        (ignore-errors (romacs-keeper-close handle 15)))
      (when-let* ((child (romacs-service-child-process svc)))
        (setf (romacs-service-child-process svc) nil)
        (when (process-live-p child) (delete-process child))))
    (romacs-service-state svc)))

(defun romacs-service-restart (name-or-svc)
  "Close NAME-OR-SVC (stopping any supervised process) and connect anew."
  (let ((svc (romacs-service--resolve name-or-svc)))
    (romacs-service-close svc t)
    (romacs-service-connect svc)))

(defun romacs-service-request (name-or-svc method params on-ok &optional on-err timeout)
  "Send JSON-RPC 2.0 request METHOD with PARAMS to NAME-OR-SVC.
Invoke ON-OK with the result or ON-ERR with an error object/plist.
Requests sent before `ready' are queued and trigger `romacs-service-connect'
when the service is `stopped'.  TIMEOUT overrides the spec default."
  (let* ((svc (romacs-service--resolve name-or-svc))
         (phase (romacs-service-state-phase (romacs-service-state svc)))
         (limit-sec (if timeout timeout (romacs-service-spec-request-timeout (romacs-service-spec svc)))))
    (if (romacs-service-connected-p svc)
        (romacs-service--send-request-now svc method params on-ok on-err limit-sec)
      (setf (romacs-service-queue svc)
            (append (romacs-service-queue svc)
                    (list (list :method method :params params :on-ok on-ok
                                :on-err on-err :timeout limit-sec))))
      (when (memq phase '(stopped failed))
        (romacs-service-connect svc))
      nil)))

(defun romacs-service-handshake-request (name-or-svc method params on-ok &optional on-err timeout)
  "Send a JSON-RPC request during NAME-OR-SVC's `:on-hello' gate.
Bypasses the normal `ready' queue while the service is in `configuring'."
  (let* ((svc (romacs-service--resolve name-or-svc))
         (phase (romacs-service-state-phase (romacs-service-state svc)))
         (limit-sec (if timeout timeout (romacs-service-spec-request-timeout (romacs-service-spec svc)))))
    (if (memq phase '(configuring ready))
        (romacs-service--send-request-now svc method params on-ok on-err limit-sec)
      (romacs-service--safe-call
       on-err (list :kind 'invalid-phase :message (format "Cannot send handshake request in phase %s" phase)))
      nil)))

(defun romacs-service-notify (name-or-svc method params)
  "Send a JSON-RPC 2.0 notification METHOD with PARAMS to NAME-OR-SVC.
Return non-nil when written to a live `ready' socket."
  (let ((svc (romacs-service--resolve name-or-svc)))
    (when (romacs-service-connected-p svc)
      (let ((encoded (romacs-service-core-encode-notification
                      method params (romacs-service--outbound-limit svc))))
        (when (eq (car encoded) 'ok)
          (romacs-service--write-line svc (cdr encoded)))))))

(defun romacs-service--on-kill-emacs ()
  "Close all active client sockets on session exit without stopping kept services."
  (maphash (lambda (_name svc)
             (ignore-errors (romacs-service-close svc nil)))
           romacs-service--registry))

(add-hook 'kill-emacs-hook #'romacs-service--on-kill-emacs)

(provide 'romacs-service)
;;; romacs-service.el ends here
