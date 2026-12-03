;;; romacs-mode-line.el --- Romacs's Rust status bar: configuration as data  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Configuration and edge compatibility for Romacs's Rust status bar
;; (crates/romacs-vm/src/status_bar_render.rs).  `romacs-status-bar-segments'
;; lists built-in Rust segment symbols and user segments `(NAME :var SYMBOL)'
;; or `(NAME :function FN :on (VARS-OR-HOOKS))'.  Rust draws the bar directly
;; from Rust state with zero Lisp per redisplay.

;;; Code:

(require 'cl-lib)

(declare-function romacs--status-bar-text "crates/romacs-vm/src/prims/frame.rs" ())
(declare-function romacs-icon "romacs-icons" (name &optional face))
(declare-function flymake-diagnostics "flymake" (&optional beg end))
(declare-function flymake-diagnostic-type "flymake" (diag))
(declare-function flymake--severity "flymake" (type))

(defvar isearch-lazy-count-current)
(defvar isearch-lazy-count-total)

(defgroup romacs-mode-line nil
  "Romacs's status bar."
  :group 'mode-line
  :prefix "romacs-mode-line-")

;;;; Faces

(defface romacs-mode-line-dim '((t :inherit shadow)) "Secondary text of the status bar.")
(defface romacs-mode-line-bright '((t :inherit mode-line-buffer-id)) "The buffer's name in the status bar.")
(defface romacs-mode-line-state '((t :inherit bold)) "Accent for macro recording, overwrite mode and recursive edits.")
(defface romacs-mode-line-state-pill '((t)) "Pill background and foreground for active editor states.")
(defface romacs-mode-line-pill '((t)) "Background and foreground for status-bar pills.")
(defface romacs-mode-line-modified '((t :inherit warning)) "Pill text colour while the buffer is modified.")
(defface romacs-mode-line-error '((t :inherit error)) "An error state.")
(defface romacs-mode-line-warning '((t :inherit warning)) "A warning state.")
(defface romacs-mode-line-ok '((t :inherit success)) "A good state.")
(defface romacs-mode-line-info '((t :inherit success)) "An informational count.")

(defun romacs-mode-line--mix (a b fraction)
  "Colour A blended FRACTION of the way toward colour B, as #RRGGBB."
  (let ((a (color-values a)) (b (color-values b)))
    (and a b (apply #'format "#%02x%02x%02x"
                    (cl-mapcar (lambda (x y) (round (/ (+ (* (- 1 fraction) x) (* fraction y)) 257.0))) a b)))))

(defun romacs-mode-line-pill-faces (&rest _)
  "Update the pill and state faces' default specs from the active theme."
  (let* ((bar (face-background 'mode-line-active nil t))
         (frame (face-background 'default nil t))
         (accent (or (and (facep 'romacs-pane-focus) (face-foreground 'romacs-pane-focus nil t))
                     (face-foreground 'default nil t)))
         (colors (list (list 'romacs-mode-line-pill :background (romacs-mode-line--mix bar frame 0.4)
                             :foreground (face-foreground 'mode-line-active nil t))
                       (list 'romacs-mode-line-state :inherit 'bold :foreground accent)
                       (list 'romacs-mode-line-state-pill :background accent :foreground frame))))
    (dolist (entry colors)
      (let ((face (car entry))
            (spec `((t ,@(cl-loop for (attr val) on (cdr entry) by #'cddr when val append (list attr val))))))
        (unless (or (get face 'face-modified) (equal spec (get face 'face-defface-spec)))
          (face-spec-set face spec 'face-defface-spec))))))

;;;; Icons (delegated to romacs-icons.el)

(defvar romacs-mode-line-mode-icons
  '((emacs-lisp-mode . lisp) (lisp-mode . lisp) (lisp-data-mode . lisp) (rust-mode . rust) (rust-ts-mode . rust)
    (c-mode . c) (c-ts-mode . c) (c++-mode . c) (c++-ts-mode . c) (python-mode . python) (python-ts-mode . python)
    (js-mode . javascript) (js-ts-mode . javascript) (typescript-ts-mode . typescript) (tsx-ts-mode . typescript)
    (go-mode . go) (go-ts-mode . go) (java-mode . java) (java-ts-mode . java) (nix-mode . nix) (nix-ts-mode . nix)
    (haskell-mode . haskell) (json-mode . json) (json-ts-mode . json) (html-mode . html) (mhtml-mode . html)
    (css-mode . css) (css-ts-mode . css) (lua-mode . lua) (lua-ts-mode . lua) (conf-mode . conf)
    (yaml-ts-mode . data) (toml-ts-mode . conf) (sql-mode . database) (sh-mode . shell) (bash-ts-mode . shell)
    (org-mode . org) (org-agenda-mode . calendar) (calendar-mode . calendar) (romacs-markdown-mode . markdown)
    (markdown-mode . markdown) (gfm-mode . markdown) (dired-mode . dired) (eshell-mode . shell) (shell-mode . shell)
    (term-mode . term) (romacs-term-mode . term) (eww-mode . web) (image-mode . image) (help-mode . help)
    (helpful-mode . help) (Info-mode . info) (Man-mode . info) (message-mode . mail) (notmuch-search-mode . mail)
    (notmuch-show-mode . mail) (notmuch-tree-mode . mail) (jabber-chat-mode . chat) (erc-mode . chat)
    (lisp-interaction-mode . scratch) (text-mode . text))
  "Major mode to `romacs-icons' icon symbol, walked through `derived-mode-parent'.")

(defun romacs-mode-line--mode-icon-name ()
  "Return the icon symbol for `major-mode' or its nearest parent, else `romacs'."
  (let ((mode major-mode) icon)
    (while (and mode (not (setq icon (alist-get mode romacs-mode-line-mode-icons))))
      (setq mode (get mode 'derived-mode-parent)))
    (or icon 'romacs)))

(defvar romacs-status-bar--icons ["" "" "" "" "" "" ""]
  "Cached glyphs: [narrow modified read-only region record overwrite branch].")
(defvar romacs-status-bar--icon-epoch 0
  "Counter bumped whenever `romacs-status-bar--icons' is refreshed.")
(defvar-local romacs-status-bar--mode-icon ""
  "Current buffer's major-mode icon string, refreshed on mode and icon changes.")

(defun romacs-status-bar--glyph (name &optional face)
  "Return icon NAME in FACE from `romacs-icon', or empty string if unavailable."
  (or (and (fboundp 'romacs-icon) (romacs-icon name face)) ""))

(defun romacs-status-bar--refresh-mode-icon ()
  "Refresh `romacs-status-bar--mode-icon' in the current buffer."
  (let* ((name (romacs-mode-line--mode-icon-name))
         (icon (romacs-status-bar--glyph name (and (eq name 'romacs) 'romacs-mode-line-mark))))
    (setq romacs-status-bar--mode-icon (if (string-empty-p icon) "" (concat icon " ")))))

(defun romacs-status-bar--refresh-icons (&rest _)
  "Refresh cached icon glyphs and every buffer's mode icon via `romacs-icon'."
  (setq romacs-status-bar--icons
        (vector (romacs-status-bar--glyph 'narrow) (romacs-status-bar--glyph 'modified)
                (romacs-status-bar--glyph 'read-only) (romacs-status-bar--glyph 'region)
                (romacs-status-bar--glyph 'record) (romacs-status-bar--glyph 'overwrite)
                (romacs-status-bar--glyph 'branch))
        romacs-status-bar--icon-epoch (1+ romacs-status-bar--icon-epoch))
  (dolist (buf (buffer-list))
    (with-current-buffer buf (romacs-status-bar--refresh-mode-icon)))
  (force-mode-line-update t))

;;;; Segment list and user segment wiring

(defvar romacs-status-bar--spec-epoch 0 "Counter bumped when `romacs-status-bar-segments' changes.")
(defvar romacs-status-bar--hooks nil "List of (HOOK . FN) dispatchers installed for user segments.")
(defvar romacs-status-bar--watchers nil "List of (VAR . FN) watchers installed for user segments.")
(defvar romacs-status-bar--hook-map (make-hash-table :test 'eq) "Map HOOK -> list of segment refreshers.")
(defvar romacs-status-bar--var-map (make-hash-table :test 'eq) "Map VAR -> list of segment refreshers.")

(defcustom romacs-status-bar-name-width 48
  "Maximum columns for the status bar's buffer name; longer names are middle-cut."
  :type 'natnum
  :set (lambda (sym val) (set-default-toplevel-value sym val) (force-mode-line-update t)))

(defun romacs-status-bar--on-var (_sym _val _op where)
  "Mark the status bar stale when a watched variable changes."
  (if (buffer-live-p where) (with-current-buffer where (force-mode-line-update)) (force-mode-line-update t)))

(defun romacs-status-bar--on-icon-var (sym val op _where)
  "Refresh cached icons with SYM bound to its new value VAL on OP."
  (when (memq op '(set makunbound))
    (cl-progv (list sym) (list (and (eq op 'set) val)) (romacs-status-bar--refresh-icons))))

(defun romacs-status-bar--teardown-user ()
  "Remove hooks and watchers installed by `romacs-status-bar--sync-segments'."
  (dolist (h romacs-status-bar--hooks) (remove-hook (car h) (cdr h)))
  (dolist (w romacs-status-bar--watchers) (remove-variable-watcher (car w) (cdr w)))
  (clrhash romacs-status-bar--hook-map)
  (clrhash romacs-status-bar--var-map)
  (setq romacs-status-bar--hooks nil romacs-status-bar--watchers nil))

(defun romacs-status-bar--attach-hook (trig run)
  "Attach refresher RUN to hook TRIG via one O(1)-registered dispatcher."
  (unless (gethash trig romacs-status-bar--hook-map)
    (let ((cb (if (eq trig 'window-buffer-change-functions)
                  (lambda (wf)
                    (let ((fns (gethash trig romacs-status-bar--hook-map)))
                      (dolist (w (if (framep wf) (window-list wf 'never) (list wf)))
                        (with-current-buffer (window-buffer w) (dolist (f fns) (funcall f))))))
                (lambda (&rest _) (dolist (f (gethash trig romacs-status-bar--hook-map)) (funcall f))))))
      (add-hook trig cb 90)
      (push (cons trig cb) romacs-status-bar--hooks)))
  (push run (gethash trig romacs-status-bar--hook-map)))

(defun romacs-status-bar--attach-var (trig run)
  "Attach refresher RUN to variable watcher TRIG via one O(1)-registered watcher."
  (unless (gethash trig romacs-status-bar--var-map)
    (let ((cb (lambda (sym val op where)
                (when (memq op '(set makunbound))
                  (let ((buf (if (buffer-live-p where) where (current-buffer)))
                        (fns (gethash trig romacs-status-bar--var-map)))
                    (with-current-buffer buf
                      (cl-progv (list sym) (list (and (eq op 'set) val)) (dolist (f fns) (funcall f)))))))))
      (add-variable-watcher trig cb)
      (push (cons trig cb) romacs-status-bar--watchers)))
  (push run (gethash trig romacs-status-bar--var-map)))

(defun romacs-status-bar--wire-fn (name fn triggers local)
  "Wire `:function' segment NAME calling FN on TRIGGERS, local when LOCAL."
  (let* ((var (intern (format "romacs-status-bar--seg-%s" name)))
         (run (lambda (&rest _)
                (let ((val (condition-case err (funcall fn)
                             (error (message "Error in status-bar segment `%s': %S" name err) nil))))
                  (unless (equal-including-properties val (and (boundp var) (symbol-value var)))
                    (set var val)
                    (force-mode-line-update))))))
    (unless (boundp var) (set-default var nil))
    (when local (make-variable-buffer-local var))
    (dolist (trig (if local (cons 'after-change-major-mode-hook triggers) triggers))
      (let ((sname (symbol-name trig)))
        (if (or (string-suffix-p "-hook" sname) (string-suffix-p "-functions" sname))
            (romacs-status-bar--attach-hook trig run)
          (romacs-status-bar--attach-var trig run))))
    (if local (dolist (buf (buffer-list)) (with-current-buffer buf (funcall run))) (funcall run))))

(defun romacs-status-bar--sync-segments ()
  "Re-wire hooks and watchers for `romacs-status-bar-segments' and bump its epoch."
  (romacs-status-bar--teardown-user)
  (when (bound-and-true-p romacs-mode-line-mode)
    (dolist (item romacs-status-bar-segments)
      (when (consp item)
        (let* ((name (car item)) (spec (cdr item)) (var (plist-get spec :var)) (fn (plist-get spec :function)))
          (when var
            (add-variable-watcher var #'romacs-status-bar--on-var)
            (push (cons var #'romacs-status-bar--on-var) romacs-status-bar--watchers))
          (when fn
            (romacs-status-bar--wire-fn name fn (plist-get spec :on)
                                        (if (plist-member spec :local) (plist-get spec :local) t)))))))
  (setq romacs-status-bar--spec-epoch (1+ romacs-status-bar--spec-epoch))
  (force-mode-line-update t))

(defun romacs-status-bar--set-segments (option value)
  "Set OPTION to VALUE and synchronize status-bar segment wiring."
  (set-default-toplevel-value option value)
  (when (fboundp 'romacs-status-bar--sync-segments) (romacs-status-bar--sync-segments)))

;;;; Optional segment helpers

(defvar romacs-mode-line-repeat nil
  "Keys a pending repeat takes, set by `romacs-popup-repeat-echo'.")

(defun romacs-mode-line-repeat-text (map)
  "Return MAP's keys prefixed by the keyboard glyph for the repeat segment."
  (let (keys)
    (map-keymap (lambda (ev bind) (when (and bind (not (consp ev))) (push (key-description (vector ev)) keys))) map)
    (let ((g (romacs-status-bar--glyph 'keyboard)))
      (concat (unless (string-empty-p g) (concat g " ")) (string-join (nreverse keys) " ") " "))))

(defun romacs-status-bar--search ()
  "Return the active incremental search match count, or nil."
  (when (and (bound-and-true-p isearch-mode) (natnump isearch-lazy-count-current)
             (natnump isearch-lazy-count-total) (> isearch-lazy-count-total 0))
    (let ((g (romacs-status-bar--glyph 'search 'romacs-mode-line-dim)))
      (concat "  " (unless (string-empty-p g) (concat g " "))
              (format "%d/%d" isearch-lazy-count-current isearch-lazy-count-total)))))

(defun romacs-status-bar--diagnostics ()
  "Return Flymake error, warning and note counts with glyphs, or nil."
  (when (and (bound-and-true-p flymake-mode) (fboundp 'flymake-diagnostics))
    (let ((counts (list 0 0 0)))
      (dolist (diag (flymake-diagnostics))
        (let ((lvl (flymake--severity (flymake-diagnostic-type diag))))
          (cl-incf (nth (cond ((>= lvl (flymake--severity :error)) 0)
                              ((>= lvl (flymake--severity :warning)) 1) (t 2))
                        counts))))
      (concat "  " (mapconcat (lambda (e) (concat (romacs-status-bar--glyph (nth 0 e) (nth 1 e))
                                                  (propertize (number-to-string (nth 2 e)) 'face (nth 1 e))))
                              (cl-mapcar #'list '(error warning note)
                                         '(romacs-mode-line-error romacs-mode-line-warning romacs-mode-line-info) counts)
                              "")))))

(defun romacs-status-bar--after-flymake-report (&rest _)
  "Refresh cached Flymake diagnostics and mark the status bar stale."
  (when (boundp 'romacs-status-bar--seg-diagnostics)
    (setq-local romacs-status-bar--seg-diagnostics (romacs-status-bar--diagnostics)))
  (force-mode-line-update))

(with-eval-after-load 'flymake
  (advice-add 'flymake--handle-report :after #'romacs-status-bar--after-flymake-report))

(defcustom romacs-status-bar-segments
  '(state position selection
    (search :function romacs-status-bar--search :on (lazy-count-update-hook isearch-mode-end-hook) :priority 90)
    (repeat :var romacs-mode-line-repeat :priority 60)
    centre-align buffer right-align
    global-mode
    (diagnostics :function romacs-status-bar--diagnostics :on (flymake-mode-hook) :priority 70)
    vc major-mode process)
  "Ordered list of segments shown in Romacs's Rust status bar.
Each element is a built-in symbol (`state', `position', `selection',
`buffer', `mode-icon', `buffer-name', `narrow', `modified', `vc',
`major-mode', `process', `minor-modes', `global-mode', `centre-align',
`right-align'), a literal string, `(NAME :var SYMBOL ...)', or
`(NAME :function FN :on (VARS-OR-HOOKS) ...)' with optional `:local',
`:face', `:pill', `:pill-text' and `:priority'."
  :type '(repeat sexp)
  :set #'romacs-status-bar--set-segments)

;;;; Mode and edge-compatibility watchers

(defconst romacs-status-bar--compat-vars
  '(global-mode-string mode-line-misc-info mode-line-modes mode-line-process minor-mode-alist)
  "Compatibility variables watched while `romacs-mode-line-mode' is enabled.")

(defconst romacs-status-bar--icon-vars
  '(romacs-icons-source romacs-icons-ascii romacs-icons--font)
  "Icon option variables watched to refresh cached status-bar glyphs.")

(defvar romacs-mode-line-format '((:eval (or (romacs--status-bar-text) "")))
  "Marker value installed in `mode-line-format' when `romacs-mode-line-mode' is on.
Rust recognises this object and draws the status bar natively; calling
`format-mode-line' directly on it returns the shown bar text.")
(put 'romacs-mode-line-format 'risky-local-variable t)

(defvar romacs-mode-line--gnu-default (default-value 'mode-line-format)
  "GNU's default `mode-line-format' saved before `romacs-mode-line-mode' ran.")

(define-minor-mode romacs-mode-line-mode
  "Enable Romacs's Rust status bar (`romacs-status-bar-segments').
Installs `romacs-mode-line-format' only over GNU's default, leaving any
custom `mode-line-format' untouched; turning off restores GNU's default."
  :global t
  :group 'romacs-mode-line
  (if romacs-mode-line-mode
      (progn
        (romacs-mode-line-pill-faces)
        (romacs-status-bar--refresh-icons)
        (add-hook 'after-change-major-mode-hook #'romacs-status-bar--refresh-mode-icon 90)
        (dolist (v romacs-status-bar--compat-vars) (add-variable-watcher v #'romacs-status-bar--on-var))
        (dolist (v romacs-status-bar--icon-vars) (add-variable-watcher v #'romacs-status-bar--on-icon-var))
        (romacs-status-bar--sync-segments)
        (when (eq (default-value 'mode-line-format) romacs-mode-line--gnu-default)
          (setq-default mode-line-format romacs-mode-line-format)))
    (romacs-status-bar--teardown-user)
    (remove-hook 'after-change-major-mode-hook #'romacs-status-bar--refresh-mode-icon)
    (dolist (v romacs-status-bar--compat-vars) (remove-variable-watcher v #'romacs-status-bar--on-var))
    (dolist (v romacs-status-bar--icon-vars) (remove-variable-watcher v #'romacs-status-bar--on-icon-var))
    (when (eq (default-value 'mode-line-format) romacs-mode-line-format)
      (setq-default mode-line-format romacs-mode-line--gnu-default))))

(add-hook 'enable-theme-functions #'romacs-mode-line-pill-faces)
(add-hook 'disable-theme-functions #'romacs-mode-line-pill-faces)

(provide 'romacs-mode-line)
;;; romacs-mode-line.el ends here
