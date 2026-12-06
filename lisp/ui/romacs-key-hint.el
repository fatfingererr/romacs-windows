;;; romacs-key-hint.el --- Key hints from the buffer's own bindings  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; UI text names commands, never keys: a key is looked up in the current
;; buffer's active keymaps when the text is drawn, so a hint shows what
;; the buffer really runs: its own maps (minor modes, local, global), never a
;; transient map or a map at point, which come and go while a hint shows.  `romacs-key-hints' makes a hint line from
;; commands, `romacs-key-hints-after' one that fits its window;
;; `romacs-key-hint' resolves the \\=\\[COMMAND] of a sentence.
;; Both keep their result per buffer until its keymaps change, for mode
;; and header lines, which redisplay asks for far more often than a key
;; is rebound.
;;
;; Every GUI regime loads this before the terminal; a library that can load
;; in batch, as the scaling probes load the agents' pages, requires it.

;;; Code:

(declare-function keymap-popup-command-description "keymap-popup" (keymap command))

(defconst romacs-key-hint--untyped-events
  '(menu-bar tool-bar tab-bar header-line mode-line remap keymap-popup)
  "Events no keyboard types, which a hint never shows.")

(defvar-local romacs-key-hint--kept nil
  "(GENERATION MAPS . TABLE): this buffer's hints since its keymaps changed.")

(defun romacs-key-hint--maps ()
  "The current buffer's own keymaps, in precedence order."
  (delq nil (append (current-minor-mode-maps) (list (current-local-map) (current-global-map)))))

(defun romacs-key-hint--cached (key make)
  "The hint cached under KEY in this buffer, else MAKE's value, cached."
  (let ((generation (romacs--keymap-generation))
        (maps (romacs-key-hint--maps)))
    (unless (and (eql (car romacs-key-hint--kept) generation)
                 (let ((kept (cadr romacs-key-hint--kept)) (now maps))
                   (while (and kept now (eq (car kept) (car now)))
                     (setq kept (cdr kept) now (cdr now)))
                   (not (or kept now))))
      (setq romacs-key-hint--kept (cons generation (cons maps (make-hash-table :test 'equal)))))
    (let ((table (cddr romacs-key-hint--kept)))
      (or (gethash key table) (puthash key (funcall make) table)))))

(defun romacs-key-hint--typed-p (key)
  "Whether KEY is typed on a keyboard: no menu, bar, remap or mouse event."
  (seq-every-p (lambda (event)
                 (or (integerp event)
                     (and (symbolp event)
                          (not (memq event romacs-key-hint--untyped-events))
                          (not (string-match-p "mouse\\|wheel\\|drag" (symbol-name event))))))
               key))

(defun romacs-key-hint--binding (key maps)
  "What KEY runs in MAPS, the first of them that binds it."
  (seq-some (lambda (map)
              (let ((binding (lookup-key map key)))
                (and binding (not (numberp binding)) binding)))
            maps))

(defun romacs-key-hint-key (command)
  "The first typed key that runs COMMAND in the current buffer, or nil.
A key another binding shadows is never returned."
  (let ((maps (romacs-key-hint--maps)))
    (seq-find (lambda (key)
                (and (romacs-key-hint--typed-p key) (eq (romacs-key-hint--binding key maps) command)))
              (where-is-internal command maps))))

(defun romacs-key-hint--described (command)
  "COMMAND's popup description in the current buffer's own keymaps, or nil."
  (and (fboundp 'keymap-popup-command-description)
       (seq-some (lambda (map) (keymap-popup-command-description map command))
                 (delq nil (append (current-minor-mode-maps) (list (current-local-map)))))))

(defun romacs-key-hint--derived (command)
  "COMMAND's name past the words it shares with the major mode's, as words."
  (let ((words (split-string (symbol-name command) "-"))
        (mode (split-string (symbol-name major-mode) "-")))
    (while (and (cdr words) (equal (car words) (car mode)))
      (setq words (cdr words) mode (cdr mode)))
    (string-join words " ")))

(defun romacs-key-hint-label (command)
  "A short label for COMMAND in the current buffer.
Its popup description, lower-cased as a hint reads, else words from its name."
  (if-let* ((text (romacs-key-hint--described command)))
      (if (string-match-p "\\`[[:upper:]][[:lower:]]" text)
          (concat (downcase (substring text 0 1)) (substring text 1))
        text)
    (romacs-key-hint--derived command)))

