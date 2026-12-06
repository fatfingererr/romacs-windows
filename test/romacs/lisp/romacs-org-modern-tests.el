;;; romacs-org-modern-tests.el --- org-modern in every Org buffer  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; `romacs-org-modern-mode' turns the bundled `org-modern-mode' on in Org
;; buffers and styles agendas, and off again only where it turned it on.

;;; Code:

(require 'ert)
(require 'romacs-org-modern)
;; Org's hooks and agenda options are special variables the tests bind.
(require 'org)
(require 'org-agenda)
(require 'org-modern)

(defmacro romacs-org-modern-tests--with-mode (on &rest body)
  "Run BODY with `romacs-org-modern-mode' ON, restoring its state after."
  (declare (indent 1))
  `(let ((was romacs-org-modern-mode))
     (unwind-protect
         (progn (romacs-org-modern-mode (if ,on 1 -1)) ,@body)
       (romacs-org-modern-mode (if was 1 -1)))))

(defmacro romacs-org-modern-tests--in-org (&rest body)
  "Run BODY in a temporary Org buffer holding a small showcase."
  (declare (indent 0))
  `(with-temp-buffer
     (insert "#+title: Showcase\n* TODO [#A] Heading [1/2] :tag:\n"
             "- [X] done\n- [-] partial\n- [ ] open\n"
             "| a | b |\n|---+---|\n| 1 | 2 |\n"
             "#+begin_src emacs-lisp\n(+ 1 2)\n#+end_src\n"
             "<2026-12-08 Tue 09:30> [[https://orgmode.org][link]]\n")
     (org-mode)
     ,@body))

(defun romacs-org-modern-tests--styled-todo-p (text)
  "Whether the TODO keyword starting TEXT shows through org-modern's display."
  (save-excursion
    (goto-char (point-min))
    (and (search-forward text nil t)
         (get-text-property (match-beginning 0) 'display)
         t)))

(ert-deftest romacs-org-modern-mode-sets-its-own-hooks ()
  "The mode puts its own functions on Org's hooks, and takes them off again."
  (romacs-org-modern-tests--with-mode t
    (should (memq #'romacs-org-modern--maybe-enable (default-value 'org-mode-hook)))
    (should (memq #'romacs-org-modern--maybe-enable-agenda (default-value 'org-agenda-finalize-hook))))
  (romacs-org-modern-tests--with-mode nil
    (should-not (memq #'romacs-org-modern--maybe-enable (default-value 'org-mode-hook)))
    (should-not (memq #'romacs-org-modern--maybe-enable-agenda (default-value 'org-agenda-finalize-hook)))))

(ert-deftest romacs-org-modern-mode-styles-an-org-buffer ()
  "An Org buffer opened while the mode is on has `org-modern-mode', and
its fontification puts org-modern's display properties on the text."
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (should (bound-and-true-p org-modern-mode))
      (should romacs-org-modern--owned)
      (font-lock-ensure)
      (goto-char (point-min))
      (search-forward "[-]")
      (should (get-text-property (match-beginning 0) 'display))
      (goto-char (point-min))
      (search-forward "#+title")
      (should (eq (get-text-property (match-beginning 0) 'invisible) 'org-modern)))))

(ert-deftest romacs-org-modern-mode-off-leaves-org-plain ()
  "Off, a new Org buffer has no `org-modern-mode', and an open one it styled loses it."
  (romacs-org-modern-tests--with-mode nil
    (romacs-org-modern-tests--in-org
      (should-not (bound-and-true-p org-modern-mode))
      (romacs-org-modern-mode 1)
      (should (bound-and-true-p org-modern-mode))
      (romacs-org-modern-mode -1)
      (should-not (bound-and-true-p org-modern-mode)))))

(ert-deftest romacs-org-modern-mode-keeps-the-users-own-styling ()
  "A user's `org-mode-hook' entry and a buffer's own `org-modern-mode'
survive the mode turning on and off; only the buffer it styled is unstyled."
  (romacs-org-modern-tests--with-mode nil
    (let ((org-mode-hook nil)
          (manual (generate-new-buffer "romacs-org-modern-manual"))
          (owned (generate-new-buffer "romacs-org-modern-owned")))
      (unwind-protect
          (progn
            (with-current-buffer manual (org-mode) (org-modern-mode 1))
            (with-current-buffer owned (org-mode))
            (add-hook 'org-mode-hook #'org-modern-mode)
            (romacs-org-modern-mode 1)
            (should (buffer-local-value 'org-modern-mode owned))
            (should-not (buffer-local-value 'romacs-org-modern--owned manual))
            (romacs-org-modern-mode -1)
            (should (memq #'org-modern-mode org-mode-hook))
            (should (buffer-local-value 'org-modern-mode manual))
            (should-not (buffer-local-value 'org-modern-mode owned))
            (with-temp-buffer
              (org-mode)
              (should (bound-and-true-p org-modern-mode))
              (should-not romacs-org-modern--owned)))
        (kill-buffer manual)
        (kill-buffer owned)))))

(ert-deftest romacs-org-modern-styles-an-oversized-progress-cookie ()
  "A progress cookie wider than `org-modern-progress' fontifies, as a bar
as wide as the cookie, instead of signalling from `make-string'."
  (romacs-org-modern-tests--with-mode t
    (with-temp-buffer
      (insert "* TODO Tasks [12345/123456789012]\n")
      (org-mode)
      (font-lock-ensure)
      (goto-char (point-min))
      (search-forward "[12345/")
      (should (get-text-property (1+ (match-beginning 0)) 'display))
      (should (romacs-org-modern-tests--styled-todo-p "TODO Tasks")))))

(ert-deftest romacs-org-modern-mode-styles-and-unstyles-an-agenda ()
  "An agenda built while the mode is on is styled and owned; turning the
mode off leaves its redisplay hook and rebuilds it unstyled."
  (let* ((file (make-temp-file "romacs-org-modern" nil ".org" "* TODO [#A] Agenda task :tag:\n"))
         (org-agenda-files (list file))
         (org-agenda-buffer-name "*romacs-org-modern-agenda*")
         (org-agenda-sticky nil)
         (org-agenda-finalize-hook nil))
    (unwind-protect
        (romacs-org-modern-tests--with-mode t
          (org-todo-list)
          (with-current-buffer org-agenda-buffer-name
            (should romacs-org-modern--owned)
            (should (memq #'org-modern--pre-redisplay pre-redisplay-functions))
            (should (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))
            (romacs-org-modern-mode -1)
            (should-not romacs-org-modern--owned)
            (should-not (memq #'org-modern--pre-redisplay pre-redisplay-functions))
            (should-not (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))
            (romacs-org-modern-mode 1)
            (should romacs-org-modern--owned)
            (should (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))))
      (when (get-buffer org-agenda-buffer-name) (kill-buffer org-agenda-buffer-name))
      (when (find-buffer-visiting file) (kill-buffer (find-buffer-visiting file)))
      (delete-file file))))

(ert-deftest romacs-org-modern-loads-without-warnings ()
  "Loading org-modern and styling a buffer logs no warning and signals nothing."
  (let ((warnings (get-buffer "*Warnings*")))
    (when warnings (kill-buffer warnings)))
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (font-lock-ensure)
      (should (featurep 'org-modern))))
  (should-not (get-buffer "*Warnings*")))

(provide 'romacs-org-modern-tests)
;;; romacs-org-modern-tests.el ends here
