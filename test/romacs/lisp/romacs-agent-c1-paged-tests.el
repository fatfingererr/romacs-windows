;;; romacs-agent-c1-paged-tests.el --- Codex and agy paged adapters and ring mode -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'cl-lib)
(require 'json)
(require 'romacs-agent)
(require 'romacs-agent-claude)
(require 'romacs-agent-codex)
(require 'romacs-agent-agy)
(require 'romacs-agent-history)
(require 'romacs-agent-log)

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

(defun romacs-agent-c1-tests--write-fake-codex-rpc (script counter)
  "Write a fake `codex app-server' Python script at SCRIPT.
Append a line to COUNTER on each spawn."
  (with-temp-file script
    (insert (format "import json, os, sys
with open(%S, 'a') as f:
    f.write('1\\n')
TURNS = {
  'th-a': [
    ('t1', 'first prompt A', 'c1', 'echo hi', 'hi', 'reply A1'),
    ('t2', 'second prompt A', None, None, None, 'reply A2'),
    ('t3', 'third prompt A', None, None, None, 'reply A3'),
  ],
  'th-b': [
    ('tb1', 'prompt B1', None, None, None, 'reply B1'),
  ],
}
def reply(rid, res):
    sys.stdout.write(json.dumps({'jsonrpc': '2.0', 'id': rid, 'result': res}) + '\\n')
    sys.stdout.flush()
for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get('method')
    rid = msg.get('id')
    params = msg.get('params') or {}
    if method == 'initialize':
        reply(rid, {'serverInfo': {'name': 'fake-codex'}})
    elif method == 'thread/turns/list':
        tid = params['threadId']
        turns = list(reversed(TURNS.get(tid, [])))
        cur = int(params.get('cursor') or '0')
        chunk = turns[cur:cur + 2]
        nxt = str(cur + 2) if cur + 2 < len(turns) else None
        reply(rid, {'data': [{'id': t[0]} for t in chunk], 'nextCursor': nxt})
    elif method == 'thread/items/list':
        tid, turn_id = params['threadId'], params['turnId']
        row = next(t for t in TURNS[tid] if t[0] == turn_id)
        items = [{'id': f'u-{turn_id}', 'type': 'userMessage', 'content': [{'type': 'text', 'text': row[1]}]}]
        if row[2]:
            items.append({'id': row[2], 'type': 'commandExecution', 'command': row[3],
                          'aggregatedOutput': row[4], 'exitCode': 0, 'status': 'completed'})
        items.append({'id': f'a-{turn_id}', 'type': 'agentMessage', 'text': row[5]})
        reply(rid, {'data': items, 'nextCursor': None})
" counter))))

(defun romacs-agent-c1-tests--write-fake-agy-rpc (script counter)
  "Write a fake `agy acp --stdio' Python script at SCRIPT.
Append a line to COUNTER on each spawn."
  (with-temp-file script
    (insert (format "import json, sys
with open(%S, 'a') as f:
    f.write('1\\n')
def send(obj):
    sys.stdout.write(json.dumps(obj) + '\\n')
    sys.stdout.flush()
def upd(u):
    send({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'update': u}})
for raw in sys.stdin:
    msg = json.loads(raw)
    method = msg.get('method')
    rid = msg.get('id')
    params = msg.get('params') or {}
    if method == 'initialize':
        send({'jsonrpc': '2.0', 'id': rid, 'result': {'protocolVersion': 1}})
    elif method == 'session/load':
        sid = params['sessionId']
        if sid == 'agy-multi':
            for i in range(1, 9):
                upd({'sessionUpdate': 'user_message_chunk', 'content': {'type': 'text', 'text': f'agy prompt {i}'}})
                if i == 8:
                    upd({'sessionUpdate': 'tool_call', 'toolCallId': 'tc8', 'title': 'bash', 'status': 'in_progress'})
                    upd({'sessionUpdate': 'tool_call_update', 'toolCallId': 'tc8', 'status': 'completed',
                         'content': [{'type': 'content', 'content': {'type': 'text', 'text': 'ok'}}]})
                upd({'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': f'agy reply {i}'}})
            send({'jsonrpc': '2.0', 'id': rid, 'result': {}})
        elif sid == 'agy-live':
            upd({'sessionUpdate': 'user_message_chunk', 'content': {'type': 'text', 'text': 'done prompt 1'}})
            upd({'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': 'done reply 1'}})
            upd({'sessionUpdate': 'user_message_chunk', 'content': {'type': 'text', 'text': 'live prompt 2'}})
            send({'jsonrpc': '2.0', 'id': rid, 'result': {}})
        elif sid == 'agy-other':
            upd({'sessionUpdate': 'user_message_chunk', 'content': {'type': 'text', 'text': 'other prompt'}})
            upd({'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': 'other reply'}})
            send({'jsonrpc': '2.0', 'id': rid, 'result': {}})
        else:
            send({'jsonrpc': '2.0', 'id': rid, 'error': {'code': -32000, 'message': 'not found'}})
" counter))))

(ert-deftest romacs-agent-c1-codex-rollout-pages-without-app-server ()
  "Codex reads its rollout JSONL directly in Rust pages without spawning app-server."
  (let* ((root (make-temp-file "romacs-c1-codex-rollout-" t))
         (cfg (expand-file-name "codex-home" root))
         (tid "01999999-1111-4111-8111-000000000001")
         (rollout (expand-file-name (format "sessions/2026/12/04/rollout-2026-%s.jsonl" tid) cfg))
         (romacs-agent-history-page '(3 262144 4194304))
         (romacs-agent-codex-program "/nonexistent/must-not-spawn-codex")
         (romacs-agent-history--rpc-servers (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (buf nil))
    (unwind-protect
        (progn
          (romacs-agent-c1-tests--write-codex-rollout
           rollout
           '(("u1" "first codex prompt" nil nil nil "first codex reply")
             ("u2" "second codex prompt" "call-2" "ls" "a.txt" "second codex reply")))
          (let ((session (romacs-agent-c1-tests--session
                          (list (list :harness 'codex :config-dir cfg :id tid))
                          :id "c1-codex-1" :harness 'codex :provider "codex"
                          :config-dir cfg :harness-session tid :cwd root
                          :dir (expand-file-name "s" root) :state 'ended)))
            (setq buf (romacs-agent-log-show session))
            (with-current-buffer buf
              (should (eq romacs-agent-log--from 'transcript))
              (should (string-search "second codex reply" (romacs-agent-c1-tests--chat-text buf)))
              (should-not (string-search "first codex reply" (romacs-agent-c1-tests--chat-text buf)))
              (should (= 0 (hash-table-count romacs-agent-history--rpc-servers)))
              (let ((n 0))
                (while (and romacs-agent-log--from (< (cl-incf n) 5))
                  (romacs-agent-log-earlier)))
              (should-not romacs-agent-log--from)
              (should (string-search "first codex reply" (romacs-agent-c1-tests--chat-text buf)))
              (should (= 0 (hash-table-count romacs-agent-history--rpc-servers))))))
      (when (buffer-live-p buf) (kill-buffer buf))
      (romacs-agent-history--rpc-stop)
      (delete-directory root t))))

(ert-deftest romacs-agent-c1-codex-rpc-fallback-reuses-one-server-per-config-dir ()
  "Rollout-less Codex threads lazily spawn one `codex app-server' per configDir and page via cursor."
  (let* ((root (make-temp-file "romacs-c1-codex-rpc-" t))
         (cfg1 (expand-file-name "cfg1" root))
         (cfg2 (expand-file-name "cfg2" root))
         (script (expand-file-name "fake_codex_rpc.py" root))
         (counter (expand-file-name "spawns" root))
         (romacs-agent-codex-program "python3")
         (romacs-agent-codex-arguments (list "-u" script))
         (romacs-agent-history--rpc-servers (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (b1 nil) (b2 nil) (b3 nil))
    (unwind-protect
        (progn
          (make-directory cfg1 t)
          (make-directory cfg2 t)
          (romacs-agent-c1-tests--write-fake-codex-rpc script counter)
          (let ((s1 (romacs-agent-c1-tests--session
                     (list (list :harness 'codex :config-dir cfg1 :id "th-a"))
                     :id "c1-rpc-1" :harness 'codex :provider "codex" :config-dir cfg1
                     :harness-session "th-a" :cwd root :dir (expand-file-name "s1" root) :state 'ended))
                (s2 (romacs-agent-c1-tests--session
                     (list (list :harness 'codex :config-dir cfg1 :id "th-b"))
                     :id "c1-rpc-2" :harness 'codex :provider "codex" :config-dir cfg1
                     :harness-session "th-b" :cwd root :dir (expand-file-name "s2" root) :state 'ended))
                (s3 (romacs-agent-c1-tests--session
                     (list (list :harness 'codex :config-dir cfg2 :id "th-b"))
                     :id "c1-rpc-3" :harness 'codex :provider "codex" :config-dir cfg2
                     :harness-session "th-b" :cwd root :dir (expand-file-name "s3" root) :state 'ended)))
            (setq b1 (romacs-agent-log-show s1))
            (with-current-buffer b1
              (should (eq romacs-agent-log--from 'transcript))
              (let ((txt (romacs-agent-c1-tests--chat-text b1)))
                (should (string-search "reply A2" txt))
                (should (string-search "reply A3" txt))
                (should-not (string-search "reply A1" txt)))
              (let ((n 0))
                (while (and romacs-agent-log--from (< (cl-incf n) 5))
                  (romacs-agent-log-earlier)))
              (should-not romacs-agent-log--from)
              (let ((txt (romacs-agent-c1-tests--chat-text b1)))
                (should (string-search "reply A1" txt))
                (should (< (string-search "reply A1" txt) (string-search "reply A2" txt)))))
            (setq b2 (romacs-agent-log-show s2))
            (should (string-search "reply B1" (romacs-agent-c1-tests--chat-text b2)))
            ;; Same configDir reused the warm server: exactly 1 spawn so far.
            (should (= 1 (length (split-string (with-temp-buffer (insert-file-contents counter) (buffer-string)) "\n" t))))
            ;; Different configDir spawns its own server: 2 total.
            (setq b3 (romacs-agent-log-show s3))
            (should (string-search "reply B1" (romacs-agent-c1-tests--chat-text b3)))
            (should (= 2 (length (split-string (with-temp-buffer (insert-file-contents counter) (buffer-string)) "\n" t))))))
      (dolist (b (list b1 b2 b3)) (when (buffer-live-p b) (kill-buffer b)))
      (romacs-agent-history--rpc-stop)
      (delete-directory root t))))

(ert-deftest romacs-agent-c1-agy-session-load-pages-and-reuses-server ()
  "agy loads history via ACP `session/load', pages tail-first, and reuses one server per configDir."
  (let* ((root (make-temp-file "romacs-c1-agy-rpc-" t))
         (cfg (expand-file-name "gemini" root))
         (script (expand-file-name "fake_agy_rpc.py" root))
         (counter (expand-file-name "spawns" root))
         (romacs-agent-agy-program "python3")
         (romacs-agent-agy-arguments (list "-u" script))
         (romacs-agent-history--rpc-servers (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (b1 nil) (b2 nil))
    (unwind-protect
        (progn
          (make-directory cfg t)
          (romacs-agent-c1-tests--write-fake-agy-rpc script counter)
          (let ((s1 (romacs-agent-c1-tests--session
                     (list (list :harness 'agy :config-dir cfg :id "agy-multi"))
                     :id "c1-agy-1" :harness 'agy :provider "agy" :config-dir cfg
                     :harness-session "agy-multi" :cwd root :dir (expand-file-name "s1" root) :state 'ended))
                (s2 (romacs-agent-c1-tests--session
                     (list (list :harness 'agy :config-dir cfg :id "agy-other"))
                     :id "c1-agy-2" :harness 'agy :provider "agy" :config-dir cfg
                     :harness-session "agy-other" :cwd root :dir (expand-file-name "s2" root) :state 'ended)))
            (setq b1 (romacs-agent-log-show s1))
            (with-current-buffer b1
              (should (eq romacs-agent-log--from 'transcript))
              (let ((txt (romacs-agent-c1-tests--chat-text b1)))
                (should (string-search "agy reply 3" txt))
                (should (string-search "agy reply 8" txt))
                (should-not (string-search "agy reply 1" txt)))
              (let ((n 0))
                (while (and romacs-agent-log--from (< (cl-incf n) 5))
                  (romacs-agent-log-earlier)))
              (should-not romacs-agent-log--from)
              (let ((txt (romacs-agent-c1-tests--chat-text b1)))
                (should (string-search "agy reply 1" txt))
                (should (< (string-search "agy reply 1" txt) (string-search "agy reply 8" txt)))))
            (setq b2 (romacs-agent-log-show s2))
            (should (string-search "other reply" (romacs-agent-c1-tests--chat-text b2)))
            (should (= 1 (length (split-string (with-temp-buffer (insert-file-contents counter) (buffer-string)) "\n" t))))))
      (dolist (b (list b1 b2)) (when (buffer-live-p b) (kill-buffer b)))
      (romacs-agent-history--rpc-stop)
      (delete-directory root t))))

(ert-deftest romacs-agent-c1-codex-and-agy-host-command-use-ring-and-live-join ()
  "Codex and agy launch in `--ring' mode and live chats join history + active ring turn without duplicates."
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
         (romacs-agent-history--rpc-servers (make-hash-table :test #'equal))
         (proc nil) (cli nil) (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (let* ((fresh-codex (romacs-agent--make :id "c1-fresh" :harness 'codex :provider "codex" :config-dir cfg
                                                  :cwd root :dir dir :host-socket sock :seq 3))
                 (agy (romacs-agent--make :id "c1-agy" :harness 'agy :provider "agy" :config-dir cfg
                                          :cwd root :dir dir :host-socket sock :seq 7))
                 (fresh-cmd (romacs-agent--host-command fresh-codex '("codex") nil nil))
                 (agy-cmd (romacs-agent--host-command agy '("agy") nil nil)))
            (should (member "--ring" fresh-cmd))
            (should-not (member "--log" fresh-cmd))
            (should-not (member "--store" fresh-cmd))
            (should (member "--ring" agy-cmd))
            (should-not (member "--log" agy-cmd))
            (should-not (member "--store" agy-cmd)))
          ;; Live Codex --ring host: thread/start binds rollout, turn 1 pruned, turn 2 live in ring.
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
            emit({'method': 'turn/started', 'params': {'turn': {'id': 'u2'}}})
            wlog({'type': 'event_msg', 'payload': {'type': 'task_started', 'turn_id': 'u2'}})
            wlog({'type': 'event_msg', 'payload': {'type': 'user_message', 'message': txt}})
            emit({'method': 'item/agentMessage/delta', 'params': {'itemId': 'm2', 'delta': 'streaming codex 2'}})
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
              (should (string-search "streaming codex 2" txt))
              ;; Turn 2 appears once, never duplicated from the rollout.
              (should (= 1 (let ((n 0) (pos 0))
                             (while (setq pos (string-search "turn two" txt pos))
                               (setq n (1+ n) pos (1+ pos)))
                             n))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p cli) (delete-process cli))
      (when (process-live-p proc) (delete-process proc))
      (romacs-agent-history--rpc-stop)
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-c1-multi-harness-plan-pages-all-three ()
  "A session spanning Claude, Codex rollout, and agy pages all three with zero unpaged placeholders."
  (let* ((root (make-temp-file "romacs-c1-multi-" t))
         (claude-cfg (expand-file-name "claude" root))
         (codex-cfg (expand-file-name "codex" root))
         (agy-cfg (expand-file-name "agy" root))
         (cid "11111111-1111-4111-8111-000000000001")
         (tid "22222222-2222-4222-8222-000000000002")
         (claude-log (expand-file-name (format "projects/p/%s.jsonl" cid) claude-cfg))
         (codex-log (expand-file-name (format "sessions/2026/12/04/rollout-2026-%s.jsonl" tid) codex-cfg))
         (agy-script (expand-file-name "fake_agy.py" root))
         (agy-counter (expand-file-name "agy_spawns" root))
         (romacs-agent-agy-program "python3")
         (romacs-agent-agy-arguments (list "-u" agy-script))
         (romacs-agent-history--rpc-servers (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (buf nil))
    (unwind-protect
        (progn
          (make-directory (file-name-directory claude-log) t)
          (with-temp-file claude-log
            (insert (json-serialize (romacs-mcp--object "type" "user" "uuid" "u1" "message" (romacs-mcp--object "role" "user" "content" "claude prompt"))) "\n")
            (insert (json-serialize (romacs-mcp--object "type" "assistant" "uuid" "a1" "parentUuid" "u1" "message" (romacs-mcp--object "id" "m1" "content" (vector (romacs-mcp--object "type" "text" "text" "claude reply"))))) "\n"))
          (romacs-agent-c1-tests--write-codex-rollout codex-log '(("u1" "codex prompt" nil nil nil "codex reply")))
          (make-directory agy-cfg t)
          (romacs-agent-c1-tests--write-fake-agy-rpc agy-script agy-counter)
          (let ((session (romacs-agent-c1-tests--session
                          (list (list :harness 'claude :config-dir claude-cfg :id cid)
                                (list :harness 'codex :config-dir codex-cfg :id tid)
                                (list :harness 'agy :config-dir agy-cfg :id "agy-other"))
                          :id "c1-multi" :harness 'agy :provider "agy" :config-dir agy-cfg
                          :harness-session "agy-other" :cwd root :dir (expand-file-name "s" root) :state 'ended)))
            (setq buf (romacs-agent-log-show session))
            (with-current-buffer buf
              (let ((n 0))
                (while (and romacs-agent-log--from (< (cl-incf n) 10))
                  (romacs-agent-log-earlier)))
              (should-not romacs-agent-log--from)
              (let ((txt (romacs-agent-c1-tests--chat-text buf)))
                (should-not (string-search "open the journal view" txt))
                (let ((p1 (string-search "claude reply" txt))
                      (p2 (string-search "codex reply" txt))
                      (p3 (string-search "other reply" txt)))
                  (should (and p1 p2 p3 (< p1 p2) (< p2 p3))))))))
      (when (buffer-live-p buf) (kill-buffer buf))
      (romacs-agent-history--rpc-stop)
      (delete-directory root t))))

(ert-deftest romacs-agent-c1-agy-live-ring-joins-session-load-without-duplicates ()
  "Live agy `--ring' joins `session/load' history with active ring turn without duplicating the in-progress prompt."
  (skip-unless (romacs-agent-c1-tests--host))
  (let* ((host (romacs-agent-c1-tests--host))
         (root (make-temp-file "romacs-c1-agy-live-" t))
         (run (make-temp-file "c1a-" t))
         (cfg (expand-file-name "gemini" root))
         (dir (expand-file-name "s-agy" root))
         (sock (expand-file-name "agy.sock" run))
         (hist-script (expand-file-name "fake_agy_hist.py" root))
         (hist-counter (expand-file-name "spawns" root))
         (live-script (expand-file-name "fake_agy_live.py" root))
         (romacs-agent-agy-program "python3")
         (romacs-agent-agy-arguments (list "-u" hist-script))
         (romacs-agent-history--rpc-servers (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (proc nil) (cli nil) (chat nil))
    (unwind-protect
        (progn
          (make-directory cfg t)
          (make-directory dir t)
          (romacs-agent-c1-tests--write-fake-agy-rpc hist-script hist-counter)
          (with-temp-file live-script
            (insert "import json, sys
def emit(obj):
    sys.stdout.write(json.dumps(obj) + '\\n')
    sys.stdout.flush()
emit({'jsonrpc': '2.0', 'id': 'session/new:2', 'result': {'sessionId': 'agy-live'}})
for raw in sys.stdin:
    msg = json.loads(raw)
    if msg.get('method') == 'session/prompt':
        rid = msg['id']
        txt = msg['params']['prompt'][0]['text']
        if txt == 'done prompt 1':
            emit({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'update': {'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': 'done reply 1'}}}})
            emit({'jsonrpc': '2.0', 'id': rid, 'result': {'stopReason': 'end_turn'}})
        else:
            emit({'jsonrpc': '2.0', 'method': 'session/update', 'params': {'update': {'sessionUpdate': 'agent_message_chunk', 'content': {'type': 'text', 'text': 'live streaming 2'}}}})
"))
          (setq proc (make-process :name "c1-agy-host" :noquery t :connection-type 'pipe
                                   :command (list host "--dir" dir "--socket" sock "--ring"
                                                  "--" "python3" "-u" live-script)))
          (should (romacs-agent-c1-tests--wait
                   (lambda () (and (file-exists-p sock) (file-exists-p (expand-file-name "host.json" dir))))))
          (setq cli (make-network-process :name "c1-agy-cli" :family 'local :service sock :noquery t :filter #'ignore))
          (process-send-string cli "{\"attach\":{\"from\":0}}\n")
          (should (romacs-agent-c1-tests--wait
                   (lambda () (let ((s (romacs-agent--dir-status dir)))
                                (and s (equal (gethash "state" s) "idle"))))))
          (process-send-string cli (concat (json-serialize (romacs-mcp--object
                                                            "write" (json-serialize
                                                                     (romacs-mcp--object
                                                                      "jsonrpc" "2.0" "id" "session/prompt:3" "method" "session/prompt"
                                                                      "params" (romacs-mcp--object "sessionId" "agy-live"
                                                                                                   "prompt" (vector (romacs-mcp--object "type" "text" "text" "done prompt 1"))))))) "\n"))
          (should (romacs-agent-c1-tests--wait
                   (lambda () (let ((s (romacs-agent--dir-status dir)))
                                (and s (> (or (gethash "doneSeq" s) 0) 0) (equal (gethash "state" s) "idle"))))))
          (process-send-string cli (concat (json-serialize (romacs-mcp--object
                                                            "write" (json-serialize
                                                                     (romacs-mcp--object
                                                                      "jsonrpc" "2.0" "id" "session/prompt:4" "method" "session/prompt"
                                                                      "params" (romacs-mcp--object "sessionId" "agy-live"
                                                                                                   "prompt" (vector (romacs-mcp--object "type" "text" "text" "live prompt 2"))))))) "\n"))
          (should (romacs-agent-c1-tests--wait
                   (lambda () (let ((s (romacs-agent--dir-status dir)))
                                (and s (equal (gethash "state" s) "running")
                                     (>= (or (gethash "seq" s) 0) 5))))))
          (let ((session (romacs-agent-c1-tests--session
                          (list (list :harness 'agy :config-dir cfg :id "agy-live"))
                          :id "c1-agy-live" :harness 'agy :provider "agy"
                          :config-dir cfg :harness-session "agy-live" :cwd root :dir dir
                          :host-socket sock :state 'running :connection cli)))
            (setq chat (romacs-agent-log-show session))
            (let ((txt (romacs-agent-c1-tests--chat-text chat)))
              (should (string-search "done reply 1" txt))
              (should (string-search "live streaming 2" txt))
              ;; Both prompts appear exactly once (in-progress prompt not duplicated).
              (dolist (needle '("done prompt 1" "live prompt 2"))
                (should (= 1 (let ((n 0) (pos 0))
                               (while (setq pos (string-search needle txt pos))
                                 (setq n (1+ n) pos (1+ pos)))
                               n)))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p cli) (delete-process cli))
      (when (process-live-p proc) (delete-process proc))
      (romacs-agent-history--rpc-stop)
      (delete-directory root t)
      (delete-directory run t))))

(provide 'romacs-agent-c1-paged-tests)
;;; romacs-agent-c1-paged-tests.el ends here
