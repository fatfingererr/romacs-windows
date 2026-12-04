;;; romacs-agent-agy.el --- Antigravity CLI, as Romacs runs it  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Antigravity CLI's driver (`romacs-agent-define-harness'): one `agy acp'
;; process per session, JSON-RPC 2.0 lines both ways (ACP stdio transport).
;; It starts up by `initialize', then `session/new', or `session/resume'
;; going on with its conversation, and applies any requested model, effort
;; (`thought_level') or plan mode via `session/set_config_option'.
;; A message is a `session/prompt'; an interrupt is `session/cancel'.
;; Its `session/request_permission' requests come to the user (or Romacs's
;; approval policy); any other request it makes is refused.
;;
;; A request's id names its method ("session/prompt:12"): an answer says
;; what it answers with no table kept.

;;; Code:

(require 'cl-lib)
(require 'iso8601)
(require 'json)
(require 'seq)
(require 'subr-x)
(require 'romacs-agent)
(require 'romacs-agent-driver)
(require 'romacs-agent-glyphs)
(require 'romacs-agent-usage)
(require 'romacs-mcp)
(declare-function romacs-agent-history--rpc-server "romacs-agent-history" (harness config-dir))
(declare-function romacs-agent-history--rpc-call "romacs-agent-history" (entry method params &optional notify collect-notes))
(declare-function romacs-agent-incoming-of "romacs-agent-tools" (text))

(defcustom romacs-agent-agy-program "agy"
  "The Antigravity CLI executable."
  :type 'string :group 'romacs-agent)

(defcustom romacs-agent-agy-arguments nil
  "Further arguments for `agy acp', passed through untouched, as
`romacs-agent-claude-arguments' are for Claude Code."
  :type '(repeat string) :group 'romacs-agent)

;;; Wire helpers

(defun romacs-agent--agy-request (method number params)
  "The JSON-RPC 2.0 request METHOD with PARAMS, its id NUMBER under METHOD's name."
  (romacs-agent-driver-rpc-request method number params "2.0"))

(defun romacs-agent--agy-auth-error-p (object)
  "Whether OBJECT reports an authentication failure."
  (let ((code (romacs-agent-driver-rpc-error-code object))
        (msg (romacs-agent-driver-rpc-error object)))
    (or (eql code -32000)
        (and (stringp msg) (string-match-p "authentication required\\|not authenticated\\|sign in" (downcase msg))))))

(defconst romacs-agent--agy-limit-regexp
  "\\(?:quota reached\\|quota exceeded\\|usage limit\\|rate limit\\|resource_exhausted\\|exhausted.*capacity\\|capacity.*exhausted\\)"
  "Case-insensitive regexp matching Antigravity quota or rate-limit notices.")

(defun romacs-agent--agy-reset-seconds (text)
  "Seconds until quota reset stated in TEXT (`Resets in 3h27m24s'), or nil."
  (when (and (stringp text)
             (let ((case-fold-search t))
               (string-match "\\bresets[ \t]+in[ \t]+\\(\\(?:[0-9]+[dhms][ \t]*\\)+\\)" text)))
    (let ((spec (downcase (match-string 1 text)))
          (pos 0)
          (total 0))
      (while (string-match "\\([0-9]+\\)\\([dhms]\\)" spec pos)
        (setq pos (match-end 0)
              total (+ total (* (string-to-number (match-string 1 spec))
                                (pcase (match-string 2 spec)
                                  ("d" 86400) ("h" 3600) ("m" 60) (_ 1))))))
      (and (> total 0) total))))

(defun romacs-agent--agy-limit-text-p (text)
  "Whether TEXT describes an Antigravity quota or rate limit."
  (and (stringp text)
       (let ((case-fold-search t))
         (and (string-match-p romacs-agent--agy-limit-regexp text) t))))

(defun romacs-agent--agy-quota-notice (text)
  "Parse an Antigravity server quota warning chunk TEXT into a plist, or nil.
Only standalone single-line warning chunks prefixed with `⚠ ' match, so
normal assistant prose discussing limits does not trigger a limit."
  (when (stringp text)
    (let ((trimmed (string-trim text)))
      (when (and (not (string-match-p "\n" trimmed))
                 (string-match "\\`⚠\ufe0f?[ \t]+\\(.+\\)\\'" trimmed))
        (let ((body (match-string 1 trimmed)))
          (when (romacs-agent--agy-limit-text-p body)
            (list :text body :resets-in (romacs-agent--agy-reset-seconds body))))))))

(defun romacs-agent--agy-limit-error (err object)
  "Parse a JSON-RPC prompt error ERR/OBJECT as a quota limit plist, or nil."
  (let ((code (romacs-agent-driver-rpc-error-code object)))
    (when (or (eql code 429)
              (romacs-agent--agy-limit-text-p err)
              (and (stringp err)
                   (let ((case-fold-search t)) (string-match-p "\\(?:http\\|code\\)[ \t]+429\\b" err))))
      (list :text err :resets-in (romacs-agent--agy-reset-seconds err)))))

(defun romacs-agent--agy-rate-limit-event (limit plan)
  "Build a `rate-limit' event from Antigravity LIMIT plist and PLAN, or nil.
Only emitted when `:resets-in' is known, because `agy acp' exposes no
separate usage-polling endpoint to clear an indefinite rejection."
  (let ((resets-in (plist-get limit :resets-in)))
    (when (and (numberp resets-in) (> resets-in 0))
      (append
       (list :type 'rate-limit :status 'rejected :window "quota"
             :windows (list (romacs-agent-usage-window "quota" 1.0 nil :kind 'session :label "Quota"
                                                       :resets-in resets-in)))
       (when plan (list :plan plan))))))

(defun romacs-agent--agy-tier-plan (result)
  "Extract the Antigravity subscription tier name from session RESULT, or nil."
  (let* ((meta (and (hash-table-p result) (gethash "_meta" result)))
         (agy (and (hash-table-p meta) (gethash "antigravity" meta)))
         (tier (and (hash-table-p agy) (gethash "tier" agy)))
         (name (and (hash-table-p tier) (romacs-agent--value (gethash "name" tier)))))
    (and (stringp name) (not (string-empty-p name)) name)))

