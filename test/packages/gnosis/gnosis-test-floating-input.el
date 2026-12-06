;;; gnosis-test-floating-input.el --- Floating input integration for Gnosis -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; Verify that Gnosis encounter answer prompts delegate to
;; `romacs-input-read-string' with the study window, script input-method,
;; compact width, disabled review history, and bottom-prompt fallback preserved.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'gnosis)
(require 'gnosis-review)
(require 'romacs-input)

(defvar romacs-complete-position)

(ert-deftest gnosis-test-floating-input-passes-study-window-and-script-method ()
  "Typed answer prompts route through `romacs-input-read-string' with study window and IM."
  (let ((buf (generate-new-buffer " *gnosis-float-study*"))
        (win (selected-window))
        (seen nil)
        (gnosis-script-input-method-alist '((greek . "greek"))))
    (unwind-protect
        (progn
          (set-window-buffer win buf)
          (with-current-buffer buf
            (let ((romacs-complete-position 'top))
              (cl-letf (((symbol-function 'romacs-input-read-string)
                         (lambda (prompt &rest args)
                           (setq seen (list prompt romacs-complete-position args))
                           "αθήνα")))
                (should (equal (gnosis--read-string-with-input-method "Answer: " "Αθήνα")
                               "αθήνα")))
              (should (eq romacs-complete-position 'top))))
          (should (equal (nth 0 seen) "Answer: "))
          (should (eq (nth 1 seen) 'bottom))
          (should (equal (plist-get (nth 2 seen) :input-method) "greek"))
          (should (eq (plist-get (nth 2 seen) :history) t))
          (should (= (plist-get (nth 2 seen) :max-columns) 58))
          (should (equal (plist-get (nth 2 seen) :placeholder) "Type answer…"))
          (should (eq (plist-get (nth 2 seen) :window) win)))
      (when (buffer-live-p buf) (kill-buffer buf)))))

(ert-deftest gnosis-test-floating-input-name-placeholder ()
  "Model Name prompts use the structure-name placeholder."
  (let ((seen nil))
    (with-temp-buffer
      (cl-letf (((symbol-function 'romacs-input-read-string)
                 (lambda (_prompt &rest args) (setq seen args) "femur")))
        (should (equal (gnosis--read-string-with-input-method "Name: " "femur")
                       "femur")))
      (should-not (plist-get seen :input-method))
      (should (equal (plist-get seen :placeholder) "Type name…")))))

(ert-deftest gnosis-test-floating-input-hint-face-and-placeholder-alignment ()
  "Study hints never inherit error/warning; placeholder has no leading offset and header escapes %."
  (should (eq (face-attribute 'gnosis-face-hint :inherit nil 'default) 'italic))
  (with-temp-buffer
    (let ((ov (make-overlay (point-min) (point-min) nil t nil)))
      (romacs-input-sync-placeholder (current-buffer) ov "Type answer…")
      (should (equal (overlay-get ov 'after-string) "Type answer…"))))
  (let ((hdr (romacs-input-format-header
              "Answer" (propertize "C-c % submit" 'face 'romacs-input-key) 40)))
    (should (string-search "C-c %% submit" hdr)))
  (let ((saved (get 'gnosis-face-header-count 'face-defface-spec)))
    (unwind-protect
        (cl-letf (((symbol-function 'face-foreground)
                   (lambda (face &rest _) (when (eq face 'default) "#d4d4d4"))))
          (gnosis-review--derive-header-face)
          (should (equal (plist-get (cdar (get 'gnosis-face-header-count 'face-defface-spec)) :foreground)
                         "#d4d4d4")))
      (when saved (face-spec-set 'gnosis-face-header-count saved 'face-defface-spec)))))

(provide 'gnosis-test-floating-input)
;;; gnosis-test-floating-input.el ends here
