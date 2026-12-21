;;; romacs-agent-policy-default-tests.el --- What an editor answers before its user sets anything -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
(require 'ert)
(require 'romacs-agent)
(require 'romacs-init-load)

(ert-deftest romacs-agent-policy-default-asks ()
  ;; As it comes, as a start with -Q or a batch start has it: asked.
  (should (eq (eval (car (get 'romacs-agent-approval-policy 'standard-value)) t) 'ask))
  (should (eq (default-value 'romacs-agent-approval-policy) 'ask)))

(ert-deftest romacs-agent-policy-default-outlives-a-failed-init ()
  ;; An init file that stops before it sets the policy leaves it asking;
  ;; one that set `allow' first keeps what its user chose.
  (let* ((dir (make-temp-file "romacs-policy-init" t))
         (stops (expand-file-name "stops.el" dir))
         (chose (expand-file-name "chose.el" dir)))
    (unwind-protect
        (progn
          (with-temp-file stops (insert "(error \"init stops here\")\n(setq romacs-agent-approval-policy 'allow)\n"))
          (with-temp-file chose (insert "(setq romacs-agent-approval-policy 'allow)\n(error \"init stops here\")\n"))
          (let ((romacs-agent-approval-policy (eval (car (get 'romacs-agent-approval-policy 'standard-value)) t)))
            (should (romacs-init-load stops))
            (should (eq romacs-agent-approval-policy 'ask)))
          (let ((romacs-agent-approval-policy 'ask))
            (should (romacs-init-load chose))
            (should (eq romacs-agent-approval-policy 'allow))))
      (delete-directory dir t))))

(provide 'romacs-agent-policy-default-tests)
;;; romacs-agent-policy-default-tests.el ends here
