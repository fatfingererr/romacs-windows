;;; romacs-key-hint-tests.el --- Key hints from the buffer's own bindings  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; `romacs-key-hints' names commands; their keys come from the buffer.

;;; Code:

(require 'ert)
(require 'keymap-popup)
(require 'romacs-key-hint)

(defun romacs-key-hint-tests-open () "Open." (interactive))
(defun romacs-key-hint-tests-search () "Search." (interactive))
(defun romacs-key-hint-tests-saved () "A saved search." (interactive))
(defun romacs-key-hint-tests-unbound () "Bound nowhere." (interactive))

(defmacro romacs-key-hint-tests--in (map &rest body)
  "Run BODY in a temporary buffer whose local map is MAP."
  (declare (indent 1) (debug t))
  `(with-temp-buffer
     (use-local-map ,map)
     ,@body))

(defun romacs-key-hint-tests--map ()
  "A mode-like map: `s' searches, `RET' opens."
  (let ((map (make-sparse-keymap)))
    (keymap-set map "s" #'romacs-key-hint-tests-search)
    (keymap-set map "RET" #'romacs-key-hint-tests-open)
    map))

(ert-deftest romacs-key-hints-show-the-buffers-keys-in-help-key-binding ()
  (romacs-key-hint-tests--in (romacs-key-hint-tests--map)
    (let ((line (romacs-key-hints '((romacs-key-hint-tests-search . "search")
                                    (romacs-key-hint-tests-open . "open"))
                                  'shadow)))
      (should (equal (substring-no-properties line) "s search · RET open"))
      (should (eq (get-text-property 0 'face line) 'help-key-binding))
      (should (eq (get-text-property 2 'face line) 'shadow)))))

(ert-deftest romacs-key-hints-never-show-a-shadowed-key ()
  (let ((local (make-sparse-keymap)))
    (set-keymap-parent local (romacs-key-hint-tests--map))
    (keymap-set local "s" #'romacs-key-hint-tests-saved)
    (romacs-key-hint-tests--in local
      (should (equal (substring-no-properties
                      (romacs-key-hints '((romacs-key-hint-tests-search . "search")
                                          (romacs-key-hint-tests-saved . "saved"))))
                     "s saved")))))

(ert-deftest romacs-key-hints-follow-a-buffer-local-override ()
  (let ((mode (romacs-key-hint-tests--map))
        (local (make-sparse-keymap)))
    (set-keymap-parent local mode)
    (keymap-set local "/" #'romacs-key-hint-tests-search)
    (keymap-set local "s" #'romacs-key-hint-tests-saved)
    (romacs-key-hint-tests--in mode
      (should (equal (substring-no-properties (romacs-key-hints '((romacs-key-hint-tests-search . "search"))))
                     "s search")))
    (romacs-key-hint-tests--in local
      (should (equal (substring-no-properties (romacs-key-hints '((romacs-key-hint-tests-search . "search"))))
                     "/ search")))))

(ert-deftest romacs-key-hints-accept-list-advertised-binding ()
  (let ((map (make-sparse-keymap)))
    (keymap-set map "a" #'romacs-key-hint-tests-search)
    (keymap-set map "b" #'romacs-key-hint-tests-search)
    (let ((prev (get 'romacs-key-hint-tests-search :advertised-binding)))
      (unwind-protect
          (progn
            (put 'romacs-key-hint-tests-search :advertised-binding (list [?z] [?b]))
            (romacs-key-hint-tests--in map
              (should (equal (substring-no-properties
                              (romacs-key-hints '((romacs-key-hint-tests-search . "search"))))
                             "b search"))))
        (put 'romacs-key-hint-tests-search :advertised-binding prev)))))

(ert-deftest romacs-key-hints-drop-an-unbound-command ()
  (romacs-key-hint-tests--in (romacs-key-hint-tests--map)
    (should (equal (substring-no-properties
                    (romacs-key-hints '(romacs-key-hint-tests-unbound
                                        (romacs-key-hint-tests-open . "open"))))
                   "RET open"))))

(ert-deftest romacs-key-hints-see-a-rebinding-after-the-first-line ()
  (let ((map (romacs-key-hint-tests--map)))
    (romacs-key-hint-tests--in map
      (should (equal (substring-no-properties (romacs-key-hints '((romacs-key-hint-tests-search . "search"))))
                     "s search"))
      (keymap-set map "s" nil)
      (keymap-set map "f" #'romacs-key-hint-tests-search)
      (should (equal (substring-no-properties (romacs-key-hints '((romacs-key-hint-tests-search . "search"))))
                     "f search")))))

(ert-deftest romacs-key-hints-keep-whole-hints-within-max-cols ()
  (romacs-key-hint-tests--in (romacs-key-hint-tests--map)
    (should (equal (substring-no-properties
                    (romacs-key-hints '((romacs-key-hint-tests-search . "search")
                                        (romacs-key-hint-tests-open . "open"))
                                      nil 12))
                   "s search"))))

(ert-deftest romacs-key-hints-after-fit-whole-hints-in-the-window ()
  (romacs-key-hint-tests--in (romacs-key-hint-tests--map)
    (cl-letf (((symbol-function 'window-width) (lambda (&rest _) 14)))
      (should (equal (substring-no-properties
                      (romacs-key-hints-after " " '((romacs-key-hint-tests-search . "search")
                                                    (romacs-key-hint-tests-open . "open"))))
                     " s search")))))

(ert-deftest romacs-key-hints-ignore-a-transient-map ()
  (romacs-key-hint-tests--in (romacs-key-hint-tests--map)
    (let ((overriding-terminal-local-map (make-sparse-keymap)))
      (keymap-set overriding-terminal-local-map "s" #'ignore)
      (should (equal (substring-no-properties (romacs-key-hints '((romacs-key-hint-tests-search . "search"))))
                     "s search")))))

(defvar-keymap romacs-key-hint-tests-mode-map
  :doc "A minor mode's map over the buffer's."
  "s" #'romacs-key-hint-tests-saved)

(define-minor-mode romacs-key-hint-tests-mode
  "A minor mode whose map takes `s'.")

(ert-deftest romacs-key-hints-follow-a-minor-mode ()
  (romacs-key-hint-tests--in (romacs-key-hint-tests--map)
    (let ((hints '((romacs-key-hint-tests-search . "search") (romacs-key-hint-tests-saved . "saved"))))
      (should (equal (substring-no-properties (romacs-key-hints hints)) "s search"))
      (romacs-key-hint-tests-mode 1)
      (should (equal (substring-no-properties (romacs-key-hints hints)) "s saved"))
      (romacs-key-hint-tests-mode -1)
      (should (equal (substring-no-properties (romacs-key-hints hints)) "s search")))))

(keymap-popup-define romacs-key-hint-tests-popup-map
  "Test"
  "s" ("New search" romacs-key-hint-tests-search)
  "g" ("Refresh" romacs-key-hint-tests-open))

(ert-deftest romacs-key-hints-label-from-the-popup-description ()
  (romacs-key-hint-tests--in romacs-key-hint-tests-popup-map
    (should (equal (substring-no-properties
                    (romacs-key-hints '(romacs-key-hint-tests-search romacs-key-hint-tests-open)))
                   "s new search · g refresh"))))

(keymap-popup-define romacs-key-hint-tests-child-map
  "Child"
  :parent romacs-key-hint-tests-popup-map
  "o" ("Open" romacs-key-hint-tests-open))

(ert-deftest romacs-key-hints-label-from-a-parent-description ()
  (romacs-key-hint-tests--in romacs-key-hint-tests-child-map
    (should (equal (substring-no-properties (romacs-key-hints '(romacs-key-hint-tests-search)))
                   "s new search"))))

(ert-deftest romacs-key-hint-resolves-a-sentence-in-the-buffer ()
  (let ((local (make-sparse-keymap)))
    (set-keymap-parent local (romacs-key-hint-tests--map))
    (keymap-set local "s" #'romacs-key-hint-tests-saved)
    (keymap-set local "/" #'romacs-key-hint-tests-search)
    (romacs-key-hint-tests--in local
      (should (equal (substring-no-properties (romacs-key-hint "\\[romacs-key-hint-tests-search] searches"))
                     "/ searches")))))

(ert-deftest romacs-key-hint-names-function-keys-as-keyboards-do ()
  (should (equal (romacs-key-hint-description [backtab]) "S-TAB"))
  (should (equal (romacs-key-hint-description (kbd "C-c <backtab>")) "C-c S-TAB"))
  (should (equal (romacs-key-hint-description (kbd "TAB")) "TAB"))
  (let ((local (make-sparse-keymap)))
    (set-keymap-parent local (romacs-key-hint-tests--map))
    (keymap-set local "<backtab>" #'romacs-key-hint-tests-saved)
    (romacs-key-hint-tests--in local
      (should (equal (substring-no-properties (romacs-key-hints '((romacs-key-hint-tests-saved . "back"))))
                     "S-TAB back")))))

;;; romacs-key-hint-tests.el ends here
