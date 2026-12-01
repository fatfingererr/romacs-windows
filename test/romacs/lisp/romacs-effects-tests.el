;;; romacs-effects-tests.el --- An animation slot's options  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; lisp/ui/romacs-effects.el's slots, as `romacs-effects--defslot' makes
;; them from `romacs-effects--slot-options'.  The renderer side, with a
;; window system: crates/romacs-vm-gui/tests/effects.rs.

(require 'ert)
(require 'romacs-effects)

(defconst romacs-effects-tests--slots
  '()
  "Each slot's options, in order, and their defaults: what the forty
written-out options of the slots were before the table.")

(defun romacs-effects-tests--expansion (call)
  "CALL's options as (PROPERTY DEFAULT), its slot's name dropped."
  (let ((prefix (format "romacs-%s-" (nth 1 call))))
    (mapcar (lambda (option) (list (intern (string-remove-prefix prefix (symbol-name (nth 1 option))))
                                   (nth 2 option)))
            (cdr (macroexpand-1 call)))))

(ert-deftest romacs-effects-each-slot-keeps-its-options-and-defaults ()
  (dolist (slot romacs-effects-tests--slots)
    (let ((name (car slot)))
      (should (equal (mapcar (lambda (option) (symbol-value (intern (format "romacs-%s-%s" name (car option)))))
                             (cdr slot))
                     (mapcar (lambda (option) (eval (nth 1 option) t)) (cdr slot)))))))

(ert-deftest romacs-effects-an-option-takes-its-override ()
  (let ((options (romacs-effects-tests--expansion
                  '(romacs-effects--defslot probe "a probe moving" "it jumps" :kind 'easing))))
    (should (equal (assq 'kind options) '(kind 'easing)))
    (should (equal (assq 'duration options) '(duration 0.15)))
    (should (equal (mapcar #'car options)
                   '(enabled kind duration easing bezier-x1 bezier-y1 bezier-x2 bezier-y2 damping-ratio stiffness)))))

(ert-deftest romacs-effects-an-option-s-docstring-is-written-from-its-slot ()
  (let ((option (cadr (macroexpand-1 '(romacs-effects--defslot probe "a probe moving" "it jumps")))))
    (should (eq (nth 1 option) 'romacs-probe-enabled))
    (should (equal (nth 3 option) "Whether a probe moving is animated.
When nil, it jumps happens immediately.

Turning every window-animation slot off also stops the compositor from keeping
the previous frame in a texture, which it must do to animate from it — see
`romacs-window-animations-off' for the cheaper way to say that."))
    (should (equal (last option 2) '(:group 'romacs-window-animation)))))

;;; romacs-effects-tests.el ends here
