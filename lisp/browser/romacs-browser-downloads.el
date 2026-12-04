;;; romacs-browser-downloads.el --- The browser's downloads  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Where a page's download goes, and what became of it.  A download is
;; saved under a fresh name in `romacs-browser-download-directory', or
;; where the user says when `romacs-browser-download-prompt' is set.
;; `romacs-browser-downloads' holds the session's downloads, newest
;; first; the echo area says when one starts and ends, and a browser
;; buffer's mode line shows the active ones' progress.  Commands cancel
;; one, visit a finished one, or show one in Dired.

;;; Code:

(require 'seq)
(require 'romacs-browser)

(defcustom romacs-browser-download-directory "~/Downloads/"
  "Directory the browser saves downloads in, made when missing."
  :type 'directory
  :group 'romacs-browser)

(defcustom romacs-browser-download-prompt nil
  "Non-nil means ask where to save each download.
Nil saves it in `romacs-browser-download-directory' under the name the
site suggests, made unique."
  :type 'boolean
  :group 'romacs-browser)

(defface romacs-browser-downloads-progress
  '((t :inherit shadow))
  "Face of a download's progress in the mode line and the echo area."
  :group 'romacs-browser)

(defface romacs-browser-downloads-done
  '((t :inherit success))
  "Face of a download that completed."
  :group 'romacs-browser)

(defface romacs-browser-downloads-failed
  '((t :inherit error))
  "Face of a download that was canceled or interrupted."
  :group 'romacs-browser)

(defvar romacs-browser-downloads nil
  "The session's downloads, newest first.
Each is a `download' event's plist with :page added: (:download ID
:status STATUS :url URL :path PATH :received N :total N :speed N :page
PAGE), STATUS one of `progress', `paused', `complete', `canceled' or
`interrupted', :total -1 when unknown.")

(defun romacs-browser-downloads--fresh-name (dir name)
  "A file named NAME in DIR that does not exist yet: NAME, else NAME with
\" (N)\" before its extension, N counting from 1."
  (let* ((name (if (string-empty-p (or name "")) "download" (file-name-nondirectory name)))
         (base (file-name-sans-extension name))
         (ext (file-name-extension name t))
         (file (expand-file-name name dir))
         (n 0))
    (while (file-exists-p file)
      (setq n (1+ n)
            file (expand-file-name (format "%s (%d)%s" base n ext) dir)))
    file))

;;;###autoload
(defun romacs-browser-downloads-destination (plist)
  "The file to save the download PLIST asks about (a `download' prompt's):
a fresh file for its :name in `romacs-browser-download-directory', made
when missing, or the file the user names when
`romacs-browser-download-prompt' is set."
  (let* ((dir (file-name-as-directory (expand-file-name romacs-browser-download-directory)))
         (file (romacs-browser-downloads--fresh-name dir (plist-get plist :name))))
    (if romacs-browser-download-prompt
        (expand-file-name (read-file-name (format "Save %s as: " (plist-get plist :name)) dir nil nil
                                          (file-name-nondirectory file)))
      (make-directory dir t)
      file)))

(defun romacs-browser-downloads--find (id)
  "The download ID in `romacs-browser-downloads', or nil."
  (seq-find (lambda (download) (eql (plist-get download :download) id)) romacs-browser-downloads))

(defun romacs-browser-downloads--ended-p (download)
  "Whether DOWNLOAD has ended: completed, canceled or interrupted."
  (memq (plist-get download :status) '(complete canceled interrupted)))

(defun romacs-browser-downloads--percent (download)
  "DOWNLOAD's progress in percent, or nil when its size is unknown."
  (let ((total (plist-get download :total)))
    (and (natnump total) (> total 0) (/ (* 100 (plist-get download :received)) total))))

(defun romacs-browser-downloads--describe (download)
  "One line saying what DOWNLOAD is and where it stands, in its status's face."
  (let ((name (file-name-nondirectory (or (plist-get download :path) "")))
        (status (plist-get download :status))
        (percent (romacs-browser-downloads--percent download)))
    (concat (if (string-empty-p name) (plist-get download :url) name) " "
            (pcase status
              ('complete (propertize "done" 'face 'romacs-browser-downloads-done))
              ((or 'canceled 'interrupted) (propertize (symbol-name status) 'face 'romacs-browser-downloads-failed))
              (_ (propertize (if percent (format "%d%%" percent) (file-size-human-readable (plist-get download :received)))
                             'face 'romacs-browser-downloads-progress))))))

;;;###autoload
(defun romacs-browser-downloads-update (page plist)
  "Record PAGE's download change PLIST, a `download' event's, in
`romacs-browser-downloads', and say when a download starts or ends."
  (let* ((id (plist-get plist :download))
         (known (romacs-browser-downloads--find id))
         (download (append plist (list :page page))))
    (setq romacs-browser-downloads
          (cons download (delq known romacs-browser-downloads)))
    (when (or (not known) (and (romacs-browser-downloads--ended-p download)
                               (not (romacs-browser-downloads--ended-p known))))
      (message "Download: %s" (romacs-browser-downloads--describe download)))
    (force-mode-line-update t)))

(defun romacs-browser-downloads--active ()
  "The downloads that have not ended, newest first."
  (seq-remove #'romacs-browser-downloads--ended-p romacs-browser-downloads))

(defun romacs-browser-downloads-badge ()
  "The mode line's word of the active downloads: their count and the
newest one's progress, or the empty string when none runs."
  (let ((active (romacs-browser-downloads--active)))
    (if (null active)
        ""
      (let ((percent (romacs-browser-downloads--percent (car active))))
        (propertize (format " ↓%d%s" (length active) (if percent (format " %d%%" percent) ""))
                    'face 'romacs-browser-downloads-progress)))))

(defun romacs-browser-downloads--read (prompt keep)
  "Read with PROMPT one of the downloads KEEP accepts, by its description;
its plist.  Signals a user error when there is none."
  (let* ((choices (mapcar (lambda (download)
                            (cons (format "%d %s" (plist-get download :download)
                                          (substring-no-properties (romacs-browser-downloads--describe download)))
                                  download))
                          (seq-filter keep romacs-browser-downloads))))
    (unless choices (user-error "No such download"))
    (cdr (assoc (completing-read prompt choices nil t nil nil (caar choices)) choices))))

;;;###autoload
(defun romacs-browser-download-cancel (download)
  "Cancel DOWNLOAD, read among the active ones."
  (interactive (list (romacs-browser-downloads--read "Cancel download: " (lambda (d) (not (romacs-browser-downloads--ended-p d))))))
  (romacs-browser-download-action (plist-get download :download) 'cancel))

;;;###autoload
(defun romacs-browser-download-open (download)
  "Visit DOWNLOAD's file, read among the completed downloads."
  (interactive (list (romacs-browser-downloads--read "Open download: " (lambda (d) (eq (plist-get d :status) 'complete)))))
  (find-file (plist-get download :path)))

;;;###autoload
(defun romacs-browser-download-dired (download)
  "Show DOWNLOAD's file in Dired, read among the downloads with a file."
  (interactive (list (romacs-browser-downloads--read "Show download: " (lambda (d) (not (string-empty-p (plist-get d :path)))))))
  (dired-jump nil (plist-get download :path)))

;;;###autoload
(defun romacs-browser-downloads-status ()
  "Say in the echo area how each of the session's downloads stands."
  (interactive)
  (message "%s" (if romacs-browser-downloads
                    (mapconcat #'romacs-browser-downloads--describe romacs-browser-downloads "\n")
                  "No downloads")))

(provide 'romacs-browser-downloads)
;;; romacs-browser-downloads.el ends here
