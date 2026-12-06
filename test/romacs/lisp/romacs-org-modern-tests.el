;;; romacs-org-modern-tests.el --- org-modern in every Org buffer  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; `romacs-org-modern-mode' turns the bundled `org-modern-mode' on in Org
;; buffers, loading nothing until one opens, and off again.

;;; Code:

(require 'ert)
(require 'romacs-org-modern)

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

(ert-deftest romacs-org-modern-mode-sets-the-hooks ()
  "The mode puts org-modern on Org's hooks, and takes it off again."
  (romacs-org-modern-tests--with-mode t
    (should (memq #'org-modern-mode (default-value 'org-mode-hook)))
    (should (memq #'org-modern-agenda (default-value 'org-agenda-finalize-hook))))
  (romacs-org-modern-tests--with-mode nil
    (should-not (memq #'org-modern-mode (default-value 'org-mode-hook)))
    (should-not (memq #'org-modern-agenda (default-value 'org-agenda-finalize-hook)))))

(ert-deftest romacs-org-modern-mode-styles-an-org-buffer ()
  "An Org buffer opened while the mode is on has `org-modern-mode', and
its fontification puts org-modern's display properties on the text."
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (should (bound-and-true-p org-modern-mode))
      (font-lock-ensure)
      (goto-char (point-min))
      (search-forward "[-]")
      (should (get-text-property (match-beginning 0) 'display))
      (goto-char (point-min))
      (search-forward "#+title")
      (should (eq (get-text-property (match-beginning 0) 'invisible) 'org-modern)))))

(ert-deftest romacs-org-modern-mode-off-leaves-org-plain ()
  "Off, a new Org buffer has no `org-modern-mode', and an open one loses it."
  (romacs-org-modern-tests--with-mode nil
    (romacs-org-modern-tests--in-org
      (should-not (bound-and-true-p org-modern-mode))
      (romacs-org-modern-mode 1)
      (should (bound-and-true-p org-modern-mode))
      (romacs-org-modern-mode -1)
      (should-not (bound-and-true-p org-modern-mode)))))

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
