;;; romacs-service-tests.el --- ERT tests for romacs-service  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Unit tests for the pure `romacs-service-core' state machine and protocol
;; helpers, plus real AF_UNIX socket integration tests for `romacs-service'
;; and `romacs-services-ui'.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-service-core)
(require 'romacs-service)
(require 'romacs-services-ui)

;;; Pure core tests

(ert-deftest romacs-service-core-socket-discovery ()
  "Socket path resolution obeys user option > env > default private dir."
  (let ((spec (romacs-service-core-make-spec 'jabber '(:socket-env "ROMACS_JABBER_SOCKET"))))
    (should (equal (romacs-service-core-socket-dir "/run/user/1000" 1000)
                   "/run/user/1000/romacs/services"))
    (should (equal (romacs-service-core-socket-dir "" 1000)
                   "/tmp/romacs-1000/romacs/services"))
    (should (equal (romacs-service-core-socket-path spec "/run/user/1000" 1000 nil nil)
                   "/run/user/1000/romacs/services/jabber.sock"))
    (should (equal (romacs-service-core-socket-path spec "/run/user/1000" 1000 nil "/tmp/env.sock")
                   "/tmp/env.sock"))
    (should (equal (romacs-service-core-socket-path spec "/run/user/1000" 1000 "/tmp/opt.sock" "/tmp/env.sock")
                   "/tmp/opt.sock"))))

(ert-deftest romacs-service-core-program-candidates-order ()
  "Program candidates follow option > PATH > XDG data dirs with deduplication."
  (let* ((spec (romacs-service-core-make-spec 'jabber '(:program "romacs-jabber-server")))
         (got (romacs-service-core-program-candidates
               spec "/opt/custom/jabber" "/usr/bin/romacs-jabber-server"
               '("/home/u/.local/share" "/usr/share"))))
    (should (equal got '("/opt/custom/jabber"
                         "/usr/bin/romacs-jabber-server"
                         "/home/u/.local/share/romacs/services/romacs-jabber-server"
                         "/usr/share/romacs/services/romacs-jabber-server")))))

(ert-deftest romacs-service-core-wire-encode-parse-and-classify ()
  "Wire encoding enforces limits and classification distinguishes message kinds."
  (let ((req (romacs-service-core-encode-request 7 "ping" (romacs-service-core-object "x" 1) 1024)))
    (should (eq (car req) 'ok))
    (should (string-suffix-p "\n" (cdr req)))
    (let ((parsed (romacs-service-core-parse-line (string-trim-right (cdr req)))))
      (should (hash-table-p parsed))
      (should (equal (gethash "method" parsed) "ping"))
      (should (eql (gethash "id" parsed) 7))))
  ;; Oversize outbound message fails cleanly without raising.
  (let ((big (romacs-service-core-encode-notification
              "big" (romacs-service-core-object "s" (make-string 200 ?a)) 64)))
    (should (eq (car big) 'error)))
  ;; Classification of hello, reply, error reply, and event.
  (should (eq (car (romacs-service-core-classify
                    (romacs-service-core-object "hello" t "protocol" 1)))
              'hello))
  (should (equal (romacs-service-core-classify
                  (romacs-service-core-object "jsonrpc" "2.0" "id" 3 "result" "ok"))
                 '(reply 3 t "ok")))
  (let ((err-obj (romacs-service-core-object "code" -1 "message" "boom")))
    (should (equal (romacs-service-core-classify
                    (romacs-service-core-object "jsonrpc" "2.0" "id" 4 "error" err-obj))
                   (list 'reply 4 nil err-obj))))
  (let ((params (romacs-service-core-object "room" "a")))
    (should (equal (romacs-service-core-classify
                    (romacs-service-core-object "jsonrpc" "2.0" "method" "msg.new" "params" params))
                   (list 'event "msg.new" params)))))

(ert-deftest romacs-service-core-hello-negotiation ()
  "Hello validation supports exact protocol, protocol ranges, and rejects mismatches."
  (let* ((h1 (romacs-service-core-object "hello" t "protocol" 1 "version" "0.2.0"
                                         "epoch" "e1" "capabilities" '("muc" "mam")
                                         "max_line" 65536))
         (res1 (romacs-service-core-validate-hello h1 1 2)))
    (should (eq (car res1) 'ok))
    (should (eql (plist-get (cdr res1) :protocol) 1))
    (should (equal (plist-get (cdr res1) :epoch) "e1"))
    (should (equal (plist-get (cdr res1) :capabilities) '("muc" "mam")))
    (should (eql (plist-get (cdr res1) :max-line) 65536)))
  (let* ((h2 (romacs-service-core-object "method" "hello"
                                         "params" (romacs-service-core-object
                                                   "protocol_min" 1 "protocol_max" 3 "epoch" "e2")))
         (res2 (romacs-service-core-validate-hello h2 1 2)))
    (should (eq (car res2) 'ok))
    (should (eql (plist-get (cdr res2) :protocol) 2)))
  (let* ((bad (romacs-service-core-object "hello" t "protocol" 5))
         (res (romacs-service-core-validate-hello bad 1 2)))
    (should (eq (car res) 'error))))

(ert-deftest romacs-service-core-backoff-and-missing-message ()
  "Backoff grows exponentially up to max; missing message names hint and socket."
  (should (= (romacs-service-core-backoff 0 0.5 10.0) 0.5))
  (should (= (romacs-service-core-backoff 1 0.5 10.0) 1.0))
  (should (= (romacs-service-core-backoff 4 0.5 10.0) 8.0))
  (should (= (romacs-service-core-backoff 10 0.5 10.0) 10.0))
  (let* ((spec (romacs-service-core-make-spec
                'jabber '(:program "romacs-jabber" :install-hint "Run mix release")))
         (msg (romacs-service-core-missing-message spec "/tmp/jabber.sock")))
    (should (string-match-p "jabber" msg))
    (should (string-match-p "/tmp/jabber.sock" msg))
    (should (string-match-p "Run mix release" msg))))

(ert-deftest romacs-service-core-state-machine-transitions ()
  "Pure transitions drive gated ready, reconnect backoff, and clean close."
  (let* ((spec (romacs-service-core-make-spec
                'demo (list :on-hello (lambda (_s _h _d) nil) :reconnect t :backoff-min 1.0 :backoff-max 8.0)))
         (s0 (romacs-service-state-make))
         (r1 (romacs-service-core-transition s0 '(connect . "/tmp/a.sock") spec 10.0))
         (r2 (romacs-service-core-transition (car r1) '(connected) spec 10.1))
         (r3 (romacs-service-core-transition
              (car r2) (cons 'hello (list :protocol 1 :version "1.0" :epoch "e1"
                                          :capabilities '("a") :hello (romacs-service-core-object)))
              spec 10.2))
         (r4 (romacs-service-core-transition (car r3) '(configured) spec 10.3))
         (r5 (romacs-service-core-transition (car r4) '(disconnect . "eof") spec 11.0))
         (r6 (romacs-service-core-transition (car r5) '(close) spec 12.0)))
    (should (eq (romacs-service-state-phase (car r1)) 'connecting))
    (should (eq (romacs-service-state-phase (car r2)) 'handshaking))
    (should (eq (romacs-service-state-phase (car r3)) 'configuring))
    (should (cl-some (lambda (e) (eq (car e) 'run-on-hello)) (cdr r3)))
    (should (eq (romacs-service-state-phase (car r4)) 'ready))
    (should (member '(flush-queue) (cdr r4)))
    (should (eq (romacs-service-state-phase (car r5)) 'reconnecting))
    (should (eql (romacs-service-state-attempt (car r5)) 1))
    (should (member '(close-socket) (cdr r5)))
    (should (member '(schedule-reconnect 1.0) (cdr r5)))
    (should (eq (romacs-service-state-phase (car r6)) 'stopped))
    (should (member '(fail-all closed "Service closed") (cdr r6)))))

;;; Real AF_UNIX socket integration helpers

(defun romacs-service-test--wait (pred &optional timeout)
  "Pump process I/O and timers until PRED returns non-nil or TIMEOUT elapses."
  (let ((deadline (+ (float-time) (or timeout 3.0))))
    (while (and (not (funcall pred)) (< (float-time) deadline))
      (accept-process-output nil 0.02))
    (funcall pred)))

(defun romacs-service-test--make-temp-socket ()
  "Create a unique temporary directory and return `(DIR . SOCKET-PATH)'."
  (let* ((dir (make-temp-file "romacs-svc-test-" t))
         (sock (expand-file-name "svc.sock" dir)))
    (cons dir sock)))

