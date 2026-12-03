;;; romacs-browser-pointer.el --- The mouse on a page in its buffer  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; A browser buffer's mouse buttons and wheel go to its page, in every
;; key state, at the place of the page under the pointer: a press, a
;; release, a click counted twice or three times, a drag (the page gets
;; the press where it began, a move to where it ended with the button
;; held, and the release), and a wheel turn.
;;
;; Romacs reports no pointer motion, only buttons and the wheel, so the
;; page sees no hover, and a drag's moves come at its end: one Lisp call
;; per button edge or wheel turn, none per motion.

;;; Code:

(require 'romacs-browser-view)

(declare-function romacs-browser--mouse "prims/browser.rs" (id action x y mods))
(declare-function romacs-browser--page "romacs-browser-mode" ())

(defcustom romacs-browser-wheel-pixels 100
  "CSS pixels a page scrolls for each line a wheel turn scrolls."
  :type 'natnum
  :group 'romacs-browser)

(defun romacs-browser--css-xy (position)
  "POSITION's place on its window's page, (X . Y) in CSS pixels.
Over the surface glyph (`posn-image' names it) that is its place in the
object, as it is: surface-local logical pixels, which are the page's
CSS pixels at any scale.  Elsewhere (a frame with no display shows the
object as text, from the text area's top left) it is its place in the
text area, in that frame's units, made device pixels and then CSS ones."
  (if (eq (car-safe (posn-image position)) 'surface)
      (posn-object-x-y position)
    (let* ((window (posn-window position))
           (xy (posn-x-y position))
           (pixels (romacs-browser--pixels window))
           (scale (romacs-browser--scale window)))
      (cons (round (/ (* (car xy) (car pixels)) scale)) (round (/ (* (cdr xy) (cdr pixels)) scale))))))

(defun romacs-browser--pointer (event action position &optional on)
  "Do ACTION at POSITION to the page of the window of ON (POSITION when
nil), with EVENT's modifiers.  A position on no window does nothing."
  (let ((window (posn-window (or on position))))
    (when (windowp window)
      (with-current-buffer (window-buffer window)
        (let ((xy (romacs-browser--css-xy position))
              (mods (seq-filter (lambda (m) (memq m '(shift control meta))) (event-modifiers event))))
          (romacs-browser--mouse (romacs-browser--page) action (car xy) (cdr xy) mods))))))

(defun romacs-browser--button (event)
  "EVENT's mouse button number: 1 for `mouse-1'."
  (string-to-number (substring (symbol-name (event-basic-type event)) (length "mouse-"))))

(defun romacs-browser-mouse-down (event)
  "Press EVENT's button on the page where it went down, the pointer moved
there first; a press in another window showing the buffer selects it."
  (interactive "e" romacs-browser-mode)
  (let ((window (posn-window (event-start event))))
    (when (and (windowp window) (not (eq window (selected-window))))
      (select-window window)
      (romacs-browser--sync-views)))
  (romacs-browser--pointer event 'move (event-start event))
  (romacs-browser--pointer event (list 'down (romacs-browser--button event) (event-click-count event))
                           (event-start event)))

(defun romacs-browser-mouse-up (event)
  "Release EVENT's button where it came up, on the page it went down on;
after a drag, the pointer moves there first with the button held."
  (interactive "e" romacs-browser-mode)
  (when (memq 'drag (event-modifiers event))
    (romacs-browser--pointer event 'move (event-end event) (event-start event)))
  (romacs-browser--pointer event (list 'up (romacs-browser--button event) (event-click-count event))
                           (event-end event) (event-start event)))

(defun romacs-browser-mouse-wheel (event)
  "Turn the page's wheel where the pointer is, as EVENT turns it:
`romacs-browser-wheel-pixels' for each line it scrolls."
  (interactive "e" romacs-browser-mode)
  (let* ((pixels (* romacs-browser-wheel-pixels (or (nth 3 event) 1)))
         (delta (pcase (event-basic-type event)
                  ('wheel-up (list 0 pixels)) ('wheel-down (list 0 (- pixels)))
                  ('wheel-left (list pixels 0)) ('wheel-right (list (- pixels) 0)))))
    (when delta
      (romacs-browser--pointer event (cons 'wheel delta) (event-start event)))))

(defun romacs-browser-bind-pointer (map)
  "Bind MAP's mouse buttons 1 to 3 (once, twice or three times, plain or
with Shift) and wheel to the page's pointer commands; MAP."
  (dolist (prefix '("" "S-"))
    (dolist (count '("" "double-" "triple-"))
      (dolist (button '("1" "2" "3"))
        (define-key map (vector (intern (concat prefix count "down-mouse-" button))) #'romacs-browser-mouse-down)
        (define-key map (vector (intern (concat prefix count "mouse-" button))) #'romacs-browser-mouse-up)
        (define-key map (vector (intern (concat prefix count "drag-mouse-" button))) #'romacs-browser-mouse-up)))
    (dolist (wheel '("wheel-up" "wheel-down" "wheel-left" "wheel-right"))
      (define-key map (vector (intern (concat prefix wheel))) #'romacs-browser-mouse-wheel)))
  map)

(provide 'romacs-browser-pointer)
;;; romacs-browser-pointer.el ends here
