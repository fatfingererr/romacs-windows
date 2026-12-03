;;; romacs-markdown-code.el --- A Markdown code block as code -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; A fenced code block's code, worked on as its language's code, as Org
;; works on a src block.  romacs-markdown.el finds the block
;; (`romacs-markdown-code-at') and the mode its language names.
;;
;; - `romacs-markdown-code-open' shows a block's code in a new buffer of
;;   its language's mode: a copy (an agent's reply), or an edit that
;;   C-c ' or C-c C-c writes back into the block and C-c C-k drops
;;   (`romacs-markdown-edit-code').
;; - `romacs-markdown-indent' indents a line of a block's code as its
;;   language does, and is `indent-for-tab-command' elsewhere.

;;; Code:

(require 'romacs-markdown)

;;; Opening and editing

(defvar sh-set-shell-hook)

(defvar-local romacs-markdown-code--source nil
  "Where this buffer's code goes back to, (BEG END PREFIX): markers
around the lines of the block's code in its Markdown buffer, and the
prefix those lines are written after there.  Nil for a copy.  It
outlives a change of major mode.")
(put 'romacs-markdown-code--source 'permanent-local t)

(defun romacs-markdown-code--buffer (code)
  "A new buffer holding CODE's code, a block of the current buffer, in its
language's mode, the mode's hooks run."
  (let ((text (romacs-markdown-code-text code))
        (mode (romacs-markdown-code-mode (plist-get code :language)))
        (buffer (generate-new-buffer (format "*%s: %s code*" (buffer-name) (or (plist-get code :language) "plain")))))
    (with-current-buffer buffer
      (let ((buffer-undo-list t)) (insert text))
      (funcall mode)
      (set-buffer-modified-p nil)
      (goto-char (point-min)))
    buffer))

(defun romacs-markdown-code--offset (code pos)
  "How far into CODE's code, as `romacs-markdown-code-text' gives it, POS
of the current buffer is."
  (pcase-let ((`(,beg . ,end) (plist-get code :body)))
    (length (romacs-markdown--unprefixed (buffer-substring-no-properties beg (max beg (min pos end)))
                                         (plist-get code :prefix)))))

(defun romacs-markdown-code-open (code &optional pos)
  "Show CODE's code, a block of the current buffer, in a new buffer of its
language's mode, point where POS is in the block, and return the buffer.
A copy: what is done there stays there."
  (let ((offset (romacs-markdown-code--offset code (or pos (point))))
        (buffer (romacs-markdown-code--buffer code)))
    (pop-to-buffer buffer)
    (goto-char (min (point-max) (1+ offset)))
    buffer))

(defvar-keymap romacs-markdown-code-edit-mode-map
  :doc "Keys of a code block's code being edited."
  "C-c '" #'romacs-markdown-code-finish
  "C-c C-c" #'romacs-markdown-code-finish
  "C-c C-k" #'romacs-markdown-code-abort)

(define-minor-mode romacs-markdown-code-edit-mode
  "A Markdown code block's code, edited in its language's mode.
\\<romacs-markdown-code-edit-mode-map>
\\[romacs-markdown-code-finish] writes it back into the block,
\\[romacs-markdown-code-abort] drops it.

\\{romacs-markdown-code-edit-mode-map}"
  :lighter " Code"
  (if (not romacs-markdown-code-edit-mode)
      (kill-local-variable 'header-line-format)
    (add-hook 'kill-buffer-hook #'romacs-markdown-code--release nil t)
    (setq-local header-line-format
                (substitute-command-keys
                 "\\<romacs-markdown-code-edit-mode-map>Code block: \\[romacs-markdown-code-finish] writes it back, \\[romacs-markdown-code-abort] drops it"))))
;; Its keys stay through a change of major mode, as its source does.
(put 'romacs-markdown-code-edit-mode 'permanent-local t)

(defun romacs-markdown-code--release ()
  "Let go of this buffer's markers in its block's buffer."
  (dolist (marker romacs-markdown-code--source) (when (markerp marker) (set-marker marker nil))))
(put 'romacs-markdown-code--release 'permanent-local-hook t)

(defun romacs-markdown-code--editing (beg)
  "The live buffer that edits the block whose code starts at BEG of the
current buffer, or nil."
  (let ((source (current-buffer)))
    (seq-find (lambda (buffer)
                (when-let* ((at (car (buffer-local-value 'romacs-markdown-code--source buffer))))
                  (and (eq (marker-buffer at) source) (= at beg))))
              (buffer-list))))

(defun romacs-markdown-edit-code ()
  "Edit the code of the fenced block at point in a buffer of its
language's mode, as `org-edit-special' edits a src block.
\\<romacs-markdown-code-edit-mode-map>
There, \\[romacs-markdown-code-finish] writes it back and
\\[romacs-markdown-code-abort] drops it.
A block already being edited shows its buffer again; one in a
read-only buffer opens as a copy (`romacs-markdown-code-open')."
  (interactive nil romacs-markdown-mode)
  (let* ((code (or (romacs-markdown-code-at (point)) (user-error "No code block at point")))
         (body (plist-get code :body))
         (editing (romacs-markdown-code--editing (car body))))
    (cond
     (editing (pop-to-buffer editing))
     (buffer-read-only (romacs-markdown-code-open code))
     (t
      (let ((source (list (copy-marker (car body)) (copy-marker (cdr body) t) (plist-get code :prefix))))
        ;; In the edit buffer, current as it is shown.
        (romacs-markdown-code-open code)
        (setq romacs-markdown-code--source source)
        (romacs-markdown-code-edit-mode))))))

(defun romacs-markdown-code--source-buffer ()
  "The live Markdown buffer this buffer's code goes back to."
  (let ((buffer (and romacs-markdown-code--source (marker-buffer (car romacs-markdown-code--source)))))
    (unless romacs-markdown-code--source (user-error "Not a code block's code"))
    (unless (buffer-live-p buffer) (user-error "The code block's buffer is gone"))
    buffer))

(defun romacs-markdown-code--write-back ()
  "Put this buffer's code, all of it, in place of its block's, as the
block writes it, and return where point is there."
  (pcase-let* ((`(,beg ,end ,prefix) romacs-markdown-code--source)
               (`(,text . ,before) (save-restriction
                                     (widen)
                                     (cons (buffer-substring-no-properties (point-min) (point-max))
                                           (buffer-substring-no-properties (point-min) (point))))))
    ;; The closing fence starts its own line.
    (unless (or (string-empty-p text) (string-suffix-p "\n" text)) (setq text (concat text "\n")))
    (with-current-buffer (romacs-markdown-code--source-buffer)
      (barf-if-buffer-read-only)
      (save-restriction
        (widen)
        ;; An opening fence the text ends on has no line break yet.
        (let* ((open (if (or (string-empty-p text) (= beg (point-min)) (eq (char-before beg) ?\n)) "" "\n"))
               (new (concat open (romacs-markdown--prefixed text prefix))))
          (unless (string= new (buffer-substring-no-properties beg end))
            (save-excursion (replace-region-contents beg end new)))
          ;; Point's line written as a line of code, so after its prefix.
          (min end (+ beg (length open) (1- (length (romacs-markdown--prefixed (concat before "x") prefix))))))))))

(defun romacs-markdown-code--close (&optional pos)
  "Close this edit buffer and show its block's buffer, point at POS."
  (let ((source (and romacs-markdown-code--source (marker-buffer (car romacs-markdown-code--source))))
        (buffer (current-buffer)))
    (romacs-markdown-code--release)
    (when-let* ((window (get-buffer-window buffer))) (quit-window t window))
    (when (buffer-live-p buffer) (kill-buffer buffer))
    (when (buffer-live-p source)
      (pop-to-buffer source)
      (when pos (goto-char pos)))))

(defun romacs-markdown-code-finish ()
  "Write this buffer's code back into its block and close the buffer."
  (interactive nil romacs-markdown-code-edit-mode)
  (romacs-markdown-code--source-buffer)
  (romacs-markdown-code--close (romacs-markdown-code--write-back)))

(defun romacs-markdown-code-abort ()
  "Close this buffer, its code not written back."
  (interactive nil romacs-markdown-code-edit-mode)
  (romacs-markdown-code--close))

;;; Indenting

(defun romacs-markdown-code--line-p (code)
  "Whether the current line holds CODE's code, not one of its fences: a
line of its code, or the empty line after the last of an unclosed one."
  (pcase-let ((`(,beg . ,end) (plist-get code :body))
              (bol (line-beginning-position)))
    (and (<= beg bol) (or (< bol end) (= bol end (plist-get code :end))))))

(defun romacs-markdown-code--indentation (code line)
  "The whitespace CODE's language indents its LINE (0 the first) with."
  (let ((text (romacs-markdown-code-text code))
        (mode (romacs-markdown-code-mode (plist-get code :language))))
    (with-temp-buffer
      (insert text)
      ;; No hook of the user's runs for a buffer no one sees, and what the
      ;; mode says as it starts (a guessed offset) is no news here.
      (let ((change-major-mode-hook nil) (after-change-major-mode-hook nil)
            (sh-set-shell-hook nil) (inhibit-message t))
        (delay-mode-hooks (funcall mode)))
      (goto-char (point-min))
      (forward-line line)
      (indent-according-to-mode)
      (buffer-substring-no-properties (line-beginning-position) (progn (back-to-indentation) (point))))))

(defun romacs-markdown--indent-code-line (code)
  "Indent the current line, one of CODE's, as its language does: after
the prefix the block's lines follow."
  (pcase-let* ((`(,beg . ,_) (plist-get code :body))
               (prefix (plist-get code :prefix))
               (bol (line-beginning-position))
               (own (+ bol (romacs-markdown--shared (buffer-substring-no-properties bol (line-end-position)) prefix)))
               (to (save-excursion (goto-char own) (skip-chars-forward " \t") (point)))
               (indentation (romacs-markdown-code--indentation code (count-lines beg bol)))
               (new (if (string-empty-p indentation) (buffer-substring-no-properties bol own) (concat prefix indentation)))
               (in-indentation (<= (point) to)))
    (unless (string= new (buffer-substring-no-properties bol to))
      (save-excursion (goto-char bol) (delete-region bol to) (insert new)))
    (when in-indentation (goto-char (+ bol (length new))))))

(defun romacs-markdown-indent (&optional arg)
  "Indent the current line of a code block's code as its language does,
as Org's TAB does in a src block; elsewhere, in a block of no language's
mode, or with the region active, `indent-for-tab-command' with ARG."
  (interactive "P" romacs-markdown-mode)
  (let ((code (and (not (use-region-p)) (romacs-markdown-code-at (point)))))
    (if (and code (romacs-markdown-code--line-p code)
             (not (eq (romacs-markdown-code-mode (plist-get code :language)) 'fundamental-mode)))
        (romacs-markdown--indent-code-line code)
      (indent-for-tab-command arg))))

(provide 'romacs-markdown-code)
;;; romacs-markdown-code.el ends here
