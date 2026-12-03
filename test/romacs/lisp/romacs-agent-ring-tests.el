;;; romacs-agent-ring-tests.el --- Live ring host, log join, and cut-over -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; End-to-end ERT tests for memory-only ring hosts (`romacs-agent-host --ring'),
;; joining harness log pages with live ring snapshots (with uuid/message-id
;; deduplication), overflow gap recovery over `[turnLog, EOF)', and old-host
;; cut-over attaching from the last turn start without folding.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'json)
(require 'romacs-agent)
(require 'romacs-agent-kept)
(require 'romacs-agent-fold)
(require 'romacs-agent-log)
(require 'romacs-agent-history)
(require 'romacs-test-socket)

(defun romacs-agent-ring-tests--host ()
  "Path to `romacs-agent-host' when it supports `--ring', or nil."
  (when-let* ((host (romacs-agent--found-program "romacs-agent-host")))
    (with-temp-buffer
      (call-process host nil t nil)
      (and (search-backward "--ring" nil t) host))))

(defun romacs-agent-ring-tests--wait (pred &optional timeout what)
  "Wait up to TIMEOUT seconds until PRED returns non-nil."
  (let ((deadline (+ (float-time) (or timeout 10.0))))
    (while (and (not (funcall pred)) (< (float-time) deadline))
      (accept-process-output nil 0.05))
    (or (funcall pred) (ert-fail (list 'timeout (or what "condition"))))))

(defun romacs-agent-ring-tests--write-claude-log (path turns)
  "Write Claude JSONL TURNS (list of `(UUID PROMPT MSG-ID REPLY)') to PATH."
  (make-directory (file-name-directory path) t)
  (let ((parent nil) (lines nil))
    (pcase-dolist (`(,uuid ,prompt ,mid ,reply) turns)
      (let ((auuid (concat uuid "-a")))
        (push (json-serialize
               (romacs-mcp--object
                "type" "user" "uuid" uuid "parentUuid" (or parent :null)
                "sessionId" "native-1" "cwd" "/tmp/proj" "timestamp" "2026-12-01T00:00:00Z"
                "message" (romacs-mcp--object "role" "user" "content" prompt)))
              lines)
        (push (json-serialize
               (romacs-mcp--object
                "type" "assistant" "uuid" auuid "parentUuid" uuid
                "sessionId" "native-1" "cwd" "/tmp/proj" "timestamp" "2026-12-01T00:00:01Z"
                "message" (romacs-mcp--object
                           "id" mid "role" "assistant" "model" "claude-test"
                           "content" (vector (romacs-mcp--object "type" "text" "text" reply)))))
              lines)
        (setq parent auuid)))
    (with-temp-file path
      (insert (mapconcat #'identity (nreverse lines) "\n") "\n"))))

(defun romacs-agent-ring-tests--write-harness (path script)
  "Write executable Python harness SCRIPT to PATH."
  (with-temp-file path (insert script))
  (set-file-modes path #o755))

(defun romacs-agent-ring-tests--start-host (host dir sock extra argv)
  "Spawn HOST for DIR on SOCK with EXTRA flags and harness ARGV.
Return the live host process."
  (apply #'start-process "romacs-ring-test-host" nil host
         (append (list "--dir" dir "--socket" sock
                       "--note" "{\"type\":\"run\",\"harness\":\"claude\",\"provider\":\"claude\"}")
                 extra (cons "--" argv))))

(ert-deftest romacs-agent-ring-launch-uses-ring-for-claude-and-store-for-codex ()
  "Claude launches with `--ring', `--log', and `--seq-floor'; Codex keeps `--store'."
  (let* ((root (make-temp-file "romacs-ring-cmd-" t))
         (process-environment (cons (concat "HOME=" root) process-environment)))
    (unwind-protect
        (let* ((claude (romacs-agent--make :id "aaaaaaaa-0000-4000-8000-000000000001"
                                           :harness 'claude :provider "claude" :cwd "/tmp/proj"
                                           :dir root :seq 42
                                           :host-socket (expand-file-name "c.sock" root)))
               (codex (romacs-agent--make :id "bbbbbbbb-0000-4000-8000-000000000002"
                                          :harness 'codex :provider "codex" :cwd "/tmp/proj"
                                          :dir root :seq 5
                                          :host-socket (expand-file-name "x.sock" root))))
          (cl-letf (((symbol-function 'romacs-agent--program) (lambda (n) n))
                    ((symbol-function 'romacs-agent-events-p) (lambda (_) t))
                    ((symbol-function 'romacs-agent-store--file) (lambda () "/tmp/sessions.sqlite")))
            (let ((c-cmd (romacs-agent--host-command claude '("claude") nil nil))
                  (x-cmd (romacs-agent--host-command codex '("codex") nil nil)))
              (should (member "--ring" c-cmd))
              (should (member "--log" c-cmd))
              (should (equal (cadr (member "--seq-floor" c-cmd)) "42"))
              (should-not (member "--store" c-cmd))
              (should-not (member "--ring" x-cmd))
              (should (member "--store" x-cmd)))))
      (delete-directory root t))))

(ert-deftest romacs-agent-ring-chat-joins-log-and-live-stream-without-duplicates ()
  "Opening a live ring chat draws `[0, turnLog)' from log, joins ring with dedup, and streams."
  (skip-unless (romacs-agent-ring-tests--host))
  (let* ((host (romacs-agent-ring-tests--host))
         (root (make-temp-file "romacs-ring-live-" t))
         (run (romacs-test-socket-directory "ring"))
         (process-environment (append (list (concat "HOME=" root)
                                            (concat "XDG_STATE_HOME=" root "/state")
                                            (concat "XDG_RUNTIME_DIR=" run))
                                      process-environment))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (romacs-agent-approval-policy 'ask)
         (id "11111111-1111-4111-8111-111111111111")
         (native "22222222-2222-4222-8222-222222222222")
         (dir (expand-file-name id (romacs-agent--state-root)))
         (sock (romacs-agent--host-socket id))
         (log (expand-file-name (format ".claude/projects/-tmp-proj/%s.jsonl" native) root))
         (script (expand-file-name "fake.py" root))
         (proc nil) (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (make-directory (file-name-directory sock) t)
          (romacs-agent-ring-tests--write-claude-log
           log '(("u-1" "old question one" "m-1" "old answer one")
                 ("u-2" "old question two" "m-2" "old answer two")))
          (romacs-agent--write-json
           (expand-file-name "manifest.json" dir)
           (romacs-mcp--object
            "id" id "harness" "claude" "provider" "claude" "cwd" "/tmp/proj"
            "title" "live-ring" "titleAuto" :false "harnessSession" native
            "segments" (vector (romacs-mcp--object "harness" "claude" "configDir" :null "id" native))
            "argv" [] "options" (romacs-mcp--object)))
          (romacs-agent-ring-tests--write-harness
           script
           (concat "#!/usr/bin/env python3\n"
                   "import json, sys\n"
                   "print(json.dumps({'type':'system','subtype':'init','session_id':'" native "'}), flush=True)\n"
                   "for line in sys.stdin:\n"
                   "    obj = json.loads(line)\n"
                   "    content = obj.get('message', {}).get('content', '')\n"
                   "    if content == 'finish':\n"
                   "        print(json.dumps({'type':'stream_event','event':{'type':'content_block_delta','index':0,'delta':{'type':'text_delta','text':' tail-chunk'}}}), flush=True)\n"
                   "        print(json.dumps({'type':'assistant','uuid':'a-4','message':{'id':'m-live','role':'assistant','content':[{'type':'text','text':'live-head tail-chunk'}]}}), flush=True)\n"
                   "        print(json.dumps({'type':'result','subtype':'success','is_error':False,'result':'done'}), flush=True)\n"
                   "        break\n"
                   "    # Duplicate m-2 from log plus new live-head delta.\n"
                   "    print(json.dumps({'type':'assistant','uuid':'a-dup','message':{'id':'m-2','role':'assistant','content':[{'type':'text','text':'old answer two'}]}}), flush=True)\n"
                   "    print(json.dumps({'type':'stream_event','event':{'type':'message_start','message':{'id':'m-live'}}}), flush=True)\n"
                   "    print(json.dumps({'type':'stream_event','event':{'type':'content_block_delta','index':0,'delta':{'type':'text_delta','text':'live-head'}}}), flush=True)\n"))
          (setq proc (romacs-agent-ring-tests--start-host
                      host dir sock (list "--ring" "--log" log) (list "python3" script)))
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p sock)) 5 "socket")
          (let ((session (romacs-agent--load dir)))
            (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "attach")
            (should-not (file-exists-p (expand-file-name "journal.jsonl" dir)))
            (should (file-exists-p (expand-file-name "status.json" dir)))
            ;; Start a live turn before opening the chat buffer.
            (process-send-string
             (romacs-agent-connection session)
             (concat (json-serialize
                      (romacs-mcp--object "write" (json-serialize
                                                   (romacs-mcp--object "type" "user" "uuid" "u-live"
                                                                       "message" (romacs-mcp--object "role" "user" "content" "live prompt")))))
                     "\n"))
            (romacs-agent-ring-tests--wait
             (lambda ()
               (when-let* ((snap (romacs-agent--fetch-ring session)))
                 (>= (length (plist-get snap :records)) 4)))
             5 "ring populated")
            ;; Open chat mid-turn: joins [0, turnLog) + ring, deduplicating m-2.
            (setq chat (romacs-agent-show session '(display-buffer-same-window)))
            (with-current-buffer chat
              (let ((text (buffer-substring-no-properties (point-min) (point-max))))
                (should (string-search "old answer one" text))
                (should (string-search "old answer two" text))
                (should (= (cl-loop with pos = 0 while (setq pos (string-search "old answer two" text pos))
                                    count 1 do (setq pos (+ pos 14)))
                           1))
                (should (string-search "live prompt" text))
                (should (string-search "live-head" text))))
            ;; Now stream the rest of the live turn directly into the open chat.
            (process-send-string
             (romacs-agent-connection session)
             (concat (json-serialize
                      (romacs-mcp--object "write" (json-serialize
                                                   (romacs-mcp--object "type" "user" "message"
                                                                       (romacs-mcp--object "role" "user" "content" "finish")))))
                     "\n"))
            (romacs-agent-ring-tests--wait
             (lambda () (with-current-buffer chat
                          (string-search "tail-chunk" (buffer-substring-no-properties (point-min) (point-max)))))
             5 "live stream tail")
            (with-current-buffer chat
              (let ((text (buffer-substring-no-properties (point-min) (point-max))))
                (should (string-search "live-head" text))
                (should (string-search "tail-chunk" text))))
            (should-not (file-exists-p (expand-file-name "journal.jsonl" dir)))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-ring-overflow-rereads-turn-log-to-eof ()
  "On ring overflow, opening a chat reads `[turnLog, EOF)' from the log and keeps open asks."
  (skip-unless (romacs-agent-ring-tests--host))
  (let* ((host (romacs-agent-ring-tests--host))
         (root (make-temp-file "romacs-ring-gap-" t))
         (run (romacs-test-socket-directory "gap"))
         (process-environment (append (list (concat "HOME=" root)
                                            (concat "XDG_STATE_HOME=" root "/state")
                                            (concat "XDG_RUNTIME_DIR=" run))
                                      process-environment))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (romacs-agent-approval-policy 'ask)
         (id "33333333-3333-4333-8333-333333333333")
         (native "44444444-4444-4444-8444-444444444444")
         (dir (expand-file-name id (romacs-agent--state-root)))
         (sock (romacs-agent--host-socket id))
         (log (expand-file-name (format ".claude/projects/-tmp-proj/%s.jsonl" native) root))
         (script (expand-file-name "gap.py" root))
         (proc nil) (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (make-directory (file-name-directory sock) t)
          (romacs-agent-ring-tests--write-claude-log log '(("u-1" "prior turn" "m-1" "prior reply")))
          (romacs-agent--write-json
           (expand-file-name "manifest.json" dir)
           (romacs-mcp--object
            "id" id "harness" "claude" "provider" "claude" "cwd" "/tmp/proj"
            "title" "gap-ring" "titleAuto" :false "harnessSession" native
            "segments" (vector (romacs-mcp--object "harness" "claude" "configDir" :null "id" native))
            "argv" [] "options" (romacs-mcp--object)))
          (romacs-agent-ring-tests--write-harness
           script
           (concat "#!/usr/bin/env python3\n"
                   "import json, sys\n"
                   "log_path = sys.argv[1]\n"
                   "print(json.dumps({'type':'system','subtype':'init','session_id':'" native "'}), flush=True)\n"
                   "for line in sys.stdin:\n"
                   "    obj = json.loads(line)\n"
                   "    kind = obj.get('type')\n"
                   "    if kind == 'user':\n"
                   "        with open(log_path, 'a') as f:\n"
                   "            f.write(json.dumps({'type':'user','uuid':'u-over','parentUuid':'u-1-a','sessionId':'" native "','cwd':'/tmp/proj','timestamp':'2026-12-01T00:00:02Z','message':{'role':'user','content':'overflow prompt'}}) + '\\n')\n"
                   "            f.write(json.dumps({'type':'assistant','uuid':'a-over','parentUuid':'u-over','sessionId':'" native "','cwd':'/tmp/proj','timestamp':'2026-12-01T00:00:03Z','message':{'id':'m-over','role':'assistant','content':[{'type':'text','text':'recovered-from-log-after-gap'}]}}) + '\\n')\n"
                   "    elif kind == 'overflow':\n"
                   "        print(json.dumps({'type':'control_request','request_id':'ask-gap','request':{'subtype':'can_use_tool','tool_name':'Bash','input':{'command':'ls'}}}), flush=True)\n"
                   "        print(json.dumps({'type':'assistant','uuid':'a-over','message':{'id':'m-over','role':'assistant','content':[{'type':'text','text':'X'*400}]}}), flush=True)\n"))
          (setq proc (romacs-agent-ring-tests--start-host
                      host dir sock (list "--ring" "--log" log "--ring-cap" "128") (list "python3" script log)))
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p sock)) 5 "socket")
          (let ((session (romacs-agent--load dir)))
            (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "attach")
            ;; Start the turn with a short line that fits in the 128-byte cap.
            (process-send-string
             (romacs-agent-connection session)
             (concat (json-serialize
                      (romacs-mcp--object "write" (json-serialize (romacs-mcp--object "type" "user"))))
                     "\n"))
            (romacs-agent-ring-tests--wait
             (lambda ()
               (with-temp-buffer
                 (insert-file-contents log)
                 (string-search "recovered-from-log-after-gap" (buffer-string))))
             5 "log append")
            (let ((meta (plist-get (romacs-agent--fetch-ring session) :meta)))
              (should-not (eq (gethash "gap" meta) t))
              (should (< (gethash "turnLog" meta) (file-attribute-size (file-attributes log)))))
            ;; Now drive the ask and 400-byte overflow.
            (process-send-string
             (romacs-agent-connection session)
             (concat (json-serialize
                      (romacs-mcp--object "write" (json-serialize (romacs-mcp--object "type" "overflow"))))
                     "\n"))
            (romacs-agent-ring-tests--wait
             (lambda ()
               (when-let* ((snap (romacs-agent--fetch-ring session)))
                 (and (eq (gethash "gap" (plist-get snap :meta)) t)
                      (cl-some (lambda (r)
                                 (let ((out (gethash "out" r)))
                                   (and (hash-table-p out)
                                        (equal (gethash "request_id" out) "ask-gap"))))
                               (plist-get snap :records)))))
             5 "ring gap")
            (setq chat (romacs-agent-show session '(display-buffer-same-window)))
            (with-current-buffer chat
              (let ((text (buffer-substring-no-properties (point-min) (point-max))))
                (should (string-search "prior reply" text))
                (should (string-search "recovered-from-log-after-gap" text))
                (should (string-search "ls" text))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-ring-old-host-cutover-attaches-from-last-turn-without-fold ()
  "An old non-ring live host cuts over to its last turn seq without folding a huge journal."
  (skip-unless (romacs-agent-ring-tests--host))
  (let* ((host (romacs-agent-ring-tests--host))
         (root (make-temp-file "romacs-ring-old-" t))
         (run (romacs-test-socket-directory "old"))
         (process-environment (append (list (concat "HOME=" root)
                                            (concat "XDG_STATE_HOME=" root "/state")
                                            (concat "XDG_RUNTIME_DIR=" run))
                                      process-environment))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent-events-store nil)
         ;; Tiny fold threshold so the journal would normally trigger fold-aside.
         (romacs-agent-fold-bytes 64)
         (id "55555555-5555-4555-8555-555555555555")
         (dir (expand-file-name id (romacs-agent--state-root)))
         (sock (romacs-agent--host-socket id))
         (folded nil)
         (proc nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (make-directory (file-name-directory sock) t)
          (romacs-agent--write-json
           (expand-file-name "manifest.json" dir)
           (romacs-mcp--object "id" id "harness" "claude" "provider" "claude" "cwd" root
                               "title" "old-host" "titleAuto" :false "argv" []
                               "options" (romacs-mcp--object)))
          ;; Seed a journal exceeding romacs-agent-fold-bytes with an input at seq 5.
          (with-temp-file (expand-file-name "journal.jsonl" dir)
            (insert (json-serialize (romacs-mcp--object "seq" 1 "t" 1.0 "note" (romacs-mcp--object "type" "run"))) "\n")
            (insert (json-serialize (romacs-mcp--object "seq" 2 "t" 1.1 "out" (make-string 200 ?a))) "\n")
            (insert (json-serialize (romacs-mcp--object "seq" 5 "t" 1.2 "in" (romacs-mcp--object "type" "user" "message" (romacs-mcp--object "role" "user" "content" "last-turn")))) "\n"))
          ;; Start an old (non-ring) host on the same directory.
          (setq proc (romacs-agent-ring-tests--start-host host dir sock nil (list "cat")))
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p sock)) 5 "old socket")
          (cl-letf (((symbol-function 'romacs-agent--fold-aside)
                     (lambda (&rest _) (setq folded t))))
            (let ((session (romacs-agent--load dir)))
              (should-not folded)
              (should-not (romacs-agent--ring-host-p session))
              ;; Attached starting from last turn seq (5), never folded from 1.
              (should (>= (romacs-agent-seq session) 5))
              (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "old attach"))))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-ring-open-chat-recovers-gap-with-dedup ()
  "An already-open chat meeting a `ring-gap' re-reads missing turns with dedup."
  (let* ((root (make-temp-file "romacs-ring-open-gap-" t))
         (process-environment (cons (concat "HOME=" root) process-environment))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (id "66666666-6666-4666-8666-666666666666")
         (native "77777777-7777-4777-8777-777777777777")
         (dir (expand-file-name id root))
         (log (expand-file-name (format ".claude/projects/-tmp-proj/%s.jsonl" native) root))
         (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (romacs-agent-ring-tests--write-claude-log log '(("u-1" "first q" "m-1" "first a")))
          (let ((turn-log (file-attribute-size (file-attributes log)))
                (session (romacs-agent--make :id id :harness 'claude :provider "claude" :cwd "/tmp/proj"
                                             :dir dir :harness-session native :state 'idle)))
            (romacs-agent--set-segments session (list (list :harness 'claude :config-dir nil :id native)))
            (puthash id session romacs-agent--sessions)
            (setq chat (romacs-agent-show session '(display-buffer-same-window)))
            ;; Append a second turn to the log (missed while disconnected).
            (romacs-agent-ring-tests--write-claude-log
             log '(("u-1" "first q" "m-1" "first a")
                   ("u-2" "missed q" "m-2" "missed-gap-answer")))
            ;; Deliver ring-gap with integer turn-log.
            (romacs-agent--raise session (list :type 'ring-gap :turn-log turn-log))
            ;; Deliver a second ring-gap with nil turn-log (bounded tail): must not duplicate.
            (romacs-agent--raise session (list :type 'ring-gap :turn-log nil))
            (with-current-buffer chat
              (let ((text (buffer-substring-no-properties (point-min) (point-max))))
                (should (= (cl-loop with pos = 0 while (setq pos (string-search "first a" text pos))
                                    count 1 do (setq pos (+ pos 7)))
                           1))
                (should (= (cl-loop with pos = 0 while (setq pos (string-search "missed-gap-answer" text pos))
                                    count 1 do (setq pos (+ pos 17)))
                           1))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (delete-directory root t))))

(provide 'romacs-agent-ring-tests)
;;; romacs-agent-ring-tests.el ends here
