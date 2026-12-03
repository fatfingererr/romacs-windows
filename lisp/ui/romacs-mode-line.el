;;; romacs-mode-line.el --- Romacs's Rust status bar: configuration as data  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Data configuration and edge compatibility for Romacs's Rust status bar
;; (crates/romacs-vm/src/status_bar_render.rs).

;;; Code:

(require 'cl-lib)
(declare-function romacs--status-bar-text "crates/romacs-vm/src/prims/frame.rs" ())
(declare-function romacs-icon "romacs-icons" (name &optional face))
(declare-function flymake-diagnostics "flymake" (&optional beg end))
(declare-function flymake-diagnostic-type "flymake" (diag))
(declare-function flymake--severity "flymake" (type))
(defvar isearch-lazy-count-current)
(defvar isearch-lazy-count-total)

(defgroup romacs-mode-line nil "Romacs's status bar." :group 'mode-line :prefix "romacs-mode-line-")
(defface romacs-mode-line-dim '((t :inherit shadow)) "Secondary status-bar text.")
(defface romacs-mode-line-bright '((t :inherit mode-line-buffer-id)) "Buffer name in the status bar.")
(defface romacs-mode-line-state '((t :inherit bold)) "Active state accent (macro, overwrite, recursive).")
(defface romacs-mode-line-state-pill '((t)) "Pill face for active editor states.")
(defface romacs-mode-line-pill '((t)) "Pill face for the buffer segment.")
(defface romacs-mode-line-modified '((t :inherit warning)) "Pill text colour while buffer is modified.")
(defface romacs-mode-line-error '((t :inherit error)) "An error state.")
(defface romacs-mode-line-warning '((t :inherit warning)) "A warning state.")
(defface romacs-mode-line-ok '((t :inherit success)) "A good state.")
(defface romacs-mode-line-info '((t :inherit success)) "An informational count.")

(defun romacs-mode-line-pill-faces (&rest _)
  "Update pill and state faces from the active theme."
  (let* ((bar (face-background 'mode-line-active nil t)) (frame (face-background 'default nil t))
         (accent (or (and (facep 'romacs-pane-focus) (face-foreground 'romacs-pane-focus nil t)) (face-foreground 'default nil t)))
         (mix (let ((a (color-values bar)) (b (color-values frame)))
                (and a b (apply #'format "#%02x%02x%02x" (cl-mapcar (lambda (x y) (round (/ (+ (* 0.6 x) (* 0.4 y)) 257.0))) a b))))))
    (dolist (e (list (list 'romacs-mode-line-pill :background mix :foreground (face-foreground 'mode-line-active nil t))
                     (list 'romacs-mode-line-state :inherit 'bold :foreground accent)
                     (list 'romacs-mode-line-state-pill :background accent :foreground frame)))
      (let ((spec `((t ,@(cl-loop for (k v) on (cdr e) by #'cddr when v append (list k v))))))
        (unless (or (get (car e) 'face-modified) (equal spec (get (car e) 'face-defface-spec)))
          (face-spec-set (car e) spec 'face-defface-spec))))))

(defconst romacs-status-bar--mode-icons
  '((emacs-lisp-mode . lisp) (lisp-mode . lisp) (lisp-data-mode . lisp) (rust-mode . rust) (rust-ts-mode . rust)
    (c-mode . c) (c-ts-mode . c) (c++-mode . c) (c++-ts-mode . c) (python-mode . python) (python-ts-mode . python)
    (js-mode . javascript) (js-ts-mode . javascript) (typescript-ts-mode . typescript) (tsx-ts-mode . typescript)
    (go-mode . go) (go-ts-mode . go) (nix-mode . nix) (json-mode . json) (sh-mode . shell) (bash-ts-mode . shell)
    (org-mode . org) (markdown-mode . markdown) (romacs-markdown-mode . markdown) (dired-mode . dired)
    (eshell-mode . shell) (shell-mode . shell) (romacs-term-mode . term) (help-mode . help) (Info-mode . info)
    (message-mode . mail) (notmuch-show-mode . mail) (jabber-chat-mode . chat) (erc-mode . chat)
    (lisp-interaction-mode . scratch) (text-mode . text)))

(defvar romacs-status-bar--icons ["" "" "" "" "" "" ""])
(defvar romacs-status-bar--icon-epoch 0)
(defvar-local romacs-status-bar--mode-icon "")
(defvar romacs-status-bar--spec-epoch 0)
(defvar romacs-status-bar--hooks nil)
(defvar romacs-status-bar--watchers nil)
(defvar romacs-status-bar--hook-map (make-hash-table :test 'eq))
(defvar romacs-status-bar--var-map (make-hash-table :test 'eq))

(defun romacs-status-bar--glyph (name &optional face)
  "Return icon NAME in FACE from `romacs-icon', or empty string."
  (or (and (fboundp 'romacs-icon) (romacs-icon name face)) ""))

(defun romacs-status-bar--refresh-mode-icon ()
  "Refresh `romacs-status-bar--mode-icon' in the current buffer."
  (let* ((m major-mode) icon
         (_ (while (and m (not (setq icon (alist-get m romacs-status-bar--mode-icons))))
              (setq m (get m 'derived-mode-parent))))
         (g (romacs-status-bar--glyph (or icon 'romacs) (and (null icon) 'romacs-mode-line-mark))))
    (setq romacs-status-bar--mode-icon (if (string-empty-p g) "" (concat g " ")))))

(defun romacs-status-bar--refresh-icons (&rest _)
  "Refresh cached icon glyphs and every buffer's mode icon via `romacs-icon'."
  (setq romacs-status-bar--icons
        (apply #'vector (mapcar #'romacs-status-bar--glyph '(narrow modified read-only region record overwrite branch)))
        romacs-status-bar--icon-epoch (1+ romacs-status-bar--icon-epoch))
  (dolist (b (buffer-list)) (with-current-buffer b (romacs-status-bar--refresh-mode-icon)))
  (force-mode-line-update t))

(defun romacs-status-bar--on-var (_sym _val _op where)
  "Mark the status bar stale when a watched variable changes."
  (if (buffer-live-p where) (with-current-buffer where (force-mode-line-update)) (force-mode-line-update t)))

(defun romacs-status-bar--on-icon-var (sym val op _where)
  "Refresh cached icons with SYM bound to VAL on OP."
  (when (memq op '(set makunbound))
    (cl-progv (list sym) (list (and (eq op 'set) val)) (romacs-status-bar--refresh-icons))))

(defun romacs-status-bar--wire-fn (name fn triggers local)
  "Wire `:function' segment NAME calling FN on TRIGGERS, local when LOCAL."
  (let* ((var (intern (format "romacs-status-bar--seg-%s" name)))
         (run (lambda (&rest _)
                (let ((v (condition-case err (funcall fn) (error (message "Status-bar `%s': %S" name err) nil))))
                  (unless (equal-including-properties v (and (boundp var) (symbol-value var)))
                    (set var v) (force-mode-line-update))))))
    (unless (boundp var) (set-default var nil))
    (when local (make-variable-buffer-local var))
    (dolist (trig (if local (cons 'after-change-major-mode-hook triggers) triggers))
      (if (string-match-p "-\\(?:hook\\|functions\\)\\'" (symbol-name trig))
          (progn
            (unless (gethash trig romacs-status-bar--hook-map)
              (let ((cb (if (eq trig 'window-buffer-change-functions)
                            (lambda (wf) (dolist (w (if (framep wf) (window-list wf 'never) (list wf)))
                                           (with-current-buffer (window-buffer w)
                                             (dolist (f (gethash trig romacs-status-bar--hook-map)) (funcall f)))))
                          (lambda (&rest _) (dolist (f (gethash trig romacs-status-bar--hook-map)) (funcall f))))))
                (add-hook trig cb 90) (push (cons trig cb) romacs-status-bar--hooks)))
            (push run (gethash trig romacs-status-bar--hook-map)))
        (unless (gethash trig romacs-status-bar--var-map)
          (let ((cb (lambda (s v op w)
                      (when (memq op '(set makunbound))
                        (with-current-buffer (if (buffer-live-p w) w (current-buffer))
                          (cl-progv (list s) (list (and (eq op 'set) v))
                            (dolist (f (gethash trig romacs-status-bar--var-map)) (funcall f))))))))
            (add-variable-watcher trig cb) (push (cons trig cb) romacs-status-bar--watchers)))
        (push run (gethash trig romacs-status-bar--var-map))))
    (if local (dolist (b (buffer-list)) (with-current-buffer b (funcall run))) (funcall run))))

(defun romacs-status-bar--sync-segments ()
  "Re-wire hooks and watchers for `romacs-status-bar-segments' and bump its epoch."
  (dolist (h romacs-status-bar--hooks) (remove-hook (car h) (cdr h)))
  (dolist (w romacs-status-bar--watchers) (remove-variable-watcher (car w) (cdr w)))
  (clrhash romacs-status-bar--hook-map) (clrhash romacs-status-bar--var-map)
  (setq romacs-status-bar--hooks nil romacs-status-bar--watchers nil)
  (when (bound-and-true-p romacs-mode-line-mode)
    (dolist (item romacs-status-bar-segments)
      (when (consp item)
        (let* ((spec (cdr item)) (var (plist-get spec :var)) (fn (plist-get spec :function)))
          (when var (add-variable-watcher var #'romacs-status-bar--on-var) (push (cons var #'romacs-status-bar--on-var) romacs-status-bar--watchers))
          (when fn (romacs-status-bar--wire-fn (car item) fn (plist-get spec :on) (if (plist-member spec :local) (plist-get spec :local) t)))))))
  (setq romacs-status-bar--spec-epoch (1+ romacs-status-bar--spec-epoch))
  (force-mode-line-update t))

(defvar romacs-mode-line-repeat nil "Keys a pending repeat takes, set by `romacs-popup-repeat-echo'.")
(defun romacs-mode-line-repeat-text (map)
  "Return MAP's keys prefixed by the keyboard glyph for the repeat segment."
  (let (keys (g (romacs-status-bar--glyph 'keyboard)))
    (map-keymap (lambda (ev b) (when (and b (not (consp ev))) (push (key-description (vector ev)) keys))) map)
    (concat (unless (string-empty-p g) (concat g " ")) (string-join (nreverse keys) " ") " ")))

(defun romacs-status-bar--search ()
  "Return the active incremental search match count, or nil."
  (when (and (bound-and-true-p isearch-mode) (natnump isearch-lazy-count-current) (natnump isearch-lazy-count-total) (> isearch-lazy-count-total 0))
    (let ((g (romacs-status-bar--glyph 'search 'romacs-mode-line-dim)))
      (concat "  " (unless (string-empty-p g) (concat g " ")) (format "%d/%d" isearch-lazy-count-current isearch-lazy-count-total)))))

(defun romacs-status-bar--diagnostics ()
  "Return Flymake error, warning and note counts with glyphs, or nil."
  (when (and (bound-and-true-p flymake-mode) (fboundp 'flymake-diagnostics))
    (let ((c (list 0 0 0)))
      (dolist (d (flymake-diagnostics))
        (let ((lvl (flymake--severity (flymake-diagnostic-type d))))
          (cl-incf (nth (cond ((>= lvl (flymake--severity :error)) 0) ((>= lvl (flymake--severity :warning)) 1) (t 2)) c))))
      (concat "  " (mapconcat (lambda (e) (concat (romacs-status-bar--glyph (nth 0 e) (nth 1 e))
                                                  (propertize (number-to-string (nth 2 e)) 'face (nth 1 e))))
                              (cl-mapcar #'list '(error warning note) '(romacs-mode-line-error romacs-mode-line-warning romacs-mode-line-info) c) "")))))

(with-eval-after-load 'flymake
  (advice-add 'flymake--handle-report :after (lambda (&rest _) (dolist (f (gethash 'flymake-mode-hook romacs-status-bar--hook-map)) (funcall f)))))

(defcustom romacs-status-bar-name-width 48 "Maximum columns for the status bar's buffer name."
  :type 'natnum :set (lambda (s v) (set-default-toplevel-value s v) (force-mode-line-update t)))

(defcustom romacs-status-bar-segments
  '(state position selection
    (search :function romacs-status-bar--search :on (lazy-count-update-hook isearch-mode-end-hook) :priority 90)
    (repeat :var romacs-mode-line-repeat :priority 60)
    centre-align buffer right-align global-mode
    (diagnostics :function romacs-status-bar--diagnostics :on (flymake-mode-hook) :priority 70)
    vc major-mode process)
  "Ordered list of segments shown in Romacs's Rust status bar.
Elements are built-in symbols (`state', `position', `selection', `buffer',
`mode-icon', `buffer-name', `narrow', `modified', `vc', `major-mode',
`process', `minor-modes', `global-mode', `centre-align', `right-align'),
literal strings, `(NAME :var SYMBOL ...)', or
`(NAME :function FN :on (VARS-OR-HOOKS) ...)'."
  :type '(repeat sexp)
  :set (lambda (s v) (set-default-toplevel-value s v) (when (fboundp 'romacs-status-bar--sync-segments) (romacs-status-bar--sync-segments))))

(defconst romacs-status-bar--compat-vars '(global-mode-string mode-line-misc-info mode-line-modes mode-line-process minor-mode-alist))
(defconst romacs-status-bar--icon-vars '(romacs-icons-source romacs-icons-ascii romacs-icons--font))
(defvar romacs-mode-line-format '((:eval (or (romacs--status-bar-text) ""))) "Marker installed in `mode-line-format' by `romacs-mode-line-mode'.")
(put 'romacs-mode-line-format 'risky-local-variable t)
(defvar romacs-mode-line--gnu-default (default-value 'mode-line-format))

(define-minor-mode romacs-mode-line-mode
  "Enable Romacs's Rust status bar (`romacs-status-bar-segments')."
  :global t :group 'romacs-mode-line
  (let ((watch (if romacs-mode-line-mode #'add-variable-watcher #'remove-variable-watcher)))
    (dolist (v romacs-status-bar--compat-vars) (funcall watch v #'romacs-status-bar--on-var))
    (dolist (v romacs-status-bar--icon-vars) (funcall watch v #'romacs-status-bar--on-icon-var)))
  (if romacs-mode-line-mode
      (progn (romacs-mode-line-pill-faces) (romacs-status-bar--refresh-icons)
             (add-hook 'after-change-major-mode-hook #'romacs-status-bar--refresh-mode-icon 90)
             (romacs-status-bar--sync-segments)
             (when (eq (default-value 'mode-line-format) romacs-mode-line--gnu-default) (setq-default mode-line-format romacs-mode-line-format)))
    (romacs-status-bar--sync-segments)
    (remove-hook 'after-change-major-mode-hook #'romacs-status-bar--refresh-mode-icon)
    (when (eq (default-value 'mode-line-format) romacs-mode-line-format) (setq-default mode-line-format romacs-mode-line--gnu-default))))

(add-hook 'enable-theme-functions #'romacs-mode-line-pill-faces)
(add-hook 'disable-theme-functions #'romacs-mode-line-pill-faces)
(provide 'romacs-mode-line)
;;; romacs-mode-line.el ends here
