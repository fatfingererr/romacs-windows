;;; search-rows.el --- scaling probe  -*- lexical-binding: t -*-

;; A search's floater (romacs-search-floater.el) over a set of N matches:
;; the current match is found by bisection and the rows drawn are the few
;; shown, so a key in the floater costs nothing more for each match.  Held
;; by its slope, instructions per match: the bisection's, and the rounding
;; of two counts (measured 2026-11-29: 1.2).  A list made of the matches
;; would cost over 300 a match.
;; Batch has no mode line, whose `%l' numbers the rows, so it is stood in for.
(defvar scaling--search nil "The probe's session.")

(scaling-probe search-rows :n 4000 :slope 10
  :setup (progn (require 'romacs-search)
                (require 'romacs-search-floater)
                (let ((buffer (generate-new-buffer " *scaling-search*")))
                  (switch-to-buffer buffer)
                  (dotimes (i n) (insert (format "line %d foo\n" i)))
                  (goto-char (/ (point-max) 2))
                  (setq isearch-string "foo" isearch-regexp nil isearch-regexp-function nil
                        isearch-success t isearch-case-fold-search t isearch-invisible 'open)
                  (re-search-forward "foo")
                  (setq isearch-other-end (match-beginning 0))
                  (let ((set (romacs-search-set-make (romacs-search-query) isearch-other-end)))
                    (romacs-search-set-scan set)
                    (setq scaling--search (make-romacs-search-session :buffer buffer :window (selected-window) :set set
                                                                      :here (copy-marker isearch-other-end))
                          romacs-search--session scaling--search))
                  buffer))
  :body (with-current-buffer it
          (cl-letf (((symbol-function 'format-mode-line) (lambda (&rest _) "1")))
            (romacs-search-floater--scroll scaling--search)
            (romacs-search-floater-rows scaling--search 80)
            (romacs-search-floater--count scaling--search))))

;; Finding N matches and narrowing them by a term reads each once.
(scaling-probe search-set :n 4000
  :setup (with-current-buffer (generate-new-buffer " *scaling-search-set*")
           (require 'romacs-search-set)
           (dotimes (i n) (insert (format "line %d foo\n" i)))
           (setq isearch-string "foo" isearch-regexp nil isearch-regexp-function nil isearch-case-fold-search t)
           (current-buffer))
  :body (with-current-buffer it
          (let ((set (romacs-search-set-make (romacs-search-query) (/ (point-max) 2))))
            (romacs-search-set-scan (romacs-search-set-narrow set "line")))))
