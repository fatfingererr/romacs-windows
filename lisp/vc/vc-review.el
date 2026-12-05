;;; vc-review.el --- The work in flight in a repository, for review  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; `vc-review' lists a repository's work in flight (romacs-list.el): its
;; worktrees but the main one, then its branches with commits the trunk
;; lacks and no worktree, each group newest first.  A row says where the
;; work is, its branch, how far it is ahead of and behind the trunk, how
;; old its last commit is and what it says; a worktree's row marks
;; uncommitted changes, and who works there (`vc-review-owner-functions').
;;
;; The backend answers three queries, all asynchronous, each calling back
;; with plain data: `review-trunk ROOT CALLBACK', the trunk's name;
;; `review-work ROOT TRUNK CALLBACK', the worktrees and branches;
;; `review-dirty ROOT WORKTREE CALLBACK', whether a worktree has
;; uncommitted changes, tracked or new files; `review-counts ROOT TRUNK
;; REV CALLBACK', a detached head's commits ahead of and behind the trunk.
;; The last two run only for the worktree rows a window shows, as the list
;; opens, scrolls or refreshes, a few at a time, and their answers are kept
;; until the next refresh: never a poll of every row.
;; A refresh counts a generation; an answer from an older one is dropped.
;;
;; A row's actions open the change view (vc-change.el) of its branch
;; against the trunk, or of a worktree's uncommitted changes, its log, or
;; its directory.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'vc)
(require 'romacs-list)
(require 'romacs-key-hint)

(declare-function vc-change-show "vc-change" (root base target &optional title))
(declare-function romacs-icon "romacs-icons" (name &optional face))
(defvar romacs-icons-mode)
(defvar romacs-icons-surfaces)

(defgroup vc-review nil
  "The work in flight in a repository, for review."
  :group 'vc)

(defcustom vc-review-trunk nil
  "The branch work is reviewed against, or nil to find it: the one the
origin's HEAD names, else main, else master.  A directory may set it in
its .dir-locals.el."
  :type '(choice (const :tag "Find it" nil) string)
  :safe #'stringp)

(defcustom vc-review-probe-limit 8
  "How many worktrees are asked at once whether they have uncommitted changes."
  :type 'natnum)

(defvar vc-review-owner-functions nil
  "Functions naming who works in a worktree, for its row's owner column.
Each is called with the worktree's directory and returns a short string or
nil; the first string wins.  Called once per worktree per refresh.")

(defface vc-review-group '((t :inherit bold))
  "A group's title: Worktrees, Branches.")
(defface vc-review-path '((t :inherit font-lock-function-name-face))
  "A worktree's directory.")
(defface vc-review-branch '((t :inherit font-lock-constant-face))
  "A branch's name.")
(defface vc-review-detached '((t :inherit font-lock-comment-face))
  "A detached worktree's commit.")
(defface vc-review-ahead '((t :inherit success))
  "The commits a branch has that the trunk lacks.")
(defface vc-review-behind '((t :inherit warning))
  "The commits the trunk has that a branch lacks.")
(defface vc-review-age '((t :inherit shadow))
  "How old a branch's last commit is.")
(defface vc-review-dirty '((t :inherit vc-edited-state))
  "The mark of a worktree with uncommitted changes.")
(defface vc-review-untracked '((t :inherit vc-locally-added-state))
  "The mark of a worktree whose only changes are new files.")
(defface vc-review-owner '((t :inherit font-lock-keyword-face))
  "Who works in a worktree.")
(defface vc-review-merged '((t :inherit shadow))
  "A row whose branch the trunk holds whole.")
(defface vc-review-hint '((t :inherit shadow))
  "The hint line and quiet notes.")

;;; Rows: pure

(defun vc-review-age (time now)
  "How long before NOW (seconds) TIME is, compactly: 5m, 3h, 2d, 6w, 4mo, 2y."
  (if (not (numberp time)) ""
    (let ((s (max 0 (- now time))))
      (cond ((< s 60) "now")
            ((< s 3600) (format "%dm" (/ s 60)))
            ((< s 86400) (format "%dh" (/ s 3600)))
            ((< s (* 14 86400)) (format "%dd" (/ s 86400)))
            ((< s (* 60 86400)) (format "%dw" (/ s (* 7 86400))))
            ((< s (* 365 86400)) (format "%dmo" (/ s (* 30 86400))))
            (t (format "%dy" (/ s (* 365 86400))))))))

(defun vc-review--newest-first (entries)
  "ENTRIES sorted by :time, newest first, those without one last."
  (sort (copy-sequence entries)
        (lambda (a b) (> (or (plist-get a :time) -1) (or (plist-get b :time) -1)))))

(defun vc-review--merged-p (entry)
  "Whether ENTRY's branch has no commit the trunk lacks."
  (eql (plist-get entry :ahead) 0))

(defun vc-review--worktree-row (worktree probes)
  "WORKTREE as a row, with what PROBES learnt of it: its uncommitted state
and, detached, its counts."
  (append (list :id (list 'worktree (plist-get worktree :path)) :kind 'worktree
                :target (or (plist-get worktree :branch) (plist-get worktree :head))
                :merged (and (plist-get worktree :branch) (vc-review--merged-p worktree)))
          (gethash (plist-get worktree :path) probes)
          worktree))

(defun vc-review--branch-row (branch)
  "BRANCH as a row."
  (append (list :id (list 'branch (plist-get branch :name)) :kind 'branch
                :target (plist-get branch :name) :merged (vc-review--merged-p branch))
          branch))

(defun vc-review-rows (work trunk show-merged probes)
  "The rows of WORK, what the backend's `review-work' gave, against TRUNK.
A group row, then a row per worktree but the main one; a group row, then
a row per branch other than TRUNK with no worktree, those TRUNK holds
whole only with SHOW-MERGED.  PROBES maps a worktree to what was learnt
of it as it showed (`vc-review--probes').  Nil while there is no WORK."
  (when (and work (not (plist-get work :error)))
    (let* ((worktrees (vc-review--newest-first
                       (seq-remove (lambda (w) (plist-get w :main)) (plist-get work :worktrees))))
           (all (vc-review--newest-first
                 (seq-remove (lambda (b) (or (plist-get b :worktree) (equal (plist-get b :name) trunk)))
                             (plist-get work :branches))))
           (branches (if show-merged all (seq-remove #'vc-review--merged-p all))))
      (append
       (when worktrees
         (cons (list :id '(group worktrees) :kind 'group :title "Worktrees" :count (length worktrees))
               (mapcar (lambda (w) (vc-review--worktree-row w probes)) worktrees)))
       (when all
         (cons (list :id '(group branches) :kind 'group :title "Branches" :count (length branches)
                     :hidden (- (length all) (length branches)))
               (mapcar #'vc-review--branch-row branches)))))))

;;; Lines: pure but for the icons' options

(defun vc-review--icon (role &optional face)
  "ROLE's icon for the vc surface, or nil while icons do not show there."
  (and (bound-and-true-p romacs-icons-mode)
       (memq 'vc (bound-and-true-p romacs-icons-surfaces))
       (fboundp 'romacs-icon)
       (romacs-icon role face)))

(defun vc-review--icon-space (role &optional face)
  "ROLE's icon in FACE and a space, or the empty string without icons."
  (if-let* ((icon (vc-review--icon role face))) (concat icon " ") ""))

(defun vc-review--face (row face)
  "FACE for a cell of ROW, the merged face for a merged ROW."
  (if (plist-get row :merged) 'vc-review-merged face))

(defun vc-review--counts (row)
  "ROW's commits ahead of and behind the trunk, as ↑N ↓M."
  (let ((ahead (plist-get row :ahead)) (behind (plist-get row :behind)))
    (cond ((not (numberp ahead)) "")
          ((and (zerop ahead) (zerop behind)) (propertize "≡" 'face (vc-review--face row 'vc-review-age)))
          (t (string-join
              (delq nil (list (and (> ahead 0) (propertize (format "↑%d" ahead) 'face (vc-review--face row 'vc-review-ahead)))
                              (and (> behind 0) (propertize (format "↓%d" behind) 'face (vc-review--face row 'vc-review-behind)))))
              " ")))))

(defun vc-review--dirty-mark (row)
  "ROW's mark of uncommitted changes: one for changed files, another for
new files alone, a question when that could not be told."
  (pcase (plist-get row :dirty)
    ('modified (or (vc-review--icon 'vc-edited 'vc-review-dirty) (propertize "*" 'face 'vc-review-dirty)))
    ('untracked (or (vc-review--icon 'vc-untracked 'vc-review-untracked)
                    (propertize "+" 'face 'vc-review-untracked)))
    ('unknown (propertize "?" 'face 'vc-review-age))
    (_ "")))

(defun vc-review--where (row)
  "ROW's branch, or a detached worktree's short commit."
  (if-let* ((branch (or (plist-get row :branch) (plist-get row :name))))
      (propertize branch 'face (vc-review--face row 'vc-review-branch))
    (propertize (substring (or (plist-get row :head) "") 0 (min 10 (length (or (plist-get row :head) ""))))
                'face 'vc-review-detached)))

(defun vc-review--owner (row)
  "Who works in ROW's worktree, with the agent icon."
  (when-let* ((owner (plist-get row :owner)))
    (concat (vc-review--icon-space 'agent 'vc-review-owner) (propertize owner 'face 'vc-review-owner))))

(defun vc-review--subject (row)
  "ROW's last commit's subject."
  (propertize (or (plist-get row :subject) "") 'face (vc-review--face row 'default)))

(defun vc-review--age-cell (row)
  "How old ROW's last commit is."
  (propertize (vc-review-age (plist-get row :time) (plist-get row :now)) 'face 'vc-review-age))

(defun vc-review--head (row role)
  "The start of ROW's line: its ROLE icon, two columns, or indent alone."
  (concat "  " (romacs-list-cell (vc-review--icon-space role (vc-review--face row nil)) 2)))

(defun vc-review--worktree-line (row width owners)
  "ROW, a worktree's, WIDTH wide; OWNERS, whether there is an owner column."
  (romacs-list-cells
   (append (list (cons #'vc-review--dirty-mark 1)
                 (cons (lambda (r) (propertize (abbreviate-file-name (plist-get r :path))
                                               'face (vc-review--face r 'vc-review-path)))
                       30)
                 (cons #'vc-review--where 22)
                 (cons #'vc-review--counts 10)
                 (cons #'vc-review--age-cell 4))
           (and owners (list (cons #'vc-review--owner 16)))
           (list (cons #'vc-review--subject 'fill)))
   row width (vc-review--head row 'worktree)))

(defun vc-review--branch-line (row width)
  "ROW, a branch's, WIDTH wide."
  (romacs-list-cells
   (list (cons #'vc-review--where 36)
         (cons #'vc-review--counts 10)
         (cons #'vc-review--age-cell 4)
         (cons #'vc-review--subject 'fill))
   row width (vc-review--head row 'branch)))

(defun vc-review--group-line (row width)
  "ROW, a group's title and count, WIDTH wide."
  (romacs-list-cell
   (concat (propertize (plist-get row :title) 'face 'vc-review-group)
           (propertize (format "  %d" (plist-get row :count)) 'face 'vc-review-hint)
           (when (> (or (plist-get row :hidden) 0) 0)
             (propertize (format " · %d merged hidden" (plist-get row :hidden)) 'face 'vc-review-hint)))
   width))

;;; The buffer's state

(defvar-local vc-review--root nil "The repository directory the list is of.")
(defvar-local vc-review--backend nil "The backend answering the list's queries.")
(defvar-local vc-review--trunk nil "The trunk the list compares with, once known.")
(defvar-local vc-review--work nil "What `review-work' gave last, or nil while it is asked.")
(defvar-local vc-review--generation 0 "Which refresh is current: older answers are dropped.")
(defvar-local vc-review--show-merged nil "Whether branches the trunk holds whole show.")
(defvar-local vc-review--probes nil
  "What each worktree shown this refresh was asked, as a plist: :dirty,
`modified', `untracked', `clean', `unknown' or `pending' while asked; a
detached one's :ahead and :behind.  A worktree not in it is not asked yet.")
(defvar-local vc-review--queue nil "Probes waiting to run: (dirty PATH) or (counts PATH REV).")
(defvar-local vc-review--running 0 "Worktree state queries running.")
(defvar-local vc-review--owners-p nil "Whether some worktree has an owner.")
(defvar-local vc-review--timers nil "The pending redraw and probe timers, as (REDRAW . PROBE).")

(defun vc-review--landing (buffer generation function)
  "A callback applying FUNCTION in BUFFER while GENERATION is its current."
  (lambda (&rest args)
    (when (buffer-live-p buffer)
      (with-current-buffer buffer
        (when (eql generation vc-review--generation)
          (apply function args))))))

;;; Drawing

(defun vc-review--line (row width)
  "ROW as a line WIDTH wide."
  (pcase (plist-get row :kind)
    ('group (vc-review--group-line row width))
    ('worktree (vc-review--worktree-line row width vc-review--owners-p))
    ('branch (vc-review--branch-line row width))))

(defun vc-review--draw ()
  "Draw the list from what is known now."
  (let ((now (float-time)))
    (romacs-list-render (current-buffer)
                        (mapcar (lambda (row) (if (eq (plist-get row :kind) 'group) row (append (list :now now) row)))
                                (vc-review-rows vc-review--work vc-review--trunk vc-review--show-merged
                                                vc-review--probes)))))

(defun vc-review--redraw (&optional fresh)
  "Draw the list again; FRESH, ask its data anew first."
  (if fresh (vc-review-refresh) (vc-review--draw)))

(defun vc-review--redraw-soon ()
  "Draw the list once this batch of answers is in."
  (unless (car vc-review--timers)
    (let ((buffer (current-buffer)))
      (setcar vc-review--timers
              (run-at-time 0.05 nil (lambda ()
                                      (when (buffer-live-p buffer)
                                        (with-current-buffer buffer
                                          (setcar vc-review--timers nil)
                                          (vc-review--draw)))))))))

(defun vc-review--empty ()
  "What the list says with no row: it is reading, what failed, or that
nothing is in flight."
  (cond ((plist-get vc-review--work :error)
         (propertize (concat "  " (plist-get vc-review--work :error)) 'face 'error))
        ((null vc-review--work) (propertize "  Reading the work in flight…" 'face 'vc-review-hint))
        (t (propertize (format "  Nothing in flight: every branch is in %s." vc-review--trunk) 'face 'vc-review-hint))))

(defun vc-review--hints (width)
  "The hint line, WIDTH wide, of the list's commands."
  (concat "\n" (romacs-key-hints '((vc-review-show . "changes") (vc-review-show-uncommitted . "uncommitted")
                                   (vc-review-log . "log") (vc-review-dired . "files")
                                   (vc-review-copy-branch . "copy branch")
                                   (vc-review-toggle-merged . "merged") (vc-review-refresh . "refresh"))
                                 'vc-review-hint width)))

(defun vc-review--header ()
  "The header line: the repository and its trunk."
  (concat " " (vc-review--icon-space 'branch)
          (propertize (abbreviate-file-name (or vc-review--root "")) 'face 'vc-review-path)
          (propertize "  against " 'face 'vc-review-hint)
          (propertize (or vc-review--trunk "…") 'face 'vc-review-branch)
          (and vc-review--show-merged (propertize "  · merged shown" 'face 'vc-review-hint))))

(defun vc-review--live-p (_rows)
  "Whether the banner moves: while the work is read or worktrees asked."
  (or (null vc-review--work) (> vc-review--running 0) (and vc-review--queue t)))

;;; Asking

(defun vc-review--owned (work)
  "WORK with each worktree's owner, from `vc-review-owner-functions'."
  (let ((worktrees (mapcar (lambda (w)
                             (if-let* (((not (plist-get w :main)))
                                       (owner (run-hook-with-args-until-success 'vc-review-owner-functions
                                                                                (plist-get w :path))))
                                 (append (list :owner owner) w)
                               w))
                           (plist-get work :worktrees))))
    (setq vc-review--owners-p (and (seq-some (lambda (w) (plist-get w :owner)) worktrees) t))
    (append (list :worktrees worktrees) work)))

(defun vc-review--landed (work)
  "Show WORK, the backend's answer, and ask the shown worktrees' state."
  (setq vc-review--work (if (plist-get work :error) work (vc-review--owned work)))
  (vc-review--draw)
  (vc-review--probe-soon (current-buffer)))

(defun vc-review--with-trunk (generation then)
  "Call THEN with the trunk, found by the backend unless `vc-review-trunk'
names it; GENERATION drops an answer a newer refresh made stale."
  (cond (vc-review-trunk (funcall then (setq vc-review--trunk vc-review-trunk)))
        (vc-review--trunk (funcall then vc-review--trunk))
        (t (vc-call-backend vc-review--backend 'review-trunk vc-review--root
                            (vc-review--landing
                             (current-buffer) generation
                             (lambda (trunk)
                               (if (not trunk)
                                   (vc-review--landed '(:error "No trunk found: set `vc-review-trunk'"))
                                 (funcall then (setq vc-review--trunk trunk)))))))))

(defun vc-review-refresh ()
  "Read the repository's work in flight anew and draw it, the worktrees'
uncommitted state asked again as they show."
  (interactive nil vc-review-mode)
  (let ((generation (cl-incf vc-review--generation))
        (buffer (current-buffer)))
    (setq vc-review--work nil
          vc-review--probes (make-hash-table :test #'equal)
          vc-review--queue nil)
    (vc-review--draw)
    (vc-review--with-trunk
     generation
     (lambda (trunk)
       (vc-call-backend vc-review--backend 'review-work vc-review--root trunk
                        (vc-review--landing buffer generation #'vc-review--landed))))))

;;; The worktrees shown: their uncommitted state

(defun vc-review--shown-worktrees (window)
  "The worktree rows WINDOW shows, from its start over its height, not
asked yet this refresh."
  (save-excursion
    (goto-char (window-start window))
    (let ((rows nil))
      (dotimes (_ (window-body-height window))
        (let ((row (romacs-list-row)))
          (when (and (eq (plist-get row :kind) 'worktree) (not (plist-get row :prunable))
                     (not (gethash (plist-get row :path) vc-review--probes)))
            (cl-pushnew row rows :test #'eq)))
        (forward-line 1))
      (nreverse rows))))

(defun vc-review--learnt (path props)
  "Record PROPS of worktree PATH, over what was known, and draw it soon."
  (puthash path (append props (gethash path vc-review--probes)) vc-review--probes)
  (vc-review--redraw-soon))

(defun vc-review--ask (probe)
  "Run PROBE, (dirty PATH) or (counts PATH REV); record its answer."
  (let* ((buffer (current-buffer)) (generation vc-review--generation) (path (nth 1 probe))
         (then (lambda (props)
                 (when (buffer-live-p buffer)
                   (with-current-buffer buffer
                     (cl-decf vc-review--running)
                     (when (eql generation vc-review--generation) (vc-review--learnt path props))
                     (vc-review--pump))))))
    (cl-incf vc-review--running)
    (pcase probe
      (`(dirty ,_) (vc-call-backend vc-review--backend 'review-dirty vc-review--root path
                                    (lambda (state) (funcall then (list :dirty (or state 'clean))))))
      (`(counts ,_ ,rev) (vc-call-backend vc-review--backend 'review-counts vc-review--root vc-review--trunk rev
                                          then)))))

(defun vc-review--pump ()
  "Run the waiting probes, `vc-review-probe-limit' at once."
  (while (and vc-review--queue (< vc-review--running vc-review-probe-limit))
    (vc-review--ask (pop vc-review--queue))))

(defun vc-review--probes-of (row)
  "The probes ROW, a worktree's, needs: its state, and a detached head's counts."
  (cons (list 'dirty (plist-get row :path))
        (and (not (plist-get row :branch)) (plist-get row :head)
             (list (list 'counts (plist-get row :path) (plist-get row :head))))))

(defun vc-review--probe-shown (buffer)
  "Probe the worktrees BUFFER's windows show, not asked yet."
  (when (buffer-live-p buffer)
    (with-current-buffer buffer
      (setcdr vc-review--timers nil)
      (when (and vc-review--work (not (plist-get vc-review--work :error)))
        (dolist (window (romacs-list-windows buffer))
          (dolist (row (vc-review--shown-worktrees window))
            (puthash (plist-get row :path) (list :dirty 'pending) vc-review--probes)
            (setq vc-review--queue (append vc-review--queue (vc-review--probes-of row)))))
        (vc-review--pump)))))

(defun vc-review--probe-soon (buffer)
  "Ask BUFFER's shown worktrees' state shortly: a scroll's window start is
known only after redisplay."
  (with-current-buffer buffer
    (unless (cdr vc-review--timers)
      (setcdr vc-review--timers (run-at-time 0.05 nil #'vc-review--probe-shown buffer)))))

(defun vc-review--scrolled (window _start)
  "WINDOW scrolled the list: ask the state of the worktrees it shows now."
  (vc-review--probe-soon (window-buffer window)))

;;; Actions

(defun vc-review--row ()
  "The worktree's or branch's row at point, or a `user-error'."
  (let ((row (romacs-list-row)))
    (if (memq (plist-get row :kind) '(worktree branch)) row
      (user-error "No worktree or branch on this line"))))

(defun vc-review--row-root (row)
  "The directory ROW's changes are read in: its worktree, else the repository."
  (or (plist-get row :path) vc-review--root))

(defun vc-review--worktree-of (row)
  "ROW's worktree directory, or a `user-error' for a branch alone."
  (or (plist-get row :path) (user-error "%s has no worktree" (plist-get row :target))))

(defun vc-review-show ()
  "Show the change of the row's branch: from where it left the trunk to its tip."
  (interactive nil vc-review-mode)
  (require 'vc-change nil t)
  (let* ((row (vc-review--row))
         (root (vc-review--row-root row))
         (target (plist-get row :target)))
    (vc-call-backend vc-review--backend 'change-merge-base root vc-review--trunk target
                     (lambda (base) (vc-change-show root base target)))))

(defun vc-review-show-uncommitted ()
  "Show the uncommitted changes of the row's worktree: HEAD to the files."
  (interactive nil vc-review-mode)
  (require 'vc-change nil t)
  (vc-change-show (vc-review--worktree-of (vc-review--row)) "HEAD" :worktree))

(defun vc-review-log-range (backend root base target)
  "Show the log of the commits TARGET has that BASE lacks, in ROOT through
BACKEND.  The one place the list shows a log, to be swapped for the log
graph."
  (let ((default-directory (file-name-as-directory root)))
    (vc-print-log-internal backend (list root) target t base)))

(defun vc-review-log ()
  "Show the log of the row's branch since it left the trunk."
  (interactive nil vc-review-mode)
  (let ((row (vc-review--row)))
    (vc-review-log-range vc-review--backend (vc-review--row-root row) vc-review--trunk (plist-get row :target))))

(defun vc-review-dired ()
  "Visit the row's worktree in Dired."
  (interactive nil vc-review-mode)
  (dired (vc-review--worktree-of (vc-review--row))))

(defun vc-review-copy-branch ()
  "Copy the row's branch name, or a detached worktree's commit, to the kill ring."
  (interactive nil vc-review-mode)
  (let ((target (plist-get (vc-review--row) :target)))
    (kill-new target)
    (message "Copied %s" target)))

(defun vc-review-toggle-merged ()
  "Show or hide the branches the trunk holds whole."
  (interactive nil vc-review-mode)
  (setq vc-review--show-merged (not vc-review--show-merged))
  (vc-review--draw)
  (vc-review--probe-soon (current-buffer)))

;;; The mode

(defvar-keymap vc-review-mode-map
  :doc "Keys of the review list."
  :parent romacs-list-mode-map
  "RET" #'vc-review-show
  "=" #'vc-review-show-uncommitted
  "l" #'vc-review-log
  "d" #'vc-review-dired
  "w" #'vc-review-copy-branch
  "m" #'vc-review-toggle-merged
  "g" #'vc-review-refresh)

(define-derived-mode vc-review-mode romacs-list-mode "Review"
  "A repository's work in flight: its worktrees and unmerged branches.
\\{vc-review-mode-map}"
  :interactive nil
  (setq-local romacs-list-redraw-function #'vc-review--redraw
              romacs-list-line-function #'vc-review--line
              romacs-list-group-kind 'group
              romacs-list-empty-function #'vc-review--empty
              romacs-list-hint-function #'vc-review--hints
              romacs-list-banner t
              romacs-list-live-function #'vc-review--live-p
              vc-review--timers (cons nil nil)
              header-line-format '((:eval (vc-review--header))))
  (add-hook 'window-scroll-functions #'vc-review--scrolled nil t))

(defun vc-review--buffer (root backend)
  "The review list of ROOT, a BACKEND repository, made once."
  (let ((name (format "*vc-review %s*" (abbreviate-file-name (directory-file-name root)))))
    (or (get-buffer name)
        (with-current-buffer (get-buffer-create name)
          (vc-review-mode)
          (setq default-directory (file-name-as-directory root)
                vc-review--root (file-name-as-directory root)
                vc-review--backend backend)
          (hack-dir-local-variables-non-file-buffer)
          (current-buffer)))))

;;;###autoload
(defun vc-review ()
  "List the current repository's work in flight: its worktrees, and its
branches with commits the trunk (`vc-review-trunk') lacks, for review."
  (interactive)
  (let* ((backend (or (vc-deduce-backend) (ignore-errors (vc-responsible-backend default-directory))
                      (user-error "Not in a version-controlled directory")))
         (root (vc-call-backend backend 'root default-directory))
         (buffer (vc-review--buffer root backend)))
    (pop-to-buffer buffer)
    (with-current-buffer buffer (vc-review-refresh))))

(provide 'vc-review)
;;; vc-review.el ends here
