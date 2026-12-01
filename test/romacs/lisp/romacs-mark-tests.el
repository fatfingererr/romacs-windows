;;; romacs-mark-tests.el --- Reusable animated Romacs R mark -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'romacs-mark)

(ert-deftest romacs-mark-light-curve-breath-glint-and-pulse ()
  ;; Calm idle breathing stays bounded in [0, 0.35] outside the glint window.
  (let ((mid-idle (romacs-mark-intensity 2.5 0.0 nil)))
    (should (>= mid-idle 0.0))
    (should (<= mid-idle 0.35)))
  ;; Specular glint peaks cleanly around half of `romacs-mark-glint-duration' every 6s.
  (let ((glint-peak (romacs-mark-intensity (/ romacs-mark-glint-duration 2.0) 0.0 nil))
        (second-glint (romacs-mark-intensity (+ romacs-mark-sweep-period (/ romacs-mark-glint-duration 2.0)) 0.0 nil)))
    (should (> glint-peak 0.85))
    (should (> second-glint 0.85)))
  ;; Interactive pulse lifts intensity cleanly above calm rest, clamped to 1.0.
  (should (> (romacs-mark-intensity 3.0 0.9 nil) 0.70))
  (should (<= (romacs-mark-intensity 0.32 1.0 t) 1.0)))

(ert-deftest romacs-mark-ramp-and-lifecycle ()
  (let ((romacs-mark--entries nil)
        (romacs-mark--timer nil))
    (unwind-protect
        (progn
          (let ((ramp (romacs-mark--build-ramp "#ff5f59" "#ff9473" "#ffe6d6" 24)))
            (should (= (length ramp) 24))
            (should (string-prefix-p "#" (aref ramp 0)))
            (should (not (equal (aref ramp 0) (aref ramp 23)))))
          (let ((ticks 0))
            (romacs-mark-register 'test-id :face 'romacs-mark :on-tick (lambda () (cl-incf ticks)))
            (should (assoc 'test-id romacs-mark--entries))
            (romacs-mark-set-active 'test-id t)
            (should (plist-get (cdr (assoc 'test-id romacs-mark--entries)) :active))
            (romacs-mark-pulse 'test-id 0.95)
            (should (>= (plist-get (cdr (assoc 'test-id romacs-mark--entries)) :energy) 0.95))
            (romacs-mark-unregister 'test-id)
            (should-not (assoc 'test-id romacs-mark--entries))
            (should-not romacs-mark--timer)))
      (romacs-mark-unregister 'test-id))))

(provide 'romacs-mark-tests)
;;; romacs-mark-tests.el ends here