(defconst romacs-key-hint--names '(("<backtab>" . "S-TAB"))
  "Function keys `key-description' names as no keyboard is labelled, and
the names a hint shows for them.")

(defun romacs-key-hint-description (key)
  "KEY as a hint shows it: `key-description', a function key named as the
keyboard has it (`romacs-key-hint--names')."
  (let ((text (key-description key)))
    (dolist (name romacs-key-hint--names text)
      (setq text (string-replace (car name) (cdr name) text)))))

(defun romacs-key-hint--piece (spec face)
  "SPEC, a command or (COMMAND . LABEL), as `KEY label', or nil when unbound."
  (let ((command (if (consp spec) (car spec) spec)))
    (when-let* ((key (romacs-key-hint-key command)))
      (concat (propertize (romacs-key-hint-description key) 'face 'help-key-binding)
              " "
              (propertize (if (consp spec) (cdr spec) (romacs-key-hint-label command))
                          'face face)))))

(defun romacs-key-hint--line (specs face max-cols separator)
  "The hints of SPECS in FACE, joined by SEPARATOR, whole ones within MAX-COLS."
  (let ((sep (propertize separator 'face face))
        (line ""))
    (catch 'full
      (dolist (piece (delq nil (mapcar (lambda (spec) (romacs-key-hint--piece spec face)) specs)))
        (let ((next (if (string-empty-p line) piece (concat line sep piece))))
          (when (and max-cols (> (string-width next) max-cols))
            (throw 'full nil))
          (setq line next))))
    line))

(defun romacs-key-hints (commands &optional face max-cols separator)
  "A hint line `KEY label · KEY label' for COMMANDS in the current buffer.
Each element of COMMANDS is a command, labelled by its popup description
in the buffer's keymaps (`romacs-key-hint-label'), or (COMMAND . LABEL).
Its key is the first one that runs it in the buffer now, in
`help-key-binding'; a command no key runs drops out.  Labels and
SEPARATOR (default \" · \") are in FACE.  With MAX-COLS, only the
leading hints that fit whole in that many columns are kept."
  (let ((separator (or separator " · ")))
    (romacs-key-hint--cached
     (list commands face max-cols separator)
     (lambda () (romacs-key-hint--line commands face max-cols separator)))))

(defun romacs-key-hints-after (prefix commands &optional face)
  "PREFIX, then the hints of COMMANDS in FACE (`romacs-key-hints') that fit
whole in the rest of the selected window's width.
A header or mode line's `:eval' runs with its own window selected, so
there it fits that window.  Order COMMANDS most important first: the
last ones drop as the window narrows."
  (concat prefix (romacs-key-hints commands face (max 0 (- (window-width) (string-width prefix))))))

(defun romacs-key-hint (text &optional face)
  "TEXT, a sentence, through `substitute-command-keys' in the current buffer.
Each \\=\\[COMMAND] becomes the key that runs it in this buffer now; the
rest of TEXT is in FACE.  For a hint line of commands use `romacs-key-hints'."
  (romacs-key-hint--cached
   (list text face)
   (lambda ()
     (let ((hint (let ((overriding-terminal-local-map nil)
                       (overriding-local-map nil))
                   (substitute-command-keys text))))
       (when face (add-face-text-property 0 (length hint) face t hint))
       hint))))

(provide 'romacs-key-hint)
;;; romacs-key-hint.el ends here
