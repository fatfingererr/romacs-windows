;;; romacs-agent-index-tests.el --- Disk-backed session row readers (zero SQLite) -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Verifies the single-source disk session index (`romacs-agent-index-one' and
;; `romacs-agent-index-window') with zero SQLite calls:
;; - Every host (Claude, Codex, agy) writes `status.json' + `host.json' with a
;;   matching `hostRun' and `harness' (regardless of `ring').
;; - Pre-ring, `notesOnly', and mismatched directories derive state from
;;   `manifest.json', markers, and `journal.jsonl'.
;; - Attention-first window selection, ancestor walking, auto-grow past settled
;;   slices, rename order preservation, stop-marker watching, and archive gating.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-store)
(require 'romacs-agent-index)
(require 'romacs-agent-summary)
(require 'romacs-agent-board)
(require 'romacs-agent-service)
(require 'romacs-agent-tools)
(require 'romacs-mcp)
(require 'romacs-test-socket)

(defmacro romacs-agent-index-tests--with-no-sqlite (&rest body)
  "Run BODY in an isolated state root where any SQLite call fails the test."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "romacs-index-" t)))
          (run (romacs-test-socket-directory "idxns"))
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--children (make-hash-table :test #'equal))
          (romacs-agent--summaries (make-hash-table :test #'equal))
          (romacs-agent--requests (make-hash-table :test #'equal))
          (romacs-agent-ui--unloaded-waiting (make-hash-table :test #'equal))
          (romacs-agent-watch--watches (make-hash-table :test #'equal))
          (romacs-agent-history--listing nil)
          (romacs-agent-board-source romacs-agent-log-local)
          (romacs-agent-board-window-limit 64)
          (romacs-agent-event-functions nil))
     (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root))
               ((symbol-function 'romacs-agent--runtime-root) (lambda () run))
               ((symbol-function 'sqlite-open)
                (lambda (&rest _) (ert-fail "Unexpected sqlite-open on disk rows path")))
               ((symbol-function 'sqlite-select)
                (lambda (&rest _) (ert-fail "Unexpected sqlite-select on disk rows path"))))
       (unwind-protect (progn ,@body)
         (delete-directory root t)
         (delete-directory run t)))))

(defun romacs-agent-index-tests--id (n)
  "Deterministic UUID for fixture index N."
  (format "%08x-1111-4111-8111-%012x" n n))

(cl-defun romacs-agent-index-tests--seed
    (root n harness state &key id (at 1700000000) stamp project title parent request
          status status-harness ring host-run notes-only marker journal failed
          (seen 6) (done 6) settled (input 5) numbered)
  "Seed session N (or ID) in ROOT on disk only (no SQLite)."
  (let* ((id (or id (romacs-agent-index-tests--id n)))
         (dir (expand-file-name id root))
         (cwd (concat "/work/" (or project "same")))
         (home (expand-file-name (symbol-name harness) root))
         (title (or title (format "Session %s" n)))
         (opts (make-hash-table :test #'equal))
         (path (expand-file-name "manifest.json" dir))
         (session (romacs-agent--make :id id :dir dir :title title :harness harness
                                      :provider (symbol-name harness)
                                      :config-dir home :cwd cwd :state state
                                      :options (append (and parent (list :parent parent))
                                                       (and request (list :request request)))
                                      :input-seq input :seen-seq seen :done-seq done
                                      :settled-seq settled :last-time (float at)
                                      :failed failed)))
    (make-directory dir t)
    (when parent (puthash "parent" parent opts))
    (when request (puthash "request" request opts))
    (romacs-agent--write-json
     path (romacs-mcp--object "id" id "harness" (symbol-name harness) "provider" (symbol-name harness)
                              "configDir" home "cwd" cwd "title" title "created" (float (- at 10))
                              "seenSeq" (or seen :null) "settledSeq" (or settled :null)
                              "argv" [] "options" opts))
    (set-file-times path (seconds-to-time (or stamp at)))
    (when status
      (let ((file (expand-file-name "status.json" dir))
            (run (or host-run (format "fixture-host-%s" (or n id)))))
        (unless notes-only
          (romacs-agent--write-json (expand-file-name "host.json" dir)
                                    (romacs-mcp--object "ring" (if (or ring (eq harness 'claude)) t :false)
                                                        "hostRun" run)))
        (when notes-only
          (romacs-agent--write-json (expand-file-name "host.json" dir)
                                    (romacs-mcp--object "notesOnly" t)))
        (romacs-agent--write-json file (romacs-mcp--object
                                        "harness" (symbol-name (or status-harness harness))
                                        "hostRun" run
                                        "state" status "seq" (or numbered (max input done))
                                        "turnSeq" input "doneSeq" done
                                        "attention" (if (equal status "ask") 1 0)
                                        "failed" (if failed "fixture failure" :null)
                                        "updated" (float at)))
        (set-file-times file (seconds-to-time (or stamp at)))))
    (when journal
      (let ((file (expand-file-name "journal.jsonl" dir)))
        (write-region (format "{\"seq\":1,\"t\":%s,\"note\":{\"type\":\"run\",\"harness\":\"%s\"}}\n"
                              at harness)
                      nil file nil 'silent)
        (set-file-times file (seconds-to-time at))))
    (pcase marker
      ((or 'stopped 'reaped) (romacs-agent--set-stopped session (if (eq marker 'reaped) 'reaped t)))
      ('cancelled (with-temp-file (expand-file-name "cancelled" dir))))
    session))

(defun romacs-agent-index-tests--socket (session)
  "Create a live host socket server for SESSION."
  (let ((socket (romacs-agent--host-socket (romacs-agent-id session))))
    (make-directory (file-name-directory socket) t)
    (make-network-process :name (concat "idx-test-" (romacs-agent-id session))
                          :family 'local :server t :service socket :noquery t)))

(defun romacs-agent-index-tests--wait (pred &optional timeout)
  "Poll PRED up to TIMEOUT seconds (default 5) while accepting process output."
  (let ((deadline (+ (float-time) (or timeout 5.0))))
    (while (and (not (funcall pred)) (< (float-time) deadline))
      (accept-process-output nil 0.02))
    (should (funcall pred))))

(defun romacs-agent-index-tests--start-real-host (dir socket script)
  "Launch real `romacs-agent-host' (non-ring) for DIR and SOCKET running python SCRIPT."
  (make-directory (file-name-directory socket) t)
  (let ((program (or (romacs-agent--program "romacs-agent-host")
                     (ert-fail "romacs-agent-host binary not found on PATH"))))
    (make-process :name "idx-real-host" :noquery t :connection-type 'pipe
                  :command (list program "--dir" dir "--socket" socket
                                 "--" "python3" "-u" script))))

(defun romacs-agent-index-tests--send-write (client payload)
  "Send one host `write' command containing JSON PAYLOAD over CLIENT."
  (process-send-string
   client
   (concat (json-serialize (romacs-mcp--object "write" (json-serialize payload))) "\n")))

(ert-deftest romacs-agent-index-codex-host-row-without-sqlite ()
  "A real non-ring Codex `romacs-agent-host' drives status.json and board rows with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let* ((s (romacs-agent-index-tests--seed root 501 'codex 'idle :project "codex-live" :title "Codex live"))
           (id (romacs-agent-id s))
           (dir (romacs-agent-dir s))
           (socket (romacs-agent--host-socket id))
           (script (expand-file-name "mock-codex.py" root))
           (host nil) (client nil))
      (with-temp-file script
        (insert
         "import json, sys\n"
         "for raw in sys.stdin:\n"
         "    msg = json.loads(raw)\n"
         "    m = msg.get('method')\n"
         "    i = msg.get('id')\n"
         "    if m == 'initialize':\n"
         "        print(json.dumps({'id': i, 'result': {}}), flush=True)\n"
         "    elif m == 'thread/start':\n"
         "        print(json.dumps({'id': i, 'result': {'thread': {'id': 'th-1'}, 'model': 'gpt-5.4'}}), flush=True)\n"
         "    elif m == 'turn/start':\n"
         "        print(json.dumps({'method': 'turn/started', 'params': {'turn': {'id': 't1'}}}), flush=True)\n"
         "        print(json.dumps({'method': 'item/commandExecution/requestApproval', 'id': 7, 'params': {}}), flush=True)\n"
         "    elif i == 7 and 'result' in msg:\n"
         "        print(json.dumps({'method': 'turn/completed', 'params': {'turn': {'id': 't1', 'status': 'completed'}}}), flush=True)\n"
         "        break\n"))
      (unwind-protect
          (progn
            (setq host (romacs-agent-index-tests--start-real-host dir socket script))
            (romacs-agent-index-tests--wait
             (lambda () (and (file-exists-p socket) (file-exists-p (expand-file-name "host.json" dir)))))
            (setq client (make-network-process :name "codex-client" :family 'local
                                               :service socket :noquery t :filter #'ignore))
            (process-send-string client "{\"attach\":{\"from\":0}}\n")
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "method" "initialize" "id" "initialize:1"))
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "method" "thread/start" "id" "thread/start:2"))
            (romacs-agent-index-tests--wait
             (lambda () (eq (romacs-agent-state (romacs-agent-index-session id)) 'idle)))
            (let ((meta (romacs-agent--read-json (expand-file-name "host.json" dir))))
              (should-not (eq (gethash "ring" meta) t))
              (should (stringp (gethash "hostRun" meta))))
            (should (equal (romacs-agent-model (romacs-agent-index-session id)) "gpt-5.4"))
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "method" "turn/start" "id" "turn/start:3" "params" (romacs-mcp--object "input" [])))
            (romacs-agent-index-tests--wait
             (lambda () (eq (romacs-agent-state (romacs-agent-index-session id)) 'waiting-approval)))
            (let ((row (assoc id (plist-get (romacs-agent-index-window 16) :rows))))
              (should row)
              (should (equal (nth 2 row) "codex"))
              (should (equal (nth 8 row) "waiting-approval")))
            (should (eq (romacs-agent-summary-state-key (romacs-agent-summary id)) 'approval))
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "id" 7 "result" (romacs-mcp--object "decision" "accept")))
            (romacs-agent-index-tests--wait (lambda () (not (process-live-p host))))
            (should (eq (romacs-agent-state (romacs-agent-index-session id)) 'ended)))
        (dolist (p (list client host)) (when (process-live-p p) (delete-process p)))))))

(ert-deftest romacs-agent-index-agy-host-row-without-sqlite ()
  "A real non-ring agy `romacs-agent-host' drives status.json and board rows with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let* ((s (romacs-agent-index-tests--seed root 502 'agy 'idle :project "agy-live" :title "Agy live"))
           (id (romacs-agent-id s))
           (dir (romacs-agent-dir s))
           (socket (romacs-agent--host-socket id))
           (script (expand-file-name "mock-agy.py" root))
           (host nil) (client nil))
      (with-temp-file script
        (insert
         "import json, sys\n"
         "for raw in sys.stdin:\n"
         "    msg = json.loads(raw)\n"
         "    m = msg.get('method')\n"
         "    i = msg.get('id')\n"
         "    if m == 'initialize':\n"
         "        print(json.dumps({'jsonrpc': '2.0', 'id': i, 'result': {}}), flush=True)\n"
         "    elif m == 'session/new':\n"
         "        print(json.dumps({'jsonrpc': '2.0', 'id': i, 'result': {'sessionId': 'agy-1'}}), flush=True)\n"
         "    elif m == 'session/prompt':\n"
         "        print(json.dumps({'jsonrpc': '2.0', 'id': 'perm-1', 'method': 'session/request_permission', 'params': {}}), flush=True)\n"
         "    elif i == 'perm-1' and 'result' in msg:\n"
         "        print(json.dumps({'jsonrpc': '2.0', 'id': 'session/prompt:3', 'result': {'stopReason': 'end_turn'}}), flush=True)\n"
         "        break\n"))
      (unwind-protect
          (progn
            (setq host (romacs-agent-index-tests--start-real-host dir socket script))
            (romacs-agent-index-tests--wait
             (lambda () (and (file-exists-p socket) (file-exists-p (expand-file-name "host.json" dir)))))
            (setq client (make-network-process :name "agy-client" :family 'local
                                               :service socket :noquery t :filter #'ignore))
            (process-send-string client "{\"attach\":{\"from\":0}}\n")
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "jsonrpc" "2.0" "method" "initialize" "id" "initialize:1"))
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "jsonrpc" "2.0" "method" "session/new" "id" "session/new:2"))
            (romacs-agent-index-tests--wait
             (lambda () (eq (romacs-agent-state (romacs-agent-index-session id)) 'idle)))
            (let ((meta (romacs-agent--read-json (expand-file-name "host.json" dir))))
              (should-not (eq (gethash "ring" meta) t))
              (should (stringp (gethash "hostRun" meta))))
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "jsonrpc" "2.0" "method" "session/prompt" "id" "session/prompt:3" "params" (romacs-mcp--object "prompt" [])))
            (romacs-agent-index-tests--wait
             (lambda () (eq (romacs-agent-state (romacs-agent-index-session id)) 'waiting-approval)))
            (let ((row (assoc id (plist-get (romacs-agent-index-window 16) :rows))))
              (should row)
              (should (equal (nth 2 row) "agy"))
              (should (equal (nth 8 row) "waiting-approval")))
            (should (eq (romacs-agent-summary-state-key (romacs-agent-summary id)) 'approval))
            (romacs-agent-index-tests--send-write client (romacs-mcp--object "jsonrpc" "2.0" "id" "perm-1" "result" (romacs-mcp--object "outcome" (romacs-mcp--object "optionId" "allow_once"))))
            (romacs-agent-index-tests--wait (lambda () (not (process-live-p host))))
            (should (eq (romacs-agent-state (romacs-agent-index-session id)) 'ended)))
        (dolist (p (list client host)) (when (process-live-p p) (delete-process p)))))))

(ert-deftest romacs-agent-index-reads-ring-sessions-without-sqlite ()
  "Validated status sessions (including markers and settled) read with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (romacs-agent-index-tests--seed root 1 'claude 'waiting-approval :id "s-ask" :title "Ring ask"
                                    :at 1700000100.5 :status "ask" :input 3 :done 4 :failed t)
    (romacs-agent-index-tests--seed root 2 'claude 'idle :id "s-settled" :at 1700000030 :settled -1
                                    :status "idle" :done 2)
    (romacs-agent-index-tests--seed root 3 'claude 'ended :id "s-reaped" :at 1700000020 :marker 'reaped
                                    :status "exited" :done 2)
    (romacs-agent-index-tests--seed root 4 'claude 'running :id "s-stopped" :at 1700000010 :marker 'stopped
                                    :status "running" :done 2)
    (let ((ask (romacs-agent-get "s-ask" t))
          (settled (romacs-agent-get "s-settled" t))
          (reaped (romacs-agent-get "s-reaped" t))
          (stopped (romacs-agent-get "s-stopped" t)))
      (should (eq (romacs-agent-state ask) 'detached))
      (should (romacs-agent-failed ask))
      (should (= (romacs-agent-input-seq ask) 3))
      (should (= (romacs-agent-done-seq ask) 4))
      (should (romacs-agent-settled-p settled))
      (should (eq (romacs-agent-state reaped) 'idle))
      (should (eq (romacs-agent-state stopped) 'ended))
      (should (= 4 (length (romacs-agent-summary nil)))))))

(ert-deftest romacs-agent-index-legacy-derived-and-notes-only-fallback-without-sqlite ()
  "Pre-ring dirs, notesOnly hosts, and mismatched harnesses derive cleanly with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let ((unstarted (romacs-agent-index-tests--seed root 10 'claude 'unstarted :seen nil))
          (journal (romacs-agent-index-tests--seed root 11 'codex 'idle :journal t :at 1700000050))
          (stopped (romacs-agent-index-tests--seed root 12 'agy 'ended :journal t :marker 'stopped))
          (reaped (romacs-agent-index-tests--seed root 13 'agy 'idle :journal t :marker 'reaped))
          (cancelled (romacs-agent-index-tests--seed root 14 'claude 'ended :journal t :marker 'cancelled))
          (notes (romacs-agent-index-tests--seed root 15 'claude 'idle :status "ask" :notes-only t :journal t))
          (switched (romacs-agent-index-tests--seed root 16 'codex 'idle :status "ask" :status-harness 'claude :journal t)))
      (should (eq (romacs-agent-state (romacs-agent-index-session (romacs-agent-id unstarted))) 'unstarted))
      (let ((j (romacs-agent-index-session (romacs-agent-id journal))))
        (should (eq (romacs-agent-state j) 'idle))
        (should (= (romacs-agent-last-time j) 1700000050.0)))
      (should (eq (romacs-agent-state (romacs-agent-index-session (romacs-agent-id stopped))) 'ended))
      (should (eq (romacs-agent-state (romacs-agent-index-session (romacs-agent-id reaped))) 'idle))
      (should (eq (romacs-agent-state (romacs-agent-index-session (romacs-agent-id cancelled))) 'ended))
      ;; Notes-only and mismatched-harness stale status.json must NOT report ask.
      (should (eq (romacs-agent-state (romacs-agent-index-session (romacs-agent-id notes))) 'idle))
      (should (eq (romacs-agent-state (romacs-agent-index-session (romacs-agent-id switched))) 'idle)))))

(ert-deftest romacs-agent-index-board-window-and-auto-grow-without-sqlite ()
  "Initial board paint stays bounded with no `more-sessions' row and auto-grows near end."
  (romacs-agent-index-tests--with-no-sqlite
    (dotimes (i 20)
      (romacs-agent-index-tests--seed
       root i (pcase (mod i 3) (0 'claude) (1 'codex) (_ 'agy)) 'idle
       :project (format "proj-%02d" i)
       :title (if (= i 1) "needle-oldest-active" (format "Session %02d" i))
       :at (+ 1700000000.0 (* i 60.0)) :status "idle" :done 2))
    (let ((romacs-agent-board-window-limit 4) (resolved 0))
      (cl-letf* ((orig (symbol-function 'romacs--agent-rows-one))
                 ((symbol-function 'romacs--agent-rows-one)
                  (lambda (&rest args) (cl-incf resolved) (apply orig args))))
        (with-temp-buffer
          (romacs-agent-board-mode)
          (romacs-agent-board--redraw t)
          (should (and (> resolved 0) (<= resolved 12)))
          (should (> romacs-agent-board--more-sessions 0))
          (should (= 4 (length (romacs-list-shown-rows))))
          (should-not (romacs-list--find 'more-sessions))
          (goto-char (point-max))
          (forward-line -1)
          (let ((this-command 'romacs-list-next))
            (romacs-agent-board--maybe-grow))
          (should (= 8 romacs-agent-board--window-size))
          (should (= 8 (length (romacs-list-shown-rows))))
          (setq romacs-agent-board--words '("needle-oldest-active"))
          (romacs-agent-board--redraw)
          (should (romacs-list--find (romacs-agent-index-tests--id 1))))))))

(ert-deftest romacs-agent-index-ids-since-requested-quiet-and-settle ()
  "Statx ids/prefix/since, requested lookup, quiet-p, and settle work with 0 SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let* ((s1 (romacs-agent-index-tests--seed
                root 1 'claude 'idle :id "aa000001-0000-4000-8000-000000000001"
                :at 1700000010 :status "idle" :done 7 :numbered 7))
           (s2 (romacs-agent-index-tests--seed
                root 2 'codex 'idle :id "bb000002-0000-4000-8000-000000000002"
                :parent "aa000001-0000-4000-8000-000000000001" :request "req-77"
                :at 1700000020 :status "idle" :done 3 :numbered 3))
           (d1 (romacs-agent-dir s1)) (d2 (romacs-agent-dir s2)))
      (should (= 2 (hash-table-count (romacs-agent-index-ids))))
      (should (equal (romacs-agent-index-prefixed-ids "bb00") '("bb000002-0000-4000-8000-000000000002")))
      (should (equal (romacs-agent-index-requested "aa000001-0000-4000-8000-000000000001" "req-77")
                     "bb000002-0000-4000-8000-000000000002"))
      (should (eql (romacs-agent-index-quiet-p d1) 7))
      (should (romacs-agent-settle-recorded "aa000001-0000-4000-8000-000000000001"))
      (should (eq (romacs-agent-index-quiet-p d1) 'settled))
      (let* ((place (cdr (romacs-agent-index-since nil))) (disk-sec (car place)))
        (should-not (car (romacs-agent-index-since place)))
        (set-file-times (expand-file-name "status.json" d2) (seconds-to-time (+ disk-sec 10)))
        (should (equal (car (romacs-agent-index-since place))
                       '("bb000002-0000-4000-8000-000000000002")))))))

(ert-deftest romacs-agent-index-order-follows-activity-after-rename ()
  "Renaming an older thread does not reorder it ahead of newer activity."
  (romacs-agent-index-tests--with-no-sqlite
    (let* ((old (romacs-agent-index-tests--seed root 20 'codex 'idle :status "idle" :at 1700000001 :project "old"))
           (_new (romacs-agent-index-tests--seed root 21 'agy 'idle :status "idle" :at 1700001000 :project "new")))
      (puthash (romacs-agent-id old) old romacs-agent--sessions)
      (romacs-agent-rename (romacs-agent-id old) "Renamed without new work")
      (remhash (romacs-agent-id old) romacs-agent--sessions)
      (with-temp-buffer
        (romacs-agent-board-mode)
        (romacs-agent-board--redraw t)
        (should (equal (cl-loop for row in (romacs-list-shown-rows)
                                when (eq (plist-get row :kind) 'project) collect (plist-get row :cwd))
                       '("/work/new" "/work/old")))))))

(ert-deftest romacs-agent-index-window-keeps-waiting-child-and-older-waiting-root ()
  "Attention-first window keeps waiting children under settled parents and older waiting roots."
  (romacs-agent-index-tests--with-no-sqlite
    (let* ((parent (romacs-agent-index-tests--seed root 30 'claude 'idle :settled -1 :status "idle" :project "waiting"))
           (child (romacs-agent-index-tests--seed root 31 'codex 'waiting-approval :status "ask" :project "waiting"
                                                  :parent (romacs-agent-id parent)))
           (ask (romacs-agent-index-tests--seed root 32 'agy 'waiting-approval :status "ask" :project "needs-approval"
                                                :at 1699999000))
           (procs (list (romacs-agent-index-tests--socket child) (romacs-agent-index-tests--socket ask))))
      (unwind-protect
          (progn
            (dotimes (i 65)
              (romacs-agent-index-tests--seed root (+ i 100) 'claude 'idle :status "idle"
                                              :project "recent" :at (+ 1700000100 i)))
            (with-temp-buffer
              (romacs-agent-board-mode)
              (romacs-agent-board--redraw t)
              (let ((waiting (cl-find "/work/waiting" (romacs-list-shown-rows)
                                      :key (lambda (r) (plist-get r :id)) :test #'equal))
                    (order (cl-loop for row in (romacs-list-shown-rows)
                                    when (eq (plist-get row :kind) 'project) collect (plist-get row :cwd))))
                (should (memq 'approval (plist-get waiting :keys)))
                (should (member "/work/needs-approval" (seq-take order 2))))))
        (mapc #'delete-process procs)))))

(ert-deftest romacs-agent-index-watcher-and-archive-gate ()
  "Polling detects external stop markers; ordinary board skips archive and SQLite."
  (romacs-agent-index-tests--with-no-sqlite
    (let* ((s (romacs-agent-index-tests--seed root 33 'claude 'idle :status "idle"))
           (id (romacs-agent-id s))
           (romacs-agent-service--list (romacs-agent-service--list-make))
           (romacs-agent-service--dirty nil) (romacs-agent-service--peers nil)
           (romacs-agent-service--store-place nil) (romacs-agent-service--whole-at (float-time))
           (romacs-agent-service--refresh-timer nil))
      (romacs-agent-service--catch-up)
      (let ((romacs-agent-event-functions nil)
            (romacs-agent--summaries (make-hash-table :test #'equal)))
        (romacs-agent-stop s))
      (cl-letf (((symbol-function 'romacs-agent-service--listening-p) (lambda () t)))
        (unwind-protect
            (progn
              (romacs-agent-service--poll)
              (romacs-agent-service--refresh)
              (when (fboundp 'romacs-agent-service--reconcile-ids)
                (romacs-agent-service--reconcile-ids))
              (romacs-agent-service--refresh)
              (let ((row (gethash id (romacs-agent-service--list-rows romacs-agent-service--list))))
                (should (equal (gethash "state" row) "ended")))
              (should (eq (romacs-agent-summary-state (romacs-agent-summary id)) 'ended)))
          (when (timerp romacs-agent-service--refresh-timer)
            (cancel-timer romacs-agent-service--refresh-timer)))))
    (let ((romacs-agent-history--listing
           (list (list :path (expand-file-name "ext.jsonl" root) :harness 'claude :config-dir root
                       :id (romacs-agent-index-tests--id 99) :title "External" :cwd "/work/ext" :mtime 1700000000))))
      (with-temp-buffer
        (romacs-agent-board-mode)
        (romacs-agent-board--redraw t)
        (should-not (romacs-list--find "/work/ext"))))))

(ert-deftest romacs-agent-index-window-fills-past-settled-slice ()
  "Window fill continues paging past 193 newer settled roots to show older unsettled work."
  (romacs-agent-index-tests--with-no-sqlite
    (romacs-agent-index-tests--seed root 700 'claude 'idle :status "idle" :at 1700000000 :project "older-unsettled")
    (dotimes (i 193)
      (romacs-agent-index-tests--seed root (+ i 701) 'claude 'idle :status "idle" :settled -1
                                      :at (+ 1700000010 i) :project (format "settled-%03d" i)))
    (with-temp-buffer
      (romacs-agent-board-mode)
      (romacs-agent-board--redraw t)
      (let ((projects (cl-loop for row in (romacs-list-shown-rows)
                               when (eq (plist-get row :kind) 'project) collect (plist-get row :cwd))))
        (should (equal projects '("/work/older-unsettled")))
        (should (= romacs-agent-board--more-sessions 0))))))

(provide 'romacs-agent-index-tests)
;;; romacs-agent-index-tests.el ends here
