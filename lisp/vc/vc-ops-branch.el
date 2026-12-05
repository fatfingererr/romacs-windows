;;; vc-ops-branch.el --- Branches and worktrees of a repository  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; The branch popup: check out, create, rename, delete a branch and set
;; its upstream; add, remove and visit a worktree.  Each runs through
;; `vc-ops-run'.  A branch is deleted only after asking when it has
;; commits HEAD lacks, never while a worktree has it out; a worktree is
;; removed after asking, saying how many files of it changed.  The review
;; list drops an agent's work, worktree and branch, with one question
;; (`vc-ops-drop').

;;; Code:

(require 'vc-ops-core)

(declare-function vc-status "vc-status" (&optional directory))

;;;; Branches

(defun vc-ops-checkout (revision)
  "Check out REVISION: a branch, a remote branch (a local branch tracking
it is made), a tag or a commit."
  (interactive (list (vc-change-read-revision "Check out: " (vc-ops-root))))
  (vc-ops-act (vc-ops-root) (format "Checking out %s" revision) (format "checked out %s" revision)
              'ops-checkout (list revision)))

(defun vc-ops--read-start (name)
  "Where branch NAME starts: the commit at point, else a revision read."
  (or (vc-ops-revision-at-point)
      (vc-change-read-revision (format "Start %s at: " name) (vc-ops-root))))

(defun vc-ops-branch-create (name start)
  "Make branch NAME at START: the commit at point, else one read."
  (interactive (let ((name (read-string "New branch: "))) (list name (vc-ops--read-start name))))
  (vc-ops-act (vc-ops-root) (format "Making %s" name) (format "made %s" name)
              'ops-branch-create (list name start)))

(defun vc-ops-branch-create-checkout (name start)
  "Make branch NAME at START (the commit at point, else one read) and
check it out."
  (interactive (let ((name (read-string "New branch to check out: "))) (list name (vc-ops--read-start name))))
  (vc-ops-act (vc-ops-root) (format "Making %s" name) (format "checked out new %s" name)
              'ops-branch-create (list name start) '(:checkout t)))

(defun vc-ops-branch-rename (old new)
  "Rename branch OLD to NEW."
  (interactive (let ((old (vc-ops-read-branch "Rename branch: ")))
                 (list old (read-string (format "Rename %s to: " old) old))))
  (vc-ops-act (vc-ops-root) (format "Renaming %s" old) (format "renamed %s to %s" old new)
              'ops-branch-rename (list old new)))

(defun vc-ops--delete-step (root name finish)
  "Delete branch NAME of ROOT's repository: refused while a worktree has
it out, asked first when it has commits HEAD lacks; then FINISH."
  (vc-ops-call
   root 'ops-branches
   (vc-ops-then
    finish
    (lambda (value)
      (let ((entry (seq-find (lambda (b) (and (not (plist-get b :remote)) (equal (plist-get b :name) name)))
                             (plist-get value :branches))))
        (cond ((not entry) (funcall finish (format "No branch %s" name)))
              ((plist-get entry :worktree)
               (funcall finish (format "%s is checked out in %s: remove that worktree first"
                                       name (abbreviate-file-name (plist-get entry :worktree)))))
              ((> (or (plist-get entry :ahead) 0) 0)
               (vc-ops-ask finish (format "%s has %d commits HEAD lacks; delete it anyway? " name (plist-get entry :ahead))
                           (lambda () (vc-ops-call root 'ops-branch-delete name finish :force t))))
              (t (vc-ops-call root 'ops-branch-delete name finish))))))))

(defun vc-ops-branch-delete (name)
  "Delete branch NAME; one with commits HEAD lacks only after asking, one a
worktree has checked out never."
  (interactive (list (vc-ops-read-branch "Delete branch: ")))
  (let ((root (vc-ops-root)))
    (vc-ops-run root (format "Deleting %s" name) (format "deleted %s" name)
                (lambda (finish) (vc-ops--delete-step root name finish)))))

(defun vc-ops-branch-set-upstream (branch upstream)
  "Make UPSTREAM, a remote branch, the upstream of BRANCH."
  (interactive (let ((branch (vc-ops-read-branch "Set the upstream of branch: ")))
                 (list branch (vc-ops-read-branch (format "Upstream of %s: " branch) t))))
  (vc-ops-act (vc-ops-root) (format "Setting %s's upstream" branch) (format "set %s's upstream to %s" branch upstream)
              'ops-branch-set-upstream (list branch upstream)))

;;;; Worktrees

(defun vc-ops--worktree-default (root branch)
  "Where a worktree of ROOT for BRANCH goes by default: beside ROOT."
  (let ((dir (directory-file-name root)))
    (concat dir "-" (replace-regexp-in-string "[^[:alnum:]._-]" "-" branch))))

(defun vc-ops-worktree-add (path branch &optional new)
  "Add a worktree at PATH with BRANCH checked out; with NEW (or a name no
branch has, interactively), BRANCH is made there at HEAD."
  (interactive (let* ((root (vc-ops-root))
                      (names nil)
                      (branch (vc-ops-read "Worktree of branch (new or existing): " 'ops-branches
                                           (lambda (value) (setq names (vc-ops-branch-names value))))))
                 (list (read-directory-name "Worktree at: " nil (vc-ops--worktree-default root branch))
                       branch (not (member branch names)))))
  (let ((path (directory-file-name (expand-file-name path))))
    (vc-ops-act (vc-ops-root) (format "Adding worktree %s" (abbreviate-file-name path))
                (format "added worktree %s" (abbreviate-file-name path))
                'ops-worktree-add (list path branch) (and new '(:new t)))))

(defun vc-ops--dirty-count (status)
  "How many files STATUS (the backend's `status') has changed, untracked
ones too."
  (length (seq-uniq (mapcar (lambda (f) (plist-get f :file)) (plist-get status :files)))))

(defun vc-ops--remove-step (root path finish &optional then)
  "Remove the worktree at PATH of ROOT's repository after asking, saying
how many of its files changed (removed with them if so); then THEN, or
FINISH."
  (vc-ops-call
   path 'status
   (vc-ops-then
    finish
    (lambda (status)
      (let ((dirty (vc-ops--dirty-count status)) (name (abbreviate-file-name path)))
        (vc-ops-ask finish (if (zerop dirty) (format "Remove worktree %s? " name)
                             (format "Worktree %s has %d changed files; remove it and them? " name dirty))
                    (lambda ()
                      (vc-ops-call root 'ops-worktree-remove path
                                   (lambda (error) (if (or error (not then)) (funcall finish error) (funcall then)))
                                   :force (> dirty 0)))))))))

(defun vc-ops-worktree-remove (path)
  "Remove the worktree at PATH after asking; one with changed files says
how many, and they go with it."
  (interactive (list (directory-file-name (read-directory-name "Remove worktree: " nil nil t))))
  (let ((root (vc-ops-root)) (path (directory-file-name (expand-file-name path))))
    (when (equal (vc-ops-repository path) (file-name-as-directory path))
      (user-error "%s is the main worktree" path))
    (vc-ops-run root (format "Removing worktree %s" (abbreviate-file-name path))
                (format "removed worktree %s" (abbreviate-file-name path))
                (lambda (finish) (vc-ops--remove-step root path finish)))))

(defun vc-ops-worktree-visit (path)
  "Show the status of the worktree at PATH."
  (interactive (list (read-directory-name "Visit worktree: " nil nil t)))
  (vc-status path))

(defun vc-ops-drop (root path branch ahead)
  "Drop work: the worktree at PATH (nil: none) and BRANCH (nil: none), of
ROOT's repository, AHEAD commits of it missing elsewhere, with one
question listing what goes."
  (let ((name (and path (abbreviate-file-name path))))
    (vc-ops-run
     root (format "Dropping %s" (or branch name)) (format "dropped %s" (or branch name))
     (lambda (finish)
       (let ((drop-branch (lambda () (if branch (vc-ops-call root 'ops-branch-delete branch finish :force t)
                                       (funcall finish nil)))))
         (if (not path)
             (vc-ops-ask finish (format "Drop branch %s%s? " branch (vc-ops--commits ahead)) drop-branch)
           (vc-ops-call
            path 'status
            (vc-ops-then
             finish
             (lambda (status)
               (let ((dirty (vc-ops--dirty-count status)))
                 (vc-ops-ask finish (format "Drop worktree %s%s%s? " name
                                            (if (zerop dirty) "" (format " (%d changed files)" dirty))
                                            (if branch (format " and branch %s%s" branch (vc-ops--commits ahead)) ""))
                             (lambda ()
                               (vc-ops-call root 'ops-worktree-remove path
                                            (lambda (error) (if error (funcall finish error) (funcall drop-branch)))
                                            :force t)))))))))))))

(defun vc-ops--commits (count)
  "COUNT commits as a question's aside, or nothing when none."
  (if (and count (> count 0)) (format " (%d commits)" count) ""))

(keymap-popup-define vc-ops-branch-map
  "Branch"
  :group "Check out"
  "b" ("Check out" vc-ops-checkout)
  "c" ("New and check out" vc-ops-branch-create-checkout)
  :group "Branch"
  "n" ("New" vc-ops-branch-create)
  "m" ("Rename" vc-ops-branch-rename)
  "x" ("Delete" vc-ops-branch-delete)
  "u" ("Set upstream" vc-ops-branch-set-upstream)
  :group "Worktree"
  "w" ("Add worktree" vc-ops-worktree-add)
  "k" ("Remove worktree" vc-ops-worktree-remove)
  "v" ("Visit worktree" vc-ops-worktree-visit))

(provide 'vc-ops-branch)
;;; vc-ops-branch.el ends here
