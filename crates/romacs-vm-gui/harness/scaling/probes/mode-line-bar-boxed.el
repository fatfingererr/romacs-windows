;;; mode-line-bar-boxed.el --- scaling probe  -*- lexical-binding: t -*-

;; N pills with a boxed mode-line face and an end marker that must survive layout.
(scaling-probe mode-line-bar-boxed :gui t :n 6 :steps 20
  :setup (progn
           (require 'romacs-pane-header)
           (romacs-pane-header-mode 1)
           (set-face-attribute 'mode-line nil :box '(:line-width 1 :color "#808080"))
           (let ((extra (list "bar-end")))
             (dotimes (i n)
               (let ((face (intern (format "bar-boxed-face-%d" i)))
                     (var (intern (format "bar-boxed-val-%d" i))))
                 (make-face face)
                 (set-face-attribute face nil :background (format "#%02x3040" (% (* 5 i) 256))
                                     :foreground (format "#e0%02xa0" (% (* 3 i) 256)))
                 (set var " * ")
                 (push `(,(intern (format "bar-boxed-%d" i)) :var ,var :pill ,face :pill-text ,face) extra)))
             (setopt romacs-pane-header-segments (append romacs-pane-header-segments extra)))
           (let ((buffer (scaling--lines-buffer "scaling-bar-boxed" 50)))
             (switch-to-buffer buffer)
             buffer))
  :body (progn
          (with-current-buffer it (insert "x"))
          (when (= i 19)
            (let ((shown (romacs--pane-header-text)))
              (unless (string-search "bar-end" shown)
                (scaling--mark (list :scaling "unfit" :shown shown))
                (kill-emacs 3))))))
