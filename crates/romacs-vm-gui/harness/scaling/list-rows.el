;;; list-rows.el --- shared setup of a list of a source's rows  -*- lexical-binding: t -*-

(defun scaling--list-of-rows (n)
  "A list buffer, and a source of N rows, nothing shown."
  (require 'romacs-list-rows)
  (let ((rows (make-vector n nil)) (buffer (generate-new-buffer " *scaling-rows*")))
    (dotimes (i n) (aset rows i (vector i (format "title %06d" i) "kind")))
    (with-current-buffer buffer
      (romacs-list-rows-mode)
      (setq-local romacs-list-rows-columns '(("Id" 0 8 :align right) ("Title" 1 fill :face bold) ("Kind" 2 8))))
    (cons buffer (romacs-rows-sequence rows))))

(provide 'scaling-list-rows)
