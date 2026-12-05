;;; vc-change.el --- What changed between two states of a repository  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; A change is a worktree ROOT and two endpoints, BASE and TARGET, each a
;; revision, `:index' (the staging area) or `:worktree' (the files on
;; disk); a BASE of nil is the empty tree.  `vc-change-show' shows one:
;; a header of what is compared and the totals, then a folded section per
;; file.  Unfolding a file fetches its patch, its hunks sections under
;; it; unfolding them all fetches every patch in one go.
;;
;; The backend does the work, without waiting for it, through
;; `vc-call-backend': `change-files', `change-patch', `change-patches',
;; `change-resolve', `change-parent', `change-merge-base',
;; `change-file-content' and `change-head-revision', under each
;; backend's ";;; Changes" heading.  Each call returns a function that
;; stops it; its result comes to a callback, dropped when the view was
;; refreshed since.
;;
;; Patch lines get their faces, and the hunks their word refinement, as
;; they show, so a large change costs what its window shows.

;;; Code:

(require 'cl-lib)
(require 'vc)
(require 'diff-mode)
(require 'romacs-sections)
(require 'romacs-icons)
(require 'romacs-key-hint)

(declare-function log-view-current-tag "log-view" (&optional pos))

(defgroup vc-change nil
  "Views of what changed between two states of a repository."
  :group 'vc
  :prefix "vc-change-")

(defcustom vc-change-status-glyphs
  '((added "A" vc-change-added) (modified "M" vc-change-modified)
    (deleted "D" vc-change-removed) (renamed "R" vc-change-moved)
    (copied "C" vc-change-moved) (typechange "T" vc-change-modified)
    (unmerged "U" error) (untracked "?" shadow))
  "Each file status's glyph in a change view: (STATUS GLYPH FACE)."
  :type '(repeat (list symbol string face)))

(defcustom vc-change-bar-glyph "■"
  "The glyph diffstat bars are drawn with."
  :type 'string)

(defcustom vc-change-hunk-indent 4
  "How many columns hunks show indented under their file's line."
  :type 'natnum)

(defcustom vc-change-syntax t
  "Non-nil to color each hunk's code as its file's mode does, as it shows."
  :type 'boolean)

(defcustom vc-change-refine t
  "Non-nil to refine each hunk word by word as it shows (`diff-refine-hunk')."
  :type 'boolean)

(defface vc-change-title '((t :inherit bold))
  "A change view's title.")

(defface vc-change-ref '((t :inherit font-lock-constant-face))
  "A revision's name in a change view's header.")

(defface vc-change-id '((t :inherit shadow))
  "A revision's short object name in a change view.")

(defface vc-change-reviewed '((t :inherit shadow))
  "The line of a file marked reviewed.")

(defface vc-change-added '((t :inherit success :weight normal))
  "Added: a status glyph, a count, a bar's part.")

(defface vc-change-removed '((t :inherit error :weight normal))
  "Removed: a status glyph, a count, a bar's part.")

(defface vc-change-modified '((t :inherit warning :weight normal))
  "A modified file's status glyph.")

(defface vc-change-moved '((t :inherit font-lock-keyword-face))
  "A renamed or copied file's status glyph.")

(defface vc-change-hunk-heading '((t :inherit diff-hunk-header :extend t))
  "A hunk's @@ line, across the window.")

(defface vc-change-hunk-context '((t :inherit (font-lock-function-name-face vc-change-hunk-heading)))
  "The function or section a hunk's @@ line names.")

(cl-defstruct (vc-change (:constructor vc-change--make) (:copier nil))
  "What a change view compares: BASE with TARGET in ROOT, through BACKEND."
  root backend base target title)

(defvar-local vc-change--change nil "This view's change.")
(defvar-local vc-change--files nil "This view's files: the backend's plists.")
(defvar-local vc-change--ids nil "Revision names to their full object names.")
(defvar-local vc-change--error nil "Why the files could not be listed, or nil.")
(defvar vc-change--generations 0
  "The last generation a change view took; no two refreshes share one.")
(defvar-local vc-change--generation 0 "This refresh's generation; others' results are dropped.")
(defvar-local vc-change--pending 0 "Backend calls of this generation not answered yet.")
(defvar-local vc-change--stops nil "Functions stopping the backend calls under way.")
(defvar-local vc-change--reviewed nil "Files marked reviewed: `vc-change--review-key' keys to t.")
(defvar-local vc-change--width 0 "The column file lines' counts align to.")
(defvar-local vc-change--refined nil "Hunks refined, or `queued' for refining.")
(defvar-local vc-change--refine-timer nil "The idle timer refining the queued hunks.")
(defvar-local vc-change--refine-queue nil
  "Hunks waiting to be refined, and slices of their code to color, oldest last.")
(defvar-local vc-change--keep nil
  "(OPEN . AT) to restore when the files come: the files unfolded and
the one at point.")

;;;; Backend calls

(defun vc-change-cancel (handle)
  "Stop HANDLE, a backend call's stopper; a call already over is left alone."
  (when (functionp handle) (funcall handle)))

(defun vc-change--call (fn args callback)
  "Call backend FN on this view's root and ARGS, then CALLBACK with its result.
CALLBACK runs in this buffer, unless it died or was refreshed since."
  (let ((buffer (current-buffer))
        (generation vc-change--generation))
    (cl-incf vc-change--pending)
    (push (apply #'vc-call-backend (vc-change-backend vc-change--change) fn
                 (vc-change-root vc-change--change)
                 (append args
                         (list (lambda (&rest result)
                                 (when (buffer-live-p buffer)
                                   (with-current-buffer buffer
                                     (when (= generation vc-change--generation)
                                       (cl-decf vc-change--pending)
                                       (apply callback result))))))))
          vc-change--stops)))

(defun vc-change--stop ()
  "Stop this view's backend calls and drop the results still to come."
  (mapc #'vc-change-cancel vc-change--stops)
  (setq vc-change--stops nil vc-change--pending 0
        vc-change--generation (cl-incf vc-change--generations)))

(defun vc-change--resolved (endpoint)
  "ENDPOINT as this refresh resolved it: a revision by its object name."
  (if (stringp endpoint) (or (cdr (assoc endpoint vc-change--ids)) endpoint) endpoint))

(defun vc-change--ends ()
  "This refresh's base and target, resolved, as a list."
  (list (vc-change--resolved (vc-change-base vc-change--change))
        (vc-change--resolved (vc-change-target vc-change--change))))

(defun vc-change-busy-p (&optional buffer)
  "Whether the change view BUFFER (default this one) waits for its backend."
  (with-current-buffer (or buffer (current-buffer)) (> vc-change--pending 0)))

;;;; Layout

(defun vc-change--short (id)
  "ID, a full object name, shortened for showing."
  (if (> (length id) 12) (substring id 0 7) id))

(defun vc-change-age (time now)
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

(defun vc-change--endpoint-label (endpoint id)
  "ENDPOINT as the header shows it, ID its full object name if known."
  (pcase endpoint
    ('nil "empty tree")
    (:index "index")
    (:worktree "working tree")
    (_ (let ((short (and id (propertize (vc-change--short id) 'face 'vc-change-id))))
         (cond ((null id) (propertize endpoint 'face 'vc-change-ref))
               ((string-prefix-p endpoint id) short)
               (t (concat (propertize endpoint 'face 'vc-change-ref) " " short)))))))

(defun vc-change--bar (added deleted width)
  "A bar of WIDTH glyphs, as much added as ADDED is of ADDED and DELETED."
  (let* ((total (+ added deleted))
         (plus (if (zerop total) 0 (round (* width (/ added (float total)))))))
    (concat (propertize (apply #'concat (make-list plus vc-change-bar-glyph)) 'face 'vc-change-added)
            (propertize (apply #'concat (make-list (- width plus) vc-change-bar-glyph)) 'face 'vc-change-removed))))

(defun vc-change--counts (added deleted)
  "ADDED and DELETED as `+N −M' in diff faces."
  (concat (propertize (format "+%d" added) 'face 'vc-change-added) " "
          (propertize (format "−%d" deleted) 'face 'vc-change-removed)))

(defun vc-change--totals (files)
  "The added and deleted lines of FILES, as (ADDED . DELETED)."
  (cons (apply #'+ (mapcar (lambda (f) (or (plist-get f :added) 0)) files))
        (apply #'+ (mapcar (lambda (f) (or (plist-get f :deleted) 0)) files))))

(defun vc-change--review-key (entry)
  "The key ENTRY's reviewed mark is kept under: its file and its new content,
by object name or, for a file on disk, by fingerprint."
  (cons (plist-get entry :file) (or (plist-get entry :new-oid) (plist-get entry :fingerprint))))

(defun vc-change--reviewed-p (entry)
  "Whether ENTRY is marked reviewed."
  (and vc-change--reviewed (gethash (vc-change--review-key entry) vc-change--reviewed)))

(defun vc-change--header ()
  "This view's header: what is compared, then the totals, then a blank line."
  (let* ((change vc-change--change)
         (files vc-change--files)
         (totals (vc-change--totals files))
         (reviewed (seq-count #'vc-change--reviewed-p files)))
    (concat
     (when-let* ((title (vc-change-title change))) (concat (propertize title 'face 'vc-change-title) "\n"))
     (or (romacs-icon 'branch 'shadow) "") " "
     (vc-change--endpoint-label (vc-change-base change) (cdr (assoc (vc-change-base change) vc-change--ids)))
     (propertize " → " 'face 'shadow)
     (vc-change--endpoint-label (vc-change-target change) (cdr (assoc (vc-change-target change) vc-change--ids)))
     "\n"
     (cond (vc-change--error (propertize vc-change--error 'face 'error))
           ((and (null files) (vc-change-busy-p)) (propertize "Listing the files…" 'face 'shadow))
           ((null files) (propertize "No change" 'face 'shadow))
           (t (concat (format "%d %s  " (length files) (if (cdr files) "files" "file"))
                      (vc-change--counts (car totals) (cdr totals)) "  "
                      (vc-change--bar (car totals) (cdr totals) 20) "  "
                      (or (romacs-icon 'check 'shadow) "") (propertize (format " %d/%d" reviewed (length files)) 'face 'shadow))))
     "\n\n")))

(defun vc-change--path (entry)
  "ENTRY's path as its line shows it, its old one first when it moved."
  (if-let* ((old (plist-get entry :old)))
      (concat (propertize old 'face 'shadow) (propertize " → " 'face 'shadow) (plist-get entry :file))
    (plist-get entry :file)))

(defun vc-change--file-stats (entry largest)
  "ENTRY's counts and a bar as long as its lines are of LARGEST's."
  (let ((added (plist-get entry :added)) (deleted (plist-get entry :deleted)))
    (cond ((plist-get entry :binary) (propertize "binary" 'face 'shadow))
          (added (concat (vc-change--counts added deleted) " "
                         (vc-change--bar added deleted
                                         (max 1 (round (* 10 (/ (+ added deleted) (float (max 1 largest))))))))))))

(defun vc-change--file-heading (entry width largest)
  "ENTRY's heading line: mark, icon, status, path padded to WIDTH, then its
counts and bar (`vc-change--file-stats'); dimmed when marked reviewed."
  (let* ((status (assq (plist-get entry :status) vc-change-status-glyphs))
         (reviewed (vc-change--reviewed-p entry))
         (icon (and (romacs-icons-p 'vc) (romacs-icons-for-file (plist-get entry :file))))
         (path (vc-change--path entry))
         (line (concat (if reviewed (or (romacs-icon 'check) "+") " ") " "
                       (and icon (concat icon " "))
                       (propertize (or (nth 1 status) " ") 'face (nth 2 status)) " "
                       path (make-string (max 1 (- width (string-width path))) ?\s)
                       (vc-change--file-stats entry largest))))
    (when reviewed (add-face-text-property 0 (length line) 'vc-change-reviewed t line))
    line))

(defun vc-change--width (files)
  "The column FILES' counts align to: past the longest path, within reason."
  (min 72 (+ 2 (apply #'max 0 (mapcar (lambda (f) (string-width (vc-change--path f))) files)))))

(defun vc-change--largest (files)
  "The most lines any of FILES changed."
  (apply #'max 1 (mapcar (lambda (f) (+ (or (plist-get f :added) 0) (or (plist-get f :deleted) 0))) files)))

(defun vc-change--replace-header ()
  "Draw the header again, above the file sections."
  (let ((inhibit-read-only t)
        (end (if-let* ((first (car (romacs-sections-roots)))) (marker-position (romacs-section-start first)) (point-max))))
    (save-excursion
      (goto-char (point-min))
      (insert (vc-change--header))
      (delete-region (point) (+ (point) (- end (point-min)))))))

(defun vc-change--render ()
  "Lay the view out again: the header and a folded section per file."
  (let ((inhibit-read-only t)
        (largest (vc-change--largest vc-change--files)))
    (erase-buffer)
    (romacs-sections-reset)
    (setq vc-change--width (vc-change--width vc-change--files))
    (insert (vc-change--header))
    (dolist (entry vc-change--files)
      (romacs-sections-insert (vc-change--file-heading entry vc-change--width largest)
                              :data entry :fill #'vc-change--fetch-patch))
    (goto-char (point-min))))

;;;; Patches

(defun vc-change--hunk-data (header)
  "HEADER, a hunk's @@ line, as (:hunk t :old LINE :new LINE)."
  (if (string-match "\\`@@ -\\([0-9]+\\)\\(?:,[0-9]+\\)? \\+\\([0-9]+\\)" header)
      (list :hunk t :old (string-to-number (match-string 1 header)) :new (string-to-number (match-string 2 header)))
    (list :hunk t :old 1 :new 1)))

(defun vc-change--hunks (start end)
  "The hunks of the patch between START and END in this buffer:
each (HEADER BODY-START . BODY-END), HEADER its @@ line."
  (save-excursion
    (goto-char start)
    (let ((hunks nil))
      (while (re-search-forward "^@@ .*$" end t)
        (let ((header (match-string-no-properties 0))
              (body (min end (1+ (match-end 0)))))
          (when hunks (setcdr (cdar hunks) (match-beginning 0)))
          (push (cons header (cons body end)) hunks)))
      (nreverse hunks))))

(defun vc-change--patch-notes (start end)
  "The lines of a patch with no hunk between START and END, as a binary
file's or a mode change's, its diff, index and file name lines left out."
  (save-excursion
    (goto-char start)
    (let ((notes nil))
      (while (< (point) end)
        (unless (looking-at-p "\\(?:diff\\|index\\|---\\|\\+\\+\\+\\) ")
          (push (buffer-substring-no-properties (point) (min end (line-end-position))) notes))
        (forward-line 1))
      (nreverse notes))))

(defun vc-change--hunk-heading (header)
  "HEADER, a hunk's @@ line, in its faces: the function it names apart."
  (let ((heading (propertize header 'face 'vc-change-hunk-heading)))
    (when (string-match "\\`@@ [^@]* @@ ?" heading)
      (put-text-property (match-end 0) (length heading) 'face 'vc-change-hunk-context heading))
    heading))

(defun vc-change--indent (start end)
  "Show the text between START and END indented under its file's line: a
prefix that is display only, so the text and its patch stay exact."
  (let ((prefix (make-string vc-change-hunk-indent ?\s)))
    (add-text-properties start end (list 'line-prefix prefix 'wrap-prefix prefix))))

(defun vc-change--insert-hunk (out hunk)
  "Insert HUNK, (HEADER BODY-START . BODY-END) of buffer OUT, as a section."
  (let ((start (point)))
    (romacs-sections-insert
     (vc-change--hunk-heading (car hunk))
     :data (vc-change--hunk-data (car hunk))
     :body (lambda ()
             (insert-buffer-substring out (cadr hunk) (cddr hunk))
             (unless (bolp) (insert "\n"))))
    ;; The @@ line's newline too, for its shade to reach across the window.
    (let ((eol (save-excursion (goto-char start) (line-end-position))))
      (put-text-property eol (1+ eol) 'face 'vc-change-hunk-heading))
    (vc-change--indent start (point))))

(defun vc-change--insert-patch (section out start end)
  "Make SECTION's body the patch between START and END of buffer OUT, and a
blank line after it, which folds with it, outside every hunk."
  (let* ((hunks (with-current-buffer out (vc-change--hunks start end)))
         (notes (unless hunks (with-current-buffer out (vc-change--patch-notes start end)))))
    (romacs-sections-fill
     section
     (lambda ()
       (let ((start (point)))
         (dolist (note notes) (insert (propertize note 'face 'shadow) "\n"))
         (vc-change--indent start (point)))
       (dolist (hunk hunks) (vc-change--insert-hunk out hunk))
       (insert "\n")))))

(defun vc-change--insert-error (section error)
  "Make SECTION's body ERROR."
  (romacs-sections-fill section (lambda () (insert (propertize error 'face 'error) "\n"))))

(defun vc-change--fetch-patch (section)
  "Fetch the patch of SECTION's file and make it SECTION's body."
  (vc-change--call 'change-patch
                   (append (vc-change--ends) (list (romacs-section-data section)))
                   (lambda (out error)
                     (if error (vc-change--insert-error section error)
                       (let ((start (with-current-buffer out (point-min)))
                             (end (with-current-buffer out (point-max))))
                         (vc-change--insert-patch section out start end))))))

(defun vc-change--fetch-patches (sections)
  "Fetch every patch in one backend call and give SECTIONS theirs.
A file the call has no patch of, as an untracked one, is fetched alone."
  (vc-change--call 'change-patches (vc-change--ends)
                   (lambda (out spans error)
                     (dolist (section sections)
                       (let ((span (and out (assoc (plist-get (romacs-section-data section) :file) spans))))
                         (cond (span (vc-change--insert-patch section out (cadr span) (cddr span)))
                               (error (vc-change--insert-error section error))
                               (t (vc-change--fetch-patch section))))))))

;;;; Faces and refinement as patches show

(defun vc-change--line-face (char)
  "The face of a patch line starting with CHAR."
  (pcase char (?+ 'diff-added) (?- 'diff-removed) (?\\ 'shadow) (_ 'diff-context)))

(defun vc-change--hunk-p (section)
  "Whether SECTION is a hunk."
  (and section (plist-get (romacs-section-data section) :hunk)))

(defun vc-change--fontify (start end)
  "Face the patch lines between START and END and queue their hunks' refining."
  (save-excursion
    (goto-char start)
    (forward-line 0)
    (with-silent-modifications
      (while (< (point) end)
        (let ((section (romacs-sections-at)))
          (when (and (vc-change--hunk-p section) (not (romacs-sections-heading-p section)))
            (put-text-property (point) (line-beginning-position 2) 'face (vc-change--line-face (char-after)))
            (vc-change--queue-refine section)))
        (forward-line 1)))))

(defun vc-change--queue-refine (hunk)
  "Refine HUNK word by word when Emacs is next idle, unless done or queued."
  (when (and (or vc-change-refine vc-change-syntax) (not (gethash hunk vc-change--refined)))
    (puthash hunk 'queued vc-change--refined)
    (push hunk vc-change--refine-queue)
    (vc-change--refine-later)))

(defun vc-change--refine-later ()
  "Refine the queued hunks when Emacs is next idle."
  (unless vc-change--refine-timer
    (setq vc-change--refine-timer (run-with-idle-timer 0.1 nil #'vc-change--refine (current-buffer)))))

(defvar vc-change--modes (make-hash-table :test #'equal)
  "File names to the major modes their names ask for.")

(defun vc-change--syntax-mode (file)
  "The major mode FILE's name asks for, found once."
  (with-memoization (gethash file vc-change--modes)
    (with-temp-buffer
      (let ((buffer-file-name file) (enable-local-variables nil))
        (delay-mode-hooks (set-auto-mode)))
      major-mode)))

(defconst vc-change--syntax-slice 100
  "Lines a hunk side is colored by at a time: what one idle step costs
stays small however long the hunk is.")

(defvar vc-change--syntax-buffers (make-hash-table :test #'eq)
  "Major modes to the hidden buffer each colors code in, its mode set once.")

(defun vc-change--syntax-buffer (mode)
  "The hidden buffer that colors code as MODE does."
  (let ((buffer (gethash mode vc-change--syntax-buffers)))
    (unless (buffer-live-p buffer)
      (setq buffer (generate-new-buffer (format " *vc-change %s*" mode) t))
      (with-current-buffer buffer
        ;; A mode's own chatter (an indent it cannot guess) is not the view's.
        (let ((enable-local-variables nil) (inhibit-message t) (message-log-max nil))
          (delay-mode-hooks (funcall mode))))
      (puthash mode buffer vc-change--syntax-buffers))
    buffer))

(defun vc-change--syntax-runs (mode texts)
  "The faces MODE colors TEXTS with, joined as lines: for each text, its
runs (FROM TO FACE), FROM and TO within the text."
  (with-current-buffer (vc-change--syntax-buffer mode)
    (let ((inhibit-read-only t) (inhibit-message t) (message-log-max nil))
      (erase-buffer)
      (insert (string-join texts "\n"))
      (font-lock-ensure))
    (goto-char (point-min))
    (mapcar (lambda (_)
              (let ((bol (point)) (eol (line-end-position)) (runs nil))
                (while (< (point) eol)
                  (let ((next (next-single-property-change (point) 'face nil eol)))
                    (when-let* ((face (get-text-property (point) 'face)))
                      (push (list (- (point) bol) (- next bol) face) runs))
                    (goto-char next)))
                (forward-line 1)
                (nreverse runs)))
            texts)))

(defun vc-change--side-slice (hunk marker)
  "From point, the next `vc-change--syntax-slice' lines of HUNK's side whose
lines start with MARKER (+ or -): each (POS TEXT OWN), POS where TEXT
starts, OWN whether the line is MARKER's.  Point ends after them."
  (let ((lines nil) (end (romacs-section-end hunk)))
    (while (and (< (point) end) (< (length lines) vc-change--syntax-slice))
      (when (memq (char-after) (list ?\s marker))
        (push (list (1+ (point)) (buffer-substring-no-properties (1+ (point)) (line-end-position))
                    (eq (char-after) marker))
              lines))
      (forward-line 1))
    (nreverse lines)))

(defun vc-change--syntax-step (job)
  "Color one slice of a hunk's code as its file's mode does, the colors
over the patch faces.  JOB is (syntax HUNK MARKER POS): the slice of the
side whose lines start with MARKER, from POS.  Return the job for the
rest of the hunk, or nil when it is done."
  (pcase-let ((`(syntax ,hunk ,marker ,pos) job))
    (when (and (romacs-sections-live-p hunk) (marker-buffer pos))
      (let ((mode (vc-change--syntax-mode (plist-get (romacs-section-data (romacs-sections-top hunk)) :file))))
        (unless (memq mode '(fundamental-mode nil))
          (goto-char pos)
          (let ((lines (vc-change--side-slice hunk marker)))
            (when (seq-some (lambda (line) (or (nth 2 line) (eq marker ?+))) lines)
              (with-silent-modifications
                (cl-loop for line in lines
                         for runs in (vc-change--syntax-runs mode (mapcar #'cadr lines))
                         when (or (nth 2 line) (eq marker ?+))
                         do (dolist (run runs)
                              (add-face-text-property (+ (car line) (car run)) (+ (car line) (cadr run))
                                                      (nth 2 run))))))
            (cond ((< (point) (romacs-section-end hunk))
                   (list 'syntax hunk marker (set-marker pos (point))))
                  ((eq marker ?+)
                   (list 'syntax hunk ?- (set-marker pos (romacs-section-body hunk))))
                  (t (set-marker pos nil) nil))))))))

(defun vc-change--refine-hunk (hunk)
  "Refine HUNK word by word, if it is still in its view; return the job
that colors its code, if any."
  (puthash hunk t vc-change--refined)
  (when (romacs-sections-live-p hunk)
    (let ((inhibit-read-only t))
      (when vc-change-refine
        (diff--refine-hunk (romacs-section-start hunk) (romacs-section-end hunk) t)))
    (when vc-change-syntax
      (list 'syntax hunk ?+ (copy-marker (romacs-section-body hunk))))))

(defun vc-change--refine (buffer)
  "Refine BUFFER's queued hunks and color their code, the last shown
first, a hunk or a slice of its code at a time, until a key is typed; the
rest wait for the next idle time."
  (when (buffer-live-p buffer)
    (with-current-buffer buffer
      (setq vc-change--refine-timer nil)
      (save-excursion
        (while (and vc-change--refine-queue (not (input-pending-p)))
          (let* ((item (pop vc-change--refine-queue))
                 (next (with-demoted-errors "vc-change refine: %S"
                         (if (eq (car-safe item) 'syntax)
                             (vc-change--syntax-step item)
                           (vc-change--refine-hunk item)))))
            (when next (push next vc-change--refine-queue)))))
      (when vc-change--refine-queue (vc-change--refine-later)))))

;;;; Visiting

(defun vc-change--hunk-line (hunk pos)
  "Where POS in HUNK is: (base . LINE) on a removed line, else (target . LINE)."
  (let ((old (plist-get (romacs-section-data hunk) :old))
        (new (plist-get (romacs-section-data hunk) :new)))
    (if (romacs-sections-heading-p hunk pos)
        (cons 'target new)
      (save-excursion
        (let ((line (progn (goto-char pos) (line-beginning-position))))
          (goto-char (romacs-section-body hunk))
          (while (< (point) line)
            (pcase (char-after)
              (?+ (cl-incf new)) (?- (cl-incf old)) (?\\ nil)
              (_ (cl-incf old) (cl-incf new)))
            (forward-line 1))
          (if (eq (char-after) ?-) (cons 'base old) (cons 'target new)))))))

(defun vc-change--goto (buffer line)
  "Show BUFFER at LINE."
  (pop-to-buffer buffer)
  (goto-char (point-min))
  (forward-line (1- line))
  (set-window-point (selected-window) (point)))

(defun vc-change--show-content (out name path line)
  "Show OUT's text in buffer NAME, as file PATH would be, at LINE."
  (let ((buffer (get-buffer-create name)))
    (with-current-buffer buffer
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert-buffer-substring out))
      (setq default-directory (file-name-directory path))
      (let ((buffer-file-name path)) (set-auto-mode))
      (set-buffer-modified-p nil)
      (setq buffer-read-only t))
    (vc-change--goto buffer line)))

(defun vc-change--visit-revision (endpoint file line)
  "Show FILE as ENDPOINT, a resolved revision or the index, has it, at LINE."
  (let* ((root (vc-change-root vc-change--change))
         (label (if (eq endpoint :index) "index" (vc-change--short endpoint)))
         (name (format "%s.~%s~" file label)))
    ;; Fetched each time: the index changes, and a name may outlive its text.
    (vc-change--call 'change-file-content (list endpoint file)
                     (lambda (out error)
                       (if error (message "%s" error)
                         (vc-change--show-content out name (expand-file-name file root) line))))))

(defun vc-change--visit (entry side line)
  "Show ENTRY's file on SIDE, `base' or `target', of the change, at LINE."
  (let* ((change vc-change--change)
         (endpoint (if (eq side 'base) (car (vc-change--ends)) (cadr (vc-change--ends))))
         (file (if (eq side 'base) (or (plist-get entry :old) (plist-get entry :file)) (plist-get entry :file))))
    (pcase endpoint
      (:worktree (vc-change--goto (find-file-noselect (expand-file-name file (vc-change-root change))) line))
      ('nil (user-error "%s is not in the empty tree" file))
      (_ (vc-change--visit-revision endpoint file line)))))

;;;; Reverting

(defun vc-change--patch-header (entry)
  "The unified diff header of ENTRY's file: its path on the sides it is on,
the null device on the other."
  (let* ((file (plist-get entry :file))
         ;; A path with a space ends at a tab, as diff writes it.
         (tail (if (string-search " " file) "\t" ""))
         (status (plist-get entry :status)))
    (concat "--- " (if (memq status '(added untracked)) "/dev/null" (concat "a/" file tail)) "\n"
            "+++ " (if (eq status 'deleted) "/dev/null" (concat "b/" file tail)) "\n")))

(defun vc-change--patch-of (entry hunk)
  "A new buffer holding the patch of HUNK, a section of ENTRY's in this view."
  (let ((view (current-buffer))
        (patch (generate-new-buffer " *vc-change-patch*" t)))
    (with-current-buffer patch
      (insert (vc-change--patch-header entry))
      (insert-buffer-substring-no-properties view (romacs-section-start hunk) (romacs-section-end hunk)))
    patch))

(defun vc-change--hunk-new-lines (hunk)
  "The lines HUNK's target side has: its context and added lines."
  (save-excursion
    (goto-char (romacs-section-body hunk))
    (let ((lines nil))
      (while (< (point) (romacs-section-end hunk))
        (when (memq (char-after) '(?\s ?+))
          (push (buffer-substring-no-properties (1+ (point)) (line-end-position)) lines))
        (forward-line 1))
      (nreverse lines))))

(defun vc-change--lines-at-p (path start lines)
  "Whether file PATH's lines from line START on are LINES."
  (or (null lines)
      (and (file-readable-p path)
           (with-temp-buffer
             ;; Decoded as patches are: a CR stays at a CRLF line's end.
             (let ((coding-system-for-read 'utf-8-unix)) (insert-file-contents path))
             (forward-line (1- start))
             (cl-every (lambda (line)
                         (prog1 (and (not (eobp))
                                     (string= line (buffer-substring-no-properties (point) (line-end-position))))
                           (forward-line 1)))
                       lines)))))

(defun vc-change--check-disk (change entry &optional hunk)
  "Refuse to revert ENTRY of CHANGE unless its file on disk is as the view
listed it and, with HUNK, has HUNK's target lines where HUNK says:
elsewhere, the backend may take an identical block out instead."
  (let ((path (expand-file-name (plist-get entry :file) (vc-change-root change))))
    (unless (and (equal (plist-get entry :fingerprint) (vc-change--disk-print entry (vc-change-root change)))
                 (or (null hunk)
                     (vc-change--lines-at-p path (plist-get (romacs-section-data hunk) :new)
                                            (vc-change--hunk-new-lines hunk))))
      (user-error "%s changed since; refresh the view" (plist-get entry :file)))))

(defun vc-change--current-p (view change)
  "Whether VIEW still shows CHANGE, not made again for another since."
  (and (buffer-live-p view) (eq (buffer-local-value 'vc-change--change view) change)))

(defun vc-change--reverted (view change error)
  "A revert of CHANGE ended with ERROR, or nil: say so, and refresh VIEW
if it still shows CHANGE."
  (if error
      (message "Not reverted: %s" error)
    (message "Reverted")
    (when (vc-change--current-p view change)
      (with-current-buffer view (vc-change-refresh)))))

(defun vc-change--apply-reverse (view change patch)
  "Take PATCH, a buffer, out of CHANGE's working tree, then refresh VIEW."
  (vc-call-backend (vc-change-backend change) 'apply-patch (vc-change-root change) patch
                   (lambda (error) (vc-change--reverted view change error))
                   :reverse t))

(defun vc-change--revert-file (view change ends entry)
  "Take ENTRY's whole patch between ENDS out of CHANGE's working tree:
renames, modes and binary contents included, then refresh VIEW.  The
patch is dropped if VIEW was made again for another change meanwhile."
  (apply #'vc-call-backend (vc-change-backend change) 'change-patch (vc-change-root change)
         (append ends
                 (list entry
                       (lambda (out error)
                         (cond (error (vc-change--reverted view change error))
                               ((vc-change--current-p view change) (vc-change--apply-reverse view change out))))
                       t))))

(defun vc-change-revert ()
  "Take the hunk at point out of the working tree, or on a file's line its
whole change, after asking; then refresh the view.  It reverts only a
file still as the view listed it, a hunk only where its lines are."
  (interactive nil vc-change-mode)
  (let* ((section (or (romacs-sections-at) (user-error "No file here")))
         (hunk (and (vc-change--hunk-p section) section))
         (entry (romacs-section-data (romacs-sections-top section)))
         (change vc-change--change)
         (ends (vc-change--ends))
         (view (current-buffer)))
    (when (y-or-n-p (format (if hunk "Revert this hunk of %s in the working tree? "
                              "Revert %s in the working tree? ")
                            (plist-get entry :file)))
      (vc-change--check-disk change entry hunk)
      (if (not hunk)
          (vc-change--revert-file view change ends entry)
        (let ((patch (vc-change--patch-of entry hunk)))
          (unwind-protect (vc-change--apply-reverse view change patch)
            (kill-buffer patch)))))))

;;;; Commands

(defun vc-change-visit ()
  "Show the source of the line at point: on a removed line, as the base has
it; else as the target has it, the file itself for the working tree.  On
a file's line, its first line."
  (interactive nil vc-change-mode)
  (let* ((section (or (romacs-sections-at) (user-error "No file here")))
         (entry (romacs-section-data (romacs-sections-top section)))
         (deleted (eq (plist-get entry :status) 'deleted)))
    (pcase-let ((`(,side . ,line) (if (vc-change--hunk-p section)
                                      (vc-change--hunk-line section (point))
                                    (cons 'target 1))))
      (vc-change--visit entry (if deleted 'base side) line))))

(defun vc-change--entry-at-point ()
  "The file section at point, or a user error."
  (romacs-sections-top (or (romacs-sections-at) (user-error "No file here"))))

(defun vc-change--next-unreviewed (from)
  "The first file section after FROM not marked reviewed, wrapping round."
  (let* ((roots (romacs-sections-roots))
         (after (cdr (memq from roots))))
    (seq-find (lambda (s) (not (vc-change--reviewed-p (romacs-section-data s))))
              (append after (seq-take-while (lambda (s) (not (eq s from))) roots)))))

(defun vc-change-next-unreviewed ()
  "Go to the next file not marked reviewed, wrapping round."
  (interactive nil vc-change-mode)
  (let* ((at (and (romacs-sections-at) (vc-change--entry-at-point)))
         (next (if at (vc-change--next-unreviewed at)
                 (seq-find (lambda (s) (not (vc-change--reviewed-p (romacs-section-data s)))) (romacs-sections-roots)))))
    (if next (goto-char (romacs-section-start next)) (message "Every file is reviewed"))))

(defun vc-change-toggle-reviewed ()
  "Mark the file at point reviewed, folding it and going to the next one not
reviewed; on a file marked reviewed, take the mark away."
  (interactive nil vc-change-mode)
  (let* ((section (vc-change--entry-at-point))
         (entry (romacs-section-data section))
         (key (vc-change--review-key entry)))
    (if (gethash key vc-change--reviewed) (remhash key vc-change--reviewed) (puthash key t vc-change--reviewed))
    (romacs-sections-set-heading section (vc-change--file-heading entry vc-change--width (vc-change--largest vc-change--files)))
    (vc-change--replace-header)
    (when (gethash key vc-change--reviewed)
      (romacs-sections-collapse section)
      (if-let* ((next (vc-change--next-unreviewed section)))
          (goto-char (romacs-section-start next))
        (goto-char (romacs-section-start section))))))

(defun vc-change--open-files ()
  "The files whose sections are unfolded."
  (mapcar (lambda (s) (plist-get (romacs-section-data s) :file))
          (seq-remove #'romacs-section-hidden (romacs-sections-roots))))

(defun vc-change--disk-print (entry root)
  "ENTRY's file in ROOT as it is on disk now: its size and time, and
ENTRY's counts."
  (let ((attributes (file-attributes (expand-file-name (plist-get entry :file) root))))
    (list (file-attribute-size attributes) (file-attribute-modification-time attributes)
          (plist-get entry :added) (plist-get entry :deleted))))

(defun vc-change--fingerprint (entry root)
  "ENTRY with a :fingerprint, its file on disk now (`vc-change--disk-print'):
what a revert checks, and a working-tree file's reviewed mark is kept by."
  (append entry (list :fingerprint (vc-change--disk-print entry root))))

(defun vc-change--files-arrived (files error)
  "Show FILES, or ERROR; unfold the files kept open and go back to the one
point was on (`vc-change--keep')."
  (let ((root (vc-change-root vc-change--change)))
    (setq vc-change--files (mapcar (lambda (entry) (vc-change--fingerprint entry root)) files)
          vc-change--error error))
  (vc-change--render)
  (pcase-let ((`(,open . ,at) vc-change--keep)
              (sections (romacs-sections-roots)))
    (when-let* ((reopen (seq-filter (lambda (s) (member (plist-get (romacs-section-data s) :file) open)) sections)))
      (romacs-sections-expand-all reopen))
    (when-let* ((back (seq-find (lambda (s) (equal (plist-get (romacs-section-data s) :file) at)) sections)))
      (goto-char (romacs-section-start back)))))

(defun vc-change--list-files ()
  "List the files between this refresh's resolved endpoints."
  (vc-change--call 'change-files (vc-change--ends) #'vc-change--files-arrived))

(defun vc-change--resolve (revisions)
  "Name REVISIONS by their object names, then list the files between them:
the whole refresh sees one state of the repository, however its refs move."
  (vc-change--call 'change-resolve (list revisions)
                   (lambda (ids error)
                     (let ((missing (cl-loop for rev in revisions for id in ids unless id return rev)))
                       (setq vc-change--ids (cl-mapcar #'cons revisions ids))
                       (cond (error (vc-change--files-arrived nil error))
                             ((or missing (< (length ids) (length revisions)))
                              (vc-change--files-arrived nil (format "No revision %s" (or missing ""))))
                             (t (vc-change--replace-header) (vc-change--list-files)))))))

(defun vc-change-refresh ()
  "List the change's files again, keeping the unfolded ones unfolded."
  (interactive nil vc-change-mode)
  (let* ((change vc-change--change)
         (revisions (seq-filter #'stringp (list (vc-change-base change) (vc-change-target change)))))
    ;; While the files are still coming, what to restore is the last one.
    (when (romacs-sections-roots)
      (setq vc-change--keep
            (cons (vc-change--open-files)
                  (and (romacs-sections-at) (plist-get (romacs-section-data (vc-change--entry-at-point)) :file)))))
    (vc-change--stop)
    (setq vc-change--files nil vc-change--error nil vc-change--ids nil vc-change--refine-queue nil
          vc-change--refined (make-hash-table :test #'eq :weakness 'key))
    (if revisions (vc-change--resolve revisions) (vc-change--list-files))
    (vc-change--render)))

(defun vc-change--filter-substring (beg end &optional delete)
  "The text between BEG and END, as copying takes it: without the view's
display-only indentation (`buffer-substring--filter' with DELETE)."
  (let ((text (buffer-substring--filter beg end delete)))
    (remove-list-of-text-properties 0 (length text) '(line-prefix wrap-prefix) text)
    text))

(defun vc-change--hints ()
  "The header line: the view's commands and the keys running them."
  (concat " " (romacs-key-hints '((romacs-sections-toggle . "fold") (romacs-sections-toggle-all . "fold all")
                                  (vc-change-visit . "visit") (vc-change-revert . "revert")
                                  (vc-change-toggle-reviewed . "reviewed")
                                  (vc-change-next-unreviewed . "next unreviewed") (vc-change-refresh . "refresh"))
                                'shadow)))

(defvar-keymap vc-change-mode-map
  :doc "Keys of `vc-change-mode': visit, mark reviewed, refresh."
  :parent romacs-sections-mode-map
  "RET" #'vc-change-visit
  "g" #'vc-change-refresh
  "k" #'vc-change-revert
  "v" #'vc-change-toggle-reviewed
  "N" #'vc-change-next-unreviewed)

(define-derived-mode vc-change-mode romacs-sections-mode "Change"
  "A change between two states of a repository: a folded section per file.
\\{vc-change-mode-map}"
  (setq-local romacs-sections-fill-many-function #'vc-change--fetch-patches)
  (setq-local revert-buffer-function (lambda (&rest _) (vc-change-refresh)))
  (setq-local filter-buffer-substring-function #'vc-change--filter-substring)
  (setq vc-change--reviewed (make-hash-table :test #'equal)
        vc-change--refined (make-hash-table :test #'eq :weakness 'key))
  (setq header-line-format '(:eval (vc-change--hints)))
  (jit-lock-register #'vc-change--fontify)
  (add-hook 'kill-buffer-hook #'vc-change--stop nil t)
  ;; The view made again in its buffer for another change.
  (add-hook 'change-major-mode-hook #'vc-change--stop nil t))

;;;; Entry points

(defun vc-change--buffer-name (change)
  "The name of CHANGE's view: its title or endpoints, and its root."
  (format "*change: %s %s*"
          (or (vc-change-title change)
              (format "%s..%s"
                      (vc-change--name-endpoint (vc-change-base change))
                      (vc-change--name-endpoint (vc-change-target change))))
          (abbreviate-file-name (directory-file-name (vc-change-root change)))))

(defun vc-change--name-endpoint (endpoint)
  "ENDPOINT, short, for a buffer name."
  (pcase endpoint
    ('nil "empty") (:index "index") (:worktree "worktree")
    (_ (if (string-match-p "\\`[0-9a-f]\\{13,\\}\\'" endpoint) (vc-change--short endpoint) endpoint))))

(defun vc-change--same-p (a b)
  "Whether changes A and B compare the same endpoints in the same root."
  (and a (equal (list (vc-change-root a) (vc-change-base a) (vc-change-target a))
                (list (vc-change-root b) (vc-change-base b) (vc-change-target b)))))

;;;###autoload
(defun vc-change-show (root base target &optional title)
  "Show the change from BASE to TARGET in the worktree ROOT and return its view.
BASE and TARGET are each a revision, `:index' or `:worktree'; BASE nil
is the empty tree.  TITLE names the view.  A view of the same change is
shown as it is; `vc-change-refresh' lists its files again."
  (let* ((root (file-name-as-directory (expand-file-name root)))
         (change (vc-change--make :root root :base base :target target :title title
                                  :backend (or (vc-responsible-backend root t)
                                               (user-error "%s is under no version control" root))))
         (buffer (get-buffer-create (vc-change--buffer-name change))))
    (with-current-buffer buffer
      (unless (and (derived-mode-p 'vc-change-mode) (vc-change--same-p vc-change--change change))
        (vc-change-mode)
        (setq vc-change--change change default-directory root)
        (vc-change-refresh)))
    (pop-to-buffer buffer)
    buffer))

(defun vc-change--root ()
  "The repository root of `default-directory', or a user error."
  (let ((backend (vc-responsible-backend default-directory t)))
    (or (and backend (vc-call-backend backend 'root default-directory))
        (user-error "Not in a version-controlled directory"))))

(defvar vc-change-revision-history nil
  "Revisions read for change views.")

(defun vc-change--read-revision (prompt root)
  "Read a revision of ROOT with PROMPT, completing its names.
The names come from the backend as the prompt shows, without waiting."
  (let* ((names nil)
         (stop (vc-call-backend (vc-responsible-backend root) 'change-revisions root
                                (lambda (list _error) (setq names list)))))
    (unwind-protect
        (completing-read prompt (lambda (string predicate action)
                                  (complete-with-action action names string predicate))
                         nil nil nil 'vc-change-revision-history)
      (vc-change-cancel stop))))

;;;###autoload
(defun vc-change-show-revision (revision)
  "Show what REVISION changed from its first parent.
Interactively, the revision at point in a log, else one read."
  (interactive (list (or (and (derived-mode-p 'log-view-mode) (log-view-current-tag))
                         (vc-change--read-revision "Show revision: " (vc-change--root)))))
  (let* ((root (vc-change--root))
         (backend (vc-responsible-backend root)))
    (vc-call-backend backend 'change-parent root revision
                     (lambda (ids error)
                       (cond (error (message "%s" error))
                             ((null (car ids)) (message "No revision %s" revision))
                             (t (vc-change-show root (cadr ids) (car ids)
                                                (format "%s %s" revision (vc-change--short (car ids))))))))))

;;;###autoload
(defun vc-change-show-range (base target)
  "Show the change from revision BASE to revision TARGET."
  (interactive (let* ((root (vc-change--root))
                      (base (vc-change--read-revision "Show change from revision: " root)))
                 (list base (vc-change--read-revision (format "Show change from %s to revision: " base) root))))
  (vc-change-show (vc-change--root) base target))

;;;###autoload
(defun vc-change-show-worktree ()
  "Show the working tree's change from the revision it was checked out from."
  (interactive)
  (let ((root (vc-change--root)))
    (vc-change-show root (vc-call-backend (vc-responsible-backend root) 'change-head-revision) :worktree)))

(provide 'vc-change)
;;; vc-change.el ends here
