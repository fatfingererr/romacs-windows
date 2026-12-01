;;; init.el --- Private key-to-pixels fixture -*- lexical-binding: t; -*-
;; Each Emacs runs as it ships.  This file sets only what the comparison
;; needs: the shared font and colours, a steady magenta caret, no startup
;; screen over the fixture, and the fixture itself (shipped.py lists them).
(setq inhibit-startup-screen t)
(when (fboundp 'blink-cursor-mode) (blink-cursor-mode -1))
;; Romacs draws a magenta caret where it is: no glide, trail, morph or
;; colour cycle that a row would wait on or that would hide the letter.
;; Other motion stays as shipped, and the desktop cannot reduce it.
(with-eval-after-load 'romacs-effects
  (set-default 'romacs-motion-follow-desktop nil)
  (set-default 'romacs-cursor-motion-enabled nil)
  (set-default 'romacs-cursor-look-morph 0)
  (set-default 'romacs-effect-cursor-color-cycle '(:enabled nil)))
(set-face-attribute 'default nil :family "Iosevka" :height 120
                    :foreground "#e0e0e0" :background "#181818")
(defun keypath-cursor ()
  "Set up the magenta pixel marker on the selected frame."
  (set-cursor-color "#ff00ff")
  (when (facep 'cursor)
    (set-face-background 'cursor "#ff00ff")))
(keypath-cursor)
(add-hook 'window-setup-hook #'keypath-cursor)

(defun keypath-ready (text)
  "Write fixture status TEXT for the driver."
  (with-temp-file (expand-file-name "ready" (getenv "KEYPATH_ROOT"))
    (insert text "\n")))

(defun keypath-warm ()
  "Finish parsing and fontifying the calibrated insertion buffer."
  (interactive)
  (let ((status
         (condition-case err
             (progn
               (when (fboundp 'treesit-parser-list)
                 (mapc #'treesit-parser-root-node (treesit-parser-list)))
               (font-lock-ensure (point-min) (point-max))
               "ready")
           (error (format "%S" err)))))
    (with-temp-file (expand-file-name "warm" (getenv "KEYPATH_ROOT"))
      (insert status "\n"))))

(defun keypath-editor-spot ()
  "Set the insertion line to its mode's indentation, or to KEYPATH_COLUMN,
and open a blank span."
  (goto-char (point-min))
  (forward-line 50)
  (let ((suffix (buffer-substring-no-properties
                 (progn (back-to-indentation) (point)) (line-end-position))))
    (delete-region (line-beginning-position) (line-end-position))
    (let ((column (getenv "KEYPATH_COLUMN")))
      (if column
          (indent-to (string-to-number column))
        (indent-according-to-mode)))
    (end-of-line)
    (save-excursion (insert (make-string 32 ?\s) suffix)))
  (local-set-key [f8] #'keypath-warm)
  (recenter))

(defun keypath-visit (mode explicit)
  "Visit the fixture file: in MODE when EXPLICIT, else as a user's visit
picks its mode, through `auto-mode-alist' and `major-mode-remap-alist'."
  (if explicit
      (let ((auto-mode-alist nil))
        (find-file (getenv "KEYPATH_FILE"))
        (funcall mode))
    (find-file (getenv "KEYPATH_FILE"))))

(defun keypath-editor ()
  "Visit the synthetic editing buffer and move to its insertion column.
The ready marker names the major mode the buffer is in."
  (when-let ((grammars (getenv "KEYPATH_GRAMMARS")))
    (add-to-list 'treesit-extra-load-path grammars))
  (let ((mode (intern (getenv "KEYPATH_MODE")))
        (explicit (getenv "KEYPATH_EXPLICIT")))
    (if (and explicit (not (fboundp mode)))
        (keypath-ready (format "refused unavailable mode %s" mode))
      (keypath-visit mode explicit)
      (cond
       ;; A visit that falls back to no Markdown mode has none to measure.
       ((and (eq mode 'markdown-mode) (memq major-mode '(fundamental-mode text-mode)))
        (keypath-ready (format "n/a the visit gave %s, no Markdown mode" major-mode)))
       ((and explicit (not (eq major-mode mode)))
        (keypath-ready (format "refused %s activated %s" mode major-mode)))
       ((and (string-suffix-p "-ts-mode" (symbol-name major-mode))
             (null (treesit-parser-list)))
        (keypath-ready (format "refused %s has no active parser" major-mode)))
       (t
        (keypath-editor-spot)
        (keypath-ready (format "ready %s" major-mode)))))))

(defun keypath-terminal ()
  "Open the raw cat fixture in a private Romacs terminal."
  (require 'romacs-term)
  (setq romacs-term-open-function nil)
  ;; The terminal starts its program with no arguments. The wrapper is executable.
  (romacs-term (getenv "KEYPATH_PTY"))
  (setq-local mode-line-format nil)
  (keypath-ready "ready romacs-term"))

(defun keypath-chat ()
  "Open a composer against the private synthetic provider."
  (require 'romacs-agent)
  (let ((provider (getenv "KEYPATH_PROVIDER"))
        (root (getenv "KEYPATH_ROOT")))
    (setq romacs-agent-providers
          (list (list "codex" :config-dir (expand-file-name "provider" root)
                      :program provider)))
    (romacs-agent-show (romacs-agent-start root nil "Synthetic composer" "codex"))
    (goto-char (point-max))
    (insert "    ")
    (local-set-key [f8] #'keypath-warm)
    (setq-local mode-line-format nil)
    (keypath-ready "ready romacs-agent-log-mode")))

(with-temp-file (expand-file-name "display" (getenv "KEYPATH_ROOT"))
  (insert (format "window-system=%s\n" window-system)))

(condition-case err
    (cond ((getenv "KEYPATH_PROVIDER") (keypath-chat))
          ((getenv "KEYPATH_FILE") (keypath-editor))
          (t (keypath-terminal)))
  (error (keypath-ready (format "refused %S" err))))
