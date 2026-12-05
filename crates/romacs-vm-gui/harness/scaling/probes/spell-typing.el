;;; spell-typing.el --- scaling probe  -*- lexical-binding: t -*-

;; Words typed in the middle of a buffer `flyspell-mode' checks, each
;; step a word and a space, each followed by a frame that lands the last
;; check and sends what the window shows unchecked: what a step costs
;; follows the edit and the window, never the buffer's size, so N lines
;; add nothing.  Most words are misspelled against the probe's dictionary,
;; so the shown text is full of marks.  A line is some sixty bytes: a
;; step that read the buffer would grow by more than the slope allows.
;; Each step waits for the word it typed to be marked: the check ran.
(scaling-probe spell-typing :gui t :n 2000 :k 10 :steps 20 :slope 10
  :setup (let* ((dir (make-temp-file "scaling-spell" t))
                (aff (expand-file-name "tt.aff" dir)))
           (with-temp-file aff (insert "SET UTF-8\n"))
           (with-temp-file (expand-file-name "tt.dic" dir)
             (insert "4\nline\nof\nsome\nprose\n"))
           (setq-default ispell-hunspell-dict-paths-alist (list (list "tt" aff))
                         ispell-dictionary "tt"
                         ispell-personal-dictionary (expand-file-name "personal" dir))
           (with-current-buffer (switch-to-buffer (scaling--lines-buffer "scaling-spell" n))
             (text-mode)
             (flyspell-mode 1)
             (unless (romacs-spell-languages) (error "Spell checking is off"))
             (goto-char (/ (point-max) 2))
             (recenter)
             (current-buffer)))
  :ready (with-current-buffer "scaling-spell"
           (romacs-spell-errors (- (point) 5) (1- (point))))
  :body (with-current-buffer it
          (dolist (c (append "typo " nil))
            (let ((last-command-event c) (this-command 'self-insert-command))
              (call-interactively #'self-insert-command)
              (run-hooks 'post-command-hook)))))
