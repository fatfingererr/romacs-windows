;;; vc-ops-tests.el --- Branch, history, stash and remote operations  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; Every command runs real git in a repository made under a scratch
;; directory, its remote a bare repository beside it (file paths, no
;; network); HOME and the global config point there too.

(require 'ert)
(require 'cl-lib)
(require 'vc-git)
(require 'vc-ops)
(require 'vc-status)
(require 'vc-log-graph)
(require 'vc-review)

(defvar vc-ops-tests--scratch nil "The scratch directory of the test running.")

(defmacro vc-ops-tests--with-repo (&rest body)
  "BODY in `root', a clone of `origin', a bare repository; `root' has one
pushed commit (a.txt) on main, tracking origin/main.  `default-directory'
is `root'; buffers made are killed after."
  (declare (indent 0))
  `(let* ((scratch (file-name-as-directory (file-truename (make-temp-file "vc-ops-" t))))
          (vc-ops-tests--scratch scratch)
          (origin (expand-file-name "origin.git" scratch))
          (root (file-name-as-directory (expand-file-name "repo" scratch)))
          (process-environment
           (append (list (concat "HOME=" scratch)
                         (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" scratch))
                         "GIT_CONFIG_NOSYSTEM=1")
                   process-environment))
          (before (buffer-list)))
     (unwind-protect
         (save-window-excursion
           (vc-ops-tests--git scratch "config" "--global" "user.name" "t")
           (vc-ops-tests--git scratch "config" "--global" "user.email" "t@t")
           (vc-ops-tests--git scratch "config" "--global" "commit.gpgsign" "false")
           (vc-ops-tests--git scratch "config" "--global" "tag.gpgsign" "false")
           (vc-ops-tests--git scratch "config" "--global" "init.defaultBranch" "main")
           (vc-ops-tests--git scratch "init" "-q" "--bare" origin)
           (vc-ops-tests--git scratch "clone" "-q" origin root)
           (vc-ops-tests--commit root "a.txt" "one\n" "one")
           (vc-ops-tests--git root "push" "-q" "-u" "origin" "main")
           (let ((default-directory root)) ,@body))
       (clrhash vc-ops--running)
       (dolist (buffer (buffer-list))
         (unless (or (memq buffer before) (not (buffer-live-p buffer)))
           (with-current-buffer buffer (set-buffer-modified-p nil))
           (let ((kill-buffer-query-functions nil)) (kill-buffer buffer))))
       (delete-directory scratch t))))

(defun vc-ops-tests--git (directory &rest args)
  "Run git ARGS in DIRECTORY; return its output trimmed, or fail the test."
  (with-temp-buffer
    (let ((default-directory (file-name-as-directory directory)))
      (unless (zerop (apply #'call-process "git" nil t nil args))
        (ert-fail (format "git %S: %s" args (buffer-string))))
      (string-trim (buffer-string)))))

(defun vc-ops-tests--commit (directory file text message)
  "Write TEXT to FILE in DIRECTORY and commit it with MESSAGE."
  (write-region text nil (expand-file-name file directory) nil 'silent)
  (vc-ops-tests--git directory "add" file)
  (vc-ops-tests--git directory "commit" "-q" "-m" message))

(defun vc-ops-tests--write (directory file text)
  "Write TEXT to FILE in DIRECTORY."
  (write-region text nil (expand-file-name file directory) nil 'silent))

(defun vc-ops-tests--read (directory file)
  "FILE's text in DIRECTORY."
  (with-temp-buffer (insert-file-contents (expand-file-name file directory)) (buffer-string)))

(defun vc-ops-tests--wait (root)
  "Wait until no operation runs in ROOT's repository."
  (let ((deadline (+ (float-time) 30)))
    (while (and (vc-ops-busy-p root) (< (float-time) deadline))
      (accept-process-output nil 0.05))
    (should-not (vc-ops-busy-p root))))

(defvar vc-ops-tests--questions nil "The questions the last `vc-ops-tests--do' asked.")

(defun vc-ops-tests--do (answer command &rest args)
  "Call COMMAND with ARGS in `default-directory', answering ANSWER to each
question, and wait for it to end; return its failure message, else nil.
Refuses to run anywhere but under the test's scratch directory."
  (should (string-prefix-p vc-ops-tests--scratch (expand-file-name default-directory)))
  (should (string-prefix-p vc-ops-tests--scratch (vc-ops-root)))
  (setq vc-ops-tests--questions nil)
  (let ((failed nil) (root (vc-ops-root)))
    (cl-letf (((symbol-function 'y-or-n-p) (lambda (question) (push question vc-ops-tests--questions) answer))
              ((symbol-function 'message)
               (lambda (format &rest args)
                 (when format
                   (let ((text (apply #'format-message format args)))
                     (when (string-prefix-p "Not " text) (setq failed text)))))))
      (apply command args)
      (vc-ops-tests--wait root))
    failed))

(defun vc-ops-tests--head (directory &optional revision)
  "The commit REVISION (default HEAD) names in DIRECTORY."
  (vc-ops-tests--git directory "rev-parse" (or revision "HEAD")))

(defun vc-ops-tests--branch (directory)
  "The branch checked out in DIRECTORY."
  (vc-ops-tests--git directory "symbolic-ref" "--short" "HEAD"))

(defun vc-ops-tests--branches (directory)
  "DIRECTORY's local branches."
  (split-string (vc-ops-tests--git directory "for-each-ref" "--format=%(refname:short)" "refs/heads") "\n" t))

;;;; The machinery

(ert-deftest vc-ops-runs-one-operation-per-repository ()
  (vc-ops-tests--with-repo
    (let ((finish nil))
      (vc-ops-run root "Waiting" "waited" (lambda (f) (setq finish f)))
      (should (equal (vc-ops-busy-p root) "Waiting"))
      ;; Another worktree of the same repository is the same repository.
      (vc-ops-tests--git root "worktree" "add" "-q" "-b" "side" (expand-file-name "side" scratch))
      (should (vc-ops-busy-p (expand-file-name "side/" scratch)))
      (should-error (vc-ops-run root "Again" "again" #'ignore) :type 'user-error)
      (funcall finish nil)
      (should-not (vc-ops-busy-p root))
      ;; A START that signals frees the repository.
      (vc-ops-run root "Failing" "failed" (lambda (_) (error "Boom")))
      (should-not (vc-ops-busy-p root)))))

(ert-deftest vc-ops-backend-reads-branches ()
  (should (equal (vc-git-ops-parse-branches
                  (concat "refs/heads/main\0origin/main\0/w\0*\0 0 0\n"
                          "refs/remotes/origin/HEAD\0\0\0 \0\n"
                          "refs/remotes/origin/main\0\0\0 \0\n"
                          "refs/heads/x\0\0\0 \0003 1\n"))
                 '((:name "main" :remote nil :upstream "origin/main" :worktree "/w" :current t :ahead 0)
                   (:name "origin/main" :remote t :upstream nil :worktree nil :current nil :ahead 0)
                   (:name "x" :remote nil :upstream nil :worktree nil :current nil :ahead 3)))))

;;;; Branches and worktrees

(ert-deftest vc-ops-checkout-a-branch-and-a-remote-one ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "branch" "local")
    (should-not (vc-ops-tests--do t #'vc-ops-checkout "local"))
    (should (equal (vc-ops-tests--branch root) "local"))
    ;; A branch only the remote has becomes a local one tracking it.
    (let ((other (expand-file-name "other" scratch)))
      (vc-ops-tests--git scratch "clone" "-q" origin other)
      (vc-ops-tests--git other "push" "-q" "origin" "HEAD:refs/heads/theirs")
      (vc-ops-tests--git root "fetch" "-q")
      (should-not (vc-ops-tests--do t #'vc-ops-checkout "origin/theirs"))
      (should (equal (vc-ops-tests--branch root) "theirs"))
      (should (equal (vc-ops-tests--git root "rev-parse" "--abbrev-ref" "@{upstream}") "origin/theirs")))))

(ert-deftest vc-ops-create-branches ()
  (vc-ops-tests--with-repo
    (let ((first (vc-ops-tests--head root)))
      (vc-ops-tests--commit root "a.txt" "two\n" "two")
      (should-not (vc-ops-tests--do t #'vc-ops-branch-create "old" first))
      (should (equal (vc-ops-tests--head root "old") first))
      (should (equal (vc-ops-tests--branch root) "main"))
      (should-not (vc-ops-tests--do t #'vc-ops-branch-create-checkout "new" "main"))
      (should (equal (vc-ops-tests--branch root) "new")))))

(ert-deftest vc-ops-rename-a-branch ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "branch" "before")
    (should-not (vc-ops-tests--do t #'vc-ops-branch-rename "before" "after"))
    (should (member "after" (vc-ops-tests--branches root)))
    (should-not (member "before" (vc-ops-tests--branches root)))))

(ert-deftest vc-ops-delete-branches ()
  (vc-ops-tests--with-repo
    ;; Merged: deleted without a question.
    (vc-ops-tests--git root "branch" "merged")
    (should-not (vc-ops-tests--do t #'vc-ops-branch-delete "merged"))
    (should-not vc-ops-tests--questions)
    (should-not (member "merged" (vc-ops-tests--branches root)))
    ;; Unmerged: asked, kept on no, deleted on yes.
    (vc-ops-tests--git root "checkout" "-q" "-b" "ahead")
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (vc-ops-tests--git root "checkout" "-q" "main")
    (vc-ops-tests--do nil #'vc-ops-branch-delete "ahead")
    (should (string-match-p "ahead has 1 commits HEAD lacks" (car vc-ops-tests--questions)))
    (should (member "ahead" (vc-ops-tests--branches root)))
    (should-not (vc-ops-tests--do t #'vc-ops-branch-delete "ahead"))
    (should-not (member "ahead" (vc-ops-tests--branches root)))
    ;; Checked out in a worktree: refused, pointing at the worktree.
    (vc-ops-tests--git root "worktree" "add" "-q" "-b" "busy" (expand-file-name "busy" scratch))
    (should (string-match-p "remove that worktree first" (vc-ops-tests--do t #'vc-ops-branch-delete "busy")))
    (should (member "busy" (vc-ops-tests--branches root)))))

(ert-deftest vc-ops-set-a-branch-upstream ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "branch" "loose")
    (should-not (vc-ops-tests--do t #'vc-ops-branch-set-upstream "loose" "origin/main"))
    (should (equal (vc-ops-tests--git root "rev-parse" "--abbrev-ref" "loose@{upstream}") "origin/main"))))

(ert-deftest vc-ops-add-visit-and-remove-worktrees ()
  (vc-ops-tests--with-repo
    (let ((fresh (expand-file-name "fresh" scratch)) (old (expand-file-name "old" scratch)))
      (should-not (vc-ops-tests--do t #'vc-ops-worktree-add fresh "fresh" t))
      (should (equal (vc-ops-tests--branch fresh) "fresh"))
      (vc-ops-tests--git root "branch" "existing")
      (should-not (vc-ops-tests--do t #'vc-ops-worktree-add old "existing"))
      (should (equal (vc-ops-tests--branch old) "existing"))
      (let ((status (vc-ops-worktree-visit old)))
        (should (eq (buffer-local-value 'major-mode status) 'vc-status-mode))
        (should (equal (buffer-local-value 'default-directory status) (file-name-as-directory old))))
      ;; A clean one: asked plainly.  A changed one: asked with its count.
      (should-not (vc-ops-tests--do t #'vc-ops-worktree-remove fresh))
      (should (equal vc-ops-tests--questions (list (format "Remove worktree %s? " (abbreviate-file-name fresh)))))
      (should-not (file-exists-p fresh))
      (vc-ops-tests--write old "a.txt" "changed\n")
      (vc-ops-tests--write old "new.txt" "new\n")
      (vc-ops-tests--do nil #'vc-ops-worktree-remove old)
      (should (string-match-p "has 2 changed files" (car vc-ops-tests--questions)))
      (should (file-exists-p old))
      (should-not (vc-ops-tests--do t #'vc-ops-worktree-remove old))
      (should-not (file-exists-p old))
      (should-error (vc-ops-worktree-remove root) :type 'user-error))))

;;;; Merge, rebase, pick, revert

(ert-deftest vc-ops-merge-fast-forward-no-ff-and-squash ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "checkout" "-q" "-b" "feat")
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (vc-ops-tests--git root "checkout" "-q" "main")
    (should-not (vc-ops-tests--do t #'vc-ops-merge "feat"))
    (should (equal (vc-ops-tests--head root) (vc-ops-tests--head root "feat")))
    (vc-ops-tests--git root "reset" "-q" "--hard" "HEAD~1")
    (let ((vc-ops-merge-no-ff t))
      (should-not (vc-ops-tests--do t #'vc-ops-merge "feat")))
    (should (= 3 (length (split-string (vc-ops-tests--git root "rev-list" "--parents" "-1" "HEAD")))))
    (vc-ops-tests--git root "reset" "-q" "--hard" "HEAD~1")
    (should-not (vc-ops-tests--do t #'vc-ops-merge-squash "feat"))
    (should (equal (vc-ops-tests--git root "diff" "--cached" "--name-only") "b.txt"))))

(defun vc-ops-tests--diverge (root)
  "Make branch side in ROOT change a.txt one way, main another."
  (vc-ops-tests--git root "checkout" "-q" "-b" "side")
  (vc-ops-tests--commit root "a.txt" "side\n" "side")
  (vc-ops-tests--git root "checkout" "-q" "main")
  (vc-ops-tests--commit root "a.txt" "main\n" "main"))

(ert-deftest vc-ops-merge-conflict-shows-in-status-then-continue-and-abort ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--diverge root)
    (should (string-match-p "output" (vc-ops-tests--do t #'vc-ops-merge "side")))
    ;; Its whole output, both streams, in a buffer of its own.
    (should (string-match-p "CONFLICT" (with-current-buffer (format "*vc-ops: %s*" (abbreviate-file-name (directory-file-name root)))
                                         (buffer-string))))
    (should (eq (vc-ops-operation root) 'merge))
    (let ((status (vc-status root)))
      (with-current-buffer status
        (let ((deadline (+ (float-time) 20)))
          (while (and (or (vc-change-busy-p) (not vc-status--data)) (< (float-time) deadline)) (accept-process-output nil 0.05)))
        (goto-char (point-min))
        (should (search-forward "Merge in progress" nil t))
        (should (string-match-p "m c continue · m a abort" (buffer-substring-no-properties (pos-bol) (pos-eol))))))
    (should-not (vc-ops-tests--do t #'vc-ops-abort))
    (should-not (vc-ops-operation root))
    (should (equal (vc-ops-tests--read root "a.txt") "main\n"))
    (vc-ops-tests--do t #'vc-ops-merge "side")
    (vc-ops-tests--write root "a.txt" "both\n")
    (vc-ops-tests--git root "add" "a.txt")
    (should-not (vc-ops-tests--do t #'vc-ops-continue))
    (should-not (vc-ops-operation root))
    (should (= 3 (length (split-string (vc-ops-tests--git root "rev-list" "--parents" "-1" "HEAD")))))
    (should-error (vc-ops-continue) :type 'user-error)))

(ert-deftest vc-ops-rebase-onto-upstream-and-skip ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "checkout" "-q" "-b" "feat")
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (vc-ops-tests--git root "checkout" "-q" "main")
    (vc-ops-tests--commit root "c.txt" "c\n" "c")
    (vc-ops-tests--git root "checkout" "-q" "feat")
    (should-not (vc-ops-tests--do t #'vc-ops-rebase "main"))
    (should (equal (vc-ops-tests--git root "rev-parse" "HEAD~1") (vc-ops-tests--head root "main")))
    ;; Onto the upstream: main tracks origin/main, which moved on.
    (vc-ops-tests--git root "checkout" "-q" "main")
    (vc-ops-tests--git root "push" "-q" "origin" "main")
    (vc-ops-tests--git root "reset" "-q" "--hard" "HEAD~1")
    (vc-ops-tests--commit root "d.txt" "d\n" "d")
    (should-not (vc-ops-tests--do t #'vc-ops-rebase-upstream))
    (should (equal (vc-ops-tests--git root "rev-parse" "HEAD~1") (vc-ops-tests--head root "origin/main")))
    ;; A conflict stops it; skip drops the commit.
    (vc-ops-tests--git root "checkout" "-q" "-b" "clash" "HEAD~1")
    (vc-ops-tests--commit root "a.txt" "clash\n" "clash")
    (vc-ops-tests--git root "checkout" "-q" "main")
    (vc-ops-tests--commit root "a.txt" "mine\n" "mine")
    (vc-ops-tests--git root "checkout" "-q" "clash")
    (should (vc-ops-tests--do t #'vc-ops-rebase "main"))
    (should (eq (vc-ops-operation root) 'rebase))
    (should-not (vc-ops-tests--do t #'vc-ops-skip))
    (should-not (vc-ops-operation root))
    (should (equal (vc-ops-tests--head root) (vc-ops-tests--head root "main")))))

(ert-deftest vc-ops-rebase-folds-fixups ()
  (vc-ops-tests--with-repo
    (let ((base (vc-ops-tests--head root)))
      (vc-ops-tests--commit root "b.txt" "b\n" "add b")
      (vc-ops-tests--commit root "c.txt" "c\n" "add c")
      (vc-ops-tests--write root "b.txt" "b fixed\n")
      (vc-ops-tests--git root "commit" "-q" "-a" "--fixup" "HEAD~1")
      (should-not (vc-ops-tests--do t #'vc-ops-rebase-autosquash base))
      (should (equal (vc-ops-tests--git root "log" "--format=%s" (concat base "..HEAD")) "add c\nadd b"))
      (should (equal (vc-ops-tests--git root "show" "HEAD~1:b.txt") "b fixed")))))

(ert-deftest vc-ops-cherry-pick-a-commit-and-a-range ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "checkout" "-q" "-b" "feat")
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (vc-ops-tests--commit root "c.txt" "c\n" "c")
    (vc-ops-tests--commit root "d.txt" "d\n" "d")
    (vc-ops-tests--git root "checkout" "-q" "main")
    (should-not (vc-ops-tests--do t #'vc-ops-cherry-pick (vc-ops-tests--head root "feat~2")))
    (should (equal (vc-ops-tests--git root "log" "-1" "--format=%s") "b"))
    ;; A marked range: the commits after its base up to its tip.
    (should-not (vc-ops-tests--do t #'vc-ops-cherry-pick (vc-ops-tests--head root "feat") (vc-ops-tests--head root "feat~2")))
    (should (equal (vc-ops-tests--git root "log" "-3" "--format=%s") "d\nc\nb"))))

(ert-deftest vc-ops-revert-a-commit ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (should-not (vc-ops-tests--do t #'vc-ops-revert (vc-ops-tests--head root)))
    (should-not (file-exists-p (expand-file-name "b.txt" root)))
    (should (string-prefix-p "Revert" (vc-ops-tests--git root "log" "-1" "--format=%s")))))

(ert-deftest vc-ops-pick-and-revert-take-the-log-s-point-and-range ()
  (vc-ops-tests--with-repo
    (with-temp-buffer
      (setq default-directory root)
      (setq-local vc-ops-revision-function (lambda () "abc"))
      (should (equal (vc-ops--picked "Pick: ") '("abc" nil)))
      (setq-local vc-ops-range-function (lambda () '("base" . "tip")))
      (should (equal (vc-ops--picked "Pick: ") '("tip" "base"))))))

;;;; Reset and tags

(ert-deftest vc-ops-reset-soft-mixed-and-hard ()
  (vc-ops-tests--with-repo
    (let ((first (vc-ops-tests--head root)))
      (vc-ops-tests--commit root "b.txt" "b\n" "b")
      (should-not (vc-ops-tests--do t #'vc-ops-reset-soft first))
      (should (equal (vc-ops-tests--head root) first))
      (should (equal (vc-ops-tests--git root "diff" "--cached" "--name-only") "b.txt"))
      (vc-ops-tests--git root "commit" "-q" "-m" "b again")
      (should-not (vc-ops-tests--do t #'vc-ops-reset-mixed first))
      (should (equal (vc-ops-tests--git root "status" "--porcelain") "?? b.txt"))
      (vc-ops-tests--git root "add" "b.txt")
      (vc-ops-tests--git root "commit" "-q" "-m" "b third")
      (vc-ops-tests--write root "a.txt" "dirty\n")
      ;; Hard: asked with the files that lose their changes; no keeps them.
      (vc-ops-tests--do nil #'vc-ops-reset-hard first)
      (should (string-match-p "losing the changes of 1 files" (car vc-ops-tests--questions)))
      (should (equal (vc-ops-tests--read root "a.txt") "dirty\n"))
      (should-not (vc-ops-tests--do t #'vc-ops-reset-hard first))
      (should (equal (vc-ops-tests--head root) first))
      (should (equal (vc-ops-tests--read root "a.txt") "one\n")))))

(ert-deftest vc-ops-tag-annotate-and-delete ()
  (vc-ops-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-tag "light" "HEAD"))
    (should (equal (vc-ops-tests--git root "cat-file" "-t" "light") "commit"))
    (should-not (vc-ops-tests--do t #'vc-ops-tag-annotated "heavy" "HEAD" "A release"))
    (should (equal (vc-ops-tests--git root "cat-file" "-t" "heavy") "tag"))
    (should-not (vc-ops-tests--do t #'vc-ops-tag-delete "light"))
    (should (equal (vc-ops-tests--git root "tag") "heavy"))))

;;;; Stashes

(ert-deftest vc-ops-stash-push-variants ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--write root "a.txt" "changed\n")
    (vc-ops-tests--write root "new.txt" "new\n")
    (should-not (vc-ops-tests--do t #'vc-ops-stash "plain"))
    (should (equal (vc-ops-tests--git root "status" "--porcelain") "?? new.txt"))
    (let ((vc-ops-stash-untracked t))
      (should-not (vc-ops-tests--do t #'vc-ops-stash nil)))
    (should (equal (vc-ops-tests--git root "status" "--porcelain") ""))
    ;; Only the staged; then all but the staged, which stay.
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (vc-ops-tests--write root "a.txt" "staged\n")
    (vc-ops-tests--git root "add" "a.txt")
    (vc-ops-tests--write root "b.txt" "b unstaged\n")
    (should-not (vc-ops-tests--do t #'vc-ops-stash-staged "staged only"))
    (should (equal (vc-ops-tests--read root "a.txt") "one\n"))
    (should (equal (vc-ops-tests--read root "b.txt") "b unstaged\n"))
    (vc-ops-tests--write root "a.txt" "again\n")
    (vc-ops-tests--git root "add" "a.txt")
    (should-not (vc-ops-tests--do t #'vc-ops-stash-unstaged "keep index"))
    (should (equal (vc-ops-tests--git root "diff" "--cached" "--name-only") "a.txt"))
    (should (equal (vc-ops-tests--read root "a.txt") "again\n"))
    (should (equal (vc-ops-tests--read root "b.txt") "b\n"))
    (should (= 4 (length (split-string (vc-ops-tests--git root "stash" "list") "\n" t))))))

(ert-deftest vc-ops-stash-pop-apply-drop-and-show ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--write root "a.txt" "first\n")
    (vc-ops-tests--git root "stash" "push" "-q" "-m" "first")
    (vc-ops-tests--write root "a.txt" "second\n")
    (vc-ops-tests--git root "stash" "push" "-q" "-m" "second")
    (should-not (vc-ops-tests--do t #'vc-ops-stash-apply "stash@{1}"))
    (should (equal (vc-ops-tests--read root "a.txt") "first\n"))
    (should (= 2 (length (split-string (vc-ops-tests--git root "stash" "list") "\n" t))))
    (vc-ops-tests--git root "checkout" "--" "a.txt")
    (should-not (vc-ops-tests--do t #'vc-ops-stash-pop "stash@{0}"))
    (should (equal (vc-ops-tests--read root "a.txt") "second\n"))
    (should (string-match-p "first" (vc-ops-tests--git root "stash" "list")))
    (should-not (vc-ops-tests--do t #'vc-ops-stash-drop "stash@{0}"))
    (should (equal (vc-ops-tests--git root "stash" "list") ""))
    ;; Show: the change view of the stash from the commit it was made on.
    (vc-ops-tests--git root "stash" "push" "-q" "-m" "shown")
    (let ((shown nil))
      (cl-letf (((symbol-function 'vc-change-show) (lambda (root base target &optional title) (setq shown (list root base target title)))))
        (vc-ops-stash-show "stash@{0}")
        (let ((deadline (+ (float-time) 20)))
          (while (and (not shown) (< (float-time) deadline)) (accept-process-output nil 0.05))))
      (should (equal (nth 2 shown) (vc-ops-tests--head root "stash@{0}")))
      (should (equal (nth 1 shown) (vc-ops-tests--head root "stash@{0}^"))))))

(ert-deftest vc-ops-stash-at-point-in-status ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--write root "a.txt" "first\n")
    (vc-ops-tests--git root "stash" "push" "-q" "-m" "first")
    (let ((status (vc-status root)))
      (with-current-buffer status
        (let ((deadline (+ (float-time) 20)))
          (while (and (or (vc-change-busy-p) (not vc-status--data)) (< (float-time) deadline)) (accept-process-output nil 0.05)))
        (goto-char (romacs-section-start (car (romacs-section-children (vc-status--find 'stashes)))))
        (should (equal (vc-ops--read-stash "Pop: ") "stash@{0}"))
        ;; A stash is no commit to merge, reset or rebase onto.
        (should-not (vc-ops-revision-at-point))))))

(defun vc-ops-tests--choose (choice)
  "A `completing-read' answering CHOICE once the names offered, which
come from the backend as the prompt shows, hold it."
  (lambda (_prompt collection &optional _predicate _require-match _initial-input _hist _def _inherit-input-method)
    (let ((deadline (+ (float-time) 20)))
      (while (and (not (member choice (all-completions "" collection))) (< (float-time) deadline))
        (accept-process-output nil 0.05)))
    (should (member choice (all-completions "" collection)))
    choice))

(ert-deftest vc-ops-prompts-complete-names-as-they-come ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "branch" "gone")
    (vc-ops-tests--git root "checkout" "-q" "-b" "feat")
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (vc-ops-tests--git root "checkout" "-q" "main")
    (cl-letf (((symbol-function 'completing-read) (vc-ops-tests--choose "gone")))
      (should-not (vc-ops-tests--do t #'call-interactively #'vc-ops-branch-delete)))
    (should-not (member "gone" (vc-ops-tests--branches root)))
    (cl-letf (((symbol-function 'completing-read) (vc-ops-tests--choose "feat")))
      (should-not (vc-ops-tests--do t #'call-interactively #'vc-ops-merge)))
    (should (equal (vc-ops-tests--head root) (vc-ops-tests--head root "feat")))
    (vc-ops-tests--write root "a.txt" "stashed\n")
    (vc-ops-tests--git root "stash" "push" "-q")
    (cl-letf (((symbol-function 'completing-read) (vc-ops-tests--choose "stash@{0}")))
      (should-not (vc-ops-tests--do t #'call-interactively #'vc-ops-stash-pop)))
    (should (equal (vc-ops-tests--read root "a.txt") "stashed\n"))))

(ert-deftest vc-ops-merge-and-rebase-ask-offering-the-branch-at-point ()
  (vc-ops-tests--with-repo
    (with-temp-buffer
      (setq default-directory root)
      (setq-local vc-ops-revision-function (lambda () "abc1234")
                  vc-ops-name-function (lambda () "feat"))
      (let (offered)
        (cl-letf (((symbol-function 'completing-read)
                   (lambda (_prompt _collection &optional _predicate _require-match _initial-input _hist def _inherit)
                     (setq offered def) def)))
          (should (equal (vc-ops-ask-revision "Merge") "feat"))
          (should (equal offered "feat"))
          (setq-local vc-ops-name-function nil)
          (should (equal (vc-ops-ask-revision "Rebase onto") "abc1234")))))))

(ert-deftest vc-ops-cancel-stops-what-runs ()
  (vc-ops-tests--with-repo
    ;; A remote whose connection hangs.
    (vc-ops-tests--git root "remote" "add" "slow" "ssh://example.invalid/x.git")
    (let ((hang (expand-file-name "hang" scratch)))
      (write-region "#!/bin/sh\nexec sleep 5\n" nil hang nil 'silent)
      (set-file-modes hang #o755)
      (vc-ops-tests--git root "config" "core.sshCommand" hang))
    (should-error (vc-ops-cancel) :type 'user-error)
    (let ((failed nil))
      (cl-letf (((symbol-function 'message)
                 (lambda (format &rest args)
                   (when format (let ((text (apply #'format-message format args)))
                                  (when (string-prefix-p "Not " text) (setq failed text)))))))
        (vc-ops-act root "Fetching" "fetched" 'ops-fetch '("slow") nil t)
        (accept-process-output nil 0.3)
        (should (vc-ops-busy-p root))
        (vc-ops-cancel)
        (vc-ops-tests--wait root))
      (should failed))))

;;;; Remotes

(ert-deftest vc-ops-fetch-prune-and-pull ()
  (vc-ops-tests--with-repo
    (let ((other (expand-file-name "other" scratch)))
      (vc-ops-tests--git scratch "clone" "-q" origin other)
      (vc-ops-tests--git other "push" "-q" "origin" "HEAD:refs/heads/gone")
      (vc-ops-tests--commit other "b.txt" "b\n" "theirs")
      (vc-ops-tests--git other "push" "-q" "origin" "main")
      (should-not (vc-ops-tests--do t #'vc-ops-fetch))
      (should (equal (vc-ops-tests--head root "origin/main") (vc-ops-tests--head other)))
      (should (member "origin/gone" (split-string (vc-ops-tests--git root "branch" "-r" "--format=%(refname:short)"))))
      (vc-ops-tests--git other "push" "-q" "origin" ":gone")
      (let ((vc-ops-fetch-prune t))
        (should-not (vc-ops-tests--do t #'vc-ops-fetch-all)))
      (should-not (member "origin/gone" (split-string (vc-ops-tests--git root "branch" "-r" "--format=%(refname:short)"))))
      (should-not (vc-ops-tests--do t #'vc-ops-pull))
      (should (equal (vc-ops-tests--head root) (vc-ops-tests--head other))))))

(ert-deftest vc-ops-push-sets-upstream-forces-with-lease-and-fails-visibly ()
  (vc-ops-tests--with-repo
    ;; First push of a new branch: to the only remote, tracking it after.
    (vc-ops-tests--git root "checkout" "-q" "-b" "feat")
    (vc-ops-tests--commit root "b.txt" "b\n" "b")
    (should-not (vc-ops-tests--do t #'vc-ops-push))
    (should (equal (vc-ops-tests--git root "rev-parse" "--abbrev-ref" "@{upstream}") "origin/feat"))
    (should (equal (vc-ops-tests--git origin "rev-parse" "feat") (vc-ops-tests--head root)))
    ;; Rewritten: refused plainly, with the whole output shown.
    (vc-ops-tests--git root "commit" "-q" "--amend" "-m" "b amended")
    (should (vc-ops-tests--do t #'vc-ops-push))
    (should (string-match-p "rejected" (with-current-buffer (format "*vc-ops: %s*" (abbreviate-file-name (directory-file-name root)))
                                         (buffer-string))))
    ;; With a lease: replaced, and the switch is off again.
    (setq-local vc-ops-push-force t)
    (should-not (vc-ops-tests--do t #'vc-ops-push))
    (should-not vc-ops-push-force)
    (should (equal (vc-ops-tests--git origin "rev-parse" "feat") (vc-ops-tests--head root)))
    (kill-local-variable 'vc-ops-push-force)))

(ert-deftest vc-ops-push-tags-to-a-remote ()
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "tag" "v1")
    (should-not (vc-ops-tests--do t #'vc-ops-push-tags "origin"))
    (should (equal (vc-ops-tests--git origin "tag") "v1"))))

(ert-deftest vc-ops-an-unreachable-remote-fails-and-never-prompts ()
  (should (member "GIT_TERMINAL_PROMPT=0" vc-git--ops-environment))
  (should (member "GIT_EDITOR=true" vc-git--ops-environment))
  (vc-ops-tests--with-repo
    (vc-ops-tests--git root "remote" "add" "locked" "http://127.0.0.1:9/nothing.git")
    (should (vc-ops-tests--do t #'vc-ops-push-tags "locked"))
    (should (string-match-p "127.0.0.1" (with-current-buffer (format "*vc-ops: %s*" (abbreviate-file-name (directory-file-name root)))
                                          (buffer-string))))))

;;;; The review list's actions

(defun vc-ops-tests--review (root)
  "ROOT's review list, its work read."
  (let ((buffer (let ((default-directory root)) (vc-review) (current-buffer)))
        (deadline (+ (float-time) 20)))
    (with-current-buffer buffer
      (while (and (or (not vc-review--work) vc-review--loading) (< (float-time) deadline)) (accept-process-output nil 0.05)))
    buffer))

(ert-deftest vc-ops-review-lands-and-drops-work ()
  (vc-ops-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-ops-tests--git root "worktree" "add" "-q" "-b" "feat" tree)
      (vc-ops-tests--commit tree "b.txt" "b\n" "feature")
      (with-current-buffer (vc-ops-tests--review root)
        (setq-local vc-review-trunk "main")
        (vc-review-refresh)
        (let ((deadline (+ (float-time) 20)))
          (while (and vc-review--loading (< (float-time) deadline)) (accept-process-output nil 0.05)))
        (should (romacs-list-goto (list 'worktree tree)))
        ;; Main is checked out in the main worktree: a fast-forward there.
        (should-not (vc-ops-tests--do t #'vc-review-land))
        (should (equal (vc-ops-tests--head root) (vc-ops-tests--head tree)))
        ;; Main checked out nowhere: the ref moves; behind it: refused.
        (vc-ops-tests--git root "checkout" "-q" "--detach")
        (vc-ops-tests--commit tree "c.txt" "c\n" "more")
        (vc-review-refresh)
        (let ((deadline (+ (float-time) 20)))
          (while (and vc-review--loading (< (float-time) deadline)) (accept-process-output nil 0.05)))
        (should (romacs-list-goto (list 'worktree tree)))
        (should-not (vc-ops-tests--do t #'vc-review-land))
        (should (equal (vc-ops-tests--head root "main") (vc-ops-tests--head tree)))
        (should-error (cl-letf (((symbol-function 'vc-review--row)
                                        (lambda () (list :kind 'worktree :target "feat" :ahead 1 :behind 2))))
                               (vc-review-land))
                      :type 'user-error)
        ;; Drop: one question listing the worktree, its changes and the
        ;; branch.  Landed, it is settled work, shown on asking.
        (vc-ops-tests--write tree "dirty.txt" "x\n")
        (vc-review-toggle-settled)
        (should (romacs-list-goto (list 'worktree tree)))
        (vc-ops-tests--do nil #'vc-review-drop)
        (should (equal (length vc-ops-tests--questions) 1))
        (should (string-match-p "Drop worktree .*tree (1 changed files) and branch feat" (car vc-ops-tests--questions)))
        (should (file-exists-p tree))
        (should (romacs-list-goto (list 'worktree tree)))
        (should-not (vc-ops-tests--do t #'vc-review-drop))
        (should-not (file-exists-p tree))
        (should-not (member "feat" (vc-ops-tests--branches root)))))))

(ert-deftest vc-ops-review-removes-a-worktree-and-deletes-a-branch ()
  (vc-ops-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-ops-tests--git root "worktree" "add" "-q" "-b" "feat" tree)
      (vc-ops-tests--commit tree "b.txt" "b\n" "feature")
      (with-current-buffer (vc-ops-tests--review root)
        (setq-local vc-review-trunk "main")
        (should (romacs-list-goto (list 'worktree tree)))
        (should (eq (buffer-local-value 'major-mode (vc-review-status)) 'vc-status-mode)))
      (with-current-buffer (vc-ops-tests--review root)
        (should (romacs-list-goto (list 'worktree tree)))
        (should-not (vc-ops-tests--do t #'vc-review-remove-worktree))
        (should-not (file-exists-p tree))
        (should (member "feat" (vc-ops-tests--branches root)))
        (let ((deadline (+ (float-time) 20)))
          (while (and vc-review--loading (< (float-time) deadline)) (accept-process-output nil 0.05)))
        (should (romacs-list-goto (list 'branch "feat")))
        (should-not (vc-ops-tests--do t #'vc-review-delete-branch))
        (should-not (member "feat" (vc-ops-tests--branches root)))))))

;;;; Views refresh after an operation

(ert-deftest vc-ops-refresh-the-repository-s-status-and-log ()
  (vc-ops-tests--with-repo
    (let ((status (vc-status root))
          (log (vc-log-graph-show root nil "head")))
      (set-window-buffer (selected-window) status)
      (let ((deadline (+ (float-time) 20)))
        (while (and (vc-change-busy-p status) (< (float-time) deadline)) (accept-process-output nil 0.05)))
      (let ((feed (buffer-local-value 'vc-log-graph--feed log))
            (generation (buffer-local-value 'vc-change--generation status)))
        (should-not (vc-ops-tests--do t #'vc-ops-tag "seen" "HEAD"))
        (should-not (eq feed (buffer-local-value 'vc-log-graph--feed log)))
        (should-not (= generation (buffer-local-value 'vc-change--generation status)))))))

(defun vc-ops-tests--settle-log (buffer)
  "Wait until BUFFER's log has its rows as text."
  (let ((deadline (+ (float-time) 20)))
    (with-current-buffer buffer
      (while (and (< (float-time) deadline)
                  (or (not (vc-log-graph--feed-done vc-log-graph--feed)) romacs-list-rows--ticket
                      romacs-list-rows--due (romacs-list-rows--wants)))
        (accept-process-output nil 0.02)
        (romacs-list-rows-grow)))))

(ert-deftest vc-ops-log-keeps-its-commit-at-point-over-an-operation ()
  (vc-ops-tests--with-repo
    (dotimes (i 6) (vc-ops-tests--commit root (format "f%d.txt" i) "x\n" (format "c%d" i)))
    (let ((log (vc-log-graph-show root nil "head"))
          (picked (vc-ops-tests--head root "HEAD~3")))
      (set-window-buffer (selected-window) log)
      (vc-ops-tests--settle-log log)
      (with-current-buffer log
        (should (romacs-list-goto picked))
        ;; A new commit lands on top: point stays on its commit.
        (should-not (vc-ops-tests--do t #'vc-ops-revert (vc-ops-tests--head root "HEAD~5")))
        (vc-ops-tests--settle-log log)
        (should (equal (vc-log-graph--commit-at-point) picked))
        ;; The header offers the operations from the log's own keys.
        (let ((hints (substring-no-properties (romacs-key-hints vc-log-graph--hints))))
          (should (string-match-p "b branch" hints))
          (should (string-match-p "P push" hints)))))))

;;;; Popups

(defconst vc-ops-tests--popups
  '(vc-ops-branch-map vc-ops-merge-map vc-ops-rebase-map vc-ops-cherry-pick-map vc-ops-revert-map
    vc-ops-reset-map vc-ops-tag-map vc-ops-stash-map vc-ops-fetch-map vc-ops-pull-map vc-ops-push-map
    vc-review-work-map)
  "Every popup of the operations.")

(defun vc-ops-tests--commands (map)
  "The commands MAP's popup describes: its suffixes."
  (let (commands)
    (map-keymap (lambda (_event binding)
                  (when (and (symbolp binding) (commandp binding)
                             (not (get binding 'keymap-popup-launcher))
                             (not (string-match-p "--toggle-\\|--enter-" (symbol-name binding))))
                    (push binding commands)))
                (symbol-value map))
    commands))

(ert-deftest vc-ops-popups-bind-and-describe-every-command ()
  (dolist (map vc-ops-tests--popups)
    (let ((commands (vc-ops-tests--commands map)))
      (should commands)
      (dolist (command commands)
        (should (where-is-internal command (list (symbol-value map)) t))
        (should (keymap-popup-command-description (symbol-value map) command))))))

(ert-deftest vc-ops-popups-open-from-every-view ()
  (dolist (map (butlast vc-ops-tests--popups))
    (should (where-is-internal (intern (format "%s-popup" map)) (list vc-log-graph-mode-map) t))
    (should (where-is-internal (intern (format "vc-status-mode-map--enter-%s" map)) (list vc-status-mode-map) t))
    (should (where-is-internal (intern (format "vc-ops-dispatch-map--enter-%s" map)) (list vc-ops-dispatch-map) t)))
  (should (where-is-internal #'vc-review-work-map-popup (list vc-review-mode-map) t))
  (should (eq (keymap-lookup vc-prefix-map "o") #'vc-ops-dispatch)))

(provide 'vc-ops-tests)
;;; vc-ops-tests.el ends here
