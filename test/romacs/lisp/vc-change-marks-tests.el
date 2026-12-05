;;; vc-change-marks-tests.el --- Reviewed marks kept per repository  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; The marks file's text read back, then change views and review lists
;; against real repositories made under a scratch directory, HOME and
;; the global git configuration pointing there.

(require 'ert)
(require 'cl-lib)
(require 'vc-git)
(require 'vc-change)
(require 'vc-change-marks)
(require 'vc-review)

;;;; The file's text

(ert-deftest vc-change-marks-print-then-parse ()
  (let* ((marks (vc-change-marks-empty))
         (print-key (cons "dir/a b.txt" (list 120 (list 26935 4711 123456 0) 3 1)))
         (oid-key (cons "x.el" "0123456789abcdef0123456789abcdef01234567")))
    (vc-change-marks-set marks print-key t)
    (vc-change-marks-set marks oid-key t)
    (vc-change-marks-record marks "feat" "abc" (list oid-key (cons "y" "def")))
    (let ((back (vc-change-marks-parse (vc-change-marks-print marks))))
      (should (gethash print-key (plist-get back :reviewed)))
      (should (gethash (cons "x.el" (copy-sequence "0123456789abcdef0123456789abcdef01234567"))
                       (plist-get back :reviewed)))
      (should (equal (vc-change-marks-progress back "feat" "abc") '(1 . 2)))
      ;; Recorded at another commit: the row moved on, nothing to count.
      (should-not (vc-change-marks-progress back "feat" "abd"))
      (should-not (vc-change-marks-progress back "other" "abc")))
    (vc-change-marks-set marks oid-key nil)
    (should-not (gethash oid-key (plist-get marks :reviewed)))
    ;; A record of the same row replaces the last.
    (vc-change-marks-record marks "feat" "abd" nil)
    (should (equal (plist-get marks :changes) '(("feat" "abd"))))))

(ert-deftest vc-change-marks-unreadable-text-is-empty ()
  (dolist (text '("" "(:reviewed" "garbage)" "42" "(:reviewed (1 2) :changes (3))"))
    (let ((marks (vc-change-marks-parse text)))
      (should (zerop (hash-table-count (plist-get marks :reviewed))))
      (should-not (plist-get marks :changes)))))

;;;; Against a repository

(defmacro vc-change-marks-tests--with-repo (&rest body)
  "BODY with `root', a repository whose main branch has two commits, the
second changing a.txt and adding b.txt; `scratch' its parent.  Buffers
made are killed after."
  (declare (indent 0))
  `(let* ((scratch (file-name-as-directory (file-truename (make-temp-file "vc-marks-" t))))
          (root (file-name-as-directory (expand-file-name "repo" scratch)))
          (process-environment
           (append (list (concat "HOME=" scratch)
                         (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" scratch))
                         "GIT_CONFIG_NOSYSTEM=1")
                   process-environment))
          (before (buffer-list)))
     (unwind-protect
         (save-window-excursion
           (make-directory root)
           (vc-change-marks-tests--git root "init" "-q" "-b" "main")
           (vc-change-marks-tests--git root "config" "user.name" "t")
           (vc-change-marks-tests--git root "config" "user.email" "t@t")
           (vc-change-marks-tests--git root "config" "commit.gpgsign" "false")
           (vc-change-marks-tests--commit root "a.txt" "one\n" "one")
           (vc-change-marks-tests--write root "a.txt" "two\n")
           (vc-change-marks-tests--commit root "b.txt" "bee\n" "two")
           (let ((default-directory root)) ,@body))
       (dolist (buffer (buffer-list))
         (unless (memq buffer before)
           (let ((kill-buffer-query-functions nil)) (kill-buffer buffer))))
       (clrhash vc-change-marks--cache)
       (delete-directory scratch t))))

(defun vc-change-marks-tests--git (root &rest args)
  "Run git ARGS in ROOT; return its output trimmed, or fail the test."
  (with-temp-buffer
    (let ((default-directory root))
      (unless (zerop (apply #'call-process "git" nil t nil args))
        (ert-fail (format "git %S: %s" args (buffer-string))))
      (string-trim (buffer-string)))))

(defun vc-change-marks-tests--write (root file text)
  "Write TEXT to FILE in ROOT."
  (write-region text nil (expand-file-name file root) nil 'silent))

(defun vc-change-marks-tests--commit (root file text message)
  "Write TEXT to FILE in ROOT and commit every tracked change and FILE."
  (vc-change-marks-tests--write root file text)
  (vc-change-marks-tests--git root "add" "-A")
  (vc-change-marks-tests--git root "commit" "-q" "-m" message))

(defun vc-change-marks-tests--settle (buffer)
  "Wait until the change view BUFFER has its files."
  (let ((deadline (+ (float-time) 20)))
    (while (and (vc-change-busy-p buffer) (< (float-time) deadline))
      (accept-process-output nil 0.05))
    (should-not (vc-change-busy-p buffer))))

(defun vc-change-marks-tests--view (root base target)
  "The change view from BASE to TARGET in ROOT, its files listed."
  (let ((view (vc-change-show root base target)))
    (vc-change-marks-tests--settle view)
    view))

(defun vc-change-marks-tests--mark (view file)
  "Mark FILE reviewed in VIEW, as the command does at its line."
  (with-current-buffer view
    (goto-char (romacs-section-start (seq-find (lambda (s) (equal (plist-get (romacs-section-data s) :file) file))
                                               (romacs-sections-roots))))
    (vc-change-toggle-reviewed)))

(defun vc-change-marks-tests--reviewed (view)
  "The files VIEW shows marked reviewed."
  (with-current-buffer view
    (mapcar (lambda (s) (plist-get (romacs-section-data s) :file))
            (seq-filter (lambda (s) (vc-change--reviewed-p (romacs-section-data s))) (romacs-sections-roots)))))

(ert-deftest vc-change-marks-file-is-the-repository-s ()
  (vc-change-marks-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-change-marks-tests--git root "worktree" "add" "-q" "-b" "feat" tree)
      (should (equal (vc-git-change-state-file root) (expand-file-name ".git/romacs/reviewed" root)))
      (should (equal (vc-git-change-state-file tree) (vc-git-change-state-file root))))))

(ert-deftest vc-change-marks-outlive-the-view ()
  (vc-change-marks-tests--with-repo
    (let ((file (vc-git-change-state-file root))
          (view (vc-change-marks-tests--view root "HEAD~1" "HEAD")))
      (vc-change-marks-tests--mark view "a.txt")
      (should (file-exists-p file))
      (should (string-match-p "a\\.txt" (with-temp-buffer (insert-file-contents file) (buffer-string))))
      (should (string-match-p " 1/2" (with-current-buffer view (buffer-substring-no-properties (point-min) (point-max)))))
      ;; Gone and read again, as after a restart: the mark is there.
      (kill-buffer view)
      (clrhash vc-change-marks--cache)
      (setq view (vc-change-marks-tests--view root "HEAD~1" "HEAD"))
      (should (equal (vc-change-marks-tests--reviewed view) '("a.txt")))
      ;; The same content in another change is reviewed there too.
      (should (member "a.txt" (vc-change-marks-tests--reviewed
                               (vc-change-marks-tests--view root nil "HEAD")))))))

(ert-deftest vc-change-marks-a-changed-file-is-unreviewed ()
  (vc-change-marks-tests--with-repo
    (let ((view (vc-change-marks-tests--view root "HEAD~1" "HEAD")))
      (vc-change-marks-tests--mark view "a.txt")
      (vc-change-marks-tests--mark view "b.txt")
      (vc-change-marks-tests--commit root "a.txt" "three\n" "three")
      ;; a.txt has other content at the new commit; b.txt the same.
      (should (equal (vc-change-marks-tests--reviewed (vc-change-marks-tests--view root "HEAD~2" "HEAD")) '("b.txt")))
      ;; On disk: by fingerprint, gone once the file changes again.
      (vc-change-marks-tests--write root "a.txt" "four\n")
      (let ((disk (vc-change-marks-tests--view root "HEAD" :worktree)))
        (vc-change-marks-tests--mark disk "a.txt")
        (should (equal (vc-change-marks-tests--reviewed disk) '("a.txt")))
        (vc-change-marks-tests--write root "a.txt" "four, then five\n")
        (with-current-buffer disk (vc-change-refresh))
        (vc-change-marks-tests--settle disk)
        (should-not (vc-change-marks-tests--reviewed disk))))))

(ert-deftest vc-change-marks-a-deletion-is-keyed-by-what-it-deletes ()
  (vc-change-marks-tests--with-repo
    (delete-file (expand-file-name "b.txt" root))
    (let ((disk (vc-change-marks-tests--view root "HEAD" :worktree)))
      (vc-change-marks-tests--mark disk "b.txt")
      (with-current-buffer disk (vc-change-refresh))
      (vc-change-marks-tests--settle disk)
      (should (equal (vc-change-marks-tests--reviewed disk) '("b.txt")))
      ;; Other content at the same path, deleted again: not reviewed.
      (vc-change-marks-tests--commit root "b.txt" "other\n" "other b")
      (delete-file (expand-file-name "b.txt" root))
      (with-current-buffer disk (vc-change-refresh))
      (vc-change-marks-tests--settle disk)
      (should-not (vc-change-marks-tests--reviewed disk))
      ;; Committed, the deletion is the same content's: reviewed.
      (vc-change-marks-tests--git root "rm" "-q" "--cached" "b.txt")
      (vc-change-marks-tests--git root "commit" "-q" "-m" "drop b")
      (vc-change-marks-tests--mark disk "b.txt")
      (should (equal (vc-change-marks-tests--reviewed (vc-change-marks-tests--view root "HEAD~1" "HEAD")) '("b.txt"))))))

(ert-deftest vc-change-marks-two-views-keep-each-other-s-marks ()
  (vc-change-marks-tests--with-repo
    (let ((first (vc-change-marks-tests--view root "HEAD~1" "HEAD"))
          (second (vc-change-marks-tests--view root "HEAD~1" "main")))
      (vc-change-marks-tests--mark first "a.txt")
      (vc-change-marks-tests--mark second "b.txt")
      (clrhash vc-change-marks--cache)
      (should (equal (vc-change-marks-tests--reviewed (vc-change-marks-tests--view root "main~1" "main"))
                     '("a.txt" "b.txt"))))))

(ert-deftest vc-change-marks-write-whole-then-rename ()
  (vc-change-marks-tests--with-repo
    (let* ((file (vc-git-change-state-file root))
           (marks (vc-change-marks-empty)))
      (vc-change-marks-set marks (cons "a" "1") t)
      (vc-change-marks-write file marks)
      (let ((inode (file-attribute-inode-number (file-attributes file))))
        (vc-change-marks-set marks (cons "b" "2") t)
        (vc-change-marks-write file marks)
        ;; Another file renamed over it, nothing left beside it.
        (should-not (equal inode (file-attribute-inode-number (file-attributes file))))
        (should (equal (directory-files (file-name-directory file) nil "\\`[^.]\\|\\`\\.[^.]") '("reviewed")))
        (clrhash vc-change-marks--cache)
        (should (= 2 (hash-table-count (plist-get (vc-change-marks-read file) :reviewed))))
        ;; Written by another: read anew; else the same marks.
        (should (eq (vc-change-marks-read file) (vc-change-marks-read file)))
        (sleep-for 0.01)
        (write-region (vc-change-marks-print (vc-change-marks-empty)) nil file nil 'silent)
        (should (zerop (hash-table-count (plist-get (vc-change-marks-read file) :reviewed))))))))

;;;; The review list's progress

(defun vc-change-marks-tests--review (root)
  "ROOT's review list against main, its work read."
  (let ((buffer (let ((default-directory root)) (vc-review) (current-buffer)))
        (deadline (+ (float-time) 20)))
    (with-current-buffer buffer
      (setq-local vc-review-trunk "main")
      (vc-review-refresh)
      (while (and (or (not vc-review--work) vc-review--loading) (< (float-time) deadline))
        (accept-process-output nil 0.05)))
    buffer))

(defun vc-change-marks-tests--opened (list id)
  "Open the change of LIST's row ID; return its view, its files listed."
  (let ((deadline (+ (float-time) 20)) (view nil))
    (with-current-buffer list
      (should (romacs-list-goto id))
      (cl-letf (((symbol-function 'vc-change-show)
                 (let ((show (symbol-function 'vc-change-show)))
                   (lambda (&rest args) (setq view (apply show args))))))
        (vc-review-show)
        (while (and (not view) (< (float-time) deadline)) (accept-process-output nil 0.05))))
    (vc-change-marks-tests--settle view)
    view))

(defun vc-change-marks-tests--line (list id)
  "The text of LIST's row ID."
  (with-current-buffer list
    (save-excursion
      (vc-review--draw)
      (goto-char (romacs-list-goto id))
      (buffer-substring-no-properties (pos-bol) (pos-eol)))))

(ert-deftest vc-change-marks-review-rows-count-their-reviewed-files ()
  (vc-change-marks-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-change-marks-tests--git root "worktree" "add" "-q" "-b" "feat" tree)
      (vc-change-marks-tests--commit tree "c.txt" "c\n" "feature c")
      (vc-change-marks-tests--commit tree "d.txt" "d\n" "feature d")
      (let* ((list (vc-change-marks-tests--review root))
             (id (list 'worktree tree)))
        ;; Never opened: no progress.
        (should-not (string-match-p "[0-9]/[0-9]" (vc-change-marks-tests--line list id)))
        (let ((view (vc-change-marks-tests--opened list id)))
          (should (string-match-p " 0/2 " (vc-change-marks-tests--line list id)))
          (vc-change-marks-tests--mark view "c.txt")
          (should (string-match-p " 1/2 " (vc-change-marks-tests--line list id))))
        ;; A new commit on the branch: the recorded change is stale.
        (vc-change-marks-tests--commit tree "e.txt" "e\n" "feature e")
        (setq list (vc-change-marks-tests--review root))
        (should-not (string-match-p "[0-9]/[0-9]" (vc-change-marks-tests--line list id)))))))

(provide 'vc-change-marks-tests)
;;; vc-change-marks-tests.el ends here
