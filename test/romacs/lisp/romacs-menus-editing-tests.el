;;; romacs-menus-editing-tests.el --- Tests for curated editing menus  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Code:

(require 'cl-lib)
(require 'ert)
(require 'eglot)
(require 'flymake)
(require 'romacs-mode-menu)
(require 'markdown-mode)
(require 'markdown-ts-mode)
(require 'sh-script)
(require 'treesit)

(defun romacs-menus-editing-tests--open (mode)
  "Enter MODE and return the map opened by the mode menu."
  (funcall mode)
  (let (opened)
    (cl-letf (((symbol-function 'keymap-popup)
               (lambda (map) (setq opened map))))
      (call-interactively
       (keymap-lookup romacs-mode-menu-mode-map "C-c ?")))
    (should (keymapp opened))
    opened))

(defun romacs-menus-editing-tests--render (map)
  "Return the rendered popup body for MAP."
  (let* ((rows (keymap-popup--resolve-descriptions
                (keymap-popup--collect-descriptions map) map))
         (columns (keymap-popup--rows-to-columns rows nil)))
    (dolist (group (apply #'append rows))
      (dolist (entry (plist-get group :entries))
        (should (commandp (plist-get entry :command)))))
    (string-join (apply #'append (apply #'append columns)) "\n")))

(ert-deftest romacs-menus-editing-opens-and-renders-registered-menus ()
  (cl-letf (((symbol-function 'treesit-ensure-installed) #'ignore))
    (dolist (spec '((org-mode romacs-menus-org-map "Structure & Outline"
                             "TODO & Schedule" "Links & Attach" "Blocks & Tables" "Clock & Export")
                    (prog-mode romacs-menus-prog-map "Navigate & Xref" "Edit & Format" "Build")
                    (emacs-lisp-mode romacs-menus-elisp-map "Eval" "Navigate & Docs"
                                    "Debug & Test" "Reindent sexp")
                    (markdown-mode romacs-menus-markdown-map "Structure & Headings"
                                   "Links & Images" "Formatting & Lists" "Blocks & Preview")
                    (markdown-ts-mode romacs-menus-markdown-map "Next heading" "Edit code block")
                    (text-mode romacs-menus-text-map "Format & Fill" "Paragraphs & Movement"
                               "Spelling & Case")
                    (sh-mode romacs-menus-sh-map "Structure & Constructs" "Execute & Check"
                             "Show indent rules" "Navigate")
                    (bash-ts-mode romacs-menus-sh-map "Structure & Constructs" "Execute & Check"
                                  "Indent region" "Navigate")))
      (with-temp-buffer
        (pcase-let* ((`(,mode ,target . ,labels) spec)
                     (map (romacs-menus-editing-tests--open mode))
                     (text (romacs-menus-editing-tests--render map)))
          (should (eq map (romacs-mode-menu--target-keymap target)))
          (should (equal "C-g" (keymap-popup--meta map 'exit-key)))
          (dolist (label labels)
            (should (string-search label text))))))))

(ert-deftest romacs-menus-editing-markdown-resolves-through-text-registration ()
  (with-temp-buffer
    (let ((map (romacs-menus-editing-tests--open #'romacs-markdown-mode)))
      (should (eq map romacs-menus-markdown-map)))))

(defun romacs-menus-editing-tests--prefix (title)
  "Return text of the rendered C-c pages and check TITLE."
  (let ((pages (romacs-mode-menu--prefix-pages (kbd "C-c") 24 100)))
    (should (equal (car pages) title))
    (string-join (apply #'append (cdr pages)) "\n")))

(ert-deftest romacs-menus-editing-org-derives-prefix-and-shows-table-field ()
  (with-temp-buffer
    (let* ((map (romacs-menus-editing-tests--open #'org-mode))
           (prefix (romacs-menus-editing-tests--prefix "Org")))
      (should (eq map (current-local-map)))
      (should (equal (romacs-mode-menu--prefix-keymap "C-c") (cons map "C-c")))
      (should (string-match-p "C-t +Change TODO state" prefix))
      (should (string-match-p "C-l +Insert link" prefix))
      (should-not (string-search "Cycle visibility" prefix))
      (should-not (string-search "Show table field"
                                 (romacs-menus-editing-tests--render map)))
      (insert "| name | value |\n")
      (goto-char (+ (point-min) 3))
      (should (string-search "Show table field"
                             (romacs-menus-editing-tests--render map)))
      (should (eq (keymap-lookup map "C-c ?") #'org-table-field-info)))))

(ert-deftest romacs-menus-editing-markdown-and-shell-prefixes-use-live-keys ()
  (dolist (spec '((markdown-mode "Markdown" "C-l" "Insert link" romacs-markdown-insert-link)
                  (sh-mode "Shell script" "C-f" "Insert for loop" sh-for)))
    (with-temp-buffer
      (pcase-let ((`(,mode ,title ,key ,label ,command) spec))
        (romacs-menus-editing-tests--open mode)
        (should (eq (key-binding (kbd (concat "C-c " key))) command))
        (should (string-match-p (concat (regexp-quote key) " +" label)
                                (romacs-menus-editing-tests--prefix title)))))))

(ert-deftest romacs-menus-editing-prog-conditions-follow-buffer-state ()
  (with-temp-buffer
    (let ((map (romacs-menus-editing-tests--open #'prog-mode)))
      (dolist (spec '((nil nil) (t nil) (nil t) (t t)))
        (setq-local flymake-mode (car spec)
                    eglot--managed-mode (cadr spec))
        (let ((text (romacs-menus-editing-tests--render map)))
          (dolist (label '("Diagnostics" "Next error" "Previous error" "Show diagnostics"))
            (should (eq (not (null (string-search label text))) flymake-mode)))
          (dolist (label '("LSP" "Rename symbol" "Code actions" "Format buffer" "Show documentation"))
            (should (eq (not (null (string-search label text))) eglot--managed-mode)))
          (should (eq (keymap-lookup map "n") (and flymake-mode #'flymake-goto-next-error)))
          (should (eq (keymap-lookup map "R") (and eglot--managed-mode #'eglot-rename))))))))

(provide 'romacs-menus-editing-tests)
;;; romacs-menus-editing-tests.el ends here
