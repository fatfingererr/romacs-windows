;;; search-letter.el --- scaling probe  -*- lexical-binding: t -*-

;; A letter reads no more of the text's properties the more there are: what
;; is hidden is asked of each match in its slice.  Thirty letters, held by their
;; slope, instructions per run of properties: zero, and the rounding of two
;; counts (measured 2026-11-29: under 10 either way).  Asking the whole text as each key
;; is typed cost over 150,000.
(scaling-probe search-letter :n 4000 :slope 50
  :setup (with-current-buffer (generate-new-buffer " *scaling-search-letter*")
           (require 'romacs-search)
           (switch-to-buffer (current-buffer))
           (dotimes (i n) (insert "foo " (propertize "token" 'face 'bold) "\n"))
           (goto-char 4)
           (setq isearch-string "foo" isearch-regexp nil isearch-regexp-function nil
                 isearch-success t isearch-error nil isearch-case-fold-search t isearch-invisible 'open
                 isearch-other-end 1
                 romacs-search--session (make-romacs-search-session :buffer (current-buffer) :window (selected-window)))
           (current-buffer))
  :body (with-current-buffer it
          (dotimes (_ 30)
            (romacs-search--forget romacs-search--session)
            (romacs-search--update))))
