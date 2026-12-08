;;; display-long-line-append.el --- scaling probe  -*- lexical-binding: t -*-

;; Text streamed onto the end of one long word-wrapped line, the window on
;; its last rows: each step appends 20 characters there, as a streamed
;; reply does.  The layout engine keeps the line's rows, wraps again from
;; the last row or two and finds the window's and point's rows by
;; searching the kept rows.  A new version of the line is still read,
;; hashed and copied once, a few instructions a byte, and its character
;; set is taken a byte at a time for plain ASCII (0.17 from 1,000 to
;; 8,000 words, from 0.36 before, when that set walked each character
;; and row questions walked the line's rows from its first).
(scaling-probe display-long-line-append :gui t :n 1000 :k 8 :steps 20 :budget 0.4
  :setup (let ((buffer (scaling--wrapped-line n t)))
           (goto-char (1- (point-max)))
           buffer)
  :body (with-current-buffer it
          (goto-char (1- (point-max)))
          (insert "streamed words more ")))
