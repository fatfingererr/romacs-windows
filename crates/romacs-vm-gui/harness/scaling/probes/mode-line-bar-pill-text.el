;;; mode-line-bar-pill-text.el --- scaling probe  -*- lexical-binding: t -*-

;; N pills on one pill face, each a different character in its own text colour.
(scaling-probe mode-line-bar-pill-text :gui t :n 12 :steps 20
  :setup (progn
           (require 'romacs-pane-header)
           (romacs-pane-header-mode 1)
           (let ((extra '(right-align)))
             (dotimes (i n)
               (let ((face (intern (format "bar-text-face-%d" i)))
                     (var (intern (format "bar-text-val-%d" i))))
                 (make-face face)
                 (set-face-attribute face nil :foreground (format "#e0%02x%02x" (% (* 7 i) 256) (% (* 11 i) 256)))
                 (set var (format " %c " (+ ?α i)))
                 (push `(,(intern (format "bar-text-%d" i)) :var ,var :pill romacs-pane-header-tab :pill-text ,face) extra)))
             (setopt romacs-pane-header-segments (nreverse extra)))
           (switch-to-buffer (scaling--lines-buffer "scaling-bar-text" 50)))
  :body (with-current-buffer it (insert "x")))
