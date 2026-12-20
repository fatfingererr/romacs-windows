;;; romacs-term-windows-tests.el --- Terminals' Lisp on Windows  -*- lexical-binding: t; coding: utf-8 -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; What `romacs-term-compat-tests.el' and `romacs-agent-term-tests.el' ask by
;; way of scripts for /bin/sh, as it is on Windows: the terminal helper takes a
;; program and its arguments from a file, and no shell reads them
;; (crates/romacs-vm-gui/src/terminal/helper_windows.rs).

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-term-compat)
(require 'romacs-term-keep)
(require 'romacs-agent-term)
(require 'romacs-remote-term)

(defmacro romacs-term-windows-tests--opening (said &rest body)
  "Run BODY, each terminal it opens told to SAID: (DIRECTORY . WORDS).
WORDS are what the file it was given holds, or its shell."
  (declare (indent 1))
  `(let ((,said nil) (before (buffer-list)))
     (cl-letf* ((open (lambda (shell directory &rest _)
                        (push (cons directory
                                    (if (file-exists-p shell)
                                        (let ((coding-system-for-read 'utf-8-unix))
                                          (with-temp-buffer (insert-file-contents shell)
                                                            (cl-assert (looking-at "#!romacs-term-command\n"))
                                                            (split-string (buffer-substring (match-end 0) (point-max)) "\0")))
                                      shell))
                              ,said)
                        1))
                ((symbol-function 'romacs--term-create) open)
                ((symbol-function 'romacs-select-buffer) #'switch-to-buffer)
                ((symbol-function 'romacs--term-running-p) (lambda (_id) t))
                ((symbol-function 'romacs--term-state) (lambda (_id) '(:running t)))
                ((symbol-function 'romacs--term-close) #'ignore))
       (unwind-protect (progn ,@body)
         (dolist (buffer (cl-set-difference (buffer-list) before))
           (with-current-buffer buffer (setq-local kill-buffer-query-functions nil))
           (kill-buffer buffer))))))

(ert-deftest romacs-term-windows-a-command-s-words-go-whole ()
  (skip-unless (eq system-type 'windows-nt))
  (let ((words '("two words" "a\"b" "" "c:\\end\\" "%PATH%" "$(x) & `y` | ^z > w" "漢字 é" "-i"))
        (default-directory "c:/"))
    (romacs-term-windows-tests--opening said
      (apply #'romacs-term-run-command "*words*" "cmd" words)
      (should (equal (cddar said) words))
      ;; The program by its whole name, found as any program is.
      (should (equal (downcase (cadar said)) (downcase (executable-find "cmd"))))
      (should (equal (caar said) "c:/"))
      (with-no-warnings (term "cmd /c \"echo hi\""))
      (should (equal (cddar said) '("/c" "echo hi"))))))

(ert-deftest romacs-term-windows-no-file-stays-behind ()
  (skip-unless (eq system-type 'windows-nt))
  (let* ((folder (make-temp-file "romacs-term-windows-" t))
         (temporary-file-directory (file-name-as-directory folder))
         (romacs-term-open-function nil))
    (unwind-protect
        (progn
          (romacs-term-windows-tests--opening said
            (romacs-term-run-command "*unrun*" "cmd" "x")
            (should (directory-files folder nil "romacs-term-cmd-")))
          (should-not (directory-files folder nil "romacs-term-cmd-")))
      (delete-directory folder t))))

(ert-deftest romacs-term-windows-there-is-no-keeper ()
  "A terminal opens with no keeper to ask, in a session that has a window."
  (skip-unless (eq system-type 'windows-nt))
  (should (equal (eval (car (get 'romacs-keeper-enabled 'standard-value)) t) nil))
  (let ((romacs-keeper-enabled (let ((noninteractive nil)) (eval (car (get 'romacs-keeper-enabled 'standard-value)) t))))
    (should-not (romacs-term--keeper))
    (should-not (romacs-term-adopt-orphans))
    (romacs-term-windows-tests--opening said
      (should (equal (romacs-term-keep-open "cmd" "c:/") 1))
      (should (equal said '(("c:/" . "cmd")))))))

(ert-deftest romacs-term-windows-an-agent-s-command-has-the-shell-s-switch ()
  (skip-unless (eq system-type 'windows-nt))
  (romacs-term-windows-tests--opening said
    (let ((romacs-term-shell nil))
      (romacs-agent-term--open (romacs-mcp--object "cwd" "c:/" "command" "dir /b | more"))
      (should (equal (cdar said) (list (expand-file-name (getenv "ComSpec")) "/c" "dir /b | more"))))
    (romacs-agent-term--open (romacs-mcp--object "cwd" "c:/" "shell" "powershell" "command" "Get-Date"))
    (should (equal (cddar said) '("-c" "Get-Date"))))
  (should (equal (mapcar #'romacs-agent-term--command-switch '("cmd" "CMD.EXE" "c:/Windows/System32/cmd.exe" "c:\\x\\cmd.exe" "notcmd.exe" "bash"))
                 '("/c" "/c" "/c" "/c" "-c" "-c"))))

(ert-deftest romacs-term-windows-ssh-shares-no-connection ()
  "Microsoft's ssh fails where it is asked to share one."
  (skip-unless (eq system-type 'windows-nt))
  (let ((cmd (romacs-remote-term--command nil "/ssh:box:/srv/" nil nil)))
    (should (member "ControlMaster=no" cmd))
    (should (member "ControlPath=none" cmd))
    (should-not (cl-some (lambda (word) (string-match-p "ControlMaster=auto\\|ControlPersist\\|/tmp" word)) cmd))))

(provide 'romacs-term-windows-tests)
;;; romacs-term-windows-tests.el ends here
