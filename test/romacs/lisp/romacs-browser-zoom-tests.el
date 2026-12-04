;;; romacs-browser-zoom-tests.el --- Native CEF page zoom tests  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Pure unit tests for browser zoom keybindings, relative `:delta' RPC
;; requests, mode-line badge, and state transitions plus real-CEF tests
;; verifying `Romacs.page.zoom' updates CEF's native zoom level and page
;; viewport metrics (including zooming relative to external level changes).

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-browser-mode)

(defun romacs-browser-zoom-tests--cef-helper ()
  "Return the real `romacs-browser' helper path if present, else nil."
  (let* ((named (getenv "ROMACS_BROWSER_TEST_HELPER"))
         (helper (if (member named '(nil ""))
                     (expand-file-name "romacs-browser" invocation-directory)
                   named)))
    (and (file-regular-p helper) (file-executable-p helper) helper)))

(defun romacs-browser-zoom-tests--eval (page expr)
  "Evaluate JavaScript EXPR in PAGE and return its value."
  (plist-get (plist-get (romacs-browser-call page "Runtime.evaluate"
                                             (list :expression expr :returnByValue t) 10)
                        :result)
             :value))

(defun romacs-browser-zoom-tests--wait-until (pred &optional seconds)
  "Poll PRED until it returns non-nil or SECONDS (default 5) elapse."
  (let ((deadline (+ (float-time) (or seconds 5.0)))
        (val nil))
    (while (and (not (setq val (funcall pred))) (< (float-time) deadline))
      (sleep-for 0.02))
    val))

(ert-deftest romacs-browser-zoom-bindings-delta-and-badge-pure ()
  "Zoom chords preserve forwarded `0'/`-'; zoom-in/out send `:delta'; badge shows only != 100%."
  (should (eq (lookup-key romacs-browser-mode-map (kbd "C-+")) 'romacs-browser-zoom-in))
  (should (eq (lookup-key romacs-browser-mode-map (kbd "C-=")) 'romacs-browser-zoom-in))
  (should (eq (lookup-key romacs-browser-mode-map (kbd "C--")) 'romacs-browser-zoom-out))
  (should (eq (lookup-key romacs-browser-mode-map (kbd "C-0")) 'romacs-browser-zoom-reset))
  (should (eq (lookup-key romacs-browser-mode-map "0") 'romacs-browser-send-key))
  (should (eq (lookup-key romacs-browser-mode-map "-") 'romacs-browser-send-key))
  (with-temp-buffer
    (romacs-browser-mode)
    (should (= romacs-browser--zoom-percent 100))
    (should (equal (romacs-browser--zoom-badge) ""))
    (should-not (string-match-p "100%" (romacs-browser--badge)))
    (let (seen)
      (cl-letf (((symbol-function 'romacs-browser--page) (lambda () 1))
                ((symbol-function 'romacs-browser-call)
                 (lambda (_page method params &optional _timeout)
                   (push (cons method params) seen)
                   (if (plist-get params :level)
                       '(:level 0.0 :percent 100)
                     '(:level 2.5 :percent 158)))))
        (romacs-browser-zoom-in)
        (should (= romacs-browser--zoom-percent 158))
        (let ((badge (romacs-browser--zoom-badge)))
          (should (equal badge " 158%"))
          (should (eq (get-text-property 0 'face badge) 'romacs-browser-zoom-badge)))
        (romacs-browser-zoom-out)
        (romacs-browser-zoom-reset)
        (should (= romacs-browser--zoom-percent 100)))
      (should (equal (nreverse seen)
                     '(("Romacs.page.zoom" :delta 0.5)
                       ("Romacs.page.zoom" :delta -0.5)
                       ("Romacs.page.zoom" :level 0.0)))))
    ;; Reset on death event.
    (setq romacs-browser--zoom-percent 120)
    (cl-letf (((symbol-function 'romacs-browser--gone) #'ignore)
              ((symbol-function 'romacs-browser-log--on-event) #'ignore))
      (romacs-browser--on-own-event 'dead '(:status 0)))
    (should (= romacs-browser--zoom-percent 100))))

(ert-deftest romacs-browser-zoom-in-out-reset-cef ()
  "Zoom commands update CEF's native zoom level, follow external level changes, and update badge."
  (let ((helper (romacs-browser-zoom-tests--cef-helper)))
    (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
    (unless helper (ert-skip "no browser helper (ROMACS_BROWSER_TEST_HELPER)"))
    (let* ((dir (make-temp-file "romacs-zoom-test" t))
           (file (expand-file-name "zoom.html" dir))
           (url (concat "file://" file))
           (romacs-browser-helper-program helper)
           (romacs-browser-cef-path '("/usr/lib/cef"))
           (romacs-browser-adblock-lists nil)
           (romacs-browser-adblock--synced t))
      (write-region "<!doctype html><title>Zoom</title><body><p>Hello zoom</p></body>"
                    nil file nil 'silent)
      (romacs-browser-shutdown)
      (unwind-protect
          (let* ((buf (romacs-browser-make-buffer url))
                 (page (buffer-local-value 'romacs-browser-page buf)))
            (unwind-protect
                (with-current-buffer buf
                  (romacs-browser-wait-load page 30)
                  (romacs--browser-dispatch)
                  ;; Baseline query.
                  (let ((initial (romacs-browser-call page "Romacs.page.zoom" nil 5)))
                    (should (= (plist-get initial :percent) 100))
                    (should (equal (romacs-browser--zoom-badge) "")))
                  (let ((base-width (romacs-browser-zoom-tests--eval page "window.innerWidth"))
                        (base-dpr (romacs-browser-zoom-tests--eval page "window.devicePixelRatio")))
                    (should (numberp base-width))
                    (should (numberp base-dpr))
                    ;; Zoom in twice (+0.5 -> +1.0 = 120%).
                    (romacs-browser-zoom-in)
                    (should (= romacs-browser--zoom-percent 110))
                    (should (string-match-p " 110%" (romacs-browser--badge)))
                    (romacs-browser-zoom-in)
                    (should (= romacs-browser--zoom-percent 120))
                    (should (string-match-p " 120%" (romacs-browser--badge)))
                    (should (romacs-browser-zoom-tests--wait-until
                             (lambda ()
                               (let ((w (romacs-browser-zoom-tests--eval page "window.innerWidth"))
                                     (dpr (romacs-browser-zoom-tests--eval page "window.devicePixelRatio")))
                                 (or (< w base-width) (> dpr base-dpr))))))
                    ;; Zoom out once (+1.0 -> +0.5 = 110%).
                    (romacs-browser-zoom-out)
                    (should (= romacs-browser--zoom-percent 110))
                    ;; External RPC sets level 2.0 behind the buffer's back:
                    ;; next zoom-in must step from 2.0 -> 2.5 (158%), never shrink to 0.5.
                    (let ((ext (romacs-browser-call page "Romacs.page.zoom" '(:level 2.0) 5)))
                      (should (= (plist-get ext :level) 2.0))
                      (should (= (plist-get ext :percent) 144)))
                    (romacs-browser-zoom-in)
                    (should (= romacs-browser--zoom-percent 158))
                    (should (string-match-p " 158%" (romacs-browser--badge)))
                    ;; Reset back to 100%.
                    (romacs-browser-zoom-reset)
                    (should (= romacs-browser--zoom-percent 100))
                    (should (equal (romacs-browser--zoom-badge) ""))
                    (should (romacs-browser-zoom-tests--wait-until
                             (lambda ()
                               (and (= (romacs-browser-zoom-tests--eval page "window.innerWidth") base-width)
                                    (= (romacs-browser-zoom-tests--eval page "window.devicePixelRatio") base-dpr)))))
                    ;; Clamping and validation.
                    (let ((clamped-hi (romacs-browser-call page "Romacs.page.zoom" '(:level 99.0) 5))
                          (clamped-lo (romacs-browser-call page "Romacs.page.zoom" '(:level -99.0) 5)))
                      (should (= (plist-get clamped-hi :level) 5.0))
                      (should (= (plist-get clamped-lo :level) -5.0)))
                    (should-error (romacs-browser-call page "Romacs.page.zoom" '(:level "bad") 5))
                    (should-error (romacs-browser-call page "Romacs.page.zoom" '(:delta "bad") 5))
                    (should-error (romacs-browser-call page "Romacs.page.zoom" '(:level 1.0 :delta 0.5) 5))))
              (when (buffer-live-p buf) (kill-buffer buf))))
        (romacs-browser-shutdown)
        (romacs--browser-dispatch)
        (delete-directory dir t)))))

(provide 'romacs-browser-zoom-tests)
;;; romacs-browser-zoom-tests.el ends here
