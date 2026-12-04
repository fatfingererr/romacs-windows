;;; romacs-mode-line-tests.el --- Status bar segment isolation  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; A user `:function' segment that signals on a hook (`after-revert-hook')
;; must never break the hook or `revert-buffer' (#207).

;;; Code:

(require 'ert)
(require 'romacs-mode-line)

(defvar romacs-mode-line-tests--computed 0
  "How many times the signalling segment was computed.")

(ert-deftest romacs-mode-line-a-failing-segment-leaves-its-hook-alone ()
  (let ((file (make-temp-file "romacs-mode-line" nil ".txt" "one\n"))
        (saved romacs-status-bar-segments)
        (was (bound-and-true-p romacs-mode-line-mode)))
    (unwind-protect
        (with-current-buffer (find-file-noselect file)
          (unwind-protect
              (progn
                (setq romacs-mode-line-tests--computed 0)
                (romacs-mode-line-mode 1)
                (setopt romacs-status-bar-segments
                        (append saved
                                `((test-signalling
                                   :function ,(lambda ()
                                                (setq romacs-mode-line-tests--computed (1+ romacs-mode-line-tests--computed))
                                                (error "Segment failure"))
                                   :on (after-revert-hook)))))
                (should-not romacs-status-bar--seg-test-signalling)
                (with-temp-file file (insert "two\n"))
                (let ((before romacs-mode-line-tests--computed))
                  (should-not (condition-case err (progn (revert-buffer t t) nil) (error err)))
                  (should (> romacs-mode-line-tests--computed before)))
                (should (equal (buffer-string) "two\n")))
            (set-buffer-modified-p nil)
            (kill-buffer)))
      (setopt romacs-status-bar-segments saved)
      (romacs-mode-line-mode (if was 1 -1))
      (delete-file file))))

;;; romacs-mode-line-tests.el ends here
