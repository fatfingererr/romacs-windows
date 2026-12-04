;;; romacs-agent-codex-history.el --- Read Codex rollouts -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Discover Codex rollouts and decode their recorded conversations.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent-transcript)
(require 'romacs-agent-record)
(require 'romacs-mcp)
(declare-function romacs-agent--text-of "romacs-agent" (content))
(declare-function romacs-agent--uuid-p "romacs-agent" (id))
(declare-function romacs-agent--home "romacs-agent" (harness config-dir))
(declare-function romacs-agent--harness-get "romacs-agent" (session key))
(declare-function romacs-agent--codex-decode-item "romacs-agent-codex" (type id item completed shown))
(declare-function romacs-agent-history--rpc-server "romacs-agent-history" (harness config-dir))
(declare-function romacs-agent-history--rpc-call "romacs-agent-history" (entry method params &optional notify collect-notes))
(declare-function romacs-agent-incoming-of "romacs-agent-tools" (text))
(defvar romacs-agent-codex-program)
(defvar romacs-agent-codex-arguments)

(defun romacs-agent-codex-history--field (object &rest keys)
  "OBJECT's value at KEYS, each a key of the object the last one gave."
  (while (and keys (hash-table-p object)) (setq object (gethash (pop keys) object)))
  (and (null keys) object))

(defun romacs-agent-codex-history--keep (object)
  "Whether Codex's rollout line OBJECT is one its history reads."
  (pcase (gethash "type" object)
    ((or "session_meta" "turn_context") t)
    ("response_item"
     (member (romacs-agent-codex-history--field object "payload" "type")
             '("message" "function_call" "function_call_output" "custom_tool_call" "custom_tool_call_output"
               "local_shell_call" "web_search_call")))
    ("event_msg"
     (pcase (romacs-agent-codex-history--field object "payload" "type")
       ((or "user_message" "task_complete" "token_count") t)
       ("item_completed" (equal (romacs-agent-codex-history--field object "payload" "item" "type") "UserMessage"))))))

(defun romacs-agent-codex-history--find (dir id)
  "Codex's rollout of thread ID under DIR, whatever day it began, or nil."
  (car (file-expand-wildcards (expand-file-name (format "sessions/*/*/*/rollout-*-%s.jsonl" id) dir))))

(defun romacs-agent-codex-history--prompt (payload)
  "The user's typed text in a Codex event PAYLOAD, or nil."
  (pcase (gethash "type" payload)
    ("user_message" (romacs-agent--value (gethash "message" payload)))
    ("item_completed" (romacs-agent--text-of (gethash "content" (gethash "item" payload))))))

(defun romacs-agent-codex-history--input (payload)
  (let ((arguments (gethash "arguments" payload)) (input (gethash "input" payload)))
    (cond ((stringp arguments)
           (let ((object (ignore-errors (json-parse-string arguments :object-type 'hash-table
                                                           :null-object :null :false-object :false))))
             (if (hash-table-p object)
                 (progn (when (and (gethash "cmd" object) (not (gethash "command" object)))
                          (puthash "command" (gethash "cmd" object) object))
                        object)
               (romacs-mcp--object "code" arguments))))
          ((stringp input) (romacs-mcp--object "code" input))
          (t nil))))

(defun romacs-agent-codex-history--output (output)
  (cond ((stringp output) output)
        ((vectorp output) (romacs-agent--text-of output))
        ((hash-table-p output) (or (gethash "output" output) (romacs-agent--text-of (or (gethash "content" output) ""))))
        (t "")))

(defun romacs-agent-codex-history--response (type payload message)
  "Events of a Codex response of TYPE, PAYLOAD and assistant MESSAGE number."
  (pcase type
    ("message"
     (when (equal (gethash "role" payload) "assistant")
       (let ((id (format "history:%d" message))
             (text (romacs-agent--text-of (gethash "content" payload))))
         (unless (string-empty-p text)
           (list (list :type 'delta :text (concat text "\n") :message id)
                 (list :type 'message-end :message id))))))
    ((or "function_call" "custom_tool_call")
     (let ((name (gethash "name" payload)))
       (list (list :type 'tool :state 'started :id (gethash "call_id" payload)
                   :name (if (member name '("exec_command" "shell")) "Bash" name)
                   :input (romacs-agent-codex-history--input payload)))))
    ((or "function_call_output" "custom_tool_call_output")
     (list (list :type 'tool :state 'completed :id (gethash "call_id" payload)
                 :output (romacs-agent-codex-history--output (gethash "output" payload)))))
    (_ (let ((id (or (romacs-agent--value (gethash "call_id" payload))
                     (romacs-agent--value (gethash "id" payload)))))
         (list (list :type 'tool :state 'started :id id :name type :input nil)
               (list :type 'tool :state 'completed :id id :output ""))))))

(defun romacs-agent-codex-history--usage (payload)
  "What the token usage in PAYLOAD says about the conversation, or nil."
  (let* ((info (gethash "info" payload))
         (usage (and (hash-table-p info) (gethash "last_token_usage" info))))
    (when (hash-table-p usage)
      (list :type 'meta :context-used (gethash "input_tokens" usage)
            :context-window (romacs-agent--value (gethash "model_context_window" info))))))

(defun romacs-agent-codex-history--turn-start (payload)
  "Events beginning a turn from PAYLOAD, or nil."
  (when-let* ((prompt (romacs-agent-codex-history--prompt payload)))
    (if-let* ((incoming (romacs-agent-incoming-of prompt)))
        (mapcar (lambda (note) (append (list :type 'arrival) note)) incoming)
      (when (romacs-agent-transcript-title prompt)
        (list (list :type 'input :text prompt))))))

(defun romacs-agent-codex-history--tag (event at)
  "Attach transcript coordinate AT to EVENT when AT is non-nil."
  (if at (append event (list :at at)) event))

(defun romacs-agent-codex-history--events (objects &optional above below)
  "A Codex rollout's OBJECTS as chat events.
Each entry is a hash table, `(AT . TABLE)' with transcript coordinate
`(SEGMENT . OFFSET)', or a prebuilt page event (`large').  ABOVE and
BELOW indicate unread pages before or after OBJECTS."
  (let ((events nil) (turn (and above 'above)) (last nil) (model nil) (messages 0))
    (cl-flet ((close ()
                (when (if (eq turn 'above) events turn)
                  (push (list :type 'done :duration (and (stringp turn) (romacs-agent-transcript-duration turn last)))
                        events))
                (setq turn nil)))
      (dolist (entry objects)
        (let* ((tagged (and (consp entry) (hash-table-p (cdr entry))))
               (at (and tagged (car entry)))
               (line (if tagged (cdr entry) entry))
               (payload (and (hash-table-p line) (gethash "payload" line))))
          (cond
           ((not (hash-table-p line)) (push line events))
           ((hash-table-p payload)
            (let ((kind (gethash "type" line)) (type (gethash "type" payload)) (time (gethash "timestamp" line)))
              (setq last (or time last))
              (pcase kind
                ("turn_context"
                 (when-let* ((name (romacs-agent--value (gethash "model" payload)))
                             ((and (stringp name) (not (equal name model)))))
                   (setq model name)
                   (push (list :type 'meta :model name) events)))
                ("event_msg"
                 (pcase type
                   ("task_complete" (close))
                   ("token_count" (when-let* ((u (romacs-agent-codex-history--usage payload))) (push u events)))
                   (_ (when-let* ((begun (romacs-agent-codex-history--turn-start payload)))
                        (close)
                        (setq turn time)
                        (dolist (ev begun) (push (romacs-agent-codex-history--tag ev at) events))))))
                ("response_item"
                 (when (and (equal type "message") (equal (gethash "role" payload) "assistant")) (cl-incf messages))
                 (dolist (ev (romacs-agent-codex-history--response type payload messages))
                   (push (romacs-agent-codex-history--tag ev at) events)))))))))
      (unless below (close)))
    (nreverse events)))

(defun romacs-agent-codex-history--page-events (items above below)
  "Convert a Rust page's ITEMS from a Codex rollout into chat events.
ABOVE and BELOW indicate unread content before or after this page."
  (romacs-agent-codex-history--events
   (delq nil (mapcar (lambda (item)
                       (pcase item
                         (`(line ,seg ,off ,text)
                          (when-let* ((table (romacs-agent-transcript-parse text)))
                            (cons (cons seg off) table)))
                         (`(large ,seg ,off ,bytes)
                          (list :type 'large :bytes bytes :at (cons seg off)))))
                     items))
   above below))

(defun romacs-agent-codex-history--can-rpc-p (config-dir id)
  "Whether rollout-less Codex thread ID under CONFIG-DIR can query `app-server'."
  (and (stringp id) (not (string-empty-p id))
       (or (not (equal romacs-agent-codex-program "codex"))
           (and (romacs-agent--uuid-p id)
                (let ((home (romacs-agent--home 'codex config-dir)))
                  (and (file-directory-p home)
                       (or (file-expand-wildcards (expand-file-name "state_*.sqlite" home))
                           (file-expand-wildcards (expand-file-name "thread_history_*.sqlite" home)))))))))

(defun romacs-agent-codex-history--rpc-spec (config-dir)
  "Return lazy `codex app-server' RPC spawn spec for CONFIG-DIR."
  (list (append (list romacs-agent-codex-program) romacs-agent-codex-arguments '("app-server"))
        (list (concat "CODEX_HOME=" (romacs-agent--home 'codex config-dir)))
        "initialize"
        (romacs-mcp--object "clientInfo" (romacs-mcp--object "name" "romacs-history" "version" "0"))
        '("initialized")))

(defun romacs-agent-codex-history--item-events (item)
  "Decode one `thread/items/list' ITEM into chat events."
  (let ((type (gethash "type" item)) (id (gethash "id" item)))
    (if (equal type "userMessage")
        (let ((text (or (romacs-agent--value (gethash "text" item))
                        (romacs-agent--text-of (gethash "content" item)))))
          (when (and (stringp text) (not (string-empty-p text)))
            (if-let* ((incoming (romacs-agent-incoming-of text)))
                (mapcar (lambda (note) (append (list :type 'arrival) note)) incoming)
              (when (romacs-agent-transcript-title text)
                (list (list :type 'input :text text))))))
      (cl-remove-if (lambda (ev) (eq (plist-get ev :type) 'record-state))
                    (romacs-agent--codex-decode-item type id item t nil)))))

(defun romacs-agent-codex-history--turn-items (server thread-id turn-id)
  "Fetch all items for TURN-ID of THREAD-ID from Codex SERVER."
  (let ((cursor nil) (more t) (out nil))
    (while more
      (let* ((params (romacs-mcp--object "threadId" thread-id "turnId" turn-id
                                         "limit" 200 "sortDirection" "asc"))
             (_ (when cursor (puthash "cursor" cursor params)))
             (reply (car (romacs-agent-history--rpc-call server "thread/items/list" params)))
             (res (and (hash-table-p reply) (gethash "result" reply)))
             (data (and (hash-table-p res) (gethash "data" res))))
        (when (vectorp data) (dotimes (i (length data)) (push (aref data i) out)))
        (setq cursor (and (hash-table-p res) (romacs-agent--value (gethash "nextCursor" res)))
              more (and (stringp cursor) (not (string-empty-p cursor))))))
    (nreverse out)))

(defun romacs-agent-codex-history--open-rpc (seg)
  "Open a lazy cursor-paged `codex app-server' handle for rollout-less SEG."
  (when-let* ((thread-id (plist-get seg :id))
              (config-dir (plist-get seg :config-dir))
              (_server (romacs-agent-history--rpc-server 'codex config-dir)))
    (let ((cursor nil) (done nil) (first-page t) (skip-prompt (plist-get seg :skip-active-prompt)))
      (list :rpc t
            :page
            (lambda (_budget _below)
              (let ((server (and (not done) (romacs-agent-history--rpc-server 'codex config-dir))))
                (if (not server) (cons nil nil)
                  (let* ((params (romacs-mcp--object "threadId" thread-id "limit" 8
                                                     "sortDirection" "desc" "itemsView" "notLoaded"))
                         (_ (when cursor (puthash "cursor" cursor params)))
                         (reply (car (romacs-agent-history--rpc-call server "thread/turns/list" params)))
                         (res (and (hash-table-p reply) (gethash "result" reply)))
                         (turns (and (hash-table-p res) (append (gethash "data" res) nil)))
                         (newest (car turns))
                         (next (and (hash-table-p res) (romacs-agent--value (gethash "nextCursor" res))))
                         (events nil))
                    (setq cursor next done (not (and (stringp next) (not (string-empty-p next)))))
                    (dolist (turn (nreverse turns))
                      (when-let* ((tid (and (hash-table-p turn) (gethash "id" turn))))
                        (let* ((items (romacs-agent-codex-history--turn-items server thread-id tid))
                               (tevs (cl-mapcan #'romacs-agent-codex-history--item-events items))
                               (first-in (cl-find 'input tevs :key (lambda (e) (plist-get e :type)))))
                          (unless (and first-page skip-prompt (eq turn newest)
                                       (equal (plist-get first-in :text) skip-prompt))
                            (setq events (nconc events tevs (list (list :type 'done))))))))
                    (setq first-page nil)
                    (cons events (not done))))))))))

(provide 'romacs-agent-codex-history)
;;; romacs-agent-codex-history.el ends here
