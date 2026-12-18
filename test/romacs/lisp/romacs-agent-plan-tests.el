;;; romacs-agent-plan-tests.el --- Plan mode, as T3 Code has it -*- lexical-binding: t; -*-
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
  (require 'romacs-agent-ui))

;; The real `romacs-agent-respond', for tests the fixture stubs it in.
(defalias 'romacs-agent-plan-tests--respond (symbol-function 'romacs-agent-respond))

(defmacro romacs-agent-plan-tests--with (harness &rest body)
  "BODY with `session' of HARNESS, live; `written' and `answered' collect."
  (declare (indent 1))
  `(let* ((romacs-agent--sessions (make-hash-table :test #'equal))
          (session (romacs-agent--make :id "p" :harness ,harness :provider (symbol-name ,harness) :state 'idle
                                       :caught-up t :permission-mode "bypassPermissions"
                                       :tools (make-hash-table :test #'equal) :streamed (make-hash-table :test #'equal)))
          (written nil) (answered nil))
     (puthash "p" session romacs-agent--sessions)
     (cl-letf (((symbol-function 'romacs-agent--manifest-put) #'ignore)
               ((symbol-function 'process-live-p) (lambda (_) t))
               ((symbol-function 'romacs-agent--line) (lambda (_s object &optional _j) (push object written)))
               ((symbol-function 'romacs-agent--note) #'ignore)
               ((symbol-function 'run-at-time) (lambda (_time _repeat f &rest args) (apply f args)))
               ((symbol-function 'romacs-agent-respond)
                (lambda (_s id allow &optional message by) (push (list id allow message by) answered))))
       ,@body)))

(ert-deftest romacs-agent-plan-claude-switches-live-and-back ()
  (romacs-agent-plan-tests--with 'claude
    (romacs-agent-set-plan session t)
    (should (plist-get (romacs-agent-options session) :plan))
    (should (equal (plist-get (romacs-agent-options session) :plan-from) "bypassPermissions"))
    (let ((request (gethash "request" (car written))))
      (should (equal (gethash "subtype" request) "set_permission_mode"))
      (should (equal (gethash "mode" request) "plan")))
    ;; Back to the mode it had.
    (romacs-agent-set-plan session nil)
    (should-not (plist-get (romacs-agent-options session) :plan))
    (should (equal (gethash "mode" (gethash "request" (car written))) "bypassPermissions"))
    ;; Its status says the mode.
    (should (equal (car (romacs-agent--decode-driver-record
                         session 'out (romacs-mcp--object "type" "system" "subtype" "status" "status" :null
                                                     "permissionMode" "plan")))
                   '(:type mode :permission-mode "plan")))))

(ert-deftest romacs-agent-plan-the-harness-is-put-in-plan-mode-when-ready ()
  ;; However it started (a launch, a resume, an attach): once ready, put
  ;; in plan mode, once.
  (romacs-agent-plan-tests--with 'claude
    (setf (romacs-agent-options session) '(:plan t :plan-from "bypassPermissions")
          (romacs-agent-driver-state session) (list :initialized t)
          (romacs-agent-permission-mode session) nil)
    (let ((line (romacs-agent--claude-next session)))
      (should (equal (gethash "mode" (gethash "request" line)) "plan"))
      (dolist (event (romacs-agent--decode-driver-record session 'in line)) (romacs-agent--raise session event)))
    (should (eq (romacs-agent--claude-next session) :ready))))

(ert-deftest romacs-agent-plan-the-mode-to-go-back-to ()
  (romacs-agent-plan-tests--with 'claude
    ;; Unknown at first: filled in when the harness says.
    (setf (romacs-agent-permission-mode session) nil)
    (romacs-agent-set-plan session t)
    (should-not (plist-get (romacs-agent-options session) :plan-from))
    (romacs-agent--raise session '(:type session :permission-mode "acceptEdits"))
    (should (equal (plist-get (romacs-agent-options session) :plan-from) "acceptEdits")))
  (romacs-agent-plan-tests--with 'claude
    ;; Gone into plan mode of its own: the session follows, its mode before kept.
    (romacs-agent--raise session '(:type mode :permission-mode "plan"))
    (should (plist-get (romacs-agent-options session) :plan))
    (should (equal (plist-get (romacs-agent-options session) :plan-from) "bypassPermissions"))
    ;; Never plan itself as the mode to go back to.
    (romacs-agent-set-plan session nil)
    (should (equal (gethash "mode" (gethash "request" (car written))) "bypassPermissions"))))

(ert-deftest romacs-agent-plan-a-replay-keeps-the-options ()
  ;; A run once in plan mode, replayed: the options (the manifest's last
  ;; word) stay as they are, and nothing is written.
  (romacs-agent-plan-tests--with 'claude
    (setf (romacs-agent-caught-up session) nil)
    (romacs-agent--raise session '(:type mode :permission-mode "plan"))
    (romacs-agent--raise session '(:type mode :permission-mode "bypassPermissions"))
    (should-not (plist-get (romacs-agent-options session) :plan))
    (should-not written)))

(ert-deftest romacs-agent-plan-a-new-run-is-put-in-plan-mode ()
  ;; The last run's mode is not the new one's: reconciled once it is ready.
  (romacs-agent-plan-tests--with 'claude
    (setf (romacs-agent-options session) '(:plan t :plan-from "bypassPermissions")
          (romacs-agent-permission-mode session) "plan")
    (romacs-agent--raise session '(:type run :seq 30))
    (should-not (romacs-agent-permission-mode session))
    (romacs-agent--raise session '(:type handshake :state (:initialized t)))
    (should (equal (gethash "mode" (gethash "request" (romacs-agent--claude-next session))) "plan"))))

(ert-deftest romacs-agent-plan-a-refused-switch-falls-back ()
  (romacs-agent-plan-tests--with 'claude
    (setf (romacs-agent-driver-state session) (list :initialized t :mode-asked "bypassPermissions"))
    (let ((events (romacs-agent--decode-driver-record
                   session 'out (romacs-mcp--object "type" "control_response"
                                               "response" (romacs-mcp--object "subtype" "error" "request_id" "romacs-mode-4"
                                                                              "error" "not allowed")))))
      (should (eq (plist-get (car events) :type) 'error))
      (dolist (event events) (romacs-agent--raise session event)))
    (should (equal (gethash "mode" (gethash "request" (romacs-agent--claude-next session))) "default")))
  ;; Refused into plan mode: the session is not in it.
  (romacs-agent-plan-tests--with 'claude
    (setf (romacs-agent-options session) '(:plan t :plan-from "bypassPermissions")
          (romacs-agent-driver-state session) (list :initialized t :mode-asked "plan"))
    (dolist (event (romacs-agent--decode-driver-record
                    session 'out (romacs-mcp--object "type" "control_response"
                                                "response" (romacs-mcp--object "subtype" "error" "request_id" "romacs-mode-5"
                                                                               "error" "no"))))
      (romacs-agent--raise session event))
    (should-not (plist-get (romacs-agent-options session) :plan))
    (should (eq (romacs-agent--claude-next session) :ready))))

(ert-deftest romacs-agent-plan-tool-calls-in-plan-mode-go-through-the-policy ()
  ;; Plan mode is the harness's own: Romacs answers its tool calls as it
  ;; answers any, under its policy; a presented plan stays the user's.
  (romacs-agent-plan-tests--with 'claude
    (let ((romacs-agent-approval-policy 'allow))
      (setf (romacs-agent-options session) '(:plan t))
      (setf (romacs-agent-driver-state session) (plist-put (romacs-agent-driver-state session) :approval 'allow))
      (puthash "e1" t (romacs-agent-approvals session))
      (romacs-agent--raise session '(:type approval :request-id "e1" :tool "Edit"))
      (should (equal answered (list (list "e1" t nil 'policy))))
      (puthash "p1" t (romacs-agent-approvals session))
      (romacs-agent--raise session '(:type approval :request-id "p1" :tool "ExitPlanMode" :plan t :user t))
      (should (equal (length answered) 1))
      (should (member "p1" (romacs-agent-asks session))))))

(ert-deftest romacs-agent-plan-tool-calls-out-of-plan-mode-are-allowed-by-romacs ()
  (romacs-agent-plan-tests--with 'claude
    (let ((romacs-agent-approval-policy 'allow))
      (setf (romacs-agent-driver-state session) (plist-put (romacs-agent-driver-state session) :approval 'allow))
      (puthash "e2" t (romacs-agent-approvals session))
      (romacs-agent--raise session '(:type approval :request-id "e2" :tool "Edit"))
      ;; Allowed, and said to be Romacs's answer.
      (should (equal answered (list (list "e2" t nil 'policy)))))))

(ert-deftest romacs-agent-plan-a-plan-met-on-catching-up-waits-on-the-user ()
  (romacs-agent-plan-tests--with 'claude
    (let ((romacs-agent-approval-policy 'allow))
      (setf (romacs-agent-caught-up session) nil)
      (puthash "x9" t (romacs-agent-approvals session))
      (romacs-agent--raise session '(:type approval :request-id "x9" :tool "ExitPlanMode" :plan t :user t))
      (setf (romacs-agent-caught-up session) t)
      (romacs-agent--allow-tool-calls session)
      (should-not answered)
      (should (member "x9" (romacs-agent-asks session))))))

(ert-deftest romacs-agent-plan-claude-s-plan-is-asked ()
  (romacs-agent-plan-tests--with 'claude
    (let ((events (romacs-agent--decode-driver-record
                   session 'out (romacs-mcp--object
                            "type" "control_request" "request_id" "x1"
                            "request" (romacs-mcp--object "subtype" "can_use_tool" "tool_name" "ExitPlanMode"
                                                          "input" (romacs-mcp--object "plan" "1. Do it."))))))
      (should (equal (car events) '(:type plan :text "1. Do it.")))
      (dolist (event events) (romacs-agent--raise session event))
      ;; Shown to the user, who answers it: never answered for them.
      (should-not answered)
      (should (eq (romacs-agent-state session) 'waiting-approval)))))

(ert-deftest romacs-agent-plan-codex-says-its-mode-each-turn ()
  (romacs-agent-plan-tests--with 'codex
    (setf (romacs-agent-model session) "gpt-6.1-sol" (romacs-agent-harness-session session) "th")
    (let ((mode (lambda () (gethash "collaborationMode" (gethash "params" (romacs-agent--codex-turn session 1 []))))))
      ;; A Codex not told of the experimental API (started before) refuses
      ;; the turn that says it: none said.
      (should-not (funcall mode))
      (dolist (event (romacs-agent--decode-driver-record
                      session 'in (romacs-mcp--object "method" "initialize" "id" 0
                                                  "params" (romacs-mcp--object "capabilities" (romacs-mcp--object "experimentalApi" t)))))
        (romacs-agent--raise session event))
      (should (equal (gethash "mode" (funcall mode)) "default"))
      (should (equal (gethash "model" (gethash "settings" (funcall mode))) "gpt-6.1-sol"))
      (romacs-agent-set-plan session t)
      ;; Nothing to write live: the next turn carries it.
      (should-not written)
      (should (equal (gethash "mode" (funcall mode)) "plan")))))

(ert-deftest romacs-agent-plan-claude-proceeds-out-of-plan-mode ()
  ;; Its presented plan allowed: Claude Code back in the mode it had before
  ;; plan mode, as its own client sets it, so the next tool call is no
  ;; plan mode's to block.
  (romacs-agent-plan-tests--with 'claude
    (romacs-agent-set-plan session t)
    (setq written nil)
    (let ((request (make-hash-table :test #'equal)))
      (puthash "tool_name" "ExitPlanMode" request)
      (puthash "p1" request (romacs-agent-approvals session)))
    (let (given)
      (cl-letf (((symbol-function 'romacs-agent-respond) (symbol-function 'romacs-agent-plan-tests--respond))
                ((symbol-function 'romacs-agent--claude-respond)
                 (lambda (_s _id allow &rest _) (setq given allow) (romacs-mcp--object "type" "control_response"))))
        ;; Asked for the session, a plan is still allowed once.
        (romacs-agent-respond session "p1" '(:always t) nil 'user))
      (should (eq given t)))
    (should-not (plist-get (romacs-agent-options session) :plan))
    (should (cl-some (lambda (line) (let ((request (gethash "request" line)))
                                      (and (hash-table-p request)
                                           (equal (gethash "mode" request) "bypassPermissions"))))
                     written))
    ;; Another request allowed is no plan: plan mode stays as it is.
    (romacs-agent-set-plan session t)
    (puthash "e1" (make-hash-table :test #'equal) (romacs-agent-approvals session))
    (cl-letf (((symbol-function 'romacs-agent-respond) (symbol-function 'romacs-agent-plan-tests--respond))
              ((symbol-function 'romacs-agent--claude-respond) (lambda (&rest _) (romacs-mcp--object "type" "control_response"))))
      (romacs-agent-respond session "e1" t nil 'user))
    (should (plist-get (romacs-agent-options session) :plan))))

(ert-deftest romacs-agent-plan-codex-proceeds-out-of-plan-mode ()
  ;; Codex's plan is no request: its event says it is proceeded with by
  ;; leaving plan mode, and the next turn says the default mode.
  (romacs-agent-plan-tests--with 'codex
    (setf (romacs-agent-model session) "gpt-6.1-sol" (romacs-agent-harness-session session) "th"
          (romacs-agent-driver-state session) (list :experimental t))
    (romacs-agent-set-plan session t)
    (should (plist-get (car (romacs-agent--codex-item
                              session (romacs-mcp--object "type" "plan" "id" "p1" "text" "1. do it") t))
                       :proceed))
    (with-temp-buffer
      (romacs-agent-log-mode)
      (setq romacs-agent-log--session session
            romacs-agent-log--end (point-min-marker) romacs-agent-log--input (point-min-marker))
      (set-marker-insertion-type romacs-agent-log--end t)
      (romacs-agent-log--separator t)
      (cl-letf (((symbol-function 'romacs-agent-log--loaded) (lambda (_) session)))
        (cl-flet ((offer (seq text)
                    ;; The session's own event, then the chat's line of it.
                    (let ((event (list :type 'plan :text text :proceed t :seq seq))
                          (romacs-agent-event-functions nil))
                      (romacs-agent--raise session event)
                      (romacs-agent-log-draw session event))))
          ;; A replayed plan the session no longer offers takes no y.
          (let ((romacs-agent-log--replaying t))
            (romacs-agent-log-draw session '(:type plan :text "0. old" :proceed t :seq 1)))
          (should-not (text-property-not-all (point-min) (point-max) 'romacs-agent-log-proceed nil))
          (should-error (romacs-agent-log-proceed) :type 'user-error)
          (should (plist-get (romacs-agent-options session) :plan))
          (offer 2 "1. do it")
          (goto-char (text-property-not-all (point-min) (point-max) 'romacs-agent-log-proceed nil))
          (call-interactively (lookup-key (get-text-property (point) 'keymap) "y"))
          (should-not (romacs-agent-log--proceed-offered))
          ;; Its row offers it no more: its keys are the transcript's again.
          (should-not (get-text-property (point) 'romacs-agent-log-proceed))
          (should-not (eq (get-text-property (point) 'keymap) romacs-agent-log-plan-map))
          ;; The plan's own text whole.
          (should (string-match-p "1\\. do it\n" (buffer-substring-no-properties (point-min) romacs-agent-log--end)))
          ;; A plan offered at rest: the separator says so, and C-c C-y
          ;; from anywhere proceeds, as it allows a request.
          (romacs-agent-set-plan session t)
          (setf (romacs-agent-state session) 'idle)
          (offer 3 "2. again")
          (should (string-match-p "plan ready" (cdr (romacs-agent-log--doing session))))
          (goto-char (point-max))
          (call-interactively (keymap-lookup romacs-agent-log-mode-map "C-c C-y"))
          (should-not (romacs-agent-log--proceed-offered))
          (should-not (plist-get (romacs-agent-options session) :plan))
          (should (equal (romacs-agent-log--doing session) '(idle)))
          ;; A rollback takes an offered plan back; narrowed, the chat still
          ;; reads what it offers.
          (romacs-agent-set-plan session t)
          (offer 4 "3. once more")
          (save-restriction
            (narrow-to-region (point-min) (1+ (point-min)))
            (should (romacs-agent-log--proceed-offered)))
          (should (= (romacs-agent-log--waiting-count) 1))
          ;; Its header's mark is the board's: it asks the user.
          (should (eq (plist-get (romacs-agent-log--header-inputs session) :state) 'question))
          ;; A failed turn says it failed, the offer or not.
          (setf (romacs-agent-failed session) t)
          (should (equal (cdr (romacs-agent-log--doing session)) "failed"))
          (setf (romacs-agent-failed session) nil)
          (let ((romacs-agent-event-functions nil))
            (romacs-agent--raise session '(:type rolled-back :to 1 :turns 1 :prompt "x" :seq 5)))
          (should (= (romacs-agent-log--waiting-count) 0))
          ;; Narrowed, C-c C-y proceeds and the separator says so.
          (romacs-agent-set-plan session t)
          (offer 6 "4. last")
          ;; Only the plan offered now takes y: the rows before it, the transcript's keys.
          (should (equal (let ((at (point-min)) (seqs nil))
                           (while (setq at (text-property-not-all at (point-max) 'romacs-agent-log-proceed nil))
                             (push (get-text-property at 'romacs-agent-log-proceed) seqs)
                             (setq at (next-single-property-change at 'romacs-agent-log-proceed nil (point-max))))
                           seqs)
                         '(6)))
          (save-restriction
            (narrow-to-region (point-min) (1+ (point-min)))
            (call-interactively (keymap-lookup romacs-agent-log-mode-map "C-c C-y")))
          (should-not (romacs-agent-log--proceed-offered))
          (should-not (string-match-p "plan ready" (buffer-substring-no-properties romacs-agent-log--end (point-max))))
          (should (equal (romacs-agent-log--doing session) '(idle)))
          (romacs-agent-set-plan session nil))))
    (should (equal (gethash "mode" (gethash "collaborationMode" (gethash "params" (romacs-agent--codex-turn session 1 []))))
                   "default"))))

(provide 'romacs-agent-plan-tests)
;;; romacs-agent-plan-tests.el ends here
