;;; vc-git.el --- VC backend for the git version control system -*- lexical-binding: t -*-

;; Copyright (C) 2006-2026 Free Software Foundation, Inc.

;; Author: Alexandre Julliard <julliard@winehq.org>
;; Keywords: vc tools
;; Package: vc

;; This file is part of Romacs.

;; Romacs is free software: you can redistribute it and/or modify
;; it under the terms of the GNU General Public License as published by
;; the Free Software Foundation, either version 3 of the License, or
;; (at your option) any later version.

;; Romacs is distributed in the hope that it will be useful,
;; but WITHOUT ANY WARRANTY; without even the implied warranty of
;; MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
;; GNU General Public License for more details.

;; You should have received a copy of the GNU General Public License
;; along with Romacs.  If not, see <https://www.gnu.org/licenses/>.

;;; Commentary:

;; This file contains a VC backend for the git version control
;; system.
;;

;;; Todo:
;;  - check if more functions could use vc-git-command instead
;;     of start-process.
;;  - changelog generation

;; Implement the rest of the vc interface. See the comment at the
;; beginning of vc.el. The current status is:
;; ("??" means: "figure out what to do about it")
;;
;; FUNCTION NAME                                   STATUS
;; BACKEND PROPERTIES
;; * revision-granularity                          OK
;; - update-on-retrieve-tag                        OK
;; STATE-QUERYING FUNCTIONS
;; * registered (file)                             OK
;; * state (file)                                  OK
;; - dir-status-files (dir files uf)               OK
;; * working-revision (file)                       OK
;; * checkout-model (files)                        OK
;; - mode-line-string (file)                       OK
;; STATE-CHANGING FUNCTIONS
;; * create-repo ()                                OK
;; * register (files &optional rev comment)        OK
;; - responsible-p (file)                          OK
;; - receive-file (file rev)                       NOT NEEDED
;; - unregister (file)                             OK
;; * checkin (files comment rev)                   OK
;; - checkin-patch (patch-string comment)          OK
;; * find-revision (file rev buffer)               OK
;; * checkout (file &optional rev)                 OK
;; * revert (file &optional contents-done)         OK
;; - merge-file (file rev1 rev2)            It would be possible to merge
;;                                          changes into a single file, but
;;                                          when committing they wouldn't
;;                                          be identified as a merge
;;                                          by git, so it's probably
;;                                          not a good idea.
;; - merge-news (file)                      see `merge-file'
;; - mark-resolved (files)                         OK
;; - steal-lock (file &optional revision)          NOT NEEDED
;; - get-change-comment (files rev)                OK
;; HISTORY FUNCTIONS
;; * print-log (files buffer &optional shortlog start-revision limit)   OK
;; * incoming-revision (&optional upstream-location refresh)   OK
;; - log-search (buffer pattern)                   OK
;; - log-view-mode ()                              OK
;; - show-log-entry (revision)                     OK
;; - comment-history (file)                        ??
;; - update-changelog (files)                      COULD BE SUPPORTED
;; * diff (file &optional rev1 rev2 buffer async)  OK
;; - revision-completion-table (files)             OK
;; - annotate-command (file buf &optional rev)     OK
;; - annotate-time ()                              OK
;; - annotate-current-time ()                      NOT NEEDED
;; - annotate-extract-revision-at-line ()          OK
;; TAG/BRANCH SYSTEM
;; - create-tag (dir name branchp)                 OK
;; - retrieve-tag (dir name update)                OK
;; MISCELLANEOUS
;; - make-version-backups-p (file)                 NOT NEEDED
;; - previous-revision (file rev)                  OK
;; - next-revision (file rev)                      OK
;; - file-name-changes (rev)                       OK
;; - check-headers ()                              COULD BE SUPPORTED
;; - delete-file (file)                            OK
;; - rename-file (old new)                         OK
;; - find-file-hook ()                             OK
;; - conflicted-files                              OK
;; - repository-url (file-or-dir)                  OK
;; - prepare-patch (rev)                           OK

;;; Code:

(require 'cl-lib)
(require 'vc-dispatcher)
(eval-when-compile
  (require 'subr-x) ; for string-trim-right
  (require 'vc)
  (require 'vc-dir))

;; Pacify "free variable" warning.
(defvar log-edit-font-lock-keywords)

(defgroup vc-git nil
  "VC Git backend."
  :version "24.1"
  :group 'vc)

(defcustom vc-git-diff-switches t
  "String or list of strings specifying switches for Git diff under VC.
If nil, use the value of `vc-diff-switches'.  If t, use no switches."
  :type '(choice (const :tag "Unspecified" nil)
		 (const :tag "None" t)
		 (string :tag "Argument String")
		 (repeat :tag "Argument List" :value ("") string))
  :version "23.1")

(defcustom vc-git-annotate-switches nil
  "String or list of strings specifying switches for Git blame under VC.
If nil, use the value of `vc-annotate-switches'.  If t, use no switches.

Tip: Set this to \"-w\" to make Git blame ignore whitespace when
comparing changes.  See Man page `git-blame' for more."
  :type '(choice (const :tag "Unspecified" nil)
		 (const :tag "None" t)
		 (string :tag "Argument String")
		 (repeat :tag "Argument List" :value ("") string))
  :version "25.1")

;; Check if local value of `vc-git-annotate-switches' is safe.
;; Currently only "-w" (ignore whitespace) is considered safe, but
;; this list might be extended in the future (probably most options
;; are perfectly safe.)
;;;###autoload(put 'vc-git-annotate-switches 'safe-local-variable (lambda (switches) (equal switches "-w")))

(defcustom vc-git-log-switches nil
  "String or list of strings giving Git log switches for non-shortlogs."
  :type '(choice (const :tag "None" nil)
                 (string :tag "Argument String")
                 (repeat :tag "Argument List" :value ("") string))
  :version "28.1")

(defcustom vc-git-shortlog-switches nil
  "String or list of strings giving Git log switches for shortlogs."
  :type '(choice (const :tag "None" nil)
                 (string :tag "Argument String")
                 (repeat :tag "Argument List" :value ("") string))
  :version "30.1")

(defcustom vc-git-file-name-changes-switches '("-M" "-C")
  "String or list of string to pass to Git when finding previous names.

This option should usually at least contain '-M'.  You can adjust
the flags to change the similarity thresholds (default 50%).  Or
add `--find-copies-harder' (slower in large projects, since it
uses a full scan)."
  :type '(choice (const :tag "None" nil)
                 (string :tag "Argument String")
                 (repeat :tag "Argument List" :value ("") string))
  :version "30.1")

(defcustom vc-git-resolve-conflicts 'default
  "Whether to mark conflicted file as resolved upon saving.
That is performed after all conflict markers in it have been removed.

If this is t and there are no more conflict markers in the file,
VC will mark the conflicts in the saved file as resolved.

If the value is `unstage-maybe', and no merge, rebase or similar
operation is in progress, then after the last conflict is resolved, also
clear the staging area.

A value of `default' means to use the value of `vc-resolve-conflicts'."
  :type '(choice (const :tag "Don't resolve" nil)
                 (const :tag "Resolve" t)
                 (const :tag "Resolve and maybe unstage all files"
                        unstage-maybe)
                 (const :tag "Use vc-resolve-conflicts" default))
  :version "31.1")

