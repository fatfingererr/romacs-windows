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
(declare-function romacs-icons-for-mode "romacs-icons" (mode))
(declare-function flymake-diagnostics "flymake" (&optional beg end))
(declare-function flymake-diagnostic-type "flymake" (diag))
(declare-function flymake--severity "flymake" (type))
(declare-function flymake--state-foreign-diags "flymake" (state))
(declare-function flymake--diag-overlay "flymake" (diag))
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
         (a (color-values bar)) (b (color-values frame))
         (mix (and a b (apply #'format "#%02x%02x%02x" (cl-mapcar (lambda (x y) (round (/ (+ (* 0.6 x) (* 0.4 y)) 257.0))) a b)))))
    (dolist (e (list (list 'romacs-mode-line-pill :background mix :foreground (face-foreground 'mode-line-active nil t))
                     (list 'romacs-mode-line-state :inherit 'bold :foreground accent)
                     (list 'romacs-mode-line-state-pill :background accent :foreground frame)))
      (let ((spec `((t ,@(cl-loop for (k v) on (cdr e) by #'cddr when v append (list k v))))))
        (unless (or (get (car e) 'face-modified) (equal spec (get (car e) 'face-defface-spec)))
          (face-spec-set (car e) spec 'face-defface-spec))))))

(defvar romacs-status-bar--icons ["" "" "" "" "" "" ""])
(defvar romacs-status-bar--icon-epoch 0)
(defvar-local romacs-status-bar--mode-icon "")
(defvar romacs-status-bar--spec-epoch 0)
(defvar romacs-status-bar--triggers (make-hash-table :test 'eq))

(defun romacs-status-bar--glyph (name &optional face)
  "Return icon NAME in FACE from `romacs-icon', or empty string."
  (or (and (fboundp 'romacs-icon) (romacs-icon name face)) ""))
(defun romacs-status-bar--fire (trig &optional ev)
  "Invoke every refresher registered for TRIG with optional variable event EV."
  (dolist (f (cddr (gethash trig romacs-status-bar--triggers))) (funcall f ev)))
(defun romacs-status-bar--refresh-mode-icon ()
  "Refresh `romacs-status-bar--mode-icon' in the current buffer."
  (let ((g (or (and (fboundp 'romacs-icons-for-mode) (romacs-icons-for-mode major-mode))
               (romacs-status-bar--glyph 'romacs 'romacs-mode-line-mark))))
    (setq romacs-status-bar--mode-icon (if (or (null g) (string-empty-p g)) "" (concat g " ")))))
(defun romacs-status-bar--refresh-icons (&rest _)
  "Refresh cached icon glyphs and every buffer's mode icon via `romacs-icon'."
  (setq romacs-status-bar--icons (apply #'vector (mapcar #'romacs-status-bar--glyph '(narrow modified read-only region record overwrite branch)))
        romacs-status-bar--icon-epoch (1+ romacs-status-bar--icon-epoch))
  (dolist (b (buffer-list)) (with-current-buffer b (romacs-status-bar--refresh-mode-icon)))
  (force-mode-line-update t))
(defun romacs-status-bar--on-var (_s _v _o w)
  "Mark the status bar stale when a watched variable changes."
  (if (buffer-live-p w) (with-current-buffer w (force-mode-line-update)) (force-mode-line-update t)))
(defun romacs-status-bar--on-icon-var (s v o _w)
  "Refresh cached icons with S bound to V on O."
  (when (memq o '(set makunbound)) (cl-progv (list s) (list (and (eq o 'set) v)) (romacs-status-bar--refresh-icons))))

(defun romacs-status-bar--register (trig kind run)
  "Register refresher RUN under TRIG of KIND (`hook' or `var')."
  (let ((rec (gethash trig romacs-status-bar--triggers)))
    (unless rec
      (let ((cb (cond ((eq trig 'window-buffer-change-functions)
                       (lambda (wf) (dolist (w (if (framep wf) (window-list wf 'never) (list wf)))
                                      (with-current-buffer (window-buffer w) (romacs-status-bar--fire trig)))))
                      ((eq kind 'hook) (lambda (&rest _) (romacs-status-bar--fire trig)))
                      (t (lambda (s v o w) (when (memq o '(set makunbound))
                                             (romacs-status-bar--fire trig (list w s (and (eq o 'set) v)))))))))
        (if (eq kind 'hook) (add-hook trig cb 90) (add-variable-watcher trig cb))
        (setq rec (puthash trig (list kind cb) romacs-status-bar--triggers))))
    (push run (cddr rec))))

(defun romacs-status-bar--wire-fn (name fn triggers local)
  "Wire `:function' segment NAME calling FN on TRIGGERS, local when LOCAL."
  (let* ((var (intern (format "romacs-status-bar--seg-%s" name)))
         (eval1 (lambda (all)
                  (let ((v (condition-case err (funcall fn) (error (message "Status-bar `%s': %S" name err) nil))))
                    (unless (equal-including-properties v (and (boundp var) (symbol-value var)))
                      (set var v) (force-mode-line-update (or all (not local)))))))
         (run (lambda (&optional ev)
                (pcase-let ((`(,w ,s ,val) ev))
                  (cond
                   ((not local) (if s (cl-progv (list s) (list val) (funcall eval1 t)) (funcall eval1 t)))
                   ((buffer-live-p w) (with-current-buffer w (cl-progv (list s) (list val) (funcall eval1 nil))))
                   (s (dolist (b (buffer-list))
                        (when (or (local-variable-p var b) (eq b (current-buffer)))
                          (with-current-buffer b (if (local-variable-p s b) (funcall eval1 t) (cl-progv (list s) (list val) (funcall eval1 t)))))))
                   (t (funcall eval1 nil)))))))
    (unless (boundp var) (set-default var nil))
    (when local (make-variable-buffer-local var))
    (dolist (trig (if local (cons 'after-change-major-mode-hook triggers) triggers))
      (romacs-status-bar--register trig (if (string-match-p "-\\(?:hooks?\\|functions\\)\\'" (symbol-name trig)) 'hook 'var) run))
    (if local (dolist (b (buffer-list)) (with-current-buffer b (funcall run))) (funcall run))))

(defun romacs-status-bar--sync-segments ()
  "Re-wire hooks and watchers for `romacs-status-bar-segments' and bump its epoch."
  (maphash (lambda (k v) (funcall (if (eq (car v) 'hook) #'remove-hook #'remove-variable-watcher) k (cadr v))) romacs-status-bar--triggers)
  (clrhash romacs-status-bar--triggers)
  (when (bound-and-true-p romacs-mode-line-mode)
    (dolist (item romacs-status-bar-segments)
      (when (consp item)
        (let* ((spec (cdr item)) (var (plist-get spec :var)) (fn (plist-get spec :function)))
          (when var (romacs-status-bar--register var 'var (lambda (&optional ev) (force-mode-line-update (or (null ev) (null (car ev)))))))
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
      (concat "  " (mapconcat (lambda (e) (concat (romacs-status-bar--glyph (nth 0 e) (nth 1 e)) (propertize (number-to-string (nth 2 e)) 'face (nth 1 e))))
                              (cl-mapcar #'list '(error warning note) '(romacs-mode-line-error romacs-mode-line-warning romacs-mode-line-info) c) "")))))

(defun romacs-status-bar--around-flymake (fn &rest args)
  "Run Flymake FN with ARGS and refresh segments for all affected buffers."
  (let* ((st (or (plist-get (cdr args) :state) (and (= (length args) 1) (car args))))
         (bufs (lambda ()
                 (let ((out (list (current-buffer))))
                   (when st (maphash (lambda (f ds)
                                       (when-let* ((b (or (and (bufferp f) f)
                                                          (and (stringp f) (find-buffer-visiting f))
                                                          (cl-some (lambda (d) (and (flymake--diag-overlay d) (overlay-buffer (flymake--diag-overlay d)))) ds))))
                                         (when (buffer-live-p b) (cl-pushnew b out :test #'eq))))
                                     (flymake--state-foreign-diags st)))
                   out)))
         (before (funcall bufs)))
    (unwind-protect (apply fn args)
      (dolist (b (cl-union before (funcall bufs) :test #'eq))
        (when (buffer-live-p b) (with-current-buffer b (romacs-status-bar--fire 'flymake-mode-hook)))))))

(with-eval-after-load 'flymake
  (advice-add 'flymake--publish-diagnostics :around #'romacs-status-bar--around-flymake)
  (advice-add 'flymake--clear-state :around #'romacs-status-bar--around-flymake)
  (advice-add 'flymake--clear-foreign-diags :around #'romacs-status-bar--around-flymake))

(defcustom romacs-status-bar-name-width 48 "Maximum columns for the status bar's buffer name."
  :type 'natnum :set (lambda (s v) (set-default-toplevel-value s v) (force-mode-line-update t)))
(defcustom romacs-status-bar-segments
  '(state position selection
    (search :function romacs-status-bar--search :on (lazy-count-update-hook isearch-mode-end-hook) :priority 90)
    (repeat :var romacs-mode-line-repeat :priority 60)
    centre-align buffer right-align global-mode
    (diagnostics :function romacs-status-bar--diagnostics :on (flymake-mode-hook) :priority 70)
    vc major-mode process)
  "Ordered list of segments shown in Romacs's Rust status bar."
  :type '(repeat sexp)
  :set (lambda (s v) (set-default-toplevel-value s v) (when (fboundp 'romacs-status-bar--sync-segments) (romacs-status-bar--sync-segments))))

(defconst romacs-status-bar--compat-vars '(global-mode-string mode-line-misc-info mode-line-modes mode-line-process minor-mode-alist))
(defconst romacs-status-bar--icon-vars '(romacs-icons-source romacs-icons-ascii romacs-icons--font))
(defvar romacs-status-bar--gnu-modes (and (boundp 'mode-line-modes) (remq (assq 'compilation-in-progress mode-line-modes) (copy-sequence mode-line-modes))))
(defvar romacs-status-bar--gnu-misc (and (default-boundp 'mode-line-misc-info) (default-value 'mode-line-misc-info)))
(defvar romacs-mode-line-format '((:eval (or (romacs--status-bar-text) ""))) "Marker installed in `mode-line-format' by `romacs-mode-line-mode'.")
(put 'romacs-mode-line-format 'risky-local-variable t)
(defvar romacs-mode-line--gnu-default (default-value 'mode-line-format))

(define-minor-mode romacs-mode-line-mode
  "Enable Romacs's Rust status bar (`romacs-status-bar-segments')."
  :global t :group 'romacs-mode-line
  (let ((w (if romacs-mode-line-mode #'add-variable-watcher #'remove-variable-watcher)))
    (dolist (v romacs-status-bar--compat-vars) (funcall w v #'romacs-status-bar--on-var))
    (dolist (v romacs-status-bar--icon-vars) (funcall w v #'romacs-status-bar--on-icon-var)))
  (if romacs-mode-line-mode
      (progn (romacs-mode-line-pill-faces) (romacs-status-bar--refresh-icons)
             (add-hook 'after-change-major-mode-hook #'romacs-status-bar--refresh-mode-icon 90)
             (add-hook 'romacs-icons-refresh-hook #'romacs-status-bar--refresh-icons 90) (romacs-status-bar--sync-segments)
             (when (eq (default-value 'mode-line-format) romacs-mode-line--gnu-default) (setq-default mode-line-format romacs-mode-line-format)))
    (romacs-status-bar--sync-segments) (remove-hook 'after-change-major-mode-hook #'romacs-status-bar--refresh-mode-icon)
    (remove-hook 'romacs-icons-refresh-hook #'romacs-status-bar--refresh-icons)
    (when (eq (default-value 'mode-line-format) romacs-mode-line-format) (setq-default mode-line-format romacs-mode-line--gnu-default))))

(add-hook 'enable-theme-functions #'romacs-mode-line-pill-faces)
(add-hook 'disable-theme-functions #'romacs-mode-line-pill-faces)
(provide 'romacs-mode-line)
;;; romacs-mode-line.el ends here
