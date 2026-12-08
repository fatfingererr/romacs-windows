;;; mode-line-segments.el --- scaling probe  -*- lexical-binding: t -*-

(scaling-probe mode-line-segments :n 500
  ;; N user `:function' segments wired onto a shared hook and an individual hook.
  :setup (progn (require 'romacs-pane-header) (romacs-pane-header-mode 1) nil)
  :body (progn
          (let (extra)
            (dotimes (i n)
              (let ((own (intern (format "scaling-mode-line-hook-%d" i))))
                (set own nil)
                (push `(,(intern (format "scaling-%d" i)) :function ,(lambda () nil)
                        :on (scaling-mode-line-hook ,own))
                      extra)))
            (setopt romacs-pane-header-segments (append romacs-pane-header-segments extra)))
          (run-hooks 'scaling-mode-line-hook)
          (run-hooks 'after-change-major-mode-hook)))
