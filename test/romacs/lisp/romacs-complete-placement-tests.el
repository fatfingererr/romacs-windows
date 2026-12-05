;;; romacs-complete-placement-tests.el --- Where the panel goes -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'cl-lib)
(require 'romacs-complete)

(defconst romacs-complete-placement-tests--ch 20 "Line height.")
(defconst romacs-complete-placement-tests--mini 20 "Minibuffer window height.")
(defconst romacs-complete-placement-tests--border 8 "Layer border.")
(defconst romacs-complete-placement-tests--mode-line 900 "Mode line's top.")

(defun romacs-complete-placement-tests--place (position rows)
  "The panel's (TOP . BOTTOM) outer edges at POSITION with ROWS candidates,
on a 1600x1000 frame with 20-pixel lines and its mode line at 900."
  (let ((romacs-complete-position position)
        (romacs-complete-count 12)
        (romacs-complete--prompt-width nil)
        (border romacs-complete-placement-tests--border))
    (cl-letf (((symbol-function 'frame-parent) (lambda (&rest _) 'root))
              ((symbol-function 'frame-parameter)
               (lambda (_ name) (and (eq name 'child-frame-border-width) border)))
              ((symbol-function 'frame-char-height) (lambda (&rest _) romacs-complete-placement-tests--ch))
              ((symbol-function 'frame-char-width) (lambda (&rest _) 10))
              ((symbol-function 'minibuffer-window) (lambda (&rest _) 'mini))
              ((symbol-function 'window-pixel-height)
               (lambda (&rest _) romacs-complete-placement-tests--mini))
              ((symbol-function 'frame-text-width) (lambda (&rest _) 1600))
              ((symbol-function 'frame-native-width) (lambda (&rest _) 1600))
              ((symbol-function 'frame-text-height) (lambda (&rest _) 1000))
              ((symbol-function 'frame-internal-border-width) (lambda (&rest _) 0))
              ((symbol-function 'romacs-chrome-top) (lambda (&rest _) 0))
              ((symbol-function 'romacs-complete--mode-line-top)
               (lambda (&rest _) romacs-complete-placement-tests--mode-line))
              ((symbol-function 'romacs-complete--rows) (lambda () romacs-complete-count)))
      (pcase-let ((`(,_ ,top ,_ ,height) (romacs-complete--placement 'panel rows)))
        (cons top (+ top height (* 2 border)))))))

(ert-deftest romacs-complete-bottom-panel-sits-on-the-mode-line ()
  "At `bottom' a prompt-only panel is one line tall and ends a line above
the mode line, as one with four candidates does: the panel grows upward."
  (let ((none (romacs-complete-placement-tests--place 'bottom 0))
        (four (romacs-complete-placement-tests--place 'bottom 4))
        (edge (- romacs-complete-placement-tests--mode-line romacs-complete-placement-tests--ch)))
    (should (= (cdr none) edge))
    (should (= (cdr four) edge))
    (should (= (- (cdr none) (car none))
               (+ romacs-complete-placement-tests--mini (* 2 romacs-complete-placement-tests--border))))
    (should (= (- (car none) (car four)) (* 4 romacs-complete-placement-tests--ch)))))

(ert-deftest romacs-complete-top-and-center-panels-keep-their-input-still ()
  "At `top' and `center' the input stays where the tallest panel starts,
whatever the number of candidates."
  (dolist (position '(top center))
    (let ((none (romacs-complete-placement-tests--place position 0))
          (four (romacs-complete-placement-tests--place position 4)))
      (should (= (car none) (car four)))
      (should (= (- (cdr four) (cdr none)) (* 4 romacs-complete-placement-tests--ch)))))
  (should (= (car (romacs-complete-placement-tests--place 'center 0))
             (/ (- 1000 (+ (* 12 romacs-complete-placement-tests--ch) romacs-complete-placement-tests--mini
                           (* 2 romacs-complete-placement-tests--border)))
                2))))

(provide 'romacs-complete-placement-tests)
;;; romacs-complete-placement-tests.el ends here
