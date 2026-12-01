;;; kotlin-syntax.el --- shared Kotlin scaling setup  -*- lexical-binding: t -*-

(defun scaling--kotlin-syntax-at-tail (name prefix row n suffix)
  "Prepare NAME for an edit after N copies of ROW between PREFIX and SUFFIX."
  (require 'kotlin-ts-mode)
  (let ((buffer (get-buffer-create name)))
    (with-current-buffer buffer
      (erase-buffer)
      (insert prefix)
      (dotimes (_ n) (insert row))
      (insert suffix)
      (kotlin-ts-mode)
      (syntax-ppss (point-max))
      (goto-char (- (point-max) (length suffix))))
    buffer))

(provide 'scaling-kotlin-syntax)
