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
  "Help keys for GNU's pages and documents are unbound; the help commands
that say where Romacs lives name its home."
  (dolist (key '("g" "RET" "C-t" "C-p" "C-d"))
    (should-not (keymap-lookup help-map key)))
  (should (string-search romacs-project-url (describe-gnu-project)))
  (should (string-search romacs-project-url (report-emacs-bug-where))))

(ert-deftest no-gnu-affiliation-org-html-creator ()
  "Org's HTML creator credit names Romacs and keeps Org mode's."
  (require 'ox-html)
  (let ((creator (eval (car (get 'org-html-creator-string 'standard-value)) t)))
    (should (string-search romacs-project-url creator))
    (should (string-search "Org</a> mode" creator))
    (should-not (string-search "gnu.org" creator))))

(ert-deftest no-gnu-affiliation-about-text ()
  "The About and startup texts neither link gnu.org's GNU pages nor mention the FSF."
  (let ((text (format "%S" (list fancy-startup-text fancy-about-text))))
    (should-not (string-search "thegnuproject" text))
    (should-not (string-search "FSF" text))
    (should (string-search romacs-project-url text))))

;;; no-gnu-affiliation-tests.el ends here
