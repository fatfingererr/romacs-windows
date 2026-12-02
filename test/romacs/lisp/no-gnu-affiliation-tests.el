;;; no-gnu-affiliation-tests.el --- Romacs reports bugs and presents itself as Romacs  -*- lexical-binding: t -*-

;; Romacs is not a GNU or FSF project (LISP-NO-GNU-BUG-ADDRESS): its bug
;; commands do not mail GNU's list, its help keys do not advertise GNU or
;; FSF manuals, its version names Romacs, and its one startup screen is the
;; *Romacs* landing.

(require 'ert)
(require 'emacsbug)
(require 'cl-lib)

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

(ert-deftest no-gnu-affiliation-version-string ()
  "`emacs-version' names the Romacs release and the Emacs version it runs."
  (should (string-match-p "\\`[0-9]+\\.[0-9]+\\.[0-9]+" (romacs-version)))
  (should (string-prefix-p (format "Romacs %s (Emacs %s compatible, "
                                   (romacs-version) emacs-version)
                           (emacs-version)))
  (should-not (string-search "GNU" (emacs-version))))

(ert-deftest no-gnu-affiliation-startup-screens ()
  "GNU's splash and About screens, their commands, keymap and help key are
gone; the echo area says nothing at startup."
  (dolist (name '(about-emacs display-about-screen display-splash-screen
                              display-startup-screen exit-splash-screen
                              fancy-startup-screen))
    (should-not (fboundp name)))
  (should-not (boundp 'splash-screen-keymap))
  (should-not (keymap-lookup help-map "C-a"))
  (should-not (startup-echo-area-message)))

(ert-deftest no-gnu-affiliation-landing-show ()
  "`romacs-landing-show' shows the *Romacs* startup screen, beside the
selected window when CONCISE."
  (require 'romacs-landing)
  (dolist (concise '(nil t))
    (let (shown)
      (cl-letf (((symbol-function 'romacs-gui-loadup-startup-buffer) #'identity)
                ((symbol-function 'romacs-gui-loadup-startup-screen)
                 (lambda (buffer concise) (setq shown (list buffer concise)))))
        (romacs-landing-show concise))
      (should (equal shown (list "*Romacs*" concise))))))

(ert-deftest no-gnu-affiliation-landing-tutorial ()
  "`t' on the landing opens the tutorial."
  (require 'romacs-landing)
  (should (eq (keymap-lookup romacs-landing-map "t") #'help-with-tutorial)))

;;; no-gnu-affiliation-tests.el ends here
