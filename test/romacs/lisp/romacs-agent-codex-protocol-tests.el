;;; romacs-agent-codex-protocol-tests.el --- Codex app-server exchanges -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(let ((load-path (cons (file-name-directory (or load-file-name buffer-file-name)) load-path)))
  (require 'romacs-agent-codex-tests))

(defun romacs-agent-codex-protocol--form (mode persist)
  (romacs-mcp--object
   "threadId" "th" "serverName" "local-server" "mode" mode "message" "Run this tool?"
   "requestedSchema" (romacs-mcp--object "type" "object" "properties" (romacs-mcp--object))
   "_meta" (romacs-mcp--object "codex_approval_kind" "mcp_tool_call" "persist" persist
                               "tool_name" "romacs_task_send" "tool_params" (romacs-mcp--object "taskId" "target"))))

(ert-deftest romacs-agent-codex-mcp-decisions ()
  (let ((romacs-agent-approval-policy 'ask))
    (romacs-agent-codex-tests--with ()
      (romacs-agent-codex-tests--ready session)
      (let* (events (romacs-agent-event-functions (list (lambda (_ event) (push event events)))))
        (pcase-dolist (`(,id ,persist ,choice ,scope)
                       '((1 "session" t nil) (2 "session" nil nil) (3 "session" (:always t) t)
                         (4 ["session" "always"] (:always t) t) (5 "always" (:always t) nil)))
          (out "id" id "method" "mcpServer/elicitation/request"
               "params" (romacs-agent-codex-protocol--form "form" persist))
          (let* ((handle (romacs-agent-codex-tests--asked events))
                 (wire (gethash handle (romacs-agent-approvals session))))
            (should wire)
            (let ((shown (romacs-agent-log--ask-text (romacs-agent-request-event session handle wire))))
              (dolist (word '("local-server" "romacs_task_send" "target" "Run this tool"))
                (should (string-match-p word shown))))
            (romacs-agent-respond session handle choice))
          (let* ((result (gethash "result" (last-written))) (meta (gethash "_meta" result)))
            (should (equal (gethash "action" result) (if choice "accept" "decline")))
            (should (eq (gethash "content" result) :null))
            (if scope (should (equal (gethash "persist" meta) "session")) (should (eq meta :null))))
          (echo)
          (should (equal (plist-get (car events) :behavior) (if choice "allow" "deny"))))
        (out "id" 6 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-protocol--form "form" :null))
        (notify "serverRequest/resolved" "threadId" "th" "requestId" 6)
        (should (eq (plist-get (car events) :how) 'harness))
        (should (zerop (hash-table-count (romacs-agent-approvals session))))))))

(ert-deftest romacs-agent-codex-mcp-policy ()
  (let ((romacs-agent-approval-policy 'allow))
    (romacs-agent-codex-tests--with ()
      (romacs-agent-codex-tests--ready session)
      ;; The run's own policy too: this fork answers under `allow' only when the editor's and the
      ;; run's both are (`romacs-agent--policy'); a run its launching editor started under `allow'.
      (setf (romacs-agent-driver-state session) (plist-put (romacs-agent-driver-state session) :approval 'allow))
      (let* (events (romacs-agent-event-functions (list (lambda (_ event) (push event events))))
             (method "mcpServer/elicitation/request"))
        (dolist (mode '("url" "openai/userVerification" "openai/form" "form"))
          (let ((params (romacs-agent-codex-protocol--form mode "session")))
            (when (equal mode "form") (puthash "secret" (romacs-mcp--object) (gethash "properties" (gethash "requestedSchema" params))))
            (setq events nil)
            (out "id" 1 "method" method "params" params)
            (should-not (romacs-agent-codex-tests--asked events))
            (should (cl-find 'status events :key (lambda (e) (plist-get e :type))))
            (should (gethash "error" (last-written)))
            (echo)))
        (out "id" 2 "method" method "params" (romacs-agent-codex-protocol--form "form" "session"))
        (romacs-agent--answer-unasked session (romacs-agent-codex-tests--asked events))
        (let ((result (gethash "result" (last-written))))
          (should (equal (gethash "action" result) "accept"))
          (should (eq (gethash "_meta" result) :null)))
        (echo)
        (remhash "c" romacs-agent--sessions)
        (out "id" 3 "method" method "params" (romacs-agent-codex-protocol--form "form" "session"))
        (should (= (gethash "id" (last-written)) 2))
        (feed "in" (romacs-mcp--object "id" 3 "result" (romacs-mcp--object "action" "decline")))
        (should (equal (plist-get (car events) :behavior) "deny"))))))

(provide 'romacs-agent-codex-protocol-tests)
;;; romacs-agent-codex-protocol-tests.el ends here
