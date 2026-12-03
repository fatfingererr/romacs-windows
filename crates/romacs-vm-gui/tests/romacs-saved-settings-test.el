;;; romacs-saved-settings-test.el --- Nothing writes settings to a file -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; lisp/session/romacs-saved-settings.el, cus-edit.el and novice.el in a
;; `--loadup' session (gnu_completion.rs `romacs_saved_settings_lisp_tests_pass').  The journey through
;; a real session: harness/options_live.py.

(require 'cus-edit)
(require 'novice)

(defconst romacs-saved-settings-test--init ";; hand written\n(setq fill-column 72)\n")

(defun romacs-saved-settings-test--text (file)
  "FILE's text, or nil if it does not exist."
  (when (file-exists-p file)
    (with-temp-buffer (insert-file-contents file) (buffer-string))))

(defmacro romacs-saved-settings-test--with (spec &rest body)
  "Run BODY in a fresh directory with an init, bound as SPEC's (DIR INIT DEFAULT).
Saved buffers go with it; `custom-file' starts nil."
  (declare (indent 1))
  (let ((dir (nth 0 spec)) (init (nth 1 spec)) (default (nth 2 spec)))
    `(let* ((,dir (file-name-as-directory (make-temp-file "romacs-saved-settings" t)))
            (,init (expand-file-name "init.el" ,dir))
            (,default (expand-file-name "custom.el" ,dir))
            (user-emacs-directory ,dir)
            (user-init-file ,init)
            (custom-file nil)
            (init-file-had-error nil))
       (write-region romacs-saved-settings-test--init nil ,init nil 'silent)
       (unwind-protect (progn ,@body)
         (dolist (buffer (buffer-list))
           (when (string-prefix-p ,dir (or (buffer-file-name buffer) ""))
             (with-current-buffer buffer (set-buffer-modified-p nil))
             (kill-buffer buffer)))
         (delete-directory ,dir t)))))

(romacs-deftest romacs-saved-settings-saving-writes-no-file ()
  ;; Each route GNU saves from: the value holds, and no file changes.
  (romacs-saved-settings-test--with (dir init default)
    (let ((custom-file default))
      (customize-save-variable 'kill-ring-max 123)
      (customize-push-and-save 'safe-local-variable-values '((romacs-saved-settings-test . 1)))
      (custom-save-all)
      (customize-save-customized)
      (disable-command 'forward-word)
      (romacs-should (eql kill-ring-max 123))
      (romacs-should (get 'kill-ring-max 'saved-value))
      (romacs-should (member '(romacs-saved-settings-test . 1) safe-local-variable-values))
      (romacs-should (eq (get 'forward-word 'disabled) t))
      (enable-command 'forward-word)
      (romacs-should-not (get 'forward-word 'disabled))
      (romacs-should (equal (romacs-saved-settings-test--text init) romacs-saved-settings-test--init))
      (romacs-should-not (file-exists-p default))
      (romacs-should-not (file-exists-p (expand-file-name ".emacs" dir))))))

(romacs-deftest romacs-saved-settings-start-does-not-run-the-init-through-a-link ()
  (romacs-saved-settings-test--with (dir init default)
    (defvar romacs-saved-settings-test--runs 0)
    (setq romacs-saved-settings-test--runs 0)
    (write-region "(setq romacs-saved-settings-test--runs (1+ romacs-saved-settings-test--runs))\n" nil init nil 'silent)
    (make-symbolic-link init default)
    (romacs-saved-settings-start)
    (romacs-should (= romacs-saved-settings-test--runs 0))))

(romacs-deftest romacs-saved-settings-an-invalid-command-is-refused-without-a-file ()
  (romacs-saved-settings-test--with (dir init default)
    (let ((user-init-file nil))
      (romacs-should-error (disable-command 'romacs-saved-settings-no-such))
      (romacs-should-not (get 'romacs-saved-settings-no-such 'disabled)))))

(romacs-deftest romacs-saved-settings-start-loads-the-default-and-keeps-a-choice ()
  (romacs-saved-settings-test--with (dir init default)
    (write-region "(setq romacs-saved-settings-test--loaded 'default)\n" nil default nil 'silent)
    (defvar romacs-saved-settings-test--loaded nil)
    (romacs-saved-settings-start)
    (romacs-should (equal custom-file default))
    (romacs-should (eq romacs-saved-settings-test--loaded 'default))
    (let ((custom-file (expand-file-name "mine.el" dir)))
      (write-region "(setq romacs-saved-settings-test--loaded 'mine)\n" nil custom-file nil 'silent)
      (romacs-saved-settings-start)
      (romacs-should (eq romacs-saved-settings-test--loaded 'mine)))))

(romacs-deftest romacs-saved-settings-a-broken-file-does-not-stop-the-session ()
  (romacs-saved-settings-test--with (dir init default)
    (write-region "(error \"broken settings\")\n" nil default nil 'silent)
    (romacs-saved-settings-start)
    (romacs-should (equal custom-file default))))
;;; romacs-saved-settings-test.el ends here
