;;; mode-line-bar-segments.el --- scaling probe  -*- lexical-binding: t -*-

;; A pane header's marks and paint (VM2-PANE-HEADER): N pill segments,
;; each with its own pill colour and text colour, laid out after each edit.
(scaling-probe mode-line-bar-segments :gui t :n 40 :steps 20
  :setup (progn
           (require 'romacs-pane-header)
           (romacs-pane-header-mode 1)
           (let ((extra nil))
             (dotimes (i n)
               (let ((face (intern (format "bar-probe-face-%d" i)))
                     (var (intern (format "bar-probe-val-%d" i))))
                 (make-face face)
                 (set-face-attribute face nil :background (format "#%02x3040" (% (* 5 i) 256))
                                     :foreground (format "#e0%02xa0" (% (* 3 i) 256)))
                 (set var " * ")
                 (push `(,(intern (format "bar-probe-%d" i)) :var ,var :pill ,face :pill-text ,face) extra)))
             (setopt romacs-pane-header-segments (append romacs-pane-header-segments extra)))
           (switch-to-buffer (scaling--lines-buffer "scaling-bar" 50)))
  :body (with-current-buffer it (insert "x")))