(defcustom vc-git-program "git"
  "Name of the Git executable (excluding any arguments)."
  :version "24.1"
  :type 'string)

(defcustom vc-git-root-log-format
  '("%d%h..: %an %ad %s"
    ;; The first shy group matches the characters drawn by --graph.
    ;; We use numbered groups because `log-view-message-re' wants the
    ;; revision number to be group 1.
    "^\\(?:[-.*/\\| ]+ \\)?\\(?2: ([^)]+)\\)?\\(?1:[0-9a-z]+\\)\\.\\.: \
\\(?3:.*?\\)[ \t]+\\(?4:[0-9]\\{4\\}-[0-9]\\{2\\}-[0-9]\\{2\\}\\)"
    ((1 'log-view-message)
     (2 'change-log-list nil lax)
     (3 'change-log-name)
     (4 'change-log-date)))
  "Git log format for `vc-print-root-log'.
This should be a list (FORMAT REGEXP KEYWORDS), where FORMAT is a
format string (which is passed to \"git log\" via the argument
\"--pretty=tformat:FORMAT\"), REGEXP is a regular expression
matching the resulting Git log output, and KEYWORDS is a list of
`font-lock-keywords' for highlighting the Log View buffer."
  :type '(list string regexp (repeat sexp))
  :version "24.1")

(defcustom vc-git-commits-coding-system 'utf-8
  "Default coding system for sending commit log messages to Git.

Should be consistent with the Git config value i18n.commitEncoding,
and should also be consistent with `locale-coding-system'."
  :type '(coding-system :tag "Coding system to encode Git commit logs")
  :version "25.1")

(defcustom vc-git-log-output-coding-system 'utf-8
  "Default coding system for receiving log output from Git.

Should be consistent with the Git config value i18n.logOutputEncoding."
  :type '(coding-system :tag "Coding system to decode Git log output")
  :version "25.1")

(defcustom vc-git-grep-template "git --no-pager grep -n <C> -e <R> -- <F>"
  "The default command to run for \\[vc-git-grep].
The following place holders should be present in the string:
 <C> - place to put the options like -i.
 <F> - file names and wildcards to search.
 <R> - the regular expression searched for."
  :type 'string
  :version "27.1")

(defcustom vc-git-show-stash t
  "How much of the git stash list to show by default.
Default t means all, otherwise an integer specifying the maximum
number to show.  A text button is always shown allowing you to
toggle display of the entire list."
  :type `(choice (const :tag "All" t)
                 (integer :tag "Limit"
                          :validate
                          ,(lambda (widget)
                             (unless (>= (widget-value widget) 0)
                               (widget-put widget :error
                                           "Invalid value: must be a non-negative integer")
                               widget))))
  :version "27.1")

(defcustom vc-git-revision-complete-only-branches nil
  "Control whether tags are returned by revision completion for Git.

When non-nil, only branches and remotes will be returned by
`vc-git-revision-completion-table'.  This is used by various VC
commands when completing branch names.  When nil, tags are also
included in the completions."
  :type 'boolean
  :version "28.1")

;; History of Git commands.
(defvar vc-git-history nil)

;; Default to t because commands which don't support literal pathspecs
;; ignore the environment variable silently.
(defvar vc-git-use-literal-pathspecs t
  "Non-nil to treat pathspecs in commands literally.
Good example of file name that needs this: \"test[56].xx\".")

;; Clear up the cache to force vc-call to check again and discover
;; new functions when we reload this file.
(put 'Git 'vc-functions nil)

;;; BACKEND PROPERTIES

(defun vc-git-revision-granularity () 'repository)
(defun vc-git-checkout-model (_files) 'implicit)
(defun vc-git-update-on-retrieve-tag () nil)

;;; STATE-QUERYING FUNCTIONS

;;;###autoload (defun vc-git-registered (file)
;;;###autoload   "Return non-nil if FILE is registered with git."
;;;###autoload   (if (vc-find-root file ".git")       ; Short cut.
;;;###autoload       (progn
;;;###autoload         (load "vc-git" nil t)
;;;###autoload         (vc-git-registered file))))

(defun vc-git-registered (file)
  "Check whether FILE is registered with git."
  (let ((dir (vc-git-root file)))
    (and dir
         ;; If git(1) isn't installed then the `with-demoted-errors'
         ;; below will mean we get an error message echoed about that
         ;; fact with every `find-file'.  That's noisy, and inconsistent
         ;; with other backend's `vc-*-registered' functions which are
         ;; quieter in the case that the VCS isn't installed.  So check
         ;; up here that git(1) is available.  See also bug#18481.
         (executable-find vc-git-program t)
         (with-temp-buffer
           (let* (process-file-side-effects
                  ;; Do not use the `file-name-directory' here: git-ls-files
                  ;; sometimes fails to return the correct status for relative
                  ;; path specs.
                  ;; See also: https://marc.info/?l=git&m=125787684318129&w=2
                  (name (file-relative-name file dir))
                  (str (with-demoted-errors "Error: %S"
                         (cd dir)
                         (vc-git--out-ok "ls-files" "-c" "-z" "--" name)
                         ;; If result is empty, use ls-tree to check for deleted
                         ;; file.
                         (when (eq (point-min) (point-max))
                           (vc-git--out-ok "ls-tree" "--name-only" "-z" "HEAD"
                                           "--" name))
                         (buffer-string))))
             (and str
                  (> (length str) (length name))
                  (string= (substring str 0 (1+ (length name)))
                           (concat name "\0"))))))))

(defvar vc-git--program-version nil)

(connection-local-set-profile-variables
 'vc-git-connection-default-profile
 '((vc-git--program-version . nil)))

(connection-local-set-profiles
 '(:application vc-git)
 'vc-git-connection-default-profile)

(defun vc-git--program-version ()
  (with-connection-local-application-variables 'vc-git
   (or vc-git--program-version
       (let ((version-string
              (vc-git--run-command-string nil "version")))
         (setq-connection-local
              vc-git--program-version
              (if (and version-string
                       ;; Some Git versions append additional strings
                       ;; to the numerical version string. E.g., Git
                       ;; for Windows appends ".windows.N", while Git
                       ;; for Mac appends " (Apple Git-N)". Capture
                       ;; numerical version and ignore the rest.
                       (string-match "git version \\([0-9][0-9.]+\\)"
                                     version-string))
                  (string-trim-right (match-string 1 version-string) "\\.")
                "0"))))))

(defun vc-git--git-path (&optional path)
  "Resolve .git/PATH for the current working tree.
In particular, handle the case where this is a linked working
tree, such that .git is a plain file.

See the --git-dir and --git-path options to git-rev-parse(1)."
  (if (and path (not (string-empty-p path)))
      ;; Canonicalize in this branch because --git-dir always returns
      ;; an absolute file name.
      (expand-file-name
       (string-trim-right
        (vc-git--run-command-string nil "rev-parse"
                                    "--git-path" path)))
    (concat (string-trim-right
             (vc-git--run-command-string nil "rev-parse" "--git-dir"))
            "/")))

(defun vc-git--git-status-to-vc-state (code-list)
  "Convert CODE-LIST to a VC status.

Each element of CODE-LIST comes from the first two characters of
a line returned by `git status --porcelain' and should be passed
in the order given by `git status'."
  ;; It is necessary to allow CODE-LIST to be a list because sometimes git
  ;; status returns multiple lines, e.g. for a file that is removed from
  ;; the index but is present in the HEAD and working tree.
  (pcase code-list
    ('nil 'up-to-date)
    (`(,code)
     (pcase code
       ("!!" 'ignored)
       ("??" 'unregistered)
       ("D " 'removed)
       (_ (cond
           ((string-match-p "^.D$" code) 'missing)
           ((string-match-p "^[ M]+$" code) 'edited)
           ((string-match-p "^[ A]+$" code) 'added)
           ((string-match-p "^[ U]+$" code) 'conflict)
           (t 'edited)))))
    ;;  I know of two cases when git state returns more than one element,
    ;;  in both cases returning '("D " "??")':
    ;;  1. When a file is removed from the index but present in the
    ;;     HEAD and working tree.
    ;;  2. When a file A is renamed to B in the index and then back to A
    ;;     in the working tree.
    ;;  In both of these instances, `unregistered' is a reasonable response.
    ('("D " "??") 'unregistered)
    ;;  In other cases, let us return `edited'.
    (_ 'edited)))

(defun vc-git-state (file)
  "Git-specific version of `vc-state'."
  ;; It can't set `needs-update' or `needs-merge'. The rough
  ;; equivalent would be that upstream branch for current branch is in
  ;; fast-forward state i.e. current branch is direct ancestor of
  ;; corresponding upstream branch, and the file was modified
  ;; upstream.  We'd need to check against the upstream tracking
  ;; branch for that (an extra process call or two).
  (let* ((args
          `("status" "--porcelain" "-z" "--untracked-files"
            ,@(and (version<= "1.7.6.3" (vc-git--program-version))
                   '("--ignored"))
            "--"))
         (status (apply #'vc-git--run-command-string file args))
         (root (vc-git-root default-directory))
         (file-rel (file-relative-name file root)))
    (if (null status)
        ;; If status is nil, there was an error calling git, likely because
        ;; the file is not in a git repo.
        'unregistered
      ;; If this code is adapted to parse 'git status' for a directory,
      ;; note that a renamed file takes up two null values and needs to be
      ;; treated slightly more carefully.
      (vc-git--git-status-to-vc-state
       ;; Work around Git bug demonstrated in Emacs bug#81625: this 'git
       ;; status' call can return results for files other than FILE.
       ;; Match on FILE-REL because --porcelain means results are always
       ;; relative to the repository root.
       (cl-loop for line in (split-string status "\0" t)
                when (equal (substring line 3) file-rel)
                collect (substring line 0 2))))))

(defun vc-git-working-revision (_file)
  "Git-specific version of `vc-working-revision'."
  (let (process-file-side-effects)
    (vc-git--rev-parse "HEAD")))

(defun vc-git--symbolic-ref (file)
  (or
   (vc-file-getprop file 'vc-git-symbolic-ref)
   (let* (process-file-side-effects
          (str (vc-git--run-command-string nil "symbolic-ref" "HEAD")))
     (vc-file-setprop file 'vc-git-symbolic-ref
                      (if str
                          (if (string-match "^\\(refs/heads/\\)?\\(.+\\)$" str)
                              (match-string 2 str)
                            str))))))

(defun vc-git-mode-line-string (file)
  "Return a string for `vc-mode-line' to put in the mode line for FILE."
  (pcase-let* ((backend-name "Git")
               (state (vc-state file))
               (`(,state-echo ,face ,indicator)
                (vc-mode-line-state state))
               (rev (vc-working-revision file 'Git))
               (disp-rev (or (vc-git--symbolic-ref file)
                             (and rev (substring rev 0 7))))
               (state-string (concat (unless (eq vc-display-status 'no-backend)
                                       backend-name)
                                     indicator disp-rev)))
    (propertize state-string 'face face 'help-echo
                (concat state-echo " under the " backend-name
                        " version control system"
                        "\nCurrent revision: " rev))))

(cl-defstruct (vc-git-extra-fileinfo
            (:copier nil)
            (:constructor vc-git-create-extra-fileinfo
                          (old-perm new-perm &optional rename-state orig-name))
            (:conc-name vc-git-extra-fileinfo->))
  old-perm new-perm   ;; Permission flags.
  rename-state        ;; Rename or copy state.
  orig-name)          ;; Original name for renames or copies.

(defun vc-git-escape-file-name (name)
  "Escape filename NAME if necessary."
  (if (string-match "[\n\t\"\\]" name)
      (concat "\""
              (mapconcat (lambda (c)
                   (pcase c
                     (?\n "\\n")
                     (?\t "\\t")
                     (?\\ "\\\\")
                     (?\" "\\\"")
                     (_ (char-to-string c))))
                 name)
              "\"")
    name))

(defun vc-git-file-type-as-string (old-perm new-perm)
  "Return a string describing the file type based on its permissions."
  (let* ((old-type (ash (or old-perm 0) -9))
	 (new-type (ash (or new-perm 0) -9))
	 (str (pcase new-type
		(?\100  ;; File.
		 (pcase old-type
		   (?\100 nil)
		   (?\120 "   (type change symlink -> file)")
		   (?\160 "   (type change subproject -> file)")))
		 (?\120  ;; Symlink.
		  (pcase old-type
		    (?\100 "   (type change file -> symlink)")
		    (?\160 "   (type change subproject -> symlink)")
		    (_ "   (symlink)")))
		  (?\160  ;; Subproject.
		   (pcase old-type
		     (?\100 "   (type change file -> subproject)")
		     (?\120 "   (type change symlink -> subproject)")
		     (_ "   (subproject)")))
                  (?\110 nil)  ;; Directory (internal, not a real git state).
		  (?\000  ;; Deleted or unknown.
		   (pcase old-type
		     (?\120 "   (symlink)")
		     (?\160 "   (subproject)")))
		  (_ (format "   (unknown type %o)" new-type)))))
    (cond (str (propertize str 'face 'font-lock-comment-face))
          ((eq new-type ?\110) "/")
          (t ""))))

(defun vc-git-rename-as-string (state extra)
  "Return a string describing the copy or rename associated with INFO,
or an empty string if none."
  (let ((rename-state (when extra
			(vc-git-extra-fileinfo->rename-state extra))))
    (if rename-state
        (propertize
         (concat "   ("
                 (if (eq rename-state 'copy) "copied from "
                   (if (eq state 'added) "renamed from "
                     "renamed to "))
                 (vc-git-escape-file-name
                  (vc-git-extra-fileinfo->orig-name extra))
                 ")")
         'face 'font-lock-comment-face)
      "")))

(defun vc-git-permissions-as-string (old-perm new-perm)
  "Format a permission change as string."
  (propertize
   (if (or (not old-perm)
           (not new-perm)
           (eq 0 (logand ?\111 (logxor old-perm new-perm))))
       "  "
     (if (eq 0 (logand ?\111 old-perm)) "+x" "-x"))
  'face 'vc-dir-header))

(defun vc-git-dir-printer (info)
  "Pretty-printer for the vc-dir-fileinfo structure."
  (let* ((isdir (vc-dir-fileinfo->directory info))
         (state (if isdir "" (vc-dir-fileinfo->state info)))
         (display-state (cond (isdir "")
                              ((vc-dir-fileinfo->display-state info))
                              ((vc-dir-fileinfo->state info))))
         (extra (vc-dir-fileinfo->extra info))
         (old-perm (when extra (vc-git-extra-fileinfo->old-perm extra)))
         (new-perm (when extra (vc-git-extra-fileinfo->new-perm extra))))
    (insert
     "  "
     (propertize (format "%c" (if (vc-dir-fileinfo->marked info) ?* ? ))
                 'face 'vc-dir-mark-indicator)
     "  "
     (propertize
      (format "%-12s" display-state)
      'face (cond ((eq display-state 'up-to-date)
                   'vc-dir-status-up-to-date)
                  ((member display-state '(missing conflict "committing"))
                   'vc-dir-status-warning)
                  ((eq display-state 'ignored)
                   'vc-dir-status-ignored)
                  (t 'vc-dir-status-edited))
      'mouse-face 'highlight
      'keymap vc-dir-status-mouse-map)
     "  " (vc-git-permissions-as-string old-perm new-perm)
     "    "
     (propertize (vc-git-escape-file-name (vc-dir-fileinfo->name info))
                 'face (if isdir 'vc-dir-directory
                         'vc-dir-file)
		 'help-echo
		 (if isdir
		     "Directory\nVC operations can be applied to it\nmouse-3: Pop-up menu"
		   "File\nmouse-3: Pop-up menu")
		 'keymap vc-dir-filename-mouse-map
		 'mouse-face 'highlight)
     (vc-git-file-type-as-string old-perm new-perm)
     (vc-git-rename-as-string state extra))))

(cl-defstruct (vc-git-dir-status-state
               (:copier nil)
               (:conc-name vc-git-dir-status-state->))
  ;; Current stage.
  stage
  ;; List of files still to be processed.
  files
  ;; Update function to be called at the end.
  update-function
  ;; Hash table of entries for files we've computed so far.
  (hash (make-hash-table :test 'equal)))

(defsubst vc-git-dir-status-update-file (state filename file-state file-info)
  (puthash filename (list file-state file-info)
           (vc-git-dir-status-state->hash state))
  (setf (vc-git-dir-status-state->files state)
        (delete filename (vc-git-dir-status-state->files state))))

(defun vc-git-after-dir-status-stage (git-state)
  "Process sentinel for the various dir-status stages."
  (let (next-stage
        (files (vc-git-dir-status-state->files git-state)))
    ;; First stage is always update-index.
    ;;   After that, if no commits yet, ls-files-added.
    ;;   Otherwise (there are commits), diff-index then ls-files-missing.
    ;;     After ls-files-missing, if FILES non-nil, ls-files-up-to-date.
    ;;     After ls-files-missing, if FILES     nil, ls-files-conflict.
    ;; Then always ls-files-unknown.
    ;; Finally, if FILES non-nil, ls-files-ignored.
    (goto-char (point-min))
    (pcase (vc-git-dir-status-state->stage git-state)
      ('update-index
       (setq next-stage (if (vc-git--empty-db-p) 'ls-files-added 'diff-index)))
      ('ls-files-added
       (setq next-stage 'ls-files-unknown)
       (while (re-search-forward "\\([0-7]\\{6\\}\\) [0-9a-f]\\{40\\} 0\t\\([^\0]+\\)\0" nil t)
         (let ((new-perm (string-to-number (match-string 1) 8))
               (name (match-string 2)))
           (vc-git-dir-status-update-file
            git-state name 'added
            (vc-git-create-extra-fileinfo 0 new-perm)))))
      ('ls-files-up-to-date
       (setq next-stage 'ls-files-unknown)
       (while (re-search-forward "\\([0-7]\\{6\\}\\) [0-9a-f]\\{40\\} \\([0-3]\\)\t\\([^\0]+\\)\0" nil t)
         (let* ((perm (string-to-number (match-string 1) 8))
                (state (match-string 2))
                (name (match-string 3))
                (file-info (vc-git-create-extra-fileinfo perm perm)))
           (if (equal state "0")
               (unless (gethash name (vc-git-dir-status-state->hash git-state))
                 ;; `diff-index' stage has not produced a more precise info.
                 (vc-git-dir-status-update-file
                  git-state name 'up-to-date file-info))
             ;; `diff-index' assigns `edited' status to conflicted
             ;; files, so we can't do the above in both cases.
             (vc-git-dir-status-update-file
              git-state name 'conflict file-info)))))
      ('ls-files-conflict
       (setq next-stage 'ls-files-unknown)
       ;; It's enough to look for "3" to notice a conflict.
       (while (re-search-forward "\\([0-7]\\{6\\}\\) [0-9a-f]\\{40\\} 3\t\\([^\0]+\\)\0" nil t)
         (let ((perm (string-to-number (match-string 1) 8))
               (name (match-string 2)))
           (vc-git-dir-status-update-file
            git-state name 'conflict
            (vc-git-create-extra-fileinfo perm perm)))))
      ('ls-files-missing
       (setq next-stage (if files 'ls-files-up-to-date 'ls-files-conflict))
       (while (re-search-forward "\\([^\0]*?\\)\0" nil t 1)
         (vc-git-dir-status-update-file git-state (match-string 1) 'missing
                                        (vc-git-create-extra-fileinfo 0 0))))
      ('ls-files-unknown
       (when files (setq next-stage 'ls-files-ignored))
       (while (re-search-forward "\\([^\0]*?\\)\0" nil t 1)
         (vc-git-dir-status-update-file git-state (match-string 1) 'unregistered
                                        (vc-git-create-extra-fileinfo 0 0))))
      ('ls-files-ignored
       (while (re-search-forward "\\([^\0]*?\\)\0" nil t 1)
         (vc-git-dir-status-update-file git-state (match-string 1) 'ignored
                                        (vc-git-create-extra-fileinfo 0 0))))
      ('diff-index
       ;; This is output from 'git diff-index' without --cached.
       ;; Therefore this stage compares HEAD and the working tree and
       ;; ignores the index (cf. git-diff-index(1) "RAW OUTPUT FORMAT").
       ;; In particular that means it cannot distinguish between
       ;; `removed' (deletion staged) and `missing' (deleted only in
       ;; working tree).  Set them all to `removed' and then do
       ;; `ls-files-missing' as the next stage to possibly change some
       ;; of those just set to `removed', to `missing'.
       (setq next-stage 'ls-files-missing)
       (while (re-search-forward
               ":\\([0-7]\\{6\\}\\) \\([0-7]\\{6\\}\\) [0-9a-f]\\{40\\} [0-9a-f]\\{40\\} \\(\\([ADMUT]\\)\0\\([^\0]+\\)\\|\\([CR]\\)[0-9]*\0\\([^\0]+\\)\0\\([^\0]+\\)\\)\0"
               nil t 1)
         (let ((old-perm (string-to-number (match-string 1) 8))
               (new-perm (string-to-number (match-string 2) 8))
               (state (or (match-string 4) (match-string 6)))
               (name (or (match-string 5) (match-string 7)))
               (new-name (match-string 8)))
           (if new-name                 ; Copy or rename.
               (if (eq ?C (string-to-char state))
                   (vc-git-dir-status-update-file
                    git-state new-name 'added
                    (vc-git-create-extra-fileinfo old-perm new-perm
                                                  'copy name))
                 (vc-git-dir-status-update-file
                  git-state name 'removed
                  (vc-git-create-extra-fileinfo 0 0 'rename new-name))
                 (vc-git-dir-status-update-file
                  git-state new-name 'added
                  (vc-git-create-extra-fileinfo old-perm new-perm
                                                'rename name)))
             (vc-git-dir-status-update-file
              git-state name (pcase (string-to-char state)
                               (?M 'edited)
                               (?A 'added)
                               (?C 'added)
                               (?D 'removed)
                               (?U 'edited)  ;; FIXME
                               (?T 'edited)) ;; FIXME
              (vc-git-create-extra-fileinfo old-perm new-perm)))))))
    ;; If we had files but now we don't, it's time to stop.
    (when (and files (not (vc-git-dir-status-state->files git-state)))
      (setq next-stage nil))
    (setf (vc-git-dir-status-state->stage git-state) next-stage)
    (setf (vc-git-dir-status-state->files git-state) files)
    (if next-stage
        (vc-git-dir-status-goto-stage git-state)
      (funcall (vc-git-dir-status-state->update-function git-state)
               (let ((result nil))
                 (maphash (lambda (key value)
                            (push (cons key value) result))
                          (vc-git-dir-status-state->hash git-state))
                 result)
               nil))))

;; Follows vc-git-command (or vc-do-async-command), which uses vc-do-command
;; from vc-dispatcher.
(declare-function vc-exec-after "vc-dispatcher" (code &optional okstatus proc))
;; Follows vc-exec-after.
(declare-function vc-set-async-update "vc-dispatcher" (process-buffer))

(declare-function vc-dir-maybe-narrow-and-show-more-button "vc-dir")

(defun vc-git-dir-status-goto-stage (git-state)
  ;; TODO: Look into reimplementing this using `git status --porcelain=v2'.
  (require 'vc-dir)
  (cl-flet ((git-cmd (&rest args)
              (set-process-query-on-exit-flag
               (apply #'vc-git-command (current-buffer) 'async args)
               nil)))
    (let ((files (vc-git-dir-status-state->files git-state))
          (allowed-exit 1)
          (limit vc-dir-process-output-limit))
      (erase-buffer)
      (pcase (vc-git-dir-status-state->stage git-state)
        ('update-index
         (if files
             (progn (git-cmd files "add" "--refresh" "--")
                    ;; git-add exits 128 if some of FILES are untracked;
                    ;; we can ignore that (bug#79999).
                    (setq allowed-exit 128))
           (git-cmd nil "update-index" "--refresh")))
        ('ls-files-added
         (git-cmd files "ls-files" "-z" "-c" "-s" "--"))
        ('ls-files-up-to-date
         (git-cmd files "ls-files" "-z" "-c" "-s" "--"))
        ('ls-files-conflict
         (git-cmd files "ls-files" "-z" "-u" "--"))
        ('ls-files-missing
         (git-cmd files "ls-files" "-z" "-d" "--"))
        ('ls-files-unknown
         (git-cmd files "ls-files" "-z" "-o" "--exclude-standard" "--"))
        ('ls-files-ignored
         (git-cmd files "ls-files" "-z" "-o" "-i" "--directory"
                  "--no-empty-directory" "--exclude-standard" "--"))
        ;; --relative added in Git 1.5.5.
        ('diff-index
         (git-cmd files "diff-index" "--relative" "-z" "-M" "HEAD" "--")))
      (vc-run-delayed-success allowed-exit
        (let ((vc-dir-process-output-limit limit))
          (vc-dir-maybe-narrow-and-show-more-button
           "(reported states may be incorrect)")
          (vc-git-after-dir-status-stage git-state))))))

(defun vc-git-dir-status-files (_dir files update-function)
  "Return a list of (FILE STATE EXTRA) entries for DIR."
  ;; Further things that would have to be fixed later:
  ;; - how to handle unregistered directories
  ;; - how to support vc-dir on a subdir of the project tree
  (vc-git-dir-status-goto-stage
   (make-vc-git-dir-status-state :stage 'update-index
                                 :files files
                                 :update-function update-function)))

(defun vc-git-working-branch ()
  "Return the name of the current branch, or nil if HEAD is detached."
  (vc-git--out-match '("symbolic-ref" "HEAD")
                     "^\\(refs/heads/\\)?\\(.+\\)$" 2))

(defun vc-git--branch-remotes (&optional branch)
  "Return alist of configured remote branches for BRANCH.
BRANCH defaults to the current branch.
If there is a configured upstream, return the remote-tracking branch
with key `upstream'.  If there is a distinct configured push remote,
return the remote-tracking branch there with key `push'.
A configured push remote that's just the same as the upstream remote is
ignored because that means we're not actually in a triangular workflow."
  ;; Possibly we could simplify this using @{push}, but that may involve
  ;; an unwanted dependency on the setting of push.default.
  (cl-flet ((get (key)
              (string-trim-right (vc-git--out-str "config" key))))
    (let* ((branch (or branch (vc-git-working-branch)))
           (pull (get (format "branch.%s.remote" branch)))
           (merge (string-remove-prefix "refs/heads/"
                                        (get (format "branch.%s.merge"
                                                     branch))))
           (push (get (format "branch.%s.pushRemote" branch)))
           (push (if (string-empty-p push)
                     (get "remote.pushDefault")
                   push))
           (alist (and (not (string-empty-p pull))
                       (not (string-empty-p merge))
                       `((upstream . ,(format "%s/%s" pull merge))))))
      (if (or (string-empty-p push) (equal push pull))
          alist
        (cl-acons 'push (format "%s/%s" push branch) alist)))))

(defun vc-git-trunk-or-topic-p (&optional branch)
  "Return `topic' if branch has distinct pull and push remotes, else nil.
This is able to identify topic branches for certain forge workflows."
  (let ((remotes (vc-git--branch-remotes branch)))
    (and (assq 'upstream remotes) (assq 'push remotes) 'topic)))

(declare-function vc-trunk-or-topic-p "vc")

(defun vc-git-topic-outgoing-base ()
  "Return the outgoing base for the current branch as a string.
This works by considering the current branch as a topic branch
(whether or not it actually is).

If there is a distinct push remote for this branch, assume the target
for unintegrated changes is the tracking branch, and return that.

Otherwise, fall back to the following algorithm, which requires that the
corresponding trunk exists as a local branch.  Find all merge bases
between the current branch and either all local trunks, if there are any
positively identified trunks, or just all local branches.  Each of these
is a commit on the current branch.  Use `git merge-base --independent'
on them all to find the topologically most recent.  Take the branch for
which that commit is a merge base with the current branch to be the
branch into which the current branch will eventually be merged.  Find
its upstream.  (If there is more than one branch whose merge base with
the current branch is that same topologically most recent commit, try
them one-by-one, accepting the first that has an upstream.)"
  (cond*
   ;; Easy case.
   ((bind-and* (remotes (vc-git--branch-remotes))
               (_ (assq 'push remotes))
               (upstream (assq 'upstream remotes)))
    (cdr upstream))
   ;; Fallback algorithm.
   ((bind* (branches (vc-git-branches))
           (current (car branches))
           ;; If there are any branches we can positively identify as
           ;; trunks, consider only those.
           (trunks (cl-remove-if-not (lambda (b)
                                       (eq (vc-trunk-or-topic-p b 'Git)
                                           'trunk))
                                     branches))
           (branches (or trunks branches))
           raw-merge-bases)
    (with-temp-buffer
      (cl-labels
          ((get-line ()
             (buffer-substring (point) (pos-eol)))
           (git-merge-base (commit1 commit2)
             ;; Return all merge bases between COMMIT1 and COMMIT2.
             ;; Memoized to reduce shelling out to Git
             ;; (that doesn't actually help at present, but may be
             ;; useful in the future).
             (let* ((sorted (sort (list commit1 commit2)))
                    ;; Git branch names may not contain "..".
                    (key (string-join sorted ".."))
                    (val (assoc key raw-merge-bases)))
               (if (consp val)
                   (cdr val)
                 (erase-buffer)
                 (and (apply #'vc-git--out-ok "merge-base" "--all" sorted)
                      (let (res)
                        (goto-char (point-min))
                        (while (not (eobp))
                          (push (get-line) res)
                          (forward-line 1))
                        (setf (alist-get key raw-merge-bases nil nil #'equal)
                              (sort res)))))))
           (branch-merge-bases (branch)
             ;; Return alist mapping merge bases with BRANCH to the
             ;; names of the relevant local branches.
             (let (merge-bases)
               (dolist (other branches)
                 (unless (equal other branch)
                   (dolist (merge-base (git-merge-base other branch))
                     (push other (alist-get merge-base merge-bases
                                            nil nil #'equal)))))
               merge-bases))
           (independent-merge-base (commits)
             ;; Do 'git merge-base --independent' on COMMITS.
             ;; If this command prints more than one result we
             ;; currently just pick the first.
             (erase-buffer)
             (unless (apply #'vc-git--out-ok "merge-base" "--independent"
                            commits)
               (error "`git merge-base --independent' failed"))
             (goto-char (point-min))
             (get-line))
           (branch-upstream (branch)
             ;; Return upstream for BRANCH if it has one.
             (erase-buffer)
             (and (vc-git--out-ok "for-each-ref" "--format=%(upstream:short)"
                                  (format "refs/heads/%s" branch))
                  (goto-char (point-min))
                  (let ((res (get-line)))
                    (and (not (string-empty-p res)) res)))))
        (let* ((merge-bases (branch-merge-bases current))
               ;; Topologically most recent merge base between CURRENT
               ;; and another local branch or branches.
               (indep (independent-merge-base (mapcar #'car merge-bases)))
               ;; Local branches with which INDEP is a merge-base with
               ;; CURRENT.
               (indep-branches (cdr (assoc indep merge-bases))))
          (catch 'ret
            (dolist (target indep-branches)
              (when-let* ((upstream (branch-upstream target)))
                (throw 'ret upstream))))))))))

(declare-function vc-standard-log-outgoing "vc")

(defun vc-git-log-outgoing (buffer upstream-location)
  (vc-standard-log-outgoing 'Git buffer upstream-location 'skip-mergebase))

(defun vc-git-dir--branch-headers ()
  "Return headers for branch-related information."
  (let ((branch (vc-git-working-branch))
        tracking remote-url)
    (if branch
        (when-let* ((branch-merge
                     (vc-git--out-match
                      `("config" ,(concat "branch." branch ".merge"))
                      "^\\(refs/heads/\\)?\\(.+\\)$" 2))
                    (branch-remote
                     (vc-git--out-match
                      `("config" ,(concat "branch." branch ".remote"))
                      "\\([^\n]+\\)" 1)))
          (if (string= branch-remote ".")
              (setq tracking branch-merge
                    remote-url "none (tracking local branch)")
            (setq tracking (concat branch-remote "/" branch-merge)
                  remote-url (vc-git-repository-url
                              default-directory branch-remote))))
      (setq branch "none (detached HEAD)"))
    (cl-flet ((fmt (key value)
                (concat
                 (propertize (format "% -11s: " key) 'face 'vc-dir-header)
                 (propertize value 'face 'vc-dir-header-value))))
      (remove nil (list
                   (fmt "Branch" branch)
                   (and tracking (fmt "Tracking" tracking))
                   (and remote-url (fmt "Remote" remote-url)))))))

(defun vc-git--cmds-in-progress ()
  "Return a list of Git commands in progress in this worktree."
  (let ((gitdir (vc-git--git-path))
        cmds)
    ;; See contrib/completion/git-prompt.sh in git.git.
    (when (file-exists-p (expand-file-name "REVERT_HEAD" gitdir))
      (push 'revert cmds))
    (when (file-exists-p (expand-file-name "CHERRY_PICK_HEAD" gitdir))
      (push 'cherry-pick cmds))
    (when (or (file-directory-p
	       (expand-file-name "rebase-merge" gitdir))
	      (file-exists-p
	       (expand-file-name "rebase-apply/rebasing" gitdir)))
      (push 'rebase cmds))
    (when (file-exists-p
	   (expand-file-name "rebase-apply/applying" gitdir))
      (push 'am cmds))
    (when (file-exists-p (expand-file-name "MERGE_HEAD" gitdir))
      (push 'merge cmds))
    (when (file-exists-p (expand-file-name "BISECT_START" gitdir))
      (push 'bisect cmds))
    cmds))

(defun vc-git-dir--in-progress-headers ()
  "Return headers for Git commands in progress in this worktree."
  (let ((cmds (vc-git--cmds-in-progress)))
    (cl-flet ((fmt (cmd name)
                (when (memq cmd cmds)
                  ;; For now just a heading, key bindings can be added
                  ;; later for various bisect actions.
                  (propertize (format "% -11s: in progress" name)
                              'face 'vc-dir-status-warning))))
      (remove nil (list (fmt 'bisect "Bisect")
                        (fmt 'rebase "Rebase"))))))

(defvar-keymap vc-git-stash-shared-map
  "S" #'vc-git-stash-snapshot
  "C" #'vc-git-stash)

(defvar-keymap vc-git-stash-map
  :parent vc-git-stash-shared-map
  ;; Turn off vc-dir marking
  "<mouse-2>"      #'ignore

  "<down-mouse-3>" #'vc-git-stash-menu
  "C-k"            #'vc-git-stash-delete-at-point
  "="              #'vc-git-stash-show-at-point
  "RET"            #'vc-git-stash-show-at-point
  "A"              #'vc-git-stash-apply-at-point
  "P"              #'vc-git-stash-pop-at-point
  "D"              #'vc-git-stash-delete-at-point)

(defvar-keymap vc-git-stash-button-map
  :parent vc-git-stash-shared-map
  "<mouse-2>" #'push-button
  "RET"     #'push-button)

(defconst vc-git-stash-shared-help
  "\\<vc-git-stash-shared-map>\\[vc-git-stash]: Create named stash\n\\[vc-git-stash-snapshot]: Snapshot: stash from current tree")

(defconst vc-git-stash-list-help (concat "\\<vc-git-stash-map>mouse-3: Show stash menu\n\\[vc-git-stash-show-at-point], =: Show stash\n\\[vc-git-stash-apply-at-point]: Apply stash\n\\[vc-git-stash-pop-at-point]: Apply and remove stash (pop)\n\\[vc-git-stash-delete-at-point]: Delete (drop) stash\n"
                                         vc-git-stash-shared-help))

(defun vc-git--make-button-text (show count1 count2)
  (propertize
   (if show
       (format "Show all stashes (%s)" count2)
     (if (= count1 count2)
         (format "Hide all stashes (%s)" count2)
       (format "Show %s stash%s (of %s)" count1 (if (= count1 1) "" "es") count2)))
   'keymap vc-git-stash-button-map))

(defun vc-git-make-stash-button (show count1 count2)
  (let ((orig-text (vc-git--make-button-text show count1 count2)))
    (make-text-button
     orig-text nil
     'action
     (lambda (counts)
       (let* ((inhibit-read-only t)
              (start (next-single-property-change
                      (point-min) 'vc-git-hideable))
              (end (next-single-property-change
                    start 'vc-git-hideable))
              (state (get-text-property start 'invisible)))
         (add-text-properties
          start end
          `(invisible ,(not state)))
         (save-excursion
           (delete-region (button-start (point)) (button-end (point)))
           (insert (vc-git-make-stash-button
                    (not state) (car counts) (cdr counts))))))
     'button-data (cons count1 count2)
     'help-echo (concat "mouse-2, RET: Show/hide stashes\n" vc-git-stash-shared-help))))

(defvar vc-git-stash-menu-map
  (let ((map (make-sparse-keymap "Git Stash")))
    (define-key map [sn]
      '(menu-item "Snapshot Stash" vc-git-stash-snapshot
		  :help "Create stash from the current tree state"))
    (define-key map [cr]
      '(menu-item "Create Named Stash" vc-git-stash
		  :help "Create named stash"))
    (define-key map [de]
      '(menu-item "Delete Stash" vc-git-stash-delete-at-point
		  :help "Delete (drop) the current stash"))
    (define-key map [ap]
      '(menu-item "Apply Stash" vc-git-stash-apply-at-point
		  :help "Apply the current stash and keep it in the stash list"))
    (define-key map [po]
      '(menu-item "Apply and Remove Stash (Pop)" vc-git-stash-pop-at-point
		  :help "Apply the current stash and remove it (pop)"))
    (define-key map [sh]
      '(menu-item "Show Stash" vc-git-stash-show-at-point
		  :help "Show the contents of the current stash"))
    map))

(defun vc-git-dir--stash-headers ()
  "Return headers describing the current stashes."
  (list
   (concat
    (propertize "Stash      : " 'face 'vc-dir-header)
    (if-let* ((stash-list (vc-git-stash-list)))
        (let* ((len (length stash-list))
               (limit
                (if (integerp vc-git-show-stash)
                    (min vc-git-show-stash len)
                  len))
               (shown-stashes (cl-subseq stash-list 0 limit))
               (hidden-stashes (cl-subseq stash-list limit))
               (all-hideable (or (eq vc-git-show-stash t)
                                 (<= len vc-git-show-stash))))
          (concat
           ;; Button to toggle visibility.
           (if all-hideable
               (vc-git-make-stash-button nil limit limit)
             (vc-git-make-stash-button t vc-git-show-stash len))
           ;; Stash list.
           (when shown-stashes
             (concat
              (propertize "\n"
                          'vc-git-hideable all-hideable)
              (mapconcat
               (lambda (x)
                 (propertize x
                             'face 'vc-dir-header-value
                             'mouse-face 'highlight
                             'vc-git-hideable all-hideable
                             'help-echo vc-git-stash-list-help
                             'keymap vc-git-stash-map))
               shown-stashes
               (propertize "\n"
                           'vc-git-hideable all-hideable))))
           (when hidden-stashes
             (concat
              (propertize "\n"
                          'invisible t
                          'vc-git-hideable t)
              (mapconcat
               (lambda (x)
                 (propertize x
                             'face 'vc-dir-header-value
                             'mouse-face 'highlight
                             'invisible t
                             'vc-git-hideable t
                             'help-echo vc-git-stash-list-help
                             'keymap vc-git-stash-map))
               hidden-stashes
               (propertize "\n"
                           'invisible t
                           'vc-git-hideable t))))))
      (propertize "Nothing stashed"
		  'help-echo vc-git-stash-shared-help
                  'keymap vc-git-stash-shared-map
		  'face 'vc-dir-header-value)))))

(defun vc-git-dir-extra-headers (dir)
  (let ((default-directory dir))
    (string-join
     (append
      ;; Each helper returns a list of headers.  Each header must be a
      ;; propertized string with no final newline.
      (vc-git-dir--branch-headers)
      (vc-git-dir--in-progress-headers)
      (vc-git-dir--stash-headers))
     "\n")))

(defun vc-git-branches ()
  "Return the existing branches, as a list of strings.
The car of the list is the current branch."
  (with-temp-buffer
    ;; 'git branch' is a porcelain command whose output could change in
    ;; the future.
    (vc-git--call nil t "for-each-ref"
                  "--format=%(HEAD) %(refname:short)" "refs/heads/")
    (goto-char (point-min))
    (let (current-branch branches)
      (while (not (eobp))
	(when (looking-at "^\\([ *]\\) \\(.+\\)$")
	  (if (string-equal (match-string 1) "*")
	      (setq current-branch (match-string 2))
	    (push (match-string 2) branches)))
	(forward-line 1))
      (cons current-branch (nreverse branches)))))

;;; STATE-CHANGING FUNCTIONS

(defcustom vc-git-log-edit-summary-target-len nil
  "Target length for Git commit summary lines.
If a number, characters in Summary: lines beyond this length are
displayed in the `vc-git-log-edit-summary-target-warning' face.
A value of any other type means no highlighting.

By setting this to an integer around 50, you can improve the
compatibility of your commit messages with Git commands that
print the summary line in width-constrained contexts.  However,
many commit summaries will need to exceed this length.

See also `vc-git-log-edit-summary-max-len'."
  :type '(choice (const :tag "No target" nil)
                 (natnum :tag "Target length"))
  :safe (lambda (x) (or (not x) (natnump x))))

(defface vc-git-log-edit-summary-target-warning
  '((t :inherit warning))
  "Face for Git commit summary lines beyond the target length.
See `vc-git-log-edit-summary-target-len'.")

(defcustom vc-git-log-edit-summary-max-len 68
  "Maximum length for Git commit summary lines.
If a number, characters in summary lines beyond this length are
displayed in the `vc-git-log-edit-summary-max-warning' face.
A value of any other type means no highlighting.

It is good practice to avoid writing summary lines longer than
this because otherwise the summary line will be truncated in many
contexts in which Git commands display summary lines.

See also `vc-git-log-edit-summary-target-len'."
  :type '(choice (const :tag "No target" nil)
                 (natnum :tag "Target length"))
  :safe (lambda (x) (or (not x) (natnump x))))

(defface vc-git-log-edit-summary-max-warning
  '((t :inherit error))
  "Face for Git commit summary lines beyond the maximum length.
See `vc-git-log-edit-summary-max-len'.")

(defun vc-git-create-repo ()
  "Create a new Git repository."
  (vc-git-command nil 0 nil "init"))

(defun vc-git-register (files &optional _comment)
  "Register FILES into the git version-control system."
  (let (flist dlist)
    (dolist (crt files)
      (if (file-directory-p crt)
	  (push crt dlist)
	(push crt flist)))
    (when flist
      (vc-git-command nil 0 flist "update-index" "--add" "--"))
    (when dlist
      (vc-git-command nil 0 dlist "add"))))

(defalias 'vc-git-responsible-p #'vc-git-root)

(defun vc-git-unregister (file)
  (vc-git-command nil 0 file "rm" "-f" "--cached" "--"))

(declare-function log-edit-mode "log-edit" ())
(declare-function log-edit-toggle-header "log-edit" (header value))
(declare-function log-edit-extract-headers "log-edit" (headers string))
(declare-function log-edit--toggle-amend "log-edit" (last-msg-fn))

(defun vc-git-log-edit-toggle-signoff ()
  "Toggle whether to add the \"Signed-off-by\" line at the end of commit message."
  (interactive)
  (log-edit-toggle-header "Sign-Off" "yes"))

(defun vc-git-log-edit-toggle-no-verify ()
  "Toggle whether to bypass the pre-commit and commit-msg hooks."
  (interactive)
  (log-edit-toggle-header "No-Verify" "yes"))

(defun vc-git-log-edit-toggle-amend ()
  "Toggle whether this will amend the previous commit.
If toggling on, also insert its message into the buffer."
  (interactive)
  (vc-git--assert-allowed-rewrite (vc-git--rev-parse "HEAD"))
  (log-edit--toggle-amend (lambda ()
                            (vc-git-get-change-comment nil "HEAD"))))

(defvar-keymap vc-git-log-edit-mode-map
  :name "Git-Log-Edit"
  "C-c C-s" #'vc-git-log-edit-toggle-signoff
  "C-c C-n" #'vc-git-log-edit-toggle-no-verify
  "C-c C-e" #'vc-git-log-edit-toggle-amend)

(defun vc-git--log-edit-summary-check (limit)
  (and-let* (((re-search-forward "^Summary: " limit t))
             (regex
              (cond ((and (natnump vc-git-log-edit-summary-max-len)
                          (natnump vc-git-log-edit-summary-target-len))
                     (format ".\\{,%d\\}\\(.\\{,%d\\}\\)\\(.*\\)"
                             vc-git-log-edit-summary-target-len
                             (- vc-git-log-edit-summary-max-len
                                vc-git-log-edit-summary-target-len)))
                    ((natnump vc-git-log-edit-summary-max-len)
                     (format ".\\{,%d\\}\\(?2:.*\\)"
                             vc-git-log-edit-summary-max-len))
                    ((natnump vc-git-log-edit-summary-target-len)
                     (format ".\\{,%d\\}\\(.*\\)"
                             vc-git-log-edit-summary-target-len)))))
    (re-search-forward regex limit t)))

(define-derived-mode vc-git-log-edit-mode log-edit-mode "Log-Edit/git"
  "Major mode for editing Git log messages.
It is based on `log-edit-mode', and has Git-specific extensions."
  (setq-local
   log-edit-font-lock-keywords
   (append log-edit-font-lock-keywords
           '((vc-git--log-edit-summary-check
	      (1 'vc-git-log-edit-summary-target-warning prepend t)
              (2 'vc-git-log-edit-summary-max-warning prepend t))))))

(autoload 'vc-switches "vc")

(defun vc-git--log-edit-extract-headers (comment)
  (cl-flet ((boolean-arg-fn (argument)
              (lambda (v) (and (equal v "yes") (list argument)))))
    (log-edit-extract-headers
     `(("Author" . "--author")
       ("Date" . "--date")
       ("Amend" . ,(boolean-arg-fn "--amend"))
       ("No-Verify" . ,(boolean-arg-fn "--no-verify"))
       ("Sign-Off" . ,(boolean-arg-fn "--signoff")))
     comment)))

(cl-defmacro vc-git--with-apply-temp
    ((temp &optional buffer okstatus &rest args) &body body)
  (declare (indent 1))
  `(let ((,temp (make-nearby-temp-file ,(format "git-%s" temp))))
     (unwind-protect (progn ,@body
                            ;; This uses `file-local-name' to strip the
                            ;; TRAMP prefix, not `file-relative-name',
                            ;; because we've had at least one problem
                            ;; report where relativizing the file name
                            ;; meant that Git failed to find it.
                            (vc-git-command ,buffer ,(or okstatus 0)
                                            nil "apply"
                                            ,@(or args '("--cached"))
                                            (file-local-name ,temp)))
       (delete-file ,temp))))

(defmacro vc-git--with-temp-index (&rest body)
  "Execute BODY with a temporary Git index file.
After executing, delete the temporary index.  The index starts empty;
callers may populate it with, e.g., \\='git read-tree HEAD\\='."
  (declare (indent 0) (debug t))
  (cl-with-gensyms (index)
    `(let ((,index (make-nearby-temp-file "git-index")))
       (unwind-protect
           ;; Use `file-local-name' to strip the TRAMP prefix
           ;; from the index.
           (with-environment-variables
               (("GIT_INDEX_FILE" (file-local-name ,index)))
             ,@body)
         (delete-file ,index)))))

(defalias 'vc-git-async-checkins #'always)

(defalias 'vc-git-working-revision-symbol (cl-constantly "HEAD"))

(defun vc-git--checkin (comment &optional files patch-string)
  "Workhorse routine for `vc-git-checkin' and `vc-git-checkin-patch'.
COMMENT is the commit message; must be non-nil.
For a regular checkin, FILES is the list of files to check in.
To check in a patch, PATCH-STRING is the patch text.
It is an error to supply both or neither."
  (unless (xor files patch-string)
    (error "Invalid call to `vc-git--checkin'"))
  (let* ((file1 (or (car files) default-directory))
         (root (vc-git-root file1))
         (default-directory (expand-file-name root))
         (only (or (cdr files)
                   (not (equal root (abbreviate-file-name file1)))))
         (pcsw coding-system-for-write)
         (coding-system-for-write
          ;; On MS-Windows, we must encode command-line arguments in
          ;; the system codepage.
          (if (eq system-type 'windows-nt)
              locale-coding-system
            (or coding-system-for-write vc-git-commits-coding-system)))
         (msg-file
          ;; On MS-Windows, pass the commit log message through a
          ;; file, to work around the limitation that command-line
          ;; arguments must be in the system codepage, and therefore
          ;; might not support the non-ASCII characters in the log
          ;; message.  Handle also remote files.
          (if (eq system-type 'windows-nt)
              (let ((default-directory (or (file-name-directory file1)
                                           default-directory)))
                (make-nearby-temp-file "git-msg"))))
         to-stash)
    (when patch-string
      (unless (zerop (vc-git-command nil t nil "diff" "--cached" "--quiet"))
        ;; Check that what's already staged is compatible with what
        ;; we want to commit (bug#60126).
        ;;
        ;; 1. If the changes to a file in the index are identical to
        ;;    the changes to that file we want to commit, remove the
        ;;    changes from our patch, and let the commit take them
        ;;    from the index.  This is necessary for adding and
        ;;    removing files to work.
        ;;
        ;; 2. If the changes to a file in the index are different to
        ;;    changes to that file we want to commit, then we have to
        ;;    unstage the changes or abort.
        ;;
        ;; 3. If there are changes to a file in the index but we don't
        ;;    want to commit any changes to that file, we need to
        ;;    stash those changes before committing.
        (with-temp-buffer
          ;; If the user has switches like -D, -M etc. in their
          ;; `vc-git-diff-switches', we must pass them here too, or
          ;; our string matches will fail.
          (if vc-git-diff-switches
              (apply #'vc-git-command (current-buffer) t nil
                     "diff" "--cached" (vc-switches 'git 'diff))
            ;; Following code doesn't understand plain diff(1) output.
            (user-error "Cannot commit patch with nil `vc-git-diff-switches'"))
          (goto-char (point-min))
          (let ((pos (point)) file-name file-header file-diff file-beg)
            (while (not (eobp))
              (when (and (looking-at "^diff --git a/\\(.+\\) b/\\(.+\\)")
                         (string= (match-string 1) (match-string 2)))
                (setq file-name (match-string 1)))
              (forward-line 1)          ; skip current "diff --git" line
              (setq file-header (buffer-substring pos (point)))
              (search-forward "diff --git" nil 'move)
              (move-beginning-of-line 1)
              (setq file-diff (buffer-substring pos (point)))
              (cond ((and (setq file-beg
                                (string-search file-diff patch-string))
                          ;; Check that file diff ends with an empty string
                          ;; or the beginning of the next file diff.
                          (string-match-p "\\`\\'\\|\\`diff --git"
                                          (substring patch-string
                                                     (+ file-beg
                                                        (length file-diff)))))
                     (setq patch-string
                           (string-replace file-diff "" patch-string)))
                    ((string-match (format "^%s" (regexp-quote file-header))
                                   patch-string)
                     (if (and file-name
                              (yes-or-no-p
                               (format "Unstage already-staged changes to %s?"
                                       file-name)))
                         (vc-git-command nil 0 file-name "reset" "-q" "--")
                       (user-error "Index not empty")))
                    (t (push file-name to-stash)))
              (setq pos (point))))))
      (unless (string-empty-p patch-string)
        (let (;; Temporarily countermand the let-binding at the
              ;; beginning of this function.
              (coding-system-for-write
               (coding-system-change-eol-conversion
                ;; On DOS/Windows, it is important for the patch file
                ;; to have the Unix EOL format, because Git expects
                ;; that, even on Windows.
                (or pcsw vc-git-commits-coding-system) 'unix)))
          (vc-git--with-apply-temp (patch)
            (with-temp-file patch
              (insert patch-string)))))
      (when to-stash (vc-git--stash-staged-changes to-stash)))
    (let ((files (and only (not patch-string) files))
          (args (vc-git--log-edit-extract-headers comment))
          (buffer (format "*vc-git : %s*" (expand-file-name root)))
          (post
           (lambda ()
             (when (and msg-file (file-exists-p msg-file))
               (delete-file msg-file))
             ;; If PATCH-STRING didn't come from C-x v = or C-x v D, we
             ;; now need to update the working tree to include the
             ;; changes from the commit we just created.
             ;; If there are conflicts we want to favor the working
             ;; tree's version and the version from the commit will just
             ;; show up in the diff of uncommitted changes.
             ;;
             ;; 'git apply --3way --ours' is the way Git provides to
             ;; achieve this.  This requires that the index match the
             ;; working tree and also implies the --index option.  Use a
             ;; temporary index for that.
             (when (and patch-string (not (string-empty-p patch-string)))
               (vc-git--with-temp-index
                 (vc-git-command nil 0 nil "read-tree" "HEAD")
                 ;; This index is scratch for 'git apply --3way',
                 ;; so ignore nonzero exit status (e.g., due to
                 ;; out-of-cone files in a sparse checkout).
                 (vc-git-command nil t nil "add" "--all")
                 (with-temp-buffer
                   (vc-git--with-apply-temp (patch t 1 "--3way")
                     (with-temp-file patch
                       (insert patch-string)))
                   ;; We could delete the following if we could also pass
                   ;; --ours to git-apply, but that is only available in
                   ;; recent versions of Git.  --3way is much older.
                   (cl-loop
                    initially (goto-char (point-min))
                    ;; git-apply doesn't apply Git's usual quotation and
                    ;; escape rules for printing file names so we can do
                    ;; this simple regexp processing.
                    ;; (Passing -z does not affect the relevant output.)
                    while (re-search-forward "^U " nil t)
                    collect (buffer-substring-no-properties (point)
                                                            (pos-eol))
                    into paths
                    finally (when paths
                              (vc-git-command nil 0 paths
                                              "checkout" "--ours"))))))
             (when to-stash
               (vc-git--with-apply-temp (cached)
                 (with-temp-file cached
                   (vc-git-command t 0 nil "stash" "show" "-p")))
               (vc-git-command nil 0 nil "stash" "drop")))))
      (when msg-file
        (let ((coding-system-for-write
               (or pcsw vc-git-commits-coding-system)))
          (write-region (car args) nil msg-file))
        (setq args (cdr args)))
      (setq args (nconc (if msg-file
                            (list "commit" "-F"
                                  (file-local-name msg-file))
                          (list "commit" "-m"))
                        args
                        ;; When operating on the whole tree, better pass
                        ;; "-a" than ".", since "."  fails when we're
                        ;; committing a merge.
                        (and (not patch-string)
                             (if only (list "--only" "--") '("-a")))))
      (if vc-async-checkin
          (let ((proc (apply #'vc-do-async-command buffer root
                             vc-git-program (nconc args files))))
            (set-process-query-on-exit-flag proc t)
            (vc-wait-for-process-before-save
             proc
             "Finishing checking in files...")
            (with-current-buffer buffer
              (vc-run-delayed
                (vc-compilation-mode 'git)
                (funcall post)))
            (vc-set-async-update buffer)
            (list 'async (get-buffer-process buffer)))
        (apply #'vc-git-command nil 0 files args)
        (funcall post)))))

(defun vc-git--mailinfo (patch-string)
  "Pipe PATCH-STRING to git-mailinfo(1) and return an alist of its output.

The alist always contains an entry with key `message'.
This contains the commit log message.
In the case that there is also an alist entry with key \"Subject\", the
first line of the commit message is missing from the `message' entry.
To recover the full commit message, concatenate the \"Subject\" and
`message' entries, interpolating two newline characters.

The alist also always contains an entry with key `patch'.
This contains the patch extracted from PATCH-STRING.
If there is text in PATCH-STRING occurring before the actual hunks but
after the commit message, separated from the latter with a line
consisting of three hyphens, then that extra text is included in this
alist entry.  (This space between the line of three hyphens and the
hunks is conventionally used for a diffstat, and/or additional
explanatory text submitted with the patch but not to be included in the
commit log message.)

The remaining entries in the alist correspond to the information
returned by git-mailinfo(1) on standard output.  These specify the
authorship and date information for the commit, and sometimes the first
line of the commit message in an entry with key \"Subject\"."
  (let ((input-file (make-nearby-temp-file "git-mailinfo-input"))
        (msg-file (make-nearby-temp-file "git-mailinfo-msg"))
        (patch-file (make-nearby-temp-file "git-mailinfo-patch"))
        (coding-system-for-read (or coding-system-for-read
                                    vc-git-log-output-coding-system))
        res)
    (unwind-protect
        (with-temp-buffer
          (let ((coding-system-for-write
                 ;; Git expects Unix line endings here even on Windows.
                 (coding-system-change-eol-conversion
                  (or coding-system-for-write vc-git-commits-coding-system)
                  'unix)))
            (with-temp-file input-file
              (insert patch-string)))
          (let ((coding-system-for-write
                 ;; On MS-Windows, we must encode command-line arguments
                 ;; in the system codepage.
                 (if (eq system-type 'windows-nt)
                     locale-coding-system
                   coding-system-for-write)))
            (vc-git--call input-file t "mailinfo"
                          (file-local-name msg-file)
                          (file-local-name patch-file)))
          (goto-char (point-min))
          ;; git-mailinfo joins up any header continuation lines for us.
          (while (re-search-forward "^\\([^\t\n\s:]+\\):\\(.*\\)$" nil t)
            (push (cons (match-string 1) (string-trim (match-string 2)))
                  res))
          (erase-buffer)
          (insert-file-contents-literally patch-file)
          (push (cons 'patch (buffer-string)) res)
          (erase-buffer)
          (insert-file-contents-literally msg-file)
          (push (cons 'message (string-trim (buffer-string))) res))
      (dolist (file (list input-file msg-file patch-file))
        (when (file-exists-p file)
          (delete-file file))))
    res))

(defun vc-git-checkin-patch (patch-string comment)
  "Git-specific version of `vc-BACKEND-checkin-patch'."
  (let ((mailinfo (vc-git--mailinfo patch-string)))
    (unless comment
      (setq comment (if-let* ((subject (assoc "Subject" mailinfo)))
                        (format "Summary: %s\n\n%s"
                                (cdr subject)
                                (cdr (assq 'message mailinfo)))
                      (cdr (assq 'message mailinfo)))))
    (when-let* ((date (assoc "Date" mailinfo)))
      (setq comment (format "Date: %s\n%s" (cdr date) comment)))
    (when-let* ((author (assoc "Author" mailinfo))
                (email (assoc "Email" mailinfo)))
      (setq comment (format "Author: %s <%s>\n%s"
                            (cdr author) (cdr email) comment)))
    (vc-git--checkin comment nil (cdr (assq 'patch mailinfo)))))

(defun vc-git-checkin (files comment &optional _rev)
  "Git-specific version of `vc-BACKEND-checkin'.
REV is ignored."
  (vc-git--checkin comment files nil))

(defun vc-git--stash-staged-changes (files)
  "Stash only the staged changes to FILES."
  ;; This is necessary because even if you pass a list of file names
  ;; to 'git stash push', it will stash any and all staged changes.
  (unless (zerop
           (vc-git-command nil t files "diff" "--cached" "--quiet"))
    (cl-flet
        ((git-string (&rest args)
           (string-trim-right
            (with-output-to-string
              (apply #'vc-git-command standard-output 0 nil args)))))
      (let ((cached (make-nearby-temp-file "git-cached"))
            (message "Previously staged changes")
            tree)
        ;; Use a temporary index to create a tree object corresponding
        ;; to the staged changes to FILES.
        (unwind-protect
            (progn
              (with-temp-file cached
                (vc-git-command t 0 files "diff" "--cached" "--"))
              (vc-git--with-temp-index
                (vc-git-command nil 0 nil "read-tree" "HEAD")
                (vc-git-command nil 0 nil "apply" "--cached"
                                (file-local-name cached))
                (setq tree (git-string "write-tree"))))
          (delete-file cached))
        ;; Prepare stash commit object, which has a special structure.
        (let* ((tree-commit (git-string "commit-tree" "-m" message
                                        "-p" "HEAD" tree))
               (stash-commit (git-string "commit-tree" "-m" message
                                         "-p" "HEAD" "-p" tree-commit
                                         tree)))
          ;; Push the new stash entry.
          (vc-git-command nil 0 nil "update-ref" "--create-reflog"
                          "-m" message "refs/stash" stash-commit)
          ;; Unstage the changes we've now stashed.
          (vc-git-command nil 0 files "reset" "--"))))))

(defun vc-git-find-revision (file rev buffer)
  (let* (process-file-side-effects
	 (coding-system-for-read 'binary)
	 (coding-system-for-write 'binary)
	 (fullname
	  (let ((fn (vc-git--run-command-string
		     file "ls-files" "-z" "--full-name" "--")))
	    ;; ls-files does not return anything when looking for a
	    ;; revision of a file that has been renamed or removed.
	    (if (string= fn "")
		(file-relative-name file (vc-git-root default-directory))
	      (substring fn 0 -1)))))
    (vc-git-command buffer 0 nil "cat-file" "--filters"
                    (concat (or rev "HEAD") ":" fullname))))

(defun vc-git-find-ignore-file (file)
  "Return the git ignore file that controls FILE."
  (expand-file-name ".gitignore"
		    (vc-git-root file)))

(defun vc-git-checkout (file &optional rev)
  (vc-git-command nil 0 file "checkout" (or rev "HEAD")))

(defun vc-git-revert (file &optional contents-done)
  "Revert FILE to the version stored in the Git repository."
  (if contents-done
      (vc-git-command nil 0 file "update-index" "--")
    (vc-git-command nil 0 file "reset" "-q" "--")
    (vc-git-command nil nil file "checkout" "-q" "--")))

(defun vc-git-revert-files (files)
  "Revert FILES to the versions stored in the Git repository."
  (vc-git-command nil 0 files "reset" "-q" "--")
  (vc-git-command nil nil files "checkout" "-q" "--"))

(defvar vc-git-error-regexp-alist
  '(("^ \\(.+\\)\\> *|" 1 nil nil 0))
  "Value of `compilation-error-regexp-alist' in *vc-git* buffers.")

;; To be called via vc-pull from vc.el, which requires vc-dispatcher.
(declare-function vc-compilation-mode "vc-dispatcher" (backend))
(defvar compilation-directory)
(defvar compilation-arguments)

(defun vc-git--pushpull (command prompt extra-args)
  "Run COMMAND (a string; either push or pull) on the current Git branch.
If PROMPT is non-nil, prompt for the Git command to run."
  (require 'vc-dispatcher)
  (let* ((root (vc-git-root default-directory))
	 (buffer (format "*vc-git : %s*" (expand-file-name root)))
         (git-program vc-git-program)
         ;; TODO if pushing, prompt if no default push location - cf bzr.
         (vc-filter-command-function
          (if prompt
              (lambda (&rest args)
                (cl-destructuring-bind
                    (&whole args git _ flags
                            &aux (vc-user-edit-command-history 'vc-git-history))
                    (apply #'vc-user-edit-command args)
                  (setq git-program git
                        command (car flags)
                        extra-args (cdr flags))
                  args))
            vc-filter-command-function))
         (proc (apply #'vc-do-async-command
                      buffer root git-program command extra-args)))
    (set-process-query-on-exit-flag proc t)
    ;; "git pull" includes progress output that uses ^M to move point
    ;; to the beginning of the line.  Just translate these to newlines
    ;; (but don't do anything with the CRLF sequence).
    (add-function :around (process-filter proc)
                  (lambda (filter process string)
                    (funcall filter process
                             (replace-regexp-in-string "\r\\(\\'\\|[^\n]\\)"
                                                       "\n\\1" string))))
    (with-current-buffer buffer
      (vc-run-delayed
        (vc-compilation-mode 'git)
        (setq-local compile-command
                    (concat git-program " " command " "
                            (mapconcat #'identity extra-args " ")))
        (setq-local compilation-directory root)
        ;; Either set `compilation-buffer-name-function' locally to nil
        ;; or use `compilation-arguments' to set `name-function'.
        ;; See `compilation-buffer-name'.
        (setq-local compilation-arguments
                    (list compile-command nil
                          (lambda (_name-of-mode) buffer)
                          nil))))
    (vc-set-async-update buffer)
    ;; Return the process for `vc-pull-and-push'
    proc))

(defun vc-git-pull (prompt)
  "Pull changes into the current Git branch.
Normally, this runs \"git pull\", unless there is a configured push
remote, in which case pull from that.
If PROMPT is non-nil, prompt for the Git command to run."
  (let ((remotes (vc-git--branch-remotes)))
    (vc-git--pushpull "pull" prompt
                      (if-let* ((remote (cdr (assq 'push remotes)))
                                (slash-pos (string-search "/" remote)))
                          (list "--stat"
                                (substring remote 0 slash-pos)
                                (substring remote (1+ slash-pos)))
                        ;; When (cdr (assq 'upstream remotes)) is of the
                        ;; form "REMOTE/BRANCH", 'git pull' is equivalent
                        ;; to 'git pull REMOTE BRANCH' per git-pull(1).
                        '("--stat")))))

(defun vc-git-push (prompt)
  "Push changes from the current Git branch.
Normally, this runs \"git push\".  If PROMPT is non-nil, prompt
for the Git command to run."
  (vc-git--pushpull "push" prompt nil))

(defun vc-git-merge-branch ()
  "Merge changes into the current Git branch.
This prompts for a branch to merge from."
  (let* ((root (vc-git-root default-directory))
	 (buffer (format "*vc-git : %s*" (expand-file-name root)))
	 (branches (cdr (vc-git-branches)))
	 (merge-source
	  (completing-read "Merge from branch: "
			   (if (or (member "FETCH_HEAD" branches)
				   (not (file-readable-p
                                         (vc-git--git-path "FETCH_HEAD"))))
			       branches
			     (cons "FETCH_HEAD" branches))
			   nil t)))
    (apply #'vc-do-async-command buffer root vc-git-program "merge"
	   (list merge-source))
    (with-current-buffer buffer (vc-run-delayed (vc-compilation-mode 'git)))
    (vc-set-async-update buffer)))

(defun vc-git-conflicted-files (directory)
  "Return the list of files with conflicts in DIRECTORY."
  (let* ((status
          (vc-git--run-command-string directory "status" "--porcelain" "--"))
         (lines (when status (split-string status "\n" 'omit-nulls)))
         files)
    (dolist (line lines files)
      (when (string-match "\\([ MADRCU?!][ MADRCU?!]\\) \\(.+\\)\\(?: -> \\(.+\\)\\)?"
                          line)
        (let ((state (match-string 1 line))
              (file (match-string 2 line)))
          ;; See git-status(1).
          (when (member state '("AU" "UD" "UA" ;; "DD"
                                "DU" "AA" "UU"))
            (push (expand-file-name file directory) files)))))))

(defun vc-git-repository-url (file-or-dir &optional remote-name)
  (let ((default-directory (vc-git-root file-or-dir)))
    (with-temp-buffer
      ;; The "get-url" subcommand of "git remote" was new in git 2.7.0;
      ;; "git config" also works in older versions.  -- rgr, 15-Aug-23.
      (let ((opt-name (concat "remote." (or remote-name "origin") ".url")))
	(vc-git-command (current-buffer) 0 (list "config" "--get" opt-name)))
      (buffer-substring-no-properties (point-min) (1- (point-max))))))

;; Everywhere but here, follows vc-git-command, which uses vc-do-command
;; from vc-dispatcher.
(autoload 'vc-resynch-buffer "vc-dispatcher")

(defun vc-git-resolve-when-done ()
  "Call \"git add\" if the conflict markers have been removed."
  (save-excursion
    (goto-char (point-min))
    (unless (re-search-forward "^<<<<<<< " nil t)
      (vc-git-command nil 0 buffer-file-name "add")
      (unless (or
               (not (eq vc-git-resolve-conflicts 'unstage-maybe))
               ;; Doing a merge or rebase-like operation, so bug#20292
               ;; doesn't apply.
               ;;
               ;; If we were to 'git reset' in the middle of a
               ;; cherry-pick, for example, it would effectively abort
               ;; the cherry-pick, losing the user's progress.
               (cl-intersection '(merge rebase am revert cherry-pick)
                                (vc-git--cmds-in-progress))
               (vc-git-conflicted-files (vc-git-root buffer-file-name)))
        (vc-git-command nil 0 nil "reset"))
      (vc-resynch-buffer buffer-file-name t t)
      ;; Remove the hook so that it is not called multiple times.
      (remove-hook 'after-save-hook #'vc-git-resolve-when-done t))))

(defun vc-git-find-file-hook ()
  "Activate `smerge-mode' if there is a conflict."
  (when (and buffer-file-name
             (eq (vc-state buffer-file-name 'Git) 'conflict)
             (save-excursion
               (goto-char (point-min))
               (re-search-forward "^<<<<<<< " nil 'noerror)))
    (smerge-start-session)
    (unless (or (null vc-git-resolve-conflicts)
                (and (eq vc-git-resolve-conflicts 'default)
                     (not vc-resolve-conflicts)))
      (add-hook 'after-save-hook #'vc-git-resolve-when-done nil 'local))
    (vc-message-unresolved-conflicts buffer-file-name)))

(defun vc-git-clone (remote directory rev)
  "Attempt to clone REMOTE repository into DIRECTORY at revision REV."
  (cond
   ((null rev)
    (vc-git--out-ok "clone" remote directory))
   ((ignore-errors
      (vc-git--out-ok "clone" "--branch" rev remote directory)))
   ((vc-git--out-ok "clone" remote directory)
    (let ((default-directory directory))
      (vc-git--out-ok "checkout" rev)))
   ((error "Failed to check out %s at %s" remote rev)))
  directory)

;;; HISTORY FUNCTIONS

(autoload 'vc-setup-buffer "vc-dispatcher")

;; It's a weird option due to how Git handles '--follow', and it can
;; hide certain (usually merge) commits in the `vc-print-log' buffers.
;;
;; (setq vc-git-log-switches '("-m")) can fix that, but at the cost of
;; duplicating many merge commits in the log.
;;
;; Long explanation here:
;; https://stackoverflow.com/questions/46487476/git-log-follow-graph-skips-commits
(defcustom vc-git-print-log-follow nil
  "If non-nil, use the flag `--follow' when producing single file logs.

A non-nil value will make the printed log automatically follow
the file renames.  The downsides is that the log produced this
way may omit certain (merge) commits, and that `log-view-diff'
fails on commits that used the previous name, in that log buffer.

When this variable is nil, and the log ends with a rename, there is a
button which you can press to show the log for the file name before the
rename."
  :type 'boolean
  :version "26.1")

(defun vc-git-print-log (files buffer &optional shortlog start-revision limit)
  "Print commit log associated with FILES into specified BUFFER.
If SHORTLOG is non-nil, use a short format based on `vc-git-root-log-format'.
\(This requires at least Git version 1.5.6, for the --graph option.)
If START-REVISION is non-nil, it is the newest revision to show.
If LIMIT is a number, show no more than this many entries.
If LIMIT is a non-empty string, use it as a base revision."
  (let ((coding-system-for-read
         (or coding-system-for-read vc-git-log-output-coding-system)))
    ;; `vc-do-command' creates the buffer, but we need it before running
    ;; the command.
    (vc-setup-buffer buffer)
    ;; If the buffer exists from a previous invocation it might be
    ;; read-only.
    (let ((inhibit-read-only t)
          ;; In some parts of Git's revision and revision range
          ;; notation, an empty string is equivalent to "HEAD", but not
          ;; everywhere.  For simplicity we'll always be explicit.
          (start-revision (if (member start-revision '(nil ""))
                              "HEAD"
                            start-revision))
          ;; An empty string LIMIT doesn't make sense given the
          ;; specification of this VC backend function, and is tricky to
          ;; deal with in combination with Git's double-dot notation for
          ;; specifying revision ranges.  So discard it right away.
          (limit (and (not (equal limit ""))
                      limit)))
      (with-current-buffer buffer
	(apply #'vc-git-command buffer
	       'async files
	       (append
		'("log" "--no-color")
                (when (and vc-git-print-log-follow
                           (null (cdr files))
                           (car files)
                           (not (file-directory-p (car files))))
                  ;; "--follow" on directories or multiple files is broken
                  ;; https://debbugs.gnu.org/cgi/bugreport.cgi?bug=8756
                  ;; https://debbugs.gnu.org/cgi/bugreport.cgi?bug=16422
                  (list "--follow"))
		(when shortlog
		  `("--graph" "--decorate" "--date=short"
                    ,(format "--pretty=tformat:%s"
                             (car vc-git-root-log-format))
                    "--abbrev-commit"))
                (ensure-list
                 (if shortlog vc-git-shortlog-switches vc-git-log-switches))
                (when (numberp limit)
                  (list "-n" (format "%s" limit)))
                (when (memq 'with-diff vc-log-view-types)
                  (list "-p"))
                (list (concat (and (stringp limit)
                                   (concat limit ".."))
                              start-revision))
		'("--")))))))

(defun vc-git-incoming-revision (&optional upstream-location refresh)
  (let ((remotes (and (not upstream-location) (vc-git--branch-remotes))))
    (and-let* ((rev (or upstream-location
                        (cdr (assq 'push remotes))
                        (cdr (assq 'upstream remotes)))))
      (when (or refresh (null (vc-git--rev-parse rev)))
        (vc-git-command nil 0 nil "fetch"
                        ;; Extract remote from "remote/branch".
                        (replace-regexp-in-string "/.*" "" rev)))
      (ignore-errors          ; in order to return nil if no such branch
        (with-output-to-string
          (vc-git-command standard-output 0 nil
                          "log" "--max-count=1" "--pretty=format:%H" rev))))))

(defun vc-git-log-search (buffer pattern)
  "Search the log of changes for PATTERN and output results into BUFFER.

PATTERN is a basic regular expression by default in Git.

Display all entries that match log messages in long format.
With a prefix argument, ask for a command to run that will output
log entries."
  (let ((args `("log" "--no-color" "-i"
                ,@(ensure-list vc-git-log-switches)
                ,(format "--grep=%s" (or pattern "")))))
    (when current-prefix-arg
      (setq args (cdr (split-string
		       (read-shell-command
                        "Search log with command: "
                        (format "%s %s" vc-git-program
                                (mapconcat #'identity args " "))
                        'vc-git-history)
		       " " t))))
    (vc-setup-buffer buffer)
    (apply #'vc-git-command buffer 'async nil args)))

(defun vc-git-mergebase (rev1 &optional rev2)
  (unless rev2 (setq rev2 "HEAD"))
  (let ((base (vc-git--run-command-string nil "merge-base" rev1 rev2)))
    (if base
        (string-trim-right base)
      (error "No common ancestor for merge base"))))

(defvar log-view-message-re)
(defvar log-view-file-re)
(defvar log-view-font-lock-keywords)
(defvar log-view-per-file-logs)
(defvar log-view-expanded-log-entry-function)

(define-derived-mode vc-git-log-view-mode log-view-mode "Git-Log-View"
  (require 'add-log) ;; We need the faces add-log.
  ;; Don't have file markers, so use impossible regexp.
  (setq-local log-view-file-re regexp-unmatchable)
  (setq-local log-view-per-file-logs nil)
  (setq-local log-view-message-re
              (if (memq 'short vc-log-view-types)
                  (cadr vc-git-root-log-format)
                "^commit +\\([0-9a-z]+\\)"))
  ;; Allow expanding short log entries.
  (when (memq 'short vc-log-view-types)
    (setq truncate-lines t)
    (setq-local log-view-expanded-log-entry-function
                'vc-git-expanded-log-entry))
  (setq-local log-view-font-lock-keywords
       (if (memq 'short vc-log-view-types)
	   (list (cons (nth 1 vc-git-root-log-format)
		       (nth 2 vc-git-root-log-format)))
	 (append
	  `((,log-view-message-re (1 'change-log-acknowledgment)))
	  ;; Handle the case:
	  ;; user: foo@bar
	  '(("^\\(?:Author\\|Commit\\):[ \t]+\\([A-Za-z0-9_.+-]+@[A-Za-z0-9_.-]+\\)"
	     (1 'change-log-email))
	    ;; Handle the case:
	    ;; user: FirstName LastName <foo@bar>
	    ("^\\(?:Author\\|Commit\\):[ \t]+\\([^<(]+?\\)[ \t]*[(<]\\([A-Za-z0-9_.+-]+@[A-Za-z0-9_.-]+\\)[>)]"
	     (1 'change-log-name)
	     (2 'change-log-email))
	    ("^ +\\(?:\\(?:[Aa]cked\\|[Ss]igned-[Oo]ff\\)-[Bb]y:\\)[ \t]+\\([A-Za-z0-9_.+-]+@[A-Za-z0-9_.-]+\\)"
	     (1 'change-log-name))
	    ("^ +\\(?:\\(?:[Aa]cked\\|[Ss]igned-[Oo]ff\\)-[Bb]y:\\)[ \t]+\\([^<(]+?\\)[ \t]*[(<]\\([A-Za-z0-9_.+-]+@[A-Za-z0-9_.-]+\\)[>)]"
	     (1 'change-log-name)
	     (2 'change-log-email))
	    ("^Merge: \\([0-9a-z]+\\) \\([0-9a-z]+\\)"
	     (1 'change-log-acknowledgment)
	     (2 'change-log-acknowledgment))
	    ("^\\(?:Date:   \\|AuthorDate: \\|CommitDate: \\)\\(.+\\)" (1 'change-log-date))
	    ("^summary:[ \t]+\\(.+\\)" (1 'log-view-message)))))))


(defun vc-git-show-log-entry (revision)
  "Move to the log entry for REVISION.
REVISION may have the form BRANCH, BRANCH~N,
or BRANCH^ (where \"^\" can be repeated)."
  (goto-char (point-min))
  (prog1
      (when revision
        (search-forward
         (format "\ncommit %s" revision) nil t
         (cond ((string-match "~\\([0-9]\\)\\'" revision)
                (1+ (string-to-number (match-string 1 revision))))
               ((string-match "\\^+\\'" revision)
                (1+ (length (match-string 0 revision))))
               (t nil))))
    (beginning-of-line)))

(defun vc-git-expanded-log-entry (revision)
  (with-temp-buffer
    (apply #'vc-git-command t nil nil
           `("log"
             ,revision
             "-1"  "--no-color" ,@(ensure-list vc-git-log-switches)
             "--"))
    (goto-char (point-min))
    (unless (eobp)
      ;; Indent the expanded log entry.
      (while (re-search-forward "^  " nil t)
        (replace-match "")
        (forward-line))
      (buffer-string))))

(defun vc-git-region-history (file buffer lfrom lto)
  "Insert into BUFFER the history of FILE for lines LFROM to LTO.
This requires git 1.8.4 or later, for the \"-L\" option of \"git log\"."
  ;; The "git log" command below interprets the line numbers as applying
  ;; to the HEAD version of the file, not to the current state of the file.
  ;; So we need to look at all the local changes and adjust lfrom/lto
  ;; accordingly.
  ;; FIXME: Maybe this should be done in vc.el (i.e. for other backends),
  ;; but since Git is one of the two backends that support this operation
  ;; so far, it's hard to tell; hg doesn't need this.
  (with-temp-buffer
    (vc-call-backend 'Git 'diff (list file) "HEAD" nil (current-buffer))
    (goto-char (point-min))
    (let ((last-offset 0)
          (from-offset nil)
          (to-offset nil))
      (while (re-search-forward
              "^@@ -\\([0-9]+\\),\\([0-9]+\\) \\+\\([0-9]+\\),\\([0-9]+\\) @@" nil t)
        (let ((headno (string-to-number (match-string 1)))
              (headcnt (string-to-number (match-string 2)))
              (curno (string-to-number (match-string 3)))
              (curcnt (string-to-number (match-string 4))))
          (cl-assert (equal (- curno headno) last-offset))
          (and (null from-offset) (> curno lfrom)
               (setq from-offset last-offset))
          (and (null to-offset) (> curno lto)
               (setq to-offset last-offset))
          (setq last-offset
                (- (+ curno curcnt) (+ headno headcnt)))))
      (setq lto (- lto (or to-offset last-offset)))
      (setq lfrom (- lfrom (or to-offset last-offset)))))
  (vc-git-command buffer 'async nil "log" "-p" ;"--follow" ;FIXME: not supported?
                  (format "-L%d,%d:%s" lfrom lto (file-relative-name file))))

(defvar vc-git-region-history-mode-map
  (let ((map (make-sparse-keymap)))
    map))

(defvar vc-git--log-view-long-font-lock-keywords nil)
(defvar vc-git-region-history-font-lock-keywords
  '((vc-git-region-history-font-lock)))

(defun vc-git-region-history-font-lock (limit)
  (defvar diff-font-lock-keywords)
  (let ((in-diff (save-excursion
                   (beginning-of-line)
                   (or (looking-at "^\\(?:diff\\|commit\\)\\>")
                       (re-search-backward "^\\(?:diff\\|commit\\)\\>" nil t))
                   (eq ?d (char-after (match-beginning 0))))))
    (while
        (let ((end (save-excursion
                     (if (re-search-forward "\n\\(diff\\|commit\\)\\>"
                                            limit t)
                         (match-beginning 1)
                       limit))))
          (let ((font-lock-keywords
                 (if in-diff diff-font-lock-keywords
                   vc-git--log-view-long-font-lock-keywords)))
            (font-lock-fontify-keywords-region (point) end))
          (goto-char end)
          (prog1 (< (point) limit)
            (setq in-diff (eq ?d (char-after))))))
    nil))

(define-derived-mode vc-git-region-history-mode
  vc-git-log-view-mode "Git-Region-History"
  "Major mode to browse Git's \"log -p\" output."
  (require 'diff-mode)
  (defvar diff-mode-map)
  (unless (keymap-parent vc-git-region-history-mode-map)
    (set-keymap-parent vc-git-region-history-mode-map
                       (make-composed-keymap
                        (list diff-mode-map vc-git-log-view-mode-map))))
  (setq-local vc-git--log-view-long-font-lock-keywords
              log-view-font-lock-keywords)
  (setq-local font-lock-defaults
              (cons 'vc-git-region-history-font-lock-keywords
                    (cdr font-lock-defaults))))

(defun vc-git--asciify-coding-system ()
  ;; Try to reconcile the content encoding with the encoding of Git's
  ;; auxiliary output (which is ASCII or ASCII-compatible), bug#23595.
  (unless (let ((samp "Binary files differ"))
            (string-equal samp (decode-coding-string
                                samp coding-system-for-read t)))
    (setq coding-system-for-read 'undecided)))

(defconst vc-git--empty-tree "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
  "Git object ID of the empty tree object.")

(defun vc-git-diff (files &optional rev1 rev2 buffer async)
  "Get a difference report using Git between two revisions of FILES."
  (let (process-file-side-effects
        (command "diff-tree"))
    (vc-git--asciify-coding-system)
    (if rev2
        (unless rev1 (setq rev1 vc-git--empty-tree))
      (setq command "diff-index")
      (unless rev1
        ;; If there aren't any commits yet then there is no HEAD.
        ;; So diff against the empty tree object.
        (setq rev1 (if (vc-git--empty-db-p) vc-git--empty-tree "HEAD"))))
    (if vc-git-diff-switches
        (apply #'vc-git-command (or buffer "*vc-diff*")
               (if async 'async 1)
               files
               command
               "--exit-code"
               (append (vc-switches 'git 'diff)
                       (list "-p" (or rev1 "HEAD") rev2 "--")))
      (vc-git-command (or buffer "*vc-diff*") 1 files
                      "difftool" "--exit-code" "--no-prompt" "-x"
                      (concat "diff "
                              (mapconcat #'identity
                                         (vc-switches nil 'diff) " "))
                      rev1 rev2 "--"))))

(defun vc-git-revision-table (_files)
  ;; What about `files'?!?  --Stef
  (let (process-file-side-effects
	(table (list "HEAD")))
    (with-temp-buffer
      (vc-git-command t nil nil "for-each-ref" "--format=%(refname)")
      (goto-char (point-min))
      (let ((regexp (if vc-git-revision-complete-only-branches
                        "^refs/\\(heads\\|remotes\\)/\\(.*\\)$"
                      "^refs/\\(heads\\|tags\\|remotes\\)/\\(.*\\)$")))
        (while (re-search-forward regexp nil t)
          (push (match-string 2) table))))
    (nreverse table)))

(defun vc-git-revision-completion-table (files)
  (letrec ((table (lazy-completion-table
                   table (lambda () (vc-git-revision-table files)))))
    table))

(defun vc-git-annotate-command (file buf &optional rev)
  (vc-git--asciify-coding-system)
  (let ((name (file-relative-name file)))
    (apply #'vc-git-command buf 'async nil "blame" "--date=short"
	   (append (vc-switches 'git 'annotate)
		   (list rev "--" name)))))

(declare-function vc-annotate-convert-time "vc-annotate" (&optional time))

(autoload 'decoded-time-set-defaults "time-date")
(autoload 'iso8601-parse "iso8601")

(defun vc-git-annotate-time ()
  (and (re-search-forward "^[0-9a-f^]+[^()]+(.*?\\([0-9]+-[0-9]+-[0-9]+\\)\\(?: \\([0-9]+:[0-9]+:[0-9]+\\) \\([-+0-9]+\\)\\)? +[0-9]+) " nil t)
       (let* ((dt (match-string 1))
              (dt (if (not (match-beginning 2)) dt
                    ;; Format as ISO 8601.
                    (concat dt "T" (match-string 2) (match-string 3))))
              (decoded (ignore-errors (iso8601-parse dt))))
         (and decoded
              (vc-annotate-convert-time
               (encode-time (decoded-time-set-defaults decoded)))))))

(defun vc-git-annotate-extract-revision-at-line ()
  (save-excursion
    (beginning-of-line)
    (when (looking-at "\\^?\\([0-9a-f]+\\) \\(\\([^(]+\\) \\)?")
      (let ((revision (match-string-no-properties 1)))
	(if (match-beginning 2)
	    (let ((fname (match-string-no-properties 3)))
	      ;; Remove trailing whitespace from the file name.
	      (when (string-match " +\\'" fname)
		(setq fname (substring fname 0 (match-beginning 0))))
	      (cons revision
		    (expand-file-name fname (vc-git-root default-directory))))
	  revision)))))

(defun vc-git-last-change (file line)
  (vc-buffer-sync)
  (let ((file (file-relative-name file (vc-git-root (buffer-file-name)))))
    (with-temp-buffer
      (when (vc-git--out-ok
             "blame" "--porcelain"
             (format "-L%d,+1" line)
             file)
        (goto-char (point-min))
        (save-match-data
          (when (looking-at "\\`\\([[:alnum:]]+\\)[[:space:]]+")
            (match-string 1)))))))

;;; TAG/BRANCH SYSTEM

(declare-function vc-read-revision "vc"
                  (prompt &optional files backend default initial-input))

(defun vc-git--read-start-point (&optional dir)
  (let ((branch (car (vc-git-branches))))
    (vc-read-revision (format-prompt "Start point" branch)
                      (list (or dir (vc-git-root default-directory)))
                      'Git branch)))

(defun vc-git-create-tag (dir name branchp)
  (let ((default-directory dir)
        (start-point (and branchp (vc-git--read-start-point dir))))
    (and (or (zerop (vc-git-command nil t nil "update-index" "--refresh"))
             (y-or-n-p "Modified files exist.  Proceed? ")
             (user-error (format "Can't create %s with modified files"
                                 (if branchp "branch" "tag"))))
         (if branchp
             (vc-git-command nil 0 nil "checkout" "-b" name
                             (when (and start-point
                                        (not (equal start-point "")))
                               start-point))
           (vc-git-command nil 0 nil "tag" name)))))

(defun vc-git-retrieve-tag (dir name _update)
  (let ((default-directory dir))
    (vc-git-command nil 0 nil "checkout" name)))


;;; MISCELLANEOUS

(defsubst vc-git--maybe-abbrev ()
  (if vc-use-short-revision "--abbrev-commit" "--no-abbrev-commit"))

(defun vc-git-previous-revision (file rev)
  "Git-specific version of `vc-previous-revision'."
  (cond ((string-match "\\`HEAD\\(\\^*\\)\\'" rev)
         (format "HEAD~%d" (1+ (length (match-string 1 rev)))))
        ((string-match "\\`HEAD~\\([0-9]+\\)\\'" rev)
         (format "HEAD~%d" (1+ (string-to-number (match-string 1 rev)))))
        (file
         (let* ((fname (file-relative-name file))
                (prev-rev (with-temp-buffer
                            (and
                             (vc-git--out-ok "rev-list"
                                             (vc-git--maybe-abbrev)
                                             "-2" rev "--" fname)
                             (goto-char (point-max))
                             (bolp)
                             (zerop (forward-line -1))
                             (not (bobp))
                             (buffer-substring-no-properties
                              (point)
                              (1- (point-max)))))))
           (or (vc-git-symbolic-commit prev-rev) prev-rev)))
        (t
         ;; We used to use "^" here, but that fails on MS-Windows if git
         ;; is invoked via a batch file, in which case cmd.exe strips
         ;; the "^" because it is a special character for cmd which
         ;; process-file does not (and cannot) quote.
         (vc-git--rev-parse (concat rev "~1")))))

(defun vc-git--rev-parse (rev)
  (with-temp-buffer
    (and
     (apply #'vc-git--out-ok "rev-parse"
            (append (when vc-use-short-revision '("--short"))
                    (list rev)))
     (goto-char (point-min))
     (buffer-substring-no-properties (point) (pos-eol)))))

(defun vc-git-next-revision (file rev)
  "Git-specific version of `vc-next-revision'."
  (let* ((default-directory (vc-git-root file))
         (file (file-relative-name file))
         (current-rev
          (with-temp-buffer
            (and
             (vc-git--out-ok "rev-list"
                             (vc-git--maybe-abbrev)
                             "-1" rev "--" file)
             (goto-char (point-max))
             (bolp)
             (zerop (forward-line -1))
             (bobp)
             (buffer-substring-no-properties
              (point)
              (1- (point-max))))))
         (next-rev
          (and current-rev
               (with-temp-buffer
                 (and
                  (vc-git--out-ok "rev-list"
                                  (vc-git--maybe-abbrev)
                                  "HEAD" "--" file)
                  (goto-char (point-min))
                  (search-forward current-rev nil t)
                  (zerop (forward-line -1))
                  (buffer-substring-no-properties
                   (point)
                   (progn (forward-line 1) (1- (point)))))))))
    (or (vc-git-symbolic-commit next-rev) next-rev)))

(defun vc-git-file-name-changes (rev)
  (with-temp-buffer
    (let ((root (vc-git-root default-directory)))
      (unless vc-git-print-log-follow
        (apply #'vc-git-command (current-buffer) t nil
               "diff"
               "--name-status"
               "--diff-filter=ADCR"
               (concat rev "^") rev
               (vc-switches 'git 'file-name-changes)))
      (let (res)
        (goto-char (point-min))
        (while (re-search-forward "^\\([ADCR]\\)[0-9]*\t\\([^\n\t]+\\)\\(?:\t\\([^\n\t]+\\)\\)?" nil t)
          (pcase (match-string 1)
            ("A" (push (cons nil (match-string 2)) res))
            ("D" (push (cons (match-string 2) nil) res))
            ((or "C" "R") (push (cons (match-string 2) (match-string 3)) res))
            ;; ("M" (push (cons (match-string 1) (match-string 1)) res))
            ))
        (mapc (lambda (c)
                (if (car c) (setcar c (expand-file-name (car c) root)))
                (if (cdr c) (setcdr c (expand-file-name (cdr c) root))))
              res)
        (nreverse res)))))

(defun vc-git-delete-file (file)
  (vc-git-command nil 0 file "rm" "-f" "--"))

(defun vc-git-delete-files (files)
  (vc-git-command nil 0 files "rm" "-rf" "--"))

(defun vc-git-rename-file (old new)
  (vc-git-command nil 0 (list old new) "mv" "-f" "--"))

(defun vc-git-mark-resolved (files)
  (vc-git-command nil 0 files "add"))

(defun vc-git-get-change-comment (_files rev)
  (with-output-to-string
    (vc-git-command standard-output 1 nil
                    "log" "--max-count=1" "--pretty=format:%B" rev)))

(defun vc-git-cherry-pick-comment (_files rev reverse)
  ;; Don't just call `vc-git-get-change-comment' in order to make one
  ;; fewer call out to Git.  We have to resolve REV because even if it's
  ;; already a hash it may be an abbreviated one.
  (let (comment)
    (with-temp-buffer
      (vc-git-command t 0 nil "log" "-n1" "--pretty=format:%H%n%B" rev)
      (goto-char (point-min))
      (setq rev (buffer-substring-no-properties (point) (pos-eol)))
      (forward-line 1)
      (setq comment (buffer-substring-no-properties (point) (point-max))))
    (if reverse
        (format "Summary: Revert \"%s\"\n\nThis reverts commit %s.\n"
                (car (split-string comment "\n" t
                                   split-string-default-separators))
                rev)
      (format "Summary: %s\n(cherry picked from commit %s)\n"
              comment rev))))

(defun vc-git--assert-revision-on-branch (rev branch)
  "Signal an error unless REV is on BRANCH."
  ;; 'git branch --contains' is a porcelain command whose output could
  ;; change in the future.
  (unless (zerop (vc-git-command nil 1 nil "merge-base"
                                 "--is-ancestor" rev branch))
    (error "Revision %s does not exist on branch %s" rev branch)))

(defun vc-git-revision-published-p (rev)
  "Whether we think REV has been pushed such that it is public history.
Considers only the current branch.  Does not fetch."
  (let ((branch (vc-git-working-branch))
        (rev (vc-git--rev-parse rev)))
    (vc-git--assert-revision-on-branch rev branch)
    (and
     ;; BRANCH has an upstream.
     (with-temp-buffer
       (vc-git--out-ok "config" "--get"
                       (format "branch.%s.merge" branch)))
     ;; REV is not outgoing.
     (not (cl-member rev
                     (split-string
                      (with-output-to-string
                        (vc-git-command standard-output 0 nil "log"
                                        "--pretty=format:%H"
                                        "@{upstream}..HEAD")))
                     :test #'string-prefix-p)))))

(defun vc-git--assert-allowed-rewrite (rev)
  (when (and (not (and vc-allow-rewriting-published-history
                       (not (eq vc-allow-rewriting-published-history 'ask))))
             (vc-git-revision-published-p rev)
             (not (and (eq vc-allow-rewriting-published-history 'ask)
                       (yes-or-no-p
                        (format "\
Commit %s appears published; allow rewriting history?"
                                rev)))))
    (user-error "Will not rewrite likely-public history; \
see option `vc-allow-rewriting-published-history'")))

(defun vc-git-modify-change-comment (files rev comment)
  (vc-git--assert-allowed-rewrite rev)
  (when (zerop (vc-git--call nil nil "rev-parse" (format "%s^2" rev)))
    ;; This amend! approach doesn't work for merge commits.
    ;; Error out now instead of leaving an amend! commit hanging.
    (error "Cannot modify merge commit comments"))
  (let* ((args (delete "--amend"
                       (vc-git--log-edit-extract-headers comment)))
         (message (format "amend! %s\n\n%s" rev (pop args)))
         (msg-file
          ;; On MS-Windows, pass the message through a file, to work
          ;; around how command line arguments must be in the system
          ;; codepage, and therefore might not support non-ASCII.
          (and (eq system-type 'windows-nt)
               (let ((default-directory
                      (or (file-name-directory (or (car files)
                                                   default-directory))
                          default-directory)))
                 (make-nearby-temp-file "git-msg")))))
    (unwind-protect
        (progn
          (when (cl-intersection '("--author" "--date") args
                                 :test #'string=)
            ;; 'git rebase --autosquash' cannot alter authorship.
            ;; See the description of --fixup in git-commit(1).
            (error
"Author: and Date: not supported when modifying existing commits"))

          ;; Check that a rebase with --autosquash won't make changes
          ;; other than to REV's change comment.  With the prompt here
          ;; it's okay to assume the user knows what --autosquash is
          ;; because they've made some squash!/fixup!/amend! commits.
          (when
              (and (split-string
                    (with-output-to-string
                      (vc-git-command standard-output 0 nil
                                      "log" "--oneline" "-E"
                                      "--grep" "^(squash|fixup|amend)! "
                                      (format "%s~1.." rev))))
                   (not (yes-or-no-p "\
Rebase may --autosquash your other squash!/fixup!/amend!; proceed?")))
            (user-error "Aborted"))

          (when msg-file
            (let ((coding-system-for-write
                   (or coding-system-for-write
                       vc-git-commits-coding-system)))
              (write-region message nil msg-file)))
          ;; Regardless of the state of the index and working tree, this
          ;; will always create an empty commit, thanks to --only.
          (let ((coding-system-for-write
                 ;; On MS-Windows, we must encode command-line arguments in
                 ;; the system codepage.
                 (if (eq system-type 'windows-nt)
                     locale-coding-system
                   coding-system-for-write)))
            (apply #'vc-git-command nil 0 nil
                   "commit" "--only" "--allow-empty"
                   (nconc (if msg-file
                              (list "-F" (file-local-name msg-file))
                            (list "-m" message))
                          args))))
      (when (and msg-file (file-exists-p msg-file))
        (delete-file msg-file))))
  (with-environment-variables (("GIT_SEQUENCE_EDITOR" "true"))
    (vc-git-command nil 0 nil "rebase" "--autostash" "--autosquash" "-i"
                    (format "%s~1" rev))))

(defun vc-git-delete-revision (rev)
  "Rebase current branch to remove REV."
  (vc-git--assert-revision-on-branch rev (vc-git-working-branch))
  (with-temp-buffer
    (vc-git-command t 0 nil "log" "--merges" (format "%s~1.." rev))
    (unless (bobp)
      (error "There have been merges since %s; cannot delete revision"
             rev)))
  (unless (zerop (vc-git-command nil 1 nil "rebase"
                                 rev "--onto" (format "%s~1" rev)))
    ;; FIXME: Ideally we would leave some sort of conflict for the user
    ;; to resolve, instead of just giving up.  We would want C-x v v to
    ;; do 'git rebase --continue' like how it can currently be used to
    ;; conclude a merge after resolving conflicts.
    (vc-git-command nil 0 nil "rebase" "--abort")
    (error "Merge conflicts while trying to delete %s; aborting" rev)))

(defun vc-git-delete-revisions-from-end (rev)
  "Hard reset back to REV.
It is an error if REV is not on the current branch."
  (vc-git--assert-revision-on-branch rev (vc-git-working-branch))
  (vc-git-command nil 0 nil "reset" "--hard" rev))

(defun vc-git-uncommit-revisions-from-end (rev)
  "Mixed reset back to REV.
It is an error if REV is not on the current branch."
  (vc-git--assert-revision-on-branch rev (vc-git-working-branch))
  (vc-git-command nil 0 nil "reset" "--mixed" rev))

(defvar vc-git-extra-menu-map
  (let ((map (make-sparse-keymap)))
    (define-key map [git-grep]
      '(menu-item "Git grep..." vc-git-grep
		  :help "Run the `git grep' command"))
    (define-key map [git-ds]
      '(menu-item "Delete Stash..." vc-git-stash-delete
                  :help "Delete a stash"))
    (define-key map [git-sn]
      '(menu-item "Stash a Snapshot" vc-git-stash-snapshot
		  :help "Stash the current state of the tree and keep the current state"))
    (define-key map [git-st]
      '(menu-item "Create Stash..." vc-git-stash
		  :help "Stash away changes"))
    (define-key map [git-ss]
      '(menu-item "Show Stash..." vc-git-stash-show
		  :help "Show stash contents"))
    map))

(defun vc-git-extra-menu () vc-git-extra-menu-map)

(defun vc-git-extra-status-menu () vc-git-extra-menu-map)

(defun vc-git-root (file)
  (vc-find-root file ".git"))

(defun vc-git-prepare-patch (rev)
  (with-current-buffer (generate-new-buffer " *vc-git-prepare-patch*")
    (vc-git-command t 0 nil "format-patch"
                    "--no-numbered" "--stdout" "-n1" rev)
    (condition-case _
        (let (subject body-start patch-start patch-end)
          (goto-char (point-min))
          (re-search-forward "^Subject: \\(.*\\)")
          (setq subject (match-string 1))
          (while (progn (forward-line 1)
                        (looking-at "[\s\t]\\(.*\\)"))
            (setq subject (format "%s %s" subject (match-string 1))))
          (goto-char (point-min))
          (re-search-forward "\n\n")
          (setq body-start (point))
          (if ;; If the user has added any of these to
              ;; `vc-git-diff-switches' then they expect to see the
              ;; diffstat in *vc-diff* buffers.
              (cl-intersection '("--stat"
                                 "--patch-with-stat"
                                 "--compact-summary")
                               (vc-switches 'git 'diff)
                               :test #'equal)
              (progn (re-search-forward "^---$")
                     (setq patch-start (pos-bol 2)))
            (re-search-forward "^diff --git a/")
            (setq patch-start (pos-bol)))
          (re-search-forward "^-- $")
          (setq patch-end (pos-bol))
          (list :subject subject
                :body-start body-start
                :patch-start patch-start
                :patch-end patch-end
                :buffer (current-buffer)))
      (search-failed (error "git-format-patch output parse failure")))))

;; grep-compute-defaults autoloads grep.
(declare-function grep-read-regexp "grep" ())
(declare-function grep-read-files "grep" (regexp))
(declare-function grep-expand-template "grep"
                 (template &optional regexp files dir excl more-opts))
(defvar compilation-environment)

;; Derived from `lgrep'.
;;;###autoload
(defun vc-git-grep (regexp &optional files dir)
  "Run git grep, searching for REGEXP in FILES in directory DIR.
The search is limited to file names matching shell pattern FILES.
FILES may use abbreviations defined in `grep-files-aliases', e.g.
entering `ch' is equivalent to `*.[ch]'.  As whitespace triggers
completion when entering a pattern, including it requires
quoting, e.g. `\\[quoted-insert]<space>'.

With \\[universal-argument] prefix, you can edit the constructed shell command line
before it is executed.
With two \\[universal-argument] prefixes, directly edit and run `grep-command'.

Collect output in a buffer.  While git grep runs asynchronously, you
can use \\[next-error] (`next-error'), or \\<grep-mode-map>\
\\[compile-goto-error] in the grep output buffer,
to go to the lines where grep found matches.

This command shares argument histories with \\[rgrep] and \\[grep]."
  (interactive
   (progn
     (grep-compute-defaults)
     (cond
      ((equal current-prefix-arg '(16))
       (list (read-from-minibuffer "Run: " "git grep"
				   nil nil 'grep-history)))
      (t (let* ((regexp (grep-read-regexp))
		(files
                 (mapconcat #'shell-quote-argument
                            (split-string (grep-read-files regexp)) " "))
		(dir (read-directory-name "In directory: "
					  nil default-directory t)))
	   (list regexp files dir))))))
  (require 'grep)
  (when (and (stringp regexp) (> (length regexp) 0))
    (unless (and dir (file-accessible-directory-p dir))
      (setq dir default-directory))
    (let ((command regexp))
      (if (null files)
	  (if (string= command "git grep")
	      (setq command nil))
	(setq dir (file-name-as-directory (expand-file-name dir)))
	(setq command
              (grep-expand-template vc-git-grep-template
                                    regexp files))
	(when command
	  (if (equal current-prefix-arg '(4))
	      (setq command
		    (read-from-minibuffer "Confirm: "
					  command nil nil 'grep-history))
	    (add-to-history 'grep-history command))))
      (when command
	(let ((default-directory dir)
	      (compilation-environment (cons "PAGER=" compilation-environment)))
	  ;; Setting process-setup-function makes exit-message-function work
	  ;; even when async processes aren't supported.
	  (compilation-start command 'grep-mode))
	(if (eq next-error-last-buffer (current-buffer))
	    (setq default-directory dir))))))

(declare-function vc-deduce-fileset "vc"
                  (&optional observer allow-unregistered
                             state-model-only-files))

(autoload 'vc-dir-marked-files "vc-dir")

(defun vc-git--deduce-files-for-stash ()
  ;; In *vc-dir*, if nothing is marked, act on the whole working tree
  ;; regardless of the position of point.  This preserves historical
  ;; behavior and is also probably more useful.
  (mapcar #'file-relative-name (if (derived-mode-p 'vc-dir-mode)
                                   (vc-dir-marked-files)
                                 (cadr (vc-deduce-fileset)))))

(defun vc-git-stash (name)
  "Create a stash named NAME.
In `vc-dir-mode', if there are files marked, stash the changes to those.
If no files are marked, stash all uncommitted changes to tracked files.
In other modes, call `vc-deduce-fileset' to determine files to stash."
  (interactive "sStash name: ")
  (let ((root (vc-git-root default-directory)))
    (when root
      (apply #'vc-git--call nil nil "stash" "push" "-m" name
             (vc-git--deduce-files-for-stash))
      (vc-resynch-buffer root t t))))

(defvar vc-git-stash-read-history nil
  "History for `vc-git-stash-read'.")

(cl-defun vc-git-stash-read (prompt &key default-most-recent)
  "Prompt the user, with PROMPT, to select a git stash.
PROMPT is passed to `format-prompt'.  If DEFAULT-MOST-RECENT is non-nil,
then the most recently pushed stash is the default selection."
  (if-let* ((stashes
             (split-string (vc-git--run-command-string nil
                                                       "stash" "list")
                           "\n" t)))
      (let* ((default (and default-most-recent (car stashes)))
             (prompt (format-prompt prompt
                                    (and default-most-recent
                                         "most recent, stash@{0}")))
             (stash (completing-read prompt stashes
                                     nil :require-match nil
                                     'vc-git-stash-read-history
                                     default)))
        (if (string-empty-p stash)
            (user-error "Not a stash")
          (string-match "^stash@{[[:digit:]]+}" stash)
          (match-string 0 stash)))
    (user-error "No stashes")))

(defun vc-git-stash-show (name)
  "Show the contents of stash NAME."
  (interactive (list (vc-git-stash-read "Show stash")))
  (vc-setup-buffer "*vc-git-stash*")
  (vc-git-command "*vc-git-stash*" 'async nil
                  "stash" "show" "--color=never" "-p" name)
  (set-buffer "*vc-git-stash*")
  (setq buffer-read-only t)
  (diff-mode)
  (pop-to-buffer (current-buffer)))

(defun vc-git-stash-apply (name)
  "Apply stash NAME."
  (interactive (list (vc-git-stash-read "Apply stash")))
  (vc-git-command "*vc-git-stash*" 0 nil "stash" "apply" "-q" name)
  (vc-resynch-buffer (vc-git-root default-directory) t t))

(defun vc-git-stash-pop (name)
  "Pop stash NAME."
  ;; Stashes are commonly popped off in reverse order, so pass non-nil
  ;; DEFAULT-MOST-RECENT to `vc-git-stash-read'.
  (interactive (list (vc-git-stash-read "Pop stash"
                                        :default-most-recent t)))
  (vc-git-command "*vc-git-stash*" 0 nil "stash" "pop" "-q" name)
  (vc-resynch-buffer (vc-git-root default-directory) t t))

(defun vc-git-stash-delete (name)
  "Delete stash NAME."
  (interactive (list (vc-git-stash-read "Delete stash")))
  (vc-git-command "*vc-git-stash*" 0 nil "stash" "drop" "-q" name)
  (vc-resynch-buffer (vc-git-root default-directory) t t))

(defun vc-git-stash-snapshot ()
  "Create a stash with the current uncommitted changes.
In `vc-dir-mode', if there are files marked, stash the changes to those.
If no files are marked, stash all uncommitted changes to tracked files.
In other modes, call `vc-deduce-fileset' to determine files to stash."
  (interactive)
  (apply #'vc-git--call nil nil "stash" "push" "-m"
	 (format-time-string "Snapshot on %Y-%m-%d at %H:%M")
         (vc-git--deduce-files-for-stash))
  (vc-git-command "*vc-git-stash*" 0 nil "stash" "apply" "-q" "stash@{0}")
  (vc-resynch-buffer (vc-git-root default-directory) t t))

(defun vc-git-stash-list ()
  (and-let* ((out (vc-git--run-command-string nil "stash" "list")))
    (split-string
     (replace-regexp-in-string
      "^stash@" "             " out)
     "\n"
     t)))

(defun vc-git-stash-get-at-point (point)
  (save-excursion
    (goto-char point)
    (beginning-of-line)
    (if (looking-at "^ +\\({[0-9]+}\\):")
        (match-string-no-properties 1)
      (error "Cannot find stash at point"))))

;; vc-git-stash-delete-at-point must be called from a vc-dir buffer.
(declare-function vc-dir-refresh "vc-dir" ())

(defun vc-git-stash-delete-at-point ()
  "Delete the stash at point."
  (interactive)
  (let ((stash (vc-git-stash-get-at-point (point))))
    (when (y-or-n-p (format "Remove stash %s ? " stash))
      (vc-git--run-command-string nil "stash" "drop" (format "stash@%s" stash))
      (vc-dir-refresh))))

(defun vc-git-stash-show-at-point ()
  "Show the stash at point."
  (interactive)
  (vc-git-stash-show (format "stash@%s" (vc-git-stash-get-at-point (point)))))

(defun vc-git-stash-apply-at-point ()
  "Apply the stash at point."
  (interactive)
  (let (vc-dir-buffers) ; Small optimization.
    (vc-git-stash-apply (format "stash@%s" (vc-git-stash-get-at-point (point)))))
  (vc-dir-refresh))

(defun vc-git-stash-pop-at-point ()
  "Pop the stash at point."
  (interactive)
  (let (vc-dir-buffers) ; Likewise.
    (vc-git-stash-pop (format "stash@%s" (vc-git-stash-get-at-point (point)))))
  (vc-dir-refresh))

(defun vc-git-stash-menu (e)
  (interactive "e")
  (vc-dir-at-event e (popup-menu vc-git-stash-menu-map e)))

(defun vc-git--worktrees ()
  "Return an alist of alists regarding this repository's worktrees.
The keys into the outer alist are the worktree root directories; so,
there is one inner alist for each worktree.  The keys and values of each
inner alist are the worktree attributes returned by `git worktree list';
see the \"LIST OUTPUT FORMAT\" section of the git-worktree(1) manual
page for the meanings of these attributes."
  (with-temp-buffer
    (vc-git-command nil 0 nil "worktree" "prune")
    (let ((have-worktree-list-porcelain-z
           ;; The -z option to 'worktree list --porcelain' appeared in 2.36
           (version<= "2.36" (vc-git--program-version))))
      (vc-git-command t 0 nil "worktree" "list" "--porcelain"
                      (and have-worktree-list-porcelain-z "-z"))
      (let (worktrees current-root current-rest)
        (goto-char (point-min))
        (while
            (re-search-forward
             (if have-worktree-list-porcelain-z
                 "\\=\\(\\([a-zA-Z]+\\)\\(?: \\([^\0]+\\)\\)?\\)?\0"
               "\\=\\(\\([a-zA-Z]+\\)\\(?: \\([^\n]+\\)\\)?\\)?\n")
             nil t)
          (if (match-string 1)
              (let ((k (intern (match-string 2)))
                    (v (or (match-string 3) t)))
                (cond ((and (not current-root) (eq k 'worktree))
                       (setq current-root (file-name-as-directory v)))
                      ((not (eq k 'worktree))
                       (push (cons k v) current-rest))
                      (t
                       (error "'git worktree' output parse error"))))
            (push (cons current-root current-rest) worktrees)
            (setq current-root nil current-rest nil)))
        (or worktrees
            (error "'git worktree' output parse error"))))))

(defun vc-git-known-other-working-trees ()
  "Implementation of `known-other-working-trees' backend function for Git."
  (cl-loop with root = (file-truename
                        (expand-file-name (vc-git-root default-directory)))
           for (worktree) in (vc-git--worktrees)
           unless (equal worktree root)
           collect (abbreviate-file-name worktree)))

(defun vc-git-add-working-tree (directory)
  "Implementation of `add-working-tree' backend function for Git."
  (letrec ((dir (expand-file-name directory))
           (vc-filter-command-function #'list) ; see `vc-read-revision'
           (revs (vc-git-revision-table nil))
           (table (lazy-completion-table table (lambda () revs)))
           (branch (completing-read (format-prompt "New or existing branch"
                                                   "latest revision, detached")
                                    table nil nil nil 'vc-revision-history))
           (args (cond ((string-empty-p branch)
                        (list "--detach" dir))
                       ((member branch revs)
                        (list dir branch))
                       (t
                        (list "-b" branch dir (vc-git--read-start-point))))))
    (apply #'vc-git-command nil 0 nil "worktree" "add" args)))

(defun vc-git-delete-working-tree (directory)
  "Implementation of `delete-working-tree' backend function for Git."
  ;; Avoid assuming we have 'git worktree remove' which older Git lacks.
  (delete-directory directory t t)
  (vc-git-command nil 0 nil "worktree" "prune"))

(defun vc-git-move-working-tree (from to)
  "Implementation of `move-working-tree' backend function for Git."
  (let ((v (vc-git--program-version)))
    (cond ((version<= "2.29" v)
           ;; 'git worktree move' can't move the main worktree,
           ;; but moving and then repairing can.
           (rename-file from (directory-file-name to) 1)
           (let ((default-directory to))
             (vc-git-command nil 0 nil "worktree" "repair")))
          ((version<= "2.17" v)
           ;; We lack 'git worktree repair' but have 'git worktree move'.
           (vc-git-command nil 0 nil "worktree" "move"
                           (expand-file-name from)
                           (expand-file-name to)))
          (t
           ;; We don't even have 'git worktree move'.
           (error "Your Git is too old to relocate other working trees")))))


;;; Internal commands

(defun vc-git--env-vars (subcommand)
  "Return env vars for the `process-environment' of Git processes."
  `("GIT_DIR"
    ,@(and vc-git-use-literal-pathspecs
           '("GIT_LITERAL_PATHSPECS=1"))
    ;; Avoid optional repository locking during background operations
    ;; (bug#21559, bug#80903).  Skipping these locks is always safe and
    ;; can only lead to subsequent commands running more slowly.
    ;; The "git status" case covers how `vc-checkin' uses
    ;; `vc-dir-resynch-file' to update the display state of files
    ;; undergoing an asynchronous check-in.
    ,@(and (or revert-buffer-in-progress
               (equal subcommand "status"))
           '("GIT_OPTIONAL_LOCKS=0"))))

(defun vc-git-command (buffer okstatus file-or-list &rest flags)
  "A wrapper around `vc-do-command' for use in vc-git.el.
The difference to `vc-do-command' is that this function always invokes
`vc-git-program'."
  (let* ((coding-system-for-read
          (or coding-system-for-read vc-git-log-output-coding-system))
         ;; Commands which pass command line arguments which might
         ;; contain non-ASCII have to bind `coding-system-for-write' to
         ;; `locale-coding-system' when (eq system-type 'windows-nt)
         ;; because MS-Windows has the limitation that command line
         ;; arguments must be in the system codepage.  We do that only
         ;; within the commands which must do it, instead of implementing
         ;; it here, even though that means code repetition.  This is
         ;; because this let-binding has the disadvantage of overriding
         ;; any `coding-system-for-write' explicitly selected by the user
         ;; (e.g. with C-x RET c), or by enclosing function calls.  So we
         ;; want to do it only for commands which really require it.
	 (coding-system-for-write
          (or coding-system-for-write vc-git-commits-coding-system))
         (process-environment (append (vc-git--env-vars (car flags))
                                      process-environment))
         (file1 (and (not (cdr-safe file-or-list))
                     (or (car-safe file-or-list) file-or-list)))
         (file-list-is-rootdir (and file1
                                    (directory-name-p file1)
                                    (equal file1 (vc-git-root file1))))
         (default-directory (if file-list-is-rootdir
                                file1
                              default-directory)))
    (apply #'vc-do-command (or buffer "*vc*") okstatus vc-git-program
           ;; Three cases:
           ;; - operating on root directory and command is one where doing
           ;;   so requires passing "." to have the usual effect
           ;;   (e.g. 'git checkout --'   will do nothing;
           ;;         'git checkout -- .' will revert all files as desired)
           ;; - operating on root directory and command is one where we
           ;;   must pass no list of files to have the usual effect
           ;;   (e.g. 'git log' for root logs as discussed in bug#16897)
           ;; - not operating on root directory,
           ;;   pass FILE-OR-LIST along as normal.
           (cond ((and file-list-is-rootdir
                       (member (car flags) '("checkout")))
                  ".")
                 ((not file-list-is-rootdir)
                  file-or-list))
           (cons "--no-pager" flags))))

(defun vc-git--empty-db-p ()
  "Check if the git db is empty (no commit done yet)."
  (let (process-file-side-effects)
    (not (zerop (vc-git--call nil nil "rev-parse" "--verify" "HEAD")))))

(defun vc-git--call (infile buffer command &rest args)
  ;; We don't need to care the arguments.  If there is a file name, it
  ;; is always a relative one.  This works also for remote
  ;; directories.  We enable `inhibit-null-byte-detection', otherwise
  ;; Tramp's eol conversion might be confused.
  (let ((inhibit-null-byte-detection t)
	(coding-system-for-read
         (or coding-system-for-read vc-git-log-output-coding-system))
	(coding-system-for-write
         (or coding-system-for-write vc-git-commits-coding-system))
	(process-environment (append (vc-git--env-vars command)
                                     process-environment)))
    (apply #'process-file vc-git-program infile buffer nil
           "--no-pager" command args)))

(defun vc-git--out-ok (command &rest args)
  "Run `git COMMAND ARGS...' and insert standard output in current buffer.
Return whether the process exited with status zero."
  (zerop (apply #'vc-git--call nil '(t nil) command args)))

(defun vc-git--out-str (command &rest args)
  "Run `git COMMAND ARGS...' and return standard output as a string.
The exit status is ignored."
  (with-output-to-string
    (with-current-buffer standard-output
      (apply #'vc-git--out-ok command args))))

(defun vc-git--out-match (args regexp group)
  "Run `git ARGS...' and return match for group number GROUP of REGEXP.
Return nil if the output does not match.  The exit status is ignored."
  (let ((out (apply #'vc-git--out-str args)))
    (when (string-match regexp out)
      (match-string group out))))

(defun vc-git--run-command-string (file &rest args)
  "Run a git command on FILE and return its output as string.
FILE can be nil."
  (let* ((ok t)
         (str (with-output-to-string
                (with-current-buffer standard-output
                  (unless (apply #'vc-git--out-ok
				 (if file
				     (append args (list (file-relative-name
							 file)))
				   args))
                    (setq ok nil))))))
    (and ok str)))

(defun vc-git-symbolic-commit (commit &optional force)
  "Translate revision string of COMMIT to a symbolic form.
If the optional argument FORCE is non-nil, the returned value is
allowed to include revision specifications like \"master~8\"
\(the 8th parent of the commit currently pointed to by the master
branch), otherwise such revision specifications are rejected, and
the function returns nil."
  (and commit
       (with-temp-buffer
         (and
          (vc-git--out-ok "name-rev" "--no-undefined" "--name-only" commit)
          (goto-char (point-min))
          (or force (not (looking-at "^.*[~^].*$" t)))
          (= (forward-line 2) 1)
          (bolp)
          (buffer-substring-no-properties (point-min)
                                          (1- (point-max)))))))

(defvar-keymap vc-dir-git-mode-map
  "z c" #'vc-git-stash
  "z s" #'vc-git-stash-snapshot
  "z p" #'vc-git-stash-pop
  "z d" #'vc-git-stash-delete)

(define-minor-mode vc-dir-git-mode
  "A minor mode for git-specific commands in `vc-dir-mode' buffers.
Also note that there are git stash commands available in the
\"Stash\" section at the head of the buffer."
  :lighter " Git")

;;; Changes
;; The backend of vc-change.el.  A change compares BASE with TARGET in the
;; worktree ROOT, each a revision, `:index' or `:worktree', BASE nil the
;; empty tree.  Every call runs git without waiting for it and returns a
;; function that stops it; its callback gets git's output.

(defconst vc-git--change-diff '("diff" "--no-ext-diff" "--no-color" "-M" "--src-prefix=a/" "--dst-prefix=b/")
  "The diff command every change runs, whatever the user's configuration.")

(defun vc-git--drain (pipe)
  "Read what is left of PIPE, a process's standard error, then close it."
  (let ((tries 40))
    (while (and (process-live-p pipe) (> tries 0) (accept-process-output pipe 0.05 nil t))
      (cl-decf tries)))
  (when (process-live-p pipe) (delete-process pipe)))

(defun vc-git--async-done (process out err callback okstatus &optional pipe)
  "PROCESS ended: give CALLBACK its output OUT, or the error in ERR, its
standard error's buffer, whole once PIPE, its standard error, is read."
  (when pipe (vc-git--drain pipe))
  (unwind-protect
      (if (and (eq (process-status process) 'exit)
               (memq (process-exit-status process) (or okstatus '(0))))
          (funcall callback out nil)
        ;; Git says some failures, as "nothing to commit", on its output.
        (funcall callback nil
                 (or (seq-some (lambda (buffer)
                                 (when (buffer-live-p buffer)
                                   (let ((text (string-trim (with-current-buffer buffer (buffer-string)))))
                                     (unless (string-empty-p text) text))))
                               (list err out))
                     (format "git ended: %s %s" (process-status process) (process-exit-status process)))))
    (let ((kill-buffer-query-functions nil))
      (mapc #'kill-buffer (seq-filter #'buffer-live-p (list out err))))))

(cl-defun vc-git--async (root args callback &key input okstatus (coding 'utf-8-unix) filter)
  "Run git with ARGS in ROOT, INPUT on its standard input; return a stopper.
INPUT is a string, or a buffer whose whole text, narrowed or not, is
sent before this returns.  CALLBACK gets the output buffer and nil when
git exits with a status in OKSTATUS (default 0), else nil and git's
error; the buffer dies after.  Output is decoded with CODING.  With
FILTER, a process filter, the output goes to it as it comes instead of
to the buffer.  The returned function stops git.  When git cannot start
or starting it is quit, this signals, nothing of it left behind."
  (let* ((default-directory (file-name-as-directory root))
         ;; Paths are paths, never pathspec patterns: `[id].tsx' is not `i.tsx'.
         (process-environment (append '("GIT_OPTIONAL_LOCKS=0" "GIT_LITERAL_PATHSPECS=1") process-environment))
         (out (generate-new-buffer " *vc-git-change*" t))
         (err (generate-new-buffer " *vc-git-change-error*" t))
         (stderr nil) (process nil))
    (condition-case failure
        (progn
          ;; A pipe of its own, so no "Process ... finished" lands in its text.
          (setq stderr (make-pipe-process :name "vc-git-change-error" :buffer err :noquery t
                                          :coding coding :sentinel #'ignore)
                process (make-process
                         :name "vc-git-change" :buffer out :stderr stderr :noquery t
                         :connection-type 'pipe :coding coding
                         :command (append (list vc-git-program "--no-pager" "-c" "core.quotepath=false") args)
                         :sentinel (lambda (process _)
                                     (unless (process-live-p process)
                                       (vc-git--async-done process out err callback okstatus stderr)))))
          ;; Set before any output is read: none is until this returns.
          (when filter (set-process-filter process filter))
          (when input
            (if (bufferp input)
                (with-current-buffer input
                  (save-restriction (widen) (process-send-region process (point-min) (point-max))))
              (process-send-string process input))
            (process-send-eof process)))
      (t
       (dolist (p (list process stderr)) (when (processp p) (set-process-sentinel p #'ignore) (delete-process p)))
       (let ((kill-buffer-query-functions nil)) (mapc #'kill-buffer (seq-filter #'buffer-live-p (list out err))))
       (signal (car failure) (cdr failure))))
    (lambda ()
      (when (process-live-p process) (delete-process process))
      (when (process-live-p stderr) (delete-process stderr)))))

(defun vc-git--change-rank (endpoint)
  "How far from the commits ENDPOINT is: a revision 0, the index 1, the files 2."
  (pcase endpoint (:worktree 2) (:index 1) (_ 0)))

(defun vc-git--change-args (base target)
  "The arguments after `git diff' comparing BASE with TARGET."
  (let* ((reverse (> (vc-git--change-rank base) (vc-git--change-rank target)))
         (from (or (if reverse target base) vc-git--empty-tree))
         (to (if reverse base target)))
    (append (and reverse '("-R"))
            (pcase (cons from to)
              (`(:index . :worktree) nil)
              (`(,(pred stringp) . :worktree) (list from))
              (`(,(pred stringp) . :index) (list "--cached" from))
              (`(,(pred stringp) . ,(pred stringp)) (list from to))
              (_ (error "Nothing to compare: %S with %S" base target))))))

(defun vc-git--change-status (letter)
  "The change status a --raw status LETTER names."
  (pcase letter
    (?A 'added) (?C 'copied) (?D 'deleted) (?R 'renamed) (?T 'typechange) (?U 'unmerged)
    (_ 'modified)))

(defun vc-git--change-oid (oid)
  "OID, or nil for git's all-zero name of no object."
  (unless (string-match-p "\\`0*\\'" oid) oid))

(defun vc-git--change-records (output)
  "OUTPUT of `git diff --raw --numstat -z' as change-files plists.
The raw records come first, then the numstat ones in the same order."
  (let ((tokens (split-string output "\0")) raws stats)
    (while tokens
      (let ((token (pop tokens)))
        (cond
         ((string-empty-p token))
         ((string-prefix-p ":" token)
          (let* ((fields (split-string (substring token 1) " "))
                 (status (vc-git--change-status (aref (nth 4 fields) 0)))
                 (paths (if (memq status '(renamed copied)) (list (pop tokens) (pop tokens)) (list (pop tokens)))))
            (push (list :file (car (last paths)) :old (and (cdr paths) (car paths)) :status status
                        :old-oid (vc-git--change-oid (nth 2 fields)) :new-oid (vc-git--change-oid (nth 3 fields)))
                  raws)))
         (t
          (pcase-let ((`(,added ,deleted ,path) (split-string token "\t")))
            (when (string-empty-p path) (pop tokens) (pop tokens))
            (push (if (equal added "-") (list :added 0 :deleted 0 :binary t)
                    (list :added (string-to-number added) :deleted (string-to-number deleted) :binary nil))
                  stats))))))
    (cl-mapcar (lambda (raw stat) (append raw stat))
               (nreverse raws) (append (nreverse stats) (make-list (length raws) nil)))))

(defun vc-git--change-untracked (output)
  "OUTPUT of `git ls-files -z --others' as change-files plists."
  (mapcar (lambda (file) (list :file file :status 'untracked :added nil :deleted nil :binary nil))
          (split-string output "\0" t)))

(defun vc-git--change-join (count callback)
  "A function of (INDEX VALUE ERROR) calling CALLBACK once COUNT values came.
CALLBACK gets the values in INDEX order and nil, or nil and the first error."
  ;; Not `values': a session makes it special, and a special variable is
  ;; never captured, so the function would see the global one.
  (let ((results (make-list count nil)) (left count) (failed nil))
    (lambda (index value error)
      (setf (nth index results) value)
      (setq failed (or failed error) left (1- left))
      (when (= left 0)
        (if failed (funcall callback nil failed) (funcall callback results nil))))))

(defun vc-git--change-output (callback parse)
  "A git callback giving CALLBACK its output read by PARSE, or the error."
  (lambda (out error)
    (funcall callback (and out (with-current-buffer out (funcall parse (buffer-string)))) error)))

(defun vc-git-change-files (root base target callback)
  "Start listing the files changed from BASE to TARGET in ROOT; return a stopper.
CALLBACK gets a list of (:file :old :status :added :deleted :binary
:old-oid :new-oid) plists and nil, or nil and an error.  For a TARGET of
`:worktree' the untracked files come too, from a second git."
  (let* ((untracked (and (eq target :worktree) (not (eq base :worktree))))
         (join (vc-git--change-join (if untracked 2 1)
                                    (lambda (lists error) (funcall callback (apply #'append lists) error))))
         (stops (list (vc-git--async
                       root (append vc-git--change-diff '("--raw" "--numstat" "-z" "--no-abbrev")
                                    (vc-git--change-args base target) '("--"))
                       (vc-git--change-output (lambda (v e) (funcall join 0 v e)) #'vc-git--change-records)))))
    (when untracked
      (push (vc-git--async root '("ls-files" "-z" "--others" "--exclude-standard")
                           (vc-git--change-output (lambda (v e) (funcall join 1 v e)) #'vc-git--change-untracked))
            stops))
    (lambda () (mapc #'funcall stops))))

(defun vc-git--change-only (file callback)
  "A git callback giving CALLBACK its output narrowed to FILE's patch, or
an error when FILE has none in it: never another file's patch."
  (lambda (out error)
    (let ((span (and out (with-current-buffer out (cdr (assoc file (vc-git--patch-spans)))))))
      (cond (error (funcall callback nil error))
            ((null span) (funcall callback nil (format "%s is not in this change; refresh the view" file)))
            (t (with-current-buffer out (narrow-to-region (car span) (cdr span)))
               (funcall callback out nil))))))

(defun vc-git-change-patch (root base target entry callback &optional full)
  "Start the patch of ENTRY, a change-files plist, from BASE to TARGET in ROOT.
CALLBACK gets the buffer holding the patch, live while it runs, and nil,
or nil and an error.  With FULL, the patch applies whole: binary
contents too.  Return a function that stops git."
  (let* ((file (plist-get entry :file))
         (diff (append vc-git--change-diff (and full '("--binary"))))
         (callback (vc-git--change-only file callback)))
    (if (eq (plist-get entry :status) 'untracked)
        (vc-git--async root (append (list (car diff) "--no-index") (cdr diff) (list "--" null-device file))
                       callback :okstatus '(0 1))
      (vc-git--async root (append diff (vc-git--change-args base target)
                                  (list "--") (delq nil (list (plist-get entry :old) file)))
                     callback))))

(defun vc-git-change-patches (root base target callback)
  "Start every file's patch from BASE to TARGET in ROOT, in one git.
CALLBACK gets the buffer holding them, live while it runs, an alist of
\(FILE START . END) each file's patch in it, and nil; or nil, nil and an
error.  Untracked files are not in it.  Return a function that stops git."
  (vc-git--async root (append vc-git--change-diff (vc-git--change-args base target) '("--"))
                 (lambda (out error)
                   (funcall callback out (and out (with-current-buffer out (vc-git--patch-spans))) error))))

(defun vc-git--patch-path (text prefix)
  "The path in TEXT, a patch header's path field, without PREFIX (a/ or b/)."
  (let* ((text (string-trim-right text "\t"))
         (path (if (string-prefix-p "\"" text)
                   (let ((read (read text)))
                     ;; Octal escapes read as bytes; other text is decoded already.
                     (if (multibyte-string-p read) read (decode-coding-string read 'utf-8)))
                 text)))
    (if (string-prefix-p prefix path) (substring path (length prefix)) path)))

(defun vc-git--patch-file (start end)
  "The file the patch between START and END is of, from its header lines."
  (save-excursion
    (goto-char start)
    (let ((header-end (save-excursion (if (re-search-forward "^@@" end t) (match-beginning 0) end))))
      (cond
       ((re-search-forward "^\\(?:rename\\|copy\\) to \\(.*\\)$" header-end t)
        (vc-git--patch-path (match-string 1) ""))
       ((re-search-forward "^\\+\\+\\+ \\(\\(?:\"b/\\|b/\\).*\\)$" header-end t)
        (vc-git--patch-path (match-string 1) "b/"))
       ((re-search-forward "^--- \\(\\(?:\"a/\\|a/\\).*\\)$" header-end t)
        (vc-git--patch-path (match-string 1) "a/"))
       ((progn (goto-char start) (looking-at "diff --git \\(.*\\)$"))
        (let ((both (match-string 1)))
          (if (string-suffix-p "\"" both)
              (vc-git--patch-path (substring both (1+ (string-match " \"b/" both))) "b/")
            (vc-git--patch-path (substring both (/ (+ (length both) 1) 2)) "b/"))))))))

(defun vc-git--patch-spans ()
  "Each file's patch in this buffer of `git diff' output: (FILE START . END).
A file in two patches in a row, as a type change is, spans both."
  (save-excursion
    (goto-char (point-min))
    (let ((starts nil) (spans nil))
      (while (re-search-forward "^diff --git " nil t)
        (push (match-beginning 0) starts))
      (setq starts (nreverse starts))
      (while starts
        (let* ((start (pop starts)) (end (or (car starts) (point-max)))
               (file (vc-git--patch-file start end)))
          (if (equal file (caar spans))
              (setcdr (cdar spans) end)
            (push (cons file (cons start end)) spans))))
      (nreverse spans))))

(defun vc-git-change-merge-base (root a b callback)
  "Start finding the best common ancestor of A and B in ROOT; return a stopper.
CALLBACK gets its full name and nil, or nil and an error."
  (vc-git--async root (list "merge-base" a b)
                 (vc-git--change-output callback #'string-trim)))

(defun vc-git-change-resolve (root revisions callback)
  "Start naming REVISIONS in ROOT by their full object names; return a stopper.
CALLBACK gets the names in order, nil for a revision there is none of
\(the parent of a root commit), and nil; or nil and an error."
  (vc-git--async root '("cat-file" "--batch-check=%(objectname)")
                 (vc-git--change-output
                  callback (lambda (text)
                             (mapcar (lambda (line) (unless (string-suffix-p " missing" line) line))
                                     (split-string text "\n" t))))
                 :input (mapconcat (lambda (rev) (concat rev "\n")) revisions "")))

(defun vc-git-change-parent (root revision callback)
  "Start naming REVISION and its first parent in ROOT; return a stopper.
CALLBACK gets (ID PARENT), PARENT nil for a root commit, and nil; or nil
and an error."
  (vc-git-change-resolve root (list revision (concat revision "^")) callback))

(defun vc-git-change-head-revision ()
  "The revision the worktree's files were checked out from: HEAD."
  "HEAD")

(defun vc-git-change-revisions (root callback)
  "Start listing the revision names of ROOT for prompts; return a stopper.
CALLBACK gets HEAD, then its branches, tags and remote refs, most
recently committed first, and nil; or nil and an error."
  (vc-git--async root '("for-each-ref" "--sort=-committerdate" "--format=%(refname:short)"
                        "refs/heads" "refs/tags" "refs/remotes")
                 (vc-git--change-output callback (lambda (text) (cons "HEAD" (split-string text "\n" t))))))

(cl-defun vc-git-apply-patch (root patch-buffer callback &key reverse cached index)
  "Start applying the patch in PATCH-BUFFER to ROOT's working tree; return a
stopper.  REVERSE takes it back out; CACHED applies it to the index
instead, INDEX to both.  PATCH-BUFFER is read before this returns.
CALLBACK gets nil, or git's error when the patch does not apply."
  (vc-git--async root (append '("apply" "--whitespace=nowarn")
                              (and reverse '("--reverse")) (and cached '("--cached")) (and index '("--index")))
                 (lambda (_out error) (funcall callback error))
                 :input patch-buffer))

(defun vc-git-change-file-content (root endpoint file callback)
  "Start reading FILE as ENDPOINT, a revision or `:index', has it in ROOT.
CALLBACK gets the buffer holding it, live while it runs, and nil, or nil
and an error.  Return a function that stops git."
  (vc-git--async root (list "cat-file" "blob" (concat (if (eq endpoint :index) "" endpoint) ":" file))
                 callback :coding 'undecided))
;;; Review

;; The review list's queries (vc-review.el): what work is in flight in a
;; repository, its worktrees and branches against a trunk.  Each runs git
;; asynchronously and hands its CALLBACK plain data; the parsers are pure.
;; Git runs with --no-optional-locks: probing another worktree must never
;; take its index lock while an agent commits there.

(defun vc-git--review-run (root args callback)
  "Run git ARGS in ROOT asynchronously, return the process.
CALLBACK gets the exit status and the standard output as a string; on a
non-zero exit, the standard error instead."
  (let* ((default-directory (file-name-as-directory root))
         (out (generate-new-buffer " *vc-git-review*" t))
         (err (generate-new-buffer " *vc-git-review-err*" t)))
    (make-process
     :name "vc-git-review" :buffer out :stderr err :noquery t :connection-type 'pipe
     :command (append (list vc-git-program "--no-optional-locks" "-c" "core.quotepath=false") args)
     :sentinel (lambda (process _event)
                 (when (memq (process-status process) '(exit signal))
                   (let* ((exit (process-exit-status process))
                          (text (with-current-buffer (if (zerop exit) out err) (buffer-string))))
                     ;; Standard error can land after the exit: never an
                     ;; empty failure.
                     (when (and (/= exit 0) (string-blank-p text))
                       (setq text (format "%s %s failed (exit %d)" vc-git-program (car args) exit)))
                     (kill-buffer out)
                     (kill-buffer err)
                     (funcall callback exit text)))))))

(defun vc-git--review-split (text)
  "TEXT's NUL-separated fields, the empty ones kept."
  (split-string text "\0"))

(defun vc-git-review-parse-trunk (text)
  "The trunk TEXT names, the output of for-each-ref over origin/HEAD and
refs/heads/ as REFNAME NUL SYMREF lines: origin/HEAD's branch (local when
there is one, else the remote's), else main, else master, else nil."
  (let ((heads nil) (origin nil))
    (dolist (line (split-string text "\n" t))
      (pcase-let ((`(,ref ,target) (vc-git--review-split line)))
        (if (equal ref "refs/remotes/origin/HEAD")
            (setq origin (and (string-prefix-p "refs/remotes/origin/" target)
                              (substring target (length "refs/remotes/origin/"))))
          (push (string-remove-prefix "refs/heads/" ref) heads))))
    (cond ((and origin (member origin heads)) origin)
          (origin (concat "origin/" origin))
          ((member "main" heads) "main")
          ((member "master" heads) "master"))))

(defun vc-git-review-trunk (root callback)
  "Find ROOT's trunk (`vc-git-review-parse-trunk'), call CALLBACK with it
or nil."
  (vc-git--review-run root '("for-each-ref" "--format=%(refname)%00%(symref)"
                             "refs/remotes/origin/HEAD" "refs/heads/")
                      (lambda (exit text)
                        (funcall callback (and (zerop exit) (vc-git-review-parse-trunk text))))))

(defun vc-git-review-parse-worktrees (text)
  "The worktrees of TEXT, `git worktree list --porcelain -z' output: each
a plist (:path :head :branch :main :prunable), :branch nil when detached,
:main t on the first, the main worktree."
  (let ((worktrees nil) (current nil))
    (dolist (field (vc-git--review-split text))
      (cond ((string-prefix-p "worktree " field)
             (setq current (list :path (substring field 9) :main (null worktrees)))
             (push current worktrees))
            ((null current))
            ((string-prefix-p "HEAD " field) (plist-put current :head (substring field 5)))
            ((string-prefix-p "branch refs/heads/" field)
             (plist-put current :branch (substring field (length "branch refs/heads/"))))
            ((string-prefix-p "prunable" field) (plist-put current :prunable t))))
    (nreverse worktrees)))

(defun vc-git--review-ref-format (trunk)
  "The for-each-ref format of a branch row, counted against TRUNK."
  (concat "--format=%(refname:lstrip=2)%00%(objectname)%00%(ahead-behind:" trunk
          ")%00%(committerdate:unix)%00%(subject)"))

(defun vc-git-review-parse-branches (text)
  "The branches of TEXT, for-each-ref output in the format
`vc-git--review-ref-format' gives: each a plist (:name :head :ahead
:behind :time :subject)."
  (mapcar (lambda (line)
            (pcase-let* ((`(,name ,head ,counts ,time . ,subject) (vc-git--review-split line))
                        (`(,ahead ,behind) (mapcar #'string-to-number (split-string (or counts "") " "))))
              (list :name name :head head :ahead ahead :behind behind
                    :time (and time (not (string-empty-p time)) (string-to-number time))
                    :subject (string-join subject "\0"))))
          (split-string text "\n" t)))

(defun vc-git-review-parse-commits (text)
  "TEXT, `git log --no-walk' lines of SHA NUL TIME NUL SUBJECT, as an
alist (SHA :time TIME :subject SUBJECT)."
  (mapcar (lambda (line)
            (pcase-let ((`(,sha ,time . ,subject) (vc-git--review-split line)))
              (list sha :time (string-to-number time) :subject (string-join subject "\0"))))
          (split-string text "\n" t)))

(defun vc-git--review-join (worktrees branches commits)
  "WORKTREES with what BRANCHES and COMMITS (detached heads') say of their
tips: :ahead :behind :time :subject."
  (let ((by-name (make-hash-table :test #'equal :size (length branches))))
    (dolist (branch branches) (puthash (plist-get branch :name) branch by-name))
    (mapcar (lambda (worktree)
              (let ((tip (if-let* ((name (plist-get worktree :branch)))
                             (gethash name by-name)
                           (cdr (assoc (plist-get worktree :head) commits)))))
                (append worktree
                        (list :ahead (plist-get tip :ahead) :behind (plist-get tip :behind)
                              :time (plist-get tip :time) :subject (plist-get tip :subject)))))
            worktrees)))

(defun vc-git--review-detached (root worktrees branches handle callback)
  "Call CALLBACK with (:worktrees :branches): WORKTREES joined with
BRANCHES and, in one more process when any is detached, their heads'
commits.  That process is added to HANDLE, the call's list of processes."
  (let ((heads (delq nil (mapcar (lambda (w) (and (not (plist-get w :branch)) (plist-get w :head)))
                                 worktrees)))
        (done (lambda (commits)
                (funcall callback (list :worktrees (vc-git--review-join worktrees branches commits)
                                        :branches branches)))))
    (if (null heads)
        (funcall done nil)
      (nconc handle
             (list (vc-git--review-run root (append '("log" "--no-walk=unsorted" "--format=%H%x00%ct%x00%s") heads)
                                       (lambda (exit text)
                                         (funcall done (and (zerop exit) (vc-git-review-parse-commits text))))))))))

(defun vc-git-review-work (root trunk callback)
  "Collect ROOT's work in flight against TRUNK, call CALLBACK with it.
Its argument is (:worktrees WORKTREES :branches BRANCHES), each worktree
from `vc-git-review-parse-worktrees' with its tip's :ahead :behind :time
:subject, each branch from `vc-git-review-parse-branches'; or (:error
MESSAGE).  Two processes run at once, returned as a list; a third for
detached heads runs once both are done, added to that list."
  (let (worktrees branches (left 2) failed handle)
    (cl-flet ((landed ()
                (when (zerop (cl-decf left))
                  (if failed
                      (funcall callback (list :error (string-trim failed)))
                    (vc-git--review-detached root worktrees branches handle callback)))))
      (setq handle
        (list
         (vc-git--review-run root '("worktree" "list" "--porcelain" "-z")
                             (lambda (exit text)
                               (if (zerop exit) (setq worktrees (vc-git-review-parse-worktrees text)) (setq failed text))
                               (landed)))
         (vc-git--review-run root (list "for-each-ref" (vc-git--review-ref-format trunk) "refs/heads/")
                             (lambda (exit text)
                               ;; A trunk git cannot find fails the whole query.
                               (if (zerop exit) (setq branches (vc-git-review-parse-branches text)) (setq failed text))
                               (landed))))))))

(defun vc-git--review-file (file)
  "FILE's text, trimmed, or nil when it cannot be read."
  (when (file-readable-p file)
    (with-temp-buffer
      (insert-file-contents file)
      (string-trim (buffer-string)))))

(defun vc-git-review-main-root (root)
  "The main worktree of the repository whose worktree ROOT is: ROOT,
unless its .git is a file naming a linked worktree's git directory, whose
commondir names the main one's.  Read from files, no process."
  (let* ((dotgit (expand-file-name ".git" root))
         (link (and (file-regular-p dotgit) (vc-git--review-file dotgit)))
         (gitdir (and link (string-prefix-p "gitdir: " link)
                      (expand-file-name (substring link 8) root)))
         (common (and gitdir (vc-git--review-file (expand-file-name "commondir" gitdir))))
         (main (and common (directory-file-name (expand-file-name common gitdir)))))
    (if (and main (equal (file-name-nondirectory main) ".git"))
        (file-name-directory main)
      root)))

(defun vc-git-review-parse-status (text)
  "What TEXT, `git status --porcelain' lines, says of a worktree:
`modified' when a tracked file changed, else `untracked' when there are
new files, else nil."
  (let ((lines (split-string text "\n" t)))
    (cond ((seq-some (lambda (line) (not (string-prefix-p "?? " line))) lines) 'modified)
          (lines 'untracked))))

(defun vc-git-review-dirty (root worktree callback)
  "Ask whether WORKTREE has uncommitted changes, new files included, from
ROOT; call CALLBACK with the answer of `vc-git-review-parse-status',
or `unknown' when git could not tell."
  (vc-git--review-run root (list "-C" worktree "status" "--porcelain" "-unormal")
                      (lambda (exit text)
                        (funcall callback (if (zerop exit) (vc-git-review-parse-status text) 'unknown)))))

(defun vc-git-review-counts (root trunk rev callback)
  "Count REV's commits ahead of and behind TRUNK in ROOT; call CALLBACK
with (:ahead N :behind M), or nil when git could not tell."
  (vc-git--review-run root (list "rev-list" "--left-right" "--count" (concat trunk "..." rev))
                      (lambda (exit text)
                        (funcall callback
                                 (pcase (and (zerop exit) (mapcar #'string-to-number (split-string text)))
                                   (`(,behind ,ahead) (list :ahead ahead :behind behind)))))))

;;; Status

;; The status buffer's queries (vc-status.el): one `git status
;; --porcelain=v2' for the branch and the files, and beside it, at once,
;; HEAD's subject, the stashes and the commits ahead of and behind the
;; upstream; the operation in progress comes from files in the git
;; directory.  Staging, unstaging and committing run git without waiting
;; for it.  The parsers are pure.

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

;;; Log

;; The backend of the log graph (vc-log-graph.el).  One `git log --graph'
;; streams a line per commit, and one per stretch of graph between them;
;; a line is read (`vc-git-log-graph-parse') only once it is shown.  Git
;; colours the graph's lanes in six colours pinned here, each read back as
;; a lane number: the graph is git's own, re-faced by the view.

(defconst vc-git--log-format "%x00%H%x00%h%x00%P%x00%D%x00%aN%x00%at%x00%s"
  "A commit's fields after its graph, each after a NUL: id, short id,
parents, refs, author, time and subject.")

(defun vc-git--log-args (scope)
  "The arguments listing SCOPE, a plist of :revisions, :all, :exclude
and :file as `vc-log-graph-show' takes it."
  (let ((file (plist-get scope :file)) (all (plist-get scope :all)))
    (append (list "-c" "log.graphColors=red,green,yellow,blue,magenta,cyan"
                  "log" "--graph" "--color=always" "--no-show-signature" "--decorate=full"
                  (concat "--format=" vc-git--log-format))
            (and file '("--follow"))
            (and all '("--all"))
            '("--end-of-options")
            (or (plist-get scope :revisions) (and (not all) '("HEAD")))
            (mapcar (lambda (rev) (concat "^" rev)) (plist-get scope :exclude))
            '("--")
            (and file (list file)))))

(defun vc-git-log-graph (root scope lines done)
  "Start listing SCOPE's commits in ROOT as a graph; return a stopper.
SCOPE is a plist as `vc-log-graph-show' takes it.  LINES gets the
output's lines as they come, a list at a time, each one for
`vc-git-log-graph-parse'; DONE gets nil once all came, or git's error."
  (let ((rest ""))
    (vc-git--async root (vc-git--log-args scope)
                   (lambda (_out error)
                     (unless (or error (string-empty-p rest)) (funcall lines (list rest)))
                     (funcall done error))
                   :filter (lambda (_process text)
                             (let ((parts (split-string (concat rest text) "\n")))
                               (setq rest (car (last parts)))
                               (when (cdr parts) (funcall lines (nbutlast parts))))))))

(defun vc-git--log-lane (code)
  "The lane an SGR CODE of the pinned graph colours paints, 0 to 5, or nil."
  (and (string-match "\\`\\(?:1;\\)?3\\([1-6]\\)\\'" code)
       (1- (string-to-number (match-string 1 code)))))

(defun vc-git--log-graph-text (text)
  "TEXT, a graph as git colours it, as plain text, its trailing blanks
cut: each coloured character has a `vc-log-lane' property, its lane."
  (let ((start 0) (lane nil) (pieces nil))
    (while (string-match "\e\\[\\([0-9;]*\\)m" text start)
      (let ((from (match-beginning 0)) (to (match-end 0)) (code (match-string 1 text)))
        (push (cons (substring text start from) lane) pieces)
        (setq lane (vc-git--log-lane code) start to)))
    (push (cons (substring text start) lane) pieces)
    (string-trim-right
     (mapconcat (pcase-lambda (`(,piece . ,lane)) (if lane (propertize piece 'vc-log-lane lane) piece))
                (nreverse pieces)))))

(defun vc-git--log-ref (text)
  "TEXT, one of git's full ref decorations, as (KIND . NAME): KIND
`current' (HEAD's branch), `head' (a detached HEAD), `branch', `remote',
`tag' or `other'."
  (cond ((string-prefix-p "HEAD -> " text)
         (cons 'current (string-remove-prefix "refs/heads/" (substring text 8))))
        ((equal text "HEAD") (cons 'head "HEAD"))
        ((string-prefix-p "tag: refs/tags/" text) (cons 'tag (substring text 15)))
        ((string-prefix-p "refs/heads/" text) (cons 'branch (substring text 11)))
        ((string-prefix-p "refs/remotes/" text) (cons 'remote (substring text 13)))
        (t (cons 'other (string-remove-prefix "refs/" text)))))

(defun vc-git-log-graph-parse (line)
  "LINE of `vc-git-log-graph' as a plist: :graph, its graph
\(`vc-git--log-graph-text'), and on a commit's line :id :short :parents
:refs :author :time :subject, :refs each (KIND . NAME)
\(`vc-git--log-ref')."
  (let ((cut (string-search "\0" line)))
    (if (not cut)
        (list :graph (vc-git--log-graph-text line))
      (pcase-let ((`(,id ,short ,parents ,refs ,author ,time . ,subject)
                   (split-string (substring line (1+ cut)) "\0")))
        (list :graph (vc-git--log-graph-text (substring line 0 cut))
              :id id :short short :parents (split-string (or parents "") " " t)
              :refs (mapcar #'vc-git--log-ref (split-string (or refs "") ", " t))
              :author author :time (and time (string-to-number time))
              :subject (string-join subject "\0"))))))

(defun vc-git-log-message (root id callback)
  "Start reading commit ID's message and what it changed from its first
parent, file by file, in ROOT; return a stopper.  CALLBACK gets the text
and nil, or nil and an error."
  (vc-git--async root (list "show" "--no-color" "--no-show-signature" "--stat" "--diff-merges=first-parent"
                            "--format=%B" "--end-of-options" id "--")
                 (vc-git--change-output callback #'string-trim)))

;;; Operations

;; The backend of vc-ops.el and its topic files (vc-ops-branch.el,
;; vc-ops-history.el, vc-ops-stash.el, vc-ops-remote.el): branches, worktrees,
;; merges, rebases, picks, resets, stashes, tags and remotes.  Git never
;; waits on a terminal or an editor: a password prompt fails, a message
;; git would ask for is the one it made.  Each action's CALLBACK gets nil,
;; or git's whole output, both streams, when it fails.  The parsers are
;; pure.

(defconst vc-git--ops-environment
  '("GIT_TERMINAL_PROMPT=0" "GIT_EDITOR=true" "GIT_SEQUENCE_EDITOR=true" "GIT_MERGE_AUTOEDIT=no")
  "What every operation's git runs with: no terminal prompt, no editor.")

(defun vc-git--ops-done (process out callback)
  "PROCESS ended: give CALLBACK nil, or OUT's text when it failed."
  (let ((text (and (buffer-live-p out) (string-trim (with-current-buffer out (buffer-string))))))
    (when (buffer-live-p out) (let ((kill-buffer-query-functions nil)) (kill-buffer out)))
    (funcall callback
             (unless (and (eq (process-status process) 'exit) (zerop (process-exit-status process)))
               (if (or (null text) (string-empty-p text))
                   (format "git ended: %s %s" (process-status process) (process-exit-status process))
                 text)))))

(defun vc-git--ops-run (root args callback &optional environment)
  "Run git ARGS in ROOT, its input closed; return a stopper.
CALLBACK gets nil, or git's output, both streams, when it fails.
ENVIRONMENT, variables as `process-environment' has them, comes first."
  (let* ((default-directory (file-name-as-directory root))
         (process-environment (append environment vc-git--ops-environment process-environment))
         (out (generate-new-buffer " *vc-git-ops*" t))
         (process (make-process
                   :name "vc-git-ops" :buffer out :noquery t :connection-type 'pipe :coding 'utf-8-unix
                   :command (append (list vc-git-program "--no-pager" "-c" "core.quotepath=false") args)
                   :sentinel (lambda (process _)
                               (unless (process-live-p process) (vc-git--ops-done process out callback))))))
    (process-send-eof process)
    (lambda () (when (process-live-p process) (delete-process process)))))

(defun vc-git--ops-then (fail then)
  "A git callback of (OUT ERROR) for a step of an operation: ERROR goes to
FAIL, OUT to THEN; what THEN signals goes to FAIL too, never to the
process's sentinel."
  (lambda (out error)
    (if error (funcall fail error)
      (condition-case err (funcall then out)
        (error (funcall fail (error-message-string err)))))))

(defun vc-git--ops-text (out)
  "OUT's text, a git output buffer's, its last newline dropped."
  (string-remove-suffix "\n" (with-current-buffer out (buffer-string))))

(defun vc-git-ops-parse-branches (text)
  "TEXT, `git for-each-ref' lines of REF NUL UPSTREAM NUL WORKTREE NUL
HEAD NUL AHEAD-BEHIND, as (:name :remote :upstream :worktree :current
:ahead) plists: :remote non-nil for a remote-tracking branch, :ahead the
commits it has that HEAD lacks.  A remote's HEAD is left out."
  (delq nil
        (mapcar (lambda (line)
                  (pcase-let ((`(,ref ,upstream ,worktree ,head ,counts) (split-string line "\0")))
                    (let ((remote (string-prefix-p "refs/remotes/" ref)))
                      (unless (and remote (string-suffix-p "/HEAD" ref))
                        (list :name (if remote (substring ref 13) (string-remove-prefix "refs/heads/" ref))
                              :remote remote
                              :upstream (and (not (string-empty-p (or upstream ""))) upstream)
                              :worktree (and (not (string-empty-p (or worktree ""))) worktree)
                              :current (equal head "*")
                              :ahead (and counts (string-to-number counts)))))))
                (split-string text "\n" t))))

(defun vc-git-ops-branches (root callback)
  "Start listing ROOT's branches and remotes; return a stopper.
CALLBACK gets (:branches BRANCHES :remotes NAMES) and nil, or nil and an
error; BRANCHES as `vc-git-ops-parse-branches' reads them, none before
the first commit."
  (let* ((join (vc-git--change-join 2 (lambda (results error)
                                        (funcall callback (and results (list :branches (car results) :remotes (cadr results)))
                                                 error))))
         (stops (list (vc-git--async root '("for-each-ref" "--format=%(refname)%00%(upstream:short)%00%(worktreepath)%00%(HEAD)%00%(ahead-behind:HEAD)"
                                            "refs/heads" "refs/remotes")
                                     (lambda (out _error)
                                       (funcall join 0 (and out (with-current-buffer out
                                                                  (vc-git-ops-parse-branches (buffer-string))))
                                                nil)))
                      (vc-git--async root '("remote")
                                     (vc-git--change-output (lambda (v e) (funcall join 1 v e))
                                                            (lambda (text) (split-string text "\n" t)))))))
    (lambda () (mapc #'funcall stops))))

(defun vc-git-ops-tags (root callback)
  "Start listing ROOT's tags, newest first; CALLBACK gets them and nil, or
nil and an error.  Return a stopper."
  (vc-git--async root '("for-each-ref" "--sort=-creatordate" "--format=%(refname:short)" "refs/tags")
                 (vc-git--change-output callback (lambda (text) (split-string text "\n" t)))))

(defun vc-git-ops-checkout (root revision callback)
  "Start checking out REVISION in ROOT; return a stopper.  A remote branch
no local branch is named as makes a local one tracking it; a commit or a
tag detaches HEAD.  CALLBACK gets nil or git's error."
  (let ((stop nil))
    (setq stop (vc-git--async
                root (list "for-each-ref" "--format=%(refname)" (concat "refs/heads/" revision)
                           (concat "refs/remotes/" revision))
                (vc-git--ops-then
                 callback
                 (lambda (out)
                   (let ((refs (split-string (vc-git--ops-text out) "\n" t)))
                     (setq stop (vc-git--ops-run
                                 root (if (and refs (not (member (concat "refs/heads/" revision) refs)))
                                          (list "checkout" "--track" revision)
                                        (list "checkout" revision "--"))
                                 callback)))))))
    (lambda () (funcall stop))))

(cl-defun vc-git-ops-branch-create (root name start callback &key checkout)
  "Start making branch NAME at START (nil: HEAD) in ROOT, checked out with
CHECKOUT; return a stopper.  CALLBACK gets nil or git's error."
  (vc-git--ops-run root (append (if checkout (list "checkout" "-b" name) (list "branch" name)) (and start (list start)))
                   callback))

(defun vc-git-ops-branch-rename (root old new callback)
  "Start renaming branch OLD to NEW in ROOT; CALLBACK gets nil or git's
error.  Return a stopper."
  (vc-git--ops-run root (list "branch" "-m" old new) callback))

(cl-defun vc-git-ops-branch-delete (root name callback &key force expect)
  "Start deleting branch NAME in ROOT, even unmerged with FORCE; with
EXPECT, a commit's id, only while NAME is at it, merged or not.
CALLBACK gets nil or git's error.  Return a stopper."
  (if (not expect)
      (vc-git--ops-run root (list "branch" (if force "-D" "-d") name) callback)
    (let ((stop nil))
      (setq stop (vc-git--ops-run
                  root (list "update-ref" "-m" "drop" "-d" (concat "refs/heads/" name) expect)
                  (lambda (error)
                    (if error (funcall callback error)
                      ;; Its upstream and the like go with it, as `branch -D' does.
                      (setq stop (vc-git--async root (list "config" "--remove-section" (concat "branch." name))
                                                (lambda (_out _error) (funcall callback nil))))))))
      (lambda () (funcall stop)))))

(defun vc-git-ops-branch-set-upstream (root branch upstream callback)
  "Start making UPSTREAM the upstream of BRANCH in ROOT; CALLBACK gets nil
or git's error.  Return a stopper."
  (vc-git--ops-run root (list "branch" (concat "--set-upstream-to=" upstream) branch) callback))

(defun vc-git-ops-worktrees (root callback)
  "Start listing the worktrees of ROOT's repository, the main one first,
as `vc-git-review-parse-worktrees' reads them; CALLBACK gets them and
nil, or nil and an error.  Return a stopper."
  (vc-git--async root '("worktree" "list" "--porcelain" "-z")
                 (vc-git--change-output callback #'vc-git-review-parse-worktrees)))

(cl-defun vc-git-ops-worktree-add (root path branch callback &key new start)
  "Start adding a worktree at PATH in ROOT's repository with BRANCH checked
out; with NEW, BRANCH is made there, at START (nil: HEAD).  CALLBACK gets
nil or git's error.  Return a stopper."
  (vc-git--ops-run root (append '("worktree" "add")
                                (if new (append (list "-b" branch path) (and start (list start)))
                                  (list path branch)))
                   callback))

(cl-defun vc-git-ops-worktree-remove (root path callback &key force)
  "Start removing the worktree at PATH of ROOT's repository, even with
changes with FORCE; CALLBACK gets nil or git's error.  Return a stopper."
  (vc-git--ops-run root (append '("worktree" "remove") (and force '("--force")) (list path)) callback))

(cl-defun vc-git-ops-merge (root revision callback &key no-ff squash)
  "Start merging REVISION into ROOT's HEAD, fast-forward when it can be
unless NO-FF; with SQUASH its changes are staged, not committed.
CALLBACK gets nil or git's output: conflicts too.  Return a stopper."
  (vc-git--ops-run root (append '("merge" "--no-edit") (and no-ff '("--no-ff")) (and squash '("--squash"))
                                (list revision))
                   callback))

(defun vc-git--ops-land-why-not (trunk old fork base)
  "Why TRUNK, found at OLD, cannot move up to a commit leaving it at
FORK, the work's view having compared from BASE; nil when it can."
  (cond ((and base (not (equal fork base))) "the trunk changed; reopen the view")
        ((not (equal fork old)) (format "%s has commits the work lacks: not a fast-forward" trunk))))

(cl-defun vc-git-ops-land (root revision trunk callback &key base)
  "Start moving TRUNK, a local branch named by its full ref, up to
REVISION, a commit's id, in ROOT's repository, only when that is a
fast-forward from the commit TRUNK is found at, and with BASE, only
while REVISION leaves TRUNK at BASE (`vc-git--ops-land-why-not'); then
from that commit only (`vc-git--ops-land-at').  CALLBACK gets nil or
why not.  Return a stopper."
  (let* ((stop nil)
         (check (lambda (old)
                  (setq stop (vc-git--async
                              root (list "merge-base" old revision)
                              (vc-git--ops-then
                               callback
                               (lambda (out)
                                 (if-let* ((why (vc-git--ops-land-why-not trunk old (string-trim (vc-git--ops-text out)) base)))
                                     (funcall callback why)
                                   (setq stop (vc-git--ops-land-at root revision trunk old callback))))))))))
    (setq stop (vc-git-change-resolve
                root (list (concat "refs/heads/" trunk))
                (vc-git--ops-then
                 callback
                 (lambda (ids)
                   (cond ((not revision) (funcall callback "No commit to land"))
                         ((not (car ids)) (funcall callback (format "No branch %s" trunk)))
                         (t (funcall check (car ids))))))))
    (lambda () (funcall stop))))

(defun vc-git--ops-land-at (root revision trunk old callback)
  "Move TRUNK, found at OLD, to REVISION in ROOT's repository: where a
worktree has it out, as a fast-forward merge there once TRUNK is seen
still at OLD; else its ref, from OLD only.  CALLBACK gets nil or why
not.  Return a stopper."
  (let ((stop nil) (ref (concat "refs/heads/" trunk)))
    (setq stop (vc-git-ops-worktrees
                root (vc-git--ops-then
                      callback
                      (lambda (worktrees)
                        (if-let* ((there (seq-find (lambda (w) (equal (plist-get w :branch) trunk)) worktrees)))
                            (setq stop (vc-git-change-resolve
                                        root (list ref)
                                        (vc-git--ops-then
                                         callback
                                         (lambda (ids)
                                           (if (equal (car ids) old)
                                               (setq stop (vc-git--ops-run (plist-get there :path)
                                                                           (list "merge" "--ff-only" revision) callback))
                                             (funcall callback (format "%s moved since; try again" trunk)))))))
                          (setq stop (vc-git--ops-run root (list "update-ref" "-m" (concat "land " revision) ref revision old)
                                                      callback)))))))
    (lambda () (funcall stop))))

(cl-defun vc-git-ops-rebase (root onto callback &key autosquash)
  "Start rebasing ROOT's HEAD onto ONTO, nil for its upstream; with
AUTOSQUASH, fixup and squash commits fold into theirs.  CALLBACK gets
nil or git's output: conflicts too.  Return a stopper."
  (vc-git--ops-run root (append '("rebase") (and autosquash '("--interactive" "--autosquash")) (and onto (list onto)))
                   callback))

(defun vc-git--ops-revisions (revision base)
  "REVISION, or the commits after BASE up to it."
  (if base (concat base ".." revision) revision))

(cl-defun vc-git-ops-cherry-pick (root revision callback &key base)
  "Start applying REVISION, or with BASE the commits after it up to
REVISION, onto ROOT's HEAD.  CALLBACK gets nil or git's output:
conflicts too.  Return a stopper."
  (vc-git--ops-run root (list "cherry-pick" (vc-git--ops-revisions revision base)) callback))

(cl-defun vc-git-ops-revert (root revision callback &key base)
  "Start committing the reverse of REVISION, or with BASE of each commit
after it up to REVISION, on ROOT's HEAD.  CALLBACK gets nil or git's
output: conflicts too.  Return a stopper."
  (vc-git--ops-run root (list "revert" "--no-edit" (vc-git--ops-revisions revision base)) callback))

(defun vc-git-ops-operation (root)
  "The operation in progress in ROOT (`vc-git-status-operation'), from
files, no process."
  (vc-git-status-operation (vc-git--status-git-dir root)))

(defun vc-git-ops-sequence (root operation action callback)
  "Start ACTION, `continue', `skip' or `abort', on OPERATION in progress
in ROOT (`vc-git-ops-operation').  CALLBACK gets nil or git's output.
Return a stopper."
  (let ((command (pcase operation
                   ('merge (and (not (eq action 'skip)) "merge"))
                   ((or 'rebase 'am 'cherry-pick 'revert) (symbol-name operation)))))
    (if command
        (vc-git--ops-run root (list command (concat "--" (symbol-name action))) callback)
      (funcall callback (format "Cannot %s a %s" action (or operation "repository without an operation")))
      #'ignore)))

(defun vc-git-ops-reset (root revision mode callback)
  "Start moving ROOT's HEAD to REVISION, MODE `soft' (the index and files
kept), `mixed' (the files kept) or `hard'.  CALLBACK gets nil or git's
error.  Return a stopper."
  (vc-git--ops-run root (list "reset" (concat "--" (symbol-name mode)) revision "--") callback))

(cl-defun vc-git-ops-stash-push (root message callback &key untracked staged keep-index)
  "Start stashing ROOT's changes with MESSAGE (nil: git's); UNTRACKED
takes the untracked files too, STAGED only the staged changes, KEEP-INDEX
leaves the staged ones in place.  CALLBACK gets nil or git's error.
Return a stopper."
  (vc-git--ops-run root (append '("stash" "push") (and message (list "-m" message)) (and untracked '("-u"))
                                (and staged '("--staged")) (and keep-index '("--keep-index")))
                   callback))

(defun vc-git-ops-occupied (tracked others exists)
  "The paths of TRACKED, a commit's files, that OTHERS, the untracked files
and directories (ending in a slash) of a worktree, are in the way of: a
file of the same path, or one in an untracked directory that EXISTS, a
predicate of a path, finds."
  (let ((files (make-hash-table :test #'equal)) (dirs nil))
    (dolist (other others) (if (string-suffix-p "/" other) (push other dirs) (puthash other t files)))
    (seq-filter (lambda (path)
                  (or (gethash path files)
                      (and (seq-some (lambda (dir) (string-prefix-p dir path)) dirs) (funcall exists path))))
                tracked)))

(defun vc-git-ops-overwritten (root revision callback)
  "Start listing REVISION's files that untracked files of ROOT, ignored
ones too, are in the way of: those moving the files to it overwrites.
CALLBACK gets them and nil, or nil and an error.  Return a stopper.  An
untracked directory is one entry, never walked: a build output's is cheap."
  (let* ((join (vc-git--change-join 2 (lambda (lists error)
                                        (funcall callback
                                                 (and lists (vc-git-ops-occupied
                                                             (car lists) (cadr lists)
                                                             (lambda (path) (file-exists-p (expand-file-name path root)))))
                                                 error))))
         (paths (lambda (index) (vc-git--change-output (lambda (v e) (funcall join index v e))
                                                       (lambda (text) (split-string text "\0" t)))))
         (stops (list (vc-git--async root (list "ls-tree" "-r" "-z" "--name-only" revision) (funcall paths 0))
                      (vc-git--async root '("ls-files" "-z" "--others" "--directory") (funcall paths 1)))))
    (lambda () (mapc #'funcall stops))))

(defun vc-git-ops-stash (root action name callback)
  "Start ACTION, `pop', `apply' or `drop', on stash NAME in ROOT.
CALLBACK gets nil or git's output: conflicts too.  Return a stopper."
  (vc-git--ops-run root (list "stash" (symbol-name action) name) callback))

(defun vc-git-ops-stashes (root callback)
  "Start listing ROOT's stashes, newest first, as (:name :id :subject)
plists; CALLBACK gets them and nil, or nil and an error.  Return a stopper."
  (vc-git--async root '("stash" "list" "--format=%gd%x1f%H%x1f%s")
                 (vc-git--change-output callback #'vc-git-status-parse-stashes)))

(cl-defun vc-git-ops-fetch (root remote callback &key all prune)
  "Start fetching REMOTE (nil: the current branch's, else origin) into
ROOT's repository, or every remote with ALL; PRUNE drops the remote
branches gone there.  CALLBACK gets nil or git's output.  Return a stopper."
  (vc-git--ops-run root (append '("fetch") (and prune '("--prune")) (if all '("--all") (and remote (list remote))))
                   callback))

(defun vc-git-ops-pull (root callback)
  "Start pulling ROOT's upstream into its branch, rebasing or merging as
configured.  CALLBACK gets nil or git's output.  Return a stopper."
  (vc-git--ops-run root '("pull") callback))

(cl-defun vc-git-ops-push (root branch callback &key remote force)
  "Start pushing BRANCH of ROOT to its upstream; or with REMOTE, to
REMOTE's branch of the same name, made its upstream.  The remote and its
branch are named outright, whatever push settings say; FORCE replaces
the upstream only as last fetched.  CALLBACK gets nil or git's output.
Return a stopper."
  (let ((stop nil) (local (concat "refs/heads/" branch)))
    (setq stop (if remote
                   (vc-git--ops-run root (list "push" "--set-upstream" remote (concat local ":" local)) callback)
                 (vc-git--async
                  root (list "for-each-ref" "--format=%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)" local)
                  (vc-git--ops-then
                   callback
                   (lambda (out)
                     (pcase-let ((`(,to ,ref ,tracking) (split-string (vc-git--ops-text out) "\0")))
                       (cond ((or (member to '(nil "" ".")) (member ref '(nil "")))
                              (funcall callback (format "%s has no remote upstream to push to" branch)))
                             (force (setq stop (vc-git--ops-push-lease root local to ref tracking callback)))
                             (t (setq stop (vc-git--ops-run root (list "push" to (concat local ":" ref)) callback))))))))))
    (lambda () (funcall stop))))

(defun vc-git--ops-push-lease (root local remote ref tracking callback)
  "Push LOCAL over REMOTE's REF only if that is as TRACKING, its
remote-tracking branch, last saw it; CALLBACK gets nil or git's output.
Return a stopper."
  (let ((stop nil))
    (setq stop (vc-git-change-resolve
                root (list tracking)
                (vc-git--ops-then
                 callback
                 (lambda (ids)
                   (if-let* ((seen (car ids)))
                       (setq stop (vc-git--ops-run root (list "push" (format "--force-with-lease=%s:%s" ref seen)
                                                              remote (concat local ":" ref))
                                                   callback))
                     (funcall callback (format "%s was never fetched: nothing to lease" tracking)))))))
    (lambda () (funcall stop))))

(defun vc-git-ops-push-tags (root remote callback)
  "Start pushing ROOT's tags to REMOTE; CALLBACK gets nil or git's output.
Return a stopper."
  (vc-git--ops-run root (list "push" remote "--tags") callback))

(cl-defun vc-git-ops-tag-create (root name revision callback &key message)
  "Start tagging REVISION NAME in ROOT, annotated with MESSAGE when given.
CALLBACK gets nil or git's error.  Return a stopper."
  (vc-git--ops-run root (append '("tag") (and message (list "--annotate" "--message" message)) (list name revision))
                   callback))

(defun vc-git-ops-tag-delete (root name callback)
  "Start deleting tag NAME in ROOT; CALLBACK gets nil or git's error.
Return a stopper."
  (vc-git--ops-run root (list "tag" "--delete" name) callback))

;;; Blame

;; The backend of vc-blame.el.  One `git blame --incremental' streams an
;; entry per stretch of lines one commit gave, in the order git finds
;; them, not the lines' order; an entry is read once it came whole
;; (`vc-git-blame-parse').  A commit's author, time and summary come with
;; its first entry only: the commits seen are kept across the stream.

(defun vc-git--blame-path (text)
  "TEXT, a path as git blame writes it, unquoted."
  (if (string-prefix-p "\"" text) (car (read-from-string text)) text))

(defun vc-git--blame-entry (lines commits)
  "LINES, one whole --incremental entry, as a chunk plist (see
`vc-git-blame-parse'); COMMITS, a table of ids to (:author :time
:summary), learns the commit's first entry and gives later ones theirs."
  (pcase-let* ((`(,id ,orig ,line ,count) (split-string (car lines) " "))
               (info (gethash id commits)) (previous nil) (file nil))
    (dolist (field (cdr lines))
      (let* ((cut (string-search " " field))
             (key (if cut (substring field 0 cut) field))
             (value (if cut (substring field (1+ cut)) "")))
        (pcase key
          ("author" (setq info (plist-put info :author value)))
          ("author-time" (setq info (plist-put info :time (string-to-number value))))
          ("summary" (setq info (plist-put info :summary value)))
          ("previous" (let ((space (string-search " " value)))
                        (setq previous (cons (substring value 0 space) (vc-git--blame-path (substring value (1+ space)))))))
          ("filename" (setq file (vc-git--blame-path value))))))
    (puthash id info commits)
    (let ((committed (vc-git--change-oid id)))
      (list :id committed :line (string-to-number line) :count (string-to-number count)
            :orig-line (string-to-number orig) :file file
            :previous (car previous) :previous-file (cdr previous)
            :author (and committed (plist-get info :author)) :time (and committed (plist-get info :time))
            :summary (and committed (plist-get info :summary))))))

(defun vc-git-blame-parse (text commits)
  "TEXT, `git blame --incremental' output, as (CHUNKS . REST): a chunk
plist per whole entry in it, in order, and the text after the last one,
an entry still coming.  A chunk is (:id :line :count :orig-line :file
:previous :previous-file :author :time :summary): COUNT lines from LINE
\(from 1) came from commit ID (nil: not committed yet), as lines from
ORIG-LINE of FILE there; PREVIOUS is the commit before ID and
PREVIOUS-FILE the file's path in it, nil where the file begins.
COMMITS, a hash table of ids, is what earlier output said of them."
  (let ((lines (split-string text "\n")) (chunks nil) (entry nil))
    ;; The last of LINES is the text after the last newline: a line still coming.
    (while (cdr lines)
      (let ((line (pop lines)))
        (push line entry)
        (when (string-prefix-p "filename " line)
          (push (vc-git--blame-entry (nreverse entry) commits) chunks)
          (setq entry nil))))
    (cons (nreverse chunks) (mapconcat #'identity (nreverse (cons (car lines) entry)) "\n"))))

(cl-defun vc-git-blame (root file chunks done &key revision contents)
  "Start blaming FILE of ROOT, relative to it; return a stopper.
CHUNKS gets lists of chunks (`vc-git-blame-parse') as git finds them;
DONE gets nil once all came, or git's error.  FILE is as it is on disk,
at REVISION when given; or CONTENTS, a buffer, is its text (lines not
committed yet have no id)."
  (let ((rest "") (commits (make-hash-table :test #'equal)))
    (vc-git--async root (append '("blame" "--incremental") (and contents '("--contents" "-"))
                                (and revision (list revision)) (list "--" file))
                   (lambda (_out error) (funcall done error))
                   :input contents
                   :filter (lambda (_process text)
                             (pcase-let ((`(,found . ,left) (vc-git-blame-parse (concat rest text) commits)))
                               (setq rest left)
                               (when found (funcall chunks found)))))))

;;; Reflog

;; The backend of vc-reflog.el: one `git log --walk-reflogs' read whole.

(defun vc-git-reflog-parse (text)
  "TEXT, `git log --walk-reflogs --date=unix' lines of ID NUL SELECTOR NUL
SUBJECT, as (:id :index :time :action :message) plists, newest first:
INDEX the entry's place, 0 the newest; TIME when it was made; ACTION
what made it (\"commit\", \"checkout\", \"reset\"...), MESSAGE the rest."
  (let ((index -1))
    (mapcar (lambda (line)
              (pcase-let* ((`(,id ,selector . ,subject) (split-string line "\0"))
                           (subject (string-join subject "\0"))
                           (cut (string-search ": " subject)))
                (list :id id :index (cl-incf index)
                      :time (and (string-match "@{\\([0-9]+\\)}\\'" selector)
                                 (string-to-number (match-string 1 selector)))
                      :action (if cut (substring subject 0 cut) "")
                      :message (if cut (substring subject (+ cut 2)) subject))))
            (split-string text "\n" t))))

(defun vc-git-reflog (root ref callback)
  "Start reading REF's reflog in ROOT (\"HEAD\", a branch); return a
stopper.  CALLBACK gets its entries (`vc-git-reflog-parse') and nil, or
nil and an error."
  (vc-git--async root (list "log" "--walk-reflogs" "--date=unix" "--no-show-signature"
                            "--format=%H%x00%gd%x00%gs" "--end-of-options" ref "--")
                 (vc-git--change-output callback #'vc-git-reflog-parse)))

;;; Bisect

;; The backend of vc-ops-bisect.el.  A bisect's state is read from the
;; log git keeps of it (BISECT_LOG), no process; its steps run as the
;; operations do, their output kept: it says what is left to test, or
;; which commit is the first bad one.

(defun vc-git-bisect-parse (text)
  "TEXT, a BISECT_LOG, as a plist: :good and :skip, the commits marked
so, oldest first; :bad, the commit last marked bad; :first-bad, the
first bad commit once found.  Each commit is (ID . SUBJECT).  Commits
marked with the terms new and old count as bad and good."
  (let ((state (list :good nil :bad nil :skip nil :first-bad nil)))
    (dolist (line (split-string text "\n" t))
      (when (string-match "\\`# \\([a-z' ]+\\): \\[\\([0-9a-f]+\\)\\] ?\\(.*\\)\\'" line)
        (let ((commit (cons (match-string 2 line) (match-string 3 line))))
          (pcase (string-replace "'" "" (match-string 1 line))
            ((or "good" "old") (plist-put state :good (append (plist-get state :good) (list commit))))
            ((or "bad" "new") (plist-put state :bad commit))
            ("skip" (plist-put state :skip (append (plist-get state :skip) (list commit))))
            ((or "first bad commit" "first new commit") (plist-put state :first-bad commit))))))
    state))

(defun vc-git-ops-bisect-state (root)
  "The bisect in progress in ROOT as `vc-git-bisect-parse' reads its log,
with :expected, the commit git checked out to test while the first bad
one is not found (HEAD may be another since); nil when none is in
progress, whatever other operation is.  From files, no process."
  (let* ((git-dir (vc-git--status-git-dir root))
         (log (vc-git--review-file (expand-file-name "BISECT_LOG" git-dir))))
    (when log
      (let ((state (vc-git-bisect-parse log)))
        (plist-put state :expected
                   (and (not (plist-get state :first-bad))
                        (vc-git--review-file (expand-file-name "BISECT_EXPECTED_REV" git-dir))))))))

(defun vc-git--bisect-run (root args callback &optional output)
  "Run git ARGS in ROOT as an operation's git runs (`vc-git--ops-run');
return a stopper.  CALLBACK gets git's output, both streams, and nil, or
nil and that output when git failed.  OUTPUT, a function, gets the
output as it comes too."
  (let* ((default-directory (file-name-as-directory root))
         (process-environment (append vc-git--ops-environment process-environment))
         (out (generate-new-buffer " *vc-git-bisect*" t))
         (process (make-process
                   :name "vc-git-bisect" :buffer out :noquery t :connection-type 'pipe :coding 'utf-8-unix
                   :command (append (list vc-git-program "--no-pager" "-c" "core.quotepath=false") args)
                   :filter (lambda (_process text)
                             (when (buffer-live-p out) (with-current-buffer out (goto-char (point-max)) (insert text)))
                             (when output (funcall output text)))
                   :sentinel (lambda (process _)
                               (unless (process-live-p process)
                                 (let ((text (string-trim (with-current-buffer out (buffer-string)))))
                                   (let ((kill-buffer-query-functions nil)) (kill-buffer out))
                                   (if (and (eq (process-status process) 'exit) (zerop (process-exit-status process)))
                                       (funcall callback text nil)
                                     (funcall callback nil (if (string-empty-p text)
                                                               (format "git ended: %s %s" (process-status process)
                                                                       (process-exit-status process))
                                                             text)))))))))
    (process-send-eof process)
    (lambda () (when (process-live-p process) (delete-process process)))))

(defun vc-git-ops-bisect (root action args callback)
  "Start ACTION of a bisect in ROOT: `start' with ARGS (BAD GOOD...),
`good', `bad' or `skip' with ARGS (ID), the commit marked (nil: the one
checked out), or `reset', back to where it started.  CALLBACK gets
git's output and nil, or nil and git's output when it failed.  Return a
stopper."
  (vc-git--bisect-run root (append (list "bisect" (symbol-name action)) args) callback))

(defun vc-git-ops-bisect-run (root command output callback)
  "Start bisecting ROOT's commits with shell COMMAND, run at each: exit
status 0 good, 125 skip, other bad.  OUTPUT gets the output as it comes;
CALLBACK nil, or the output when it failed.  Return a stopper."
  (vc-git--bisect-run root (list "bisect" "run" shell-file-name shell-command-switch command)
                      (lambda (_text error) (funcall callback error))
                      output))

;;; Review marks and interactive rebase

;; Where vc-change-marks.el keeps a repository's reviewed marks, and the
;; backend of vc-rebase.el: the commits an interactive rebase rewrites,
;; and the rebase itself, its plan written by us, never by an editor.

(defun vc-git--common-dir (root)
  "The git directory ROOT's worktrees share: its own (`vc-git--status-git-dir'),
or the one its commondir file names.  Read from files, no process."
  (let* ((own (vc-git--status-git-dir root))
         (common (vc-git--review-file (expand-file-name "commondir" own))))
    (file-name-as-directory (if common (expand-file-name common own) own))))

(defun vc-git-change-state-file (root)
  "The file ROOT's repository keeps its change views' reviewed marks in:
romacs/reviewed under the git directory its worktrees share."
  (expand-file-name "romacs/reviewed" (vc-git--common-dir root)))

(defun vc-git-rebase-parse-commits (text)
  "TEXT, `git log -z' of each commit's id NUL parents NUL message, as
\(:id :subject :message :merge) plists in its order, :merge non-nil for a
commit of more than one parent."
  (let ((fields (split-string text "\0")) (commits nil))
    (while (cddr fields)
      (let ((message (string-trim-right (nth 2 fields))))
        (push (list :id (car fields) :subject (car (split-string message "\n")) :message message
                    :merge (and (cdr (split-string (cadr fields) " " t)) t))
              commits))
      (setq fields (nthcdr 3 fields)))
    (nreverse commits)))

(defun vc-git--rebase-list (root ends callback)
  "List the commits between ENDS, (:head :base ...), in ROOT for CALLBACK,
as `vc-git-rebase-commits' gives them, refused when one is a merge.
Return a stopper."
  (let ((base (plist-get ends :base)) (head (plist-get ends :head)))
    (vc-git--async root (list "log" "-z" "--reverse" "--topo-order" "--format=%H%x00%P%x00%B"
                              (concat base ".." head) "--")
                   (vc-git--ops-then
                    (lambda (error) (funcall callback nil error))
                    (lambda (out)
                      (let ((commits (vc-git-rebase-parse-commits (with-current-buffer out (buffer-string)))))
                        (if (seq-some (lambda (c) (plist-get c :merge)) commits)
                            (funcall callback nil (format "The commits after %s contain merges; not supported yet"
                                                          (substring base 0 7)))
                          (funcall callback (append ends (list :commits commits)) nil))))))))

(defun vc-git-rebase-parse-ends (text)
  "TEXT, `git rev-parse BASE TARGET HEAD --symbolic-full-name HEAD'
lines, as (:head ID :branch NAME :base ID :target ID), NAME nil for a
detached HEAD."
  (pcase-let ((`(,base ,target ,head ,ref) (split-string text "\n" t)))
    (list :head head :branch (and (string-prefix-p "refs/heads/" ref) (substring ref 11))
          :base base :target target)))

(cl-defun vc-git-rebase-commits (root base callback &key target)
  "Start listing the commits after BASE up to ROOT's HEAD, oldest first,
as an interactive rebase rewrites them; refused unless BASE is in HEAD's
history, while one of them is a merge, and with TARGET, unless it is
HEAD.  CALLBACK gets (:head ID :branch NAME :base ID :commits COMMITS)
and nil, BASE named by its id, NAME HEAD's branch or nil, COMMITS as
`vc-git-rebase-parse-commits' reads them; or nil and an error.  Return a
stopper."
  (let* ((stop nil)
         (fail (lambda (error) (funcall callback nil error))))
    (setq stop (vc-git--async
                root (list "rev-parse" (concat base "^{commit}") (concat (or target "HEAD") "^{commit}")
                           "HEAD" "--symbolic-full-name" "HEAD")
                (vc-git--ops-then
                 fail
                 (lambda (out)
                   (let ((ends (vc-git-rebase-parse-ends (vc-git--ops-text out))))
                     (if (and target (not (equal (plist-get ends :target) (plist-get ends :head))))
                         (funcall fail (format "%s is not HEAD: only HEAD's commits are rewritten here" target))
                       (setq stop (vc-git--async
                                   root (list "merge-base" "--is-ancestor" (plist-get ends :base) (plist-get ends :head))
                                   (lambda (_out error)
                                     (if error (funcall fail (format "%s is not in HEAD's history" base))
                                       (setq stop (vc-git--rebase-list root ends callback))))))))))))
    (lambda () (funcall stop))))

(defconst vc-git--rebase-ident-format "--format=%an%n%ae%n%ad%n%B"
  "What tells a commit's rewrite: its author, author date and message.")

(defun vc-git-rebase-todo-text (todo files)
  "TODO, an interactive rebase's plan, as the text git reads: each item
\(pick ID), (edit ID), (fixup ID), (drop ID), or (message TEXT ID), the
commit before it given TEXT as its message, read from the next of FILES,
each (MESSAGE . EXPECTED), by a commit the plan runs.  It runs only while
HEAD is ID's rewrite, its author, date and message as EXPECTED holds
them; else it says so and leaves HEAD alone."
  (let ((git (shell-quote-argument vc-git-program)))
    (mapconcat (lambda (item)
                 (pcase item
                   (`(message ,_ ,id)
                    (pcase-let ((`(,message . ,expected) (pop files)))
                      (format (concat "exec if [ \"$(%s log -1 --date=raw %s HEAD)\" = \"$(cat %s)\" ]; "
                                      "then %s commit --amend --only --allow-empty --quiet --file=%s; "
                                      "else echo %s; fi\n")
                              git (shell-quote-argument vc-git--rebase-ident-format) (shell-quote-argument expected)
                              git (shell-quote-argument message)
                              (shell-quote-argument (format "New message of %s left out: HEAD is not its commit"
                                                            (substring id 0 (min 7 (length id))))))))
                   (`(,action ,id) (format "%s %s\n" action id))))
               todo "")))

(defun vc-git--rebase-expected (root ids callback)
  "Read what tells each of IDS' rewrites in ROOT (`vc-git--rebase-ident-format',
dates raw); CALLBACK gets an alist of ID to that text, or nil and an error.
Return a stopper."
  (if (null ids) (progn (funcall callback nil nil) #'ignore)
    (vc-git--async root (append (list "log" "--no-walk=unsorted" "-z" "--date=raw"
                                      (concat "--format=%H%x00" (substring vc-git--rebase-ident-format 9)))
                                ids (list "--"))
                   (vc-git--change-output
                    callback (lambda (text)
                               (let ((fields (split-string text "\0")) (pairs nil))
                                 (while (cdr fields)
                                   (push (cons (car fields) (cadr fields)) pairs)
                                   (setq fields (cddr fields)))
                                 pairs))))))

(defun vc-git--rebase-files (root todo expected)
  "Write TODO's messages and EXPECTED's text of their commits (an alist
of id to it), and the plan, to files under ROOT's own git directory, the
last ones gone first; return the plan's file."
  (let ((dir (file-name-as-directory (expand-file-name "romacs/rebase" (vc-git--status-git-dir root))))
        (coding-system-for-write 'utf-8-unix)
        (files nil))
    (when (file-directory-p dir)
      (dolist (file (directory-files dir t "\\`[^.]")) (delete-file file)))
    (make-directory dir t)
    (cl-loop for item in todo for n from 0
             when (eq (car item) 'message)
             do (let ((message (expand-file-name (format "message-%d" n) dir))
                      (expect (expand-file-name (format "expect-%d" n) dir)))
                  (write-region (nth 1 item) nil message nil 'silent)
                  (write-region (or (cdr (assoc (nth 2 item) expected)) "") nil expect nil 'silent)
                  (push (cons message expect) files)))
    (let ((plan (expand-file-name "todo" dir)))
      (write-region (vc-git-rebase-todo-text todo (nreverse files)) nil plan nil 'silent)
      plan)))

(defun vc-git--rebase-run (root base todo expected callback)
  "Rewrite ROOT's commits after BASE as TODO plans, EXPECTED telling the
rewrites the messages go to; CALLBACK gets nil or git's output.  Return
a stopper."
  (let ((plan (vc-git--rebase-files root todo expected)))
    (vc-git--ops-run root (list "-c" "rebase.missingCommitsCheck=error"
                                "rebase" "--interactive" "--no-autosquash" "--no-update-refs" base)
                     callback
                     (list (concat "GIT_SEQUENCE_EDITOR=cp " (shell-quote-argument plan))))))

(defun vc-git-ops-rebase-interactive (root base head branch todo callback)
  "Start rewriting the commits after BASE, an id, up to HEAD in ROOT as
TODO plans them (`vc-git-rebase-todo-text'), refused unless HEAD is
still HEAD on BRANCH (nil: detached) and nothing is in progress there.
The plan is copied over git's own, never edited; each new message is the
one TODO holds, given only to its commit's rewrite.  CALLBACK gets nil,
git stopped at an edit too, or git's output: conflicts too.  Return a
stopper."
  (let ((stop nil))
    (setq stop (vc-git--commit-head-check
                root head branch
                (lambda (error)
                  (cond (error (funcall callback (concat error "; plan again")))
                        ((vc-git-ops-operation root)
                         (funcall callback (format "A %s is in progress here" (vc-git-ops-operation root))))
                        (t (setq stop (vc-git--rebase-expected
                                       root (mapcar #'caddr (seq-filter (lambda (i) (eq (car i) 'message)) todo))
                                       (lambda (expected error)
                                         (if error (funcall callback error)
                                           (setq stop (condition-case err (vc-git--rebase-run root base todo expected callback)
                                                        (error (funcall callback (error-message-string err)) #'ignore))))))))))))
    (lambda () (funcall stop))))

(provide 'vc-git)

;;; vc-git.el ends here
