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
  (let ((inherit (ensure-list (face-attribute 'gnosis-face-hint :inherit nil 'default))))
    (should (memq 'italic inherit))
    (should-not (seq-intersection inherit '(error warning romacs-ui-error romacs-ui-warning))))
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

(ert-deftest gnosis-test-header-total-clears-contrast-under-inactive-pane-dim ()
  "Derived `gnosis-face-header-total' clears 4.5:1 on active, dimmed, mid-gray, and customized dim."
  (let* ((frame-bg "#eff1f5")
         (act-bg "#e6e9ef")
         (inact-bg "#dce0e8")
         (tot (gnosis-review--header-total-color "#9ca0b0" act-bg inact-bg frame-bg 0.12))
         (eff-fg (gnosis-review--blend-linear tot frame-bg 0.12))
         (eff-bg (gnosis-review--blend-linear inact-bg frame-bg 0.12)))
    (should (>= (romacs-color-contrast tot act-bg) 4.5))
    (should (>= (romacs-color-contrast eff-fg eff-bg) 4.5)))
  ;; S5: mid-gray #b0b0b0 picks dark endpoint (>= 4.5:1) instead of white (2.02:1).
  (let* ((mid "#b0b0b0")
         (tot (gnosis-review--header-total-color "#888888" mid mid mid 0.12))
         (eff-fg (gnosis-review--blend-linear tot mid 0.12)))
    (should (>= (romacs-color-contrast tot mid) 4.5))
    (should (>= (romacs-color-contrast eff-fg mid) 4.5)))
  ;; S4: customizing `romacs-pane-dim' from 0.12 to 0.15 automatically re-derives header total.
  (let ((saved-dim romacs-pane-dim)
        (saved-last romacs-chrome--last-dim)
        (saved-tot (get 'gnosis-face-header-total 'face-defface-spec))
        (saved-cnt (get 'gnosis-face-header-count 'face-defface-spec)))
    (unwind-protect
        (cl-letf (((symbol-function 'face-foreground)
                   (lambda (face &rest _) (pcase face ('default "#4c4f69") ('shadow "#9ca0b0"))))
                  ((symbol-function 'face-background)
                   (lambda (face &rest _) (pcase face ('default "#eff1f5") (_ "#e6e9ef")))))
          (customize-set-variable 'romacs-pane-dim 0.12)
          (let ((at-12 (plist-get (cdar (get 'gnosis-face-header-total 'face-defface-spec)) :foreground)))
            (customize-set-variable 'romacs-pane-dim 0.15)
            (let* ((at-15 (plist-get (cdar (get 'gnosis-face-header-total 'face-defface-spec)) :foreground))
                   (eff-fg (gnosis-review--blend-linear at-15 "#eff1f5" 0.15))
                   (eff-bg (gnosis-review--blend-linear "#e6e9ef" "#eff1f5" 0.15)))
              (should-not (equal at-12 at-15))
              (should (>= (romacs-color-contrast eff-fg eff-bg) 4.5)))))
      (setq romacs-pane-dim saved-dim
            romacs-chrome--last-dim saved-last)
      (when saved-tot (face-spec-set 'gnosis-face-header-total saved-tot 'face-defface-spec))
      (when saved-cnt (face-spec-set 'gnosis-face-header-count saved-cnt 'face-defface-spec)))))

(provide 'gnosis-test-floating-input)
;;; gnosis-test-floating-input.el ends here
