;;; romacs-agent-fill-skip-tests.el --- Chat fill with streamed records -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)
(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-claude)
  (require 'romacs-agent-codex)
  (require 'romacs-agent-events)
  (require 'romacs-agent-log))
(require 'romacs-agent-test-stored)

(defun romacs-agent-fill-skip-tests--claude-stream (id event)
  (cons "out" (romacs-mcp--object "api_message_id" id "event" event
                                "parent_tool_use_id" :null
                                "session_id" "claude-thread" "type" "stream_event")))

(defun romacs-agent-fill-skip-tests--message-start (id)
  (romacs-agent-fill-skip-tests--claude-stream
   id (romacs-mcp--object "message" (romacs-mcp--object "id" id) "type" "message_start")))

(defun romacs-agent-fill-skip-tests--claude-item (id block &optional parent)
  (cons "out" (romacs-mcp--object "message" (romacs-mcp--object "content" (vector block) "id" id)
                                "parent_tool_use_id" (or parent :null)
                                "session_id" "claude-thread" "type" "assistant")))

(defun romacs-agent-fill-skip-tests--claude-block (id index kind chunks whole)
  (let ((empty (romacs-mcp--object kind "" "type" kind)))
    (cl-flet ((stream (&rest fields)
                (romacs-agent-fill-skip-tests--claude-stream
                 id (apply #'romacs-mcp--object fields))))
      (append
       (list (stream "content_block" empty "index" index "type" "content_block_start"))
       (mapcar (lambda (chunk)
                 (stream "delta" (romacs-mcp--object kind chunk "type" (concat kind "_delta"))
                         "index" index "type" "content_block_delta"))
               chunks)
       (when whole
         (list (stream "index" index "type" "content_block_stop")
               (romacs-agent-fill-skip-tests--claude-item
                id (romacs-mcp--object kind (apply #'concat chunks) "type" kind))))))))

(defun romacs-agent-fill-skip-tests--codex (method thread turn &rest params)
  (cons "out" (romacs-mcp--object
               "emittedAtMs" 1794600000000 "method" method
               "params" (apply #'romacs-mcp--object
                               (append params (list "threadId" thread) (when turn (list "turnId" turn)))))))

(defun romacs-agent-fill-skip-tests--codex-block (id kind chunks whole &optional thread turn)
  (let* ((thread (or thread "parent-thread")) (turn (or turn "turn-1"))
         (text (equal kind "text"))
         (type (if text "agentMessage" "reasoning"))
         (method (if text "item/agentMessage/delta" "item/reasoning/summaryTextDelta"))
         (item (romacs-mcp--object "id" id "type" type
                                   (if text "text" "summary") (if text "" []))))
    (cons
     (romacs-agent-fill-skip-tests--codex "item/started" thread turn "item" item)
     (append
      (mapcar (lambda (chunk)
                (apply #'romacs-agent-fill-skip-tests--codex method thread turn
                       "delta" chunk "itemId" id (unless text '("summaryIndex" 0))))
              chunks)
      (when whole
        (let ((complete (copy-hash-table item)) (body (apply #'concat chunks)))
          (puthash (if text "text" "summary") (if text body (vector body)) complete)
          (list (romacs-agent-fill-skip-tests--codex "item/completed" thread turn "item" complete))))))))

(defun romacs-agent-fill-skip-tests--turn-start (harness n prompt)
  (if (eq harness 'claude)
      (list (cons "in" (romacs-mcp--object "message" (romacs-mcp--object "content" prompt "role" "user")
                                          "romacsRequest" n "type" "user")))
    (let* ((turn (format "turn-%d" n))
           (id (format "turn/start:%d" n))
           (params (romacs-mcp--object "input" (vector (romacs-mcp--object "text" prompt "type" "text"))
                                       "threadId" "parent-thread")))
      (list (cons "in" (romacs-mcp--object "id" id "method" "turn/start" "params" params "romacsRequest" n))
            (romacs-agent-fill-skip-tests--codex "turn/started" "parent-thread" nil
                                               "turn" (romacs-mcp--object "id" turn "status" "inProgress"))
            (cons "out" (romacs-mcp--object "id" id "result" (romacs-mcp--object
                                                           "turn" (romacs-mcp--object "id" turn "status" "inProgress"))))))))

(defun romacs-agent-fill-skip-tests--turn-end (harness n stop)
  (let* ((session (romacs-agent--make :harness harness :harness-session "parent-thread"
                                     :requests n :driver-state (list :turn (format "turn-%d" n))))
         (interrupt (and stop (funcall (romacs-agent--harness-get session :interrupt) session))))
    (append
     (when stop (list (cons "in" interrupt)))
     (if (eq harness 'claude)
         (append (when stop
                   (list (cons "out" (romacs-mcp--object
                                      "response" (romacs-mcp--object "request_id" (gethash "request_id" interrupt)
                                                                    "subtype" "success")
                                      "type" "control_response"))))
                 (list (cons "out" (romacs-mcp--object "duration_ms" 1500 "is_error" (if stop t :false)
                                                      "result" (if stop "Interrupted" "Done")
                                                      "subtype" (if stop "error_during_execution" "success")
                                                      "type" "result"))))
       (append (when stop (list (cons "out" (romacs-mcp--object "id" (gethash "id" interrupt)
                                                              "result" (romacs-mcp--object)))))
               (list (romacs-agent-fill-skip-tests--codex
                      "turn/completed" "parent-thread" nil
                      "turn" (romacs-mcp--object "durationMs" 1500 "id" (format "turn-%d" n)
                                                "status" (if stop "interrupted" "completed")))))))))

(defun romacs-agent-fill-skip-tests--run (harness)
  (cons "note" (romacs-mcp--object "credentials" :null "harness" (symbol-name harness)
                                 "provider" (symbol-name harness) "stamp" :null "type" "run")))

(defun romacs-agent-fill-skip-tests--blocks (harness blocks &optional n)
  "BLOCKS of one response, each (KIND CHUNKS WHOLE), in turn N or 1."
  (let* ((n (or n 1)) (id (format "msg-%d" n)))
    (if (eq harness 'claude)
        (cons (romacs-agent-fill-skip-tests--message-start id)
              (cl-loop for (kind chunks whole) in blocks for index from 0
                       append (romacs-agent-fill-skip-tests--claude-block id index kind chunks whole)))
      (cl-loop for (kind chunks whole) in blocks for index from 0
               append (romacs-agent-fill-skip-tests--codex-block
                       (format "%s-%d" id index) kind chunks whole "parent-thread" (format "turn-%d" n))))))

(defun romacs-agent-fill-skip-tests--claude-tool (id name input &optional output parent)
  (let ((call (romacs-agent-fill-skip-tests--claude-item
               (concat "msg-tool-" id)
               (romacs-mcp--object "id" id "input" input "name" name "type" "tool_use") parent)))
    (cons call
          (when output
            (list (cons "out" (romacs-mcp--object
                               "message" (romacs-mcp--object
                                          "content" (vector (romacs-mcp--object "content" output
                                                                                "tool_use_id" id "type" "tool_result")))
                               "parent_tool_use_id" (or parent :null) "type" "user")))))))

(defun romacs-agent-fill-skip-tests--codex-command (whole)
  (let* ((id "command-1")
         (started (romacs-mcp--object "aggregatedOutput" :null "command" "ls" "exitCode" :null
                                     "id" id "status" "inProgress" "type" "commandExecution"))
         (completed (copy-hash-table started))
         (output "indexed-file.el\n"))
    (puthash "aggregatedOutput" output completed)
    (puthash "exitCode" 0 completed)
    (puthash "status" "completed" completed)
    (append
     (list (romacs-agent-fill-skip-tests--codex "item/started" "parent-thread" "turn-1" "item" started)
           (romacs-agent-fill-skip-tests--codex "item/commandExecution/outputDelta" "parent-thread" "turn-1"
                                              "delta" output "itemId" id))
     (when whole
       (list (romacs-agent-fill-skip-tests--codex "item/completed" "parent-thread" "turn-1" "item" completed))))))

(defun romacs-agent-fill-skip-tests--whole (harness)
  (append
   (romacs-agent-fill-skip-tests--blocks harness '(("thinking" ("Inspect the index.\n" "Read the entry.") t)))
   (if (eq harness 'claude)
       (romacs-agent-fill-skip-tests--claude-tool "call-1" "Bash" (romacs-mcp--object "command" "ls") "indexed-file.el")
     (romacs-agent-fill-skip-tests--codex-command t))
   (if (eq harness 'claude)
       (cons (romacs-agent-fill-skip-tests--message-start "reply-1")
             (romacs-agent-fill-skip-tests--claude-block "reply-1" 0 "text" '("Found " "**the index**.") t))
     (romacs-agent-fill-skip-tests--codex-block "reply-1" "text" '("Found " "**the index**.") t))
   (romacs-agent-fill-skip-tests--turn-end harness 1 nil)))

(defun romacs-agent-fill-skip-tests--resume (harness)
  (append
   (list (cons "exit" 1) (romacs-agent-fill-skip-tests--run harness))
   (if (eq harness 'claude)
       (list (cons "out" (romacs-mcp--object "model" "sonnet" "session_id" "claude-thread"
                                           "subtype" "init" "type" "system")))
     (list (cons "in" (romacs-mcp--object "id" "thread/resume:1" "method" "thread/resume"
                                         "params" (romacs-mcp--object "threadId" "parent-thread")))
           (cons "out" (romacs-mcp--object "id" "thread/resume:1"
                                          "result" (romacs-mcp--object "thread" (romacs-mcp--object "id" "parent-thread"))))))
   (romacs-agent-fill-skip-tests--turn-start harness 2 "Continue the inventory")
   (romacs-agent-fill-skip-tests--blocks harness '(("text" ("Inventory resumed.") t)) 2)
   (romacs-agent-fill-skip-tests--turn-end harness 2 nil)))

(defun romacs-agent-fill-skip-tests--claude-subagent (stop)
  "Put a worker's whole records between the parent's deltas, ending if STOP."
  (let ((main (romacs-agent-fill-skip-tests--claude-block "main" 0 "text" '("Parent checks. " "Parent answer pending.") nil)))
    (append
     (romacs-agent-fill-skip-tests--claude-tool "spawn" "Agent"
                                               (romacs-mcp--object "description" "Audit the index" "prompt" "Check entries"))
     (list (romacs-agent-fill-skip-tests--message-start "main"))
     (seq-take main 2)
     (romacs-agent-fill-skip-tests--claude-tool "worker-call" "Bash" (romacs-mcp--object "command" "ls")
                                               "worker-hit.el" "spawn")
     (list (romacs-agent-fill-skip-tests--claude-item
            "child" (romacs-mcp--object "text" "Worker found a match." "type" "text") "spawn"))
     (nthcdr 2 main)
     (when stop (romacs-agent-fill-skip-tests--turn-end 'claude 1 t)))))

(defun romacs-agent-fill-skip-tests--codex-subagent ()
  (let* ((main (romacs-agent-fill-skip-tests--codex-block "main" "text" '("Parent checks. " "Parent answer pending.") nil))
         (child (romacs-agent-fill-skip-tests--codex-block "child" "text" '("Worker checks.\n" "Worker found a match.") t
                                                         "child-thread" "child-turn"))
         (spawn (romacs-mcp--object "agentsStates" (romacs-mcp--object "child-thread" (romacs-mcp--object "status" "running"))
                                    "id" "spawn" "prompt" "Audit the index" "receiverThreadIds" ["child-thread"]
                                    "tool" "spawnAgent" "type" "collabAgentToolCall"))
         (activity (romacs-mcp--object "agentPath" "/root/auditor" "agentThreadId" "child-thread" "id" "activity"
                                       "kind" "started" "type" "subAgentActivity")))
    ;; Other threads' text is not part of the parent's Codex transcript.
    (append (list (romacs-agent-fill-skip-tests--codex "item/completed" "parent-thread" "turn-1" "item" spawn)
                  (romacs-agent-fill-skip-tests--codex "item/completed" "parent-thread" "turn-1" "item" activity))
            (seq-take main 2) (seq-take child 2) (nthcdr 2 main) (nthcdr 2 child))))

(defun romacs-agent-fill-skip-tests--lines (records)
  "Serialize RECORDS like the supervisor, with keys in lexical order."
  (cl-loop for (key . value) in records for seq from 1
           collect (concat (romacs-agent--json (romacs-mcp--object key value "seq" seq "t" (+ 1794600000.25 seq))) "\n")))

(defun romacs-agent-fill-skip-tests--with-records (harness store records exercise)
  "Call EXERCISE with a fresh session and its RECORDS in STORE."
  (let* ((root (make-temp-file "fill-skip-" t))
         (process-environment (cons (concat "XDG_STATE_HOME=" root "/state") process-environment))
         (romacs-agent-store--db nil)
         (romacs-agent-events--imported (make-hash-table :test #'equal))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (id "f1110000-2222-4333-8444-555566667777")
         (dir (expand-file-name id (romacs-agent--state-root)))
         (journal (expand-file-name "journal.jsonl" dir))
         (lines (romacs-agent-fill-skip-tests--lines records))
         (session (romacs-agent--make :id id :dir dir :cwd root :harness harness :provider (symbol-name harness)
                                      :harness-session (if (eq harness 'claude) "claude-thread" "parent-thread")
                                      :state 'detached)))
    (unwind-protect
        (progn
          (make-directory dir t)
          (let ((coding-system-for-write 'utf-8-unix))
            (write-region (apply #'concat lines) nil journal nil 'silent))
          (when (eq store 'sqlite)
            (should (sqlite-available-p))
            (should (romacs-agent-test-import session t))
            (delete-file journal))
          (should (eq (and (romacs-agent-events-p session) t) (eq store 'sqlite)))
          (funcall exercise session lines))
      (when (cdr romacs-agent-store--db) (sqlite-close (cdr romacs-agent-store--db)))
      (delete-directory root t))))

(defun romacs-agent-fill-skip-tests--with-turn (harness store records exercise)
  "Call EXERCISE with a session whose turn begins before RECORDS."
  (romacs-agent-fill-skip-tests--with-records
   harness store (append (list (romacs-agent-fill-skip-tests--run harness))
                         (romacs-agent-fill-skip-tests--turn-start harness 1 "Check the index") records)
   exercise))

(defun romacs-agent-fill-skip-tests--place (session lines record)
  "Return the place of one-based RECORD in LINES, in SESSION's reader units."
  (when record
    (if (romacs-agent-events-p session) record
      (cl-loop for line in lines repeat (1- record) sum (string-bytes line)))))

(defun romacs-agent-fill-skip-tests--chat (session from earlier)
  (let ((tail (symbol-function 'romacs-agent-tail-start)))
    (with-temp-buffer
      (romacs-agent-log-mode)
      (setq romacs-agent-log--session session
            romacs-agent-log--end (point-min-marker)
            romacs-agent-log--input (point-min-marker))
      (set-marker-insertion-type romacs-agent-log--end t)
      ;; Choose the record boundary independently of how the tail finds it.
      (cl-letf (((symbol-function 'romacs-agent-log--fill-journal) #'ignore)
                ((symbol-function 'romacs-agent-tail-start)
                 (lambda (&rest args) (or from (apply tail args)))))
        (romacs-agent-log-source-fill romacs-agent-log-local session))
      (when earlier (romacs-agent-log-source-earlier romacs-agent-log-local session))
      (buffer-substring (point-min) romacs-agent-log--end))))

(defun romacs-agent-fill-skip-tests--fill (session from earlier &optional no-skip)
  "Return (CHAT . PARSED-CLAUDE-DELTAS), disabling the harness skip if NO-SKIP."
  (let ((get (symbol-function 'romacs-agent--harness-get))
        (parse (symbol-function 'json-parse-string))
        (replay (symbol-function 'romacs-agent-log--replay))
        (in-replay nil) (parsed 0))
    (cl-letf (((symbol-function 'romacs-agent--harness-get)
               (lambda (session key) (unless (and no-skip (eq key :streamed-skip)) (funcall get session key))))
              ((symbol-function 'romacs-agent-log--replay)
               (lambda (&rest args)
                 (let ((previous in-replay))
                   (unwind-protect (progn (setq in-replay t) (apply replay args))
                     (setq in-replay previous)))))
              ((symbol-function 'json-parse-string)
               (lambda (line &rest args)
                 (when (and in-replay (string-prefix-p "{\"out\":{\"api_message_id\":" line)
                            (string-match-p "\"type\":\"content_block_delta\"" line))
                   (cl-incf parsed))
                 (apply parse line args))))
      (cons (romacs-agent-fill-skip-tests--chat session from earlier) parsed))))

(defun romacs-agent-fill-skip-tests--faces (chat &optional expected)
  "Keep CHAT's text and faces, allowing added thinking faces on whitespace.
EXPECTED, when given with identical text, supplies the original faces."
  (let ((copy (substring-no-properties chat))
        (expected (and expected (string= chat expected) expected)))
    (dotimes (i (length chat) copy)
      (let ((face (get-text-property i 'face chat))
            (font (get-text-property i 'font-lock-face chat)))
        (when (and face
                   (not (and expected (eq face 'romacs-agent-log-thinking)
                             (not (get-text-property i 'face expected))
                             (string-match-p "[[:space:]\n\r\f\v]" (char-to-string (aref chat i))))))
          (put-text-property i (1+ i) 'face face copy))
        (when font (put-text-property i (1+ i) 'font-lock-face font copy))))))

(defun romacs-agent-fill-skip-tests--without-duplicate (baseline suffix)
  "Drop one leading SUFFIX before its whole block in BASELINE."
  (let* ((body (1+ (string-search "\n" baseline)))
         (mark (concat (romacs-agent-glyph 'thinking) " "))
         (start (if (string-prefix-p mark (substring baseline body)) (+ body (length mark)) body))
         (end (+ start (length suffix))))
    (when (and (string-prefix-p suffix (substring baseline start))
               (string-search suffix baseline end))
      (concat (substring baseline 0 start) (substring baseline end)))))

(defun romacs-agent-fill-skip-tests--face-differences (expected actual)
  "When the text matches, list each differing face in EXPECTED and ACTUAL."
  (when (string= expected actual)
    (cl-loop for i below (length actual)
             append (cl-loop for prop in '(face font-lock-face)
                             for before = (get-text-property i prop expected)
                             for after = (get-text-property i prop actual)
                             unless (equal before after)
                             collect (list i (substring-no-properties actual i (1+ i)) prop before after)))))

(defun romacs-agent-fill-skip-tests--equal (actual baseline harness &optional duplicate)
  "Compare ACTUAL's text and faces to BASELINE, allowing one leading DUPLICATE."
  (let* ((baseline (romacs-agent-fill-skip-tests--faces baseline))
         (without (and duplicate (romacs-agent-fill-skip-tests--without-duplicate baseline duplicate)))
         (expected (if (and without (string= actual without)) without baseline))
         (actual (romacs-agent-fill-skip-tests--faces actual (and (eq harness 'claude) expected))))
    (ert-info ((format "No skip: %S\nFill: %S\nFace differences: %S"
                       (substring-no-properties baseline) (substring-no-properties actual)
                       (romacs-agent-fill-skip-tests--face-differences expected actual)))
      (should (equal-including-properties actual expected)))))

(defun romacs-agent-fill-skip-tests--required (chat required)
  "Require each string in REQUIRED in CHAT, or an exact count for a pair."
  (dolist (text required)
    (if (stringp text)
        (should (string-search text chat))
      (let ((needle (car text)) (start 0))
        (should (= (cdr text)
                   (cl-loop for at = (string-search needle chat start)
                            while at count at do (setq start (+ at (length needle))))))))))

(defun romacs-agent-fill-skip-tests--check (harness store records required &optional window)
  (romacs-agent-fill-skip-tests--with-turn
   harness store records
   (lambda (session lines)
     (let* ((needle (car window))
            (record (when needle (1+ (or (cl-position-if (lambda (line) (string-search needle line)) lines)
                                         (ert-fail (list 'missing-record needle))))))
            (from (romacs-agent-fill-skip-tests--place session lines record))
            (earlier (eq (cadr window) 'earlier))
            (baseline (car (romacs-agent-fill-skip-tests--fill session from earlier t)))
            (actual (car (romacs-agent-fill-skip-tests--fill session from earlier))))
       (romacs-agent-fill-skip-tests--required baseline required)
       (romacs-agent-fill-skip-tests--equal actual baseline harness
                                          (and (eq harness 'claude) (eq (cadr window) 'cut) needle))))))

(cl-defmacro romacs-agent-fill-skip-tests--case (name (harness store &rest harnesses) &rest body)
  "Define a test for each HARNESS and STORE, with BODY as its check."
  (declare (indent 2))
  `(progn
     ,@(cl-loop for h in (or harnesses '(claude codex)) append
                (cl-loop for s in '(jsonl sqlite)
                         collect `(ert-deftest ,(intern (format "romacs-agent-fill-skip-%s-%s-%s" h s name)) ()
                                    (let ((,harness ',h) (,store ',s))
                                      ,@body))))))

(romacs-agent-fill-skip-tests--case stopped-in-text (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (append (romacs-agent-fill-skip-tests--blocks
            harness '(("thinking" ("First block was finished.") t)
                      ("text" ("Second block " "was still coming.") nil)))
           (romacs-agent-fill-skip-tests--turn-end harness 1 t))
   '("First block was finished." "Second block was still coming." "Interrupted")))

(romacs-agent-fill-skip-tests--case stopped-in-thinking (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (append (romacs-agent-fill-skip-tests--blocks
            harness '(("text" ("I found " "the entry.") t)
                      ("thinking" ("Checking " "an open question.") nil)))
           (romacs-agent-fill-skip-tests--turn-end harness 1 t))
   '("I found the entry." "Checking an open question." "Interrupted")))

(romacs-agent-fill-skip-tests--case stopped-between-blocks (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (append (romacs-agent-fill-skip-tests--blocks harness '(("thinking" ("We can narrow the search.") t)))
           (romacs-agent-fill-skip-tests--turn-end harness 1 t))
   '("We can narrow the search." "Interrupted")))

(romacs-agent-fill-skip-tests--case crash-and-restart (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (append (romacs-agent-fill-skip-tests--blocks harness '(("text" ("Before the crash: " "one result.") nil)))
           (romacs-agent-fill-skip-tests--resume harness))
   '("Before the crash: one result." "harness exited (1)" "Continue the inventory" "Inventory resumed.")))

(romacs-agent-fill-skip-tests--case still-streaming (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (romacs-agent-fill-skip-tests--blocks harness '(("text" ("The inventory " "currently shows") nil)))
   '("The inventory currently shows")))

(romacs-agent-fill-skip-tests--case whole-turn (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store (romacs-agent-fill-skip-tests--whole harness)
   '("Inspect the index." "Read the entry." "indexed-file.el" "the index")))

(romacs-agent-fill-skip-tests--case subagent-beside-streaming-parent (harness store claude)
  (romacs-agent-fill-skip-tests--check
   harness store (romacs-agent-fill-skip-tests--claude-subagent nil)
   '("Parent checks. Parent answer pending." "worker-hit.el" "Worker found a match.")))

(romacs-agent-fill-skip-tests--case subagent-beside-interrupted-parent (harness store claude)
  (romacs-agent-fill-skip-tests--check
   harness store (romacs-agent-fill-skip-tests--claude-subagent t)
   '("Parent checks. Parent answer pending." "worker-hit.el" "Worker found a match." "Interrupted")))

(romacs-agent-fill-skip-tests--case subagent-streaming (harness store codex)
  (romacs-agent-fill-skip-tests--check
   harness store (romacs-agent-fill-skip-tests--codex-subagent)
   '("Parent checks. Parent answer pending." "Audit the index")))

(romacs-agent-fill-skip-tests--case from-inside-thinking (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (romacs-agent-fill-skip-tests--blocks harness '(("thinking" ("Check the first page.\n" "Then check the last.") t)))
   (if (eq harness 'claude)
       '("Check the first page." ("Then check the last." . 2))
     '("Then check the last."))
   '("Then check the last." cut)))

(romacs-agent-fill-skip-tests--case from-inside-text (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (romacs-agent-fill-skip-tests--blocks harness '(("text" ("The first entry is green. " "The next is blue.") t)))
   (if (eq harness 'claude)
       '("The first entry is green." ("The next is blue." . 2))
     '("The next is blue."))
   '("The next is blue." cut)))

(romacs-agent-fill-skip-tests--case earlier-ends-before-whole (harness store)
  (romacs-agent-fill-skip-tests--check
   harness store
   (romacs-agent-fill-skip-tests--blocks harness '(("text" ("The tally " "has just arrived.") t)))
   '(("The tally has just arrived." . 2))
   (list (if (eq harness 'claude) "\"type\":\"assistant\"" "\"method\":\"item/completed\"") 'earlier)))

(romacs-agent-fill-skip-tests--case running-command (harness store codex)
  (romacs-agent-fill-skip-tests--check harness store (romacs-agent-fill-skip-tests--codex-command nil)
                                       '("running: 1 line so far" "indexed-file.el")))

(romacs-agent-fill-skip-tests--case earlier-ends-before-command-completion (harness store codex)
  (romacs-agent-fill-skip-tests--check harness store (romacs-agent-fill-skip-tests--codex-command t)
                                       '("running: 1 line so far" "indexed-file.el")
                                       '("\"method\":\"item/completed\"" earlier)))

(romacs-agent-fill-skip-tests--case covered-deltas-are-unparsed (harness store claude)
  (romacs-agent-fill-skip-tests--with-turn
   harness store (romacs-agent-fill-skip-tests--whole harness)
   (lambda (session _lines)
     (should (= 4 (cdr (romacs-agent-fill-skip-tests--fill session nil nil t))))
     (should (= 0 (cdr (romacs-agent-fill-skip-tests--fill session nil nil)))))))

(romacs-agent-fill-skip-tests--case interrupted-deltas-are-parsed (harness store claude)
  (romacs-agent-fill-skip-tests--with-turn
   harness store (append (romacs-agent-fill-skip-tests--blocks harness '(("text" ("Still " "answering.") nil)))
                         (romacs-agent-fill-skip-tests--turn-end harness 1 t))
   (lambda (session _lines)
     (should (= 2 (cdr (romacs-agent-fill-skip-tests--fill session nil nil)))))))

(defun romacs-agent-fill-skip-tests--claude-streamed-tool (message index)
  "A Bash call in MESSAGE's block INDEX, its delta, whole record and result."
  (let* ((input (romacs-mcp--object "command" "ls"))
         (tool (romacs-mcp--object "id" "call-a" "input" input "name" "Bash" "type" "tool_use")))
    (list
     (romacs-agent-fill-skip-tests--claude-stream
      message (romacs-mcp--object "content_block" (romacs-mcp--object "id" "call-a" "input" (romacs-mcp--object)
                                                                  "name" "Bash" "type" "tool_use")
                                 "index" index "type" "content_block_start"))
     (romacs-agent-fill-skip-tests--claude-stream
      message (romacs-mcp--object "delta" (romacs-mcp--object "partial_json" (romacs-agent--json input)
                                                             "type" "input_json_delta")
                                 "index" index "type" "content_block_delta"))
     (romacs-agent-fill-skip-tests--claude-stream
      message (romacs-mcp--object "index" index "type" "content_block_stop"))
     (romacs-agent-fill-skip-tests--claude-item message tool)
     (cadr (romacs-agent-fill-skip-tests--claude-tool "call-a" "Bash" input "index.el")))))

(defun romacs-agent-fill-skip-tests--claude-text-message (id chunks)
  "A Claude message ID with one finished text block made of CHUNKS."
  (cons (romacs-agent-fill-skip-tests--message-start id)
        (romacs-agent-fill-skip-tests--claude-block id 0 "text" chunks t)))

(defun romacs-agent-fill-skip-tests--seed-message (session id)
  "Load SESSION's current message ID from its complete record stream."
  (let ((full (romacs-agent-replay-copy session nil))
        (romacs-agent-event-functions nil))
    (romacs-agent--read-journal session (lambda (record) (romacs-agent-replay-record full record)))
    (should (equal (romacs-agent-message full) id))
    (setf (romacs-agent-message session) (romacs-agent-message full))))

(defun romacs-agent-fill-skip-tests--opening-fill (session from)
  "Return the chat from FROM and the copy's message before its first record."
  (let ((replay (symbol-function 'romacs-agent-replay-record))
        (first t) (message nil))
    (cl-letf (((symbol-function 'romacs-agent-replay-record)
               (lambda (copy record)
                 (when first (setq message (romacs-agent-message copy) first nil))
                 (funcall replay copy record))))
      (let ((chat (car (romacs-agent-fill-skip-tests--fill session from nil))))
        (should-not first)
        (cons chat message)))))

(defun romacs-agent-fill-skip-tests--check-live-window (store records id needle body &optional duplicate)
  "Fill from NEEDLE with live message ID and require the whole transcript BODY."
  (romacs-agent-fill-skip-tests--with-turn
   'claude store records
   (lambda (session lines)
     (romacs-agent-fill-skip-tests--seed-message session id)
     (let* ((record (1+ (or (cl-position-if (lambda (line) (string-search needle line)) lines)
                            (ert-fail (list 'missing-record needle)))))
            (place (romacs-agent-fill-skip-tests--place session lines record))
            (romacs-agent-log-records (- (1+ (length lines)) record))
            ;; SQLite reaches this cut through its record limit.  JSONL
            ;; selects prompts, so supply the same boundary as a byte offset.
            (from (unless (eq store 'sqlite) place)))
       (when (eq store 'sqlite)
         (should (equal place (romacs-agent-tail-start session romacs-agent-log-turns romacs-agent-log-records))))
       (let* ((baseline (car (romacs-agent-fill-skip-tests--fill session from nil t)))
              (fill (romacs-agent-fill-skip-tests--opening-fill session from))
              (chat (car fill))
              (header (substring-no-properties (romacs-agent-log--earlier-line place))))
         (should (equal (substring-no-properties chat) (concat header body)))
         (romacs-agent-fill-skip-tests--equal chat baseline 'claude duplicate)
         (should-not (cdr fill))
         (should (equal (romacs-agent-message session) id)))))))

(defun romacs-agent-fill-skip-tests--claude-text-after-thinking (id chunks whole)
  "Claude message ID with a whole thinking block and the text CHUNKS."
  (append (list (romacs-agent-fill-skip-tests--message-start id))
          (romacs-agent-fill-skip-tests--claude-block id 0 "thinking" '("Before the report.") t)
          (romacs-agent-fill-skip-tests--claude-block id 1 "text" chunks whole)))

(romacs-agent-fill-skip-tests--case live-window-third-block (harness store claude)
  (let* ((reply '("Résumé from the file.\n" "The inventory is complete."))
         (records (append (romacs-agent-fill-skip-tests--claude-text-after-thinking "msg-a" '("I will inspect it.") t)
                          (romacs-agent-fill-skip-tests--claude-streamed-tool "msg-a" 2)
                          (romacs-agent-fill-skip-tests--claude-text-message "msg-b" reply))))
    (romacs-agent-fill-skip-tests--check-live-window
     store records "msg-b" "\"type\":\"input_json_delta\""
     (concat "  $ ls · index.el\n\n" (apply #'concat reply) "\n"))))

(romacs-agent-fill-skip-tests--case live-window-second-block (harness store claude)
  (let* ((first '("First report: " "the index is readable."))
         (reply '("Second report: " "the inventory is complete."))
         (records (append (romacs-agent-fill-skip-tests--claude-text-after-thinking "msg-a" first t)
                          (romacs-agent-fill-skip-tests--claude-text-message "msg-b" reply))))
    (romacs-agent-fill-skip-tests--check-live-window
     store records "msg-b" (cadr first)
     (concat (apply #'concat first) "\n" (apply #'concat reply) "\n") (cadr first))))

(romacs-agent-fill-skip-tests--case live-window-second-block-cut-short (harness store claude)
  (let* ((first '("First report: " "the index is readable."))
         (reply '("Second report: " "the inventory is complete."))
         (records (append (romacs-agent-fill-skip-tests--claude-text-after-thinking "msg-a" first nil)
                          ;; The supervisor stopped before it journaled an exit.
                          (list (romacs-agent-fill-skip-tests--run harness))
                          (romacs-agent-fill-skip-tests--turn-start harness 2 "Continue the inventory")
                          (romacs-agent-fill-skip-tests--claude-text-message "msg-b" reply))))
    (romacs-agent-fill-skip-tests--check-live-window
     store records "msg-b" (cadr first)
     (concat (cadr first) "\n\n\n▌ ❯ Continue the inventory\n\n"
             (apply #'concat reply) "\n"))))

(romacs-agent-fill-skip-tests--case live-window-last-block-whole (harness store claude)
  (let ((reply '("Final report: " "the inventory is complete.")))
    (romacs-agent-fill-skip-tests--check-live-window
     store (romacs-agent-fill-skip-tests--claude-text-after-thinking "msg-a" reply t) "msg-a" (cadr reply)
     (concat (apply #'concat reply) "\n") (cadr reply))))

(romacs-agent-fill-skip-tests--case live-window-last-block-streaming (harness store claude)
  (let ((reply '("Final report: " "the inventory is still running.")))
    (romacs-agent-fill-skip-tests--check-live-window
     store (romacs-agent-fill-skip-tests--claude-text-after-thinking "msg-a" reply nil) "msg-a" (cadr reply)
     (concat (cadr reply) "\n"))))

(ert-deftest romacs-agent-fill-skip-claude-only-a-delta-marks-a-message-streamed ()
  (let ((records (romacs-agent-fill-skip-tests--blocks 'claude '(("thinking" ("A thought.") t)
                                                                 ("text" ("An unfinished reply.") nil)))))
    (romacs-agent-fill-skip-tests--with-records
     'claude 'jsonl records
     (lambda (session _lines)
       (let ((copy (romacs-agent-replay-copy session nil))
             (romacs-agent-event-functions nil)
             (seen nil))
         (romacs-agent--read-journal
          session
          (lambda (record)
            (romacs-agent-replay-record copy record)
            (push (list (romacs-agent-message copy) (gethash "msg-1" (romacs-agent-streamed copy))) seen)))
         (should (equal (nreverse seen)
                        '(("msg-1" nil) ("msg-1" nil) ("msg-1" t) ("msg-1" t)
                          ("msg-1" t) ("msg-1" t) ("msg-1" t)))))))))

;; The host drops a tool's input deltas (`input_delta', host.rs): what a
;; reader makes of a reply is the same without them.
(ert-deftest romacs-agent-fill-skip-claude-input-deltas-say-nothing ()
  (let* ((start (romacs-agent-fill-skip-tests--message-start "msg-a"))
         (thinking (romacs-agent-fill-skip-tests--claude-block "msg-a" 0 "thinking" '("Before " "the call.") t))
         (text (romacs-agent-fill-skip-tests--claude-block "msg-a" 1 "text" '("I will " "look.") t))
         (tool (romacs-agent-fill-skip-tests--claude-streamed-tool "msg-a" 2))
         (second (cons (romacs-agent-fill-skip-tests--message-start "msg-b")
                       (romacs-agent-fill-skip-tests--claude-streamed-tool "msg-b" 0))))
    (dolist (records (list (append (list start) thinking text tool
                                   (list (romacs-agent-fill-skip-tests--message-start "msg-c"))
                                   (romacs-agent-fill-skip-tests--claude-block "msg-c" 0 "text" '("Done.") t)
                                   (romacs-agent-fill-skip-tests--turn-end 'claude 1 nil))
                           ;; A message that is a call alone, then one cut short.
                           (append second (list start) thinking
                                   (romacs-agent-fill-skip-tests--claude-block "msg-a" 1 "text" '("Cut") nil)
                                   (romacs-agent-fill-skip-tests--turn-end 'claude 1 'interrupted))))
      (let ((without (cl-remove-if (lambda (record) (string-search "input_json_delta" (romacs-agent--json (cdr record)))) records)))
        (should (= 1 (- (length records) (length without)) ))
        (dolist (store '(jsonl sqlite))
          (let (chats)
            (dolist (these (list records without))
              (romacs-agent-fill-skip-tests--with-turn
               'claude store these
               (lambda (session _lines)
                 (push (car (romacs-agent-fill-skip-tests--fill session nil nil t)) chats))))
            ;; The text and its faces: a row's own record number may differ.
            (should (equal-including-properties (romacs-agent-fill-skip-tests--faces (nth 0 chats))
                                                (romacs-agent-fill-skip-tests--faces (nth 1 chats))))))))))

(provide 'romacs-agent-fill-skip-tests)
;;; romacs-agent-fill-skip-tests.el ends here
