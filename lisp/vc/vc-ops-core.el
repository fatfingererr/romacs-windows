;;; vc-ops-core.el --- Running operations on a repository, one at a time  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; What every operation of vc-ops.el's popups shares.  `vc-ops-run'
;; holds a repository (every worktree of it) while one operation runs
;; there, says it in the echo area, and once it ends says how, shows the
;; backend's whole output for long ones that failed, and runs
;; `vc-ops-changed-functions', through which the views of that repository
;; refresh.  The steps of an operation are backend calls, each ending in
;; the next or in FINISH; a question asked between steps is asked outside
;; the process's callback (`vc-ops-ask').
;;
;; A view says what is at point through `vc-ops-revision-function',
;; `vc-ops-range-function' and `vc-ops-stash-function'; the commands
;; default to it, else they read a name.

;;; Code:

(require 'cl-lib)
(require 'keymap-popup)
(require 'vc-change)

(defvar vc-ops-changed-functions nil
  "Functions called with a repository's key (`vc-ops-repository') once an
operation there ended: the views of that repository refresh.")

(defvar-local vc-ops-revision-function nil
  "Nil, or a function giving the commit at point, or nil when none is.")

(defvar-local vc-ops-range-function nil
  "Nil, or a function giving (BASE . TARGET), the marked commits around
point's, the change from BASE to TARGET, or nil when none are marked.")

(defvar-local vc-ops-stash-function nil
  "Nil, or a function giving the stash at point's name, or nil.")

(defvar-local vc-ops-name-function nil
  "Nil, or a function giving a name for the commit at point a prompt
offers first, as a branch there, or nil.")

(defvar vc-ops--running (make-hash-table :test #'equal)
  "Repositories' keys to what runs there now.")

(defvar vc-ops--stops (make-hash-table :test #'equal)
  "Repositories' keys to the stopper of the backend call running there.")

;;;; The repository

(defun vc-ops-backend (root)
  "ROOT's backend, or a user error."
  (or (vc-responsible-backend root t) (user-error "%s is under no version control" root)))

(defun vc-ops-root ()
  "The worktree root of `default-directory', as a directory name."
  (file-name-as-directory (expand-file-name (vc-change--root))))

(defun vc-ops-repository (root)
  "The key of ROOT's repository: its main worktree, whichever of its
worktrees ROOT is; nil when ROOT is gone."
  (when (file-directory-p root)
   (file-name-as-directory
   (expand-file-name (or (ignore-error vc-not-supported
                           (vc-call-backend (vc-ops-backend root) 'review-main-root root))
                         root)))))

(defun vc-ops-busy-p (root)
  "What runs in ROOT's repository now, or nil."
  (gethash (vc-ops-repository root) vc-ops--running))

(defun vc-ops-call (root fn &rest args)
  "Call backend FN on ROOT with ARGS; return what it returns.  While an
operation runs in ROOT's repository, a stopper returned is what
`vc-ops-cancel' stops."
  (let ((value (apply #'vc-call-backend (vc-ops-backend root) fn root args))
        (key (vc-ops-repository root)))
    (when (and (functionp value) (gethash key vc-ops--running))
      (puthash key value vc-ops--stops))
    value))

(defun vc-ops-cancel ()
  "Stop the operation running in this repository: it ends as failed."
  (interactive)
  (let ((key (vc-ops-repository (vc-ops-root))))
    (unless (gethash key vc-ops--running) (user-error "Nothing runs here"))
    (vc-change-cancel (gethash key vc-ops--stops))))

;;;; Running

(defun vc-ops--output (root doing text)
  "Show TEXT, the output of DOING in ROOT that failed, in a buffer of its own."
  (with-current-buffer (get-buffer-create (format "*vc-ops: %s*" (abbreviate-file-name (directory-file-name root))))
    (let ((inhibit-read-only t))
      (erase-buffer)
      (insert (propertize (format "%s failed" doing) 'face 'error) "\n\n" text "\n"))
    (setq default-directory root)
    (special-mode)
    (goto-char (point-min))
    (display-buffer (current-buffer))))

(defun vc-ops--finisher (root key doing done long)
  "The function an operation DOING in ROOT ends through, once: nil, or
`cancel', or the backend's error.  It frees KEY's repository, says
DONE, or why not (in a buffer of its own when LONG), and refreshes."
  (let ((over nil))
    (lambda (error)
      (unless over
        (setq over t)
        (remhash key vc-ops--running)
        (remhash key vc-ops--stops)
        (cond ((eq error 'cancel) (message "Left alone"))
              ((and error long) (message "Not %s: its output says why" done)
                    (vc-ops--output root doing error))
              (error (message "Not %s: %s" done error))
              (t (message "%s%s" (upcase (substring done 0 1)) (substring done 1))))
        (unless (eq error 'cancel) (vc-ops--changed key))))))

(defun vc-ops--changed (key)
  "Tell the views that the repository KEY names changed; one failing to
refresh leaves the others be."
  (run-hook-wrapped 'vc-ops-changed-functions
                    (lambda (function)
                      (condition-case err (funcall function key)
                        (error (message "Refreshing after the operation: %s" (error-message-string err))))
                      nil)))

(defun vc-ops-run (root doing done start &optional long)
  "Run an operation in ROOT's repository, refusing while another runs.
DOING says it runs (\"Pushing\"), DONE that it ended (\"pushed\").
START gets FINISH, a function to call once with nil, `cancel' or the
error; anything START signals finishes it as that error.  With LONG, a
failure's whole output shows in a buffer of its own."
  (let ((key (vc-ops-repository root)))
    (when-let* ((busy (gethash key vc-ops--running)))
      (user-error "Busy %s; try again when it ends" (downcase busy)))
    (puthash key doing vc-ops--running)
    (message "%s…" doing)
    (let ((finish (vc-ops--finisher root key doing done long)))
      (condition-case err (funcall start finish)
        (t (funcall finish (error-message-string err)))))))

(defun vc-ops-act (root doing done fn args &optional keys long)
  "Run backend FN on ROOT with ARGS, its callback, then KEYS, as one
operation (`vc-ops-run' with DOING, DONE and LONG)."
  (vc-ops-run root doing done
              (lambda (finish) (apply #'vc-ops-call root fn (append args (list finish) keys)))
              long))

(defmacro vc-ops-guard (finish &rest body)
  "Run BODY; anything it signals is FINISH's error."
  (declare (indent 1))
  `(condition-case err (progn ,@body)
     (t (funcall ,finish (error-message-string err)))))

(defun vc-ops-then (finish then)
  "A backend callback of (VALUE ERROR): ERROR goes to FINISH, VALUE to THEN."
  (lambda (value error)
    (if error (funcall finish error) (vc-ops-guard finish (funcall then value)))))

(defun vc-ops-ask (finish question then)
  "Ask QUESTION outside the process's callback; yes runs THEN, no
cancels through FINISH, and a quit fails it."
  (run-at-time 0 nil (lambda ()
                       (vc-ops-guard finish
                         (if (y-or-n-p question) (funcall then) (funcall finish 'cancel))))))

;;;; What is at point, else read

(defun vc-ops-revision-at-point ()
  "The commit at point in this view, or nil."
  (and vc-ops-revision-function (funcall vc-ops-revision-function)))

(defun vc-ops-read-revision (prompt)
  "The commit at point, else a revision read with PROMPT."
  (or (vc-ops-revision-at-point) (vc-change-read-revision prompt (vc-ops-root))))

(defun vc-ops-ask-revision (prompt)
  "A revision read with PROMPT, completing names; the name at point
\(`vc-ops-name-function'), else the commit at point, by default."
  (let ((default (or (and vc-ops-name-function (funcall vc-ops-name-function)) (vc-ops-revision-at-point))))
    (vc-ops-read (format-prompt prompt default) 'change-revisions #'identity default)))

(defun vc-ops-read (prompt fn extract &optional default)
  "Read a name with PROMPT, completing those that backend FN's value read
by EXTRACT gives as the prompt shows; DEFAULT on empty input."
  (let* ((names nil)
         (stop (vc-ops-call (vc-ops-root) fn (lambda (value _error) (setq names (funcall extract value))))))
    (unwind-protect
        (completing-read prompt (lambda (string predicate action) (complete-with-action action names string predicate))
                         nil nil nil nil default)
      (vc-change-cancel stop))))

(defun vc-ops-branch-names (value &optional remote)
  "The names of VALUE's (`ops-branches') local branches, or REMOTE ones."
  (mapcar (lambda (b) (plist-get b :name))
          (seq-filter (lambda (b) (eq (and (plist-get b :remote) t) (and remote t))) (plist-get value :branches))))

(defun vc-ops-read-branch (prompt &optional remote default)
  "Read a local branch, or a REMOTE one, with PROMPT; DEFAULT on empty input."
  (vc-ops-read prompt 'ops-branches (lambda (value) (vc-ops-branch-names value remote)) default))

(defun vc-ops-current-branch (value)
  "The branch entry of VALUE (`ops-branches') checked out here, or nil."
  (seq-find (lambda (b) (plist-get b :current)) (plist-get value :branches)))

;;;; An operation in progress

(defun vc-ops-operation (&optional root)
  "The operation in progress in ROOT (default this worktree), or nil."
  (vc-ops-call (or root (vc-ops-root)) 'ops-operation))

(defun vc-ops-idle-p ()
  "Whether nothing is in progress in this worktree, or it is in none."
  (not (ignore-errors (vc-ops-operation))))

(defun vc-ops--sequence (action doing done)
  "ACTION, `continue', `skip' or `abort', on the operation in progress."
  (let* ((root (vc-ops-root))
         (operation (or (vc-ops-operation root) (user-error "Nothing is in progress here"))))
    (vc-ops-act root (format "%s the %s" doing operation) (format "%s the %s" done operation)
                'ops-sequence (list operation action) nil t)))

(defun vc-ops-continue ()
  "Go on with the merge, rebase, pick or revert in progress, its
conflicts resolved."
  (interactive)
  (vc-ops--sequence 'continue "Continuing" "continued"))

(defun vc-ops-skip ()
  "Skip the commit the rebase, pick or revert in progress stopped at."
  (interactive)
  (vc-ops--sequence 'skip "Skipping in" "skipped in"))

(defun vc-ops-abort ()
  "Give up the merge, rebase, pick or revert in progress: back to before it."
  (interactive)
  (vc-ops--sequence 'abort "Aborting" "aborted"))

(defun vc-ops-popup-hints (enter map commands face)
  "Hints for COMMANDS of popup MAP, each the key running ENTER, the
command opening MAP here, then COMMAND's key in MAP, and its popup
description, in FACE; nil when ENTER has no key here."
  (when-let* ((prefix (romacs-key-hint-key enter)))
    (mapconcat (lambda (command)
                 (when-let* ((key (where-is-internal command (list map) t)))
                   (concat (propertize (romacs-key-hint-description (vconcat prefix key)) 'face 'help-key-binding)
                           " " (propertize (downcase (or (keymap-popup-command-description map command) "")) 'face face))))
               commands
               (propertize " · " 'face face))))

(provide 'vc-ops-core)
;;; vc-ops-core.el ends here
