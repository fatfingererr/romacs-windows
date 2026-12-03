;;; init.el --- Private key-to-pixels fixture -*- lexical-binding: t; -*-
;; Each Emacs runs as it ships.  This file sets only what the comparison
;; needs: the shared font and colours, a steady magenta caret, no startup
;; screen over the fixture, and the fixture itself (shipped.py lists them).
(setq inhibit-startup-screen t)
(when (fboundp 'blink-cursor-mode) (blink-cursor-mode -1))
;; Romacs draws a magenta caret where it is.  Motion stays as shipped,
;; and the desktop cannot reduce it.
(with-eval-after-load 'romacs-effects
  (set-default 'romacs-motion-follow-desktop nil))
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
    (save-excursion (insert (make-string (string-to-number (getenv "KEYPATH_GAP")) ?\s) suffix)))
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
        (keypath-agent-stream)
        (keypath-editor-spot)
        (keypath-ready (format "ready %s" major-mode)))))))

(defun keypath-agent-stream ()
  "With KEYPATH_AGENT_STREAM naming a journal, show agent_stream/'s chat
in a column right of the typed buffer, at its end so it follows its
stream, fed at KEYPATH_AGENT_STREAM_PACE from the first key (\"none\":
shown and idle, the control), looping past the trials.  The typed
buffer keeps the frame's height: its caret stays where the calibration
looks for it."
  (when-let ((journal (getenv "KEYPATH_AGENT_STREAM")))
    (load (getenv "KEYPATH_AGENT_STREAM_EL") nil t)
    (let ((pace (getenv "KEYPATH_AGENT_STREAM_PACE")))
      (agent-stream-gui journal (unless (equal pace "none") pace) 50
                        (expand-file-name "stream-progress" (getenv "KEYPATH_ROOT"))
                        'hidden))
    (let ((column (split-window-right)))
      (set-window-buffer column agent-stream-chat)
      (set-window-point column (with-current-buffer agent-stream-chat (point-max))))
    ;; The usage log's `main' records, a second apart (run.py --usage-log).
    (when (and (getenv "ROMACS_USAGE_LOG") (fboundp 'romacs-usage-log-flush))
      (run-with-timer 1 1 #'romacs-usage-log-flush))))

(defun keypath-terminal ()
  "Open the raw cat fixture in a private Romacs terminal."
  (require 'romacs-term)
  (setq romacs-term-open-function nil)
  ;; The terminal starts its program with no arguments. The wrapper is executable.
  (romacs-term (getenv "KEYPATH_PTY"))
  (setq-local mode-line-format nil)
  (keypath-ready "ready romacs-term"))

(defun keypath-streams (root count)
  "Start COUNT synthetic Claude sessions in ROOT, each streaming a line
every 0.1 s (fake_harness.py's `slow'), shown stacked in a right-hand
column; the selected window stays on the left for the composer."
  (setq romacs-agent-claude-program (getenv "KEYPATH_HARNESS"))
  (let ((chats (mapcar (lambda (n)
                         (romacs-agent-log-chat
                          (romacs-agent-start root "slow 6000" (format "Stream %d" n) "claude")))
                       (number-sequence 1 count)))
        (column (split-window-right)))
    (set-window-buffer column (car chats))
    (dolist (chat (cdr chats))
      (setq column (split-window column nil 'below))
      (set-window-buffer column chat))))

(defun keypath-chat ()
  "Open a composer against the private synthetic provider, beside
KEYPATH_STREAMS streaming sessions when that names a count."
  (require 'romacs-agent)
  (let ((provider (getenv "KEYPATH_PROVIDER"))
        (root (getenv "KEYPATH_ROOT"))
        (streams (getenv "KEYPATH_STREAMS")))
    (setq romacs-agent-providers
          (list (list "codex" :config-dir (expand-file-name "provider" root)
                      :program provider)
                (cons "claude" (expand-file-name "claude" root))))
    (when streams
      (delete-other-windows)
      (keypath-streams root (string-to-number streams)))
    ;; The usage log's `main' records, a second apart (run.py --usage-log).
    (when (and (getenv "ROMACS_USAGE_LOG") (fboundp 'romacs-usage-log-flush))
      (run-with-timer 1 1 #'romacs-usage-log-flush))
    ;; Typing in a chat opens its floating composer with the key, as
    ;; `romacs-agent-log-type' does: the four spaces open the composer.
    (let ((chat (romacs-agent-show (romacs-agent-start root nil "Synthetic composer" "codex")
                                   (and streams '(display-buffer-same-window)))))
      (romacs-agent-composer-open chat (get-buffer-window chat t) "    ")
      (with-current-buffer (romacs-agent-composer-buffer chat)
        (local-set-key [f8] #'keypath-warm)
        (keypath-ready (format "ready %s" major-mode))))))

(with-temp-file (expand-file-name "display" (getenv "KEYPATH_ROOT"))
  (insert (format "window-system=%s\n" window-system)))

(condition-case err
    (cond ((getenv "KEYPATH_PROVIDER") (keypath-chat))
          ((getenv "KEYPATH_FILE") (keypath-editor))
          (t (keypath-terminal)))
  (error (keypath-ready (format "refused %S" err))))
