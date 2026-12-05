;;; vc-git-change-tests.el --- The git backend of change views  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'vc-git)

(defconst vc-git-change-tests--raw-numstat
  (concat
   ":100644 100644 8352675d67aed6625ece79af41c27fdb4ee2e867 1592e5c60f1a460928916dc5681fee1a9bd10868 M\0bin.dat\0"
   ":100644 000000 286c5f5776916d7d7d5849988ca9d83e722cf9c2 0000000000000000000000000000000000000000 D\0gone.txt\0"
   ":100644 120000 c1b0730e0133447badcfd47fd144e254807b06e1 1764325aa997b79e6f74da850facef86261812e1 T\0link\0"
   ":100644 100644 b5660615986901aceae1450e10650892e191f8dc 2019eda923040a79f52fe4bf49e0a106f4f658ae R082\0moved.txt\0renamed.txt\0"
   ":100644 100644 f05367e3b20ebba4db1ac176615bde75d2fc1638 0000000000000000000000000000000000000000 M\0with space.txt\0"
   "-\t-\tbin.dat\0" "0\t1\tgone.txt\0" "1\t1\tlink\0" "1\t0\t\0moved.txt\0renamed.txt\0" "1\t1\twith space.txt\0")
  "`git diff --raw --numstat -z --no-abbrev -M' of a binary edit, a
deletion, a type change, a rename and a path with a space, the last
against the working tree.")

(ert-deftest vc-git-change-records ()
  (let ((records (vc-git--change-records vc-git-change-tests--raw-numstat)))
    (should (equal (mapcar (lambda (r) (plist-get r :file)) records)
                   '("bin.dat" "gone.txt" "link" "renamed.txt" "with space.txt")))
    (should (equal (mapcar (lambda (r) (plist-get r :status)) records)
                   '(modified deleted typechange renamed modified)))
    (let ((bin (nth 0 records)) (gone (nth 1 records)) (moved (nth 3 records)) (space (nth 4 records)))
      (should (plist-get bin :binary))
      (should (equal (list (plist-get gone :added) (plist-get gone :deleted)) '(0 1)))
      (should-not (plist-get gone :new-oid))
      (should (equal (plist-get moved :old) "moved.txt"))
      (should (equal (list (plist-get moved :added) (plist-get moved :deleted)) '(1 0)))
      (should (equal (plist-get moved :new-oid) "2019eda923040a79f52fe4bf49e0a106f4f658ae"))
      (should-not (plist-get space :new-oid)))))

(ert-deftest vc-git-change-untracked ()
  (should (equal (vc-git--change-untracked "a b.txt\0dir/c\0")
                 '((:file "a b.txt" :status untracked :added nil :deleted nil :binary nil)
                   (:file "dir/c" :status untracked :added nil :deleted nil :binary nil)))))

(ert-deftest vc-git-change-args ()
  (should (equal (vc-git--change-args "A" "B") '("A" "B")))
  (should (equal (vc-git--change-args "HEAD" :worktree) '("HEAD")))
  (should (equal (vc-git--change-args "HEAD" :index) '("--cached" "HEAD")))
  (should (equal (vc-git--change-args :index :worktree) nil))
  (should (equal (vc-git--change-args nil "B") (list vc-git--empty-tree "B")))
  (should (equal (vc-git--change-args :worktree "HEAD") '("-R" "HEAD")))
  (should (equal (vc-git--change-args :index "HEAD") '("-R" "--cached" "HEAD"))))

(defconst vc-git-change-tests--patches
  "diff --git a/bin.dat b/bin.dat
index 8352675..1592e5c 100644
Binary files a/bin.dat and b/bin.dat differ
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 286c5f5..0000000
--- a/gone.txt
+++ /dev/null
@@ -1 +0,0 @@
-gone
diff --git a/link b/link
deleted file mode 100644
index c1b0730..0000000
--- a/link
+++ /dev/null
@@ -1 +0,0 @@
-x
\\ No newline at end of file
diff --git a/link b/link
new file mode 120000
index 0000000..1764325
--- /dev/null
+++ b/link
@@ -0,0 +1 @@
+keep.txt
\\ No newline at end of file
diff --git a/moved.txt b/renamed.txt
similarity index 82%
rename from moved.txt
rename to renamed.txt
index b566061..2019eda 100644
--- a/moved.txt
+++ b/renamed.txt
@@ -4,3 +4,4 @@ three
 four
+seven
diff --git a/with space.txt b/with space.txt
index f05367e..ae138b0 100644
--- a/with space.txt\t
+++ b/with space.txt\t
@@ -1 +1 @@
-sp
+sp2
diff --git \"a/tab\\there\" \"b/tab\\there\"
old mode 100644
new mode 100755
"
  "`git diff' of the files above, and a mode change of a quoted path.")

(ert-deftest vc-git-change-patch-spans ()
  (with-temp-buffer
    (insert vc-git-change-tests--patches)
    (let ((spans (vc-git--patch-spans)))
      (should (equal (mapcar #'car spans)
                     '("bin.dat" "gone.txt" "link" "renamed.txt" "with space.txt" "tab\there")))
      ;; A type change's two patches are the file's one span.
      (let ((link (cdr (assoc "link" spans))))
        (should (string-match-p "deleted file mode" (buffer-substring (car link) (cdr link))))
        (should (string-match-p "^\\+keep.txt" (buffer-substring (car link) (cdr link)))))
      (should (= (cddr (car (last spans))) (point-max))))))

(ert-deftest vc-git-change-only-its-own-patch ()
  (let ((out (generate-new-buffer " *patch*")) got)
    (unwind-protect
        (progn
          (with-current-buffer out (insert vc-git-change-tests--patches))
          (funcall (vc-git--change-only "keep.txt" (lambda (b e) (setq got (list (and b (with-current-buffer b (buffer-string))) e))))
                   out nil)
          (should-not (car got))
          (should (string-match-p "not in this change" (cadr got)))
          (with-current-buffer out (widen))
          (funcall (vc-git--change-only "gone.txt" (lambda (b e) (setq got (list (and b (with-current-buffer b (buffer-string))) e))))
                   out nil)
          (should (string-prefix-p "diff --git a/gone.txt" (car got)))
          (should-not (string-match-p "link" (car got))))
      (kill-buffer out))))

;;;; Against a repository

(defmacro vc-git-change-tests--with-repo (&rest body)
  "BODY with `root', a fresh repository, and git configured only there."
  (declare (indent 0))
  `(let* ((scratch (make-temp-file "vc-change-" t))
          (root (file-name-as-directory (expand-file-name "repo" scratch)))
          (process-environment
           (append (list (concat "HOME=" scratch)
                         (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" scratch))
                         "GIT_CONFIG_NOSYSTEM=1")
                   process-environment)))
     (unwind-protect
         (progn
           (make-directory root)
           (vc-git-change-tests--git root "init" "-q")
           (vc-git-change-tests--git root "config" "user.name" "t")
           (vc-git-change-tests--git root "config" "user.email" "t@t")
           (vc-git-change-tests--git root "config" "commit.gpgsign" "false")
           ,@body)
       (delete-directory scratch t))))

(defun vc-git-change-tests--git (root &rest args)
  "Run git ARGS in ROOT and return its output."
  (with-temp-buffer
    (let ((default-directory root))
      (should (zerop (apply #'call-process "git" nil t nil args)))
      (buffer-string))))

(defun vc-git-change-tests--write (root file text)
  "Write TEXT to FILE in ROOT."
  (write-region text nil (expand-file-name file root) nil 'silent))

(defun vc-git-change-tests--await (start)
  "Call START with a callback, wait for it, and return the values it got."
  (let ((got :none) (deadline (+ (float-time) 20)))
    (funcall start (lambda (&rest values) (setq got values)))
    (while (and (eq got :none) (< (float-time) deadline))
      (accept-process-output nil 0.05))
    (should-not (eq got :none))
    got))

(ert-deftest vc-git-change-files-and-patches ()
  (vc-git-change-tests--with-repo
    (vc-git-change-tests--write root "a.txt" "one\n")
    (vc-git-change-tests--git root "add" "a.txt")
    (vc-git-change-tests--git root "commit" "-q" "-m" "one")
    (vc-git-change-tests--write root "a.txt" "one\ntwo\n")
    (vc-git-change-tests--write root "new.txt" "fresh\n")
    (pcase-let ((`(,files ,error) (vc-git-change-tests--await
                                   (lambda (k) (vc-git-change-files root "HEAD" :worktree k)))))
      (should-not error)
      (should (equal (mapcar (lambda (f) (list (plist-get f :file) (plist-get f :status) (plist-get f :added)))
                             files)
                     '(("a.txt" modified 1) ("new.txt" untracked nil))))
      (let ((patch nil))
        (vc-git-change-tests--await
         (lambda (k) (vc-git-change-patch root "HEAD" :worktree (cadr files)
                                          (lambda (out error) (setq patch (and out (with-current-buffer out (buffer-string))))
                                            (funcall k error)))))
        (should (string-match-p "^\\+fresh$" patch))))
    (pcase-let ((`(,ids ,error) (vc-git-change-tests--await
                                 (lambda (k) (vc-git-change-parent root "HEAD" k)))))
      (should-not error)
      (should (= (length (car ids)) 40))
      (should-not (cadr ids))
      (pcase-let ((`(,base ,error) (vc-git-change-tests--await
                                    (lambda (k) (vc-git-change-merge-base root "HEAD" "HEAD" k)))))
        (should-not error)
        (should (equal base (car ids))))
      (vc-git-change-tests--git root "tag" "v1")
      (pcase-let ((`(,names ,error) (vc-git-change-tests--await
                                     (lambda (k) (vc-git-change-revisions root k)))))
        (should-not error)
        (should (equal (car names) "HEAD"))
        (should (member "v1" names))))))

(provide 'vc-git-change-tests)
;;; vc-git-change-tests.el ends here
