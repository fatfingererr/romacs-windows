;;; romacs-theme-roles-tests.el --- Live carrier policy in romacs-theme-roles  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'romacs-theme-roles)

(ert-deftest romacs-theme-roles-carrier-policy-follows-live-variable ()
  "Overriding `romacs-theme-roles--carrier' and `case-fold-search' changes flooring."
  (let ((rows '((ansi-color-red ((t :foreground "#333333")))
                (ANSI-color-red ((t :foreground "#333333")))
                (term-color-red ((t :foreground "#333333")))
                (custom-carrier-face ((t :foreground "#333333")))
                (plain-face ((t :foreground "#333333")))))
        (resolved '((bg . "#000000"))))
    ;; Default policy with case-fold-search t exempts ansi-color-*, ANSI-color-*, term-color-*.
    (let ((case-fold-search t))
      (should (equal (mapcar #'car (romacs-theme-roles-floors rows resolved))
                     '(custom-carrier-face plain-face))))
    ;; With case-fold-search nil, mixed-case ANSI-color-red is floored.
    (let ((case-fold-search nil))
      (should (equal (mapcar #'car (romacs-theme-roles-floors rows resolved))
                     '(ANSI-color-red custom-carrier-face plain-face))))
    ;; Narrowing carrier regexp to only ansi-color-* causes term-color-red to be floored.
    (let ((case-fold-search t) (romacs-theme-roles--carrier "\\`ansi-color-"))
      (should (equal (mapcar #'car (romacs-theme-roles-floors rows resolved))
                     '(term-color-red custom-carrier-face plain-face))))
    ;; Custom arbitrary regexp exempts custom-carrier-face and floors terminal faces.
    (let ((romacs-theme-roles--carrier "-carrier-"))
      (should (equal (mapcar #'car (romacs-theme-roles-floors rows resolved))
                     '(ansi-color-red ANSI-color-red term-color-red plain-face))))
    ;; Setting carrier regexp to nil exempts nothing.
    (let ((romacs-theme-roles--carrier nil))
      (should (equal (mapcar #'car (romacs-theme-roles-floors rows resolved))
                     '(ansi-color-red ANSI-color-red term-color-red custom-carrier-face plain-face))))))

;;; romacs-theme-roles-tests.el ends here
