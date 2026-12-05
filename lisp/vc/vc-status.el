;;; vc-status.el --- A repository's status: what to stage and commit  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; `vc-status' shows a repository's state in one buffer per root: the
;; branch and its upstream, an operation in progress, then sections of
;; untracked, unstaged, staged and conflicted files, stashes and the
;; commits not pushed or not pulled yet.  Files are the change view's
;; file sections (`vc-change-insert-files'), their patches fetched as they
;; unfold; a file, a hunk or the region's lines in a hunk are staged,
;; unstaged or discarded from where point is.  Committing writes the
;; message beside the staged change and runs without waiting.
;;
;; The backend gives the state in one call, `status', and does the work
;; through `stage', `unstage', `apply-patch', `commit' and
;; `commit-message'.  The buffer refreshes after each of its own
;; operations, and when it shows again after a file of its repository was
;; saved; never while hidden.

;;; Code:

(require 'cl-lib)
(require 'log-edit)
(require 'keymap-popup)
(require 'vc-change)
(require 'vc-ops)

(defgroup vc-status nil
  "A repository's status: what to stage and commit."
  :group 'vc
  :prefix "vc-status-")

(defface vc-status-heading '((t :inherit (bold font-lock-function-name-face)))
  "A status section's heading.")

(defface vc-status-banner '((t :inherit (bold warning)))
  "The operation in progress, under the branch line.")

(defcustom vc-status-slow-after 5
  "Seconds a status read may take before the buffer says what it waits on."
  :type 'number)

(defconst vc-status--sections
  '((untracked "Untracked" vc-untracked) (unstaged "Unstaged" vc-edited) (staged "Staged" check)
    (conflict "Conflicts" vc-conflict) (stashes "Stashes" vc-stash)
    (unpushed "Unpushed" vc-push) (unpulled "Unpulled" vc-pull))
  "The status sections in order: (KIND TITLE ICON).")

(defvar vc-status--buffers nil "The live status buffers.")

(defvar-local vc-status--data nil "The status the buffer shows: the backend's plist.")
(defvar-local vc-status--error nil "Why the status could not be read, or nil.")
(defvar-local vc-status--stale nil "Non-nil when a file of the repository was saved while hidden.")
(defvar-local vc-status--waiting nil "The backend's queries the read under way still waits on.")
(defvar-local vc-status--slow nil "Non-nil once the read under way took `vc-status-slow-after'.")
(defvar-local vc-status--slow-timer nil "The timer telling the read under way is slow.")

;;;; Layout

(defun vc-status--root ()
  "This status buffer's repository root."
  (vc-change-root vc-change--change))

(defun vc-status--change (kind)
  "The change KIND's files are of, its endpoints resolved."
  (let ((head (plist-get vc-status--data :oid)))
    (pcase-let ((`(,base ,target) (pcase kind
                                    ('staged (list head :index))
                                    ('conflict (list head :worktree))
                                    (_ (list :index :worktree)))))
      (vc-change--make :root (vc-status--root) :backend (vc-change-backend vc-change--change)
                       :base base :target target))))

(defun vc-status--files (kind)
  "The files of section KIND in this buffer's status."
  (seq-filter (lambda (f) (eq (plist-get f :section) kind)) (plist-get vc-status--data :files)))

(defun vc-status--commits (kind)
  "The commits of section KIND: stashes, unpushed or unpulled ones."
  (plist-get vc-status--data (pcase kind ('stashes :stashes) ('unpushed :unpushed) ('unpulled :unpulled))))

(defun vc-status--head-line (data)
  "The branch line of DATA: branch, upstream with counts, HEAD's subject."
  (let ((branch (plist-get data :branch)) (oid (plist-get data :oid))
        (ahead (or (plist-get data :ahead) 0)) (behind (or (plist-get data :behind) 0)))
    (concat (or (romacs-icon 'branch 'shadow) "") " "
            (propertize (or branch "detached") 'face (if branch 'vc-change-ref 'warning))
            (when-let* ((upstream (plist-get data :upstream)))
              (concat (propertize " → " 'face 'shadow) (propertize upstream 'face 'vc-change-ref)
                      (unless (zerop ahead) (propertize (format " ↑%d" ahead) 'face 'diff-indicator-added))
                      (unless (zerop behind) (propertize (format " ↓%d" behind) 'face 'diff-indicator-removed))))
            "  "
            (if oid (concat (propertize (vc-change-short oid) 'face 'vc-change-id) " " (or (plist-get data :subject) ""))
              (propertize "no commit yet" 'face 'shadow))
            "\n")))

(defun vc-status--banner (operation &optional state)
  "The banner line of OPERATION in progress, STATE after its title."
  (concat (or (romacs-icon 'warning 'vc-status-banner) "") " "
          (propertize (format "%s in progress" (capitalize (symbol-name operation))) 'face 'vc-status-banner)
          (or state "")
          (if-let* ((hints (vc-status--operation-hints operation))) (concat "  " hints) "")
          "\n"))

(defun vc-status--header (data)
  "The text above the sections: a slow read's notice, DATA's branch line,
the operation in progress, a bisect in progress, both when both are, or
why there is no status."
  (let ((operation (plist-get data :operation)) (bisect (plist-get data :bisect)))
    (concat
     (when vc-status--slow
       (concat (or (romacs-icon 'warning 'vc-status-banner) "") " "
               (propertize (format "Slow: still waiting on %s" (string-join vc-status--waiting ", "))
                           'face 'vc-status-banner)
               "  " (romacs-key-hints '((vc-status-stop . "stop")) 'shadow) "\n"))
     (cond (vc-status--error (concat (propertize vc-status--error 'face 'error) "\n"))
           ((null data) (concat (propertize "Reading the status…" 'face 'shadow) "\n"))
           (t (vc-status--head-line data)))
     (and operation (not (eq operation 'bisect)) (vc-status--banner operation))
     (and bisect (vc-status--banner 'bisect (vc-status--bisect-state bisect (plist-get data :oid))))
     "\n")))

(defconst vc-status--operation-popups
  '((merge vc-status-mode-map--enter-vc-ops-merge-map vc-ops-merge-map (vc-ops-continue vc-ops-abort))
    (rebase vc-status-mode-map--enter-vc-ops-rebase-map vc-ops-rebase-map (vc-ops-continue vc-ops-skip vc-ops-abort))
    (am vc-status-mode-map--enter-vc-ops-rebase-map vc-ops-rebase-map (vc-ops-continue vc-ops-skip vc-ops-abort))
    (cherry-pick vc-status-mode-map--enter-vc-ops-cherry-pick-map vc-ops-cherry-pick-map
                 (vc-ops-continue vc-ops-skip vc-ops-abort))
    (revert vc-status-mode-map--enter-vc-ops-revert-map vc-ops-revert-map (vc-ops-continue vc-ops-skip vc-ops-abort))
    (bisect vc-status-mode-map--enter-vc-ops-bisect-map vc-ops-bisect-map
            (vc-ops-bisect-good vc-ops-bisect-bad vc-ops-bisect-skip vc-ops-bisect-reset)))
  "Operations in progress, each with the command opening its popup here,
the popup and the commands of it the banner offers: (OPERATION ENTER MAP
COMMANDS).")

(defun vc-status--operation-hints (operation)
  "The keys going on with OPERATION, in progress, or giving it up, or nil."
  (pcase (assq operation vc-status--operation-popups)
    (`(,_ ,enter ,map ,commands) (vc-ops-popup-hints enter (symbol-value map) commands 'shadow))))

(defun vc-status--bisect-state (state head)
  "STATE, a bisect's, for the banner: the first bad commit once found,
else the commits marked and HEAD, the commit marking marks, said apart
when git picked another to test."
  (let ((commit (lambda (c) (concat (propertize (vc-change-short (car c)) 'face 'vc-change-id) " " (cdr c))))
        (expected (plist-get state :expected)))
    (if-let* ((found (plist-get state :first-bad)))
        (concat (propertize "  first bad: " 'face 'shadow) (funcall commit found))
      (concat (propertize (format "  %d good · %d bad · %d skipped" (length (plist-get state :good))
                                  (if (plist-get state :bad) 1 0) (length (plist-get state :skip)))
                          'face 'shadow)
              (if head
                  (concat (propertize " · testing " 'face 'shadow) (propertize (vc-change-short head) 'face 'vc-change-id))
                "")
              (if (and head expected (not (equal head expected)))
                  (propertize (format " (git picked %s)" (vc-change-short expected)) 'face 'warning)
                "")))))

(defun vc-status--heading (kind count)
  "The heading of section KIND, of COUNT items."
  (pcase-let ((`(,_ ,title ,icon) (assq kind vc-status--sections)))
    (concat (if-let* ((glyph (and (romacs-icons-p 'vc) (romacs-icon icon 'vc-status-heading)))) (concat glyph " ") "")
            (propertize title 'face 'vc-status-heading)
            (propertize (format " %d" count) 'face 'shadow))))

(defun vc-status--commit-heading (commit)
  "COMMIT's line: its stash name or short id, then its subject."
  (concat "  " (propertize (or (plist-get commit :name) (vc-change-short (plist-get commit :id))) 'face 'vc-change-id)
          " " (plist-get commit :subject)))

(defun vc-status--insert-section (kind)
  "Insert section KIND, unless it has nothing to show."
  (let ((files (and (memq kind '(untracked unstaged staged conflict)) (vc-status--files kind)))
        (commits (vc-status--commits kind)))
    (when (or files commits)
      (romacs-sections-insert
       (vc-status--heading kind (length (or files commits)))
       :data (list :kind kind)
       :body (lambda ()
               (if files (vc-change-insert-files (vc-status--change kind) files)
                 (dolist (commit commits)
                   (romacs-sections-insert (vc-status--commit-heading commit) :data (list :commit commit))))
               (insert "\n"))))))

(defvar-local vc-status--header-end nil
  "Where the text above the sections ends (`vc-status--header').")

(defun vc-status--render ()
  "Lay the buffer out again from its status."
  (let ((inhibit-read-only t))
    (erase-buffer)
    (romacs-sections-reset)
    (insert (vc-status--header vc-status--data))
    (setq vc-status--header-end (copy-marker (point)))
    (when vc-status--data
      (dolist (kind vc-status--sections) (vc-status--insert-section (car kind))))))

;;;; Keeping state over a refresh

(defun vc-status--kind (section)
  "The kind of the top section SECTION is in."
  (plist-get (romacs-section-data (romacs-sections-top section)) :kind))

(defun vc-status--key (section)
  "What names SECTION over a refresh: (KIND . FILE) for a file, (KIND
. ID) for a commit, (KIND) for a top section."
  (let ((data (romacs-section-data section)))
    (cons (vc-status--kind section)
          (or (plist-get data :file) (plist-get (plist-get data :commit) :id)))))

(defvar-local vc-status--goal nil
  "(KEY . INDEX): the hunk to put point on once file KEY's patch comes.")

(defun vc-status--state ()
  "What a refresh keeps: (FOLDED OPEN AT SLOT HUNK), the folded top
sections' kinds, the unfolded files' keys, the key of the item at point,
its place among its siblings and the index of the hunk point is in."
  (let* ((roots (romacs-sections-roots))
         (at (romacs-sections-at))
         (item (and at (or (vc-change-file-section at) at)))
         (hunk (and at (let ((s at)) (while (and s (not (vc-change-hunk-p s))) (setq s (romacs-section-parent s))) s))))
    (list (mapcar #'vc-status--kind (seq-filter #'romacs-section-hidden roots))
          (mapcar #'vc-status--key
                  (seq-remove #'romacs-section-hidden (mapcan (lambda (r) (copy-sequence (romacs-section-children r))) roots)))
          (and item (vc-status--key item))
          (and item (romacs-section-parent item)
               (seq-position (romacs-section-children (romacs-section-parent item)) item))
          (and hunk (seq-position (romacs-section-children item) hunk)))))

(defun vc-status--find (kind)
  "The top section of KIND, or nil."
  (seq-find (lambda (s) (eq (plist-get (romacs-section-data s) :kind) kind)) (romacs-sections-roots)))

(defun vc-status--restore (state)
  "Fold and unfold sections as STATE (`vc-status--state') had them, and put
point on the item it was on: else the one now in its place, else its
section, else the first; back in its hunk, or the one now in its place,
once the file's patch comes."
  (pcase-let ((`(,folded ,open ,at ,slot ,hunk) state))
    (dolist (kind folded) (when-let* ((s (vc-status--find kind))) (romacs-sections-collapse s)))
    (when-let* ((reopen (seq-filter (lambda (s) (member (vc-status--key s) open))
                                    (mapcan (lambda (r) (copy-sequence (romacs-section-children r))) (romacs-sections-roots)))))
      (romacs-sections-expand-all reopen))
    (let* ((top (and at (vc-status--find (car at))))
           (children (and top (romacs-section-children top)))
           (target (or (and (cdr at) (seq-find (lambda (s) (equal (vc-status--key s) at)) children))
                       (and slot children (nth (min slot (1- (length children))) children))
                       top
                       (car (romacs-sections-roots)))))
      (setq vc-status--goal (and hunk target (equal (vc-status--key target) at) (cons at hunk)))
      (goto-char (if target (romacs-section-start target) (point-min))))))

(defun vc-status--patch-came (file)
  "FILE's patch came: put point on the hunk `vc-status--goal' names in it."
  (when (and vc-status--goal (equal (vc-status--key file) (car vc-status--goal)))
    (when-let* ((hunks (romacs-section-children file)))
      (goto-char (romacs-section-start (nth (min (cdr vc-status--goal) (1- (length hunks))) hunks)))
      (when-let* ((window (get-buffer-window (current-buffer)))) (set-window-point window (point))))
    (setq vc-status--goal nil)))

;;;; Refreshing

(defun vc-status--fingerprint (data)
  "DATA, a status, its files on disk fingerprinted (`vc-change-fingerprint'):
what a discard checks the file against.  Staged files are left alone,
their change is in the index."
  (let ((root (vc-status--root)))
    (plist-put data :files
               (mapcar (lambda (entry)
                         (if (eq (plist-get entry :section) 'staged) entry (vc-change-fingerprint entry root)))
                       (plist-get data :files)))))

(defun vc-status--arrived (state data error)
  "Show DATA, the backend's status, or ERROR, keeping STATE."
  (vc-change-end-write)
  (vc-status--settled)
  (setq vc-status--data (if data (vc-status--fingerprint data) vc-status--data) vc-status--error error)
  (vc-status--render)
  (vc-status--restore state))

(defun vc-status-refresh ()
  "Read the status again; the buffer keeps showing the last one until the
new one comes, folds and point kept."
  (interactive nil vc-status-mode)
  ;; Asked for by hand: whatever write held the buffer ends with it.
  (when (called-interactively-p 'any) (vc-change-release-write))
  (let ((state (vc-status--state)) (slow vc-status--slow))
    (vc-change-stop)
    (vc-status--settled)
    ;; The notice was the read just stopped's.
    (when slow (vc-status--show-header))
    (setq vc-status--stale nil vc-change--refine-queue nil
          vc-change--refined (make-hash-table :test #'eq :weakness 'key))
    (let ((buffer (current-buffer)) (generation vc-change--generation))
      (cl-flet ((current (fn) (when (buffer-live-p buffer)
                                (with-current-buffer buffer
                                  (when (= generation vc-change--generation) (funcall fn))))))
        (vc-change-call vc-change--change 'status
                        (list (lambda (names)
                                (current (lambda ()
                                           (setq vc-status--waiting names)
                                           (when vc-status--slow (vc-status--show-header))))))
                        (lambda (data error) (vc-status--arrived state data error)))
        ;; Only for a read that started.
        (when (vc-change-busy-p)
          (setq vc-status--slow-timer
                (run-at-time vc-status-slow-after nil
                             (lambda () (current (lambda () (when (vc-change-busy-p)
                                                              (setq vc-status--slow t)
                                                              (vc-status--show-header))))))))))))

(defun vc-status--settled ()
  "No read is under way to call slow."
  (when vc-status--slow-timer (cancel-timer vc-status--slow-timer))
  (setq vc-status--slow-timer nil vc-status--slow nil vc-status--waiting nil))

(defun vc-status--show-header ()
  "Make the text above the sections say the buffer's state again, in
place: the sections, their folds and patches stay as they are."
  (if (not (markerp vc-status--header-end)) (vc-status--render)
    (let ((inhibit-read-only t) (end (marker-position vc-status--header-end)))
      (save-excursion
        ;; The new text goes in first, before the old: never where a
        ;; section starts, so no section's start moves over it.
        (goto-char (point-min))
        (insert (vc-status--header vc-status--data))
        (delete-region (point) (+ (point) (- end (point-min))))))))

(defun vc-status-stop ()
  "Stop reading the status; the buffer keeps showing the last one read.
A write under way is never stopped; the read after one is, ending it."
  (interactive nil vc-status-mode)
  (cond ((eq vc-change--writing t) (user-error "Busy with the last change; it is not stopped"))
        ((not (vc-change-busy-p)) (user-error "Not reading the status")))
  (vc-change-stop)
  (vc-change-end-write)
  (vc-status--settled)
  (unless vc-status--data (setq vc-status--error "Stopped reading the status"))
  (vc-status--show-header)
  (message "Stopped reading the status"))

(defun vc-status--saved ()
  "A file was saved: refresh the status buffers of its repository now
when they show, else when they next show."
  (when-let* ((file (and buffer-file-name (expand-file-name buffer-file-name))))
    (dolist (buffer vc-status--buffers)
      (when (and (buffer-live-p buffer)
                 (string-prefix-p (buffer-local-value 'default-directory buffer) file))
        (if (get-buffer-window buffer 'visible)
            (with-current-buffer buffer (vc-status-refresh))
          (with-current-buffer buffer (setq vc-status--stale t)))))))

(defun vc-status--shown (window)
  "WINDOW shows a status buffer again: refresh it if a save made it stale."
  (with-current-buffer (window-buffer window)
    (when (and (derived-mode-p 'vc-status-mode) vc-status--stale) (vc-status-refresh))))

(defun vc-status--repository-changed (key)
  "An operation ended in the repository KEY names: refresh its status
buffers now when they show, else when they next show."
  (dolist (buffer vc-status--buffers)
    (when (and (buffer-live-p buffer)
               (equal (vc-ops-repository (buffer-local-value 'default-directory buffer)) key))
      (if (get-buffer-window buffer 'visible)
          (with-current-buffer buffer (vc-status-refresh))
        (with-current-buffer buffer (setq vc-status--stale t))))))

(add-hook 'vc-ops-changed-functions #'vc-status--repository-changed)

(defun vc-status--forget ()
  "Drop this buffer from the live status buffers."
  (vc-status--settled)
  (setq vc-status--buffers (delq (current-buffer) vc-status--buffers))
  (unless vc-status--buffers (remove-hook 'after-save-hook #'vc-status--saved)))

;;;; What point is on

(defun vc-status--at ()
  "What point is on: (KIND FILE-SECTION HUNK), FILE-SECTION and HUNK nil
where point is not on one."
  (let* ((section (or (vc-change-section-at-point) (user-error "Nothing here")))
         (file (vc-change-file-section section)))
    (list (vc-status--kind section) file (and (vc-change-hunk-p section) section))))

(defun vc-status--entry (file)
  "The entry of FILE, a file section."
  (romacs-section-data file))

(defun vc-status--paths (entry)
  "ENTRY's paths: its file, and the one it was renamed from."
  (delq nil (list (plist-get entry :old) (plist-get entry :file))))

(defun vc-status--backend (fn verb &rest args)
  "Call backend FN on this repository with ARGS and a callback saying VERB
and refreshing."
  (let ((view (current-buffer)) (change vc-change--change))
    (vc-change-write
     verb (lambda ()
            (apply #'vc-call-backend (vc-change-backend change) fn (vc-change-root change)
                   (append args (list (vc-change-write-callback
                                       view (lambda (error) (vc-change-applied view change verb error))))))))))

;;;; What the operations act on

(defun vc-status--commit-at-point ()
  "The commit point is on, or nil; a stash is none."
  (when-let* ((section (romacs-sections-at))
              (commit (plist-get (romacs-section-data section) :commit)))
    (unless (plist-get commit :name) (plist-get commit :id))))

(defun vc-status--stash-at-point ()
  "The stash point is on, a plist of its :name :id and :subject, or nil."
  (when-let* ((section (romacs-sections-at))
              (commit (plist-get (romacs-section-data section) :commit)))
    (and (plist-get commit :name) commit)))

(defun vc-status--shows-p (id)
  "Whether a row of this status shows commit ID."
  (cl-labels ((in (sections)
                (seq-some (lambda (section)
                            (or (equal id (plist-get (plist-get (romacs-section-data section) :commit) :id))
                                (in (romacs-section-children section))))
                          sections)))
    (in (romacs-sections-roots))))

;;;; Staging

(defun vc-status--section-paths (kind)
  "The paths of section KIND's files, both sides of a rename."
  (mapcan #'vc-status--paths (vc-status--files kind)))

(defun vc-status--stage-paths (paths)
  "Stage PATHS, refusing when there are none."
  (if paths (vc-status--backend 'stage "staged" paths) (user-error "Nothing to stage")))

(defun vc-status-stage ()
  "Stage what point is on: the region's lines in a hunk, a hunk, a file,
or the files of the section on its heading, only those."
  (interactive nil vc-status-mode)
  (pcase-let ((`(,kind ,file ,hunk) (vc-status--at)))
    (cond ((eq kind 'staged) (user-error "Already staged"))
          ((not (memq kind '(untracked unstaged conflict))) (user-error "Nothing to stage here"))
          ((and hunk (eq kind 'unstaged))
           (vc-change-apply-hunk (vc-status--entry file) hunk "staged" :cached t))
          (file (vc-status--stage-paths (vc-status--paths (vc-status--entry file))))
          (t (vc-status--stage-paths (vc-status--section-paths kind))))))

(defun vc-status-unstage ()
  "Unstage what point is on: the region's lines in a staged hunk, a hunk, a
file, or the staged files on the section's heading, only those."
  (interactive nil vc-status-mode)
  (pcase-let ((`(,kind ,file ,hunk) (vc-status--at)))
    (cond ((not (eq kind 'staged)) (user-error "Nothing staged here"))
          (hunk (vc-change-apply-hunk (vc-status--entry file) hunk "unstaged" :cached t :reverse t))
          (file (vc-status--backend 'unstage "unstaged" (vc-status--paths (vc-status--entry file))))
          (t (vc-status-unstage-all)))))

(defun vc-status-stage-all (&optional untracked)
  "Stage the files the Unstaged section lists; with UNTRACKED (the prefix
argument), the Untracked section's too.  Conflicts are left alone."
  (interactive "P" vc-status-mode)
  (vc-status--stage-paths (append (vc-status--section-paths 'unstaged)
                                  (and untracked (vc-status--section-paths 'untracked)))))

(defun vc-status-unstage-all ()
  "Unstage the files the Staged section lists, only those."
  (interactive nil vc-status-mode)
  (let ((paths (vc-status--section-paths 'staged)))
    (if paths (vc-status--backend 'unstage "unstaged" paths) (user-error "Nothing staged"))))

(defun vc-status--remove-empty-directories (directory)
  "Remove DIRECTORY and the directories in it that are empty, deepest
first; one holding anything is kept."
  (dolist (dir (sort (seq-filter #'file-directory-p (directory-files-recursively directory "" t))
                     (lambda (a b) (> (length a) (length b)))))
    (ignore-errors (delete-directory dir)))
  (ignore-errors (delete-directory directory)))

(defun vc-status--delete (status change files &optional directory)
  "Delete FILES, untracked paths of STATUS's repository, to the trash when
`delete-by-moving-to-trash' says so, then DIRECTORY's directories left
empty; then refresh STATUS while it shows CHANGE."
  (with-current-buffer status
    (vc-change-write
     "discarded"
     (lambda ()
       (let ((root (vc-status--root)))
         (dolist (file files)
           (let ((path (expand-file-name file root)))
             (when (or (file-symlink-p path) (file-regular-p path))
               (delete-file path delete-by-moving-to-trash))))
         (when directory (vc-status--remove-empty-directories (expand-file-name directory root))))
       (vc-change-applied status change "discarded" nil)))))

(defun vc-status--confirm-delete (status change directory files error)
  "Ask to delete FILES, the untracked files listed in DIRECTORY, then do;
ERROR says why they could not be listed.  STATUS must still show CHANGE."
  (cond (error (message "Not discarded: %s" error))
        ((not (vc-change--current-p status change)))
        ((null files) (message "No untracked file in %s" directory))
        ((y-or-n-p (format "Delete the %d untracked %s in %s? " (length files)
                           (if (cdr files) "files" "file") directory))
         (vc-status--delete status change files directory))))

(defun vc-status--discard-untracked (entry)
  "Delete ENTRY's untracked file after asking; for a directory, list its
untracked files first, ignored ones left out, and ask with their count."
  (let ((file (plist-get entry :file))
        (status (current-buffer))
        (change vc-change--change))
    (cond ((not (string-suffix-p "/" file))
           (when (y-or-n-p (format "Delete %s? " file)) (vc-status--delete status change (list file))))
          (t (message "Listing the untracked files in %s…" file)
             (vc-call-backend (vc-change-backend change) 'untracked-files (vc-status--root) file
                              (lambda (files error)
                                ;; Asked outside the process's callback.
                                (run-at-time 0 nil #'vc-status--confirm-delete status change file files error)))))))

(defun vc-status-discard ()
  "Throw away what point is on, after asking: the region's lines in a hunk,
a hunk or a file; untracked files are deleted, never ignored ones.  A
staged change leaves the index and the working tree both.  Only a file
still as the buffer listed it, and a hunk only where its lines are."
  (interactive nil vc-status-mode)
  (pcase-let* ((`(,kind ,file ,hunk) (vc-status--at))
               (entry (and file (vc-status--entry file)))
               (keys (if (eq kind 'staged) '(:reverse t :index t) '(:reverse t))))
    (cond ((not entry) (user-error "Not on a file"))
          ((eq kind 'conflict) (user-error "Resolve the conflict, then stage it"))
          ((eq kind 'untracked) (vc-status--discard-untracked entry))
          ((not (y-or-n-p (format (if hunk "Discard this hunk of %s? " "Discard the changes of %s? ")
                                  (plist-get entry :file)))))
          (t (vc-change-check-disk entry hunk)
             (if hunk (apply #'vc-change-apply-hunk entry hunk "discarded" keys)
               (apply #'vc-change-apply-file entry "discarded" keys))))))

;;;; Visiting

(defun vc-status-visit ()
  "Visit what point is on: a commit's change, or a file's line
\(`vc-change-visit'); on a section's heading, fold or unfold it."
  (interactive nil vc-status-mode)
  (let* ((section (or (romacs-sections-at) (user-error "Nothing here")))
         (data (romacs-section-data section)))
    (cond ((plist-get data :commit) (vc-change-show-revision (plist-get (plist-get data :commit) :id)))
          ((vc-change-file-section section) (vc-change-visit))
          (t (romacs-sections-toggle)))))

;;;; Committing

(defvar-local vc-status--commit-status nil "The status buffer a message buffer commits for.")
(defvar-local vc-status--commit-keys nil "The `commit' keys a message buffer commits with.")
(defvar-local vc-status--commit-view nil "The staged change shown beside a message buffer.")
(defvar-local vc-status--commit-windows nil
  "The window layout of the frame a message buffer was opened from, as
it was then: committing gives it back.")

(defun vc-status--output (text)
  "Show TEXT, a failed operation's output, in a buffer of its own."
  (with-current-buffer (get-buffer-create "*vc-status output*")
    (let ((inhibit-read-only t)) (erase-buffer) (insert text "\n"))
    (special-mode)
    (display-buffer (current-buffer))))

(defun vc-status--drop-draft (message-buffer message)
  "Drop MESSAGE-BUFFER and its staged change, unless it holds another draft
than MESSAGE, written since."
  (when (and (buffer-live-p message-buffer)
             (equal (with-current-buffer message-buffer (save-restriction (widen) (buffer-string))) message))
    (let ((view (buffer-local-value 'vc-status--commit-view message-buffer))
          (windows (buffer-local-value 'vc-status--commit-windows message-buffer)))
      (if (and windows (frame-live-p (window-configuration-frame windows)))
          (progn (set-window-configuration windows)
                 (when (buffer-live-p view) (kill-buffer view))
                 (kill-buffer message-buffer))
        (when (buffer-live-p view) (quit-windows-on view t))
        (quit-windows-on message-buffer t)))))

(defun vc-status--committed (status message-buffer message error)
  "A commit for STATUS of MESSAGE ended with ERROR or nil: on success drop
MESSAGE-BUFFER (`vc-status--drop-draft'), on failure show git's words and
the message again; then refresh STATUS, its write over."
  (if error
      (progn (vc-status--output error)
             (message "Not committed: %s" (car (split-string error "\n")))
             (when (buffer-live-p message-buffer) (pop-to-buffer message-buffer)))
    (message "Committed")
    (vc-status--drop-draft message-buffer message))
  (when (buffer-live-p status)
    (with-current-buffer status
      (setq vc-change--writing 'done vc-change--write-calls 0)
      (vc-status-refresh))))

(defun vc-status--run-commit (status message keys &optional message-buffer)
  "Commit for STATUS, a status buffer, with MESSAGE and the backend's
`commit' KEYS, without waiting; then `vc-status--committed'."
  (with-current-buffer status
    (vc-change-write
     "committed"
     (lambda ()
       (message "Committing…")
       (apply #'vc-call-backend (vc-change-backend vc-change--change) 'commit (vc-status--root) message
              (vc-change-write-callback
               status (lambda (error) (vc-status--committed status message-buffer message error)))
              keys)))))

(defun vc-status--head-keys ()
  "The `commit' keys that hold a commit to HEAD as this buffer shows it."
  (list :head (plist-get vc-status--data :oid) :branch (plist-get vc-status--data :branch)))

(defun vc-status--message-done ()
  "Commit with the message buffer's text: `log-edit''s callback, which
it calls as a command."
  (interactive nil log-edit-mode)
  (vc-status--run-commit vc-status--commit-status (buffer-string) vc-status--commit-keys (current-buffer)))

(defun vc-status--prefill (buffer revision)
  "Fill the message BUFFER with REVISION's message when it comes, unless
something was typed there meanwhile."
  (vc-call-backend (vc-change-backend vc-change--change) 'commit-message (vc-status--root) revision
                   (lambda (text _error)
                     (when (and text (buffer-live-p buffer))
                       (with-current-buffer buffer
                         (when (= (buffer-size) 0) (insert text) (goto-char (point-min))))))))

(defcustom vc-status-commit-unfold-limit 30
  "The most staged files the change beside a commit message shows unfolded."
  :type 'natnum)

(defun vc-status--show-staged (root base)
  "Show the staged change of ROOT, from BASE, below the selected window,
its files unfolded when few, listed again when it was showing already;
return its buffer."
  (save-selected-window
    (let* ((display-buffer-overriding-action '(display-buffer-below-selected))
           (view (vc-change-show root base :index "staged")))
      (with-current-buffer view
        (setq vc-change-unfold-limit vc-status-commit-unfold-limit)
        (unless (vc-change-busy-p) (vc-change-refresh)))
      view)))

(defun vc-status--message-hints ()
  "The message buffer's header line: how to commit or give up."
  (romacs-key-hints-after " " '((log-edit-done . "commit") (log-edit-kill-buffer . "cancel")
                                (log-edit-show-diff . "staged change"))
                          'shadow))

(defun vc-status--compose (keys &optional prefill)
  "Write a commit message, the staged change below it, to commit with the
backend's `commit' KEYS.  A draft left from before is kept; else PREFILL,
a revision, gives the message to start from."
  (let* ((status (current-buffer))
         (root (vc-status--root))
         (base (plist-get vc-status--data :oid))
         (buffer (get-buffer-create (format "*commit message: %s*" (abbreviate-file-name (directory-file-name root)))))
         (windows (current-window-configuration)))
    (when (and prefill (= (buffer-size buffer) 0)) (vc-status--prefill buffer prefill))
    (log-edit #'vc-status--message-done nil nil buffer 'log-edit-mode)
    (with-current-buffer buffer
      (setq default-directory root
            header-line-format '(:eval (vc-status--message-hints))
            log-edit-diff-function (lambda () (vc-status--show-staged root base))
            vc-status--commit-status status vc-status--commit-keys keys
            ;; A draft composed again keeps the layout it started from.
            vc-status--commit-windows (or vc-status--commit-windows windows)
            vc-status--commit-view (vc-status--show-staged root base)))
    (message "%s" (romacs-key-hint "Commit with \\[log-edit-done]"))))

(defun vc-status--require-staged ()
  "Refuse when nothing is staged."
  (unless (vc-status--files 'staged) (user-error "Nothing staged")))

(defun vc-status-commit ()
  "Commit what is staged, the message written in a buffer of its own."
  (interactive nil vc-status-mode)
  (vc-status--require-staged)
  (vc-status--compose nil))

(defun vc-status-amend ()
  "Rewrite the last commit with what is staged and an edited message."
  (interactive nil vc-status-mode)
  (vc-status--compose (append '(:amend t) (vc-status--head-keys)) "HEAD"))

(defun vc-status-reword ()
  "Rewrite only the last commit's message, nothing staged taken in."
  (interactive nil vc-status-mode)
  (vc-status--compose (append '(:reword t) (vc-status--head-keys)) "HEAD"))

(defun vc-status-extend ()
  "Add what is staged to the last commit, its message kept."
  (interactive nil vc-status-mode)
  (vc-status--require-staged)
  (vc-status--run-commit (current-buffer) nil (append '(:extend t) (vc-status--head-keys))))

(defun vc-status-fixup (revision)
  "Commit what is staged as a fixup of REVISION, to fold into it later."
  (interactive (progn (vc-status--require-staged)
                      (list (vc-change-read-revision "Fixup commit: " (vc-status--root))))
               vc-status-mode)
  (vc-status--fold-into :fixup revision))

(defun vc-status-squash (revision)
  "Commit what is staged as a squash into REVISION, to fold in later."
  (interactive (progn (vc-status--require-staged)
                      (list (vc-change-read-revision "Squash into commit: " (vc-status--root))))
               vc-status-mode)
  (vc-status--fold-into :squash revision))

(defun vc-status--fold-into (how revision)
  "Commit what is staged to fold into REVISION later, HOW `:fixup' or
`:squash': REVISION named by its object name first, HEAD held as shown."
  (let ((status (current-buffer)) (keys (vc-status--head-keys)))
    ;; Held from now: the commit takes the write over once the name comes.
    (vc-change-write
     "committed"
     (lambda ()
       (vc-call-backend (vc-change-backend vc-change--change) 'change-resolve (vc-status--root) (list revision)
                        (vc-change-write-callback
                         status
                         (lambda (ids error)
                           (when (buffer-live-p status)
                             (with-current-buffer status (setq vc-change--writing nil))
                             (cond (error (message "Not committed: %s" error))
                                   ((null (car ids)) (message "No revision %s" revision))
                                   (t (vc-status--run-commit status nil (append (list how (car ids)) keys))))))))))))

(keymap-popup-define vc-status-commit-map
  "Commit"
  :group "Commit"
  "c" ("Commit" vc-status-commit)
  :group "Edit the last commit"
  "a" ("Amend" vc-status-amend)
  "e" ("Extend" vc-status-extend)
  "w" ("Reword" vc-status-reword)
  :group "Fold into a commit later"
  "f" ("Fixup" vc-status-fixup)
  "s" ("Squash" vc-status-squash))

;;;; The mode

(defun vc-status--hints ()
  "The header line: the buffer's commands and the keys running them."
  (romacs-key-hints-after " " '((vc-status-mode-map--enter-vc-status-commit-map . "commit")
                                (vc-status-stage . "stage") (vc-status-unstage . "unstage")
                                (vc-status-visit . "visit") (romacs-sections-toggle . "fold")
                                (vc-status-discard . "discard") (vc-status-refresh . "refresh"))
                          'shadow))

(keymap-popup-define vc-status-mode-map
  "Status"
  :parent vc-change-files-mode-map
  :group "Stage"
  "s" ("Stage" vc-status-stage)
  "u" ("Unstage" vc-status-unstage)
  "k" ("Discard" vc-status-discard)
  "S" ("Stage all" vc-status-stage-all)
  "U" ("Unstage all" vc-status-unstage-all)
  :group "Commit"
  "c" ("Commit…" :keymap vc-status-commit-map)
  "z" ("Stash…" :keymap vc-ops-stash-map)
  :group "History"
  "b" ("Branch…" :keymap vc-ops-branch-map)
  "m" ("Merge…" :keymap vc-ops-merge-map)
  "r" ("Rebase…" :keymap vc-ops-rebase-map)
  "A" ("Cherry-pick…" :keymap vc-ops-cherry-pick-map)
  "V" ("Revert…" :keymap vc-ops-revert-map)
  "X" ("Reset…" :keymap vc-ops-reset-map)
  "t" ("Tag…" :keymap vc-ops-tag-map)
  "B" ("Bisect…" :keymap vc-ops-bisect-map)
  :group "Remotes"
  "f" ("Fetch…" :keymap vc-ops-fetch-map)
  "F" ("Pull…" :keymap vc-ops-pull-map)
  "P" ("Push…" :keymap vc-ops-push-map)
  :group "View"
  "RET" ("Visit" vc-status-visit)
  "g" ("Refresh" vc-status-refresh)
  "C-c C-k" ("Stop reading" vc-status-stop)
  "q" ("Quit" quit-window))

(define-derived-mode vc-status-mode vc-change-files-mode "Status"
  "A repository's status: its branch, then its files to stage and commit,
stashes and commits not pushed or pulled.
\\{vc-status-mode-map}"
  (setq-local revert-buffer-function (lambda (&rest _) (vc-status-refresh)))
  (setq header-line-format '(:eval (vc-status--hints))
        vc-ops-revision-function #'vc-status--commit-at-point
        vc-ops-stash-function #'vc-status--stash-at-point
        vc-ops-shows-function #'vc-status--shows-p)
  (push (current-buffer) vc-status--buffers)
  (add-hook 'after-save-hook #'vc-status--saved)
  (add-hook 'window-buffer-change-functions #'vc-status--shown nil t)
  (add-hook 'vc-change-patch-functions #'vc-status--patch-came nil t)
  (add-hook 'kill-buffer-hook #'vc-status--forget nil t)
  (add-hook 'change-major-mode-hook #'vc-status--forget nil t))

;;;; Entry points

(defun vc-status--repository (directory)
  "DIRECTORY's repository as (ROOT . BACKEND), or a user error."
  (let* ((backend (or (vc-responsible-backend directory t) (user-error "%s is under no version control" directory)))
         (root (vc-call-backend backend 'root directory)))
    (cons (file-name-as-directory (expand-file-name root)) backend)))

;;;###autoload
(defun vc-status (&optional directory)
  "Show the status of DIRECTORY's repository, by default `default-directory''s.
One buffer per repository root; showing it again reads the status again."
  (interactive)
  (pcase-let* ((`(,root . ,backend) (vc-status--repository (or directory default-directory)))
               (buffer (get-buffer-create (format "*status: %s*" (abbreviate-file-name (directory-file-name root))))))
    (with-current-buffer buffer
      (unless (derived-mode-p 'vc-status-mode)
        (vc-status-mode)
        (setq vc-change--change (vc-change--make :root root :backend backend) default-directory root)
        (vc-status--render))
      (vc-status-refresh))
    (pop-to-buffer-same-window buffer)
    buffer))

;;;###autoload
(defun vc-status-or-dir ()
  "Show the status of `default-directory''s repository where its backend
reads one (`vc-status'; with a prefix argument, of a directory read),
else run `vc-dir' as a command."
  (interactive)
  (let ((backend (vc-responsible-backend default-directory t)))
    (if (and backend (vc-find-backend-function backend 'status))
        (vc-status (if current-prefix-arg (read-directory-name "Status of directory: ") default-directory))
      (call-interactively #'vc-dir))))

(provide 'vc-status)
;;; vc-status.el ends here
