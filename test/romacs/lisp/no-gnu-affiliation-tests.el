;;; no-gnu-affiliation-tests.el --- Romacs reports bugs and presents itself as Romacs  -*- lexical-binding: t -*-

;; Romacs is not a GNU or FSF project (LISP-NO-GNU-BUG-ADDRESS): its bug
;; commands do not mail GNU's list, its help keys do not advertise GNU or
;; FSF manuals, and its About screen names Romacs.

(require 'ert)
(require 'emacsbug)

(ert-deftest no-gnu-affiliation-bug-report-says-where ()
  "With no bug address, the bug commands name the Romacs home and mail nothing."
  (let ((report-emacs-bug-address ""))
    (dolist (call (list (lambda () (report-emacs-bug "topic"))
                        (lambda () (submit-emacs-patch "subject" "file"))))
      (let ((err (should-error (funcall call) :type 'user-error)))
        (should (string-search romacs-project-url (cadr err)))))))

(ert-deftest no-gnu-affiliation-help-keys ()
  "C-h g and C-h RET are unbound; `describe-gnu-project' names the Romacs home."
  (should-not (keymap-lookup help-map "g"))
  (should-not (keymap-lookup help-map "RET"))
  (should (string-search romacs-project-url (describe-gnu-project))))

(ert-deftest no-gnu-affiliation-about-text ()
  "The About and startup texts neither link gnu.org's GNU pages nor mention the FSF."
  (let ((text (format "%S" (list fancy-startup-text fancy-about-text))))
    (should-not (string-search "thegnuproject" text))
    (should-not (string-search "FSF" text))
    (should (string-search romacs-project-url text))))

;;; no-gnu-affiliation-tests.el ends here
