;;; line-move-hidden-tests.el --- Logical line motion over hidden text -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; `line-move' by logical lines lands where pinned GNU's
;; `line-move-to-column' does: `move-to-column' skips hidden text, then
;; point steps back before hidden text that ends at it, or on past it
;; when that shows a later column.  Each expected position is pinned
;; GNU's.

(require 'ert)

(defmacro line-move-hidden-tests--at (text from &rest bindings)
  "Point after one logical `line-move' down from FROM in TEXT.
BINDINGS are extra `let' bindings around the move."
  `(with-temp-buffer
     ,text
     (goto-char ,from)
     (let ((line-move-visual nil)
           (last-command 'line-move-hidden-tests)
           ,@bindings)
       (condition-case nil (line-move 1) (error nil))
       (point))))

(defun line-move-hidden-tests--folded ()
  "Insert two headings, each with a hidden body, the last at the end."
  (insert "* H1" (propertize "\nbody1\nbody2" 'invisible t)
          "\n* H2" (propertize "\nbody3" 'invisible t)))

(ert-deftest line-move-hidden-tests-steps-back-before-hidden-text ()
  (should (= 9 (line-move-hidden-tests--at
                (insert "abcde\nxy" (propertize "HIDDEN" 'invisible t) "zzz\n") 3)))
  (should (= 9 (line-move-hidden-tests--at
                (progn (setq-local buffer-invisibility-spec '((e . t)))
                       (insert "abcde\nxy" (propertize "HIDDEN" 'invisible 'e) "zzz\n"))
                5))))

(ert-deftest line-move-hidden-tests-goes-past-hidden-text-to-the-column ()
  (should (= 15 (line-move-hidden-tests--at
                 (insert "abcdefgh\nab" (propertize "HH" 'invisible t) "cdefgh\n") 4))))

(ert-deftest line-move-hidden-tests-column-zero-is-the-line-start ()
  (should (= 5 (line-move-hidden-tests--at
                (insert "abc\n" (propertize "HID" 'invisible t) "xyz\n") 1))))

(ert-deftest line-move-hidden-tests-counting-hidden-text ()
  (should (= 15 (line-move-hidden-tests--at
                 (insert "abcde\nxy" (propertize "HIDDEN" 'invisible t) "zzz\n") 3
                 (line-move-ignore-invisible nil)))))

(ert-deftest line-move-hidden-tests-folded-headings ()
  (should (= 23 (line-move-hidden-tests--at (line-move-hidden-tests--folded) 5
                                            (track-eol t))))
  (should (= 23 (line-move-hidden-tests--at (line-move-hidden-tests--folded) 1
                                            (temporary-goal-column 50)
                                            (last-command 'next-line))))
  (should (= 20 (line-move-hidden-tests--at (line-move-hidden-tests--folded) 3)))
  (should (= 28 (line-move-hidden-tests--at (line-move-hidden-tests--folded) 20))))

;;; line-move-hidden-tests.el ends here
