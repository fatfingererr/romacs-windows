;;; romacs-agent-codex-approval-tests.el --- Codex approvals under the policy and scope rules -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Codex's tool approval forms (`mcpServer/elicitation/request', upstream 132da5e) and its command and file
;; approvals, held to the rules every approval keeps in this fork: the default `ask' asks and nothing goes to
;; Codex before the user answers; a run launched under `ask', or any editor's `ask' note, keeps asking whatever
;; this editor's own policy is; a request met in a replay waits, answered by no one, until the user answers;
;; Stop answers nothing; a session answer is shown and sent only where Codex offers one, and recorded as sent.
;; The form is the one Codex 0.180 sent on the second PC (its long description left out).

;;; Code:

(require 'ert)
(require 'cl-lib)
(let ((load-path (cons (file-name-directory (or load-file-name buffer-file-name)) load-path)))
  (require 'romacs-agent-codex-tests))

(defun romacs-agent-codex-approval-tests--form (persist &optional tool)
  "Codex 0.180's approval form for Romacs's TOOL (`romacs_delegate_task'),
its `_meta' offering PERSIST, or no `persist' when PERSIST is `none'."
  (let ((tool (or tool "romacs_delegate_task")))
    (romacs-mcp--object
     "threadId" "th" "serverName" "romacs" "mode" "form"
     "message" (format "Allow the romacs MCP server to run tool \"%s\"?" tool)
     "requestedSchema" (romacs-mcp--object "properties" (romacs-mcp--object) "type" "object")
     "_meta" (apply #'romacs-mcp--object
                    "codex_approval_kind" "mcp_tool_call" "tool_name" tool
                    "tool_params" (romacs-mcp--object "isolation" "worktree" "mode" "wait" "task" (concat "for " tool))
                    "tool_params_display" []
                    (unless (eq persist 'none) (list "persist" persist))))))

(defun romacs-agent-codex-approval-tests--command (decisions &optional method)
  "A command (or METHOD's) approval, `availableDecisions' DECISIONS, none
when DECISIONS is `none'."
  (apply #'romacs-mcp--object "threadId" "th" "turnId" "t1" "itemId" "k" "command" "make" "cwd" "/w"
         (append (and (equal method "item/fileChange/requestApproval") (list "grantRoot" :null))
                 (unless (eq decisions 'none) (list "availableDecisions" decisions)))))

(defconst romacs-agent-codex-approval-tests--real-decisions
  (vector "accept" (romacs-mcp--object "acceptWithExecpolicyAmendment"
                                       (romacs-mcp--object "execpolicy_amendment" ["make"]))
          "cancel")
  "`availableDecisions' as Codex 0.180 sent it for a command on the second PC.")

(defmacro romacs-agent-codex-approval-tests--with (policy run &rest body)
  "BODY with a ready Codex `session' whose run was launched under RUN (a
note's word, or nil for none), this editor's policy POLICY, its approval
events in `events' and the notes it writes in `notes'; timers run at once."
  (declare (indent 2))
  `(let ((romacs-agent-approval-policy ,policy) (notes nil) (events nil))
     (romacs-agent-codex-tests--with ()
       ;; Its run's record, as the policy tests raise it (no startup line written), then its startup done.
       (romacs-agent--raise session (car (romacs-agent--record-note-events
                                          (apply #'romacs-mcp--object "type" "run" (and ,run (list "approval" ,run))))))
       (romacs-agent-codex-tests--ready session)
       ;; Timers run at once, as the policy tests have them: an answer the policy gives goes then.
       (cl-letf (((symbol-function 'romacs-agent--note) (lambda (_ note) (push note notes)))
                 ((symbol-function 'run-at-time) (lambda (_time _repeat f &rest args) (apply f args))))
         (let ((romacs-agent-event-functions (list (lambda (_ e) (push e events)))))
           (ignore notes events)
           ,@body)))))

(defun romacs-agent-codex-approval-tests--event (events)
  "The last approval event among EVENTS."
  (cl-find 'approval events :key (lambda (e) (plist-get e :type))))

(defun romacs-agent-codex-approval-tests--accepted-p (written id)
  "Whether any line in WRITTEN answers request ID by allowing it."
  (cl-some (lambda (entry)
             (let* ((line (car entry)) (result (and (hash-table-p line) (gethash "result" line))))
               (and (equal (gethash "id" line) id) (hash-table-p result)
                    (or (equal (gethash "action" result) "accept")
                        (member (gethash "decision" result) '("accept" "acceptForSession"))))))
           written))

;;; Gate D: the policy contract, Codex's forms included.

(ert-deftest romacs-agent-codex-approval-d1-ask-asks-and-answers-once ()
  ;; D1.  The default `ask': the form is asked as Romacs's own tool and nothing goes to Codex until the user
  ;; answers.  Denied, declined; allowed, accepted once, for exactly the request asked.
  (romacs-agent-codex-approval-tests--with 'ask "ask"
    (let ((before (last-written)))
      (out "id" 2 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session" "always"]))
      (let* ((event (romacs-agent-codex-approval-tests--event events)) (handle (plist-get event :request-id)))
        (should (equal (plist-get event :tool) "mcp__romacs__romacs_delegate_task"))
        (should (equal (gethash "task" (plist-get event :input)) "for romacs_delegate_task"))
        (should-not (plist-get event :user))
        (should (member handle (romacs-agent-asks session)))
        (romacs-agent--allow-tool-calls session)
        (should (eq (last-written) before))
        (romacs-agent-respond session handle nil nil 'user)
        (should (equal (gethash "id" (last-written)) 2))
        (should (equal (gethash "action" (gethash "result" (last-written))) "decline"))
        (should (equal (gethash "decision" (car notes)) "deny"))
        (echo)))
    (setq events nil notes nil)
    (out "id" 3 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session" "always"]))
    (let ((handle (romacs-agent-codex-tests--asked events)))
      (romacs-agent-respond session handle t nil 'user)
      (let ((result (gethash "result" (last-written))))
        (should (equal (gethash "id" (last-written)) 3))
        (should (equal (gethash "action" result) "accept"))
        (should (eq (gethash "_meta" result) :null)))
      (should (equal (gethash "scope" (car notes)) "once"))
      (should (equal (gethash "by" (car notes)) "user"))
      (should-not (romacs-agent-codex-approval-tests--accepted-p romacs-agent-codex-tests--written 2)))))

(ert-deftest romacs-agent-codex-approval-d2-an-ask-run-keeps-asking-a-looser-editor ()
  ;; D2.  A run launched under `ask'; this editor is set to `allow' (attached again, say).  Its form is not
  ;; answered for the user, met live or once caught up: the user decides.
  (romacs-agent-codex-approval-tests--with 'allow "ask"
    (let ((before (last-written)))
      (out "id" 4 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session" "always"]))
      (let ((handle (romacs-agent-codex-tests--asked events)))
        (romacs-agent--allow-tool-calls session)
        (should (eq (last-written) before))
        (should (member handle (romacs-agent-asks session)))
        (should (eq (romacs-agent--policy session) 'ask))
        (romacs-agent-respond session handle t nil 'user)
        (should (equal (gethash "action" (gethash "result" (last-written))) "accept"))))))

(ert-deftest romacs-agent-codex-approval-d3-stale-metadata-cannot-loosen ()
  ;; D3.  This editor and its run's launch say `allow' (stale); another editor's `ask' note has since been
  ;; recorded.  The note wins: the form is asked, not accepted.
  (romacs-agent-codex-approval-tests--with 'allow "allow"
    (should (eq (romacs-agent--policy session) 'allow))
    (feed "note" (romacs-mcp--object "type" "policy" "approval" "ask"))
    (should (eq (romacs-agent--policy session) 'ask))
    (let ((before (last-written)))
      (out "id" 5 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session" "always"]))
      (romacs-agent--allow-tool-calls session)
      (should (eq (last-written) before))
      (should (member (romacs-agent-codex-tests--asked events) (romacs-agent-asks session))))))

(ert-deftest romacs-agent-codex-approval-d4-a-replayed-form-waits-for-its-user ()
  ;; D4.  The editor closed or was killed with a form waiting; the next one replays it.  Nothing is written
  ;; during the replay or once caught up, under either policy of this editor; it waits until its user answers,
  ;; and drawing it again does not ask it twice.
  (dolist (policy '(ask allow))
    (let ((romacs-agent-approval-policy policy) (events nil))
      (romacs-agent-codex-tests--with ()
        (setf (romacs-agent-caught-up session) nil)
        (let ((romacs-agent-event-functions (list (lambda (_ e) (push e events)))))
          (romacs-agent--raise session (car (romacs-agent--record-note-events
                                             (romacs-mcp--object "type" "run" "approval" "ask"))))
          (romacs-agent-codex-tests--ready session)
          (out "id" 6 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session" "always"]))
          (should-not romacs-agent-codex-tests--written)
          (setf (romacs-agent-caught-up session) t)
          (romacs-agent--allow-tool-calls session)
          (should-not romacs-agent-codex-tests--written)
          (let ((handle (romacs-agent-codex-tests--asked events)))
            (should (equal (romacs-agent-asks session) (list handle)))
            (romacs-agent-respond session handle t nil 'user)
            (should (equal (gethash "id" (last-written)) 6))
            (should (equal (gethash "action" (gethash "result" (last-written))) "accept"))))))))

(ert-deftest romacs-agent-codex-approval-d5-stop-answers-nothing ()
  ;; D5.  A form waits when the user stops the session.  Stop writes no answer; with its harness gone the request
  ;; is moot and cannot be answered; nothing waiting that is not the user's opens the stopped session again.
  (romacs-agent-codex-approval-tests--with 'ask "ask"
    (out "id" 7 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session" "always"]))
    (let ((handle (romacs-agent-codex-tests--asked events)) (before (last-written)) (opened 0))
      (cl-letf (((symbol-function 'romacs-agent--stop-harness) (lambda (_) t))
                ((symbol-function 'romacs-agent-watch-stop) #'ignore)
                ((symbol-function 'romacs-agent--stop-again-once-attached) #'ignore)
                ((symbol-function 'romacs-agent--open) (lambda (_) (cl-incf opened)))
                ((symbol-function 'romacs-agent--dispatch) #'ignore))
        (romacs-agent-stop session)
        (should (eq (last-written) before))
        (should (romacs-agent--stopped-by-user-p session))
        (feed "exit" 1)
        (should (= (hash-table-count (romacs-agent-approvals session)) 0))
        (should-error (romacs-agent-respond session handle t nil 'user) :type 'user-error)
        (romacs-agent--opened session (romacs-agent-item "from another" :kind 'next :messages (list '(:from "x"))))
        (should (= opened 0))
        (should-not (romacs-agent-codex-approval-tests--accepted-p romacs-agent-codex-tests--written 7))))))

(ert-deftest romacs-agent-codex-approval-d6-intentional-allow-accepts-once ()
  ;; D6.  This editor and its run both under `allow', no `ask' note: the form is allowed for the user, once, as
  ;; the policy's answer.
  (romacs-agent-codex-approval-tests--with 'allow "allow"
    (out "id" 8 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session" "always"]))
    (let ((result (gethash "result" (last-written))))
      (should (equal (gethash "id" (last-written)) 8))
      (should (equal (gethash "action" result) "accept"))
      (should (eq (gethash "_meta" result) :null)))
    (should (equal (gethash "by" (car notes)) "policy"))
    (should (equal (gethash "scope" (car notes)) "once"))
    (should (= (cl-count-if (lambda (e) (equal (gethash "id" (car e)) 8)) romacs-agent-codex-tests--written) 1))))

;;; Gate A: a reattachment's replay neither loses nor doubles a waiting form.

(ert-deftest romacs-agent-codex-approval-a-replayed-form-is-asked-once ()
  ;; The form's record replayed again by a reattachment (its supervisor's ring sends what waits, the same record, the
  ;; same seq): one request, asked once; answered, it goes once.
  (romacs-agent-codex-approval-tests--with 'ask "ask"
    (let ((record (make-hash-table :test #'equal)))
      (puthash "seq" 900 record)
      (puthash "out" (romacs-agent-codex-tests--json
                      (romacs-mcp--object "id" 13 "method" "mcpServer/elicitation/request"
                                          "params" (romacs-agent-codex-approval-tests--form ["session" "always"])))
               record)
      (romacs-agent--record session record)
      (romacs-agent--record session record)
      (should (= (cl-count 'approval events :key (lambda (e) (plist-get e :type))) 1))
      (should (= (length (romacs-agent-asks session)) 1))
      (romacs-agent-respond session (car (romacs-agent-asks session)) t nil 'user)
      (should (= (cl-count-if (lambda (e) (equal (gethash "id" (car e)) 13)) romacs-agent-codex-tests--written) 1)))))

;;; Gate C: a session answer only where Codex offers one, recorded as sent.

(defun romacs-agent-codex-approval-tests--scope-case (method params offered)
  "Ask METHOD of PARAMS under `ask'; check OFFERED against the keys shown,
the answer sent and the note recorded, for a session answer and a once."
  (romacs-agent-codex-approval-tests--with 'ask "ask"
    (out "id" 9 "method" method "params" params)
    (let* ((event (romacs-agent-codex-approval-tests--event events))
           (handle (plist-get event :request-id))
           (keys (romacs-agent-log--ask-keys event))
           (mcp (equal method "mcpServer/elicitation/request")))
      (should (eq (not (plist-get event :once-only)) offered))
      (should (eq (and (string-search "allow for this session" keys) t) offered))
      (if offered
          (progn
            (romacs-agent-respond session handle '(:always t) nil 'user)
            (let ((result (gethash "result" (last-written))))
              (if mcp
                  (should (equal (gethash "persist" (gethash "_meta" result)) "session"))
                (should (equal (gethash "decision" result) "acceptForSession"))))
            (should (equal (gethash "scope" (car notes)) "session")))
        (let ((before (last-written)))
          (should-error (romacs-agent-respond session handle '(:always t) nil 'user) :type 'user-error)
          (should-not notes)
          (should (eq (last-written) before))
          (should (gethash handle (romacs-agent-approvals session)))
          (romacs-agent-respond session handle t nil 'user)
          (let ((result (gethash "result" (last-written))))
            (if mcp
                (progn (should (equal (gethash "action" result) "accept")) (should (eq (gethash "_meta" result) :null)))
              (should (equal (gethash "decision" result) "accept"))))
          (should (equal (gethash "scope" (car notes)) "once")))))))

(ert-deftest romacs-agent-codex-approval-session-only-where-offered ()
  (let ((form "mcpServer/elicitation/request") (command "item/commandExecution/requestApproval")
        (file "item/fileChange/requestApproval"))
    (pcase-dolist (`(,method ,params ,offered)
                   `((,form ,(romacs-agent-codex-approval-tests--form ["session" "always"]) t)
                     (,form ,(romacs-agent-codex-approval-tests--form "session") t)
                     (,form ,(romacs-agent-codex-approval-tests--form "always") nil)
                     (,form ,(romacs-agent-codex-approval-tests--form :null) nil)
                     (,form ,(romacs-agent-codex-approval-tests--form 'none) nil)
                     (,command ,(romacs-agent-codex-approval-tests--command romacs-agent-codex-approval-tests--real-decisions) nil)
                     (,command ,(romacs-agent-codex-approval-tests--command ["accept" "acceptForSession" "cancel"]) t)
                     (,command ,(romacs-agent-codex-approval-tests--command 'none) nil)
                     (,command ,(romacs-agent-codex-approval-tests--command "acceptForSession") nil)
                     (,command ,(romacs-agent-codex-approval-tests--command ["accept" "someLaterDecision"]) nil)
                     (,file ,(romacs-agent-codex-approval-tests--command ["accept" "acceptForSession"] file) t)
                     (,file ,(romacs-agent-codex-approval-tests--command 'none file) nil)))
      (ert-info ((format "%s %S" method (or (gethash "availableDecisions" params)
                                            (and (hash-table-p (gethash "_meta" params)) (gethash "persist" (gethash "_meta" params))))))
        (romacs-agent-codex-approval-tests--scope-case method params offered)))))

(ert-deftest romacs-agent-codex-approval-recorded-scope-is-the-one-given ()
  ;; The note records the scope Codex was given: a permissions grant for its turn as the turn, for the session as
  ;; the session; a denial as once.  A request Codex allows once only is known as such to every answerer (the chat,
  ;; the menu, a remote client's `agents/answer'); one it offers a session answer for is not.
  (romacs-agent-codex-approval-tests--with 'ask "ask"
    (let ((params (romacs-mcp--object "threadId" "th" "turnId" "t1" "itemId" "p" "cwd" "/work" "reason" :null
                                      "permissions" (romacs-mcp--object "network" (romacs-mcp--object "enabled" t)))))
      (pcase-dolist (`(,id ,allow ,scope) '((20 t "turn") (21 (:always t) "session")))
        (out "id" id "method" "item/permissions/requestApproval" "params" params)
        (romacs-agent-respond session (plist-get (romacs-agent-codex-approval-tests--event events) :request-id)
                              allow nil 'user)
        (should (equal (gethash "id" (last-written)) id))
        (should (equal (gethash "scope" (gethash "result" (last-written))) scope))
        (should (equal (gethash "scope" (car notes)) scope)))
      (out "id" 22 "method" "item/permissions/requestApproval" "params" params)
      (romacs-agent-respond session (plist-get (romacs-agent-codex-approval-tests--event events) :request-id) nil nil 'user)
      (should (equal (gethash "decision" (car notes)) "deny"))
      (should (equal (gethash "scope" (car notes)) "once")))
    (out "id" 23 "method" "item/commandExecution/requestApproval"
         "params" (romacs-agent-codex-approval-tests--command romacs-agent-codex-approval-tests--real-decisions))
    (should (romacs-agent--once-only-p session (plist-get (romacs-agent-codex-approval-tests--event events) :request-id)))
    (out "id" 24 "method" "item/commandExecution/requestApproval"
         "params" (romacs-agent-codex-approval-tests--command ["accept" "acceptForSession" "cancel"]))
    (should-not (romacs-agent--once-only-p session (plist-get (romacs-agent-codex-approval-tests--event events) :request-id)))))

(ert-deftest romacs-agent-codex-approval-a-remote-session-answer-to-a-once-only-request-is-refused ()
  ;; A remote client's `agents/answer' asking a session answer of a request Codex allows once only: refused as not
  ;; offered, nothing sent or recorded, the request still waiting; answered once, it goes, recorded once.
  (require 'romacs-agent-service-commands)
  (romacs-agent-codex-approval-tests--with 'ask "ask"
    (out "id" 25 "method" "item/commandExecution/requestApproval"
         "params" (romacs-agent-codex-approval-tests--command romacs-agent-codex-approval-tests--real-decisions))
    (let* ((handle (plist-get (romacs-agent-codex-approval-tests--event events) :request-id))
           (before (last-written))
           (answer
            (lambda (scope)
              (cl-letf (((symbol-function 'romacs-agent-service--command) (lambda (_rpc _name _params f) (funcall f)))
                        ((symbol-function 'romacs-agent-service--live-session) (lambda (_) session))
                        ((symbol-function 'romacs-agent-service--asked-by) (lambda (_s _h) (cons handle nil)))
                        ((symbol-function 'romacs-agent-service--actor) (lambda (_) 'user))
                        ((symbol-function 'romacs-agent-service--fail)
                         (lambda (_code kind &rest _) (signal 'error (list kind)))))
                (condition-case err
                    (progn (romacs-agent-service--answer-request
                            nil (romacs-mcp--object "handle" (romacs-mcp--object) "decision" "allow" "scope" scope))
                           'written)
                  (error (cadr err)))))))
      (should (equal (funcall answer "session") "scope-not-offered"))
      (should (eq (last-written) before))
      (should-not notes)
      (should (gethash handle (romacs-agent-approvals session)))
      (should (eq (funcall answer "once") 'written))
      (should (equal (gethash "decision" (gethash "result" (last-written))) "accept"))
      (should (equal (gethash "scope" (car notes)) "once")))))

;;; Gate A: several at once, malformed forms, a replay.

(ert-deftest romacs-agent-codex-approval-forms-at-once-stay-apart ()
  ;; Two forms waiting at once, for two tools: each its own request, answered to its own id, in either order.
  (romacs-agent-codex-approval-tests--with 'ask "ask"
    (out "id" 10 "method" "mcpServer/elicitation/request" "params" (romacs-agent-codex-approval-tests--form ["session"]))
    (let ((first (romacs-agent-codex-approval-tests--event events)))
      (out "id" 11 "method" "mcpServer/elicitation/request"
           "params" (romacs-agent-codex-approval-tests--form ["session"] "romacs_task_cancel"))
      (let ((second (romacs-agent-codex-approval-tests--event events)))
        (should-not (equal (plist-get first :request-id) (plist-get second :request-id)))
        (should (equal (plist-get second :tool) "mcp__romacs__romacs_task_cancel"))
        (should (= (length (romacs-agent-asks session)) 2))
        (romacs-agent-respond session (plist-get second :request-id) t nil 'user)
        (should (equal (gethash "id" (last-written)) 11))
        (should (equal (gethash "action" (gethash "result" (last-written))) "accept"))
        (echo)
        (should (equal (romacs-agent-asks session) (list (plist-get first :request-id))))
        (romacs-agent-respond session (plist-get first :request-id) nil nil 'user)
        (should (equal (gethash "id" (last-written)) 10))
        (should (equal (gethash "action" (gethash "result" (last-written))) "decline"))))))

(ert-deftest romacs-agent-codex-approval-malformed-forms-are-declined-unasked ()
  ;; A form Romacs does not know as a tool approval is never asked as one and never accepted, under the loosest
  ;; policy too: it is refused, and the chat says so.
  (let ((cases
         (list (cons "no _meta" (lambda (p) (remhash "_meta" p)))
               (cons "another kind" (lambda (p) (puthash "codex_approval_kind" "other" (gethash "_meta" p))))
               (cons "user input" (lambda (p) (puthash "codex_requires_user_input" t (gethash "_meta" p))))
               (cons "a field" (lambda (p) (puthash "x" (romacs-mcp--object "type" "string")
                                                    (gethash "properties" (gethash "requestedSchema" p)))))
               (cons "required" (lambda (p) (puthash "required" ["x"] (gethash "requestedSchema" p))))
               (cons "url mode" (lambda (p) (puthash "mode" "url" p)))
               (cons "no server" (lambda (p) (puthash "serverName" "" p)))
               (cons "no tool" (lambda (p) (remhash "tool_name" (gethash "_meta" p))))
               (cons "no message" (lambda (p) (remhash "message" p)))
               (cons "not an object" (lambda (p) (puthash "type" "array" (gethash "requestedSchema" p)))))))
    (pcase-dolist (`(,name . ,spoil) cases)
      (ert-info (name)
        (romacs-agent-codex-approval-tests--with 'allow "allow"
          (let ((params (romacs-agent-codex-approval-tests--form ["session" "always"])))
            (funcall spoil params)
            (out "id" 12 "method" "mcpServer/elicitation/request" "params" params)
            (should-not (romacs-agent-codex-approval-tests--event events))
            (should (cl-find 'status events :key (lambda (e) (plist-get e :type))))
            (should (equal (gethash "id" (last-written)) 12))
            (should (gethash "error" (last-written)))
            (should-not (romacs-agent-codex-approval-tests--accepted-p romacs-agent-codex-tests--written 12))))))))

(provide 'romacs-agent-codex-approval-tests)
;;; romacs-agent-codex-approval-tests.el ends here
