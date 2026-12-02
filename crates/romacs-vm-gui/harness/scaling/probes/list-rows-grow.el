;;; list-rows-grow.el --- scaling probe  -*- lexical-binding: t -*-

(require 'scaling-list-rows
         (expand-file-name "../list-rows.el" (file-name-directory load-file-name)))

;; A list of a source of N rows grown to every row (`romacs-list-rows-grow'):
;; linear.
(scaling-probe list-rows-grow :n 5000
  :setup (let ((list (scaling--list-of-rows n)))
           (with-current-buffer (car list) (romacs-list-rows-show (cdr list)))
           list)
  :body (with-current-buffer (car it) (romacs-list-rows-grow)))
