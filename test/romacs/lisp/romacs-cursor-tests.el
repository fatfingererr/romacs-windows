;;; romacs-cursor-tests.el --- The cursor's shape by what a buffer is for  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; `romacs-cursor-shape-mode' gives a buffer its cursor when its major
;; mode changes, and leaves alone one a mode chose itself.

;;; Code:

(require 'ert)
(require 'romacs-cursor)

(define-derived-mode romacs-cursor-tests-hidden-mode special-mode "Hidden"
  "A mode that draws no cursor."
  (setq-local cursor-type nil))

(defmacro romacs-cursor-tests--with-shaping (&rest body)
  "Run BODY with `romacs-cursor-shape-mode' on and the default cursor t."
  (declare (indent 0))
  `(let ((was romacs-cursor-shape-mode))
     (unwind-protect
         (let ((cursor-type t))
           (romacs-cursor-shape-mode 1)
           ,@body)
       (romacs-cursor-shape-mode (if was 1 -1)))))

(ert-deftest romacs-cursor-shape-gives-a-buffer-the-edit-cursor ()
  "A buffer whose mode chose no cursor gets `romacs-cursor-edit-type'."
  (romacs-cursor-tests--with-shaping
    (with-temp-buffer
      (fundamental-mode)
      (should (equal cursor-type romacs-cursor-edit-type)))))

(ert-deftest romacs-cursor-shape-keeps-a-mode-s-hidden-cursor ()
  "A mode that sets `cursor-type' to nil keeps it nil: the shape is
given only where nothing else chose one."
  (romacs-cursor-tests--with-shaping
    (with-temp-buffer
      (romacs-cursor-tests-hidden-mode)
      (should-not cursor-type)
      (read-only-mode 1)
      (should-not cursor-type))))

(provide 'romacs-cursor-tests)

;;; romacs-cursor-tests.el ends here
