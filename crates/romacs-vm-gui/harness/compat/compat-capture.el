;;; compat-capture.el --- A journey's end state, for tools/compat  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; `compat-capture' returns what a compatibility journey compares between
;; two builds: every live buffer's name, mode, text (its hash and its head),
;; point, mark and modified flag; the window tree with each window's buffer,
;; point and start; the head of the kill ring; the echo area and the
;; minibuffer; and the files under the private HOME.  It reads state only.
;; Paths under HOME read as "~", and a position or size counts the text
;; so read, so a longer path to the private HOME moves no position.  Buffers whose text is a log of the
;; session rather than the journey's result (*Messages*, the probe's) and
;; the session's own state files are left out: they vary between two runs
;; of one build.

;;; Code:

(defvar compat-capture-text-head 2000
  "Most characters of a buffer's text a capture keeps beside its hash.")

(defvar compat-capture-skip-buffers
  '("*Messages*" "*Compile-Log*" "*Warnings*" "*romacs-diagnostics*")
  "Buffers whose text a capture leaves out: logs of the session.")

(defvar compat-capture-skip-files
  (concat "\\`\\(?:\\.cache\\|\\.local\\|mailroot\\|\\.config/romacs/\\(?:init\\.el\\|history\\|places\\.eld"
          "\\|recentf\\.eld\\|eshell\\|auto-save\\|backups\\|transient\\|tramp\\|sessions\\|agents\\|jabber\\)\\)"
          "\\(?:/\\|\\'\\)"
          "\\|\\(?:\\`\\|/\\)\\(?:#[^/]*#\\|\\.#[^/]*\\)\\'"
          "\\|\\(?:\\`\\|/\\)\\.\\(?:git\\|notmuch\\)/"
          "\\|\\.\\(?:db\\|sqlite\\)\\(?:-shm\\|-wal\\|-journal\\)?\\'")
  "Files under HOME, relative, that a capture leaves out: caches, the
session's own state, auto-save and lock files, the fixture mail store and
its configuration (notmuch renames its files as it syncs flags), and the binary stores of
git, notmuch and SQLite, which differ byte for byte between two runs
that show the same thing.")

(defvar compat-capture-volatile nil
  "Regexps for text a journey shows that the clock decides (a turn's
time, a next review's date): each match reads as <volatile> before a
buffer's text is hashed.")

(defvar compat-capture-ignore nil
  "Regexps for text a journey leaves out of the comparison: each match is
removed before a buffer's text is hashed and its positions counted.")

(defconst compat-capture--uuid
  "[0-9a-f]\\{8\\}-[0-9a-f]\\{4\\}-[0-9a-f]\\{4\\}-[0-9a-f]\\{4\\}-[0-9a-f]\\{12\\}"
  "A UUID, random in every run.")

(defun compat-capture--steady (text)
  "TEXT as two runs of one build show it alike: the private HOME as ~/,
UUIDs as <uuid>, the matches of `compat-capture-volatile' replaced and
those of `compat-capture-ignore' removed."
  (setq text (replace-regexp-in-string compat-capture--uuid "<uuid>"
                                       (compat-capture--home text) t t))
  (dolist (regexp compat-capture-ignore)
    (setq text (replace-regexp-in-string regexp "" text t t)))
  (dolist (regexp compat-capture-volatile text)
    (setq text (replace-regexp-in-string regexp "<volatile>" text t t))))

(defun compat-capture--home (string)
  (let ((home (file-name-as-directory (expand-file-name "~"))))
    (replace-regexp-in-string (regexp-quote home) "~/" string t t)))

(defun compat-capture--at (position)
  "POSITION in the current buffer (widened) as a position in its steady text."
  (and position
       (1+ (length (compat-capture--steady (buffer-substring-no-properties (point-min) position))))))

(defun compat-capture--buffer (buffer)
  (with-current-buffer buffer
    (save-restriction
      (widen)
      (let ((text (compat-capture--steady (buffer-substring-no-properties (point-min) (point-max)))))
        (list :name (compat-capture--steady (buffer-name))
              :mode (symbol-name major-mode)
              :size (length text)
              :hash (secure-hash 'sha1 (encode-coding-string text 'utf-8-emacs))
              :head (substring text 0 (min (length text) compat-capture-text-head))
              :point (compat-capture--at (point))
              :mark (compat-capture--at (mark t))
              :mark-active (and mark-active t)
              :modified (and (buffer-modified-p) t)
              :file (and buffer-file-name (compat-capture--steady buffer-file-name)))))))

(defun compat-capture--window-at (window position)
  "POSITION in WINDOW's buffer as `compat-capture--at' counts it."
  (with-current-buffer (window-buffer window)
    (save-restriction (widen) (compat-capture--at position))))

(defun compat-capture--window (window)
  (list :buffer (compat-capture--steady (buffer-name (window-buffer window)))
        :point (compat-capture--window-at window (window-point window))
        :start (compat-capture--window-at window (window-start window))
        :lines (window-total-height window)
        :columns (window-total-width window)
        :selected (eq window (selected-window))))

(defun compat-capture--tree (tree)
  (if (windowp tree)
      (compat-capture--window tree)
    (cons (if (car tree) 'above-below 'side-by-side)
          (mapcar #'compat-capture--tree (cddr tree)))))

(defun compat-capture--files ()
  (let* ((home (file-name-as-directory (expand-file-name "~")))
         (files (directory-files-recursively home "" nil
                                             (lambda (dir)
                                               (not (string-match-p compat-capture-skip-files
                                                                    (file-relative-name dir home)))))))
    (delq nil
          (mapcar (lambda (file)
                    (let ((relative (file-relative-name file home)))
                      (unless (or (string-match-p compat-capture-skip-files relative)
                                  (file-symlink-p file))
                        (with-temp-buffer
                          (set-buffer-multibyte nil)
                          (insert-file-contents-literally file)
                          (let ((text (compat-capture--steady
                                       (decode-coding-string (buffer-string) 'utf-8))))
                            (list relative
                                  (secure-hash 'sha1 (encode-coding-string text 'utf-8-emacs))
                                  (substring text 0 (min (length text) 400))))))))
                  (sort files #'string<)))))

(defun compat-capture--minibuffer ()
  (let ((window (active-minibuffer-window)))
    (and window
         (with-current-buffer (window-buffer window)
           (list :depth (minibuffer-depth)
                 :prompt (minibuffer-prompt)
                 :contents (minibuffer-contents-no-properties))))))

(defun compat-capture ()
  "The end state of a journey: buffers, windows, kill ring, echo area, files."
  (list :buffers (mapcar #'compat-capture--buffer
                         (sort (seq-remove (lambda (buffer)
                                             (let ((name (buffer-name buffer)))
                                               (or (string-prefix-p " " name)
                                                   (member name compat-capture-skip-buffers))))
                                           (buffer-list))
                               (lambda (a b) (string< (buffer-name a) (buffer-name b)))))
        :selected (compat-capture--steady (buffer-name (window-buffer (selected-window))))
        :windows (compat-capture--tree (car (window-tree)))
        :kill (and kill-ring (compat-capture--steady (substring-no-properties (car kill-ring))))
        :echo (let ((message (current-message))) (and message (compat-capture--steady (substring-no-properties message))))
        :minibuffer (compat-capture--minibuffer)
        :files (compat-capture--files)))

(provide 'compat-capture)
;;; compat-capture.el ends here
