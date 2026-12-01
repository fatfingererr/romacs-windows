;;; search-set.el --- scaling probe  -*- lexical-binding: t -*-

;; Finding N matches and narrowing them by a term reads each once.
(scaling-probe search-set :n 4000
  :setup (with-current-buffer (generate-new-buffer " *scaling-search-set*")
           (require 'romacs-search-set)
           (dotimes (i n) (insert (format "line %d foo\n" i)))
           (setq isearch-string "foo" isearch-regexp nil isearch-regexp-function nil isearch-case-fold-search t)
           (current-buffer))
  :body (with-current-buffer it
          (let ((set (romacs-search-set-make (romacs-search-query nil) (/ (point-max) 2))))
            (romacs-search-set-scan (romacs-search-set-narrow set "line")))))
