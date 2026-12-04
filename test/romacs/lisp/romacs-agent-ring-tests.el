;;; romacs-agent-ring-tests.el --- Live ring host, whole-turn join, and interleaving -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; End-to-end ERT tests for memory-only whole-turn ring hosts
;; (`romacs-agent-host --ring'), exact logEnd boundary joins, drop-on-evidence,
;; unified open/reattach/gap refill preserving draft and window position,
;; per-segment mixed history, and seeded interleaving invariants.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'json)
(require 'romacs-agent)
(require 'romacs-agent-kept)
(require 'romacs-agent-fold)
(require 'romacs-agent-log)
(require 'romacs-agent-history)
(require 'romacs-agent-board)
(require 'romacs-agent-store)
(require 'romacs-agent-events)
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
  "Spawn HOST for DIR on SOCK with EXTRA flags and harness ARGV."
  (apply #'start-process "romacs-ring-test-host" nil host
         (append (list "--dir" dir "--socket" sock
                       "--note" "{\"type\":\"run\",\"harness\":\"claude\",\"provider\":\"claude\"}")
                 extra (cons "--" argv))))

(defun romacs-agent-ring-tests--count (needle text)
  "Count non-overlapping occurrences of NEEDLE in TEXT."
  (let ((pos 0) (n 0) (step (max 1 (length needle))))
    (while (setq pos (string-search needle text pos))
      (setq n (1+ n) pos (+ pos step)))
    n))

(defun romacs-agent-ring-tests--assert-once-in-order (text tokens)
  "Assert every token in TOKENS appears exactly once in TEXT, in strict order."
  (let ((prev -1))
    (dolist (tok tokens)
      (let ((count (romacs-agent-ring-tests--count tok text))
            (pos (string-search tok text)))
        (unless (= count 1)
          (ert-fail (list 'count-mismatch :token tok :count count :text text)))
        (unless (and pos (> pos prev))
          (ert-fail (list 'order-mismatch :token tok :pos pos :prev prev :text text)))
        (setq prev pos)))))

(defconst romacs-agent-ring-tests--control-script
  "import json, select, sys
from pathlib import Path

log, control, native = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
past, pending, current = 'prior-a', {}, None

def emit(out):
    print(json.dumps(out, separators=(',', ':')), flush=True)

def assistant(msg, blocks, parent, uuid_suffix='-uuid'):
    return {'type': 'assistant', 'uuid': msg + uuid_suffix, 'parentUuid': parent,
            'message': {'id': msg, 'role': 'assistant', 'content': blocks}}

def append_lines(records):
    global past
    log.parent.mkdir(parents=True, exist_ok=True)
    with log.open('a', encoding='utf-8') as f:
        for rec in records:
            print(json.dumps(rec, separators=(',', ':')), file=f)
    for rec in records:
        if rec.get('uuid'):
            past = rec['uuid']

def delta(text):
    emit({'type': 'stream_event', 'event': {'type': 'content_block_delta', 'index': 0,
          'delta': {'type': 'text_delta', 'text': text}}})

def command(action):
    if action == 'result':
        emit({'type': 'result', 'subtype': 'success', 'is_error': False, 'result': 'ok'})
    elif action.startswith('flush-'):
        append_lines(pending[action.removeprefix('flush-')])
    elif action == 'ask':
        emit({'type': 'control_request', 'request_id': 'pending-question',
              'request': {'subtype': 'can_use_tool', 'tool_name': 'Bash',
                          'input': {'command': 'echo fixture'}}})
    elif action == 'overflow-before-log':
        delta(' ' + 'x' * 10000 + ' missed-wire-tail')
    elif action == 'gap-log-late':
        ans = assistant('m-live-gap', [{'type': 'text', 'text': 'seen-prefix until recovered-late'}], current)
        append_lines([pending['gap'][0], ans])
    elif action == 'overflow':
        ans = assistant('m-live-gap', [{'type': 'text', 'text': 'seen-prefix until recovered-suffix'}], current)
        append_lines([pending['gap'][0], ans])
        delta(' ' + 'x' * 10000 + ' missed-wire-tail')
    elif action == 'overflow-multiblock':
        ans = assistant('m-live-gap',
                        [{'type': 'text', 'text': 'durable-first-block'},
                         {'type': 'text', 'text': 'durable-second-block'}], current)
        append_lines([pending['gap'][0], ans])
        delta(' ' + 'x' * 10000 + ' missed-wire-tail')
    elif action == 'log-prefix':
        ans = assistant('m-durable', [{'type': 'text', 'text': 'prefix only'}], current)
        append_lines([pending['durable'][0], ans])
    elif action == 'ring-fuller':
        ans = assistant('m-durable', [{'type': 'text', 'text': 'prefix only then actual suffix arrived'}], current)
        emit(ans)
    elif action == 'finish-detached':
        ans = assistant('m-detached-finish', [{'type': 'text', 'text': 'reply-detached-finish'}], current)
        pending['detached-finish'] = [pending['detached-finish'][0], ans]
        emit(ans)
        emit({'type': 'result', 'subtype': 'success', 'is_error': False, 'result': 'ok'})
    elif action == 'exit':
        raise SystemExit(9)
    (control / (action + '.done')).touch()

def prompt(obj):
    global current
    text = obj['message']['content']
    current = obj['uuid']
    user = {**obj, 'parentUuid': past, 'timestamp': '2026-12-01T00:00:00Z', 'sessionId': native}
    if text == 'gap':
        emit({'type': 'stream_event', 'event': {'type': 'message_start', 'message': {'id': 'm-live-gap'}}})
        delta('seen-prefix')
        pending[text] = [user]
        return
    if text == 'durable':
        pending[text] = [user]
        (control / 'durable-prompt.done').touch()
        return
    if text == 'detached-finish':
        pending[text] = [user]
        return
    if text == 'thinking':
        t_rec = assistant('m-thinking', [{'type': 'thinking', 'thinking': 'review distinct thought'}], current, '-t')
        a_rec = assistant('m-thinking', [{'type': 'text', 'text': 'reply-thinking'}], t_rec['uuid'], '-a')
        pending[text] = [user, t_rec, a_rec]
        emit(t_rec)
        emit(a_rec)
        return
    reply_text = 'reply-' + text
    if text.startswith('medium'):
        reply_text += ' ' + ('m' * 1300)
    reply = assistant('m-' + text, [{'type': 'text', 'text': reply_text}], current)
    pending[text] = [user, reply]
    if text == 'race':
        append_lines([user, reply])
        (control / 'race-prompt.done').touch()
    emit(reply)

emit({'type': 'system', 'subtype': 'init', 'session_id': native, 'model': 'claude-test'})
while True:
    for marker in sorted(control.glob('*.go')):
        marker.unlink()
        command(marker.stem)
    if select.select([sys.stdin], [], [], 0.02)[0]:
        line = sys.stdin.readline()
        if not line:
            break
        obj = json.loads(line)
        if obj.get('type') == 'user':
            prompt(obj)
"
  "Controllable mock Claude harness for live-ring regression tests.")

(defun romacs-agent-ring-tests--send-prompt (session text &optional uuid)
  "Write a Claude user prompt TEXT (with optional UUID) to SESSION's host."
  (process-send-string
   (romacs-agent-connection session)
   (concat (json-serialize
            (romacs-mcp--object "write"
                                (json-serialize
                                 (romacs-mcp--object "type" "user" "uuid" (or uuid (concat "u-" text))
                                                     "message" (romacs-mcp--object "role" "user" "content" text)))))
           "\n")))

(defun romacs-agent-ring-tests--action (control action)
  "Trigger ACTION in CONTROL directory and wait for its completion marker."
  (let ((done (expand-file-name (concat action ".done") control)))
    (when (file-exists-p done) (delete-file done))
    (write-region "" nil (expand-file-name (concat action ".go") control) nil 'silent)
    (romacs-agent-ring-tests--wait (lambda () (file-exists-p done)) 5 action)))

(defun romacs-agent-ring-tests--snap-has (session marker)
  "Whether SESSION's ring snapshot records contain MARKER."
  (cl-some (lambda (rec) (string-search marker (json-serialize rec)))
           (plist-get (romacs-agent--fetch-ring session) :records)))

(defun romacs-agent-ring-tests--drop (session)
  "Disconnect SESSION's attachment without scheduling an automatic reconnect."
  (cl-letf (((symbol-function 'romacs-agent--reattach-later) #'ignore))
    (let ((p (romacs-agent-connection session)))
      (when (process-live-p p) (delete-process p))
      (romacs-agent-ring-tests--wait
       (lambda () (not (process-live-p (romacs-agent-connection session)))) 5 "disconnect"))))

(defun romacs-agent-ring-tests--chat-text (buffer)
  "Return the transcript body of chat BUFFER."
  (with-current-buffer buffer
    (buffer-substring-no-properties (point-min) romacs-agent-log--end)))

(defun romacs-agent-ring-tests--board-open (id)
  "Open session ID through the board's normal path."
  (save-window-excursion
    (romacs-agent-board--open-row (list :kind 'thread :summary (romacs-agent-summary--make :id id)))))

(defun romacs-agent-ring-tests--with-live (cap fn)
  "Run FN with a live ring host (optional CAP) and controllable mock harness."
  (unless (romacs-agent-ring-tests--host) (ert-skip "no ring host"))
  (let* ((host (romacs-agent-ring-tests--host))
         (root (make-temp-file "romacs-ring-reg-" t))
         (run (romacs-test-socket-directory "rreg"))
         (cfg (expand-file-name "claude-cfg" root))
         (control (expand-file-name "control" root))
         (script (expand-file-name "harness.py" root))
         (id "a6171100-1111-4111-8111-111111111111")
         (native "a6172200-1111-4111-8111-111111111111")
         (log (expand-file-name (concat "projects/-test/" native ".jsonl") cfg))
         (process-environment (append (list (concat "HOME=" root)
                                            (concat "XDG_STATE_HOME=" root "/state")
                                            (concat "XDG_RUNTIME_DIR=" run))
                                      process-environment))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (romacs-agent-approval-policy 'ask)
         (romacs-agent-events-store nil)
         (romacs-agent-writer-queued nil)
         (romacs-agent-store--db nil)
         (romacs-agent-approval-policy 'ask)
         (romacs-agent-board-source romacs-agent-log-local)
         (dir (expand-file-name id (romacs-agent--state-root)))
         (sock (romacs-agent--host-socket id))
         (proc nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (make-directory control)
          (make-directory (file-name-directory sock) t)
          (romacs-agent-ring-tests--write-harness script (concat "#!/usr/bin/env python3\n"
                                                                 romacs-agent-ring-tests--control-script))
          (romacs-agent-ring-tests--write-claude-log log '(("prior" "known prior prompt" "m-prior" "known prior reply")))
          (romacs-agent--write-json
           (expand-file-name "manifest.json" dir)
           (romacs-mcp--object "id" id "harness" "claude" "provider" "claude" "cwd" root
                               "configDir" cfg "title" "ring reg" "titleAuto" :false
                               "harnessSession" native
                               "segments" (vector (romacs-mcp--object "harness" "claude" "configDir" cfg "id" native))
                               "argv" [] "options" (romacs-mcp--object)))
          (setq proc (romacs-agent-ring-tests--start-host
                      host dir sock
                      (append (list "--ring" "--log" log) (when cap (list "--ring-cap" (number-to-string cap))))
                      (list "python3" script log control native)))
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p sock)) 5 "socket")
          (let ((session (romacs-agent--load dir)))
            (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "attach")
            (funcall fn (list :id id :native native :dir dir :cfg cfg :log log
                              :control control :proc proc :session session :root root))))
      (maphash (lambda (_ b) (when (buffer-live-p b) (kill-buffer b))) romacs-agent-log--chats)
      (when-let* ((s (romacs-agent-loaded id)) (p (romacs-agent-connection s)))
        (when (process-live-p p) (delete-process p)))
      (when (process-live-p proc) (delete-process proc))
      (when (cdr romacs-agent-store--db) (ignore-errors (sqlite-close (cdr romacs-agent-store--db))))
      (delete-directory root t)
      (delete-directory run t))))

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
                                          :host-socket (expand-file-name "x.sock" root)))
               (romacs-agent-events-store t)
               (romacs-agent-events--imported (let ((ht (make-hash-table :test #'equal)))
                                                (puthash (romacs-agent-id claude) t ht)
                                                (puthash (romacs-agent-id codex) t ht)
                                                ht))
               (claude-cmd (romacs-agent--host-command claude '("claude") nil nil))
               (codex-cmd (romacs-agent--host-command codex '("codex") nil nil)))
          (should (member "--ring" claude-cmd))
          (should (member "--log" claude-cmd))
          (should (equal (cadr (member "--seq-floor" claude-cmd)) "42"))
          (should-not (member "--store" claude-cmd))
          (should-not (member "--ring" codex-cmd))
          (should (member "--store" codex-cmd)))
      (delete-directory root t))))

(ert-deftest romacs-agent-ring-chat-joins-log-and-live-stream-without-duplicates ()
  "Opening a live ring chat bounds log strictly before the active turn and streams live."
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
                   "log_path = sys.argv[1]\n"
                   "print(json.dumps({'type':'system','subtype':'init','session_id':'" native "'}), flush=True)\n"
                   "for line in sys.stdin:\n"
                   "    obj = json.loads(line)\n"
                   "    if obj.get('type') != 'user':\n"
                   "        continue\n"
                   "    content = obj.get('message', {}).get('content', '')\n"
                   "    if content == 'finish':\n"
                   "        print(json.dumps({'type':'stream_event','event':{'type':'content_block_delta','index':0,'delta':{'type':'text_delta','text':' tail-chunk'}}}), flush=True)\n"
                   "        print(json.dumps({'type':'assistant','uuid':'a-4','message':{'id':'m-live','role':'assistant','content':[{'type':'text','text':'live-head tail-chunk'}]}}), flush=True)\n"
                   "        print(json.dumps({'type':'result','subtype':'success','is_error':False,'result':'done'}), flush=True)\n"
                   "        break\n"
                   "    # Write u-live to log too so exact boundary cuts strictly before u-live.\n"
                   "    with open(log_path, 'a') as f:\n"
                   "        f.write(json.dumps({'type':'user','uuid':'u-live','parentUuid':'u-2-a','sessionId':'" native "','cwd':'/tmp/proj','timestamp':'2026-12-01T00:00:02Z','message':{'role':'user','content':'live prompt'}}) + '\\n')\n"
                   "    print(json.dumps({'type':'stream_event','event':{'type':'message_start','message':{'id':'m-live'}}}), flush=True)\n"
                   "    print(json.dumps({'type':'stream_event','event':{'type':'content_block_delta','index':0,'delta':{'type':'text_delta','text':'live-head'}}}), flush=True)\n"))
          (setq proc (romacs-agent-ring-tests--start-host
                      host dir sock (list "--ring" "--log" log) (list "python3" script log)))
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p sock)) 5 "socket")
          (let ((session (romacs-agent--load dir)))
            (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "attach")
            (should-not (file-exists-p (expand-file-name "journal.jsonl" dir)))
            (should (file-exists-p (expand-file-name "status.json" dir)))
            (romacs-agent-ring-tests--send-prompt session "live prompt" "u-live")
            (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "live-head")) 5 "ring")
            (setq chat (romacs-agent-show session '(display-buffer-same-window)))
            (romacs-agent-ring-tests--assert-once-in-order
             (romacs-agent-ring-tests--chat-text chat)
             '("old answer one" "old answer two" "live prompt" "live-head"))
            (romacs-agent-ring-tests--send-prompt session "finish" "u-finish")
            (romacs-agent-ring-tests--wait
             (lambda () (string-search "tail-chunk" (romacs-agent-ring-tests--chat-text chat))) 5 "tail")
            (romacs-agent-ring-tests--assert-once-in-order
             (romacs-agent-ring-tests--chat-text chat)
             '("old answer one" "old answer two" "live prompt" "live-head" "tail-chunk"))
            (should-not (file-exists-p (expand-file-name "journal.jsonl" dir)))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-ring-overflow-rereads-turn-log-to-eof ()
  "On ring overflow, opening a chat reads log to EOF and keeps open asks."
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
            (process-send-string
             (romacs-agent-connection session)
             (concat (json-serialize (romacs-mcp--object "write" (json-serialize (romacs-mcp--object "type" "user")))) "\n"))
            (romacs-agent-ring-tests--wait
             (lambda () (with-temp-buffer (insert-file-contents log)
                                          (string-search "recovered-from-log-after-gap" (buffer-string))))
             5 "log append")
            (should-not (eq (gethash "gap" (plist-get (romacs-agent--fetch-ring session) :meta)) t))
            (process-send-string
             (romacs-agent-connection session)
             (concat (json-serialize (romacs-mcp--object "write" (json-serialize (romacs-mcp--object "type" "overflow")))) "\n"))
            (romacs-agent-ring-tests--wait
             (lambda ()
               (when-let* ((snap (romacs-agent--fetch-ring session)))
                 (and (eq (gethash "gap" (plist-get snap :meta)) t)
                      (cl-some (lambda (r) (let ((out (gethash "out" r)))
                                             (and (hash-table-p out) (equal (gethash "request_id" out) "ask-gap"))))
                               (plist-get snap :records)))))
             5 "ring gap")
            (setq chat (romacs-agent-show session '(display-buffer-same-window)))
            (romacs-agent-ring-tests--assert-once-in-order
             (romacs-agent-ring-tests--chat-text chat)
             '("prior reply" "recovered-from-log-after-gap" "ls"))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-ring-late-flushed-turn-stays-visible-at-both-joins ()
  "LR-01: A completed turn flushed late stays visible while idle and during the next turn."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let ((session (plist-get ctx :session))
           (control (plist-get ctx :control))
           (id (plist-get ctx :id)))
       (romacs-agent-ring-tests--send-prompt session "first")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-first")) 5 "reply-first")
       (romacs-agent-ring-tests--action control "result")
       (romacs-agent-ring-tests--wait
        (lambda () (equal (gethash "state" (plist-get (romacs-agent--fetch-ring session) :meta)) "idle")) 5 "idle")
       (let ((idle (romacs-agent-ring-tests--board-open id)))
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text idle) '("known prior reply" "reply-first"))
         (kill-buffer idle))
       (romacs-agent-ring-tests--send-prompt session "second")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-second")) 5 "reply-second")
       (romacs-agent-ring-tests--action control "flush-first")
       (let ((active (romacs-agent-ring-tests--board-open id)))
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text active)
          '("known prior reply" "reply-first" "reply-second")))))))

(ert-deftest romacs-agent-ring-thinking-block-drawn-once-across-join ()
  "LR-01a: Completed thinking + text message with shared msg_id draws once."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let ((session (plist-get ctx :session))
           (control (plist-get ctx :control))
           (id (plist-get ctx :id)))
       (romacs-agent-ring-tests--send-prompt session "thinking")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "review distinct thought")) 5 "thought")
       ;; Check before flush (ring only) and after flush + result (log only).
       (let ((mid (romacs-agent-ring-tests--board-open id)))
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text mid) '("known prior reply" "review distinct thought" "reply-thinking"))
         (kill-buffer mid))
       (romacs-agent-ring-tests--action control "flush-thinking")
       (romacs-agent-ring-tests--action control "result")
       (romacs-agent-ring-tests--wait
        (lambda () (equal (gethash "state" (plist-get (romacs-agent--fetch-ring session) :meta)) "idle")) 5 "idle")
       (let ((after (romacs-agent-ring-tests--board-open id)))
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text after)
          '("known prior reply" "review distinct thought" "reply-thinking")))))))

(ert-deftest romacs-agent-ring-log-prefix-does-not-hide-fuller-ring-message ()
  "LR-01a: Exact turn boundary cuts before the active turn so a log prefix never hides fuller ring text."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let ((session (plist-get ctx :session))
           (control (plist-get ctx :control))
           (id (plist-get ctx :id)))
       (romacs-agent-ring-tests--send-prompt session "durable")
       (romacs-agent-ring-tests--wait (lambda () (file-exists-p (expand-file-name "durable-prompt.done" control))) 5 "prompt")
       (romacs-agent-ring-tests--action control "log-prefix")
       (romacs-agent-ring-tests--action control "ring-fuller")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "actual suffix arrived")) 5 "fuller")
       (let ((chat (romacs-agent-ring-tests--board-open id)))
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text chat)
          '("known prior reply" "prefix only then actual suffix arrived")))))))

(ert-deftest romacs-agent-ring-reattach-shows-detached-completed-turn-and-keeps-draft ()
  "LR-01b: Reattach refills an open chat with a detached unflushed turn and keeps draft and scroll."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let ((session (plist-get ctx :session))
           (control (plist-get ctx :control))
           (id (plist-get ctx :id)))
       (let ((chat (romacs-agent-ring-tests--board-open id))
             (win (selected-window))
             saved-pos)
         (set-window-buffer win chat)
         (with-current-buffer chat
           (romacs-agent-log--edit-draft (lambda () (goto-char (point-max)) (insert "keep-this-draft")))
           (goto-char (point-min))
           (should (search-forward "known prior reply" nil t))
           (setq saved-pos (match-beginning 0))
           (set-window-point win saved-pos))
         (romacs-agent-ring-tests--send-prompt session "detached-finish")
         (romacs-agent-ring-tests--wait
          (lambda ()
            (when-let* ((snap (romacs-agent--fetch-ring session)))
              (and (cl-some (lambda (r) (hash-table-p (gethash "in" r))) (plist-get snap :records))
                   (>= (romacs-agent-seq session) (gethash "seq" (plist-get snap :meta))))))
          5 "prompt recorded")
         (romacs-agent-ring-tests--drop session)
         (romacs-agent-ring-tests--action control "finish-detached")
         (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-detached-finish")) 5 "retained")
         (romacs-agent--connect session 0 t)
         (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "reconnect")
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text chat)
          '("known prior reply" "❯ detached-finish" "reply-detached-finish"))
         (with-current-buffer chat
           (should (equal (romacs-agent-log--draft-raw) "keep-this-draft"))
           (should (<= (abs (- (window-point win) saved-pos)) 2))))))))

(ert-deftest romacs-agent-ring-gap-refill-keeps-multiblock-and-draft ()
  "LR-02: Gap refill replaces a partial stream with durable multi-block log text and keeps draft."
  (romacs-agent-ring-tests--with-live
   4096
   (lambda (ctx)
     (let ((session (plist-get ctx :session))
           (control (plist-get ctx :control))
           (id (plist-get ctx :id)))
       (romacs-agent-ring-tests--send-prompt session "gap")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "seen-prefix")) 5 "prefix")
       (let ((chat (romacs-agent-ring-tests--board-open id)))
         (with-current-buffer chat
           (romacs-agent-log--edit-draft (lambda () (goto-char (point-max)) (insert "draft-across-gap"))))
         (should (string-search "seen-prefix" (romacs-agent-ring-tests--chat-text chat)))
         (romacs-agent-ring-tests--drop session)
         (romacs-agent-ring-tests--action control "overflow-multiblock")
         (romacs-agent-ring-tests--wait
          (lambda () (eq (gethash "gap" (plist-get (romacs-agent--fetch-ring session) :meta)) t)) 5 "gap")
         (romacs-agent--connect session 0 t)
         (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "reattach")
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text chat)
          '("known prior reply" "durable-first-block" "durable-second-block"))
         (should-not (string-search "seen-prefix" (romacs-agent-ring-tests--chat-text chat)))
         (with-current-buffer chat
           (should (equal (romacs-agent-log--draft-raw) "draft-across-gap"))))))))

(ert-deftest romacs-agent-ring-cross-run-paging-and-missing-log-open-journal ()
  "LR-04: Paging across 3 paged runs keeps oldest segments; missing logs and unpaged rows open journal."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let* ((session (plist-get ctx :session))
            (dir (plist-get ctx :dir))
            (cfg (plist-get ctx :cfg))
            (id (plist-get ctx :id))
            (native (plist-get ctx :native))
            (log-dir (file-name-directory (plist-get ctx :log)))
            (older "a6173300-1111-4111-8111-111111111111")
            (oldest "a6174400-1111-4111-8111-111111111111")
            (romacs-agent-history-page '(1 500 1))
            (segments (list (list :harness 'claude :config-dir cfg :id "missing-old-claude")
                            (list :harness 'claude :config-dir cfg :id oldest)
                            (list :harness 'agy :config-dir cfg :id "older-agy")
                            (list :harness 'claude :config-dir cfg :id older)
                            (list :harness 'codex :config-dir cfg :id "later-codex")
                            (list :harness 'claude :config-dir cfg :id native))))
       (romacs-agent-ring-tests--write-claude-log
        (expand-file-name (concat older ".jsonl") log-dir)
        (cl-loop for i from 1 to 4 collect (list (format "u-old-%d" i) "middle prompt"
                                                 (format "m-old-%d" i) (format "middle reply %d" i))))
       (romacs-agent-ring-tests--write-claude-log
        (expand-file-name (concat oldest ".jsonl") log-dir)
        '(("u-oldest" "oldest prompt" "m-oldest" "oldest-run reply")))
       (let ((m (romacs-agent--manifest-of session)))
         (puthash "segments" (romacs-agent--segments-object segments) m)
         (romacs-agent--write-json (expand-file-name "manifest.json" dir) m))
       (romacs-agent--set-segments session segments)
       (let ((chat (romacs-agent-ring-tests--board-open id)))
         (with-current-buffer chat
           (let ((n 0))
             (while (and romacs-agent-log--from (< (cl-incf n) 30))
               (romacs-agent-log-earlier)))
           (should-not romacs-agent-log--from)
           (romacs-agent-ring-tests--assert-once-in-order
            (romacs-agent-ring-tests--chat-text chat)
            '("earlier Claude log missing: open the journal view"
              "oldest-run reply" "on Agy: open the journal view"
              "middle reply 1" "middle reply 4"
              "on Codex: open the journal view" "known prior reply"))
           ;; RET on the journal placeholder opens the journal view cleanly.
           (goto-char (point-min))
           (should (search-forward "on Codex: open the journal view" nil t))
           (backward-char 4)
           (let ((jbuf (save-window-excursion (romacs-agent-log-open))))
             (should (buffer-live-p jbuf))
             (kill-buffer jbuf))))))))

(ert-deftest romacs-agent-ring-quiet-watcher-wakes-on-unattached-ring-ask ()
  "LR-06 (quiet watcher): An unloaded quiet ring session wakes when status.json reports an ask."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let ((romacs-agent-events-store t)
           (romacs-agent-events--imported (make-hash-table :test #'equal))
           (romacs-agent--quiet (make-hash-table :test #'equal))
           (romacs-agent--quiet-timer nil)
           (session (plist-get ctx :session))
           (dir (plist-get ctx :dir))
           (id (plist-get ctx :id)))
       (unwind-protect
           (let ((db (romacs-agent-events--db)))
             (sqlite-execute db "insert into imported values (?, 1.0)" (list id))
             (setf (romacs-agent-state session) 'idle)
             (romacs-agent-store-put session)
             (should (integerp (romacs-agent-store-quiet-p dir)))
             (romacs-agent-ring-tests--drop session)
             (remhash id romacs-agent--sessions)
             (should (romacs-agent--unloaded-p dir))
             (should (gethash id romacs-agent--quiet))
             (romacs-agent-ring-tests--action (plist-get ctx :control) "ask")
             (romacs-agent-ring-tests--wait
              (lambda () (romacs-agent-ring-tests--snap-has session "pending-question")) 5 "ask in ring")
             (romacs-agent--quiet-tick)
             (let ((loaded (romacs-agent-loaded id)))
               (should loaded)
               (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up loaded)) 5 "reattach")
               (should (gethash "pending-question" (romacs-agent-approvals loaded)))))
         (romacs-agent--quiet-stop))))))

(ert-deftest romacs-agent-ring-warm-desktop-restore-fills-from-live-ring-not-row ()
  "LR-06 (warm view): Desktop restore fills from log pages plus live ring, never a SQLite row."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let ((session (plist-get ctx :session))
           (id (plist-get ctx :id)))
       (romacs-agent-ring-tests--send-prompt session "first")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-first")) 5 "wire reply")
       (should (romacs-agent-store--made))
       (romacs-agent-store-put session)
       (should (romacs-agent-store-row-session id))
       (romacs-agent-ring-tests--drop session)
       (remhash id romacs-agent--sessions)
       (let* ((draft "unsent fixture draft")
              (chat (romacs-agent-log-desktop-restore nil nil (list :session id :draft draft))))
         (should (bufferp chat))
         (with-current-buffer chat (romacs-agent-log--ensure-filled))
         (should (string-search "reply-first" (romacs-agent-ring-tests--chat-text chat)))
         (should (with-current-buffer chat (string-search draft (buffer-string)))))))))

(ert-deftest romacs-agent-ring-cold-attach-and-exit-preserve-resume ()
  "LR-07: Cold-attaching to an idle ring host preserves --resume after exit via the non-empty log."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let ((session (plist-get ctx :session))
           (dir (plist-get ctx :dir))
           (id (plist-get ctx :id))
           (control (plist-get ctx :control)))
       (romacs-agent-ring-tests--send-prompt session "first")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-first")) 5 "reply")
       (romacs-agent-ring-tests--action control "flush-first")
       (romacs-agent-ring-tests--action control "result")
       (romacs-agent-ring-tests--wait
        (lambda () (equal (gethash "state" (plist-get (romacs-agent--fetch-ring session) :meta)) "idle")) 5 "idle")
       (romacs-agent-ring-tests--drop session)
       (remhash id romacs-agent--sessions)
       (setq session (romacs-agent--load dir))
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "cold attach")
       (write-region "" nil (expand-file-name "exit.go" control) nil 'silent)
       (romacs-agent-ring-tests--wait (lambda () (not (process-live-p (plist-get ctx :proc)))) 5 "exited")
       (romacs-agent-ring-tests--wait (lambda () (not (process-live-p (romacs-agent-connection session)))) 5 "closed")
       (let ((argv nil))
         (cl-letf (((symbol-function 'romacs-agent--check-resume) #'ignore)
                   ((symbol-function 'romacs-agent--launch) (lambda (_ args &rest _) (setq argv args)))
                   ((symbol-function 'romacs-agent--attach) #'ignore))
           (romacs-agent-resume session))
         (should (member "--resume" argv)))))))

(ert-deftest romacs-agent-ring-sigkill-marks-unreachable-session-ended ()
  "SIGKILL: Reloading a ring session whose socket refuses and pid is gone marks it ended."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let* ((session (plist-get ctx :session))
            (dir (plist-get ctx :dir))
            (id (plist-get ctx :id))
            (proc (plist-get ctx :proc))
            (child (gethash "harness" (romacs-agent--read-json (expand-file-name "host.json" dir)))))
       (romacs-agent-ring-tests--send-prompt session "first")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-first")) 5 "wire reply")
       (signal-process (process-id proc) 'SIGKILL)
       (romacs-agent-ring-tests--wait (lambda () (not (process-live-p proc))) 5 "host killed")
       (when (integerp child) (ignore-errors (signal-process child 'SIGKILL)))
       (romacs-agent-ring-tests--wait (lambda () (not (process-live-p (romacs-agent-connection session)))) 5 "disconnect")
       (should (equal (gethash "state" (romacs-agent--read-status session)) "running"))
       (remhash id romacs-agent--sessions)
       (setq session (romacs-agent--load dir))
       (should (eq (romacs-agent-state session) 'ended))))))

(ert-deftest romacs-agent-ring-idle-snapshot-bounds-concurrent-append ()
  "LR3-01: Idle snapshot returns an exact byte logEnd so concurrent appends never duplicate."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let* ((session (plist-get ctx :session))
            (control (plist-get ctx :control))
            (id (plist-get ctx :id))
            (fill (symbol-function 'romacs-agent-log--fill-ring))
            (fired nil)
            (chat
             (cl-letf (((symbol-function 'romacs-agent-log--fill-ring)
                        (lambda (s snap)
                          (unless fired
                            (setq fired t)
                            (should (integerp (gethash "logEnd" (plist-get snap :meta))))
                            (should (stringp (gethash "logPath" (plist-get snap :meta))))
                            (romacs-agent-ring-tests--send-prompt s "race")
                            ;; Wait for independent disk append without pumping primary attachment.
                            (let ((until (+ (float-time) 5.0))
                                  (done (expand-file-name "race-prompt.done" control)))
                              (while (and (not (file-exists-p done)) (< (float-time) until)))
                              (should (file-exists-p done))))
                          (funcall fill s snap))))
               (romacs-agent-ring-tests--board-open id))))
       (should fired)
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-race")) 5 "wire")
       (let ((seq (gethash "seq" (plist-get (romacs-agent--fetch-ring session) :meta))))
         (romacs-agent-ring-tests--wait (lambda () (with-current-buffer chat (>= romacs-agent-log--seq seq))) 5 "drawn"))
       (romacs-agent-ring-tests--assert-once-in-order
        (romacs-agent-ring-tests--chat-text chat)
        '("known prior reply" "reply-race"))))))

(ert-deftest romacs-agent-ring-pressure-keeps-gap-boundary-and-refills-on-flush ()
  "LR3-02: Cap pressure turns an unevidenced finished turn into a gap turn and refills on flush."
  (romacs-agent-ring-tests--with-live
   2400
   (lambda (ctx)
     (let* ((session (plist-get ctx :session))
            (control (plist-get ctx :control))
            (id (plist-get ctx :id))
            (prior-end (file-attribute-size (file-attributes (plist-get ctx :log)))))
       (romacs-agent-ring-tests--send-prompt session "medium-first")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-medium-first")) 5 "t1")
       (romacs-agent-ring-tests--action control "result")
       (romacs-agent-ring-tests--wait
        (lambda () (equal (gethash "state" (plist-get (romacs-agent--fetch-ring session) :meta)) "idle")) 5 "idle")
       (romacs-agent-ring-tests--send-prompt session "medium-second")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-medium-second")) 5 "t2")
       (let* ((snap (romacs-agent--fetch-ring session))
              (meta (plist-get snap :meta))
              (chat (romacs-agent-ring-tests--board-open id)))
         (should (eq (gethash "gap" meta) t))
         (should (equal (gethash "boundaryUuid" meta) "u-medium-first"))
         (should (= (gethash "logEnd" meta) prior-end))
         ;; Flush turn 1 while idle/active with no extra wire records: host polls and emits refill.
         (romacs-agent-ring-tests--action control "flush-medium-first")
         (romacs-agent-ring-tests--wait
          (lambda () (string-search "reply-medium-first" (romacs-agent-ring-tests--chat-text chat)))
          5 "auto refill after flush")
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text chat)
          '("known prior reply" "reply-medium-first" "reply-medium-second"))
         (let ((after (plist-get (romacs-agent--fetch-ring session) :meta)))
           (should (eq (gethash "gap" after) :false))
           (should (equal (gethash "boundaryUuid" after) "u-medium-second"))))))))

(ert-deftest romacs-agent-ring-reattach-during-gap-catches-late-flush ()
  "LR3-03: Reattach during a gap refills again when the turn's log lands before or after result."
  (dolist (result-first '(nil t))
    (romacs-agent-ring-tests--with-live
     4096
     (lambda (ctx)
       (let ((session (plist-get ctx :session))
             (control (plist-get ctx :control))
             (id (plist-get ctx :id)))
         (romacs-agent-ring-tests--send-prompt session "gap")
         (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "seen-prefix")) 5 "prefix")
         (let ((chat (romacs-agent-ring-tests--board-open id)))
           (should (string-search "seen-prefix" (romacs-agent-ring-tests--chat-text chat)))
           (romacs-agent-ring-tests--drop session)
           (romacs-agent-ring-tests--action control "overflow-before-log")
           (romacs-agent-ring-tests--wait
            (lambda () (eq (gethash "gap" (plist-get (romacs-agent--fetch-ring session) :meta)) t)) 5 "gap")
           (romacs-agent--connect session 0 t)
           (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "reattach before log")
           (if result-first
               (progn
                 (romacs-agent-ring-tests--action control "result")
                 (romacs-agent-ring-tests--wait
                  (lambda () (equal (gethash "state" (plist-get (romacs-agent--fetch-ring session) :meta)) "idle")) 5 "idle")
                 (romacs-agent-ring-tests--action control "gap-log-late"))
             (romacs-agent-ring-tests--action control "gap-log-late")
             (romacs-agent-ring-tests--action control "result"))
           (romacs-agent-ring-tests--wait
            (lambda () (string-search "recovered-late" (romacs-agent-ring-tests--chat-text chat)))
            5 "late gap refill")
           (romacs-agent-ring-tests--assert-once-in-order
            (romacs-agent-ring-tests--chat-text chat)
            '("known prior reply" "recovered-late"))))))))

(ert-deftest romacs-agent-ring-missing-active-log-keeps-older-segment ()
  "LR3-04: A missing active log bounds only itself and leaves earlier readable segments whole."
  (romacs-agent-ring-tests--with-live
   nil
   (lambda (ctx)
     (let* ((session (plist-get ctx :session))
            (cfg (plist-get ctx :cfg))
            (id (plist-get ctx :id))
            (native (plist-get ctx :native))
            (older-id "a6173300-1111-4111-8111-111111111111")
            (older (expand-file-name (concat "projects/-test/" older-id ".jsonl") cfg)))
       (delete-file (plist-get ctx :log))
       (romacs-agent-ring-tests--write-claude-log older '(("older" "older prompt" "m-older" "readable older reply")))
       (romacs-agent--set-segments
        session (list (list :harness 'claude :config-dir cfg :id older-id)
                      (list :harness 'claude :config-dir cfg :id native)))
       (romacs-agent-ring-tests--send-prompt session "first")
       (romacs-agent-ring-tests--wait (lambda () (romacs-agent-ring-tests--snap-has session "reply-first")) 5 "active")
       (let ((chat (romacs-agent-ring-tests--board-open id)))
         (romacs-agent-ring-tests--assert-once-in-order
          (romacs-agent-ring-tests--chat-text chat)
          '("readable older reply" "reply-first"))
         (should-not (string-search "log missing" (romacs-agent-ring-tests--chat-text chat))))))))

(ert-deftest romacs-agent-ring-non-ring-host-never-receives-snapshot-probe ()
  "LR3-05: Opening a non-ring host never sends `{\"ring\":true}' over its socket."
  (skip-unless (romacs-agent-ring-tests--host))
  (let* ((host (romacs-agent-ring-tests--host))
         (root (make-temp-file "romacs-non-ring-" t))
         (run (romacs-test-socket-directory "non-ring"))
         (process-environment (append (list (concat "HOME=" root)
                                            (concat "XDG_STATE_HOME=" root "/state")
                                            (concat "XDG_RUNTIME_DIR=" run))
                                      process-environment))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (romacs-agent--folding (make-hash-table :test #'equal))
         (romacs-agent-events-store nil)
         (romacs-agent-fold-bytes 64)
         (romacs-agent-board-source romacs-agent-log-local)
         (id "a6179999-1111-4111-8111-111111111111")
         (dir (expand-file-name id (romacs-agent--state-root)))
         (sock (romacs-agent--host-socket id))
         (probed nil) (proc nil) (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (make-directory (file-name-directory sock) t)
          (romacs-agent--write-json
           (expand-file-name "manifest.json" dir)
           (romacs-mcp--object "id" id "harness" "claude" "provider" "claude" "cwd" root
                               "configDir" root "title" "old-host" "argv" [] "options" (romacs-mcp--object)))
          (with-temp-file (expand-file-name "journal.jsonl" dir)
            (insert "{\"seq\":1,\"t\":1.0,\"note\":{\"type\":\"run\",\"harness\":\"claude\"}}\n"
                    "{\"seq\":2,\"t\":1.0,\"in\":{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"old sentinel\"}}}\n"))
          ;; Start a non-ring host (no --ring flag): host.json has no "ring": true.
          (setq proc (romacs-agent-ring-tests--start-host host dir sock nil (list "cat")))
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p sock)) 5 "socket")
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p (expand-file-name "host.json" dir))) 5 "host.json")
          (let ((parse (symbol-function 'romacs-agent--parse-ring-snapshot)))
            (cl-letf (((symbol-function 'romacs-agent--fold-next) #'ignore)
                      ((symbol-function 'romacs-agent--parse-ring-snapshot)
                       (lambda (text) (setq probed text) (funcall parse text))))
              (let ((romacs-agent--fold-queue nil))
                (setq chat (romacs-agent-ring-tests--board-open id))
                (should (> (hash-table-count romacs-agent--folding) 0))
                (should-not probed)
                (should-not (romacs-agent--fetch-ring (romacs-agent-loaded id)))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

;;; Seeded interleaving invariant suite (DESIGN §13.22)

(defconst romacs-agent-ring-tests--interleave-script
  "import json, select, sys
from pathlib import Path

log, control, native = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
past = 'prior-a'
turns = {}

def emit(out):
    print(json.dumps(out, separators=(',', ':')), flush=True)

def append_recs(recs):
    global past
    log.parent.mkdir(parents=True, exist_ok=True)
    with log.open('a', encoding='utf-8') as f:
        for r in recs:
            print(json.dumps(r, separators=(',', ':')), file=f)
    for r in recs:
        if r.get('uuid'):
            past = r['uuid']

def append_split_head(recs):
    global past
    log.parent.mkdir(parents=True, exist_ok=True)
    if len(recs) > 1:
        append_recs(recs[:-1])
    raw = (json.dumps(recs[-1], separators=(',', ':')) + '\\n').encode('utf-8')
    mid = len(raw) // 2
    with log.open('ab') as f:
        f.write(raw[:mid])
    return raw[mid:]

def handle(spec):
    global past
    op = spec['op']
    k = spec.get('k')
    if op == 'begin':
        u = spec['uuid']
        user = {'type': 'user', 'uuid': u, 'parentUuid': past,
                'timestamp': '2026-12-01T00:00:00Z', 'sessionId': native,
                'message': {'role': 'user', 'content': spec['prompt']}}
        shape = spec['shape']
        recs = [user]
        if shape == 'simple':
            a = {'type': 'assistant', 'uuid': f'a-{k}', 'parentUuid': u,
                 'message': {'id': f'm-{k}', 'role': 'assistant',
                             'content': [{'type': 'text', 'text': f'T{k}-TEXT'}]}}
            recs.append(a)
        elif shape == 'medium':
            a = {'type': 'assistant', 'uuid': f'a-{k}', 'parentUuid': u,
                 'message': {'id': f'm-{k}', 'role': 'assistant',
                             'content': [{'type': 'text', 'text': f'T{k}-MED ' + ('m' * 1100)}]}}
            recs.append(a)
        elif shape == 'thinking':
            th = {'type': 'assistant', 'uuid': f'th-{k}', 'parentUuid': u,
                  'message': {'id': f'm-{k}', 'role': 'assistant',
                              'content': [{'type': 'thinking', 'thinking': f'T{k}-THINK'}]}}
            a = {'type': 'assistant', 'uuid': f'a-{k}', 'parentUuid': f'th-{k}',
                 'message': {'id': f'm-{k}', 'role': 'assistant',
                             'content': [{'type': 'text', 'text': f'T{k}-TEXT'}]}}
            recs.extend([th, a])
        elif shape == 'multiblock':
            a = {'type': 'assistant', 'uuid': f'a-{k}', 'parentUuid': u,
                 'message': {'id': f'm-{k}', 'role': 'assistant',
                             'content': [{'type': 'text', 'text': f'T{k}-B1'},
                                         {'type': 'text', 'text': f'T{k}-B2'}]}}
            recs.append(a)
        elif shape == 'tool-ask':
            tu = {'type': 'assistant', 'uuid': f'tu-{k}', 'parentUuid': u,
                  'message': {'id': f'mt-{k}', 'role': 'assistant',
                              'content': [{'type': 'tool_use', 'id': f'tool-{k}', 'name': 'Bash',
                                           'input': {'command': f'echo TOOL{k}'}}]}}
            tr = {'type': 'user', 'uuid': f'tr-{k}', 'parentUuid': f'tu-{k}',
                  'message': {'role': 'user',
                              'content': [{'type': 'tool_result', 'tool_use_id': f'tool-{k}',
                                           'content': f'OUT{k}'}]}}
            a = {'type': 'assistant', 'uuid': f'a-{k}', 'parentUuid': f'tr-{k}',
                 'message': {'id': f'm-{k}', 'role': 'assistant',
                             'content': [{'type': 'text', 'text': f'T{k}-AFTERTOOL'}]}}
            recs.extend([tu, tr, a])
        elif shape == 'overflow':
            a = {'type': 'assistant', 'uuid': f'a-{k}', 'parentUuid': u,
                 'message': {'id': f'm-{k}', 'role': 'assistant',
                             'content': [{'type': 'text', 'text': f'T{k}-OV1'},
                                         {'type': 'text', 'text': f'T{k}-OV2'}]}}
            recs.append(a)
        turns[k] = {'shape': shape, 'recs': recs, 'flushed': 0, 'split_tail': None}
        if shape == 'overflow' and not spec.get('attached', False):
            emit({'type': 'stream_event', 'event': {'type': 'message_start', 'message': {'id': f'm-{k}'}}})
            emit({'type': 'stream_event', 'event': {'type': 'content_block_delta', 'index': 0,
                  'delta': {'type': 'text_delta', 'text': f'T{k}-PRE'}}})
        elif shape == 'tool-ask':
            emit(recs[1])
            emit({'type': 'control_request', 'request_id': f'ask-{k}',
                  'request': {'subtype': 'can_use_tool', 'tool_name': 'Bash',
                              'input': {'command': f'echo TOOL{k}'}}})
        else:
            for r in recs[1:]:
                emit(r)
            if spec.get('flush_now'):
                append_recs(recs)
                turns[k]['flushed'] = len(recs)
    elif op == 'tool-finish':
        t = turns[k]
        for r in t['recs'][2:]:
            emit(r)
    elif op == 'flush-prefix':
        t = turns[k]
        if t['flushed'] == 0:
            if t['shape'] == 'thinking':
                append_recs(t['recs'][:2])
                t['flushed'] = 2
            else:
                append_recs([t['recs'][0]])
                t['flushed'] = 1
    elif op == 'overflow-fire':
        t = turns[k]
        if not spec.get('defer_log', False):
            rem = t['recs'][t['flushed']:]
            if rem:
                append_recs(rem)
                t['flushed'] = len(t['recs'])
        emit({'type': 'stream_event', 'event': {'type': 'content_block_delta', 'index': 0,
              'delta': {'type': 'text_delta', 'text': ' ' + ('Z' * 4096)}}})
    elif op == 'flush-split-head':
        t = turns[k]
        rem = t['recs'][t['flushed']:]
        if rem and t['split_tail'] is None:
            t['split_tail'] = append_split_head(rem)
    elif op == 'flush-split-tail':
        t = turns[k]
        if t['split_tail'] is not None:
            with log.open('ab') as f:
                f.write(t['split_tail'])
            t['split_tail'] = None
            t['flushed'] = len(t['recs'])
            if t['recs'][-1].get('uuid'):
                past = t['recs'][-1]['uuid']
    elif op == 'flush-all':
        t = turns[k]
        if t['split_tail'] is not None:
            with log.open('ab') as f:
                f.write(t['split_tail'])
            t['split_tail'] = None
            t['flushed'] = len(t['recs'])
        else:
            rem = t['recs'][t['flushed']:]
            if rem:
                append_recs(rem)
                t['flushed'] = len(t['recs'])
    elif op == 'result':
        emit({'type': 'result', 'subtype': 'success', 'is_error': False, 'result': 'ok'})

emit({'type': 'system', 'subtype': 'init', 'session_id': native, 'model': 'claude-test'})
while True:
    for marker in sorted(control.glob('*.json')):
        spec = json.loads(marker.read_text())
        marker.unlink()
        handle(spec)
        (control / (marker.stem + '.done')).touch()
    if select.select([sys.stdin], [], [], 0.01)[0]:
        line = sys.stdin.readline()
        if not line:
            break
"
  "Seeded interleaving harness for late, prefix, thinking, multi-block,
medium pressure, tool/approval, split JSONL, and overflow turns.")

(defun romacs-agent-ring-tests--rand (cell bound)
  "Advance LCG state in CELL and return integer in [0, BOUND)."
  (setcar cell (mod (+ (* 1103515245 (car cell)) 12345) 2147483648))
  (mod (/ (car cell) 65536) bound))

(defun romacs-agent-ring-tests--write-cmd (control stem spec)
  "Atomically write JSON command SPEC as STEM.json into CONTROL."
  (let ((tmp (expand-file-name (concat stem ".tmp") control))
        (dst (expand-file-name (concat stem ".json") control)))
    (write-region (json-serialize spec) nil tmp nil 'silent)
    (rename-file tmp dst t)))

(defun romacs-agent-ring-tests--cmd (control seq spec)
  "Send JSON command SPEC to interleaving harness CONTROL with sequence SEQ."
  (let* ((stem (format "c%04d" seq))
         (done (expand-file-name (concat stem ".done") control)))
    (romacs-agent-ring-tests--write-cmd control stem spec)
    (romacs-agent-ring-tests--wait (lambda () (file-exists-p done)) 5 stem)))

(defun romacs-agent-ring-tests--expected-tokens (k shape)
  "Expected rendered tokens for turn K of SHAPE."
  (pcase shape
    ("simple" (list (format "P%d" k) (format "T%d-TEXT" k)))
    ("medium" (list (format "P%d" k) (format "T%d-MED" k)))
    ("thinking" (list (format "P%d" k) (format "T%d-THINK" k) (format "T%d-TEXT" k)))
    ("multiblock" (list (format "P%d" k) (format "T%d-B1" k) (format "T%d-B2" k)))
    ("tool-ask" (list (format "P%d" k) (format "T%d-AFTERTOOL" k)))
    ("overflow" (list (format "P%d" k) (format "T%d-OV1" k) (format "T%d-OV2" k)))))

(defun romacs-agent-ring-tests--flush-turn (control cmd-seq-cell k split-p)
  "Flush turn K on CONTROL, optionally splitting the final JSONL record."
  (if split-p
      (progn
        (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq-cell))
                                      (romacs-mcp--object "op" "flush-split-head" "k" k))
        (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq-cell))
                                      (romacs-mcp--object "op" "flush-split-tail" "k" k)))
    (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq-cell))
                                  (romacs-mcp--object "op" "flush-all" "k" k))))

(defun romacs-agent-ring-tests--flush-up-to (control cmd-seq-cell unflushed-cell limit split-p)
  "Flush pending turns older than LIMIT in strict monotonic turn order."
  (let ((to-flush nil) (keep nil))
    (dolist (old (nreverse (car unflushed-cell)))
      (if (< old limit) (push old to-flush) (push old keep)))
    (setcar unflushed-cell keep)
    (dolist (old (nreverse to-flush))
      (romacs-agent-ring-tests--flush-turn control cmd-seq-cell old split-p))))

(defun romacs-agent-ring-tests--run-seed (seed)
  "Run one deterministic interleaving schedule for SEED against a real ring host."
  (let* ((rng (list (+ 17 (* seed 7919))))
         (host (romacs-agent-ring-tests--host))
         (root (make-temp-file (format "romacs-ring-s%d-" seed) t))
         (run (romacs-test-socket-directory (format "s%d" seed)))
         (cfg (expand-file-name "cfg" root))
         (control (expand-file-name "ctl" root))
         (script (expand-file-name "inter.py" root))
         (id (format "a617%04d-1111-4111-8111-111111111111" seed))
         (native (format "b617%04d-1111-4111-8111-111111111111" seed))
         (older-id (format "c617%04d-1111-4111-8111-111111111111" seed))
         (log (expand-file-name (concat "projects/-s/" native ".jsonl") cfg))
         (older-log (expand-file-name (concat "projects/-s/" older-id ".jsonl") cfg))
         (mixed (= (mod seed 2) 0))
         (missing-active (and mixed (= (mod seed 4) 0)))
         (process-environment (append (list (concat "HOME=" root)
                                            (concat "XDG_STATE_HOME=" root "/state")
                                            (concat "XDG_RUNTIME_DIR=" run))
                                      process-environment))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent-log--chats (make-hash-table :test #'equal))
         (romacs-agent-approval-policy 'ask)
         (romacs-agent-events-store nil)
         (romacs-agent-writer-queued nil)
         (romacs-agent-board-source romacs-agent-log-local)
         (dir (expand-file-name id (romacs-agent--state-root)))
         (sock (romacs-agent--host-socket id))
         (shapes ["simple" "medium" "thinking" "multiblock" "tool-ask" "overflow"])
         (cmd-seq (list 0))
         (expected (unless missing-active (list "PRIOR-REPLY")))
         (earlier-expected (when mixed (list "OLDER-SEG-REPLY" "on Codex: open the journal view")))
         (unflushed (list nil)) (proc nil) (chat nil))
    (unwind-protect
        (progn
          (make-directory dir t)
          (make-directory control)
          (make-directory (file-name-directory sock) t)
          (romacs-agent-ring-tests--write-harness script (concat "#!/usr/bin/env python3\n"
                                                                 romacs-agent-ring-tests--interleave-script))
          (when mixed
            (romacs-agent-ring-tests--write-claude-log older-log '(("old-u" "OLD-Q" "m-old" "OLDER-SEG-REPLY"))))
          (unless missing-active
            (romacs-agent-ring-tests--write-claude-log log '(("prior" "PRIOR-Q" "m-prior" "PRIOR-REPLY"))))
          (romacs-agent--write-json
           (expand-file-name "manifest.json" dir)
           (romacs-mcp--object
            "id" id "harness" "claude" "provider" "claude" "cwd" root
            "configDir" cfg "title" (format "seed-%d" seed) "titleAuto" :false
            "harnessSession" native
            "segments" (if mixed
                           (vector (romacs-mcp--object "harness" "claude" "configDir" cfg "id" older-id)
                                   (romacs-mcp--object "harness" "codex" "configDir" cfg "id" "codex-mid")
                                   (romacs-mcp--object "harness" "claude" "configDir" cfg "id" native))
                         (vector (romacs-mcp--object "harness" "claude" "configDir" cfg "id" native)))
            "argv" [] "options" (romacs-mcp--object)))
          (setq proc (romacs-agent-ring-tests--start-host
                      host dir sock (list "--ring" "--log" log "--ring-cap" "2200")
                      (list "python3" script log control native)))
          (romacs-agent-ring-tests--wait (lambda () (file-exists-p sock)) 5 "socket")
          (let ((session (romacs-agent--load dir)))
            (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "attach")
            (setq chat (romacs-agent-ring-tests--board-open id))
            (when missing-active
              (romacs-agent-ring-tests--assert-once-in-order
               (romacs-agent-ring-tests--chat-text chat) earlier-expected))
            (dotimes (idx 5)
              (let* ((k (1+ idx))
                     (shape (cond ((and (= seed 1) (< idx 2)) "medium")
                                  ((and (= seed 2) (= idx 1)) "overflow")
                                  ((and (= seed 3) (= idx 1)) "tool-ask")
                                  (t (aref shapes (romacs-agent-ring-tests--rand rng (length shapes))))))
                     (flush-mode (if (and (= seed 1) (< idx 2)) 3
                                   (romacs-agent-ring-tests--rand rng 4)))
                     (do-detach (cond ((and (= seed 2) (= idx 1)) t)
                                      ((equal shape "tool-ask") nil)
                                      (t (= (romacs-agent-ring-tests--rand rng 2) 1))))
                     (defer-overflow-log (and (equal shape "overflow") do-detach
                                              (or (= seed 2) (= (romacs-agent-ring-tests--rand rng 2) 1))))
                     (split-flush (= (romacs-agent-ring-tests--rand rng 2) 1))
                     (uuid (format "u-%d-%d" seed k))
                     (prompt-txt (format "P%d" k)))
                ;; Keep up to 2 unevidenced turns competing under cap before flushing the oldest.
                (when (> (length (car unflushed)) 1)
                  (let ((oldest (car (last (car unflushed)))))
                    (setcar unflushed (butlast (car unflushed)))
                    (romacs-agent-ring-tests--flush-turn control cmd-seq oldest split-flush)))
                (romacs-agent-ring-tests--send-prompt session prompt-txt uuid)
                (romacs-agent-ring-tests--wait
                 (lambda () (romacs-agent-ring-tests--snap-has session uuid)) 5 "prompt in ring")
                (when (and do-detach (not (equal shape "overflow")))
                  (romacs-agent-ring-tests--drop session))
                (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq))
                                              (romacs-mcp--object "op" "begin" "k" k "uuid" uuid
                                                                  "prompt" prompt-txt "shape" shape
                                                                  "attached" (if do-detach :false t)))
                (when (equal shape "tool-ask")
                  (let ((ask-id (format "ask-%d" k)))
                    (romacs-agent-ring-tests--wait
                     (lambda () (gethash ask-id (romacs-agent-approvals session))) 5 "tool ask")
                    (romacs-agent-respond session ask-id t)
                    (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq))
                                                  (romacs-mcp--object "op" "tool-finish" "k" k))))
                (when (and do-detach (equal shape "overflow"))
                  (romacs-agent-ring-tests--wait
                   (lambda () (string-search (format "T%d-PRE" k) (romacs-agent-ring-tests--chat-text chat)))
                   5 "partial stream drawn")
                  (romacs-agent-ring-tests--drop session))
                (when (and (not (equal shape "overflow")) (= flush-mode 0))
                  (romacs-agent-ring-tests--flush-up-to control cmd-seq unflushed k split-flush)
                  (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq))
                                                (romacs-mcp--object "op" "flush-prefix" "k" k)))
                (if (equal shape "overflow")
                    (progn
                      (unless defer-overflow-log
                        (romacs-agent-ring-tests--flush-up-to control cmd-seq unflushed k split-flush))
                      (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq))
                                                    (romacs-mcp--object "op" "overflow-fire" "k" k
                                                                        "defer_log" (if defer-overflow-log t :false)))
                      (romacs-agent-ring-tests--wait
                       (lambda () (eq (gethash "gap" (plist-get (romacs-agent--fetch-ring session) :meta)) t)) 5 "gap"))
                  (when (= flush-mode 1)
                    (romacs-agent-ring-tests--flush-up-to control cmd-seq unflushed k split-flush)
                    (romacs-agent-ring-tests--flush-turn control cmd-seq k split-flush)))
                (if defer-overflow-log
                    (progn
                      ;; Reattach BEFORE overflow log bytes land, then flush + result.
                      (romacs-agent--connect session 0 t)
                      (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "reattach pre-log")
                      (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq)) (romacs-mcp--object "op" "result" "k" k))
                      (romacs-agent-ring-tests--flush-up-to control cmd-seq unflushed k split-flush)
                      (romacs-agent-ring-tests--flush-turn control cmd-seq k split-flush))
                  (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq)) (romacs-mcp--object "op" "result" "k" k))
                  (romacs-agent-ring-tests--wait
                   (lambda () (equal (gethash "state" (plist-get (romacs-agent--fetch-ring session) :meta)) "idle")) 5 "idle")
                  (when (and (not (equal shape "overflow")) (= flush-mode 2))
                    (romacs-agent-ring-tests--flush-up-to control cmd-seq unflushed k split-flush)
                    (romacs-agent-ring-tests--flush-turn control cmd-seq k split-flush))
                  (when (and (not (equal shape "overflow")) (memq flush-mode '(0 3)))
                    (push k (car unflushed)))
                  (if do-detach
                      (progn
                        (romacs-agent--connect session 0 t)
                        (romacs-agent-ring-tests--wait (lambda () (romacs-agent-caught-up session)) 5 "reattach"))
                    (let ((target-seq (gethash "seq" (plist-get (romacs-agent--fetch-ring session) :meta))))
                      (romacs-agent-ring-tests--wait
                       (lambda () (with-current-buffer chat (>= romacs-agent-log--seq target-seq))) 5 "live caught up"))))
                (setq expected (append expected (romacs-agent-ring-tests--expected-tokens k shape)))
                ;; If any older turn was evicted to a gap turn under pressure (or deferred overflow),
                ;; flush any pending turns when a gap exists so refill brings every token home.
                (when (or defer-overflow-log
                          (eq (gethash "gap" (plist-get (romacs-agent--fetch-ring session) :meta)) t))
                  (romacs-agent-ring-tests--flush-up-to control cmd-seq unflushed (1+ k) split-flush)
                  (romacs-agent-ring-tests--wait
                   (lambda ()
                     (and (eq (gethash "gap" (plist-get (romacs-agent--fetch-ring session) :meta)) :false)
                          (string-search (car (last expected)) (romacs-agent-ring-tests--chat-text chat))))
                   5 "gap refill caught up"))
                (romacs-agent-ring-tests--assert-once-in-order (romacs-agent-ring-tests--chat-text chat) expected)
                (when (and do-detach (equal shape "overflow"))
                  (should-not (string-search (format "T%d-PRE" k) (romacs-agent-ring-tests--chat-text chat))))
                (when (or (equal shape "overflow") (= (romacs-agent-ring-tests--rand rng 2) 1))
                  (kill-buffer chat)
                  (setq chat (romacs-agent-ring-tests--board-open id))
                  (romacs-agent-ring-tests--assert-once-in-order (romacs-agent-ring-tests--chat-text chat) expected))))
            ;; Flush any remaining late turns, then exercise idle-snapshot-vs-concurrent-append race!
            (romacs-agent-ring-tests--flush-up-to control cmd-seq unflushed 99 t)
            (romacs-agent-ring-tests--wait
             (lambda ()
               (let ((snap (romacs-agent--fetch-ring session)))
                 (and (null (plist-get snap :records))
                      (eq (gethash "gap" (plist-get snap :meta)) :false))))
             5 "ring drained idle")
            (kill-buffer chat)
            (let* ((fill (symbol-function 'romacs-agent-log--fill-ring))
                   (race-fired nil)
                   (race-k 99)
                   (race-uuid (format "u-%d-race" seed)))
              (setq chat
                    (cl-letf (((symbol-function 'romacs-agent-log--fill-ring)
                               (lambda (s snap)
                                 (unless race-fired
                                   (setq race-fired t)
                                   (should (integerp (gethash "logEnd" (plist-get snap :meta))))
                                   (romacs-agent-ring-tests--send-prompt s (format "P%d" race-k) race-uuid)
                                   (let ((stem (format "c%04d" (cl-incf (car cmd-seq)))))
                                     (romacs-agent-ring-tests--write-cmd
                                      control stem
                                      (romacs-mcp--object "op" "begin" "k" race-k "uuid" race-uuid
                                                          "prompt" (format "P%d" race-k) "shape" "simple"
                                                          "flush_now" t))
                                     (let ((until (+ (float-time) 5.0))
                                           (done (expand-file-name (concat stem ".done") control)))
                                       (while (and (not (file-exists-p done)) (< (float-time) until)))
                                       (should (file-exists-p done)))))
                                 (funcall fill s snap))))
                      (romacs-agent-ring-tests--board-open id)))
              (romacs-agent-ring-tests--cmd control (cl-incf (car cmd-seq))
                                            (romacs-mcp--object "op" "result" "k" race-k))
              (romacs-agent-ring-tests--wait
               (lambda ()
                 (and (string-search (format "T%d-TEXT" race-k) (romacs-agent-ring-tests--chat-text chat))
                      (let ((seq (gethash "seq" (plist-get (romacs-agent--fetch-ring session) :meta))))
                        (with-current-buffer chat (>= romacs-agent-log--seq seq)))))
               5 "race drawn")
              (setq expected (append expected (romacs-agent-ring-tests--expected-tokens race-k "simple")))
              (romacs-agent-ring-tests--assert-once-in-order (romacs-agent-ring-tests--chat-text chat) expected)
              (when earlier-expected
                (with-current-buffer chat
                  (let ((pages 0))
                    (while (and romacs-agent-log--from (< (cl-incf pages) 20))
                      (romacs-agent-log-earlier))))
                (romacs-agent-ring-tests--assert-once-in-order
                 (romacs-agent-ring-tests--chat-text chat)
                 (append earlier-expected expected))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (when-let* ((s (romacs-agent-loaded id)) (p (romacs-agent-connection s)))
        (when (process-live-p p) (delete-process p)))
      (when (process-live-p proc) (delete-process proc))
      (delete-directory root t)
      (delete-directory run t))))

(ert-deftest romacs-agent-ring-seeded-interleaving-invariants ()
  "Every turn's rows appear once and in order across seeded wire/log/reattach/overflow interleavings."
  (skip-unless (romacs-agent-ring-tests--host))
  (dotimes (seed 12)
    (romacs-agent-ring-tests--run-seed (1+ seed))))

(provide 'romacs-agent-ring-tests)
;;; romacs-agent-ring-tests.el ends here
