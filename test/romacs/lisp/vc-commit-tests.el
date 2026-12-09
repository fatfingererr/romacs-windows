;;; vc-commit-tests.el --- Commit messages, trailers, inspector and change header  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'vc-git)
(require 'vc-commit)
(require 'vc-change)

;;;; Pure parsing and formatting

(ert-deftest vc-commit-parses-body-and-trailers ()
  (let* ((body (concat "First paragraph with a Note: inline colon.\n\n"
                       "Second paragraph explaining the fix.\n\n"
                       "Reported-by: Martin <debacle@debian.org>\n"
                       "Signed-off-by: Thanos Apollo <public@thanosapollo.org>\n\n"
                       "Closes emacs-jabber#81\n"
                       "Closes emacs-jabber#82\n"))
         (parsed (vc-commit-parse-body body)))
    (should (equal (plist-get parsed :prose)
                   "First paragraph with a Note: inline colon.\n\nSecond paragraph explaining the fix."))
    (should (equal (plist-get parsed :trailers)
                   '(("Reported-by" . "Martin <debacle@debian.org>")
                     ("Signed-off-by" . "Thanos Apollo <public@thanosapollo.org>")
                     ("Closes" . "emacs-jabber#81")
                     ("Closes" . "emacs-jabber#82"))))))

(ert-deftest vc-commit-parses-body-without-trailers ()
  (let ((parsed (vc-commit-parse-body "Only prose here.\n\nNo trailers at the end.")))
    (should (equal (plist-get parsed :prose) "Only prose here.\n\nNo trailers at the end."))
    (should-not (plist-get parsed :trailers))))

(ert-deftest vc-commit-parses-trailers-only-body ()
  (let ((parsed (vc-commit-parse-body "Reported-by: wgreenhouse\n")))
    (should (equal (plist-get parsed :prose) ""))
    (should (equal (plist-get parsed :trailers) '(("Reported-by" . "wgreenhouse"))))))

(ert-deftest vc-commit-formats-view-and-highlights-matches ()
  (let* ((info (list :id "a24c3c85b284081b788d0bb84e8154645f55d2fb"
                     :short "a24c3c85b"
                     :parents '("8935c4b85c10134a755d05e9634b3258deeb154d")
                     :author "Thanos Apollo"
                     :email "public@thanosapollo.org"
                     :time 1791983674
                     :subject "db: Repair archive action identity"
                     :body "Explain the fix.\n\nReported-by: debacle\nCloses emacs-jabber#81"
                     :stat " jabber-db.el | 12 ++++++----\n 1 file changed, 6 insertions(+), 4 deletions(-)"))
         (text (vc-commit-format-view info (+ 1791983674 3600) "Reported-by:.*debacle"))
         (at (string-search "Reported-by:" text)))
    (should at)
    (should (string-search "Thanos Apollo" text))
    (should (string-search "<public@thanosapollo.org>" text))
    (should (string-search "Explain the fix." text))
    (should (string-search "Closes:" text))
    (should (string-search "jabber-db.el" text))
    (should (memq 'vc-commit-match (ensure-list (get-text-property at 'face text))))))

(ert-deftest vc-commit-change-header-collapses-body ()
  (let* ((info (list :author "Ann" :email "ann@example.com" :time 1000
                     :body "Detailed explanation.\n\nReported-by: bob"))
         (full (vc-commit-format-change-header info 2000))
         (collapsed (vc-commit-format-change-header info 2000 nil t)))
    (should (string-search "Detailed explanation." full))
    (should (string-search "Reported-by:" full))
    (should (string-search "Ann" collapsed))
    (should-not (string-search "Detailed explanation." collapsed))))

(ert-deftest vc-commit-git-parses-commit-info ()
  (let* ((raw (concat "a24c3c85b284081b788d0bb84e8154645f55d2fb\0a24c3c85b\0"
                      "8935c4b85c10134a755d05e9634b3258deeb154d\0HEAD -> refs/heads/main\0"
                      "Tess Tester\0tess@example.com\0" "1796492849\0Tess Tester\0" "1796492849\0"
                      "Subject line\0Body line.\n\nReported-by: debacle\0\n a.txt | 2 ++\n"))
         (info (vc-git--commit-info-parse raw)))
    (should (equal (plist-get info :id) "a24c3c85b284081b788d0bb84e8154645f55d2fb"))
    (should (equal (plist-get info :author) "Tess Tester"))
    (should (equal (plist-get info :email) "tess@example.com"))
    (should (equal (plist-get info :subject) "Subject line"))
    (should (equal (plist-get info :body) "Body line.\n\nReported-by: debacle"))
    (should (string-search "a.txt | 2 ++" (plist-get info :stat)))))

;;;; Real git integration

(defmacro vc-commit-tests--with-repo (&rest body)
  "Run BODY with `root' bound to a temporary git repository."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "vc-commit-test-" t)))
          (home (file-name-as-directory (make-temp-file "vc-commit-home-" t)))
          (process-environment
           (append (list (concat "HOME=" home)
                         (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" home))
                         "GIT_CONFIG_NOSYSTEM=1"
                         "GIT_AUTHOR_NAME=Tess Tester"
                         "GIT_AUTHOR_EMAIL=tess@example.com"
                         "GIT_COMMITTER_NAME=Tess Tester"
                         "GIT_COMMITTER_EMAIL=tess@example.com")
                   process-environment)))
     (unwind-protect
         (progn
           (let ((default-directory root))
             (call-process "git" nil nil nil "init" "-q" "-b" "main")
             (call-process "git" nil nil nil "config" "commit.gpgsign" "false"))
           ,@body)
       (delete-directory root t)
       (delete-directory home t))))

