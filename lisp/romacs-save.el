;;; romacs-save.el --- Save a buffer by replacement -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; A temporary output needs the visited name to select file handlers.
;; Only the rename installs those bytes.  A callback in either operation
;; can wait, edit the buffer, or even save it again.
;;
;; On Windows the old file is replaced (`romacs-replace-file'), which
;; keeps its access rules, marks and named streams, and it may become the
;; backup then, not before.

;;; Code:

(defvar romacs--pending-visit nil
  "Temporary output and source buffer for a save by replacement.
When bound to (TEMP BUFFER), `write-region' records its visit and the
buffer modification tick as the tail of this list.  A nested save that
installed the same buffer records (installed VISIT FILE CODING) there.")

(defvar romacs-save--backup nil
  "The backup that installing the text is still to make, on Windows, or nil.
`backup-buffer' leaves the old file in place to become it.")

(defun romacs-save--modes (file)
  "Return the attributes to keep when FILE is replaced."
  (list (or (file-modes file) (logand ?\666 (default-file-modes)))
        (with-demoted-errors "Error getting extended attributes: %s"
          (file-extended-attributes file))
        file))

(defun romacs-save--stage (temp file)
  "Write this buffer to TEMP for FILE and return its visit, tick and coding."
  (let ((romacs--pending-visit (list temp (current-buffer)))
        (old-time (visited-file-modtime)))
    (unwind-protect
        (progn
          (clear-visited-file-modtime)
          (write-region nil nil temp nil file buffer-file-truename)
          (cons (cddr romacs--pending-visit) last-coding-system-used))
      (when (and (equal buffer-file-name file)
                 (or (null (cddr romacs--pending-visit))
                     (eql (caddr romacs--pending-visit) (romacs--file-visit-id))))
        (set-visited-file-modtime old-time)))))

(defun romacs-save--replaces-p (file)
  "Return non-nil if FILE is saved by Windows's replacement, not a rename.
A link that a save keeps is asked about by the file it leads to.
A name that a file name handler serves is renamed by the handler, as on
any other system.  Where the old file is to become the backup it is not:
the replacement refuses such a name and leaves the file as it was, and
`basic-save-buffer-2' then copies the backup and saves again."
  (and (eq system-type 'windows-nt)
       (fboundp 'romacs-replace-file)
       (not (file-remote-p file))
       (or romacs-save--backup
           (not (find-file-name-handler
                 (if file-preserve-symlinks-on-save (file-chase-links file) file)
                 'rename-file)))))

(defun romacs-save--move (temp target read-only-ok)
  "Give TEMP the name TARGET, over any file there.
On Windows TARGET keeps its access rules, marks and named streams, or a
new one gets its directory's; the old file becomes the backup, if one is
due, and READ-ONLY-OK lets it be read-only.  Return nil, or the error of
a replacement that failed with TEMP's text already at TARGET."
  (if (not (romacs-save--replaces-p target))
      (progn (rename-file temp target t) nil)
    (condition-case err
        (let ((left (romacs-replace-file temp target romacs-save--backup
                                         read-only-ok)))
          (setq romacs-save--backup nil)
          (when left
            (message "The old text of %s is left in %s" target left))
          nil)
      (error
       ;; What is at TARGET's name ends the error's data.  The backup is
       ;; to be made again where the old file is as it was, not where it
       ;; may be at the backup's name.
       (let ((what (car (last err))))
         (when (memq what '(replaced elsewhere))
           (setq romacs-save--backup nil))
         ;; The old file and the buffer's text are whole: nothing to recover.
         (when (eq what 'unchanged)
           (ignore-errors (delete-file temp)))
         (if (eq what 'replaced) err (signal (car err) (cdr err))))))))

(defun romacs-save--install (pending temp file &optional read-only-ok)
  "Install TEMP at FILE if the PENDING write still owns this visit.
READ-ONLY-OK is as `romacs-save--move' takes it."
  (let* ((stamp (car pending))
         (late nil)
         (target (if (and file-preserve-symlinks-on-save (file-symlink-p file))
                     (file-chase-links file)
                   file))
         (time (file-attribute-modification-time (file-attributes temp))))
    (unless (and stamp time (equal buffer-file-name file))
      (error "File changed during save of %s" file))
    (cond
     ((eql (car stamp) (romacs--file-visit-id))
      (setq late (romacs-save--move temp target read-only-ok))
      (unless (equal buffer-file-name file)
        (error "Buffer changed files during save of %s" file))
      (set-visited-file-modtime time)
      ;; A handler may still have the destination locked.  Recheck
      ;; after unlocking since the unlock can run arbitrary Lisp.
      (when (= (cdr stamp) (buffer-modified-tick)) (unlock-buffer))
      (unless (and (equal buffer-file-name file) (= (car stamp) (romacs--file-visit-id)))
        ;; A nested save can have marked newer text clean just before
        ;; the older rename replaced its output.
        (restore-buffer-modified-p t)
        (error "Buffer changed visits during save of %s" file))
      (when (= (cdr stamp) (buffer-modified-tick))
        (let ((inhibit-modification-hooks t))
          (set-buffer-modified-p nil)))
      (unless (or save-silently noninteractive) (message "Wrote %s" file))
      (setq last-coding-system-used (cdr pending)))
     ((and (eq (car stamp) 'installed)
           (equal (nth 2 stamp) file)
           (eql (cadr stamp) (romacs--file-visit-id))
           (not (buffer-modified-p))
           (verify-visited-file-modtime))
      (delete-file temp)
      (setq last-coding-system-used (nth 3 stamp)))
     (t
      ;; An indirect buffer can mark the shared text clean by visiting
      ;; a different file.  Its visit says nothing about FILE.
      (restore-buffer-modified-p t)
      (error "Buffer changed visits during save of %s" file)))
    (when (eq (cadr romacs--pending-visit) (current-buffer))
      (setcdr (cdr romacs--pending-visit)
              (if (eq (car stamp) 'installed)
                  stamp
                (list 'installed (car stamp) file (cdr pending)))))
    ;; The text is saved, but something after it failed.
    (when late (signal (car late) (cdr late)))))

(defun romacs-save-by-rename (modes &optional read-only-ok)
  "Replace the visited file and return MODES or the attributes to restore.
On Windows the replacement restores them itself, which a fourth element
`replace' says; it also makes the backup when MODES has that element, the
third being its name and the fifth the old versions to delete then.
READ-ONLY-OK lets it replace a read-only file."
  (let* ((file (copy-sequence buffer-file-name))
         (backup (and (eq (nth 3 modes) 'replace) (nth 2 modes)))
         (romacs-save--backup backup))
    (unwind-protect
        (let* ((temp (make-temp-file (concat file ".tmp")))
               (pending (romacs-save--stage temp file))
               (attributes (or modes (romacs-save--modes file))))
          (romacs-save--install pending temp file read-only-ok)
          ;; The backup is made: the old versions go.
          (when (and backup (null romacs-save--backup))
            (dolist (old (nth 4 modes))
              (condition-case nil (delete-file old)
                (file-error nil))))
          (if (romacs-save--replaces-p file)
              (append (take 3 attributes) '(replace))
            attributes))
      ;; No backup was made, so the next save is to make it.
      (when romacs-save--backup (setq buffer-backed-up nil))
      ;; Keep the temporary file for recovery if installation failed.
      (when (and (buffer-modified-p) (equal buffer-file-name file))
        (with-demoted-errors "Cannot restore file lock: %s" (lock-buffer))))))

(provide 'romacs-save)
;;; romacs-save.el ends here
