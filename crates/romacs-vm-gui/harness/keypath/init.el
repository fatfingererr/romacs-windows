;;; init.el --- Private key-to-pixels fixture -*- lexical-binding: t; -*-
(setq inhibit-startup-screen t
      auto-save-timeout nil
      create-lockfiles nil
      make-backup-files nil
      ring-bell-function #'ignore)
(when (fboundp 'blink-cursor-mode) (blink-cursor-mode -1))
(when (fboundp 'menu-bar-mode) (menu-bar-mode -1))
(when (fboundp 'tool-bar-mode) (tool-bar-mode -1))
(when (fboundp 'scroll-bar-mode) (scroll-bar-mode -1))
(set-face-attribute 'default nil :family "Iosevka" :height 120
                    :foreground "#e0e0e0" :background "#181818")
(defun keypath-cursor ()
  "Set up the magenta pixel marker on the selected frame."
  (set-cursor-color "#ff00ff")
  (when (facep 'cursor)
    (set-face-background 'cursor "#ff00ff")))
(keypath-cursor)
(add-hook 'window-setup-hook #'keypath-cursor)
(setq-default cursor-type 'box truncate-lines t mode-line-format nil)

(defun keypath-ready (text)
  "Write fixture status TEXT for the driver."
  (with-temp-file (expand-file-name "ready" (getenv "KEYPATH_ROOT"))
    (insert text "\n")))

(defun keypath-editor ()
  "Visit the synthetic editing buffer and move to its insertion column."
  (when-let ((grammars (getenv "KEYPATH_GRAMMARS")))
    (add-to-list 'treesit-extra-load-path grammars))
  (let* ((mode (intern (getenv "KEYPATH_MODE")))
         (auto-mode-alist nil))
    (find-file (getenv "KEYPATH_FILE"))
    (cond
     ((and (eq mode 'markdown-mode) (not (fboundp mode)))
      (keypath-ready "n/a stock GNU supplies no Markdown mode"))
     ((not (fboundp mode))
      (keypath-ready (format "refused unavailable mode %s" mode)))
     (t
      (funcall mode)
      (setq-local mode-line-format nil display-line-numbers nil)
      (when (fboundp 'electric-pair-local-mode) (electric-pair-local-mode -1))
      (when (fboundp 'electric-indent-local-mode) (electric-indent-local-mode -1))
      (goto-char (point-min))
      (forward-line 50)
      (forward-char 4)
      (recenter)
      (cond
       ((not (or (eq major-mode mode)
                 (and (eq mode 'markdown-mode) (eq major-mode 'romacs-markdown-mode))))
        (keypath-ready (format "refused %s activated %s" mode major-mode)))
       ((and (memq mode '(c-ts-mode rust-ts-mode)) (null (treesit-parser-list)))
        (keypath-ready (format "refused %s has no active parser" mode)))
       (t (keypath-ready (format "ready %s" major-mode))))))))

(defun keypath-terminal ()
  "Open the raw cat fixture in a private Romacs terminal."
  (require 'romacs-term)
  (setq romacs-term-open-function nil
        shell-file-name (getenv "KEYPATH_PYTHON"))
  ;; The terminal starts SHELL with no arguments. Its wrapper is executable.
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
    (setq-local mode-line-format nil)
    (keypath-ready "ready romacs-agent-log-mode")))

(with-temp-file (expand-file-name "display" (getenv "KEYPATH_ROOT"))
  (insert (format "window-system=%s\n" window-system)))

(condition-case err
    (cond ((getenv "KEYPATH_PROVIDER") (keypath-chat))
          ((getenv "KEYPATH_FILE") (keypath-editor))
          (t (keypath-terminal)))
  (error (keypath-ready (format "refused %S" err))))
