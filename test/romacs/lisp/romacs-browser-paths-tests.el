;;; romacs-browser-paths-tests.el --- Every way to open a URL reaches the browser  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; The browser is `browse-url-browser-function''s default, so org links,
;; help buttons, shr links, goto-address, css-mode's MDN lookup and Dired
;; open their URL in a browser buffer, and so do EWW's old entry points.  Each path runs for real, from the
;; entry points' autoloads, against pages a loopback HTTP server serves,
;; on the real helper and the system's CEF, headless; without them the
;; test skips.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'org)
(require 'help-mode)
(require 'shr)
(require 'goto-addr)
(require 'css-mode)
(require 'dired)

(declare-function romacs-browser-page-state "prims/browser.rs" (id))
(declare-function eww "romacs-browser-eww" (url &optional new-buffer buffer))
(declare-function eww-open-file "romacs-browser-eww" (file &optional new-buffer))
(defvar romacs-browser-page)

(defconst romacs-browser-paths-tests--entry-points
  '(romacs-browser-browse-url romacs-browser-search-words eww eww-open-file)
  "The browser's functions the open-URL paths call, each autoloaded.")

(defun romacs-browser-paths-tests--helper ()
  "The real helper beside Romacs, or the one ROMACS_BROWSER_TEST_HELPER
names; nil when there is none."
  (let* ((named (getenv "ROMACS_BROWSER_TEST_HELPER"))
         (helper (if (member named '(nil "")) (expand-file-name "romacs-browser" invocation-directory) named)))
    (and (file-executable-p helper) helper)))

(defun romacs-browser-paths-tests--serve (dir)
  "A loopback HTTP server over DIR, and its base URL, as (PROCESS . URL)."
  (let* ((output "")
         (process (make-process :name "romacs-browser-paths-http" :connection-type 'pipe
                                :command (list "python3" "-u" "-m" "http.server" "--bind" "127.0.0.1"
                                               "--directory" dir "0")
                                :filter (lambda (_ text) (setq output (concat output text)))))
         (until (+ (float-time) 10)))
    (while (and (not (string-match "port \\([0-9]+\\)" output)) (< (float-time) until))
      (accept-process-output process 0.1))
    (unless (match-beginning 1) (delete-process process) (error "No HTTP server: %s" output))
    (cons process (format "http://127.0.0.1:%s" (match-string 1 output)))))

(defun romacs-browser-paths-tests--browsers ()
  "The live browser buffers."
  (cl-remove-if-not (lambda (b) (eq (buffer-local-value 'major-mode b) 'romacs-browser-mode)) (buffer-list)))

(defun romacs-browser-paths-tests--opened (thunk)
  "Call THUNK; the URL of the one browser buffer it opened, once loaded,
the buffer killed."
  (let ((before (romacs-browser-paths-tests--browsers)))
    (save-window-excursion (funcall thunk))
    (let ((new (cl-set-difference (romacs-browser-paths-tests--browsers) before)))
      (should (= (length new) 1))
      (with-current-buffer (car new)
        (romacs-browser-wait-load romacs-browser-page 30)
        (prog1 (plist-get (romacs-browser-page-state romacs-browser-page) :url)
          (kill-buffer))))))

(defun romacs-browser-paths-tests--in-dired (dir command)
  "Call COMMAND in a Dired buffer of DIR, on its line of page.html."
  (let ((dired (dired-noselect dir)))
    (unwind-protect
        (with-current-buffer dired
          (dired-goto-file (expand-file-name "page.html" dir))
          (funcall command))
      (kill-buffer dired))))

(defun romacs-browser-paths-tests--paths (base dir)
  "Each open-URL path as (NAME URL THUNK): THUNK opens URL its own way,
on the pages under BASE, served from DIR."
  (let ((page (concat base "/page.html"))
        (file (concat "file://" (expand-file-name "page.html" dir))))
    `((browse-url ,page ,(lambda () (browse-url page)))
      (org-link ,page ,(lambda () (org-link-open-from-string (format "[[%s]]" page))))
      (help-button ,page ,(lambda ()
                            (with-temp-buffer
                              (help-mode)
                              (let ((inhibit-read-only t)) (help-insert-xref-button "here" 'help-url page))
                              (push-button (point-min)))))
      (shr-link ,page ,(lambda ()
                         (with-temp-buffer
                           ;; `shr-browse-url' goes to its event's position, point's in a window.
                           (switch-to-buffer (current-buffer))
                           (shr-insert-document `(a ((href . ,page)) "link"))
                           (goto-char (text-property-not-all (point-min) (point-max) 'shr-url nil))
                           (shr-browse-url))))
      (goto-address ,page ,(lambda ()
                             (with-temp-buffer
                               (insert page)
                               (goto-char 3)
                               (goto-address-at-point))))
      (css-lookup-symbol ,(concat base "/css-color.html#syntax")
                         ,(lambda ()
                            (let ((css-lookup-url-format (concat base "/css-%s.html#syntax")))
                              (css-lookup-symbol "color"))))
      (dired-browse-url ,file ,(lambda () (romacs-browser-paths-tests--in-dired dir #'browse-url-of-dired-file)))
      (dired-do-browse ,file ,(lambda () (romacs-browser-paths-tests--in-dired dir #'dired-do-browse)))
      (eww ,page ,(lambda () (with-suppressed-warnings ((obsolete eww))
                                (eww (concat (substring base (length "http://")) "/page.html")))))
      (eww-open-file ,file ,(lambda () (with-suppressed-warnings ((obsolete eww-open-file))
                                          (eww-open-file (expand-file-name "page.html" dir)))))
      (search-words ,(concat base "/page.html?q=hello")
                    ,(lambda ()
                       (let ((romacs-browser-search-engines `(("t" . ,(concat base "/page.html?q=%s"))))
                             (romacs-browser-default-search-engine "t"))
                         (with-temp-buffer
                           (insert "hello")
                           (goto-char 2)
                           (romacs-browser-search-words))))))))

(ert-deftest romacs-browser-paths-open-every-url-in-the-browser-cef ()
  "Every open-URL path opens a browser buffer at its URL, starting from
the entry points' autoloads."
  (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
  (unless (romacs-browser-paths-tests--helper) (ert-skip "no browser helper (ROMACS_BROWSER_TEST_HELPER)"))
  (unless (featurep 'romacs-browser-mode)
    (load "romacs-bundled-autoloads" nil t)
    (dolist (name romacs-browser-paths-tests--entry-points)
      (should (autoloadp (symbol-function name)))))
  (should (eq browse-url-browser-function 'romacs-browser-browse-url))
  (require 'romacs-browser-mode)
  (let* ((dir (file-name-as-directory (make-temp-file "romacs-browser-paths" t)))
         (server (progn (dolist (name '("page.html" "css-color.html"))
                          (write-region "<!doctype html><title>T</title><h2 id=syntax>Syntax</h2>"
                                        nil (expand-file-name name dir) nil 'silent))
                        (romacs-browser-paths-tests--serve dir)))
         (romacs-browser-helper-program (romacs-browser-paths-tests--helper))
         (romacs-browser-cef-path '("/usr/lib/cef"))
         (romacs-browser-history-file (expand-file-name "history" dir))
         (romacs-browser--history nil)
         (romacs-browser--history-loaded nil))
    (romacs-browser-shutdown)
    (unwind-protect
        (dolist (path (romacs-browser-paths-tests--paths (cdr server) dir))
          (message "Open-URL path: %s" (car path))
          (should (equal (list (car path) (romacs-browser-paths-tests--opened (nth 2 path)))
                         (list (car path) (nth 1 path)))))
      (romacs-browser-shutdown)
      (delete-process (car server))
      (delete-directory dir t))))

(ert-deftest romacs-browser-paths-without-cef-go-to-the-secondary-browser ()
  "With no CEF runtime in `romacs-browser-cef-path', `browse-url' hands
the URL to `browse-url-secondary-browser-function' and says why in
`romacs-browser-fallback'; no browser buffer opens and no helper starts."
  (require 'romacs-browser-mode)
  (romacs-browser-shutdown)
  (let* ((opened nil) (said nil)
         (dir (make-temp-file "romacs-browser-no-cef" t))
         (url "http://127.0.0.1:1/page.html")
         (romacs-browser-cef-path (list dir))
         (browse-url-secondary-browser-function (lambda (url &rest _) (setq opened url)))
         (before (romacs-browser-paths-tests--browsers)))
    (unwind-protect
        (cl-letf (((symbol-function 'message) (lambda (format &rest args) (setq said (apply #'format format args)))))
          (should-not (romacs-browser-cef-runtime))
          (browse-url url)
          (should (equal opened url))
          (should (equal (romacs-browser-paths-tests--browsers) before))
          (should-not (plist-get (romacs-browser-status) :starting))
          (should-not (plist-get (romacs-browser-status) :running))
          (should (string-search url said))
          (should (eq (get-text-property 0 'face said) 'romacs-browser-fallback)))
      (delete-directory dir t))))

(provide 'romacs-browser-paths-tests)
;;; romacs-browser-paths-tests.el ends here
