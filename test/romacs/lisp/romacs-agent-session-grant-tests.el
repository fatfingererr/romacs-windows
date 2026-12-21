;;; romacs-agent-session-grant-tests.el --- A session-wide yes to a tool that can change the editor -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)
(require 'romacs-agent-log)

(defmacro romacs-agent-session-grant-tests--with (tool &rest body)
  "BODY in a chat whose oldest pending request asks for TOOL: `asked'
holds what its user was asked, `allowed' how the request was allowed,
and `answer' is how the user answers."
  (declare (indent 1))
  `(let ((asked nil) (allowed nil))
     (cl-letf (((symbol-function 'romacs-agent-log--ask-here) (lambda () "r1"))
               ((symbol-function 'romacs-agent-log--act)
                (lambda (function &rest args)
                  (pcase function
                    ('romacs-agent-log-source-approvals (let ((h (make-hash-table :test #'equal))) (puthash "r1" t h) h))
                    ('romacs-agent-log-source-request-event (list :type 'approval :request-id "r1" :tool ,tool))
                    ('romacs-agent-log-source-respond (setq allowed (cadr args))))))
               ((symbol-function 'yes-or-no-p) (lambda (prompt) (push prompt asked) (eq answer 'yes))))
       (with-temp-buffer ,@body))))

(ert-deftest romacs-agent-session-grant-asks-before-handing-over-the-editor ()
  ;; A tool of this editor's that can change it: allowed for the session
  ;; only once its user says yes; allowed once, nothing more is asked.  So
  ;; is one this editor has not loaded, and one named as Antigravity does.
  (dolist (tool '("mcp__romacs__romacs_send_keys" "mcp__romacs__romacs_file_write" "mcp__romacs__romacs_task_answer"
                  "mcp__romacs__no_such_tool_here" "romacs:romacs_send_keys" "romacs:term_run"))
    (let ((answer 'no))
      (romacs-agent-session-grant-tests--with tool
        (should-error (romacs-agent-log--allow-ask t) :type 'user-error)
        (should (string-match-p "change this editor" (car asked)))
        (should-not allowed)))
    (let ((answer 'yes))
      (romacs-agent-session-grant-tests--with tool
        (romacs-agent-log--allow-ask t)
        (should (equal allowed '(:always t)))))
    (let ((answer 'no))
      (romacs-agent-session-grant-tests--with tool
        (romacs-agent-log--allow-ask nil)
        (should-not asked)
        (should (eq allowed t))))))

(ert-deftest romacs-agent-session-grant-asks-nothing-more-of-the-rest ()
  ;; A read-only tool of this editor's, and the harness's own tools: as before.
  (dolist (tool '("mcp__romacs__romacs_buffer_read" "Bash" "Edit"))
    (let ((answer 'no))
      (romacs-agent-session-grant-tests--with tool
        (romacs-agent-log--allow-ask t)
        (should-not asked)
        (should (equal allowed '(:always t)))))))

(provide 'romacs-agent-session-grant-tests)
;;; romacs-agent-session-grant-tests.el ends here