(defun vc-commit-tests--commit (root file content message)
  "Write CONTENT to FILE in ROOT, commit with MESSAGE, return full hash."
  (let ((default-directory root))
    (with-temp-file (expand-file-name file root) (insert content))
    (call-process "git" nil nil nil "add" "--" file)
    (call-process "git" nil nil nil "commit" "-q" "-m" message)
    (string-trim (with-output-to-string
                   (call-process "git" nil standard-output nil "rev-parse" "HEAD")))))

(defun vc-commit-tests--wait (pred &optional timeout)
  "Wait until PRED returns non-nil or TIMEOUT seconds elapse."
  (let ((deadline (+ (float-time) (or timeout 10))))
    (while (and (not (funcall pred)) (< (float-time) deadline))
      (accept-process-output nil 0.02))
    (should (funcall pred))))

(ert-deftest vc-commit-inspector-shows-real-commit-and-opens-change ()
  (vc-commit-tests--with-repo
    (let* ((first (vc-commit-tests--commit root "a.txt" "one\n" "initial"))
           (second (vc-commit-tests--commit root "b.txt" "two\n"
                                            "fix bug\n\nDetailed reason.\n\nReported-by: debacle\nCloses #42"))
           (buf (save-window-excursion (vc-commit-show root 'Git second "debacle"))))
      (unwind-protect
          (with-current-buffer buf
            (vc-commit-tests--wait (lambda () (and vc-commit--info (null vc-commit--stop))))
            (should (derived-mode-p 'vc-commit-mode))
            (should (string-search "fix bug" (buffer-string)))
            (should (string-search "Detailed reason." (buffer-string)))
            (should (string-search "Reported-by:" (buffer-string)))
            (should (string-search "debacle" (buffer-string)))
            (should (string-search "b.txt" (buffer-string)))
            (vc-commit-copy-id)
            (should (equal (current-kill 0) second))
            (let ((opened nil))
              (cl-letf (((symbol-function 'vc-change-show)
                         (lambda (r b tgt &optional _title) (setq opened (list r b tgt)))))
                (vc-commit-open-change))
              (should (equal opened (list root first second)))))
        (kill-buffer buf)))))

(ert-deftest vc-change-shows-commit-message-for-single-commit-only ()
  (vc-commit-tests--with-repo
    (let* ((first (vc-commit-tests--commit root "a.txt" "one\n" "initial\n\nRoot body.\n\nReported-by: alice"))
           (second (vc-commit-tests--commit root "b.txt" "two\n" "second\n\nSecond body.\n\nReported-by: debacle"))
           (third (vc-commit-tests--commit root "c.txt" "three\n" "third\n\nThird body.")))
      ;; Single commit shows its message and toggles body with `vc-change-toggle-message'.
      (let ((view (save-window-excursion (vc-change-show root first second))))
        (unwind-protect
            (with-current-buffer view
              (vc-commit-tests--wait (lambda () (not (vc-change-busy-p))))
              (should vc-change--commit)
              (should (string-search "Second body." (buffer-string)))
              (should (string-search "Reported-by:" (buffer-string)))
              (vc-change-toggle-message)
              (should-not (string-search "Second body." (buffer-string)))
              (vc-change-toggle-message)
              (should (string-search "Second body." (buffer-string))))
          (kill-buffer view)))
      ;; Root commit (base nil) also shows its message.
      (let ((view (save-window-excursion (vc-change-show root nil first))))
        (unwind-protect
            (with-current-buffer view
              (vc-commit-tests--wait (lambda () (not (vc-change-busy-p))))
              (should (string-search "Root body." (buffer-string)))
              (should (string-search "alice" (buffer-string))))
          (kill-buffer view)))
      ;; Multi-commit range does NOT show a single commit message.
      (let ((view (save-window-excursion (vc-change-show root first third))))
        (unwind-protect
            (with-current-buffer view
              (vc-commit-tests--wait (lambda () (not (vc-change-busy-p))))
              (should-not vc-change--commit)
              (should-not (string-search "Third body." (buffer-string))))
          (kill-buffer view))))))

(provide 'vc-commit-tests)
;;; vc-commit-tests.el ends here
