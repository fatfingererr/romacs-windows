;;; romacs-browser-kill-tests.el --- Browser kill-ring integration tests  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Unit tests for kill-ring keybindings, completion candidates, and
;; secret-safe echo feedback plus real-CEF tests exercising `yank',
;; `yank-from-kill-ring', `kill-ring-save', `kill-region', and `kill-line'
;; across `<input type="password">', `<input type="text">', `<textarea>',
;; and read-only page text.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-browser-mode)

(declare-function romacs-browser--focus "prims/browser.rs" (id flag))

(defun romacs-browser-kill-tests--cef-helper ()
  "Return the real `romacs-browser' helper path if present, else nil."
  (let* ((named (getenv "ROMACS_BROWSER_TEST_HELPER"))
         (helper (if (member named '(nil ""))
                     (expand-file-name "romacs-browser" invocation-directory)
                   named)))
    (and (file-regular-p helper) (file-executable-p helper) helper)))

(defun romacs-browser-kill-tests--wait-until (pred &optional seconds)
  "Poll PRED until it returns non-nil or SECONDS (default 5) elapse."
  (let ((deadline (+ (float-time) (or seconds 5.0)))
        (val nil))
    (while (and (not (setq val (funcall pred))) (< (float-time) deadline))
      (sleep-for 0.02))
    val))

(defmacro romacs-browser-kill-tests--with-page (html &rest body)
  "Run BODY in a real-CEF browser buffer loaded with HTML."
  (declare (indent 1))
  `(let ((helper (romacs-browser-kill-tests--cef-helper)))
     (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
     (unless helper (ert-skip "no browser helper (ROMACS_BROWSER_TEST_HELPER)"))
     (let* ((dir (make-temp-file "romacs-kill-test" t))
            (file (expand-file-name "page.html" dir))
            (url (concat "file://" file))
            (romacs-browser-helper-program helper)
            (romacs-browser-cef-path '("/usr/lib/cef"))
            (romacs-browser-adblock-lists nil)
            (romacs-browser-adblock--synced t))
       (write-region ,html nil file nil 'silent)
       (romacs-browser-shutdown)
       (unwind-protect
           (let* ((buf (romacs-browser-make-buffer url))
                  (page (buffer-local-value 'romacs-browser-page buf)))
             (unwind-protect
                 (with-current-buffer buf
                   (romacs-browser-wait-load page 30)
                   (romacs--browser-dispatch)
                   ,@body)
               (when (buffer-live-p buf) (kill-buffer buf))))
         (romacs-browser-shutdown)
         (romacs--browser-dispatch)
         (delete-directory dir t)))))

(ert-deftest romacs-browser-kill-bindings-and-candidates-pure ()
  "Kill-ring bindings work in Normal and Insert, preserve C-q and Passthrough, and dedup candidates."
  (let ((insert (car (romacs-browser--route-maps)))
        (pass (cdr (romacs-browser--route-maps))))
    (dolist (map (list romacs-browser-mode-map insert))
      (should (eq (lookup-key map (kbd "C-y")) 'romacs-browser-yank))
      (should (eq (lookup-key map (kbd "M-y")) 'romacs-browser-yank-from-kill-ring))
      (should (eq (lookup-key map (kbd "M-w")) 'romacs-browser-kill-ring-save))
      (should (eq (lookup-key map (kbd "C-w")) 'romacs-browser-kill-region))
      (should (eq (lookup-key map [remap yank]) 'romacs-browser-yank))
      (should (eq (lookup-key map [remap yank-from-kill-ring]) 'romacs-browser-yank-from-kill-ring))
      (should (eq (lookup-key map [remap kill-ring-save]) 'romacs-browser-kill-ring-save))
      (should (eq (lookup-key map [remap kill-region]) 'romacs-browser-kill-region))
      (should (eq (lookup-key map (kbd "C-q")) 'romacs-browser-send-next-key)))
    (should (eq (lookup-key insert (kbd "C-k")) 'romacs-browser-kill-line))
    (should (eq (lookup-key insert [remap kill-line]) 'romacs-browser-kill-line))
    (should (eq (lookup-key pass (kbd "C-y")) 'romacs-browser-send-key))
    (should (eq (lookup-key pass (kbd "M-y")) 'romacs-browser-send-key))
    (should (eq (lookup-key pass (kbd "M-w")) 'romacs-browser-send-key))
    (should (eq (lookup-key pass (kbd "C-w")) 'romacs-browser-send-key))
    (should (eq (lookup-key pass (kbd "C-k")) 'romacs-browser-send-key)))
  (let ((kill-ring (list (propertize "alpha" 'face 'bold) "" "beta" "alpha" "gamma")))
    (should (equal (romacs-browser--kill-ring-candidates) '("alpha" "beta" "gamma")))
    (should-not (text-properties-at 0 (car (romacs-browser--kill-ring-candidates)))))
  (let ((kill-ring nil))
    (should-error (romacs-browser--read-kill-ring) :type 'user-error)))

(ert-deftest romacs-browser-kill-no-secret-echo-and-focus-pure ()
  "Yank focuses first, yank-from-kill-ring prompts, and copy/kill never echo secret text."
  (let ((kill-ring '("top-secret-pw"))
        (kill-ring-yank-pointer nil)
        (interprogram-paste-function nil)
        (interprogram-cut-function nil)
        (events nil)
        (messages nil))
    (cl-letf (((symbol-function 'romacs-browser--page) (lambda () 7))
              ((symbol-function 'romacs-browser--focus)
               (lambda (p flag) (push (list 'focus p flag) events)))
              ((symbol-function 'romacs-browser--text)
               (lambda (p text) (push (list 'text p text) events)))
              ((symbol-function 'completing-read)
               (lambda (_prompt cands &rest _) (car cands)))
              ((symbol-function 'message)
               (lambda (fmt &rest args) (push (apply #'format fmt args) messages))))
      (romacs-browser-yank)
      (call-interactively #'romacs-browser-yank-from-kill-ring)
      (should (equal (nreverse events)
                     '((focus 7 t) (text 7 "top-secret-pw")
                       (focus 7 t) (text 7 "top-secret-pw")))))
    (let ((secret "P@ssw0rd-999"))
      (cl-letf (((symbol-function 'romacs-browser--page) (lambda () 7))
                ((symbol-function 'romacs-browser--eval)
                 (lambda (expr &optional _t)
                   (cond ((eq expr romacs-browser--kill-save-js) secret)
                         ((eq expr romacs-browser--kill-region-js) (list :status "killed" :text secret))
                         ((eq expr romacs-browser--kill-line-js) (list :status "killed" :text secret)))))
                ((symbol-function 'message)
                 (lambda (fmt &rest args) (push (apply #'format fmt args) messages))))
        (romacs-browser-kill-ring-save)
        (romacs-browser-kill-region)
        (romacs-browser-kill-line)
        (should (equal (car kill-ring) secret))
        (dolist (msg messages)
          (should-not (string-match-p (regexp-quote secret) msg))
          (should (eq (get-text-property 0 'face msg) 'romacs-browser-kill-feedback)))))))

(ert-deftest romacs-browser-kill-yank-into-password-and-pick-cef ()
  "Yank inserts into `<input type=\"password\">' even after focus loss; M-y inserts chosen entry."
  (romacs-browser-kill-tests--with-page
      "<!doctype html><title>KillYank</title><input id=pw type=password><input id=txt type=text>"
    (let ((kill-ring '("hunter2-pw" "earlier-entry"))
          (kill-ring-yank-pointer nil)
          (interprogram-paste-function nil)
          (interprogram-cut-function nil))
      (romacs-browser--eval "pw.focus(); true")
      (romacs-browser--focus romacs-browser-page nil)
      (romacs-browser--eval "true")
      (romacs-browser-yank)
      (should (romacs-browser-kill-tests--wait-until
               (lambda () (equal (romacs-browser--eval "pw.value") "hunter2-pw"))))
      (romacs-browser--eval "txt.focus(); true")
      (cl-letf (((symbol-function 'completing-read)
                 (lambda (_prompt cands &rest _) (cadr cands))))
        (call-interactively #'romacs-browser-yank-from-kill-ring))
      (should (romacs-browser-kill-tests--wait-until
               (lambda () (equal (romacs-browser--eval "txt.value") "earlier-entry")))))))

(ert-deftest romacs-browser-kill-save-region-and-line-cef ()
  "Copy, cut, and kill-line populate `kill-ring' across fields and page text without echoing secrets."
  (romacs-browser-kill-tests--with-page
      "<!doctype html><title>KillOps</title>
<p id=para>Page prose</p>
<input id=txt type=text value='hello world'>
<input id=pw type=password value='s3cr3t-val'>
<textarea id=ta>first line\nsecond line</textarea>
<div id=ce contenteditable=true>alpha beta</div>
<div id=mixed contenteditable=true>edit <span id=locked contenteditable=false>locked</span></div>"
    (let ((kill-ring nil)
          (kill-ring-yank-pointer nil)
          (interprogram-paste-function nil)
          (interprogram-cut-function nil)
          (messages nil))
      (cl-letf (((symbol-function 'message)
                 (lambda (fmt &rest args) (push (apply #'format fmt args) messages))))
        ;; Copy from text input.
        (romacs-browser--eval "txt.focus(); txt.setSelectionRange(0, 5); true")
        (romacs-browser-kill-ring-save)
        (should (equal (car kill-ring) "hello"))
        ;; Copy from password input without echoing secret.
        (romacs-browser--eval "pw.focus(); pw.setSelectionRange(0, 10); true")
        (romacs-browser-kill-ring-save)
        (should (equal (car kill-ring) "s3cr3t-val"))
        (should-not (string-match-p "s3cr3t-val" (car messages)))
        ;; Copy from read-only page text.
        (romacs-browser--eval "(() => { pw.blur(); const r=document.createRange(); r.selectNodeContents(para); const s=getSelection(); s.removeAllRanges(); s.addRange(r); return true; })()")
        (romacs-browser-kill-ring-save)
        (should (equal (car kill-ring) "Page prose"))
        ;; Cut from read-only page text copies without mutating DOM.
        (romacs-browser-kill-region)
        (should (equal (car kill-ring) "Page prose"))
        (should (equal (romacs-browser--eval "para.textContent") "Page prose"))
        ;; Cut from editable input removes selection and pushes to kill-ring.
        (romacs-browser--eval "txt.focus(); txt.setSelectionRange(6, 11); true")
        (romacs-browser-kill-region)
        (should (equal (car kill-ring) "world"))
        (should (equal (romacs-browser--eval "txt.value") "hello "))
        ;; Kill-line in textarea kills to newline, then kills the newline itself.
        (romacs-browser--eval "ta.focus(); ta.setSelectionRange(5, 5); true")
        (romacs-browser-kill-line)
        (should (equal (car kill-ring) " line"))
        (should (equal (romacs-browser--eval "ta.value") "first\nsecond line"))
        (romacs-browser-kill-line)
        (should (equal (car kill-ring) "\n"))
        (should (equal (romacs-browser--eval "ta.value") "firstsecond line"))
        ;; Kill-line in single-line input.
        (romacs-browser--eval "txt.focus(); txt.value='abc def'; txt.setSelectionRange(3, 3); true")
        (romacs-browser-kill-line)
        (should (equal (car kill-ring) " def"))
        (should (equal (romacs-browser--eval "txt.value") "abc"))
        ;; Cut and kill-line in contenteditable.
        (romacs-browser--eval "(() => { ce.focus(); const r=document.createRange(); r.setStart(ce.firstChild, 6); r.setEnd(ce.firstChild, 10); const s=getSelection(); s.removeAllRanges(); s.addRange(r); return true; })()")
        (romacs-browser-kill-region)
        (should (equal (car kill-ring) "beta"))
        (should (equal (romacs-browser--eval "ce.textContent.trim()") "alpha"))
        (romacs-browser--eval "(() => { ce.focus(); const r=document.createRange(); r.setStart(ce.firstChild, 2); r.collapse(true); const s=getSelection(); s.removeAllRanges(); s.addRange(r); return true; })()")
        (romacs-browser-kill-line)
        (should (romacs-browser-kill-tests--wait-until
                 (lambda () (equal (romacs-browser--eval "ce.textContent") "al"))))
        ;; Cut inside contenteditable=false child preserves DOM.
        (romacs-browser--eval "(() => { mixed.focus(); const r=document.createRange(); r.selectNodeContents(locked); const s=getSelection(); s.removeAllRanges(); s.addRange(r); return true; })()")
        (romacs-browser-kill-region)
        (should (equal (car kill-ring) "locked"))
        (should (equal (romacs-browser--eval "locked.textContent") "locked"))))))

(provide 'romacs-browser-kill-tests)
;;; romacs-browser-kill-tests.el ends here