(defun romacs-service-test--start-server (sock epoch on-request &optional on-accept)
  "Start an in-process AF_UNIX JSON-RPC test server at SOCK with EPOCH."
  (let ((clients nil))
    (make-network-process
     :name (format "romacs-svc-test-server-%s" epoch)
     :server t
     :family 'local
     :service sock
     :coding 'binary
     :noquery t
     :log (lambda (_server client _msg)
            (push client clients)
            (set-process-framing client 'lines (* 1024 1024))
            (process-send-string
             client
             (concat (json-serialize
                      (romacs-service-object "hello" t "protocol" 1 "version" "0.1"
                                             "epoch" epoch "capabilities" ["echo"]))
                     "\n"))
            (when on-accept (funcall on-accept client)))
     :filter (lambda (client frames)
               (dolist (line frames)
                 (when-let* ((msg (romacs-service-core-parse-line line)))
                   (funcall on-request client msg)))))))

;;; Real AF_UNIX integration tests

(ert-deftest romacs-service-af-unix-gated-handshake-rpc-and-events ()
  "Queued requests wait for `:on-hello' gate, then receive replies and events."
  (let* ((tmp (romacs-service-test--make-temp-socket))
         (dir (car tmp))
         (sock (cdr tmp))
         (order nil)
         (echo-result nil)
         (err-result nil)
         (events nil)
         (server-client nil)
         (server nil))
    (unwind-protect
        (progn
          (setq server
                (romacs-service-test--start-server
                 sock "ep-1"
                 (lambda (client msg)
                   (let ((id (gethash "id" msg))
                         (method (gethash "method" msg)))
                     (push method order)
                     (cond
                      ((equal method "configure")
                       (process-send-string
                        client
                        (concat (json-serialize (romacs-service-object "jsonrpc" "2.0" "id" id "result" t)) "\n")))
                      ((equal method "echo")
                       (process-send-string
                        client
                        (concat (json-serialize (romacs-service-object "jsonrpc" "2.0" "id" id
                                                                       "result" (gethash "params" msg)))
                                "\n")))
                      ((equal method "fail")
                       (process-send-string
                        client
                        (concat (json-serialize
                                 (romacs-service-object
                                  "jsonrpc" "2.0" "id" id
                                  "error" (romacs-service-object "code" -32000 "message" "denied")))
                                "\n"))))))
                 (lambda (c) (setq server-client c))))
          (romacs-service-register
           'test-gated
           :socket-option (lambda () sock)
           :supervise 'external
           :reconnect nil
           :on-hello (lambda (svc _hello done)
                       (romacs-service-handshake-request
                        svc "configure" (romacs-service-object "init" t)
                        (lambda (_res) (funcall done t))
                        (lambda (e) (funcall done nil (format "%S" e)))))
           :on-event (lambda (_svc method params)
                       (push (cons method (gethash "n" params)) events)))
          ;; Queue a request BEFORE connecting: must trigger connect and run AFTER configure.
          (romacs-service-request
           'test-gated "echo" (romacs-service-object "v" 42)
           (lambda (res) (setq echo-result (gethash "v" res))))
          (should (romacs-service-test--wait (lambda () (eql echo-result 42))))
          (should (equal (nreverse order) '("configure" "echo")))
          (should (romacs-service-connected-p 'test-gated))
          (should (equal (romacs-service-epoch 'test-gated) "ep-1"))
          (should (equal (romacs-service-capabilities 'test-gated) '("echo")))
          ;; Error reply reaches on-err.
          (romacs-service-request
           'test-gated "fail" nil #'ignore
           (lambda (e) (setq err-result (gethash "message" e))))
          (should (romacs-service-test--wait (lambda () (equal err-result "denied"))))
          ;; Server push notification reaches on-event.
          (process-send-string
           server-client
           (concat (json-serialize (romacs-service-object "jsonrpc" "2.0" "method" "tick"
                                                          "params" (romacs-service-object "n" 9)))
                   "\n"))
          (should (romacs-service-test--wait (lambda () (equal events '(("tick" . 9)))))))
      (ignore-errors (romacs-service-unregister 'test-gated))
      (when (and server-client (process-live-p server-client)) (delete-process server-client))
      (when (and server (process-live-p server)) (delete-process server))
      (ignore-errors (delete-directory dir t)))))

(ert-deftest romacs-service-af-unix-disconnect-reconnect-and-new-epoch ()
  "Server drop fails in-flight calls and reconnect updates server epoch."
  (let* ((tmp (romacs-service-test--make-temp-socket))
         (dir (car tmp))
         (sock (cdr tmp))
         (inflight-err nil)
         (client1 nil)
         (server1 nil)
         (server2 nil))
    (unwind-protect
        (progn
          (setq server1
                (romacs-service-test--start-server
                 sock "ep-old"
                 (lambda (_c _msg) nil)
                 (lambda (c) (setq client1 c))))
          (romacs-service-register
           'test-reconn
           :socket-option (lambda () sock)
           :supervise 'external
           :reconnect t
           :backoff-min 0.05
           :backoff-max 0.2)
          (romacs-service-connect 'test-reconn)
          (should (romacs-service-test--wait (lambda () (romacs-service-connected-p 'test-reconn))))
          (should (equal (romacs-service-epoch 'test-reconn) "ep-old"))
          ;; Send a request that never gets answered before disconnect.
          (romacs-service-request 'test-reconn "slow" nil #'ignore
                                  (lambda (e) (setq inflight-err (plist-get e :kind))))
          ;; Drop first server and start replacement with new epoch on same socket.
          (delete-process client1)
          (delete-process server1)
          (delete-file sock)
          (should (romacs-service-test--wait (lambda () (eq inflight-err 'disconnected))))
          (setq server2 (romacs-service-test--start-server sock "ep-new" (lambda (_c _m) nil)))
          (should (romacs-service-test--wait
                   (lambda () (and (romacs-service-connected-p 'test-reconn)
                                   (equal (romacs-service-epoch 'test-reconn) "ep-new"))))))
      (ignore-errors (romacs-service-unregister 'test-reconn))
      (when (and client1 (process-live-p client1)) (delete-process client1))
      (when (and server1 (process-live-p server1)) (delete-process server1))
      (when (and server2 (process-live-p server2)) (delete-process server2))
      (ignore-errors (delete-directory dir t)))))

(ert-deftest romacs-service-missing-external-fails-cleanly ()
  "Connecting a missing external service fails with an actionable message."
  (let* ((tmp (romacs-service-test--make-temp-socket))
         (dir (car tmp))
         (sock (cdr tmp))
         (err nil))
    (unwind-protect
        (progn
          (romacs-service-register
           'test-missing
           :socket-option (lambda () sock)
           :supervise 'external
           :install-hint "Start the daemon first")
          (romacs-service-request 'test-missing "ping" nil #'ignore (lambda (e) (setq err e)))
          (let ((st (romacs-service-status 'test-missing)))
            (should (eq (plist-get st :phase) 'failed))
            (should (eq (plist-get err :kind) 'not-running))
            (should (string-match-p "Start the daemon first" (plist-get err :message)))))
      (ignore-errors (romacs-service-unregister 'test-missing))
      (ignore-errors (delete-directory dir t)))))

(ert-deftest romacs-service-af-unix-oversize-frame-fails-cleanly ()
  "An incoming frame exceeding `:message-limit' closes the connection cleanly."
  (let* ((tmp (romacs-service-test--make-temp-socket))
         (dir (car tmp))
         (sock (cdr tmp))
         (client1 nil)
         (server nil))
    (unwind-protect
        (progn
          (setq server
                (romacs-service-test--start-server
                 sock "ep-lim" (lambda (_c _m) nil)
                 (lambda (c) (setq client1 c))))
          (romacs-service-register
           'test-oversize
           :socket-option (lambda () sock)
           :supervise 'external
           :message-limit 128
           :reconnect nil)
          (romacs-service-connect 'test-oversize)
          (should (romacs-service-test--wait (lambda () (romacs-service-connected-p 'test-oversize))))
          (process-send-string
           client1
           (concat (json-serialize (romacs-service-object "jsonrpc" "2.0" "method" "big"
                                                          "params" (romacs-service-object "s" (make-string 256 ?x))))
                   "\n"))
          (should (romacs-service-test--wait
                   (lambda () (eq (plist-get (romacs-service-status 'test-oversize) :phase) 'failed))))
          (should (eq (plist-get (plist-get (romacs-service-status 'test-oversize) :last-error) :kind)
                      'frame-too-large)))
      (ignore-errors (romacs-service-unregister 'test-oversize))
      (when (and client1 (process-live-p client1)) (delete-process client1))
      (when (and server (process-live-p server)) (delete-process server))
      (ignore-errors (delete-directory dir t)))))

(ert-deftest romacs-service-af-unix-protocol-mismatch-and-timeout ()
  "Incompatible hello fails without reconnecting; unanswered call times out."
  (let* ((tmp (romacs-service-test--make-temp-socket))
         (dir (car tmp))
         (sock (cdr tmp))
         (server nil)
         (client1 nil)
         (timed-out nil))
    (unwind-protect
        (progn
          ;; Server advertises protocol 1; client requires 2..3.
          (setq server
                (romacs-service-test--start-server
                 sock "ep-v1" (lambda (_c _m) nil)
                 (lambda (c) (setq client1 c))))
          (romacs-service-register
           'test-mismatch
           :socket-option (lambda () sock)
           :protocol-min 2 :protocol-max 3
           :reconnect t)
          (romacs-service-connect 'test-mismatch)
          (should (romacs-service-test--wait
                   (lambda () (eq (plist-get (romacs-service-status 'test-mismatch) :phase) 'failed))))
          (should (eq (plist-get (plist-get (romacs-service-status 'test-mismatch) :last-error) :kind)
                      'incompatible-protocol))
          ;; Now connect with matching protocol and test per-request timeout.
          (romacs-service-register
           'test-timeout
           :socket-option (lambda () sock)
           :reconnect nil)
          (romacs-service-connect 'test-timeout)
          (should (romacs-service-test--wait (lambda () (romacs-service-connected-p 'test-timeout))))
          (romacs-service-request 'test-timeout "hang" nil #'ignore
                                  (lambda (e) (setq timed-out (plist-get e :kind))) 0.05)
          (should (romacs-service-test--wait (lambda () (eq timed-out 'timeout)))))
      (ignore-errors (romacs-service-unregister 'test-mismatch))
      (ignore-errors (romacs-service-unregister 'test-timeout))
      (when (and client1 (process-live-p client1)) (delete-process client1))
      (when (and server (process-live-p server)) (delete-process server))
      (ignore-errors (delete-directory dir t)))))

(ert-deftest romacs-service-ensure-socket-dir-mode-0700 ()
  "Private socket directory is created with 0700 permissions."
  (let* ((tmp (make-temp-file "romacs-svc-dir-" t))
         (romacs-service-socket-directory (expand-file-name "nested/services" tmp)))
    (unwind-protect
        (let ((dir (romacs-service-ensure-socket-dir)))
          (should (file-directory-p dir))
          (should (= (logand (file-modes dir) #o777) #o700)))
      (ignore-errors (delete-directory tmp t)))))

(ert-deftest romacs-services-ui-renders-registered-services ()
  "The `romacs-services' buffer lists registered services with faces and hints."
  (let ((buf nil))
    (unwind-protect
        (progn
          (romacs-service-register 'test-ui-svc :description "Example service")
          (save-window-excursion
            (setq buf (romacs-services))
            (with-current-buffer buf
              (should (derived-mode-p 'romacs-services-mode))
              (let ((text (buffer-string)))
                (should (string-match-p "test-ui-svc" text))
                (should (string-match-p "stopped" text))
                (should (string-match-p "Example service" text))
                (should (string-match-p "connect" text))
                (should (string-match-p "restart" text))))))
      (ignore-errors (romacs-service-unregister 'test-ui-svc))
      (when (buffer-live-p buf) (kill-buffer buf)))))

(provide 'romacs-service-tests)
;;; romacs-service-tests.el ends here
