;;; vc-git-status.el --- Git backend of the status buffer  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; The status buffer's queries (vc-status.el): one `git status
;; --porcelain=v2' for the branch and the files, and beside it, at once,
;; HEAD's subject, the stashes and the commits ahead of and behind the
;; upstream; the operation in progress comes from files in the git
;; directory.  Staging, unstaging and committing run git without waiting
;; for it.  The parsers are pure.

;;; Code:

(require 'cl-lib)
(require 'vc-git)

(defcustom vc-git-status-log-limit 50
  "The most unpushed or unpulled commits a status buffer lists."
  :type 'natnum
  :version "31.1")

(defun vc-git--status-code (char)
  "The change status a porcelain v2 status CHAR names, nil for `.'."
  (pcase char
    (?. nil) (?A 'added) (?D 'deleted) (?R 'renamed) (?C 'copied) (?T 'typechange) (?U 'unmerged)
    (_ 'modified)))

(defun vc-git--status-entries (xy path old head index)
  "The status entries of a changed file PATH, XY its porcelain v2 codes:
a staged one (:section staged) when X says the index differs from HEAD,
an unstaged one when Y says the files differ from the index.  OLD is
the path PATH was renamed from; HEAD and INDEX its object names there."
  (let ((staged (vc-git--status-code (aref xy 0)))
        (unstaged (vc-git--status-code (aref xy 1))))
    (delq nil
          (list (and staged (list :section 'staged :file path :old old :status staged
                                  :old-oid (vc-git--change-oid head) :new-oid (vc-git--change-oid index)))
                (and unstaged (list :section 'unstaged :file path :status unstaged
                                    :old-oid (vc-git--change-oid index)))))))

(defun vc-git--status-header (line status)
  "STATUS, a plist, with what LINE, a porcelain v2 `# ' header, says."
  (pcase (split-string line " ")
    (`("#" "branch.oid" ,oid) (plist-put status :oid (unless (equal oid "(initial)") oid)))
    (`("#" "branch.head" ,head) (plist-put status :branch (unless (equal head "(detached)") head)))
    (`("#" "branch.upstream" ,upstream) (plist-put status :upstream upstream))
    (`("#" "branch.ab" ,ahead ,behind)
     (plist-put (plist-put status :ahead (abs (string-to-number ahead))) :behind (abs (string-to-number behind))))
    (`("#" "stash" ,count) (plist-put status :stash-count (string-to-number count)))
    (_ status)))

(defconst vc-git--status-record
  "\\`\\([12]\\) \\(..\\) \\S-+ \\S-+ \\S-+ \\S-+ \\(\\S-+\\) \\(\\S-+\\) "
  "A changed file's porcelain v2 record up to its path, or a rename's
score before it: kind, XY, the object names in HEAD and the index.")

(defun vc-git-status-parse (text)
  "TEXT, `git status --porcelain=v2 --branch --show-stash -z' output, as a
plist (:oid :branch :upstream :ahead :behind :stash-count :files).
:oid is nil on an unborn branch, :branch nil on a detached HEAD.  Each
of :files is a change-files plist with a :section, `staged',
`unstaged', `untracked' or `conflict'; a file changed in the index and
on disk has an entry in each."
  (let ((tokens (split-string text "\0" t)) (status (list :oid nil)) (files nil))
    (while tokens
      (let ((token (pop tokens)))
        (cond
         ((string-prefix-p "# " token) (setq status (vc-git--status-header token status)))
         ((string-prefix-p "? " token)
          (push (list :section 'untracked :file (substring token 2) :status 'untracked) files))
         ((string-match "\\`u \\(..\\) \\(?:\\S-+ \\)\\{8\\}" token)
          (push (list :section 'conflict :file (substring token (match-end 0)) :status 'unmerged
                      :conflict (match-string 1 token))
                files))
         ((string-match vc-git--status-record token)
          (let* ((renamed (equal (match-string 1 token) "2"))
                 (rest (substring token (match-end 0)))
                 (path (if renamed (substring rest (1+ (string-search " " rest))) rest))
                 (old (and renamed (pop tokens))))
            (setq files (append (reverse (vc-git--status-entries (match-string 2 token) path old
                                                                 (match-string 3 token) (match-string 4 token)))
                                files)))))))
    (plist-put status :files (nreverse files))))

(defun vc-git-status-parse-log (text)
  "TEXT, `git log' lines of ID US SUBJECT, as (:id ID :subject SUBJECT) plists."
  (mapcar (lambda (line)
            (pcase-let ((`(,id . ,subject) (split-string line "\x1f")))
              (list :id id :subject (string-join subject "\x1f"))))
          (split-string text "\n" t)))

(defun vc-git-status-parse-stashes (text)
  "TEXT, `git stash list' lines of NAME US ID US SUBJECT, as (:name :id
:subject) plists."
  (mapcar (lambda (line)
            (pcase-let ((`(,name ,id . ,subject) (split-string line "\x1f")))
              (list :name name :id id :subject (string-join subject "\x1f"))))
          (split-string text "\n" t)))

(defun vc-git--status-git-dir (root)
  "ROOT's own git directory: its .git, or where a linked worktree's .git
file points.  Read from files, no process."
  (let* ((dotgit (expand-file-name ".git" root))
         (link (and (file-regular-p dotgit) (vc-git--review-file dotgit))))
    (if (and link (string-prefix-p "gitdir: " link))
        (expand-file-name (substring link 8) root)
      dotgit)))

(defun vc-git-status-operation (git-dir)
  "The operation in progress in GIT-DIR, from the files git leaves there:
`rebase', `am', `merge', `cherry-pick', `revert', `bisect' or nil."
  (cl-flet ((there (name) (file-exists-p (expand-file-name name git-dir))))
    (cond ((there "rebase-merge") 'rebase)
          ((there "rebase-apply/applying") 'am)
          ((there "rebase-apply") 'rebase)
          ((there "MERGE_HEAD") 'merge)
          ((there "CHERRY_PICK_HEAD") 'cherry-pick)
          ((there "REVERT_HEAD") 'revert)
          ((there "BISECT_LOG") 'bisect))))

(defun vc-git--status-part (root args parse join index)
  "Run git ARGS in ROOT and give JOIN, at INDEX, its output read by PARSE,
or nil when git fails: no upstream, no HEAD yet.  Return a stopper."
  (vc-git--async root args
                 (lambda (out _error)
                   (funcall join index (and out (with-current-buffer out (funcall parse (buffer-string)))) nil))))

(defconst vc-git--status-queries
  ["git status" "git log (HEAD)" "git stash list" "git log (unpushed)" "git log (unpulled)"]
  "What each of a status read's gits is called while it is waited on.")

(defun vc-git-status (root waiting callback)
  "Start reading ROOT's status; return a function that stops it.
CALLBACK gets a plist and nil, or nil and an error: the plist of
`vc-git-status-parse', with :subject, HEAD's subject, :stashes
\(`vc-git-status-parse-stashes'), :unpushed and :unpulled, the commits
HEAD is ahead of and behind its upstream (`vc-git-status-parse-log'),
and :operation (`vc-git-status-operation'), and :bisect, the state of a
bisect in progress (`vc-git-ops-bisect-state'), whatever the operation
is.  Five gits run at once; only the status's failing fails it.
WAITING, nil or a function, gets the names of the gits still running
\(`vc-git--status-queries') as they start and each time one ends: a hook
or a lock can hold any of them."
  (let* ((log (list "log" (format "--max-count=%d" vc-git-status-log-limit) "--format=%H%x1f%s"))
         (operation (vc-git-status-operation (vc-git--status-git-dir root)))
         (left (number-sequence 0 (1- (length vc-git--status-queries))))
         (said (lambda ()
                 (when waiting
                   (funcall waiting (mapcar (lambda (i) (aref vc-git--status-queries i)) left)))))
         (join (vc-git--change-join
                5 (lambda (results error)
                    (funcall callback
                             (and results
                                  (pcase-let ((`(,status ,subject ,stashes ,unpushed ,unpulled) results))
                                    (append status (list :subject subject :stashes stashes :unpushed unpushed
                                                         :unpulled unpulled :operation operation
                                                         :bisect (vc-git-ops-bisect-state root)))))
                             error))))
         (part (lambda (index value error)
                 (setq left (delq index left))
                 (when left (funcall said))
                 (funcall join index value error)))
         (stops nil))
    ;; A git that cannot start, or whose start is quit, signals: the ones
    ;; started before it are stopped, so none answers a read that failed.
    (condition-case failure
        (dolist (start (list (lambda () (vc-git--async root '("status" "--porcelain=v2" "--branch" "--show-stash" "-z")
                                                       (vc-git--change-output (lambda (v e) (funcall part 0 v e))
                                                                              #'vc-git-status-parse)))
                             (lambda () (vc-git--status-part root '("log" "-1" "--format=%s" "HEAD")
                                                             #'string-trim-right part 1))
                             (lambda () (vc-git--status-part root '("stash" "list" "--format=%gd%x1f%H%x1f%s")
                                                             #'vc-git-status-parse-stashes part 2))
                             (lambda () (vc-git--status-part root (append log '("@{upstream}..HEAD" "--"))
                                                             #'vc-git-status-parse-log part 3))
                             (lambda () (vc-git--status-part root (append log '("HEAD..@{upstream}" "--"))
                                                             #'vc-git-status-parse-log part 4))))
          (push (funcall start) stops))
      (t (setq waiting nil callback #'ignore)
         (mapc #'funcall stops)
         (signal (car failure) (cdr failure))))
    (funcall said)
    (lambda () (mapc #'funcall stops))))

(defun vc-git--status-run (root args callback &optional input)
  "Run git ARGS in ROOT, INPUT on its standard input; CALLBACK gets nil or
git's error.  Return a stopper."
  (vc-git--async root args (lambda (_out error) (funcall callback error)) :input input))

(defun vc-git--paths (files)
  "FILES as git reads paths on its standard input: each ended by a NUL."
  (mapconcat (lambda (file) (concat file "\0")) files ""))

(defun vc-git-stage (root files callback)
  "Start staging FILES of ROOT, a list of paths, as they are on disk, new
and deleted ones too; nothing else.  CALLBACK gets nil or an error.
Return a stopper."
  (vc-git--status-run root '("add" "-A" "--pathspec-from-file=-" "--pathspec-file-nul") callback
                      (vc-git--paths files)))

(defun vc-git-unstage (root files callback)
  "Start taking FILES of ROOT, a list of paths, out of the index back to
HEAD (out of it on an unborn branch); nothing else.  CALLBACK gets nil
or an error.  Return a stopper."
  (vc-git--status-run root '("reset" "-q" "--pathspec-from-file=-" "--pathspec-file-nul") callback
                      (vc-git--paths files)))

(defun vc-git-untracked-files (root directory callback)
  "Start listing the untracked files of ROOT under DIRECTORY, each one,
ignored ones left out.  CALLBACK gets the paths and nil, or nil and an
error.  Return a stopper."
  (vc-git--async root (list "ls-files" "-z" "--others" "--exclude-standard" "--" directory)
                 (vc-git--change-output callback (lambda (text) (split-string text "\0" t)))))

(defun vc-git-commit-message (root revision callback)
  "Start reading REVISION's message in ROOT; CALLBACK gets it and nil, or
nil and an error.  Return a stopper."
  (vc-git--async root (list "log" "-1" "--format=%B" revision "--")
                 (vc-git--change-output callback #'string-trim-right)))

(defun vc-git--commit-head-check (root head branch then)
  "Call THEN with nil when ROOT's HEAD is HEAD and on BRANCH (nil for a
detached HEAD), the branch compared by its full ref, else with why not.
Return a stopper."
  (vc-git--async root '("rev-parse" "HEAD" "--symbolic-full-name" "HEAD")
                 (lambda (out error)
                   (funcall then
                            (or error
                                (pcase (with-current-buffer out (split-string (buffer-string) "\n" t))
                                  (`(,id ,name)
                                   (unless (and (equal id head) (equal name (if branch (concat "refs/heads/" branch) "HEAD")))
                                     (format "HEAD moved since: it is %s on %s now"
                                             (substring id 0 7) (string-remove-prefix "refs/heads/" name))))
                                  (_ "HEAD could not be read")))))))

(cl-defun vc-git-commit (root message callback &key amend reword extend fixup squash head branch)
  "Start committing the index of ROOT with MESSAGE; return a stopper.
AMEND rewrites HEAD with the index and MESSAGE; REWORD only HEAD's
message; EXTEND adds the index to HEAD, its message kept; FIXUP or
SQUASH, a revision, commits the index to be folded into it later.  With
HEAD, an object name, git runs only while HEAD is still it, on BRANCH.
Git signs as configured, through the agent's graphical pinentry, and
never waits on an editor.  CALLBACK gets nil, or git's error output."
  (if head
      (let ((stop nil))
        (setq stop (vc-git--commit-head-check
                    root head branch
                    (lambda (error)
                      (if error (funcall callback error)
                        (setq stop (vc-git-commit root message callback :amend amend :reword reword
                                                  :extend extend :fixup fixup :squash squash))))))
        (lambda () (funcall stop)))
    (vc-git--commit-run root message callback amend reword extend fixup squash)))

(defun vc-git--commit-run (root message callback amend reword extend fixup squash)
  "Run the commit of `vc-git-commit' in ROOT with MESSAGE, its CALLBACK and
keys AMEND, REWORD, EXTEND, FIXUP and SQUASH."
  (let ((process-environment (cons "GIT_EDITOR=true" process-environment)))
    (vc-git--status-run root
                        (append '("commit")
                                (cond (fixup (list (concat "--fixup=" fixup) "--no-edit"))
                                      (squash (list (concat "--squash=" squash) "--no-edit"))
                                      (extend '("--amend" "--no-edit"))
                                      (reword '("--amend" "--only" "-F" "-"))
                                      (amend '("--amend" "-F" "-"))
                                      (t '("-F" "-"))))
                        callback
                        (and (not (or fixup squash extend)) message))))

(provide 'vc-git-status)
;;; vc-git-status.el ends here
