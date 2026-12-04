;;; romacs-agent-c1-paged-tests.el --- Codex rollout, journal tail paging, and ring mode -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'cl-lib)
(require 'json)
(require 'romacs-agent)
(require 'romacs-agent-claude)
(require 'romacs-agent-codex)
(require 'romacs-agent-agy)
(require 'romacs-agent-history)
(require 'romacs-agent-kept)
(require 'romacs-agent-log)
(require 'romacs-agent-tools)

(defun romacs-agent-c1-tests--host ()
  "Return the path to the sibling `romacs-agent-host' binary, or nil."
  (let ((path (expand-file-name "romacs-agent-host" invocation-directory)))
    (and (file-executable-p path) path)))

(defun romacs-agent-c1-tests--wait (pred &optional timeout)
  "Poll PRED up to TIMEOUT seconds, processing output."
  (let ((end (+ (float-time) (or timeout 5.0))))
    (while (and (not (funcall pred)) (< (float-time) end))
      (accept-process-output nil 0.02))
    (funcall pred)))

(defun romacs-agent-c1-tests--session (segments &rest args)
  "Construct a test `romacs-agent' with ARGS and attach SEGMENTS."
  (let ((s (apply #'romacs-agent--make args)))
    (when segments (romacs-agent--set-segments s segments))
    s))

(defun romacs-agent-c1-tests--chat-text (buf)
  "Return the transcript text above the composer in chat BUF."
  (with-current-buffer buf
    (buffer-substring-no-properties (point-min) romacs-agent-log--end)))

(defun romacs-agent-c1-tests--count (needle haystack)
  "Count non-overlapping occurrences of NEEDLE in HAYSTACK."
  (let ((n 0) (pos 0))
    (while (setq pos (string-search needle haystack pos))
      (setq n (1+ n) pos (1+ pos)))
    n))

(defun romacs-agent-c1-tests--write-codex-rollout (path turns)
  "Write a synthetic Codex rollout JSONL at PATH for TURNS.
Each turn is `(TID PROMPT TOOL-ID TOOL-CMD TOOL-OUT REPLY)'."
  (make-directory (file-name-directory path) t)
  (with-temp-file path
    (insert (json-serialize (romacs-mcp--object "type" "session_meta" "payload" (romacs-mcp--object "id" "th"))) "\n")
    (dolist (turn turns)
      (pcase-let ((`(,tid ,prompt ,cid ,cmd ,out ,reply) turn))
        (insert (json-serialize (romacs-mcp--object "type" "event_msg"
                                                    "payload" (romacs-mcp--object "type" "task_started" "turn_id" tid))) "\n")
        (insert (json-serialize (romacs-mcp--object "type" "event_msg"
                                                    "payload" (romacs-mcp--object "type" "user_message" "message" prompt))) "\n")
        (when cid
          (insert (json-serialize (romacs-mcp--object
                                   "type" "response_item"
                                   "payload" (romacs-mcp--object "type" "function_call" "name" "exec_command"
                                                                 "call_id" cid "arguments" (json-serialize (romacs-mcp--object "cmd" cmd))))) "\n")
          (insert (json-serialize (romacs-mcp--object
                                   "type" "response_item"
                                   "payload" (romacs-mcp--object "type" "function_call_output" "call_id" cid "output" out))) "\n"))
        (insert (json-serialize (romacs-mcp--object
                                 "type" "response_item"
                                 "payload" (romacs-mcp--object "type" "message" "role" "assistant"
                                                               "content" (vector (romacs-mcp--object "type" "output_text" "text" reply))))) "\n")
        (insert (json-serialize (romacs-mcp--object "type" "event_msg"
                                                    "payload" (romacs-mcp--object "type" "task_complete" "turn_id" tid))) "\n")))))

(ert-deftest romacs-agent-c1-codex-rollout-pages-and-missing-shows-note ()
  "Codex rollout on disk pages natively; a missing rollout shows one note."
  (let* ((root (make-temp-file "romacs-c1-codex-" t))
         (cfg (expand-file-name "codex-home" root))
         (tid "01999999-1111-4111-8111-000000000001")
         (rollout (expand-file-name (format "sessions/2026/12/04/rollout-2026-%s.jsonl" tid) cfg))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (romacs-agent-history-page '(3 4096 1048576))
         (chat nil) (missing-chat nil))
    (unwind-protect
        (progn
          (romacs-agent-c1-tests--write-codex-rollout
           rollout
           '(("t1" "first question" nil nil nil "first answer")
             ("t2" "second question" "c2" "ls" "ok" "second answer")
             ("t3" "third question" nil nil nil "third answer")))
          (let* ((session (romacs-agent-c1-tests--session
                           (list (list :harness 'codex :config-dir cfg :id tid))
                           :id "c1-codex-rollout" :harness 'codex :provider "codex"
                           :config-dir cfg :harness-session tid :cwd root :state 'ended))
                 (missing (romacs-agent-c1-tests--session
                           (list (list :harness 'codex :config-dir cfg :id "01999999-1111-4111-8111-999999999999"))
                           :id "c1-codex-missing" :harness 'codex :provider "codex"
                           :config-dir cfg :harness-session "01999999-1111-4111-8111-999999999999"
                           :cwd root :state 'ended)))
            (setq chat (romacs-agent-log-show session))
            (should (string-search "third answer" (romacs-agent-c1-tests--chat-text chat)))
            (with-current-buffer chat
              (should (eq romacs-agent-log--from 'transcript))
              (while (eq romacs-agent-log--from 'transcript)
                (romacs-agent-log-earlier)))
            (should (string-search "first answer" (romacs-agent-c1-tests--chat-text chat)))
            (setq missing-chat (romacs-agent-log-show missing))
            (should (string-search "Codex history unavailable" (romacs-agent-c1-tests--chat-text missing-chat)))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (buffer-live-p missing-chat) (kill-buffer missing-chat))
      (delete-directory root t))))

(ert-deftest romacs-agent-c1-agy-journal-pages-tail-first-and-uses-journal-host ()
  "agy launches without `--ring'/`--store' and pages `journal.jsonl' tail-first."
  (let* ((root (make-temp-file "romacs-c1-agy-journal-" t))
         (dir (expand-file-name "01999999-4444-4444-8444-000000000004" root))
         (journal (expand-file-name "journal.jsonl" dir))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (let* ((agy (romacs-agent--make :id "c1-agy" :harness 'agy :provider "agy"
                                          :cwd root :dir dir :host-socket (expand-file-name "a.sock" root) :seq 7))
                 (cmd (romacs-agent--host-command agy '("agy") nil nil)))
            (should-not (member "--ring" cmd))
            (should-not (member "--store" cmd)))
          (with-temp-file journal
            (insert (json-serialize (romacs-mcp--object "seq" 1 "t" 1.0
                                                        "out" (romacs-mcp--object "id" "session/new:1"
                                                                                  "result" (romacs-mcp--object "sessionId" "agy-1")))) "\n")
            (let ((seq 1))
              (dotimes (i 8)
                (let ((n (1+ i)))
                  (cl-incf seq)
                  (insert (json-serialize
                           (romacs-mcp--object "seq" seq "t" 1.0
                                               "in" (romacs-mcp--object
                                                     "id" (format "session/prompt:%d" n)
                                                     "method" "session/prompt"
                                                     "params" (romacs-mcp--object
                                                               "prompt" (vector (romacs-mcp--object "type" "text" "text" (format "agy prompt %d" n)))))))
                          "\n")
                  (cl-incf seq)
                  (insert (json-serialize
                           (romacs-mcp--object "seq" seq "t" 1.0
                                               "out" (romacs-mcp--object
                                                      "method" "session/update"
                                                      "params" (romacs-mcp--object
                                                                "update" (romacs-mcp--object
                                                                          "sessionUpdate" "agent_message_chunk"
                                                                          "content" (romacs-mcp--object "type" "text" "text" (format "agy reply %d" n)))))))
                          "\n")
                  (cl-incf seq)
                  (insert (json-serialize
                           (romacs-mcp--object "seq" seq "t" 1.0
                                               "out" (romacs-mcp--object "id" (format "session/prompt:%d" n)
                                                                         "result" (romacs-mcp--object "stopReason" "end_turn"))))
                          "\n")))))
          (let ((session (romacs-agent--make :id "c1-agy-j" :harness 'agy :provider "agy"
                                             :dir dir :cwd root :state 'ended)))
            (setq chat (romacs-agent-log-show session))
            (let ((txt (romacs-agent-c1-tests--chat-text chat)))
              (should (string-search "agy reply 8" txt))
              (should-not (string-search "agy reply 1" txt)))
            (with-current-buffer chat
              (should (eq romacs-agent-log--from 'transcript))
              (while (eq romacs-agent-log--from 'transcript)
                (romacs-agent-log-earlier)))
            (should (string-search "agy reply 1" (romacs-agent-c1-tests--chat-text chat)))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (delete-directory root t))))

(ert-deftest romacs-agent-c1-codex-ring-rollout-ahead-of-turn-started ()
  "Codex `--ring' bounds `logEnd' before turn 2 even before `turn/started' arrives."
  (skip-unless (romacs-agent-c1-tests--host))
  (let* ((host (romacs-agent-c1-tests--host))
         (root (make-temp-file "romacs-c1-ring-" t))
         (run (make-temp-file "c1r-" t))
         (cfg (expand-file-name "home" root))
         (tid "01999999-2222-4222-8222-000000000002")
         (rollout (expand-file-name (format "sessions/2026/12/04/rollout-2026-%s.jsonl" tid) cfg))
         (dir (expand-file-name "s-codex" root))
         (sock (expand-file-name "codex.sock" run))
         (script (expand-file-name "fake_codex_live.py" root))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (proc nil) (cli nil) (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (let* ((fresh-codex (romacs-agent--make :id "c1-fresh" :harness 'codex :provider "codex" :config-dir cfg
                                                  :cwd root :dir dir :host-socket sock :seq 3))
                 (fresh-cmd (romacs-agent--host-command fresh-codex '("codex") nil nil)))
            (should (member "--ring" fresh-cmd))
            (should-not (member "--log" fresh-cmd))
            (should-not (member "--store" fresh-cmd)))
          (with-temp-file script
            (insert (format "import json, os, sys
rollout = %S
os.makedirs(os.path.dirname(rollout), exist_ok=True)
def wlog(obj):
    with open(rollout, 'a') as f:
        f.write(json.dumps(obj) + '\\n')
def emit(obj):
    sys.stdout.write(json.dumps(obj) + '\\n')
    sys.stdout.flush()
emit({'id': 'thread/start:2', 'result': {'thread': {'id': %S, 'path': rollout}, 'model': 'gpt-6.2-sol'}})
for raw in sys.stdin:
    msg = json.loads(raw)
    if msg.get('method') == 'turn/start':
        txt = msg['params']['input'][0]['text']
        if txt == 'turn one':
            emit({'method': 'turn/started', 'params': {'turn': {'id': 'u1'}}})
            wlog({'type': 'event_msg', 'payload': {'type': 'task_started', 'turn_id': 'u1'}})
            wlog({'type': 'event_msg', 'payload': {'type': 'user_message', 'message': 'turn one'}})
            wlog({'type': 'response_item', 'payload': {'type': 'message', 'role': 'assistant', 'content': [{'type': 'output_text', 'text': 'finished codex 1'}]}})
            wlog({'type': 'event_msg', 'payload': {'type': 'task_complete', 'turn_id': 'u1'}})
            emit({'method': 'turn/completed', 'params': {'turn': {'id': 'u1', 'status': 'completed'}}})
        else:
            wlog({'type': 'event_msg', 'payload': {'type': 'task_started', 'turn_id': 'u2'}})
            wlog({'type': 'event_msg', 'payload': {'type': 'user_message', 'message': txt}})
" rollout tid)))
          (setq proc (make-process :name "c1-codex-host" :noquery t :connection-type 'pipe
                                   :command (list host "--dir" dir "--socket" sock "--ring"
                                                  "--" "python3" "-u" script)))
          (should (romacs-agent-c1-tests--wait
                   (lambda () (and (file-exists-p sock) (file-exists-p (expand-file-name "host.json" dir))))))
          (setq cli (make-network-process :name "c1-cli" :family 'local :service sock :noquery t :filter #'ignore))
          (process-send-string cli "{\"attach\":{\"from\":0}}\n")
          (should (romacs-agent-c1-tests--wait
                   (lambda () (let ((s (romacs-agent--dir-status dir)))
                                (and s (equal (gethash "state" s) "idle"))))))
          (process-send-string cli (concat (json-serialize (romacs-mcp--object
                                                            "write" (json-serialize
                                                                     (romacs-mcp--object
                                                                      "id" "turn/start:3" "method" "turn/start"
                                                                      "params" (romacs-mcp--object "input" (vector (romacs-mcp--object "type" "text" "text" "turn one"))))))) "\n"))
          (should (romacs-agent-c1-tests--wait
                   (lambda () (let ((s (romacs-agent--dir-status dir)))
                                (and s (> (or (gethash "doneSeq" s) 0) 0) (equal (gethash "state" s) "idle"))))))
          (process-send-string cli (concat (json-serialize (romacs-mcp--object
                                                            "write" (json-serialize
                                                                     (romacs-mcp--object
                                                                      "id" "turn/start:4" "method" "turn/start"
                                                                      "params" (romacs-mcp--object "input" (vector (romacs-mcp--object "type" "text" "text" "turn two"))))))) "\n"))
          (should (romacs-agent-c1-tests--wait
                   (lambda () (and (file-exists-p rollout)
                                   (with-temp-buffer (insert-file-contents rollout)
                                                     (string-search "turn two" (buffer-string)))))))
          (let ((session (romacs-agent-c1-tests--session
                          (list (list :harness 'codex :config-dir cfg :id tid))
                          :id "c1-codex-live" :harness 'codex :provider "codex"
                          :config-dir cfg :harness-session tid :cwd root :dir dir
                          :host-socket sock :state 'running :connection cli)))
            (setq chat (romacs-agent-log-show session))
            (let ((txt (romacs-agent-c1-tests--chat-text chat)))
              (should (string-search "finished codex 1" txt))
              (should (= 1 (romacs-agent-c1-tests--count "turn two" txt))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p cli) (delete-process cli))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-c1-multi-harness-plan-pages-claude-and-codex ()
  "Multi-segment session switching Claude -> Codex pages both segments cleanly."
  (let* ((root (make-temp-file "romacs-c1-multi-" t))
         (claude-cfg (expand-file-name "claude" root))
         (codex-cfg (expand-file-name "codex" root))
         (cwd (expand-file-name "proj" root))
         (cid "01999999-3333-4333-8333-000000000001")
         (tid "01999999-3333-4333-8333-000000000002")
         (slug (replace-regexp-in-string "[^A-Za-z0-9]" "-" (directory-file-name cwd)))
         (claude-log (expand-file-name (format "projects/%s/%s.jsonl" slug cid) claude-cfg))
         (codex-log (expand-file-name (format "sessions/2026/12/04/rollout-2026-%s.jsonl" tid) codex-cfg))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (chat nil))
    (unwind-protect
        (progn
          (make-directory cwd t)
          (make-directory (file-name-directory claude-log) t)
          (with-temp-file claude-log
            (insert (json-serialize (romacs-mcp--object "type" "user" "uuid" "u1" "message" (romacs-mcp--object "content" "claude prompt"))) "\n")
            (insert (json-serialize (romacs-mcp--object "type" "assistant" "uuid" "a1" "parentUuid" "u1"
                                                        "message" (romacs-mcp--object "id" "m1" "content" (vector (romacs-mcp--object "type" "text" "text" "claude reply"))))) "\n"))
          (romacs-agent-c1-tests--write-codex-rollout codex-log '(("t1" "codex prompt" nil nil nil "codex reply")))
          (let* ((session (romacs-agent-c1-tests--session
                           (list (list :harness 'claude :config-dir claude-cfg :id cid)
                                 (list :harness 'codex :config-dir codex-cfg :id tid))
                           :id "c1-multi" :harness 'codex :provider "codex" :config-dir codex-cfg
                           :harness-session tid :cwd cwd :state 'ended))
                 (plan (romacs-agent-history-segment-plan session)))
            (should (= (length plan) 2))
            (should (equal (mapcar (lambda (r) (plist-get r :kind)) plan) '(paged paged)))
            (setq chat (romacs-agent-log-show session))
            (should (string-search "codex reply" (romacs-agent-c1-tests--chat-text chat)))
            (with-current-buffer chat (romacs-agent-log-earlier))
            (let ((txt (romacs-agent-c1-tests--chat-text chat)))
              (should (string-search "claude reply" txt))
              (should (string-search "codex reply" txt))
              (should-not (string-search "log missing" txt)))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (delete-directory root t))))

(provide 'romacs-agent-c1-paged-tests)
;;; romacs-agent-c1-paged-tests.el ends here
