;;; list-rows-show.el --- scaling probe  -*- lexical-binding: t -*-

(require 'scaling-list-rows
         (expand-file-name "../list-rows.el" (file-name-directory load-file-name)))

;; A list of a source of N rows shown (romacs-list-rows.el): its first page
;; alone is text, so a row past it costs nothing.  Held by its slope,
;; instructions a row of the source.
(scaling-probe list-rows-show :n 20000 :slope 2
  :setup (scaling--list-of-rows n)
  :body (with-current-buffer (car it)
          (romacs-list-rows-show (cdr it))))