;;; Usage polling (`agy -p /usage --output-format json')

(defconst romacs-agent--agy-usage-timeout 25
  "Seconds before an `agy -p /usage' poll is aborted.")

(defun romacs-agent--agy-iso-time (text)
  "Parse ISO-8601 timestamp TEXT to positive epoch seconds, or nil."
  (when (and (stringp text) (not (string-empty-p text)))
    (let ((sec (ignore-errors (float-time (parse-iso8601-time-string text)))))
      (and (numberp sec) (> sec 0) sec))))

(defun romacs-agent--agy-usage-scope (group-name)
  "Model-family scope and short label suffix for GROUP-NAME: (SCOPE . SHORT)."
  (let ((name (if (stringp group-name) (string-trim group-name) "")))
    (cond ((let ((case-fold-search t)) (string-match-p "claude.*gpt\\|gpt.*claude" name))
           '("Claude & GPT" . "3P"))
          (t (let ((trimmed (replace-regexp-in-string "[ \t]+[Mm]odels\\'" "" name)))
               (cons (if (string-empty-p trimmed) "Other" trimmed)
                     (if (string-empty-p trimmed) "Other" trimmed)))))))

(defun romacs-agent--agy-usage-bucket (bucket primary-p group-name)
  "Convert one `/usage' BUCKET hash table into a usage window, or nil."
  (let* ((id (and (hash-table-p bucket) (romacs-agent--value (gethash "id" bucket))))
         (rem (and (hash-table-p bucket) (romacs-agent--value (gethash "remaining_fraction" bucket))))
         (win (and (hash-table-p bucket) (romacs-agent--value (gethash "window" bucket))))
         (resets (and (hash-table-p bucket) (romacs-agent--agy-iso-time (gethash "reset_time" bucket)))))
    (when (and (stringp id) (numberp rem))
      (let* ((minutes (pcase win ("5h" 300) ("weekly" 10080) ("monthly" 43200)))
             (kind (pcase win ("5h" 'session) ("weekly" 'weekly) ("monthly" 'monthly) (_ 'other)))
             (base (pcase kind ('session "Session") ('weekly "Weekly") ('monthly "Monthly") (_ id)))
             (scoped (unless primary-p (romacs-agent--agy-usage-scope group-name)))
             (label (if scoped (format "%s · %s" base (cdr scoped)) base)))
        (romacs-agent-usage-window id (- 1.0 (float rem)) resets
                                   :minutes minutes :kind kind :label label :scope (car scoped))))))

(defun romacs-agent--agy-usage-report (object time)
  "Decode `agy -p /usage --output-format json' OBJECT into a `rate-limit'
snapshot as of TIME, or nil."
  (when (and (hash-table-p object) (equal (gethash "status" object) "SUCCESS"))
    (let* ((cmd (gethash "command" object))
           (data (and (hash-table-p cmd) (gethash "data" cmd)))
           (groups (and (hash-table-p data) (gethash "groups" data))))
      (when (vectorp groups)
        (let* ((has-gemini (cl-some (lambda (g)
                                      (and (hash-table-p g) (stringp (gethash "name" g))
                                           (let ((case-fold-search t))
                                             (string-match-p "\\bgemini\\b" (gethash "name" g)))))
                                    groups))
               (windows
                (cl-loop for g across groups
                         for idx from 0
                         when (hash-table-p g)
                         for gname = (romacs-agent--value (gethash "name" g))
                         for primary-p = (if has-gemini
                                             (and (stringp gname)
                                                  (let ((case-fold-search t)) (string-match-p "\\bgemini\\b" gname)))
                                           (zerop idx))
                         for buckets = (gethash "buckets" g)
                         when (vectorp buckets)
                         append (cl-loop for b across buckets
                                         for w = (romacs-agent--agy-usage-bucket b primary-p gname)
                                         when w collect w))))
          (when windows
            (list :type 'rate-limit :snapshot t :time time :windows windows)))))))

(defun romacs-agent--agy-usage-env (home)
  "Environment list for running `agy -p /usage' for config dir HOME."
  (let* ((driver (romacs-agent--driver-of 'agy))
         (scrub (cons "AGY_CONFIG_DIR" (plist-get driver :scrub)))
         (clean (cl-remove-if (lambda (entry)
                                (cl-some (lambda (var) (string-prefix-p (concat var "=") entry)) scrub))
                              process-environment))
         (default (expand-file-name (or (plist-get driver :config-default) "~/.gemini"))))
    (if (and home (not (equal (expand-file-name home) default)))
        (cons (format "AGY_CONFIG_DIR=%s" (expand-file-name home)) clean)
      clean)))

(defun romacs-agent--agy-usage (home callback)
  "Ask Antigravity account usage at HOME via `agy -p /usage --output-format json'.
Calls CALLBACK with a `rate-limit' snapshot report, or nil and a reason."
  (let* ((asked (float-time))
         (out (generate-new-buffer " *romacs-agent-agy-usage*" t))
         (err (generate-new-buffer " *romacs-agent-agy-usage-err*" t))
         (process-environment (romacs-agent--agy-usage-env home))
         (done nil)
         (timer nil)
         (finish (lambda (report &optional why)
                   (unless done
                     (setq done t)
                     (when timer (cancel-timer timer) (setq timer nil))
                     (when (buffer-live-p out) (kill-buffer out))
                     (when (buffer-live-p err) (kill-buffer err))
                     (funcall callback report why))))
         (proc (condition-case failure
                   (make-process
                    :name "romacs-agent-agy-usage" :buffer out :stderr err :connection-type 'pipe :noquery t
                    :command (list romacs-agent-agy-program "-p" "/usage" "--output-format" "json")
                    :sentinel
                    (lambda (process _event)
                      (unless (process-live-p process)
                        (let* ((status (process-exit-status process))
                               (text (if (buffer-live-p out) (with-current-buffer out (string-trim (buffer-string))) ""))
                               (object (and (eql status 0) (not (string-empty-p text))
                                            (ignore-errors (json-parse-string text :object-type 'hash-table
                                                                              :null-object nil :false-object nil))))
                               (report (romacs-agent--agy-usage-report object asked)))
                          (funcall finish report
                                   (unless report
                                     (or (and (hash-table-p object) (romacs-agent--value (gethash "error" object)))
                                         (if (eql status 0) "no limit reported" (format "agy exited %d" status)))))))))
                 (error (funcall finish nil (error-message-string failure)) nil))))
    (when proc
      (setq timer (run-at-time romacs-agent--agy-usage-timeout nil
                               (lambda ()
                                 (when (process-live-p proc) (delete-process proc))
                                 (funcall finish nil "usage check timed out")))))
    proc))

;;; Command line and MCP servers

(defconst romacs-agent--agy-modes
  '(("bypass" :kind bypass :label "Bypass" :description "Auto-approve all tools (--dangerously-skip-permissions)")
    ("auto" :kind auto :label "Auto" :description "Approve edits and safe commands; ask before irreversible actions")
    ("accept-edits" :kind edits :label "Accept edits" :description "Approve file edits in the workspace without asking")
    ("default" :kind ask :label "Ask" :description "Ask before edits and commands")
    ("plan" :kind plan :label "Plan" :description "Plan carefully before executing a task"))
  "Permission modes Antigravity offers.")

(defun romacs-agent--agy-bypass-p (session)
  "Whether SESSION runs with `--dangerously-skip-permissions' (bypass mode)."
  (let* ((options (romacs-agent-options session))
         (explicit (plist-get options :mode)))
    (cond ((equal explicit "bypass") t)
          ((and (stringp explicit) (not (equal explicit "plan"))) nil)
          (t (let ((instance (romacs-agent--instance (romacs-agent-provider session) 'agy)))
               (and (member "--dangerously-skip-permissions" (plist-get instance :arguments)) t))))))

(defun romacs-agent--agy-effective-mode (mode bypass)
  "Effective Romacs permission mode from ACP MODE and BYPASS flag.
`agy acp' reports `default' even under `--dangerously-skip-permissions';
any non-plan mode under bypass is reported as `bypass'."
  (cond ((equal mode "plan") "plan")
        (bypass "bypass")
        (t mode)))

(defun romacs-agent--agy-argv (session _resume)
  "`agy acp''s command line for SESSION: whether it resumes a conversation
is its startup's to say."
  (let* ((instance (romacs-agent--instance (romacs-agent-provider session) 'agy))
         (config-dir (romacs-agent-config-dir session))
         (bypass (romacs-agent--agy-bypass-p session))
         (extra (cl-remove "--dangerously-skip-permissions" (plist-get instance :arguments) :test #'equal)))
    (append (romacs-agent--environment-words session)
            (list (plist-get instance :program) "acp" "--stdio")
            (when config-dir (list "--gemini-dir" config-dir))
            (when bypass (list "--dangerously-skip-permissions"))
            extra)))

(defun romacs-agent--agy-mcp-servers (session)
  "ACP mcpServers vector for SESSION: Romacs's relay, then
`romacs-agent-extra-mcp-servers'."
  (vconcat
   (list (romacs-mcp--object
          "name" "romacs"
          "command" (romacs-agent--program "romacs-mcp")
          "args" (vconcat (romacs-agent--relay-args session))
          "env" []))
   (mapcar (pcase-lambda (`(,name ,command ,args ,env))
             (romacs-mcp--object
              "name" name "command" command "args" (vconcat args)
              "env" (vconcat (mapcar (pcase-lambda (`(,variable . ,value))
                                       (romacs-mcp--object "name" variable "value" value))
                                     env))))
           (romacs-agent--extra-mcp-servers session))))

;;; Models and config options

(defconst romacs-agent--agy-effort-order '("low" "medium" "high" "xhigh" "max")
  "Canonical order of Antigravity thinking levels.")

(defun romacs-agent--agy-config-option (options id)
  "Find config option ID in ACP configOptions vector OPTIONS."
  (when (vectorp options)
    (cl-loop for opt across options
             when (and (hash-table-p opt) (equal (gethash "id" opt) id))
             return opt)))

(defun romacs-agent--agy-model-efforts (base available)
  "Supported effort levels for BASE model id from AVAILABLE model rows."
  (let ((prefix (concat base "-"))
        (found nil))
    (when (vectorp available)
      (cl-loop for item across available
               for mid = (and (hash-table-p item) (gethash "modelId" item))
               when (and (stringp mid) (string-prefix-p prefix mid))
               do (let ((suffix (substring mid (length prefix))))
                    (when (member suffix romacs-agent--agy-effort-order)
                      (cl-pushnew suffix found :test #'equal)))))
    (cl-remove-if-not (lambda (level) (member level found)) romacs-agent--agy-effort-order)))

(defun romacs-agent--agy-models (result)
  "Model rows from ACP `session/new', `session/resume' or
`config_option_update' RESULT."
  (let* ((config-options (romacs-agent--value (gethash "configOptions" result)))
         (model-opt (romacs-agent--agy-config-option config-options "model"))
         (thought-opt (romacs-agent--agy-config-option config-options "thought_level"))
         (models-obj (romacs-agent--value (gethash "models" result)))
         (available (and (hash-table-p models-obj) (romacs-agent--value (gethash "availableModels" models-obj))))
         (current-model (and (hash-table-p model-opt) (romacs-agent--value (gethash "currentValue" model-opt))))
         (current-effort (and (hash-table-p thought-opt) (romacs-agent--value (gethash "currentValue" thought-opt))))
         (model-choices (and (hash-table-p model-opt) (romacs-agent--value (gethash "options" model-opt)))))
    (cond
     ((and (vectorp model-choices) (> (length model-choices) 0))
      (cl-loop for choice across model-choices
               for id = (and (hash-table-p choice) (gethash "value" choice))
               for label = (and (hash-table-p choice) (romacs-agent--value (gethash "name" choice)))
               when (stringp id)
               collect (let* ((efforts (romacs-agent--agy-model-efforts id available))
                              (default-effort (and (member current-effort efforts) current-effort)))
                         (cons id (append (list :label (or label id) :efforts efforts)
                                          (when (equal id current-model) (list :default-model t))
                                          (when default-effort (list :default-effort default-effort)))))))
     ((and (vectorp available) (> (length available) 0))
      (let ((cur (and (hash-table-p models-obj) (romacs-agent--value (gethash "currentModelId" models-obj)))))
        (cl-loop for item across available
                 for id = (and (hash-table-p item) (gethash "modelId" item))
                 when (stringp id)
                 collect (cons id (append (list :label (or (romacs-agent--value (gethash "name" item)) id)
                                                :efforts nil)
                                          (when (equal id cur) (list :default-model t))))))))))

(defun romacs-agent--agy-initialize (number)
  "Romacs's ACP `initialize' request with id NUMBER."
  (romacs-agent--agy-request
   "initialize" number
   (romacs-mcp--object "protocolVersion" 1
                       "clientCapabilities" (romacs-mcp--object)
                       "clientInfo" (romacs-mcp--object "name" "romacs" "title" "Romacs" "version" emacs-version))))

(defun romacs-agent--agy-probed-models (line)
  "What LINE says to the models probe, or nil."
  (let ((err (romacs-agent-driver-rpc-error line)))
    (pcase (gethash "id" line)
      ("initialize:1" (and err (list :error err)))
      ("session/new:2" (if err (list :error err)
                         (list :models (romacs-agent--agy-models (gethash "result" line))))))))

(defun romacs-agent--agy-models-probe (instance)
  "How INSTANCE's Antigravity CLI is asked for its models with no session."
  (let ((config-dir (romacs-agent--config-dir instance)))
    (list :argv (append (list (plist-get instance :program) "acp" "--stdio")
                        (when config-dir (list "--gemini-dir" config-dir))
                        (plist-get instance :arguments))
          :input (mapconcat (lambda (object) (concat (json-serialize object) "\n"))
                            (list (romacs-agent--agy-initialize 1)
                                  (romacs-agent--agy-request
                                   "session/new" 2
                                   (romacs-mcp--object "cwd" (expand-file-name "~/") "mcpServers" [])))
                            "")
          :read #'romacs-agent--agy-probed-models)))

;;; Writing to it

(defun romacs-agent--agy-session-request (session number)
  "Start or resume SESSION's ACP conversation with request id NUMBER."
  (let* ((native (romacs-agent-harness-session session))
         (params (romacs-mcp--object
                  "cwd" (romacs-agent-cwd session)
                  "mcpServers" (romacs-agent--agy-mcp-servers session)
                  "_meta" (romacs-mcp--object
                           "antigravity" (romacs-mcp--object
                                          "systemPrompt" (romacs-mcp--object
                                                          "append" (romacs-agent--instructions session)))))))
    (when native (puthash "sessionId" native params))
    (romacs-agent--agy-request (if native "session/resume" "session/new") number params)))

(defun romacs-agent--agy-config-request (session number config-id value)
  "Build a `session/set_config_option' request for SESSION."
  (romacs-agent--agy-request
   "session/set_config_option" number
   (romacs-mcp--object "sessionId" (romacs-agent-harness-session session)
                       "configId" config-id "value" value)))

(defun romacs-agent--agy-select (session model effort)
  "Requests moving SESSION's idle Antigravity session to MODEL and EFFORT.
Clearing either to nil restarts the session.  Before `session/new' or
`session/resume' has answered, return nil so startup applies the
committed options."
  (let ((now (romacs-agent--selection session)))
    (cond
     ((or (and (plist-get now :model) (not model)) (and (plist-get now :effort) (not effort)))
      'restart)
     ((not (plist-get (romacs-agent-driver-state session) :session)) nil)
     (t
      (cl-flet ((req (config-id value)
                  (let* ((num (romacs-agent-request-id session))
                         (obj (romacs-agent--agy-config-request session num config-id value)))
                    (cons (gethash "id" obj) obj))))
        (append (when (and model (not (equal model (plist-get now :model))))
                  (list (req "model" model)))
                (when (and effort (not (equal effort (plist-get now :effort))))
                  (list (req "thought_level" effort)))))))))

(defun romacs-agent--agy-plan (session on from)
  "The request putting SESSION in plan mode when ON, else back in FROM."
  (when (romacs-agent-harness-session session)
    (let ((wire-mode (if on "plan" (if (or (null from) (equal from "bypass")) "default" from))))
      (romacs-agent--agy-config-request session (romacs-agent-request-id session) "mode" wire-mode))))

(defun romacs-agent--agy-set-mode (session mode)
  "Apply permission MODE to SESSION: live via ACP, or `restart' when
toggling `--dangerously-skip-permissions' is required."
  (let ((running-bypass (plist-get (romacs-agent-driver-state session) :bypass)))
    (cond
     ((equal mode "plan") (romacs-agent--agy-plan session t nil))
     ((equal mode "bypass")
      (if running-bypass (romacs-agent--agy-plan session nil "default") 'restart))
     (running-bypass 'restart)
     ((romacs-agent-harness-session session)
      (romacs-agent--agy-config-request session (romacs-agent-request-id session) "mode" mode)))))

(defun romacs-agent--agy-mode-kind (mode)
  "Antigravity's MODE among every harness's (`romacs-agent-mode-kind')."
  (or (romacs-agent-driver-mode-kind romacs-agent--agy-modes mode)
      (and (equal mode "always-proceed") 'bypass)))

(defun romacs-agent--agy-image (file)
  "FILE as an ACP image content block."
  (romacs-mcp--object
   "type" "image"
   "mimeType" (romacs-agent-driver-image-mime file)
   "data" (romacs-agent-driver-image-base64 file)))

(defun romacs-agent--agy-prompt-blocks (text)
  "ACP prompt content vector for TEXT and attached images."
  (vconcat (list (romacs-mcp--object "type" "text" "text" text))
           (mapcan (lambda (file)
                     (list (romacs-mcp--object "type" "text" "text" (romacs-agent--image-caption file))
                           (romacs-agent--agy-image file)))
                   (seq-filter #'romacs-agent-image-file-p romacs-agent--message-images))))

(defun romacs-agent--agy-input (session text id)
  "ACP `session/prompt' request for TEXT under request ID."
  (romacs-agent--agy-request
   "session/prompt" id
   (romacs-mcp--object "sessionId" (romacs-agent-harness-session session)
                       "prompt" (romacs-agent--agy-prompt-blocks text))))

(defun romacs-agent--agy-interrupt (session)
  "ACP `session/cancel' notification for SESSION's active prompt, or nil."
  (when (and (plist-get (romacs-agent-driver-state session) :prompt)
             (romacs-agent-harness-session session))
    (romacs-agent-driver-rpc-notification
     "session/cancel"
     (romacs-mcp--object "sessionId" (romacs-agent-harness-session session))
     "2.0")))

(defun romacs-agent--agy-steerable-p (session)
  "Whether SESSION's open ACP prompt accepts a steering `session/prompt'."
  (and (plist-get (romacs-agent-driver-state session) :prompt)
       (zerop (hash-table-count (romacs-agent-approvals session)))))

(defun romacs-agent--agy-background-waiting-p (session)
  "Whether SESSION's open ACP prompt is parked waiting on active subagents."
  (let ((state (romacs-agent-driver-state session)))
    (and (plist-get state :waiting-bg)
         (plist-get state :prompt)
         (plist-get state :subagents)
         (zerop (hash-table-count (romacs-agent-approvals session))))))

(defun romacs-agent--agy-clear-background-waiting (session)
  "Clear SESSION's parked background-waiting flag."
  (romacs-agent--apply-driver-state session '(:waiting-bg nil)))

(defun romacs-agent--agy-option-id (options allow always)
  "Pick the ACP permission optionId from OPTIONS for ALLOW and ALWAYS."
  (let ((opts (if (vectorp options) (append options nil) nil)))
    (cl-flet ((find-kind (kinds)
                (cl-some (lambda (kind)
                           (cl-loop for opt in opts
                                    when (and (hash-table-p opt) (equal (gethash "kind" opt) kind))
                                    return (gethash "optionId" opt)))
                         kinds)))
      (or (cond ((not allow) (find-kind '("reject_once" "reject_always")))
                (always (find-kind '("allow_always" "allow_once")))
                (t (find-kind '("allow_once" "allow_always"))))
          (and (car opts) (hash-table-p (car opts)) (gethash "optionId" (car opts)))
          (if allow "allow" "deny")))))

(defun romacs-agent--agy-respond (session request-id allow _message)
  "JSON-RPC response answering ACP permission REQUEST-ID."
  (pcase-let* ((`(,wire ,_method ,params) (gethash request-id (romacs-agent-approvals session)))
               (always (and (consp allow) (plist-get allow :always)))
               (option-id (romacs-agent--agy-option-id (and (hash-table-p params) (gethash "options" params))
                                                       allow always)))
    (romacs-mcp--object
     "jsonrpc" "2.0" "id" wire
     "result" (romacs-mcp--object "outcome" (romacs-mcp--object "outcome" "selected" "optionId" option-id)))))

;;; Startup and owed lines

(defun romacs-agent--agy-owed-line (session owed)
  "The JSON-RPC object OWED asks to write."
  (pcase owed
    (`(:reply ,id ,method) (romacs-agent-driver-rpc-refuse id method "2.0"))
    (`(:config ,config-id ,value)
     (romacs-agent--agy-config-request session (romacs-agent-request-id session) config-id value))))

(defun romacs-agent--agy-next (session)
  "Return the next line owed to `agy acp', or SESSION's next startup step."
  (let* ((state (romacs-agent-driver-state session))
         (owed (plist-get state :owed))
         (inflight (plist-get state :config-inflight))
         (sent (plist-get state :sent)))
    (cond
     ((when-let* ((reply (cl-find :reply owed :key #'car)))
        (romacs-agent--agy-owed-line session reply)))
     ((and (null inflight) (car owed))
      (romacs-agent--agy-owed-line session (car owed)))
     (inflight nil)
     ((plist-get state :session) :ready)
     ((null sent) (romacs-agent--agy-initialize (romacs-agent-request-id session)))
     ((and (equal sent "initialize") (plist-get state :initialized))
      (romacs-agent--agy-session-request session (romacs-agent-request-id session))))))

;;; Tool normalization (for `romacs-agent-rows')

(defun romacs-agent--agy-tool-name (raw-name)
  "Normalize Antigravity tool RAW-NAME."
  (cond
   ((not (stringp raw-name)) "tool")
   ((string-match "\\`default_api:\\(.+\\)\\'" raw-name) (match-string 1 raw-name))
   ((string-match "\\`[^:]+:\\(romacs_.+\\)\\'" raw-name) (match-string 1 raw-name))
   (t raw-name)))

(defun romacs-agent--agy-tool-read-input (args)
  "Convert `read_file' ARGS into a Read row's input object."
  (let* ((start (romacs-agent--value (gethash "StartLine" args)))
         (end (romacs-agent--value (gethash "EndLine" args)))
         (input (romacs-mcp--object "file_path" (or (romacs-agent--value (gethash "Path" args)) ""))))
    (when (integerp start) (puthash "offset" start input))
    (when (and (integerp start) (integerp end) (>= end start))
      (puthash "limit" (1+ (- end start)) input))
    input))

(defun romacs-agent--agy-first-line (text)
  "First non-blank trimmed line of TEXT, or nil."
  (when (and (stringp text) (string-match "\\`[ \t\n\r]*\\([^\n\r]+\\)" text))
    (let ((line (string-trim (match-string 1 text))))
      (unless (string-empty-p line) line))))

(defun romacs-agent--agy-non-blank (value)
  "Trimmed VALUE when it is a non-blank string, else nil."
  (when (stringp value)
    (let ((trimmed (string-trim value)))
      (unless (string-empty-p trimmed) trimmed))))

(defun romacs-agent--agy-subagent-title (args)
  "Display title for an `invoke_subagent' call from ARGS."
  (or (romacs-agent--agy-non-blank (romacs-agent--value (gethash "Role" args)))
      (when-let* ((line (romacs-agent--agy-first-line (romacs-agent--value (gethash "Prompt" args)))))
        (truncate-string-to-width line 60 nil nil "…"))
      (romacs-agent--agy-non-blank (romacs-agent--value (gethash "TypeName" args)))
      "subagent"))

(defun romacs-agent--agy-subagent-type (args)
  "Subtitle string (type, model, workspace) for `invoke_subagent' ARGS, or nil."
  (let* ((type-name (romacs-agent--agy-non-blank (romacs-agent--value (gethash "TypeName" args))))
         (model (romacs-agent--agy-non-blank (romacs-agent--value (gethash "Model" args))))
         (workspace (romacs-agent--agy-non-blank (romacs-agent--value (gethash "Workspace" args))))
         (parts (delq nil (list type-name
                                (and model (not (equal model "inherit")) model)
                                (and workspace (not (equal workspace "inherit")) workspace)))))
    (when parts (string-join parts " · "))))

(defun romacs-agent--agy-tool-subagent-input (args)
  "Convert `invoke_subagent' ARGS into an Agent row's input object."
  (let ((input (romacs-mcp--object "description" (romacs-agent--agy-subagent-title args)))
        (sub-type (romacs-agent--agy-subagent-type args))
        (prompt (romacs-agent--value (gethash "Prompt" args)))
        (model (romacs-agent--agy-non-blank (romacs-agent--value (gethash "Model" args))))
        (workspace (romacs-agent--agy-non-blank (romacs-agent--value (gethash "Workspace" args)))))
    (when sub-type (puthash "subagent_type" sub-type input))
    (when (and (stringp prompt) (not (string-empty-p prompt))) (puthash "prompt" prompt input))
    (when (and model (not (equal model "inherit"))) (puthash "model" model input))
    (when (and workspace (not (equal workspace "inherit"))) (puthash "workspace" workspace input))
    input))

(defun romacs-agent--agy-subagent-entry (subagents id)
  "Find SUBAGENTS entry (TOOL-ID CONV-ID TITLE PROMPT-ID) matching ID."
  (when (stringp id)
    (cl-find-if (lambda (entry) (or (equal (car entry) id) (equal (nth 1 entry) id)))
                subagents)))

(defun romacs-agent--agy-subagent-conv-id (update)
  "Extract subagent `conversationId' from ACP UPDATE output, or nil."
  (let* ((raw (romacs-agent--value (gethash "rawOutput" update)))
         (obj (cond ((hash-table-p raw) raw)
                    ((and (stringp raw) (string-match-p "\\`[ \t\n]*{" raw))
                     (ignore-errors (json-parse-string raw :object-type 'hash-table :null-object nil :false-object nil)))
                    ((when-let* ((text (romacs-agent--agy-content-text (gethash "content" update)))
                                 ((string-match-p "\\`[ \t\n]*{" text)))
                       (ignore-errors (json-parse-string text :object-type 'hash-table :null-object nil :false-object nil)))))))
    (when (hash-table-p obj)
      (romacs-agent--agy-non-blank (or (romacs-agent--value (gethash "conversationId" obj))
                                       (romacs-agent--value (gethash "conversation_id" obj)))))))

(defun romacs-agent--agy-tool-message-input (args subagents)
  "Convert `send_message' ARGS into a `Message subagent' input object."
  (let* ((recipient (romacs-agent--value (gethash "Recipient" args)))
         (entry (romacs-agent--agy-subagent-entry subagents recipient))
         (input (romacs-mcp--object "recipient" (or recipient "")
                                    "message" (or (romacs-agent--value (gethash "Message" args)) ""))))
    (when (nth 2 entry) (puthash "recipient_title" (nth 2 entry) input))
    input))

(defun romacs-agent--agy-tool-manage-input (args)
  "Convert `manage_subagents' ARGS into a `Manage subagents' input object."
  (let ((input (romacs-mcp--object "action" (or (romacs-agent--value (gethash "Action" args)) "list")))
        (ids (romacs-agent--value (gethash "ConversationIds" args))))
    (when (vectorp ids) (puthash "conversation_ids" ids input))
    input))

(defun romacs-agent--agy-tool-define-input (args)
  "Convert `define_subagent' ARGS into a `Define subagent' input object."
  (let ((input (romacs-mcp--object "name" (or (romacs-agent--value (gethash "Name" args)) "subagent")))
        (desc (romacs-agent--value (gethash "Description" args))))
    (when (stringp desc) (puthash "description" desc input))
    input))

(defun romacs-agent--agy-tool (update &optional subagents)
  "Return (NAME INPUT) for ACP tool_call/tool_call_update UPDATE.
SUBAGENTS is the driver state's active subagent list, when available."
  (let* ((name (romacs-agent--agy-tool-name (or (romacs-agent--value (gethash "name" update))
                                                (romacs-agent--value (gethash "title" update)))))
         (args (or (and (hash-table-p (gethash "args" update)) (gethash "args" update))
                   (and (hash-table-p (gethash "rawInput" update)) (gethash "rawInput" update))
                   (romacs-mcp--object))))
    (pcase name
      ("run_command"
       (list "Bash" (romacs-mcp--object "command" (or (romacs-agent--value (gethash "CommandLine" args))
                                                      (romacs-agent--value (gethash "title" update)) "")
                                        "description" (romacs-agent--value (gethash "toolSummary" args)))))
      ("read_file" (list "Read" (romacs-agent--agy-tool-read-input args)))
      ("edit_file"
       (list "Edit" (romacs-mcp--object "file_path" (or (romacs-agent--value (gethash "Path" args)) "")
                                        "old_string" (or (romacs-agent--value (gethash "Target" args)) "")
                                        "new_string" (or (romacs-agent--value (gethash "Replacement" args)) ""))))
      ("write_file"
       (list "Write" (romacs-mcp--object "file_path" (or (romacs-agent--value (gethash "Path" args)) "")
                                         "content" (or (romacs-agent--value (gethash "Content" args)) ""))))
      ("grep_search"
       (list "Grep" (romacs-mcp--object "pattern" (or (romacs-agent--value (gethash "Query" args)) "")
                                        "path" (romacs-agent--value (gethash "SearchPath" args)))))
      ("find_by_name"
       (list "Glob" (romacs-mcp--object "pattern" (or (romacs-agent--value (gethash "Pattern" args)) "")
                                        "path" (romacs-agent--value (gethash "SearchDirectory" args)))))
      ("search_web" (list "WebSearch" (romacs-mcp--object "query" (or (romacs-agent--value (gethash "query" args)) ""))))
      ("read_url" (list "WebFetch" (romacs-mcp--object "url" (or (romacs-agent--value (gethash "Url" args))
                                                                 (romacs-agent--value (gethash "url" args)) ""))))
      ("invoke_subagent" (list "Agent" (romacs-agent--agy-tool-subagent-input args)))
      ("send_message" (list "Message subagent" (romacs-agent--agy-tool-message-input args subagents)))
      ("manage_subagents" (list "Manage subagents" (romacs-agent--agy-tool-manage-input args)))
      ("define_subagent" (list "Define subagent" (romacs-agent--agy-tool-define-input args)))
      (_ (list name args)))))

(defun romacs-agent--agy-content-text (content)
  "Extract text from an ACP content vector or object."
  (cond
   ((stringp content) content)
   ((hash-table-p content)
    (or (romacs-agent--value (gethash "text" content))
        (when-let* ((inner (romacs-agent--value (gethash "content" content))))
          (romacs-agent--agy-content-text inner))
        ""))
   ((vectorp content)
    (mapconcat #'romacs-agent--agy-content-text content ""))
   (t "")))

(defun romacs-agent--agy-output (update)
  "Extract tool output string from ACP tool_call_update UPDATE."
  (let ((raw (romacs-agent--value (gethash "rawOutput" update)))
        (content (romacs-agent--value (gethash "content" update))))
    (cond
     ((stringp raw) raw)
     ((hash-table-p raw)
      (or (and (stringp (gethash "output" raw)) (gethash "output" raw))
          (and (stringp (gethash "text" raw)) (gethash "text" raw))
          (and (stringp (gethash "error" raw)) (gethash "error" raw))
          (and (hash-table-p (gethash "error" raw)) (romacs-agent--value (gethash "message" (gethash "error" raw))))
          (romacs-agent--json raw)))
     (content (romacs-agent--agy-content-text content))
     (t ""))))

;;; Decoding input and output

(defun romacs-agent--agy-close-message (state reply)
  "Events closing an open streamed assistant message in STATE, or nil."
  (when-let* ((msg (plist-get state :msg-open)))
    (append (unless (and (stringp reply) (string-suffix-p "\n" reply))
              (list (list :type 'delta :text "\n" :message msg)))
            (list (list :type 'message-end :message msg)
                  (list :type 'handshake :state (list :msg-open nil))))))

(defun romacs-agent--agy-decode-input-reply (object id state request)
  "Decode JSON-RPC reply OBJECT for ID written to `agy acp'."
  (if (not request)
      (romacs-agent-driver-paid (plist-get state :owed)
                                (lambda (item) (and (eq (car item) :reply) (equal (cadr item) id))))
    (let* ((approval (romacs-agent-driver-approval-id (plist-get state :run) id))
           (result (gethash "result" object))
           (outcome (and (hash-table-p result) (gethash "outcome" result)))
           (opt-id (and (hash-table-p outcome) (gethash "optionId" outcome)))
           (asked-opts (and (hash-table-p (nth 2 request)) (gethash "options" (nth 2 request))))
           (chosen (and (vectorp asked-opts)
                        (cl-loop for o across asked-opts
                                 when (and (hash-table-p o) (equal (gethash "optionId" o) opt-id))
                                 return (gethash "kind" o))))
           (allowed (or (member chosen '("allow_once" "allow_always"))
                        (and (null chosen) (stringp opt-id) (string-prefix-p "allow" opt-id)))))
      (list (list :type 'answered :request-id approval :behavior (if allowed "allow" "deny"))))))

(defun romacs-agent--agy-decode-input-config (id params state)
  "Track `session/set_config_option' ID from PARAMS against STATE."
  (let* ((config-id (and (hash-table-p params) (gethash "configId" params)))
         (value (and (hash-table-p params) (gethash "value" params)))
         (owed (plist-get state :owed))
         (match (cl-find-if (lambda (item)
                              (and (eq (car item) :config)
                                   (equal (nth 1 item) config-id)
                                   (equal (nth 2 item) value)))
                            owed))
         (updates (append (when match (list :owed (remove match owed) :config-inflight id))
                          (when (equal config-id "mode") (list :mode-inflight id :mode-asked value)))))
    (when updates
      (list (list :type 'handshake :state updates)))))

(defun romacs-agent--agy-decode-input-prompt (object id params state context)
  "Decode `session/prompt' OBJECT with ID and PARAMS under STATE and CONTEXT."
  (let* ((text (romacs-agent--text-of (and (hash-table-p params) (gethash "prompt" params))))
         (images (append (or (gethash "images" object) nil) nil))
         (subagents (plist-get state :subagents))
         (old-id (plist-get state :prompt))
         (superseded (plist-get state :superseded-prompts))
         (next-superseded (if (and old-id (not (equal old-id id)))
                              (seq-take (cons old-id (remove old-id superseded)) 16)
                            superseded))
         (seen (plist-get state :seen-subagents))
         (next-seen (if (or subagents old-id)
                        seen
                      (romacs-agent--agy-keep-seen
                       seen (plist-get context :existing-subagent-ids))))
         (patch (append (list :prompt id :msg-open nil :waiting-bg nil :open-tools nil)
                        (unless (equal next-superseded superseded)
                          (list :superseded-prompts next-superseded))
                        (unless (equal next-seen seen)
                          (list :seen-subagents next-seen))
                        (when (and (plist-get context :snapshot-seen)
                                   (null subagents) (null old-id)
                                   (not (plist-get state :seen-seeded)))
                          (list :seen-seeded t))
                        (when subagents
                          (list :subagents (mapcar (lambda (entry)
                                                     (list (car entry) (nth 1 entry) (nth 2 entry) id))
                                                   subagents))))))
    (list (list :type 'record-state :state (list :reply nil))
          (list :type 'handshake :state patch)
          (list :type 'input :text text :images images))))

(defun romacs-agent--agy-decode-input (object context)
  "Decode JSON-RPC OBJECT written to `agy acp' using CONTEXT."
  (let ((method (gethash "method" object))
        (id (gethash "id" object))
        (params (gethash "params" object))
        (state (plist-get context :state)))
    (cond
     ((equal method "session/prompt")
      (romacs-agent--agy-decode-input-prompt object id params state context))
     ((member method '("initialize" "session/new" "session/resume"))
      (list (list :type 'handshake :state (list :sent (if (string-prefix-p "session/" method) "session" method)))))
     ((equal method "session/set_config_option")
      (romacs-agent--agy-decode-input-config id params state))
     ((null method)
      (romacs-agent--agy-decode-input-reply object id state (plist-get context :request))))))

(defun romacs-agent--agy-startup-configs (options current-model current-effort current-mode)
  "List of (:config CONFIG-ID VALUE) entries needed to align ACP session
with OPTIONS."
  (let ((want-model (plist-get options :model))
        (want-effort (plist-get options :effort))
        (want-mode (cond ((plist-get options :plan) "plan")
                         ((let ((m (plist-get options :mode)))
                            (and (stringp m) (not (equal m "bypass")) m)))))
        (configs nil))
    (when (and want-model (not (equal want-model current-model)))
      (push (list :config "model" want-model) configs))
    (when (and want-effort (not (equal want-effort current-effort)))
      (push (list :config "thought_level" want-effort) configs))
    (when (and want-mode (not (equal want-mode current-mode)))
      (push (list :config "mode" want-mode) configs))
    (nreverse configs)))

(defun romacs-agent--agy-end-subagents (state end-state &optional prompt-id existing-ids)
  "Task and state events ending active subagents in STATE with END-STATE.
When PROMPT-ID is non-nil, only entries launched in PROMPT-ID (or with no
recorded prompt id) are ended.  EXISTING-IDS are recorded into
`:seen-subagents' when no active entries remain."
  (when-let* ((subagents (plist-get state :subagents)))
    (let ((ending nil)
          (remaining nil))
      (dolist (entry subagents)
        (if (or (null prompt-id) (null (nth 3 entry)) (equal (nth 3 entry) prompt-id))
            (push entry ending)
          (push entry remaining)))
      (when ending
        (let* ((ending (nreverse ending))
               (remaining (nreverse remaining))
               (ended-ids (delq nil (mapcar #'cadr ending)))
               (seen (romacs-agent--agy-keep-seen
                      (plist-get state :seen-subagents)
                      (if remaining ended-ids (append existing-ids ended-ids)))))
          (cons (list :type 'handshake
                      :state (list :subagents remaining :seen-subagents seen :brain-stamp nil))
                (mapcar (lambda (entry)
                          (list :type 'task :id (car entry) :state end-state :subagent t))
                        ending)))))))

(defun romacs-agent--agy-answer-session (context state result)
  "Decode ACP `session/new' or `session/resume' RESULT."
  (let* ((sid (or (and (hash-table-p result) (romacs-agent--value (gethash "sessionId" result)))
                  (plist-get context :harness-session)))
         (config-options (and (hash-table-p result) (romacs-agent--value (gethash "configOptions" result))))
         (model-opt (romacs-agent--agy-config-option config-options "model"))
         (thought-opt (romacs-agent--agy-config-option config-options "thought_level"))
         (mode-opt (romacs-agent--agy-config-option config-options "mode"))
         (modes-obj (and (hash-table-p result) (romacs-agent--value (gethash "modes" result))))
         (current-model (or (and (hash-table-p model-opt) (romacs-agent--value (gethash "currentValue" model-opt)))
                            (plist-get (plist-get context :options) :model)))
         (current-effort (and (hash-table-p thought-opt) (romacs-agent--value (gethash "currentValue" thought-opt))))
         (raw-mode (or (and (hash-table-p mode-opt) (romacs-agent--value (gethash "currentValue" mode-opt)))
                       (and (hash-table-p modes-obj) (romacs-agent--value (gethash "currentModeId" modes-obj)))))
         (bypass (plist-get context :bypass))
         (effective-mode (romacs-agent--agy-effective-mode raw-mode bypass))
         (models (and (hash-table-p result) (romacs-agent--agy-models result)))
         (plan (romacs-agent--agy-tier-plan result))
         (seen (plist-get state :seen-subagents))
         (next-seen (if (plist-get state :subagents)
                        seen
                      (romacs-agent--agy-keep-seen seen (plist-get context :existing-subagent-ids))))
         (needed (romacs-agent--agy-startup-configs (plist-get context :options)
                                                    current-model current-effort raw-mode)))
    (append
     (when models (list (list :type 'model-inventory :models models)))
     (list (list :type 'handshake
                 :state (append (list :session sid :bypass bypass)
                                (when plan (list :plan plan))
                                (unless (equal next-seen seen) (list :seen-subagents next-seen))
                                (when (and (plist-get context :snapshot-seen)
                                           (null (plist-get state :subagents))
                                           (not (plist-get state :seen-seeded)))
                                  (list :seen-seeded t))
                                (when needed (list :owed (append (plist-get state :owed) needed)))))
           (append (list :type 'session :harness-session sid :model current-model)
                   (when effective-mode (list :permission-mode effective-mode))))
     (when (plist-get context :interrupted)
       (append (romacs-agent--agy-end-subagents state 'stopped)
               (list (list :type 'handshake :state (list :prompt nil :waiting-bg nil :open-tools nil))
                     (list :type 'done :error t :interrupted t :reason "Cut short when Antigravity stopped")))))))

(defun romacs-agent--agy-answer-config (state id result err)
  "Decode ACP `session/set_config_option' RESULT or ERR for ID."
  (let* ((was-startup (equal id (plist-get state :config-inflight)))
         (was-mode (equal id (plist-get state :mode-inflight)))
         (asked-mode (and was-mode (plist-get state :mode-asked)))
         (config-options (and (hash-table-p result) (romacs-agent--value (gethash "configOptions" result))))
         (model-opt (romacs-agent--agy-config-option config-options "model"))
         (mode-opt (romacs-agent--agy-config-option config-options "mode"))
         (new-model (and (hash-table-p model-opt) (romacs-agent--value (gethash "currentValue" model-opt))))
         (raw-mode (and (hash-table-p mode-opt) (romacs-agent--value (gethash "currentValue" mode-opt))))
         (mode (and raw-mode (romacs-agent--agy-effective-mode raw-mode (plist-get state :bypass))))
         (state-clear (append (when was-startup '(:config-inflight nil))
                              (when was-mode '(:mode-inflight nil :mode-asked nil)))))
    (append
     (when state-clear (list (list :type 'handshake :state state-clear)))
     (when (and was-startup (null err) new-model (plist-get state :session))
       (list (list :type 'session :harness-session (plist-get state :session) :model new-model)))
     (when err
       (list (list :type 'status :text (format "Antigravity config option failed: %s" err))))
     (when (and err was-mode)
       (list (if (equal asked-mode "plan")
                 (list :type 'plan-refused)
               (list :type 'mode-refused :mode asked-mode))))
     (when mode (list (list :type 'mode :permission-mode mode)))
     (list (list :type 'selection-ack :request-id id :ok (null err))))))

(defun romacs-agent--agy-answer-prompt (context state result err object &optional id)
  "Decode ACP `session/prompt' RESULT or ERR for request ID."
  (let ((active (plist-get state :prompt))
        (superseded (plist-get state :superseded-prompts)))
    (cond
     ((and id (member id superseded))
      (list (list :type 'handshake :state (list :superseded-prompts (remove id superseded)))))
     ((and active id (not (equal id active))) nil)
     (t
      (let* ((stop (and (hash-table-p result) (romacs-agent--value (gethash "stopReason" result))))
             (cancelled (equal stop "cancelled"))
             (reply (plist-get context :reply))
             (limit (or (and err (romacs-agent--agy-limit-error err object))
                        (and (not cancelled) (plist-get state :limit-notice))))
             (rate-limit (and limit (romacs-agent--agy-rate-limit-event limit (plist-get state :plan))))
             (is-error (or (not (null err)) (not (null limit)) (member stop '("error" "refused"))))
             (reason (or err (and cancelled "Interrupted") (plist-get limit :text) (and is-error stop)))
             (subagent-end (if (or is-error cancelled) 'stopped 'completed)))
        (append
         (romacs-agent--agy-close-message state reply)
         (romacs-agent--agy-end-subagents state subagent-end id (plist-get context :existing-subagent-ids))
         (list (list :type 'handshake
                     :state (list :prompt nil :limit-notice nil :waiting-bg nil :open-tools nil :brain-stamp nil)))
         (when rate-limit (list rate-limit))
         (list (list :type 'done :text reply :error (or is-error cancelled)
                     :interrupted cancelled :reason reason :limit (and limit t)
                     :failure (and (romacs-agent--agy-auth-error-p object) 'authentication)
                     :context-window (plist-get state :window)))))))))

(defun romacs-agent--agy-answer (context id object)
  "Decode JSON-RPC response OBJECT for request ID using CONTEXT."
  (let* ((state (plist-get context :state))
         (result (romacs-agent--value (gethash "result" object)))
         (err (romacs-agent-driver-rpc-error object))
         (method (romacs-agent-driver-rpc-method id)))
    (pcase method
      ;; A start request refused is a launch that failed, at once: not
      ;; signed in, ACP's auth_required (-32000) answers `session/new'.
      ((guard (and err (member method '("initialize" "session/new" "session/resume"))))
       (let ((auth (romacs-agent--agy-auth-error-p object)))
         (list (list :type 'unstarted
                     :text (if auth
                               (format "Antigravity is not signed in (auth_required: %s): sign in, then stop and resume it" err)
                             (format "Antigravity could not start: %s" err))
                     :failure (and auth 'authentication)))))
      ("initialize" (list (list :type 'handshake :state (list :initialized t))))
      ((or "session/new" "session/resume") (romacs-agent--agy-answer-session context state result))
      ("session/set_config_option" (romacs-agent--agy-answer-config state id result err))
      ("session/prompt" (romacs-agent--agy-answer-prompt context state result err object id))
      (_ (and err (list (list :type 'error :text err)))))))

(defun romacs-agent--agy-request-event (id request)
  "Describe ACP server REQUEST under handle ID, or nil if unsupported."
  (pcase-let ((`(,_ ,method ,params) request))
    (when (equal method "session/request_permission")
      (let* ((tool-call (and (hash-table-p params) (gethash "toolCall" params)))
             (desc (and (hash-table-p tool-call) (romacs-agent--value (gethash "title" tool-call)))))
        (pcase-let ((`(,tool ,input) (if (hash-table-p tool-call) (romacs-agent--agy-tool tool-call) (list "Tool" nil))))
          (list :type 'approval :request-id id :tool tool :input input :description desc))))))

(defun romacs-agent--agy-asked (state id method params)
  "Decode ACP server request ID, METHOD with PARAMS under driver STATE."
  (let* ((wire (list id method params))
         (handle (romacs-agent-driver-approval-id (plist-get state :run) id))
         (event (romacs-agent--agy-request-event handle wire)))
    (if event
        (list (append event (list :approval-wire wire)))
      (list (list :type 'handshake
                  :state (list :owed (append (plist-get state :owed) (list (list :reply id method)))))))))

(defun romacs-agent--agy-plan-status (entries marks)
  "Format ACP plan ENTRIES vector using MARKS alist."
  (concat "Plan: "
          (mapconcat (lambda (entry)
                       (let ((status (and (hash-table-p entry) (gethash "status" entry)))
                             (content (and (hash-table-p entry) (or (gethash "content" entry) ""))))
                         (concat (or (alist-get status marks nil nil #'equal) (alist-get 'default marks))
                                 " " content)))
                     entries "  ")))

(defun romacs-agent--agy-tool-has-input-p (update)
  "Whether ACP tool_call/tool_call_update UPDATE carries input arguments."
  (or (hash-table-p (gethash "args" update))
      (not (null (romacs-agent--value (gethash "rawInput" update))))))

(defun romacs-agent--agy-subagent-start (raw-name id input update shown failed state)
  "Task and state events starting a subagent for RAW-NAME call ID."
  (when (and (equal raw-name "invoke_subagent") (not shown) (not failed))
    (let* ((title (or (and (hash-table-p input) (gethash "description" input)) "subagent"))
           (conv-id (romacs-agent--agy-subagent-conv-id update))
           (entry (list id conv-id title (plist-get state :prompt)))
           (next (append (cl-remove id (plist-get state :subagents) :key #'car :test #'equal)
                         (list entry)))
           (seen (plist-get state :seen-subagents))
           (patch (append (list :subagents next :brain-stamp nil)
                          (when (and conv-id (member conv-id seen))
                            (list :seen-subagents (remove conv-id seen))))))
      (list (list :type 'handshake :state patch)
            (list :type 'task :id id :task id :state 'started :subagent t :background t :title title)))))

(defun romacs-agent--agy-subagent-kill (subagents ids &optional seen)
  "Task and state events stopping entries in SUBAGENTS matched by IDS vector."
  (when (and subagents (vectorp ids))
    (let ((targets (append ids nil))
          (stopped nil)
          (remaining nil))
      (dolist (entry subagents)
        (if (or (member (car entry) targets) (and (nth 1 entry) (member (nth 1 entry) targets)))
            (push entry stopped)
          (push entry remaining)))
      (when stopped
        (let* ((stopped (nreverse stopped))
               (next-seen (romacs-agent--agy-keep-seen seen (delq nil (mapcar #'cadr stopped)))))
          (cons (list :type 'handshake
                      :state (list :subagents (nreverse remaining) :seen-subagents next-seen :brain-stamp nil))
                (mapcar (lambda (entry) (list :type 'task :id (car entry) :state 'stopped :subagent t))
                        stopped)))))))

(defun romacs-agent--agy-subagent-ended (raw-name id input update shown ended failed state)
  "Task and state events after RAW-NAME call ID ends with ENDED and FAILED."
  (let ((subagents (plist-get state :subagents))
        (seen (plist-get state :seen-subagents)))
    (when ended
      (pcase raw-name
        ("invoke_subagent"
         (when-let* ((shown) (existing (assoc id subagents)))
           (cond
            (failed
             (let ((next-seen (romacs-agent--agy-keep-seen seen (delq nil (list (nth 1 existing))))))
               (list (list :type 'handshake
                           :state (list :subagents (cl-remove id subagents :key #'car :test #'equal)
                                        :seen-subagents next-seen :brain-stamp nil))
                     (list :type 'task :id id :state 'failed :subagent t))))
            ((when-let* ((conv-id (romacs-agent--agy-subagent-conv-id update))
                         ((not (equal conv-id (nth 1 existing)))))
               (let ((next (mapcar (lambda (e)
                                     (if (equal (car e) id)
                                         (list id conv-id (nth 2 e) (nth 3 e))
                                       e))
                                   subagents)))
                 (list (list :type 'handshake
                             :state (list :subagents next :seen-subagents (remove conv-id seen) :brain-stamp nil)))))))))
        ("send_message"
         (when-let* (((not failed))
                     (entry (romacs-agent--agy-subagent-entry subagents (and (hash-table-p input) (gethash "recipient" input)))))
           (list (list :type 'handshake :state '(:brain-stamp nil))
                 (list :type 'task :id (car entry) :state 'progress :subagent t :activity "Message sent"))))
        ("manage_subagents"
         (when (and (not failed) (hash-table-p input))
           (pcase (gethash "action" input)
             ("kill_all" (romacs-agent--agy-end-subagents state 'stopped))
             ("kill" (romacs-agent--agy-subagent-kill subagents (gethash "conversation_ids" input) seen)))))))))

(defun romacs-agent--agy-tool-events (context update)
  "Decode ACP `tool_call' or `tool_call_update' UPDATE with CONTEXT."
  (let* ((id (gethash "toolCallId" update))
         (raw-name (romacs-agent--agy-tool-name (or (romacs-agent--value (gethash "name" update))
                                                    (romacs-agent--value (gethash "title" update)))))
         (status (romacs-agent--value (gethash "status" update)))
         (shown (plist-get context :shown))
         (ended (member status '("completed" "failed" "cancelled" "error")))
         (failed (member status '("failed" "cancelled" "error")))
         (has-input (romacs-agent--agy-tool-has-input-p update))
         (state (plist-get context :state)))
    (when (stringp id)
      (let* ((open-tools (plist-get state :open-tools))
             (next-open (if ended (remove id open-tools)
                          (if (member id open-tools) open-tools (cons id open-tools))))
             (patch (append (when (and (not shown) (plist-get state :limit-notice)) '(:limit-notice nil))
                            (unless (equal next-open open-tools) (list :open-tools next-open))
                            (when (plist-get state :waiting-bg) '(:waiting-bg nil)))))
        (pcase-let ((`(,name ,input) (romacs-agent--agy-tool update (plist-get state :subagents))))
          (append
           (when patch (list (list :type 'handshake :state patch)))
           (unless shown (romacs-agent--agy-close-message state (plist-get context :reply)))
           (unless shown
             (list (list :type 'tool :state 'started :id id :name name :input input)))
           (romacs-agent--agy-subagent-start raw-name id input update shown failed state)
           (when ended
             (list (append (list :type 'tool :state (if failed 'failed 'completed) :id id
                                 :output (romacs-agent--agy-output update))
                           (when (or has-input (not shown)) (list :input input)))))
           (romacs-agent--agy-subagent-ended raw-name id input update shown ended failed state)))))))

(defun romacs-agent--agy-message-chunk (context state update)
  "Decode an `agent_message_chunk' UPDATE."
  (let ((text (romacs-agent--agy-content-text (gethash "content" update))))
    (unless (string-empty-p text)
      (let* ((open (plist-get state :msg-open))
             (part (if open (or (plist-get state :msg-part) 0) (1+ (or (plist-get state :msg-part) 0))))
             (msg-id (or open (format "%s:%d" (or (plist-get state :prompt) "m") part)))
             (reply (concat (or (plist-get context :reply) "") text))
             (notice (romacs-agent--agy-quota-notice text))
             (patch (append (unless open (list :msg-open msg-id :msg-part part))
                            (when (plist-get state :waiting-bg) '(:waiting-bg nil))
                            (cond (notice (list :limit-notice notice))
                                  ((and (plist-get state :limit-notice) (not (string-blank-p text)))
                                   (list :limit-notice nil))))))
        (append (when patch (list (list :type 'handshake :state patch)))
                (list (list :type 'record-state :state (list :reply reply :streamed msg-id))
                      (list :type 'delta :text text :message msg-id)))))))

(defun romacs-agent--agy-usage-update (context state update)
  "Decode a `usage_update' UPDATE with CONTEXT under driver STATE."
  (let* ((used (romacs-agent--value (gethash "used" update)))
         (size (romacs-agent--value (gethash "size" update)))
         (open (plist-get state :msg-open))
         (no-tools (null (plist-get state :open-tools)))
         (waiting (and open no-tools (plist-get state :subagents) (not (plist-get state :waiting-bg))))
         (detached (and open no-tools (null (plist-get state :prompt))))
         (patch (append (when (and (numberp size) (not (eql size (plist-get state :window))))
                          (list :window size))
                        (when waiting (list :waiting-bg t)))))
    (append (when (or waiting detached) (romacs-agent--agy-close-message state (plist-get context :reply)))
            (when (numberp used) (list (list :type 'usage :context-used used)))
            (when patch (list (list :type 'handshake :state patch))))))

(defun romacs-agent--agy-settle-subagents (state scan)
  "Return (EVENTS . NEXT-STATE) for brain SCAN against driver STATE."
  (let ((subagents (plist-get state :subagents)))
    (if (or (null scan) (null subagents))
        (cons nil state)
      (let* ((settled (plist-get scan :settled))
             (matched-ids (plist-get scan :matched-ids))
             (stamp (plist-get scan :brain-stamp))
             (done nil) (remaining nil) (changed nil))
        (dolist (entry subagents)
          (let ((cid (or (nth 1 entry) (cdr (assoc (car entry) matched-ids)))))
            (unless (equal cid (nth 1 entry)) (setq changed t))
            (if (assoc (car entry) settled)
                (push (list (car entry) cid (nth 2 entry) (nth 3 entry)) done)
              (push (list (car entry) cid (nth 2 entry) (nth 3 entry)) remaining))))
        (let* ((done (nreverse done))
               (remaining (nreverse remaining))
               (clear-bg (and (null remaining) (plist-get state :waiting-bg)))
               (seen (romacs-agent--agy-keep-seen
                      (plist-get state :seen-subagents) (delq nil (mapcar #'cadr done))))
               (patch (append (when (or done changed) (list :subagents remaining))
                              (when done (list :seen-subagents seen))
                              (when clear-bg '(:waiting-bg nil))
                              (list :brain-stamp (and remaining stamp))))
               (next (copy-sequence state)))
          (cl-loop for (k v) on patch by #'cddr do (setq next (plist-put next k v)))
          (cons (cons (list :type 'handshake :state patch)
                      (mapcar (lambda (entry)
                                (list :type 'task :id (car entry)
                                      :state (cdr (assoc (car entry) settled))
                                      :subagent t))
                              done))
                next))))))

(defun romacs-agent--agy-config-update (state update)
  "Decode a `config_option_update' UPDATE under driver STATE."
  (let* ((models (romacs-agent--agy-models update))
         (mode-opt (romacs-agent--agy-config-option (romacs-agent--value (gethash "configOptions" update)) "mode"))
         (raw-mode (and (hash-table-p mode-opt) (romacs-agent--value (gethash "currentValue" mode-opt))))
         (mode (and raw-mode (romacs-agent--agy-effective-mode raw-mode (plist-get state :bypass)))))
    (append (when models (list (list :type 'model-inventory :models models)))
            (when mode (list (list :type 'mode :permission-mode mode))))))

(defun romacs-agent--agy-session-update (context update)
  "Decode ACP `session/update' payload UPDATE with CONTEXT."
  (let* ((kind (gethash "sessionUpdate" update))
         (settled-res (romacs-agent--agy-settle-subagents
                       (plist-get context :state) (plist-get context :brain-scan)))
         (settled-events (car settled-res))
         (state (cdr settled-res))
         (ctx (if settled-events (plist-put (copy-sequence context) :state state) context))
         (body
          (pcase kind
            ("agent_message_chunk" (romacs-agent--agy-message-chunk ctx state update))
            ("agent_thought_chunk"
             (let ((text (romacs-agent--agy-content-text (gethash "content" update))))
               (unless (string-empty-p text)
                 (append (when (plist-get state :waiting-bg)
                           (list (list :type 'handshake :state (list :waiting-bg nil))))
                         (list (list :type 'thinking :text text))))))
            ((or "tool_call" "tool_call_update") (romacs-agent--agy-tool-events ctx update))
            ("usage_update" (romacs-agent--agy-usage-update ctx state update))
            ("current_mode_update"
             (when-let* ((mode (romacs-agent--value (gethash "currentModeId" update))))
               (list (list :type 'mode :permission-mode (romacs-agent--agy-effective-mode mode (plist-get state :bypass))))))
            ("config_option_update" (romacs-agent--agy-config-update state update))
            ("plan"
             (when-let* ((entries (romacs-agent--value (gethash "entries" update))) ((vectorp entries)))
               (list (list :type 'status :text (romacs-agent--agy-plan-status entries (plist-get ctx :marks))))))
            ((or "available_commands_update" "session_info_update" "user_message_chunk") nil)
            (_ (list (list :type 'unknown :raw update :method kind))))))
    (append settled-events body)))

(defun romacs-agent--agy-decode-output (line context)
  "Decode JSON-RPC output LINE from `agy acp' with CONTEXT."
  (let ((method (gethash "method" line))
        (id (gethash "id" line))
        (params (gethash "params" line))
        (state (plist-get context :state)))
    (cond
     ((and method id) (romacs-agent--agy-asked state id method params))
     ((equal method "session/update")
      (when-let* ((update (and (hash-table-p params) (gethash "update" params)))
                  ((hash-table-p update)))
        (romacs-agent--agy-session-update context update)))
     (method (list (list :type 'unknown :raw params :method method)))
     (t (romacs-agent--agy-answer context id line)))))

(defconst romacs-agent--agy-brain-variants '("antigravity-cli" "antigravity-acp")
  "Profile subdirectories where Antigravity writes conversation brain state.")

(defconst romacs-agent--agy-max-json-bytes 1048576
  "Maximum byte size for any Antigravity subagent or inbox JSON file read.")

(defconst romacs-agent--agy-max-subagent-files 128
  "Maximum number of entries read from a session's `subagents/' directory.")

(defconst romacs-agent--agy-max-message-files 256
  "Maximum number of message files read from a session's `messages/' directory.")

(defconst romacs-agent--agy-max-seen-subagents 256
  "Maximum number of retired subagent ids retained in driver state.")

(defun romacs-agent--agy-keep-seen (seen ids)
  "Return SEEN with non-nil string IDS added, deduped and bounded."
  (let ((next seen))
    (dolist (id ids)
      (when (and (stringp id) (not (member id next)))
        (push id next)))
    (if (> (length next) romacs-agent--agy-max-seen-subagents)
        (seq-take next romacs-agent--agy-max-seen-subagents)
      next)))

(defun romacs-agent--agy-native-id-p (id)
  "Whether ID is a safe Antigravity conversation identifier."
  (or (romacs-agent--uuid-p id)
      (and (stringp id) (<= 1 (length id) 128)
           (string-match-p "\\`[A-Za-z0-9-]+\\'" id))))

(defun romacs-agent--agy-timestamp (text)
  "Parse ISO-8601 timestamp TEXT to a sub-second time value, or nil."
  (when (and (stringp text) (not (string-empty-p text)))
    (or (ignore-errors (encode-time (iso8601-parse text t)))
        (ignore-errors (date-to-time text)))))

(defun romacs-agent--agy-time-max (a b)
  "Return the later of Lisp time values A and B."
  (cond ((null a) b)
        ((null b) a)
        ((time-less-p a b) b)
        (t a)))

(defun romacs-agent--agy-walk-path (root segments kind)
  "Walk SEGMENTS under ROOT with no symlinks matching KIND.
KIND is `file' or `directory'.  Returns the resolved path string, `absent'
if missing, or nil if unsafe."
  (let ((cur root)
        (tail segments)
        (status (if (and (stringp root) (consp segments)) 'ok 'invalid)))
    (while (and (eq status 'ok) tail)
      (setq cur (expand-file-name (car tail) cur)
            tail (cdr tail))
      (cond
       ((file-symlink-p cur) (setq status 'invalid))
       ((not (file-exists-p cur)) (setq status 'absent))
       ((and (null tail) (eq kind 'file))
        (let ((attrs (and (file-regular-p cur) (file-attributes cur))))
          (unless (and attrs (numberp (file-attribute-size attrs))
                       (<= (file-attribute-size attrs) romacs-agent--agy-max-json-bytes))
            (setq status 'invalid))))
       ((not (file-directory-p cur)) (setq status 'invalid))))
    (pcase status ('ok cur) ('absent 'absent))))

(defun romacs-agent--agy-safe-path (root segments kind)
  "Return verified path for SEGMENTS under ROOT matching KIND, or nil."
  (let ((res (romacs-agent--agy-walk-path root segments kind)))
    (and (stringp res) res)))

(defun romacs-agent--agy-read-json (file)
  "Parse JSON object from regular FILE, or nil on error."
  (ignore-errors
    (with-temp-buffer
      (let ((coding-system-for-read 'utf-8))
        (insert-file-contents file))
      (let ((obj (json-parse-buffer :object-type 'hash-table :null-object nil :false-object nil)))
        (and (hash-table-p obj) obj)))))

(defun romacs-agent--agy-brain-dir (root sid)
  "Return (VARIANT . SYS-DIR) for SID under profile ROOT, or nil."
  (cl-loop for variant in romacs-agent--agy-brain-variants
           for sys = (romacs-agent--agy-safe-path
                      root (list variant "brain" sid ".system_generated") 'directory)
           when (and sys (romacs-agent--agy-safe-path sys '("subagents") 'directory))
           return (cons variant sys)))

(defun romacs-agent--agy-read-subagents (sys-dir)
  "Read bounded subagent descriptor records under SYS-DIR, or nil."
  (when-let* ((sub-dir (romacs-agent--agy-safe-path sys-dir '("subagents") 'directory))
              (files (let ((case-fold-search nil))
                       (ignore-errors (directory-files sub-dir nil "\\.json\\'" t
                                                       (1+ romacs-agent--agy-max-subagent-files)))))
              ((<= (length files) romacs-agent--agy-max-subagent-files)))
    (cl-loop for name in files
             for stem = (file-name-sans-extension name)
             for path = (and (romacs-agent--agy-native-id-p stem)
                             (romacs-agent--agy-safe-path sub-dir (list name) 'file))
             for obj = (and path (romacs-agent--agy-read-json path))
             for conv = (and obj (romacs-agent--agy-non-blank (romacs-agent--value (gethash "conversationId" obj))))
             for desc = (and obj (romacs-agent--value (gethash "subagentDescriptor" obj)))
             for role = (and (hash-table-p desc) (romacs-agent--agy-non-blank (romacs-agent--value (gethash "role" desc))))
             for state = (and obj (romacs-agent--agy-non-blank (romacs-agent--value (gethash "state" obj))))
             when (and obj (or (null conv) (equal conv stem)))
             collect (list :id stem :role role :state state))))

(defun romacs-agent--agy-inbox-files (msg-dir)
  "List bounded JSON message filenames in MSG-DIR, or `error' / `too-many'."
  (condition-case nil
      (let* ((case-fold-search nil)
             (files (directory-files msg-dir nil "\\.json\\'" t
                                     (+ 2 romacs-agent--agy-max-message-files)))
             (msgs (cl-remove "read.json" files :test #'equal)))
        (if (> (length msgs) romacs-agent--agy-max-message-files) 'too-many msgs))
    (error 'error)))

(defun romacs-agent--agy-parent-replies (sys-dir)
  "Hash table of sender to latest reply timestamp in SYS-DIR/messages, or nil."
  (let ((msg-dir (romacs-agent--agy-walk-path sys-dir '("messages") 'directory)))
    (cond
     ((eq msg-dir 'absent) (make-hash-table :test #'equal))
     ((stringp msg-dir)
      (let ((files (romacs-agent--agy-inbox-files msg-dir)))
        (unless (memq files '(error too-many))
          (let ((table (make-hash-table :test #'equal)))
            (dolist (name files table)
              (when-let* ((path (romacs-agent--agy-safe-path msg-dir (list name) 'file))
                          (obj (romacs-agent--agy-read-json path))
                          (sender (romacs-agent--agy-non-blank (romacs-agent--value (gethash "sender" obj))))
                          (ts (romacs-agent--agy-timestamp (romacs-agent--value (gethash "timestamp" obj)))))
                (puthash sender (romacs-agent--agy-time-max (gethash sender table) ts) table))))))))))

(defun romacs-agent--agy-child-root-time (root variant child-id root-sid)
  "Latest ROOT-SID message time in CHILD-ID's inbox under ROOT/VARIANT.
Returns `(ok . TIME)', `none' if absent or without root messages, or
`unreadable' on bounds, symlink, or parse failure."
  (let ((msg-dir (romacs-agent--agy-walk-path
                  root (list variant "brain" child-id ".system_generated" "messages") 'directory)))
    (cond
     ((eq msg-dir 'absent) 'none)
     ((not (stringp msg-dir)) 'unreadable)
     (t (let ((files (romacs-agent--agy-inbox-files msg-dir))
              (latest nil)
              (bad nil))
          (if (memq files '(error too-many))
              'unreadable
            (while (and (not bad) files)
              (let* ((path (romacs-agent--agy-safe-path msg-dir (list (pop files)) 'file))
                     (obj (and path (romacs-agent--agy-read-json path))))
                (if (not obj)
                    (setq bad t)
                  (when (equal (romacs-agent--agy-non-blank (romacs-agent--value (gethash "sender" obj)))
                               root-sid)
                    (let ((ts (romacs-agent--agy-timestamp (romacs-agent--value (gethash "timestamp" obj)))))
                      (if ts (setq latest (romacs-agent--agy-time-max latest ts))
                        (setq bad t)))))))
            (cond (bad 'unreadable)
                  (latest (cons 'ok latest))
                  (t 'none))))))))

(defun romacs-agent--agy-match-subagents (subagents records &optional seen)
  "Match active SUBAGENTS entries to disk RECORDS as ((TOOL-ID . RECORD) ...).
SEEN lists retired conversation ids excluded from role-only fallback matching."
  (let ((claimed (make-hash-table :test #'equal))
        (matched nil)
        (unmatched nil))
    (dolist (entry subagents)
      (if-let* ((conv-id (nth 1 entry))
                (rec (cl-find conv-id records :key (lambda (r) (plist-get r :id)) :test #'equal)))
          (progn (puthash conv-id t claimed)
                 (push (cons (car entry) rec) matched))
        (unless (nth 1 entry) (push entry unmatched))))
    (let ((pool (cl-remove-if (lambda (r)
                                (let ((cid (plist-get r :id)))
                                  (or (gethash cid claimed) (member cid seen))))
                              records)))
      (dolist (entry unmatched)
        (let ((title (nth 2 entry)))
          (when (and (stringp title) (not (string-empty-p title))
                     (= 1 (cl-count title unmatched :key #'caddr :test #'equal)))
            (let ((hits (cl-remove-if-not (lambda (r) (equal (plist-get r :role) title)) pool)))
              (when (= (length hits) 1)
                (push (cons (car entry) (car hits)) matched)))))))
    (nreverse matched)))

(defun romacs-agent--agy-child-end-state (root variant root-sid replies rec)
  "Derive end state (`stopped', `completed', or nil) for subagent REC."
  (let ((child-id (plist-get rec :id)))
    (cond
     ((equal (plist-get rec :state) "SUBAGENT_STATE_KILLED") 'stopped)
     ((when-let* ((reply-time (and replies (gethash child-id replies))))
        (pcase (romacs-agent--agy-child-root-time root variant child-id root-sid)
          ('none 'completed)
          (`(ok . ,root-time) (when (time-less-p root-time reply-time) 'completed))))))))

(defun romacs-agent--agy-session-brain (session &optional sid)
  "Return `(ROOT VARIANT . SYS-DIR)' for SESSION's live brain dir, or nil."
  (when-let* ((sid (or sid (romacs-agent-harness-session session)))
              ((romacs-agent--agy-native-id-p sid))
              (home (romacs-agent--home 'agy (romacs-agent-config-dir session)))
              ((stringp home))
              ((file-directory-p home))
              (root (directory-file-name (file-truename home)))
              (brain (romacs-agent--agy-brain-dir root sid)))
    (cons root brain)))

(defun romacs-agent--agy-existing-subagent-ids (session &optional sid)
  "List existing safe `.json' stems in SESSION's `subagents/' directory."
  (when-let* ((info (romacs-agent--agy-session-brain session sid))
              (sub-dir (romacs-agent--agy-safe-path (cddr info) '("subagents") 'directory))
              (files (let ((case-fold-search nil))
                       (ignore-errors (directory-files sub-dir nil "\\.json\\'" t
                                                       (1+ romacs-agent--agy-max-subagent-files)))))
              ((<= (length files) romacs-agent--agy-max-subagent-files)))
    (cl-loop for name in files
             for stem = (file-name-sans-extension name)
             when (romacs-agent--agy-native-id-p stem) collect stem)))

(defun romacs-agent--agy-mtime (path)
  "Modification time of PATH, or nil if absent."
  (when-let* ((attrs (and (stringp path) (file-attributes path))))
    (file-attribute-modification-time attrs)))

(defun romacs-agent--agy-brain-stamp (root variant sys-dir subagents)
  "Modification-time snapshot of SYS-DIR and known active child paths."
  (list (romacs-agent--agy-mtime (romacs-agent--agy-safe-path sys-dir '("subagents") 'directory))
        (romacs-agent--agy-mtime (romacs-agent--agy-safe-path sys-dir '("messages") 'directory))
        (cl-loop for entry in subagents
                 for cid = (nth 1 entry)
                 when (romacs-agent--agy-native-id-p cid)
                 collect (list cid
                               (romacs-agent--agy-mtime
                                (romacs-agent--agy-safe-path sys-dir (list "subagents" (concat cid ".json")) 'file))
                               (romacs-agent--agy-mtime
                                (romacs-agent--agy-safe-path
                                 root (list variant "brain" cid ".system_generated" "messages") 'directory))))))

(defun romacs-agent--agy-settled-subagents (session state)
  "Inspect AGY brain records for active subagents in SESSION under STATE.
Returns nil when directory and known-child mtimes match `:brain-stamp', or
a plist `(:settled ALIST :matched-ids ALIST :brain-stamp STAMP)'."
  (when-let* ((info (romacs-agent--agy-session-brain session))
              (root (car info))
              (variant (cadr info))
              (sys-dir (cddr info))
              (subagents (plist-get state :subagents))
              (stamp (romacs-agent--agy-brain-stamp root variant sys-dir subagents))
              ((not (equal stamp (plist-get state :brain-stamp)))))
    (let* ((records (romacs-agent--agy-read-subagents sys-dir))
           (matched (and records (romacs-agent--agy-match-subagents
                                  subagents records (plist-get state :seen-subagents))))
           (matched-ids (mapcar (lambda (p) (cons (car p) (plist-get (cdr p) :id))) matched))
           (need-replies (cl-some (lambda (pair)
                                    (not (equal (plist-get (cdr pair) :state) "SUBAGENT_STATE_KILLED")))
                                  matched))
           (replies (and matched need-replies (romacs-agent--agy-parent-replies sys-dir)))
           (settled (and matched
                         (delq nil (mapcar (lambda (pair)
                                             (when-let* ((end (romacs-agent--agy-child-end-state
                                                               root variant (romacs-agent-harness-session session)
                                                               replies (cdr pair))))
                                               (cons (car pair) end)))
                                           matched))))
           (remaining (cl-loop for entry in subagents
                               unless (assoc (car entry) settled)
                               collect (let ((cid (or (nth 1 entry) (cdr (assoc (car entry) matched-ids)))))
                                         (list (car entry) cid (nth 2 entry) (nth 3 entry)))))
           (next-stamp (and remaining (equal remaining subagents) stamp)))
      (list :settled settled :matched-ids matched-ids :brain-stamp next-stamp))))

(defun romacs-agent--agy-update-context (session state update)
  "Read decode context for ACP `session/update' payload UPDATE."
  (let* ((kind (and (hash-table-p update) (gethash "sessionUpdate" update)))
         (live (romacs-agent--live-p session))
         (tool-kind (member kind '("tool_call" "tool_call_update")))
         (tid (and tool-kind (gethash "toolCallId" update)))
         (shown (and (stringp tid) (gethash tid (romacs-agent-tools session)))))
    (append (list :state state :reply (romacs-agent-reply session))
            (when tool-kind (list :shown shown))
            (when (equal kind "plan")
              (list :marks (list (cons "completed" (romacs-agent-glyph 'ok))
                                 (cons "in_progress" (romacs-agent-glyph 'step-doing))
                                 (cons 'default (romacs-agent-glyph 'step-todo)))))
            (when (and live (plist-get state :subagents) (equal kind "usage_update"))
              (when-let* ((scan (romacs-agent--agy-settled-subagents session state)))
                (list :brain-scan scan))))))

(defun romacs-agent--agy-answer-context (session state id line)
  "Read decode context for Antigravity JSON-RPC response LINE with ID."
  (let* ((rpc-method (romacs-agent-driver-rpc-method id))
         (result (romacs-agent--value (gethash "result" line)))
         (sid (or (and (hash-table-p result) (romacs-agent--value (gethash "sessionId" result)))
                  (romacs-agent-harness-session session)))
         (live (romacs-agent--live-p session))
         (session-resp (and live (null (plist-get state :subagents))
                            (hash-table-p result)
                            (member rpc-method '("session/new" "session/resume"))))
         (prompt-resp (and live (plist-get state :subagents)
                           (equal rpc-method "session/prompt"))))
    (append (list :state state
                  :harness-session (romacs-agent-harness-session session)
                  :options (romacs-agent-options session)
                  :bypass (romacs-agent--agy-bypass-p session)
                  :reply (romacs-agent-reply session)
                  :interrupted (romacs-agent-interrupted session))
            (when session-resp (list :snapshot-seen t))
            (when (or session-resp prompt-resp)
              (when-let* ((ids (romacs-agent--agy-existing-subagent-ids session sid)))
                (list :existing-subagent-ids ids))))))

(defun romacs-agent--agy-decode-context (session direction line)
  "Read the values needed to decode Antigravity LINE in DIRECTION."
  (let ((state (romacs-agent-driver-state session))
        (method (gethash "method" line))
        (id (gethash "id" line)))
    (cond
     ((eq direction 'in)
      (let ((fresh-prompt (and (romacs-agent--live-p session)
                               (equal method "session/prompt")
                               (null (plist-get state :prompt))
                               (null (plist-get state :subagents)))))
        (append (list :state state
                      :request (unless method
                                 (gethash (romacs-agent-driver-approval-id (plist-get state :run) id)
                                          (romacs-agent-approvals session))))
                (when fresh-prompt (list :snapshot-seen t))
                (when fresh-prompt
                  (when-let* ((ids (romacs-agent--agy-existing-subagent-ids session)))
                    (list :existing-subagent-ids ids))))))
     ((and method id) (list :state state))
     ((not method) (romacs-agent--agy-answer-context session state id line))
     ((equal method "session/update")
      (let ((params (gethash "params" line)))
        (romacs-agent--agy-update-context
         session state (and (hash-table-p params) (gethash "update" params)))))
     (t (list :state state)))))

(defun romacs-agent--agy-decode (direction line context)
  "Decode Antigravity LINE in DIRECTION using CONTEXT."
  (if (eq direction 'in)
      (romacs-agent--agy-decode-input line context)
    (romacs-agent--agy-decode-output line context)))

(defun romacs-agent--agy-history-can-rpc-p (config-dir id)
  "Whether agy conversation ID under CONFIG-DIR has a DB for `session/load'."
  (and (stringp id) (not (string-empty-p id))
       (or (not (equal romacs-agent-agy-program "agy"))
           (and (romacs-agent--uuid-p id)
                (let ((home (romacs-agent--home 'agy config-dir)))
                  (cl-some (lambda (v)
                             (file-exists-p (expand-file-name (format "%s/conversations/%s.db" v id) home)))
                           romacs-agent--agy-brain-variants))))))

(defun romacs-agent--agy-history-rpc-spec (config-dir)
  "Return lazy `agy acp --stdio' RPC spawn spec for CONFIG-DIR."
  (list (append (list romacs-agent-agy-program) romacs-agent-agy-arguments
                '("acp" "--stdio") (when config-dir (list "--gemini-dir" config-dir)))
        nil "initialize"
        (romacs-mcp--object "protocolVersion" 1 "clientCapabilities" (romacs-mcp--object))
        nil))

(defun romacs-agent--agy-history-apply-patch (scratch event)
  "Update SCRATCH session state from internal replay EVENT."
  (pcase (plist-get event :type)
    ('handshake
     (let ((st (copy-sequence (romacs-agent-driver-state scratch))))
       (cl-loop for (k v) on (plist-get event :state) by #'cddr do (setq st (plist-put st k v)))
       (setf (romacs-agent-driver-state scratch) st)))
    ('record-state
     (let ((st (plist-get event :state)))
       (when (plist-member st :reply) (setf (romacs-agent-reply scratch) (plist-get st :reply)))))
    ('tool
     (when (eq (plist-get event :state) 'started)
       (puthash (plist-get event :id) t (romacs-agent-tools scratch))))))

(defun romacs-agent--agy-history-prompt-events (text)
  "Build user turn-start events for replayed ACP user TEXT."
  (if-let* ((incoming (romacs-agent-incoming-of text)))
      (mapcar (lambda (note) (append (list :type 'arrival) note)) incoming)
    (list (list :type 'input :text text))))

(defun romacs-agent--agy-history-close-turn (scratch cur)
  "Close any open assistant message on SCRATCH and append `done' to CUR."
  (dolist (ev (romacs-agent--agy-close-message
               (romacs-agent-driver-state scratch) (romacs-agent-reply scratch)))
    (romacs-agent--agy-history-apply-patch scratch ev)
    (unless (memq (plist-get ev :type) '(handshake record-state)) (push ev cur)))
  (setf (romacs-agent-reply scratch) nil)
  (nreverse (cons (list :type 'done) cur)))

(defun romacs-agent--agy-history-turns (notes)
  "Decode ACP `session/load' `session/update' NOTES into a vector of turns.
Each turn is a list of chat events ending with `done'."
  (let ((scratch (romacs-agent--make :id "agy-history" :harness 'agy :state 'running
                                     :tools (make-hash-table :test #'equal)
                                     :streamed (make-hash-table :test #'equal)))
        (turns nil) (cur nil) (prompt-parts nil) (turn-n 0))
    (cl-flet ((flush-prompt ()
                (when prompt-parts
                  (let ((text (apply #'concat (nreverse prompt-parts))))
                    (setq prompt-parts nil)
                    (unless (string-empty-p text)
                      (dolist (ev (romacs-agent--agy-history-prompt-events text)) (push ev cur)))))))
      (dolist (note notes)
        (when-let* (((equal (gethash "method" note) "session/update"))
                    (params (gethash "params" note))
                    (update (and (hash-table-p params) (gethash "update" params)))
                    ((hash-table-p update)))
          (if (equal (gethash "sessionUpdate" update) "user_message_chunk")
              (progn
                (when cur (push (romacs-agent--agy-history-close-turn scratch cur) turns) (setq cur nil))
                (unless prompt-parts
                  (setf (romacs-agent-driver-state scratch)
                        (plist-put (copy-sequence (romacs-agent-driver-state scratch))
                                   :prompt (format "h:%d" (cl-incf turn-n)))))
                (push (romacs-agent--agy-content-text (gethash "content" update)) prompt-parts))
            (flush-prompt)
            (dolist (ev (romacs-agent--agy-decode 'out note (romacs-agent--agy-decode-context scratch 'out note)))
              (romacs-agent--agy-history-apply-patch scratch ev)
              (unless (memq (plist-get ev :type) '(handshake record-state)) (push ev cur))))))
      (flush-prompt)
      (when cur (push (romacs-agent--agy-history-close-turn scratch cur) turns)))
    (vconcat (nreverse turns))))

(defun romacs-agent--agy-history-open (seg)
  "Open a tail-paged ACP `session/load' handle for agy segment SEG."
  (when-let* ((sid (plist-get seg :id))
              (server (romacs-agent-history--rpc-server 'agy (plist-get seg :config-dir)))
              (params (romacs-mcp--object "sessionId" sid
                                          "cwd" (or (plist-get seg :cwd) default-directory)
                                          "mcpServers" []))
              (res (romacs-agent-history--rpc-call server "session/load" params nil t))
              (reply (car res))
              ((and (hash-table-p reply) (not (gethash "error" reply)))))
    (let* ((turns (romacs-agent--agy-history-turns (cdr res)))
           (skip (plist-get seg :skip-active-prompt))
           (end (length turns)))
      (when (and skip (> end 0))
        (let* ((last-turn (aref turns (1- end)))
               (first-in (cl-find 'input last-turn :key (lambda (e) (plist-get e :type))))
               (has-reply (cl-some (lambda (e) (memq (plist-get e :type) '(delta tool thinking))) last-turn)))
          (when (and (equal (plist-get first-in :text) skip) (not has-reply))
            (setq end (1- end)))))
      (when (> end 0)
        (list :rpc t
              :page
              (lambda (_budget _below)
                (if (<= end 0) (cons nil nil)
                  (let* ((lo (max 0 (- end 6))) (events nil))
                    (cl-loop for i from lo below end do (setq events (nconc events (copy-sequence (aref turns i)))))
                    (setq end lo)
                    (cons events (> end 0))))))))))

(romacs-agent-define-harness 'agy
  :display "Antigravity" :icon 'agy
  :config-variable "AGY_CONFIG_DIR" :config-default "~/.gemini"
  :program-option 'romacs-agent-agy-program :arguments-option 'romacs-agent-agy-arguments
  :mode-kind #'romacs-agent--agy-mode-kind
  :modes romacs-agent--agy-modes
  :set-mode #'romacs-agent--agy-set-mode
  ;; What Antigravity sets for the commands it runs (a parent session's).
  :scrub '("ANTIGRAVITY_AGENT" "ANTIGRAVITY_AGENTAPI_EXE" "ANTIGRAVITY_APP_DATA_DIR"
           "ANTIGRAVITY_CONVERSATION_ID" "ANTIGRAVITY_CSRF_TOKEN" "ANTIGRAVITY_LS_ADDRESS"
           "ANTIGRAVITY_LS_VERSION" "ANTIGRAVITY_PROJECT_ID" "ANTIGRAVITY_SOURCE_METADATA"
           "ANTIGRAVITY_TRAJECTORY_ID")
  :lifetime 'persistent
  ;; A renewed conversation is a new ACP session, named once Antigravity starts it.
  :renew #'ignore
  :manual-renew-only t
  :select #'romacs-agent--agy-select
  :plan #'romacs-agent--agy-plan
  :models-probe #'romacs-agent--agy-models-probe
  :usage #'romacs-agent--agy-usage
  :argv #'romacs-agent--agy-argv
  :next #'romacs-agent--agy-next
  :input #'romacs-agent--agy-input
  :steerable #'romacs-agent--agy-steerable-p
  :background-waiting #'romacs-agent--agy-background-waiting-p
  :clear-background-waiting #'romacs-agent--agy-clear-background-waiting
  :interrupt #'romacs-agent--agy-interrupt
  :respond #'romacs-agent--agy-respond
  :request-event #'romacs-agent--agy-request-event
  :decode #'romacs-agent--agy-decode
  :decode-context #'romacs-agent--agy-decode-context
  :native-id-p #'romacs-agent--uuid-p
  :ring t
  :history '(:can-rpc romacs-agent--agy-history-can-rpc-p
             :rpc-spec romacs-agent--agy-history-rpc-spec
             :open-rpc romacs-agent--agy-history-open))

(defun romacs-agent--agy-caught-up (session)
  "Snapshot existing AGY subagent ids once replay catches up with none active."
  (when (and (eq (romacs-agent-harness session) 'agy)
             (romacs-agent--live-p session)
             (romacs-agent-harness-session session))
    (let ((state (romacs-agent-driver-state session)))
      (when (and (null (plist-get state :subagents))
                 (or (null (plist-get state :prompt))
                     (not (plist-get state :seen-seeded))))
        (let* ((seen (plist-get state :seen-subagents))
               (next-seen (romacs-agent--agy-keep-seen
                           seen (romacs-agent--agy-existing-subagent-ids session)))
               (next (plist-put (copy-sequence state) :seen-seeded t)))
          (unless (equal next-seen seen)
            (setq next (plist-put next :seen-subagents next-seen)))
          (setf (romacs-agent-driver-state session) next))))))

(add-hook 'romacs-agent-caught-up-functions #'romacs-agent--agy-caught-up)

(provide 'romacs-agent-agy)
;;; romacs-agent-agy.el ends here
