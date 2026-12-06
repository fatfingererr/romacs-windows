;;; vc-review-tests.el --- The review list of work in flight  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'cl-lib)
(require 'vc-git)
(require 'vc-review)
(require 'romacs-icons)

(defvar romacs-icons-surfaces)
(defvar romacs-icons-mode)
(defvar romacs-icons-ascii)

;;; The git parsers

(ert-deftest vc-review-git-trunk-is-origin-head-then-main-then-master ()
  (should (equal (vc-git-review-parse-trunk
                  "refs/remotes/origin/HEAD\0refs/remotes/origin/beta\nrefs/heads/beta\0\nrefs/heads/main\0\n")
                 "beta"))
  ;; Origin's branch with no local one: the remote's.
  (should (equal (vc-git-review-parse-trunk "refs/remotes/origin/HEAD\0refs/remotes/origin/dev\nrefs/heads/main\0\n")
                 "origin/dev"))
  (should (equal (vc-git-review-parse-trunk "refs/heads/master\0\nrefs/heads/main\0\n") "main"))
  (should (equal (vc-git-review-parse-trunk "refs/heads/x\0\nrefs/heads/master\0\n") "master"))
  (should-not (vc-git-review-parse-trunk "refs/heads/x\0\n")))

(ert-deftest vc-review-git-worktrees-parse-porcelain ()
  (let ((worktrees (vc-git-review-parse-worktrees
                    (concat "worktree /r\0HEAD aaa\0branch refs/heads/beta\0\0"
                            "worktree /w/one\0HEAD bbb\0branch refs/heads/feat/x\0locked\0\0"
                            "worktree /w/two\0HEAD ccc\0detached\0prunable gitdir file points nowhere\0\0"))))
    (should (equal worktrees
                   '((:path "/r" :main t :head "aaa" :branch "beta")
                     (:path "/w/one" :main nil :head "bbb" :branch "feat/x")
                     (:path "/w/two" :main nil :head "ccc" :prunable t))))))

(ert-deftest vc-review-git-branches-parse-for-each-ref ()
  (should (equal (vc-git-review-parse-branches
                  (concat "feat/x\0bbb\0" "3 12\0" "1700000000\0Fix: the thing\n"
                          "old\0ddd\0" "0 40\0" "1600000000\0Old work\n"))
                 '((:name "feat/x" :head "bbb" :ahead 3 :behind 12 :time 1700000000 :subject "Fix: the thing")
                   (:name "old" :head "ddd" :ahead 0 :behind 40 :time 1600000000 :subject "Old work")))))

(ert-deftest vc-review-git-status-tells-changes-from-new-files ()
  (should-not (vc-git-review-parse-status ""))
  (should (eq (vc-git-review-parse-status "?? new.txt\n?? other\n") 'untracked))
  (should (eq (vc-git-review-parse-status "?? new.txt\n M a.txt\n") 'modified)))

(ert-deftest vc-review-git-commits-and-join ()
  (let* ((commits (vc-git-review-parse-commits (concat "ccc\0" "1650000000\0Detached work\n")))
         (joined (vc-git--review-join
                  '((:path "/w/one" :head "bbb" :branch "feat/x") (:path "/w/two" :head "ccc"))
                  '((:name "feat/x" :ahead 3 :behind 1 :time 1700000000 :subject "Fix"))
                  commits)))
    (should (equal commits '(("ccc" :time 1650000000 :subject "Detached work"))))
    (should (equal (plist-get (car joined) :ahead) 3))
    (should (equal (plist-get (car joined) :subject) "Fix"))
    ;; A detached head: its commit's age and subject, no counts.
    (should (equal (plist-get (cadr joined) :time) 1650000000))
    (should-not (plist-get (cadr joined) :ahead))))

;;; Rows: pure

(defconst vc-review-tests--work
  '(:worktrees ((:path "/r" :main t :branch "beta" :ahead 0 :behind 0 :time 50)
                (:path "/w/old" :branch "a" :ahead 2 :behind 0 :time 10 :subject "older")
                (:path "/w/new" :branch "b" :ahead 1 :behind 3 :time 30 :subject "newer")
                (:path "/w/done" :branch "c" :ahead 0 :behind 5 :time 20))
    :branches ((:name "beta" :ahead 0 :behind 0 :time 50)
               (:name "a" :ahead 2 :behind 0 :time 10)
               (:name "lone" :ahead 4 :behind 0 :time 5)
               (:name "fresh" :ahead 1 :behind 0 :time 40)
               (:name "merged" :ahead 0 :behind 9 :time 45)))
  "Work in flight against beta.")

(defun vc-review-tests--ids (rows)
  "ROWS' ids."
  (mapcar (lambda (row) (plist-get row :id)) rows))

(ert-deftest vc-review-rows-review-first-settled-folded ()
  (let ((rows (vc-review-rows vc-review-tests--work "beta" nil (make-hash-table :test #'equal))))
    ;; No main worktree, no trunk, no branch with a worktree; newest first;
    ;; the work the trunk holds whole folded into one group at the end.
    (should (equal (vc-review-tests--ids rows)
                   '((group worktrees) (worktree "/w/new") (worktree "/w/old")
                     (group branches) (branch "fresh") (branch "lone") (group settled))))
    (should (equal (plist-get (car (last rows)) :count) 2))
    (should (plist-get (car (last rows)) :folded))
    (should-not (plist-get (nth 1 rows) :settled)))
  (let ((rows (vc-review-rows vc-review-tests--work "beta" t (make-hash-table :test #'equal))))
    (should (equal (last (vc-review-tests--ids rows) 3)
                   '((group settled) (worktree "/w/done") (branch "merged"))))
    (should (plist-get (car (last rows)) :settled))
    (should-not (plist-get (nth (- (length rows) 3) rows) :folded)))
  ;; Uncommitted changes make it work to review; a detached head waits on its counts.
  (let ((probes (make-hash-table :test #'equal))
        (work (append (list :worktrees (append (plist-get vc-review-tests--work :worktrees)
                                               '((:path "/w/detached" :head "ddd" :time 25))))
                      vc-review-tests--work)))
    (puthash "/w/done" '(:dirty untracked) probes)
    (should (equal (seq-take (vc-review-tests--ids (vc-review-rows work "beta" nil probes)) 5)
                   '((group worktrees) (worktree "/w/new") (worktree "/w/done") (worktree "/w/old")
                     (group branches))))
    (puthash "/w/detached" '(:ahead 1 :behind 0 :counts done) probes)
    (should (member '(worktree "/w/detached")
                    (seq-take (vc-review-tests--ids (vc-review-rows work "beta" nil probes)) 5)))))

(ert-deftest vc-review-rows-none-while-reading-or-failed ()
  (should-not (vc-review-rows nil "beta" nil (make-hash-table)))
  (should-not (vc-review-rows '(:error "boom") "beta" nil (make-hash-table))))

(ert-deftest vc-change-age-is-compact ()
  (should (equal (vc-change-age 100 130) "now"))
  (should (equal (vc-change-age 0 (* 5 60)) "5m"))
  (should (equal (vc-change-age 0 (* 3 3600)) "3h"))
  (should (equal (vc-change-age 0 (* 2 86400)) "2d"))
  (should (equal (vc-change-age 0 (* 21 86400)) "3w"))
  (should (equal (vc-change-age 0 (* 90 86400)) "3mo"))
  (should (equal (vc-change-age 0 (* 800 86400)) "2y"))
  (should (equal (vc-change-age nil 10) "")))

(ert-deftest vc-review-lines-show-counts-and-work-with-icons-off ()
  (let ((romacs-icons-surfaces nil)
        (row (list :kind 'worktree :path "/w/new" :branch "b" :ahead 1 :behind 3 :time 0 :now 7200
                   :subject "newer" :dirty 'modified)))
    (let ((line (vc-review--worktree-line row 120 nil '(3 . 3))))
      (should (string-match-p "\\+1 +-3" line))
      (should (string-match-p "2h" line))
      (should (string-match-p "newer" line))
      (should (string-match-p "\\*" line)))
    (should (string-match-p "≡" (vc-review--counts '(:ahead 0 :behind 0) '(2 . 0))))
    (let ((romacs-icons-mode t) (romacs-icons-ascii t) (romacs-icons-surfaces '(vc)))
      (should (string-match-p "W" (vc-review--head row 'worktree))))
    (should (equal (vc-review--counts '(:head "ccc") '(2 . 0)) ""))))

(ert-deftest vc-review-counts-cells-share-one-width ()
  (let* ((rows '((:ahead 13 :behind 1013) (:ahead 1104 :behind 0) (:ahead 0 :behind 0) (:head "ccc")))
         (widths (vc-review-count-widths rows))
         (cells (mapcar (lambda (row) (vc-review--counts row widths)) (butlast rows))))
    (should (equal widths '(5 . 5)))
    ;; Every cell as wide, each part right-aligned, behind in one column.
    (should (equal (mapcar #'string-width cells) '(11 11 11)))
    (should (equal (mapcar #'substring-no-properties cells) '("  +13 -1013" "+1104      " "    ≡      ")))))

;;; Temp repositories

(defmacro vc-review-tests--with-repo (&rest body)
  "BODY with `repo', a repository on main with one commit, under a scratch
HOME and global config, signing off."
  (declare (indent 0))
  `(let* ((scratch (make-temp-file "vc-review-" t))
          (repo (expand-file-name "repo/" scratch))
          (process-environment (append (list (concat "HOME=" scratch)
                                             (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" scratch))
                                             "GIT_CONFIG_NOSYSTEM=1")
                                       process-environment)))
     (unwind-protect
         (progn
           (make-directory repo t)
           (vc-review-tests--git repo "init" "-q" "-b" "main")
           (vc-review-tests--git repo "config" "commit.gpgsign" "false")
           (vc-review-tests--git repo "config" "user.name" "t")
           (vc-review-tests--git repo "config" "user.email" "t@t")
           (vc-review-tests--commit repo "a.txt" "first")
           ,@body)
       (delete-directory scratch t))))

(defun vc-review-tests--git (directory &rest args)
  "Run git ARGS in DIRECTORY, return its output trimmed; error on failure."
  (with-temp-buffer
    (let ((default-directory (file-name-as-directory directory)))
      (unless (zerop (apply #'call-process "git" nil t nil args))
        (error "git %S: %s" args (buffer-string)))
      (string-trim (buffer-string)))))

(defun vc-review-tests--commit (directory file message)
  "Commit a change to FILE in DIRECTORY with MESSAGE."
  (write-region (concat message "\n") nil (expand-file-name file directory) t 'silent)
  (vc-review-tests--git directory "add" file)
  (vc-review-tests--git directory "commit" "-q" "-m" message))

(defun vc-review-tests--wait (start)
  "Call START with a callback; wait for its value."
  (let ((result 'waiting) (end (+ (float-time) 20)))
    (funcall start (lambda (value) (setq result value)))
    (while (and (eq result 'waiting) (< (float-time) end)) (accept-process-output nil 0.05))
    result))

(ert-deftest vc-review-git-work-of-a-real-repository ()
  (vc-review-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-review-tests--git repo "worktree" "add" "-q" "-b" "feat" tree)
      (vc-review-tests--commit tree "b.txt" "feature work")
      (vc-review-tests--git repo "branch" "lone")
      (vc-review-tests--git repo "worktree" "add" "-q" "--detach" (expand-file-name "loose" scratch))
      (should (equal (vc-review-tests--wait (lambda (cb) (vc-git-review-trunk repo cb))) "main"))
      (let* ((handle nil)
             (work (vc-review-tests--wait (lambda (cb) (setq handle (vc-git-review-work repo "main" cb)))))
             (worktrees (plist-get work :worktrees))
             (feat (seq-find (lambda (w) (equal (plist-get w :branch) "feat")) worktrees))
             (loose (seq-find (lambda (w) (null (plist-get w :branch))) worktrees)))
        (should (plist-get (car worktrees) :main))
        (should (equal (plist-get feat :ahead) 1))
        (should (equal (plist-get feat :subject) "feature work"))
        (should (equal (plist-get loose :subject) "first"))
        ;; The detached heads' process joined the call's handle.
        (should (= (length handle) 3))
        (should (cl-every #'processp handle))
        (should (member "lone" (mapcar (lambda (b) (plist-get b :name)) (plist-get work :branches)))))
      ;; Dirty: new files alone, then a tracked change.
      (should-not (vc-review-tests--wait (lambda (cb) (vc-git-review-dirty repo tree cb))))
      (write-region "new\n" nil (expand-file-name "new.txt" tree) nil 'silent)
      (should (eq (vc-review-tests--wait (lambda (cb) (vc-git-review-dirty repo tree cb))) 'untracked))
      (write-region "more\n" nil (expand-file-name "b.txt" tree) t 'silent)
      (should (eq (vc-review-tests--wait (lambda (cb) (vc-git-review-dirty repo tree cb))) 'modified))
      ;; A detached head's counts against the trunk.
      (vc-review-tests--commit repo "a.txt" "trunk work")
      (should (equal (vc-review-tests--wait
                      (lambda (cb) (vc-git-review-counts repo "main" (vc-review-tests--git tree "rev-parse" "HEAD") cb)))
                     '(:ahead 1 :behind 1)))
      (should-not (vc-review-tests--wait (lambda (cb) (vc-git-review-counts repo "main" "nope" cb))))
      (should (eq (vc-review-tests--wait (lambda (cb) (vc-git-review-dirty repo (expand-file-name "gone" scratch) cb)))
                  'unknown)))))

(ert-deftest vc-review-git-unknown-trunk-is-an-error ()
  (vc-review-tests--with-repo
    (let ((work (vc-review-tests--wait (lambda (cb) (vc-git-review-work repo "nope" cb)))))
      (should (stringp (plist-get work :error)))
      (should-not (string-blank-p (plist-get work :error))))))

(ert-deftest vc-review-opens-on-a-repository-and-logs-a-branch ()
  (vc-review-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-review-tests--git repo "worktree" "add" "-q" "-b" "feat" tree)
      (vc-review-tests--commit tree "b.txt" "feature work")
      (vc-review-tests--commit repo "a.txt" "trunk work")
      (let* ((default-directory repo)
             (buffer (progn (vc-review) (current-buffer)))
             (end (+ (float-time) 20)))
        (unwind-protect
            (with-current-buffer buffer
              (while (and (not vc-review--work) (< (float-time) end)) (accept-process-output nil 0.05))
              (should (equal vc-review--trunk "main"))
              (should (romacs-list-goto (list 'worktree (directory-file-name (file-truename tree)))))
              (let ((log (save-window-excursion (vc-review-log))))
                (unwind-protect
                    (save-window-excursion
                      (set-window-buffer (selected-window) log)
                      (with-current-buffer log
                        (should (equal vc-log-graph--scope '(:revisions ("feat") :exclude ("main"))))
                        (while (and (or (not (vc-log-graph--feed-done vc-log-graph--feed)) romacs-list-rows--ticket)
                                    (< (float-time) end))
                          (accept-process-output nil 0.05))
                        (should (string-match-p "feature work" (buffer-string)))
                        (should-not (string-match-p "trunk work" (buffer-string)))))
                  (kill-buffer log)))
              ;; RET through the real backend reaches the change view.
              (let (shown)
                (cl-letf (((symbol-function 'vc-change-show)
                           (lambda (&rest args) (setq shown args) (get-buffer-create " *vc-review-tests view*"))))
                  (with-current-buffer buffer
                    (should (romacs-list-goto (list 'worktree (directory-file-name (file-truename tree)))))
                    (vc-review-show))
                  (while (and (not shown) (< (float-time) end)) (accept-process-output nil 0.05)))
                (should (equal (nth 2 shown) "feat"))
                (should (stringp (nth 1 shown)))))
          (kill-buffer buffer))))))

;;; The buffer, over a backend of the tests' own

(defvar vc-review-tests--asked nil "The worktrees the fake backend was asked the state of.")

(defun vc-fake-review-trunk (_root callback)
  "The fake backend's trunk: beta."
  (funcall callback "beta"))

(defun vc-fake-review-work (_root _trunk callback)
  "Fake work: a main worktree and 60 others, one branch alone."
  (funcall callback
           (list :worktrees (cons '(:path "/r" :main t :branch "beta")
                                  (cl-loop for i below 60
                                           collect (list :path (format "/w/%02d" i) :branch (format "b%02d" i)
                                                         :ahead 1 :behind 0 :time (- 1000 i) :subject "work")))
                 :branches '((:name "lone" :head "eee" :ahead 2 :behind 1 :time 5 :subject "alone")))))

(defun vc-fake-review-dirty (_root worktree callback)
  "The fake backend's state of WORKTREE, recorded as asked: an odd one is
dirty, an even one clean."
  (push worktree vc-review-tests--asked)
  (funcall callback (and (cl-oddp (string-to-number (file-name-nondirectory worktree))) 'modified)))

(defun vc-fake-review-counts (_root trunk rev callback)
  "The fake backend's counts of REV against TRUNK: one ahead, two behind."
  (push (list trunk rev) vc-review-tests--asked)
  (funcall callback '(:ahead 1 :behind 2)))

(defmacro vc-review-tests--with-list (&rest body)
  "BODY in a review list over the fake backend, shown in the selected window."
  (declare (indent 0))
  `(let ((buffer (vc-review--buffer (make-temp-file "vc-review-root-" t) 'Fake))
         (vc-review-tests--asked nil))
     (unwind-protect
         (progn
           (set-window-buffer (selected-window) buffer)
           (with-current-buffer buffer
             (vc-review-refresh)
             ,@body))
       (kill-buffer buffer))))

(ert-deftest vc-review-list-draws-groups-and-trunk ()
  (vc-review-tests--with-list
    (should (equal vc-review--trunk "beta"))
    (should (= (length (seq-filter (lambda (r) (eq (plist-get r :kind) 'worktree)) (romacs-list-shown-rows))) 60))
    (should (string-match-p "lone" (buffer-string)))
    (should (string-match-p "beta" (vc-review--header)))))

(ert-deftest vc-review-list-asks-only-shown-worktrees ()
  (vc-review-tests--with-list
    (vc-review--probe-shown (current-buffer))
    (let ((shown (window-body-height)))
      (should vc-review-tests--asked)
      (should (<= (length vc-review-tests--asked) shown))
      (should (< (length vc-review-tests--asked) 60))
      ;; Asked once per refresh: shown again, nobody is asked twice.
      (let ((before (length vc-review-tests--asked)))
        (vc-review--probe-shown (current-buffer))
        (should (= (length vc-review-tests--asked) before)))
      ;; The answers are drawn, a clean one kept as asked.
      (vc-review--draw)
      (let ((rows (romacs-list-shown-rows)))
        (cl-flet ((state (path) (plist-get (seq-find (lambda (r) (equal (plist-get r :path) path)) rows) :dirty)))
          (should (eq (state "/w/01") 'modified))
          (should (eq (state "/w/00") 'clean))))
      ;; Scrolling arms a probe; nobody shown is asked again.
      (let ((before (length vc-review-tests--asked)))
        (run-hook-with-args 'window-scroll-functions (selected-window) (window-start))
        (should (cdr vc-review--timers))
        (vc-review--probe-shown (current-buffer))
        (should (= (length vc-review-tests--asked) before))))))

(ert-deftest vc-review-list-stale-answers-are-dropped ()
  (vc-review-tests--with-list
    (let ((late (vc-review--landing (current-buffer) vc-review--generation
                                    (lambda (_) (error "Stale answer applied")))))
      (vc-review-refresh)
      (funcall late '(:worktrees nil :branches nil)))))

(ert-deftest vc-review-list-toggles-settled-work ()
  (cl-letf (((symbol-function 'vc-fake-review-work)
             (lambda (_root _trunk callback)
               (funcall callback '(:worktrees nil :branches ((:name "done" :ahead 0 :behind 3 :time 1)))))))
    (vc-review-tests--with-list
      (should-not (string-match-p "done" (buffer-string)))
      (should (string-match-p "Settled" (buffer-string)))
      (vc-review-toggle-settled)
      (should (string-match-p "done" (buffer-string))))))

(ert-deftest vc-review-list-shows-owners ()
  (let ((vc-review-owner-functions (list (lambda (root) (and (equal root "/w/03") "Agent three")))))
    (vc-review-tests--with-list
      (should vc-review--owners-p)
      (let ((row (seq-find (lambda (r) (equal (plist-get r :path) "/w/03")) (romacs-list-shown-rows))))
        (should (string-match-p "Agent three" (vc-review--worktree-line row 160 t '(2 . 0))))))))

(ert-deftest vc-review-list-hints-name-commands-only ()
  (vc-review-tests--with-list
    (let ((hint (vc-review--hints 200)))
      (should (string-match-p "changes" hint))
      (should (eq (get-text-property (string-match "RET" hint) 'face hint) 'help-key-binding)))))

(ert-deftest vc-review-next-row-wraps-and-skips-settled-work ()
  (let ((rows (list '(:id (group w) :kind group)
                    '(:id (worktree "/a") :kind worktree)
                    '(:id (worktree "/b") :kind worktree :settled t)
                    '(:id (branch "c") :kind branch)
                    '(:id (branch "d") :kind branch))))
    (should (equal (plist-get (vc-review-next-row rows '(worktree "/a")) :id) '(branch "c")))
    (should (equal (plist-get (vc-review-next-row rows '(branch "d")) :id) '(worktree "/a")))
    ;; Settled since, as once landed: the next after where it is.
    (should (equal (plist-get (vc-review-next-row rows '(worktree "/b")) :id) '(branch "c")))
    ;; Gone: the first.
    (should (equal (plist-get (vc-review-next-row rows '(branch "gone")) :id) '(worktree "/a")))
    (should-not (vc-review-next-row (list '(:id (branch "c") :kind branch)) '(branch "c")))))

(ert-deftest vc-review-show-opens-branch-change-from-merge-base ()
  (let (shown)
    (cl-letf (((symbol-function 'vc-fake-change-merge-base)
               (lambda (root a b callback) (funcall callback (format "base:%s:%s:%s" root a b) nil)))
              ((symbol-function 'vc-change-show)
               ;; As the real one, it returns the view it shows.
               (lambda (&rest args) (setq shown args) (get-buffer-create " *vc-review-tests view*"))))
      (vc-review-tests--with-list
        (goto-char (point-min))
        (romacs-list-goto '(branch "lone"))
        (vc-review-show)
        (should (equal shown (list vc-review--root (format "base:%s:beta:lone" vc-review--root) "lone")))
        (romacs-list-goto '(worktree "/w/05"))
        (vc-review-show-uncommitted)
        (should (equal shown '("/w/05" "HEAD" :worktree)))
        (romacs-list-goto '(branch "lone"))
        (should-error (vc-review-show-uncommitted) :type 'user-error)))))

(ert-deftest vc-review-trunk-from-the-invoking-directory-first ()
  (vc-review-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-review-tests--git repo "worktree" "add" "-q" "-b" "feat" tree)
      (write-region "((nil . ((vc-review-trunk . \"main\"))))\n" nil (expand-file-name ".dir-locals.el" repo)
                    nil 'silent)
      (write-region "((nil . ((vc-review-trunk . \"dev\"))))\n" nil (expand-file-name ".dir-locals.el" tree)
                    nil 'silent)
      (let ((buffer nil))
        (unwind-protect
            (progn
              (let ((default-directory (file-name-as-directory tree)))
                (setq buffer (progn (vc-review) (current-buffer))))
              (should (equal (buffer-local-value 'vc-review-trunk buffer) "dev"))
              (let ((default-directory repo)) (vc-review))
              (should (equal (buffer-local-value 'vc-review-trunk buffer) "main"))
              ;; Neither names one: the backend's, origin/HEAD else main.
              (delete-file (expand-file-name ".dir-locals.el" repo))
              (let ((default-directory repo)) (vc-review))
              (should-not (buffer-local-value 'vc-review-trunk buffer))
              (let ((end (+ (float-time) 20)))
                (while (and (buffer-local-value 'vc-review--loading buffer) (< (float-time) end))
                  (accept-process-output nil 0.05)))
              (should (equal (buffer-local-value 'vc-review--trunk buffer) "main")))
          (when buffer (kill-buffer buffer)))))))

(ert-deftest vc-review-header-tallies-and-point-lands-on-a-row ()
  (vc-review-tests--with-list
    (should (equal vc-review--tally '(60 1 nil)))
    (should (string-match-p "60 worktrees · 1 branches" (vc-review--header)))
    (should (eq (get-text-property (string-match " beta " (vc-review--header)) 'face (vc-review--header))
                'vc-review-chip))
    (should (romacs-list-row))
    (vc-review--probe-shown (current-buffer))
    (vc-review--draw)
    (should (string-match-p "· [0-9]+ dirty" (vc-review--header)))))

(ert-deftest vc-review-trunk-from-dir-locals ()
  (vc-review-tests--with-repo
    (write-region "((nil . ((vc-review-trunk . \"beta\"))))\n" nil (expand-file-name ".dir-locals.el" repo) nil 'silent)
    (let ((buffer (vc-review--buffer repo 'Git)))
      (unwind-protect
          (should (equal (buffer-local-value 'vc-review-trunk buffer) "beta"))
        (kill-buffer buffer)))))

(ert-deftest vc-review-list-counts-detached-worktrees-as-they-show ()
  (cl-letf (((symbol-function 'vc-fake-review-work)
             (lambda (_root _trunk callback)
               (funcall callback '(:worktrees ((:path "/w/loose" :head "ccc" :time 5)) :branches nil)))))
    (vc-review-tests--with-list
      ;; Settled, so folded, until its counts say otherwise: it shows, it is asked.
      (should-not (string-match-p "ccc" (buffer-string)))
      (vc-review-toggle-settled)
      (should-not (string-match-p "\\+1" (buffer-string)))
      (vc-review--probe-shown (current-buffer))
      (should (member '("beta" "ccc") vc-review-tests--asked))
      (vc-review--draw)
      (should (string-match-p "\\+1 -2" (buffer-string))))))

(ert-deftest vc-review-dropped-counts-probe-is-asked-when-shown-again ()
  (cl-letf (((symbol-function 'vc-fake-review-work)
             (lambda (_root _trunk callback)
               (funcall callback '(:worktrees ((:path "/w/loose" :head "ccc" :time 5)) :branches nil)))))
    (vc-review-tests--with-list
      (vc-review-toggle-settled)
      ;; Its state came back; its counts were queued as it scrolled away.
      (puthash "/w/loose" '(:counts pending :dirty clean) vc-review--probes)
      (setq vc-review--queue (list '(counts "/w/loose" "ccc")))
      (cl-letf (((symbol-function 'vc-review--shown-paths) #'ignore))
        (vc-review--pump))
      (should-not (member '("beta" "ccc") vc-review-tests--asked))
      (should (equal (gethash "/w/loose" vc-review--probes) '(:dirty clean)))
      ;; Shown again: the counts alone are asked.
      (vc-review--probe-shown (current-buffer))
      (should (equal vc-review-tests--asked '(("beta" "ccc")))))))

(ert-deftest vc-review-is-one-list-per-repository-from-its-main-worktree ()
  (vc-review-tests--with-repo
    (let ((tree (expand-file-name "tree" scratch)))
      (vc-review-tests--git repo "worktree" "add" "-q" "-b" "feat" tree)
      ;; Untracked in the main worktree, so the linked one lacks it.
      (write-region "((nil . ((vc-review-trunk . \"main\"))))\n" nil (expand-file-name ".dir-locals.el" repo)
                    nil 'silent)
      (should (equal (file-truename (vc-git-review-main-root tree)) (file-truename repo)))
      (should (equal (vc-git-review-main-root repo) repo))
      (let* ((default-directory (file-name-as-directory tree))
             (buffer (progn (vc-review) (current-buffer))))
        (unwind-protect
            (with-current-buffer buffer
              (should (equal (file-truename vc-review--root) (file-truename repo)))
              (should (equal vc-review-trunk "main"))
              (let ((default-directory repo))
                (should (eq (progn (vc-review) (current-buffer)) buffer))))
          (kill-buffer buffer))))))

(ert-deftest vc-review-show-drops-a-late-or-superseded-answer ()
  (let (shown answers)
    (cl-letf (((symbol-function 'vc-fake-change-merge-base)
               (lambda (_root _a b callback) (push (cons b callback) answers) nil))
              ((symbol-function 'vc-change-show)
               (lambda (&rest args) (setq shown args) (get-buffer-create " *vc-review-tests view*"))))
      (vc-review-tests--with-list
        (romacs-list-goto '(branch "lone"))
        (vc-review-show)
        (romacs-list-goto '(worktree "/w/05"))
        (vc-review-show)
        ;; The first answer comes after the second action: dropped.
        (funcall (cdr (assoc "lone" answers)) "base" nil)
        (should-not shown)
        (funcall (cdr (assoc "b05" answers)) "base" nil)
        (should (equal shown '("/w/05" "base" "b05")))
        (setq shown nil)
        (vc-review-show))
      ;; The list is gone: its answer is dropped.
      (funcall (cdar answers) "base" nil)
      (should-not shown))))

(ert-deftest vc-review-kill-stops-its-processes ()
  (let (jobs)
    (cl-letf (((symbol-function 'vc-fake-review-dirty)
               (lambda (&rest _) (car (push (make-pipe-process :name "vc-review-test" :noquery t) jobs)))))
      (vc-review-tests--with-list
        (vc-review--probe-shown (current-buffer))
        (should jobs)
        (should (cl-every #'process-live-p jobs)))
      (should-not (cl-some #'process-live-p jobs)))))

(ert-deftest vc-review-probe-out-of-view-is-dropped ()
  (vc-review-tests--with-list
    (puthash "/w/59" '(:dirty pending) vc-review--probes)
    (setq vc-review--queue (list '(dirty "/w/59")))
    (vc-review--pump)
    (should-not (member "/w/59" vc-review-tests--asked))
    ;; Not kept pending: asked once it shows.
    (should-not (gethash "/w/59" vc-review--probes))))

(ert-deftest vc-review-refresh-keeps-rows-until-new-ones-come ()
  (let (pending)
    (vc-review-tests--with-list
      (romacs-list-goto '(worktree "/w/07"))
      (cl-letf (((symbol-function 'vc-fake-review-work)
                 (lambda (_root _trunk callback) (setq pending callback) nil)))
        (vc-review-refresh))
      (should vc-review--loading)
      (should (equal (plist-get (romacs-list-row) :id) '(worktree "/w/07")))
      (vc-fake-review-work nil nil pending)
      (should-not vc-review--loading)
      (should (equal (plist-get (romacs-list-row) :id) '(worktree "/w/07"))))))

(ert-deftest vc-review-narrow-lines-keep-the-subject ()
  (let* ((romacs-icons-surfaces nil)
         (row (list :kind 'worktree :path "/home/someone/Worktrees/project/agent-0123456789"
                    :branch "agent/a-rather-long-branch-name" :ahead 12 :behind 340 :time 0 :now 7200
                    :subject "Subject first words" :owner "Some agent session"))
         (line (vc-review--worktree-line row 77 t '(3 . 4))))
    (should (<= (string-width line) 77))
    (should (string-match-p "Subject first" line))
    ;; The directory's own name, cut keeping its end; the whole path its help.
    (should (string-match-p "123456789" line))
    (should-not (string-match-p "Worktrees" line))
    (should (equal (get-text-property (string-match "123456789" line) 'help-echo line)
                   "/home/someone/Worktrees/project/agent-0123456789"))
    (should (string-match-p " agent-0123456789 " (vc-review--worktree-line row 120 t '(3 . 4))))
    (should (string-match-p "Subject first"
                            (vc-review--branch-line (list :kind 'branch :name (make-string 50 ?b) :ahead 1 :behind 0
                                                          :time 0 :now 60 :subject "Subject first words")
                                                    77 '(2 . 0))))))

(provide 'vc-review-tests)
;;; vc-review-tests.el ends here
