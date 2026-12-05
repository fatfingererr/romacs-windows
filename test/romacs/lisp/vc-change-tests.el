;;; vc-change-tests.el --- Change views  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'cl-lib)
(require 'vc-change)
(require 'vc-git)

;;;; Pure layout

(ert-deftest vc-change-endpoint-labels ()
  (should (equal (vc-change--endpoint-label nil nil) "empty tree"))
  (should (equal (vc-change--endpoint-label :worktree nil) "working tree"))
  (should (equal (substring-no-properties (vc-change--endpoint-label "beta" "0123456789abcdef0123"))
                 "beta 0123456"))
  (should (equal (substring-no-properties (vc-change--endpoint-label "0123456789abcdef" "0123456789abcdef0123"))
                 "0123456")))

(ert-deftest vc-change-bars-and-totals ()
  (should (equal (substring-no-properties (vc-change--bar 3 1 4)) "■■■■"))
  (should (eq (get-text-property 2 'face (vc-change--bar 3 1 4)) 'vc-change-added))
  (should (eq (get-text-property 3 'face (vc-change--bar 3 1 4)) 'vc-change-removed))
  (should (equal (vc-change--totals '((:added 2 :deleted 1) (:added nil :deleted nil) (:added 3 :deleted 0)))
                 '(5 . 1))))

(ert-deftest vc-change-hunks-of-a-patch ()
  (with-temp-buffer
    (insert "diff x\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@ ctx\n a\n-b\n+c\n@@ -9 +9,2 @@\n z\n+y\n")
    (let ((hunks (vc-change--hunks (point-min) (point-max))))
      (should (equal (mapcar #'car hunks) '("@@ -1,2 +1,2 @@ ctx" "@@ -9 +9,2 @@")))
      (should (equal (buffer-substring (cadr (car hunks)) (cddr (car hunks))) " a\n-b\n+c\n"))
      (should (equal (vc-change--hunk-data (car (nth 1 hunks))) '(:hunk t :old 9 :new 9))))
    (should (equal (vc-change--patch-notes (point-min) (point-min)) nil)))
  (with-temp-buffer
    (insert "diff x\nindex 1..2\nBinary files a/f and b/f differ\n")
    (should (equal (vc-change--patch-notes (point-min) (point-max)) '("Binary files a/f and b/f differ")))))

;; A region's lines: forward (staging), a change left out that takes a
;; line out keeps it as context and one bringing a line in goes; backward
;; (unstaging, discarding), the other way round.
(ert-deftest vc-change-hunk-subsets ()
  (let ((lines '(" a" "-b" "-c" "+B" "+C" " d")))
    (should (equal (vc-change-hunk-subset "@@ -1,4 +1,4 @@ f" lines 1 1 nil)
                   "@@ -1,4 +1,3 @@ f\n a\n-b\n c\n d\n"))
    (should (equal (vc-change-hunk-subset "@@ -1,4 +1,4 @@" lines 3 3 t)
                   "@@ -1,3 +1,4 @@\n a\n+B\n C\n d\n"))
    (should-not (vc-change-hunk-subset "@@ -1,4 +1,4 @@" lines 0 0 nil)))
  ;; A no-newline marker goes with its line; an emptied side names the line before.
  (should (equal (vc-change-hunk-subset "@@ -1 +1 @@" '("-x" "\\ No newline at end of file" "+x") 0 0 nil)
                 "@@ -1,1 +0,0 @@\n-x\n\\ No newline at end of file\n"))
  ;; Part of a new file's lines, backward: the old side gets lines from line 1.
  (should (equal (vc-change-hunk-subset "@@ -0,0 +1,2 @@" '("+a" "+b") 1 1 t)
                 "@@ -1,1 +1,2 @@\n a\n+b\n"))
  (should (equal (vc-change--patch-header '(:file "n" :status added) t) "--- a/n\n+++ b/n\n")))

;;;; Against a repository

(defmacro vc-change-tests--with-repo (&rest body)
  "BODY with `root', a repository of one commit (a.txt, b.txt), git
configured only there; views made are killed after."
  (declare (indent 0))
  `(let* ((scratch (make-temp-file "vc-change-" t))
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
           (vc-change-tests--git root "init" "-q")
           (vc-change-tests--git root "config" "user.name" "t")
           (vc-change-tests--git root "config" "user.email" "t@t")
           (vc-change-tests--git root "config" "commit.gpgsign" "false")
           (vc-change-tests--write root "a.txt" "1\n2\n3\n4\n5\n")
           (vc-change-tests--write root "b.txt" "bee\n")
           (vc-change-tests--git root "add" "a.txt" "b.txt")
           (vc-change-tests--git root "commit" "-q" "-m" "one")
           ,@body)
       (dolist (buffer (buffer-list))
         (unless (memq buffer before) (kill-buffer buffer)))
       (delete-directory scratch t))))

(defun vc-change-tests--git (root &rest args)
  "Run git ARGS in ROOT and return its output."
  (with-temp-buffer
    (let ((default-directory root))
      (should (zerop (apply #'call-process "git" nil t nil args)))
      (buffer-string))))

(defun vc-change-tests--write (root file text)
  "Write TEXT to FILE in ROOT."
  (write-region text nil (expand-file-name file root) nil 'silent))

(defun vc-change-tests--settle (&optional buffer)
  "Wait until the change view BUFFER (default this one) has its answers."
  (let ((buffer (or buffer (current-buffer))) (deadline (+ (float-time) 20)))
    (while (and (vc-change-busy-p buffer) (< (float-time) deadline))
      (accept-process-output nil 0.05))
    (should-not (vc-change-busy-p buffer))))

(defun vc-change-tests--shown ()
  "The view's text that shows, invisible text left out."
  (let ((pos (point-min)) (out ""))
    (while (< pos (point-max))
      (let ((next (next-single-property-change pos 'invisible nil (point-max))))
        (unless (invisible-p pos) (setq out (concat out (buffer-substring-no-properties pos next))))
        (setq pos next)))
    out))

(defun vc-change-tests--file (name)
  "The section of file NAME in this view."
  (seq-find (lambda (s) (equal (plist-get (romacs-section-data s) :file) name)) (romacs-sections-roots)))

(defun vc-change-tests--edit (root)
  "Edit a.txt's third line and add c.txt, untracked, in ROOT."
  (vc-change-tests--write root "a.txt" "1\n2\nthree\n4\n5\n")
  (vc-change-tests--write root "c.txt" "sea\n"))

(ert-deftest vc-change-shows-folded-files ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (should (derived-mode-p 'vc-change-mode))
      (vc-change-tests--settle)
      (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :file)) (romacs-sections-roots))
                     '("a.txt" "c.txt")))
      (let ((shown (vc-change-tests--shown)))
        (should (string-match-p "HEAD [[:xdigit:]]\\{7\\} → working tree" shown))
        (should (string-match-p "2 files  \\+1 −1" shown))
        (should (string-match-p " 0/2" shown))
        (should-not (string-match-p "three" shown)))
      ;; Unfolding fetches the patch once; its hunk is a section of its own.
      (let ((a (vc-change-tests--file "a.txt")))
        (romacs-sections-expand a)
        (vc-change-tests--settle)
        (should (string-match-p "^-3\n\\+three$" (vc-change-tests--shown)))
        (should (= (length (romacs-section-children a)) 1))
        (romacs-sections-collapse a)
        (romacs-sections-expand a)
        (should-not (vc-change-busy-p))
        (should (= (length (romacs-section-children a)) 1))))))

(ert-deftest vc-change-expand-all-in-one-call ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (vc-change-tests--write root "b.txt" "bee\nhive\n")
    (let ((each 0) (all 0))
      (advice-add 'vc-git-change-patch :before (lambda (&rest _) (cl-incf each)) '((name . vc-change-tests)))
      (advice-add 'vc-git-change-patches :before (lambda (&rest _) (cl-incf all)) '((name . vc-change-tests)))
      (unwind-protect
          (with-current-buffer (vc-change-show root "HEAD" :worktree)
            (vc-change-tests--settle)
            (romacs-sections-expand-all)
            (vc-change-tests--settle)
            (should (= all 1))
            ;; Only the untracked file, which the one call leaves out, alone.
            (should (= each 1))
            (let ((shown (vc-change-tests--shown)))
              (should (string-match-p "^\\+three$" shown))
              (should (string-match-p "^\\+hive$" shown))
              (should (string-match-p "^\\+sea$" shown))))
        (advice-remove 'vc-git-change-patch 'vc-change-tests)
        (advice-remove 'vc-git-change-patches 'vc-change-tests)))))

(ert-deftest vc-change-reviewed-marks ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (goto-char (romacs-section-start (vc-change-tests--file "a.txt")))
      (vc-change-toggle-reviewed)
      (should (string-match-p " 1/2" (vc-change-tests--shown)))
      ;; On to the next file not reviewed.
      (should (eq (romacs-sections-at) (vc-change-tests--file "c.txt")))
      (should (eq (get-text-property (1+ (romacs-section-start (vc-change-tests--file "a.txt"))) 'romacs-section)
                  (vc-change-tests--file "a.txt")))
      (vc-change-next-unreviewed)
      (should (eq (romacs-sections-at) (vc-change-tests--file "c.txt")))
      (goto-char (romacs-section-start (vc-change-tests--file "a.txt")))
      (vc-change-toggle-reviewed)
      (should (string-match-p " 0/2" (vc-change-tests--shown))))))

(ert-deftest vc-change-refresh-keeps-open-files ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (romacs-sections-expand (vc-change-tests--file "a.txt"))
      (vc-change-tests--settle)
      (vc-change-tests--write root "a.txt" "1\n2\nTHREE\n4\n5\n")
      (vc-change-refresh)
      ;; Asked again before the first answer: only the last one counts.
      (vc-change-refresh)
      (vc-change-tests--settle)
      (let ((shown (vc-change-tests--shown)) (case-fold-search nil))
        (should (string-match-p "^\\+THREE$" shown))
        (should-not (string-match-p "^\\+three$" shown))
        (should (= (length (romacs-sections-roots)) 2))))))

(ert-deftest vc-change-visits-the-source ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (vc-change-tests--git root "commit" "-q" "-am" "two")
    (vc-change-tests--write root "a.txt" "1\n2\nthree\nfour\n5\n")
    ;; The working tree: the file itself, at the added line.
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (romacs-sections-expand (vc-change-tests--file "a.txt"))
      (vc-change-tests--settle)
      (goto-char (point-min))
      (re-search-forward "^\\+four$")
      (vc-change-visit)
      (should (equal buffer-file-name (expand-file-name "a.txt" root)))
      (should (= (line-number-at-pos) 4)))
    ;; A commit: the file as each side has it, at the line.
    (let ((view (vc-change-show root "HEAD~1" "HEAD")))
      (with-current-buffer view
        (vc-change-tests--settle)
        (romacs-sections-expand (vc-change-tests--file "a.txt"))
        (vc-change-tests--settle)
        (goto-char (point-min))
        (re-search-forward "^-3$")
        (vc-change-visit)
        (vc-change-tests--settle view))
      (set-buffer (window-buffer (selected-window)))
      (should (string-match-p "\\`a.txt.~[[:xdigit:]]\\{7\\}~\\'" (buffer-name)))
      (should (= (line-number-at-pos) 3))
      (should (looking-at-p "3$")))))

(ert-deftest vc-change-a-root-commit ()
  (vc-change-tests--with-repo
    (let ((default-directory root))
      (vc-change-show-revision "HEAD")
      (let ((deadline (+ (float-time) 20)))
        (while (and (not (with-current-buffer (window-buffer (selected-window)) (derived-mode-p 'vc-change-mode)))
                    (< (float-time) deadline))
          (accept-process-output nil 0.05)))
      (set-buffer (window-buffer (selected-window)))
      (should (derived-mode-p 'vc-change-mode))
      (vc-change-tests--settle)
      (should (string-match-p "empty tree → [[:xdigit:]]\\{7\\}" (vc-change-tests--shown)))
      (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :status)) (romacs-sections-roots))
                     '(added added))))))

(ert-deftest vc-change-faces-as-lines-show ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (romacs-sections-expand (vc-change-tests--file "a.txt"))
      (vc-change-tests--settle)
      (vc-change--fontify (point-min) (point-max))
      (goto-char (point-min))
      (re-search-forward "^\\+three$")
      (should (eq (get-text-property (line-beginning-position) 'face) 'diff-added))
      (re-search-forward "^ 4$")
      (should (eq (get-text-property (line-beginning-position) 'face) 'diff-context))
      (should (eq (gethash (car (romacs-section-children (vc-change-tests--file "a.txt"))) vc-change--refined)
                  'queued)))))

;; Two files of one name in a commit: each RET shows its own.
(ert-deftest vc-change-visits-files-of-one-name ()
  (vc-change-tests--with-repo
    (make-directory (expand-file-name "x" root))
    (make-directory (expand-file-name "y" root))
    (vc-change-tests--write root "x/f.txt" "in x\n")
    (vc-change-tests--write root "y/f.txt" "in y\n")
    (vc-change-tests--git root "add" "x" "y")
    (vc-change-tests--git root "commit" "-q" "-m" "two")
    (let ((view (vc-change-show root "HEAD~1" "HEAD")) (seen nil))
      (dolist (file '("x/f.txt" "y/f.txt"))
        (with-current-buffer view
          (vc-change-tests--settle)
          (romacs-sections-expand (vc-change-tests--file file))
          (vc-change-tests--settle)
          (goto-char (romacs-section-start (vc-change-tests--file file)))
          (re-search-forward "^\\+in ")
          (vc-change-visit)
          (vc-change-tests--settle view))
        (with-current-buffer (window-buffer (selected-window))
          (push (buffer-string) seen)))
      (should (equal seen '("in y\n" "in x\n"))))))

(ert-deftest vc-change-refines-shown-hunks ()
  (vc-change-tests--with-repo
    (vc-change-tests--write root "a.txt" "1\n2\n3 old word\n4\n5\n")
    (vc-change-tests--git root "commit" "-q" "-am" "two")
    (vc-change-tests--write root "a.txt" "1\n2\n3 new word\n4\n5\n")
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (romacs-sections-expand (vc-change-tests--file "a.txt"))
      (vc-change-tests--settle)
      (vc-change--fontify (point-min) (point-max))
      (vc-change--refine (current-buffer))
      (should-not vc-change--refine-queue)
      (let ((fine (seq-filter (lambda (o) (eq (overlay-get o 'diff-mode) 'fine))
                              (overlays-in (point-min) (point-max)))))
        (should fine)
        (should (seq-some (lambda (o) (equal (buffer-substring (overlay-start o) (overlay-end o)) "new")) fine))))))

;;;; Reverting

(defun vc-change-tests--read (root file)
  "FILE's text in ROOT."
  (with-temp-buffer (insert-file-contents (expand-file-name file root)) (buffer-string)))

(defun vc-change-tests--revert-at (view)
  "Revert at point in VIEW, saying yes, and wait for the view's refresh or
the refusal."
  (let ((generation (buffer-local-value 'vc-change--generation view))
        (refused nil))
    (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) t))
              ((symbol-function 'message)
               (lambda (format &rest args)
                 (let ((text (apply #'format-message format args)))
                   (when (string-prefix-p "Not reverted" text) (setq refused text))))))
      (vc-change-revert)
      (let ((deadline (+ (float-time) 20)))
        (while (and (= generation (buffer-local-value 'vc-change--generation view)) (not refused)
                    (< (float-time) deadline))
          (accept-process-output nil 0.05))))
    (vc-change-tests--settle view)
    refused))

(ert-deftest vc-change-reverts-a-hunk ()
  (vc-change-tests--with-repo
    (vc-change-tests--write root "a.txt" "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n")
    (vc-change-tests--git root "commit" "-q" "-am" "two")
    (vc-change-tests--write root "a.txt" "ONE\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\nTWELVE\n")
    (let ((view (vc-change-show root "HEAD" :worktree)))
      (with-current-buffer view
        (vc-change-tests--settle)
        (romacs-sections-expand (vc-change-tests--file "a.txt"))
        (vc-change-tests--settle)
        (goto-char (point-min))
        (re-search-forward "^\\+TWELVE$")
        (should-not (vc-change-tests--revert-at view))
        (should (equal (vc-change-tests--read root "a.txt")
                       "ONE\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n"))
        ;; Refreshed, the file still open: one hunk left.
        (should (= (length (romacs-section-children (vc-change-tests--file "a.txt"))) 1))))))

(ert-deftest vc-change-reverts-a-file ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (let ((view (vc-change-show root "HEAD" :worktree)))
      (with-current-buffer view
        (vc-change-tests--settle)
        (romacs-sections-expand-all)
        (vc-change-tests--settle)
        ;; A new file reverts away.
        (goto-char (romacs-section-start (vc-change-tests--file "c.txt")))
        (should-not (vc-change-tests--revert-at view))
        (should-not (file-exists-p (expand-file-name "c.txt" root)))
        (goto-char (romacs-section-start (vc-change-tests--file "a.txt")))
        (romacs-sections-expand (vc-change-tests--file "a.txt"))
        (vc-change-tests--settle)
        (should-not (vc-change-tests--revert-at view))
        (should (equal (vc-change-tests--read root "a.txt") "1\n2\n3\n4\n5\n"))
        (should-not (romacs-sections-roots))))))

;; The hunk's block restored by hand, an identical block elsewhere: git
;; would take that one out instead; the view refuses.
(ert-deftest vc-change-revert-only-where-the-hunk-is ()
  (vc-change-tests--with-repo
    (let ((block (lambda (mid) (format "a\nb\nc\n%s\ne\nf\ng\n" mid))))
      (vc-change-tests--write root "a.txt" (concat (funcall block "X") "1\n2\n3\n4\n5\n6\n7\n8\n" (funcall block "NEW")))
      (vc-change-tests--git root "commit" "-q" "-am" "two")
      (vc-change-tests--write root "a.txt" (concat (funcall block "NEW") "1\n2\n3\n4\n5\n6\n7\n8\n" (funcall block "NEW")))
      (let ((view (vc-change-show root "HEAD" :worktree)))
        (with-current-buffer view
          (vc-change-tests--settle)
          (romacs-sections-expand (vc-change-tests--file "a.txt"))
          (vc-change-tests--settle)
          (vc-change-tests--write root "a.txt" (concat (funcall block "X") "1\n2\n3\n4\n5\n6\n7\n8\n" (funcall block "NEW")))
          (goto-char (point-min))
          (re-search-forward "^\\+NEW$")
          (should-error (vc-change-tests--revert-at view) :type 'user-error)
          (should (string-match-p "NEW\ne\nf\ng\n\\'" (vc-change-tests--read root "a.txt"))))))))

(ert-deftest vc-change-revert-refused-when-the-file-moved-on ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (let ((view (vc-change-show root "HEAD" :worktree)))
      (with-current-buffer view
        (vc-change-tests--settle)
        (vc-change-tests--write root "a.txt" "something else\n")
        (goto-char (romacs-section-start (vc-change-tests--file "a.txt")))
        (should-error (vc-change-tests--revert-at view) :type 'user-error)
        (should (equal (vc-change-tests--read root "a.txt") "something else\n"))))
    ;; A commit's change, the file on disk not as the commit has it: git says no.
    (vc-change-tests--git root "commit" "-q" "-am" "two")
    (vc-change-tests--write root "a.txt" "something else again\n")
    (let ((view (vc-change-show root "HEAD~1" "HEAD")))
      (with-current-buffer view
        (vc-change-tests--settle)
        (goto-char (romacs-section-start (vc-change-tests--file "a.txt")))
        (should (string-match-p "\\`Not reverted: .*patch" (vc-change-tests--revert-at view)))
        (should (equal (vc-change-tests--read root "a.txt") "something else again\n"))))))

(ert-deftest vc-change-reverts-renames-binaries-and-modes ()
  (vc-change-tests--with-repo
    (write-region "\0\1\2" nil (expand-file-name "bin.dat" root) nil 'silent)
    (vc-change-tests--write root "run.sh" "echo\n")
    (vc-change-tests--git root "add" "bin.dat" "run.sh")
    (vc-change-tests--git root "commit" "-q" "-m" "two")
    (vc-change-tests--git root "mv" "b.txt" "moved.txt")
    (write-region "\0\1\3" nil (expand-file-name "bin.dat" root) nil 'silent)
    (set-file-modes (expand-file-name "run.sh" root) #o755)
    (vc-change-tests--git root "commit" "-q" "-am" "three")
    ;; What the last commit did, taken back out of the working tree.
    (let ((view (vc-change-show root "HEAD~1" "HEAD")))
      (with-current-buffer view
        (vc-change-tests--settle)
        (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :status)) (romacs-sections-roots))
                       '(modified renamed modified)))
        (dolist (file '("moved.txt" "bin.dat" "run.sh"))
          (goto-char (romacs-section-start (vc-change-tests--file file)))
          (should-not (vc-change-tests--revert-at view)))))
    (should (file-exists-p (expand-file-name "b.txt" root)))
    (should-not (file-exists-p (expand-file-name "moved.txt" root)))
    (should (equal (with-temp-buffer (set-buffer-multibyte nil)
                                     (insert-file-contents-literally (expand-file-name "bin.dat" root))
                                     (buffer-string))
                   "\0\1\2"))
    (should (= (file-modes (expand-file-name "run.sh" root)) #o644))))

(ert-deftest vc-change-patch-paths-are-literal ()
  (vc-change-tests--with-repo
    (vc-change-tests--write root "[id].tsx" "x\n")
    (vc-change-tests--write root "i.tsx" "i\n")
    (vc-change-tests--git root "add" "--" "[id].tsx" "i.tsx")
    (vc-change-tests--git root "commit" "-q" "-m" "two")
    (vc-change-tests--write root "[id].tsx" "x2\n")
    (vc-change-tests--write root "i.tsx" "i2\n")
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (romacs-sections-expand (vc-change-tests--file "[id].tsx"))
      (vc-change-tests--settle)
      (let ((shown (vc-change-tests--shown)))
        (should (string-match-p "^\\+x2$" shown))
        (should-not (string-match-p "^\\+i2$" shown))))))

(ert-deftest vc-change-a-revision-named-as-a-path ()
  (vc-change-tests--with-repo
    (make-directory (expand-file-name "docs" root))
    (vc-change-tests--write root "docs/x" "x\n")
    (vc-change-tests--git root "add" "docs")
    (vc-change-tests--git root "commit" "-q" "-m" "two")
    (vc-change-tests--git root "branch" "docs")
    (vc-change-tests--write root "a.txt" "changed\n")
    (with-current-buffer (vc-change-show root "docs" :worktree)
      (vc-change-tests--settle)
      (should-not vc-change--error)
      (should (vc-change-tests--file "a.txt"))
      (romacs-sections-expand-all)
      (vc-change-tests--settle)
      (should (string-match-p "^\\+changed$" (vc-change-tests--shown))))))

(ert-deftest vc-change-a-moving-branch-is-seen-as-it-was ()
  (vc-change-tests--with-repo
    (let ((first (string-trim (vc-change-tests--git root "rev-parse" "HEAD"))))
      (vc-change-tests--edit root)
      (vc-change-tests--git root "commit" "-q" "-am" "two")
      (let* ((old (string-trim (vc-change-tests--git root "rev-parse" "HEAD")))
             (view (vc-change-show root first "HEAD")))
        (with-current-buffer view
          (vc-change-tests--settle)
          (romacs-sections-expand (vc-change-tests--file "a.txt"))
          (vc-change-tests--settle)
          ;; The branch moves on: a line comes in above.
          (vc-change-tests--write root "a.txt" "0\n1\n2\nthree\n4\n5\n")
          (vc-change-tests--git root "commit" "-q" "-am" "three")
          (goto-char (point-min))
          (re-search-forward "^\\+three$")
          (vc-change-visit)
          (vc-change-tests--settle view))
        (set-buffer (window-buffer (selected-window)))
        (should (equal (buffer-name) (format "a.txt.~%s~" (substring old 0 7))))
        (should (looking-at-p "three$"))))))

(ert-deftest vc-change-reopened-view-drops-the-old-answers ()
  (vc-change-tests--with-repo
    (vc-change-tests--write root "y.txt" "y\n")
    (let* ((first (vc-change-show root "HEAD" :worktree "same title"))
           (generation (buffer-local-value 'vc-change--generation first))
           (second (vc-change-show root nil "HEAD" "same title")))
      (should (eq first second))
      (should (> (buffer-local-value 'vc-change--generation second) generation))
      (with-current-buffer second
        (vc-change-tests--settle)
        (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :file)) (romacs-sections-roots))
                       '("a.txt" "b.txt")))))))

(ert-deftest vc-change-reviewed-files-on-disk-by-fingerprint ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (goto-char (romacs-section-start (vc-change-tests--file "a.txt")))
      (vc-change-toggle-reviewed)
      (goto-char (romacs-section-start (vc-change-tests--file "c.txt")))
      (vc-change-toggle-reviewed)
      (vc-change-refresh)
      (vc-change-tests--settle)
      (should (string-match-p " 2/2" (vc-change-tests--shown)))
      ;; Edited again: unreviewed; the file left alone keeps its mark.
      (vc-change-tests--write root "a.txt" "1\n2\nthree, again\n4\n5\n")
      (vc-change-refresh)
      (vc-change-tests--settle)
      (should (string-match-p " 1/2" (vc-change-tests--shown)))
      (should (vc-change--reviewed-p (romacs-section-data (vc-change-tests--file "c.txt")))))))

(ert-deftest vc-change-reverts-a-hunk-of-crlf-lines ()
  (vc-change-tests--with-repo
    (vc-change-tests--write root "w.txt" "a\r\nb\r\nc\r\n")
    (vc-change-tests--git root "add" "w.txt")
    (vc-change-tests--git root "commit" "-q" "-m" "two")
    (vc-change-tests--write root "w.txt" "a\r\nB\r\nc\r\n")
    (let ((view (vc-change-show root "HEAD" :worktree)))
      (with-current-buffer view
        (vc-change-tests--settle)
        (romacs-sections-expand (vc-change-tests--file "w.txt"))
        (vc-change-tests--settle)
        (goto-char (point-min))
        (re-search-forward "^\\+B")
        (should-not (vc-change-tests--revert-at view))))
    (should (equal (with-temp-buffer (insert-file-contents-literally (expand-file-name "w.txt" root)) (buffer-string))
                   "a\r\nb\r\nc\r\n"))))

(ert-deftest vc-change-revert-checks-the-disk-for-any-target ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (vc-change-tests--git root "commit" "-q" "-am" "two")
    (let ((view (vc-change-show root "HEAD~1" "HEAD")))
      (with-current-buffer view
        (vc-change-tests--settle)
        (romacs-sections-expand (vc-change-tests--file "a.txt"))
        (vc-change-tests--settle)
        ;; Edited after the listing, the hunk's lines still in place.
        (vc-change-tests--write root "a.txt" "1\n2\nthree\n4\n5\n6\n")
        (goto-char (point-min))
        (re-search-forward "^\\+three$")
        (should-error (vc-change-tests--revert-at view) :type 'user-error)
        (should (equal (vc-change-tests--read root "a.txt") "1\n2\nthree\n4\n5\n6\n"))))))

(ert-deftest vc-change-revert-dropped-when-the-view-is-reused ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (let ((view (vc-change-show root "HEAD" :worktree "reused")))
      (with-current-buffer view
        (vc-change-tests--settle)
        (goto-char (romacs-section-start (vc-change-tests--file "a.txt")))
        (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) t)))
          (vc-change-revert)))
      ;; Made again for another change before the patch came.
      (should (eq (vc-change-show root nil "HEAD" "reused") view))
      (vc-change-tests--settle view)
      (let ((deadline (+ (float-time) 1)))
        (while (< (float-time) deadline) (accept-process-output nil 0.05)))
      (should (equal (vc-change-tests--read root "a.txt") "1\n2\nthree\n4\n5\n")))))

(ert-deftest vc-change-views-of-two-roots ()
  (let ((a (vc-change--make :root "/w/one/romacs/" :base "HEAD" :target :worktree))
        (b (vc-change--make :root "/w/two/romacs/" :base "HEAD" :target :worktree)))
    (should-not (equal (vc-change--buffer-name a) (vc-change--buffer-name b)))
    (should (string-match-p "/w/one/romacs" (vc-change--buffer-name a)))))

;;;; How it shows

(ert-deftest vc-change-hunks-indented-and-set-apart ()
  (vc-change-tests--with-repo
    (vc-change-tests--edit root)
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (let ((folded (vc-change-tests--shown)))
        (should (string-match-p "a.txt.*\n.*c.txt" folded)))
      (romacs-sections-expand (vc-change-tests--file "a.txt"))
      (vc-change-tests--settle)
      ;; A blank line after the open file's patch; the folded one stays dense.
      (should (string-match-p "^\\+three\n 4\n 5\n\n.*c.txt" (vc-change-tests--shown)))
      (goto-char (point-min))
      (re-search-forward "^@@ .*@@")
      (should (equal (get-text-property (line-beginning-position) 'line-prefix) "    "))
      (should (eq (get-text-property (line-end-position) 'face) 'vc-change-hunk-heading))
      (re-search-forward "^\\+three$")
      (should (equal (get-text-property (point) 'line-prefix) "    "))
      (should (equal (get-text-property (point) 'wrap-prefix) "    "))
      (should-not (get-text-property (romacs-section-start (vc-change-tests--file "a.txt")) 'line-prefix))
      (should-not (get-text-property (romacs-section-start (vc-change-tests--file "c.txt")) 'line-prefix))
      ;; Display only: copied text, and a hunk's patch, are exact.
      (let ((copied (filter-buffer-substring (line-beginning-position) (line-beginning-position 2))))
        (should (equal copied "+three\n"))
        (should-not (text-property-not-all 0 (length copied) 'line-prefix nil copied))
        (should-not (text-property-not-all 0 (length copied) 'wrap-prefix nil copied)))
      (let ((patch (vc-change--patch-of (romacs-section-data (vc-change-tests--file "a.txt"))
                                        (car (romacs-section-children (vc-change-tests--file "a.txt"))))))
        (unwind-protect
            (with-current-buffer patch
              (should (string-match-p "^@@ -1,5 \\+1,5 @@\n 1\n" (buffer-string))))
          (kill-buffer patch))))))

(ert-deftest vc-change-hunk-heading-names-its-function ()
  (let ((heading (vc-change--hunk-heading "@@ -1,2 +1,3 @@ fn main() {")))
    (should (eq (get-text-property 0 'face heading) 'vc-change-hunk-heading))
    (should (eq (get-text-property (string-search "fn" heading) 'face heading) 'vc-change-hunk-context)))
  (should (eq (get-text-property 0 'face (vc-change--hunk-heading "@@ -1 +1 @@")) 'vc-change-hunk-heading)))

(ert-deftest vc-change-file-icons-by-name ()
  (cl-letf (((symbol-function 'romacs-icons-font-p) (lambda () t)))
    (let ((rust (vc-change--file-heading '(:file "crates/x/src/lib.rs" :status modified :added 1 :deleted 0) 30 1))
          (lisp (vc-change--file-heading '(:file "lisp/vc/vc-change.el" :status modified :added 1 :deleted 0) 30 1)))
      (should (romacs-icons-for-file "lib.rs"))
      (should (string-search (romacs-icons-for-file "lib.rs") rust))
      (should (string-search (romacs-icons-for-file "vc-change.el") lisp))
      (should-not (equal (romacs-icons-for-file "lib.rs") (romacs-icons-for-file "vc-change.el")))
      ;; The status glyph is colored, with no box behind it.
      (let ((at (string-search "M " rust)))
        (should (eq (get-text-property at 'face rust) 'vc-change-modified))))))

(ert-deftest vc-change-colors-code-as-its-mode ()
  (vc-change-tests--with-repo
    (vc-change-tests--write root "x.el" "(setq a 1)\n")
    (vc-change-tests--git root "add" "x.el")
    (vc-change-tests--git root "commit" "-q" "-m" "two")
    (vc-change-tests--write root "x.el" "(setq a 1)\n(defun b () \"doc\")\n")
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (romacs-sections-expand (vc-change-tests--file "x.el"))
      (vc-change-tests--settle)
      (vc-change--fontify (point-min) (point-max))
      (vc-change--refine (current-buffer))
      (goto-char (point-min))
      (re-search-forward "^\\+(defun")
      (let ((faces (ensure-list (get-text-property (- (point) 3) 'face))))
        (should (memq 'font-lock-keyword-face faces))
        (should (memq 'diff-added faces)))
      (search-forward "\"doc")
      (should (memq 'font-lock-doc-face (ensure-list (get-text-property (1- (point)) 'face)))))))

(ert-deftest vc-change-colors-code-a-slice-at-a-time ()
  (vc-change-tests--with-repo
    (vc-change-tests--write root "x.el" "(setq a 1)\n")
    (vc-change-tests--git root "add" "x.el")
    (vc-change-tests--git root "commit" "-q" "-m" "two")
    (vc-change-tests--write root "x.el" (concat "(setq a 1)\n" (mapconcat (lambda (n) (format "(defun f%d ())\n" n))
                                                                         (number-sequence 1 6))))
    (with-current-buffer (vc-change-show root "HEAD" :worktree)
      (vc-change-tests--settle)
      (romacs-sections-expand (vc-change-tests--file "x.el"))
      (vc-change-tests--settle)
      (let* ((vc-change--syntax-slice 2)
             (vc-change-refine nil)
             (keyword-p (lambda (n)
                          (save-excursion
                            (goto-char (point-min))
                            (re-search-forward (format "^\\+(defun f%d" n))
                            (memq 'font-lock-keyword-face
                                  (ensure-list (get-text-property (- (point) 4) 'face))))))
             (job (vc-change--refine-hunk (car (romacs-section-children (vc-change-tests--file "x.el"))))))
        (should (eq (car job) 'syntax))
        ;; One step colors one slice and hands back the rest.
        (setq job (save-excursion (vc-change--syntax-step job)))
        (should (funcall keyword-p 1))
        (should-not (funcall keyword-p 6))
        (while job (setq job (save-excursion (vc-change--syntax-step job))))
        (should (funcall keyword-p 6))
        ;; One hidden buffer per mode, its mode set once.
        (should (eq (vc-change--syntax-buffer 'emacs-lisp-mode) (vc-change--syntax-buffer 'emacs-lisp-mode)))))))

(ert-deftest vc-change-patch-headers ()
  (should (equal (vc-change--patch-header '(:file "a b" :status modified)) "--- a/a b\t\n+++ b/a b\t\n"))
  (should (equal (vc-change--patch-header '(:file "n" :status untracked)) "--- /dev/null\n+++ b/n\n"))
  (should (equal (vc-change--patch-header '(:file "d" :status deleted)) "--- a/d\n+++ /dev/null\n")))

(provide 'vc-change-tests)
;;; vc-change-tests.el ends here
