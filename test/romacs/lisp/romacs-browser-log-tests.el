;;; romacs-browser-log-tests.el --- Tests for browser diagnostic logging  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Verifies `$XDG_STATE_HOME/romacs/browser.log' diagnostic logging across
;; Lisp page error/death events, log rotation, stub and real-CEF helper
;; launch/stderr/exit capture, and `M-x romacs-browser-log'.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-browser-mode)

(defconst romacs-browser-log-tests--stub
  (expand-file-name "romacs-browser-resources/stub-helper.py"
                    (file-name-directory (or load-file-name buffer-file-name)))
  "Stand-in browser helper script requiring no CEF.")

(defun romacs-browser-log-tests--cef-helper ()
  "Return the real `romacs-browser' helper path if present, else nil."
  (let* ((named (getenv "ROMACS_BROWSER_TEST_HELPER"))
         (helper (if (member named '(nil ""))
                     (expand-file-name "romacs-browser" invocation-directory)
                   named)))
    (and (file-regular-p helper) (file-executable-p helper) helper)))

(defun romacs-browser-log-tests--read-file (path)
  "Return contents of PATH as a string, or empty string if missing."
  (if (file-exists-p path)
      (with-temp-buffer
        (insert-file-contents path)
        (buffer-string))
    ""))

(defun romacs-browser-log-tests--wait-for (path needle &optional seconds)
  "Wait up to SECONDS (default 5) until PATH contains NEEDLE."
  (let ((deadline (+ (float-time) (or seconds 5.0)))
        (found nil))
    (while (and (not found) (< (float-time) deadline))
      (if (string-match-p (regexp-quote needle) (romacs-browser-log-tests--read-file path))
          (setq found t)
        (sleep-for 0.02)))
    found))

(defun romacs-browser-log-tests--reset-log ()
  "Remove `browser.log' and `browser.log.1' from the isolated test home."
  (let ((file (romacs-browser-log-file)))
    (when (file-exists-p file) (delete-file file))
    (when (file-exists-p (concat file ".1")) (delete-file (concat file ".1")))))

(ert-deftest romacs-browser-log-events-record-errors-only ()
  "Page error/death events log timestamped lines; state and load-finished do not."
  (romacs-browser-log-tests--reset-log)
  (let ((file (romacs-browser-log-file)))
    (should (string-suffix-p "/romacs/browser.log" file))
    (with-temp-buffer
      (romacs-browser-mode)
      (setq romacs-browser-page 7
            romacs-browser-state '(:url "https://example.test/doc" :title "Doc"))
      ;; Normal events must not log.
      (romacs-browser-log--on-event 7 'state '(:url "https://example.test/doc"))
      (romacs-browser-log--on-event 7 'load-finished '(:status 200))
      (should-not (file-exists-p file))
      ;; Error and death edges log single-line UTC-timestamped entries.
      (romacs-browser-log--on-event 7 'load-failed '(:status -105))
      (romacs-browser-log--on-event 7 'crashed '(:status 9))
      (romacs-browser-log--on-event 7 'start-failed '(:status 0 :message "line1\nline2"))
      (romacs-browser-log--on-event 7 'dead '(:status 0)))
    (let ((text (romacs-browser-log-tests--read-file file)))
      (should (string-match-p
               "[0-9]\\{4\\}-[0-9]\\{2\\}-[0-9]\\{2\\}T[0-9]\\{2\\}:[0-9]\\{2\\}:[0-9]\\{2\\}Z \\[page:7\\] load-failed status=-105 url=https://example\\.test/doc"
               text))
      (should (string-match-p "\\[page:7\\] crashed status=9 url=https://example\\.test/doc" text))
      (should (string-match-p "\\[page:7\\] start-failed status=0 url=https://example\\.test/doc line1 line2" text))
      (should (string-match-p "\\[page:7\\] dead status=0 url=https://example\\.test/doc" text))
      (should (= (length (split-string text "\n" t)) 4)))))

(ert-deftest romacs-browser-log-rotates-at-limit ()
  "Lisp log appender rotates `browser.log' to `browser.log.1' past the limit."
  (romacs-browser-log-tests--reset-log)
  (let ((file (romacs-browser-log-file))
        (romacs-browser-log-max-bytes 180))
    (dotimes (i 12)
      (romacs-browser-log--append (format "2026-01-01T00:00:00Z [page:1] load-failed #%02d padding" i)))
    (should (file-exists-p file))
    (should (file-exists-p (concat file ".1")))
    (should (<= (file-attribute-size (file-attributes file)) 180))
    (should (<= (file-attribute-size (file-attributes (concat file ".1"))) 180))
    (should (string-match-p "#11" (romacs-browser-log-tests--read-file file)))))

(ert-deftest romacs-browser-log-viewer-opens-refreshes-and-clears ()
  "`M-x romacs-browser-log' shows empty notice, recorded entries, refreshes on `g', clears on `c'."
  (romacs-browser-log-tests--reset-log)
  (let ((buf nil))
    (unwind-protect
        (progn
          (setq buf (romacs-browser-log))
          (should (equal (buffer-name buf) "*Romacs Browser Log*"))
          (with-current-buffer buf
            (should (derived-mode-p 'romacs-browser-log-mode))
            (should buffer-read-only)
            (should (string-match-p "No browser diagnostic log yet" (buffer-string)))
            (should (eq (get-text-property (point-min) 'face) 'romacs-browser-log-empty))
            ;; Write first entry and refresh via `g' (`revert-buffer').
            (romacs-browser-log--append "2026-01-01T00:00:01Z [page:1] load-failed status=-6 url=file:///a")
            (let ((cmd (lookup-key (current-local-map) "g")))
              (should cmd)
              (call-interactively cmd))
            (should (string-match-p "status=-6 url=file:///a" (buffer-string)))
            (should (= (point) (point-max)))
            ;; Append second entry and refresh again.
            (romacs-browser-log--append "2026-01-01T00:00:02Z [page:1] crashed status=9 url=file:///a")
            (revert-buffer nil t)
            (should (string-match-p "crashed status=9" (buffer-string)))
            (should (= (point) (point-max)))
            ;; Clear via `c'.
            (should (eq (lookup-key (current-local-map) "c") #'romacs-browser-log-clear))
            (romacs-browser-log-clear)
            (should (string-match-p "No browser diagnostic log yet" (buffer-string)))))
      (when (buffer-live-p buf) (kill-buffer buf)))))

(ert-deftest romacs-browser-log-records-stub-helper-launch-stderr-and-exit ()
  "Service records helper launch, live stderr lines, and exit status in `browser.log'."
  (romacs-browser-log-tests--reset-log)
  (let* ((dir (make-temp-file "romacs-log-stub" t))
         (cef (expand-file-name "cef" dir))
         (page-file (expand-file-name "index.html" dir))
         (romacs-browser-cef-path (list cef))
         (romacs-browser-helper-program romacs-browser-log-tests--stub)
         (romacs-browser-adblock--synced t)
         (log-file (romacs-browser-log-file)))
    (make-directory cef t)
    (write-region "" nil (expand-file-name "libcef.so" cef) nil 'silent)
    (write-region "" nil (expand-file-name "icudtl.dat" cef) nil 'silent)
    (write-region "<!doctype html><title>StubLog</title>" nil page-file nil 'silent)
    (romacs-browser-shutdown)
    (unwind-protect
        (let ((page (romacs-browser-open-page (concat "file://" page-file))))
          (romacs-browser-wait-load page 20)
          (romacs-browser-call page "Stub.stderr" '(:msg "ert-live-stderr-line") 10)
          (should (romacs-browser-log-tests--wait-for log-file "ert-live-stderr-line"))
          (romacs-browser-shutdown)
          (should (romacs-browser-log-tests--wait-for log-file "[exit]"))
          (let ((text (romacs-browser-log-tests--read-file log-file)))
            (should (string-match-p "\\[start\\] launch pid=" text))
            (should (string-match-p "\\[helper:[0-9]+\\] .*ert-live-stderr-line" text))
            (should (string-match-p "\\[exit\\] pid=[0-9]+ code=0 paints=[0-9]+ paints_dropped=[0-9]+" text))))
      (romacs-browser-shutdown)
      (romacs--browser-dispatch)
      (delete-directory dir t))))

(ert-deftest romacs-browser-log-records-real-helper-launch-and-exit-cef ()
  "Real CEF helper launch and exit (and any stderr) appear in `browser.log'."
  (let ((helper (romacs-browser-log-tests--cef-helper)))
    (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
    (unless helper (ert-skip "no browser helper (ROMACS_BROWSER_TEST_HELPER)"))
    (romacs-browser-log-tests--reset-log)
    (let* ((dir (make-temp-file "romacs-log-cef" t))
           (page-file (expand-file-name "hello.html" dir))
           (romacs-browser-cef-path '("/usr/lib/cef"))
           (romacs-browser-helper-program helper)
           (romacs-browser-adblock-lists nil)
           (romacs-browser-adblock--synced t)
           (log-file (romacs-browser-log-file)))
      (write-region "<!doctype html><title>HelloLog</title><p>Hi</p>" nil page-file nil 'silent)
      (romacs-browser-shutdown)
      (unwind-protect
          (let* ((buf (romacs-browser-make-buffer (concat "file://" page-file)))
                 (page (buffer-local-value 'romacs-browser-page buf)))
            (unwind-protect
                (progn
                  (romacs-browser-wait-load page 30)
                  (romacs--browser-dispatch)
                  (should (romacs-browser-log-tests--wait-for log-file "[start] launch pid="))
                  (romacs-browser-shutdown)
                  (should (romacs-browser-log-tests--wait-for log-file "[exit]"))
                  (let ((text (romacs-browser-log-tests--read-file log-file)))
                    (should (string-match-p "\\[start\\] launch pid=[0-9]+ mode=headless" text))
                    (should (string-match-p "cef=/usr/lib/cef" text))
                    (should (string-match-p "\\[exit\\] pid=[0-9]+ .* paints=[0-9]+ paints_dropped=[0-9]+" text))))
              (when (buffer-live-p buf) (kill-buffer buf))))
        (romacs-browser-shutdown)
        (romacs--browser-dispatch)
        (delete-directory dir t)))))

(provide 'romacs-browser-log-tests)
;;; romacs-browser-log-tests.el ends here
