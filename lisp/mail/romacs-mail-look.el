;;; romacs-mail-look.el --- Mail glyphs, dates and theme-derived faces -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; What mail views draw with, apart from the daemon: the glyphs a user may
;; change, compact dates, and faces derived from the theme when it
;; changes: one colour per author from the theme's hues, and quiet
;; neutrals for snippets, rails and dates blended from its foreground and
;; background, each kept readable.  Derived colours go in as the faces'
;; default specs, so a theme's or the user's own spec still wins.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-icons)
(require 'romacs-theme)
;; The selected row's face inherits `hl-line': its background must exist
;; when faces are derived, or they are only legible off the selection.
(require 'hl-line)

(declare-function romacs-color-oklab "crates/romacs-vm/src/prims/colour.rs" (color))
(declare-function romacs-color-from-oklab "crates/romacs-vm/src/prims/colour.rs" (lab))
(declare-function romacs-color--oklch "crates/romacs-vm/src/prims/colour.rs" (l chroma hue))

(defcustom romacs-mail-glyphs
  '((selected . "▌") (unread . "●") (replied . "↩")
    (open . "▾") (closed . "▸") (deep . "┄") (hit . "◆"))
  "Glyphs mail views draw, by role.
`selected' marks the row or message being read; `unread' and `replied'
mark messages; `open' and `closed' lead a fold (a quote, a subtree);
`deep' stands for reply levels cut from a deep thread's graph; `hit'
marks a message a search or filter matched."
  :type '(alist :key-type symbol :value-type string)
  :group 'romacs-mail)

(defun romacs-mail-glyph (role &optional face)
  "Return the glyph for ROLE from `romacs-mail-glyphs', in FACE."
  (let ((glyph (or (alist-get role romacs-mail-glyphs) "")))
    (if face (propertize glyph 'face face) glyph)))

;;; Dates

(defun romacs-mail-rename-for-subject (placeholder label subject)
  "Rename the current buffer from PLACEHOLDER or `*LABEL: ...*' to
`*LABEL: SUBJECT*' (or `(no subject)' when SUBJECT is blank),
truncated to 40 columns."
  (let ((name (buffer-name))
        (prefix (format "*%s: " label)))
    (when (or (string-prefix-p placeholder name) (string-prefix-p prefix name))
      (let* ((trimmed (if (stringp subject) (string-trim subject) ""))
             (title (if (string-empty-p trimmed) "(no subject)"
                      (truncate-string-to-width trimmed 40 nil nil "…")))
             (target (format "%s%s*" prefix title)))
        (unless (equal name target)
          (rename-buffer target t))))))

(defun romacs-mail-full-date (unix-seconds &optional now)
  "Format UNIX-SECONDS with time of day for open message headers, e.g.
`Nov 27, 14:32' in the same year as NOW or `Nov 27, 2025 14:32' earlier."
  (if (not (numberp unix-seconds))
      ""
    (let* ((now-y (nth 5 (decode-time (or now (float-time)))))
           (msg-t (seconds-to-time unix-seconds))
           (msg-y (nth 5 (decode-time msg-t)))
           (day (string-trim (format-time-string "%e" msg-t))))
      (if (eql now-y msg-y)
          (format "%s %s, %s" (format-time-string "%b" msg-t) day (format-time-string "%H:%M" msg-t))
        (format "%s %s, %d %s" (format-time-string "%b" msg-t) day msg-y (format-time-string "%H:%M" msg-t))))))

(defun romacs-mail-compact-date (unix-seconds &optional now)
  "Format UNIX-SECONDS in at most six columns, relative to NOW.
Minutes, hours or days ago under a week (`12m', `3h', `2d'), else the
month and day this year (`Nov 24'), else the year."
  (if (not (numberp unix-seconds))
      ""
    (let* ((now (or now (float-time)))
           (ago (truncate (- now unix-seconds))))
      (cond
       ((< ago 0) (format-time-string "%b %-d" unix-seconds))
       ((< ago 60) "now")
       ((< ago 3600) (format "%dm" (/ ago 60)))
       ((< ago 86400) (format "%dh" (/ ago 3600)))
       ((< ago (* 7 86400)) (format "%dd" (/ ago 86400)))
       ((equal (format-time-string "%Y" unix-seconds) (format-time-string "%Y" now))
        (format-time-string "%b %-d" unix-seconds))
       (t (format-time-string "%Y" unix-seconds))))))

;;; Faces

(defface romacs-mail-quoted '((t :inherit romacs-mail-snippet))
  "Face for quoted reply lines in message bodies."
  :group 'romacs-mail)

(defface romacs-mail-quoted-deep '((t :inherit shadow))
  "Nested quoted reply lines (depth 2+): quieter than level-1 quotes."
  :group 'romacs-mail)

(defface romacs-mail-unread-mark '((t :inherit romacs-icons-blue))
  "Face for the unread indicator icon."
  :group 'romacs-mail)

(defface romacs-mail-snippet '((t :inherit shadow))
  "A message's snippet: quieter than its text, still easy to read."
  :group 'romacs-mail)

(defface romacs-mail-rail '((t :inherit shadow))
  "Reply graph rails: a quiet neutral."
  :group 'romacs-mail)

(defface romacs-mail-context '((t :inherit shadow))
  "A row shown only for its place in the thread, as a filter's ancestors."
  :group 'romacs-mail)

(defface romacs-mail-match '((t :inherit isearch))
  "Words a search or filter matched, in lists, trees and messages alike:
the theme's search highlight, its text kept readable on it."
  :group 'romacs-mail)

(defface romacs-mail-hit-mark '((t :inherit isearch))
  "The `hit' glyph before a message a search or filter matched."
  :group 'romacs-mail)

(defface romacs-mail-selected '((t :inherit romacs-list-row))
  "The row being read, while its list has the focus: as any list's."
  :group 'romacs-mail)

(defface romacs-mail-selected-away '((t :inherit romacs-list-row))
  "The row being read, while the focus is elsewhere (its message): half
as strong as `romacs-mail-selected'."
  :group 'romacs-mail)

(defface romacs-mail-selected-mark '((t :inherit minibuffer-prompt :weight normal))
  "The `selected' glyph at the row or message being read: the theme's
accent, as its prompt has it."
  :group 'romacs-mail)

(defface romacs-mail-tree-active '((t :inherit warning :weight normal))
  "The selected message's ancestor chain in the reply tree: a warm accent
distinct from the cobalt blue unread nodes on every theme."
  :group 'romacs-mail)

(defconst romacs-mail--author-hues '(70 110 150 185 220 255 290 325)
  "Oklch hues, in degrees, authors are coloured in: evenly apart, none of
them the red an error is shown in (about 30).")

(defconst romacs-mail--chip-hues '(90 165 200 240 275 310)
  "Oklch hues, in degrees, of tag chips without a face of their own.")

(defconst romacs-mail--unread-hue 255
  "Oklch hue, in degrees, of the unread chip: a blue.")

(defconst romacs-mail--amber-hue 75
  "Oklch hue, in degrees, of a flag: amber, never an error's red.")

(defconst romacs-mail-author-faces
  (vconcat (cl-loop for i below (length romacs-mail--author-hues)
                    collect (intern (format "romacs-mail-author-%d" i))))
  "One face per author colour; an author keeps theirs.")

(defconst romacs-mail--author-fallbacks
  [romacs-icons-blue romacs-icons-magenta romacs-icons-green romacs-icons-yellow
   romacs-icons-cyan romacs-icons-orange romacs-icons-blue romacs-icons-magenta]
  "What each author face inherits until a theme gives it a colour.")

(dotimes (i (length romacs-mail-author-faces))
  (custom-declare-face (aref romacs-mail-author-faces i)
                       `((t :inherit ,(aref romacs-mail--author-fallbacks i)))
                       (format "Author colour %d of `romacs-mail-author-faces'." i)
                       :group 'romacs-mail))

(defvar romacs-mail-author-palette nil
  "The author faces one view draws, by address, else nil.
A view with several authors sets it from `romacs-mail-author-palette',
so that no two of its authors share a colour while there are colours to
spare.")

(defun romacs-mail--author-key (from)
  "The address in sender FROM, else FROM itself, in lower case."
  (let ((from (or from "")))
    (downcase (save-match-data
                (if (string-match "<\\([^>]+\\)>" from) (match-string 1 from) (string-trim from))))))

(defun romacs-mail--author-slot (key)
  "The author face KEY prefers: the same one in every view."
  (mod (sxhash-equal key) (length romacs-mail-author-faces)))

(defun romacs-mail-author-palette (messages)
  "Return a palette for the senders of MESSAGES, a sequence of the
daemon's message tables.  From the earliest, each sender takes the face
they prefer, else the next one no earlier sender took, so that authors of
one view differ; a later message never moves an earlier sender's colour.
It maps each address, and each From as given, to its face."
  (let ((count (length romacs-mail-author-faces))
        (first (make-hash-table :test #'equal))
        (froms (make-hash-table :test #'equal))
        (palette (make-hash-table :test #'equal)))
    ;; Each sender's first date, and the Froms they write as.
    (seq-doseq (message messages)
      (let* ((from (or (gethash "from" message) ""))
             (key (or (gethash from froms) (puthash from (romacs-mail--author-key from) froms)))
             (date (or (gethash "date" message) 0)))
        (when (< date (gethash key first most-positive-fixnum))
          (puthash key date first))))
    (let ((taken (make-vector count nil))
          (keys (sort (hash-table-keys first)
                      (lambda (a b) (< (gethash a first) (gethash b first))))))
      (dolist (key keys)
        (let* ((slot (romacs-mail--author-slot key))
               (free (cl-loop for i below count
                              for s = (mod (+ slot i) count)
                              unless (aref taken s) return s)))
          (when free (aset taken free t))
          (puthash key (aref romacs-mail-author-faces (or free slot)) palette))))
    (maphash (lambda (from key) (puthash from (gethash key palette) palette)) froms)
    palette))

(defun romacs-mail-author-face (from)
  "Return the face of sender FROM: theirs in `romacs-mail-author-palette',
else the one they prefer."
  (or (and romacs-mail-author-palette
           (or (gethash from romacs-mail-author-palette)
               (gethash (romacs-mail--author-key from) romacs-mail-author-palette)))
      (aref romacs-mail-author-faces (romacs-mail--author-slot (romacs-mail--author-key from)))))

(defun romacs-mail--hue-colour (degrees)
  "The colour at Oklch hue DEGREES that reads on the theme's background
at 5.5:1, one chroma for every hue, so that hues alone tell colours
apart.  It starts nearer the background than the text and moves toward
the text only until it reads: a light theme's colours stay colours, not
near-black.  Nil when the theme has no colours."
  (let ((fg (romacs-color-hex (face-foreground 'default nil t)))
        (bg (romacs-color-hex (face-background 'default nil t))))
    (when (and fg bg)
      (let* ((fl (car (romacs-color-oklab fg)))
             (bl (car (romacs-color-oklab bg)))
             (step (if (> fl bl) 0.01 -0.01))
             (hue (* degrees (/ float-pi 180)))
             (lightness (+ bl (* 0.4 (- fl bl))))
             (colour nil))
        ;; Lightness alone moves, in Oklch, so the chroma that tells hues
        ;; apart stays as far as the gamut allows.
        (while (progn (setq colour (romacs-color-from-oklab (romacs-color--oklch lightness 0.13 hue)))
                      (and (< (romacs-color-contrast colour bg) 5.5) (< 0 lightness 1)))
          (setq lightness (+ lightness step)))
        colour))))

(defun romacs-mail--selection-background ()
  "The background of a selected list row, or nil when it has none."
  (romacs-color-hex (face-background 'romacs-list-row nil t)))

(defun romacs-mail--blend (amount &optional contrast)
  "The default foreground AMOUNT of the way to the background, readable at
CONTRAST (4.5:1 by default) on the background and on a selected row's,
or nil when either is no colour."
  (let ((fg (romacs-color-hex (face-foreground 'default nil t)))
        (bg (romacs-color-hex (face-background 'default nil t)))
        (selected (romacs-mail--selection-background))
        (contrast (or contrast 4.5)))
    (when (and fg bg)
      (let ((colour (romacs-color-legible (romacs-color-mix fg bg amount) bg contrast)))
        (if selected (romacs-color-legible colour selected contrast) colour)))))

(defun romacs-mail--half-selection ()
  "Half of the way from the background to a selected row's, or nil."
  (let ((bg (romacs-color-hex (face-background 'default nil t)))
        (selected (romacs-mail--selection-background)))
    (and bg selected (romacs-color-mix bg selected 0.5))))

(defun romacs-mail--set-spec (face attrs fallback)
  "Make ATTRS FACE's default spec, else FALLBACK's when ATTRS has a nil value.
A face not defined yet is left to its `defface'."
  (when (facep face)
    (face-spec-set face `((t ,@(if (cl-loop for (_ v) on attrs by #'cddr always v) attrs fallback)))
                   'face-defface-spec)))

(defun romacs-mail--match-colours ()
  "The match face's (BACKGROUND FOREGROUND), from the theme's `isearch'
background with whichever of its foreground and the text's reads best
on it, pushed toward 7:1 (a margin over 4.5 that antialiased glyphs
need); where black or white cannot reach 5.5:1, the fill moves the rest,
its hue kept, away from the text.  Nil without colours."
  (let ((fill (romacs-color-hex (face-background 'isearch nil t)))
        (candidates (delq nil (list (romacs-color-hex (face-foreground 'isearch nil t))
                                    (romacs-color-hex (face-foreground 'default nil t))
                                    (romacs-color-hex (face-background 'default nil t))))))
    (when (and fill candidates)
      (let ((best (car (sort candidates (lambda (a b) (> (romacs-color-contrast a fill)
                                                         (romacs-color-contrast b fill)))))))
        (let ((text (romacs-color-legible best fill 7.0)))
          (list (or (romacs-color-legible fill text 5.5) fill) text))))))

(defun romacs-mail--derive-neutral-faces ()
  "Derive theme-matched quote, snippet, rail, match, and selection faces."
  (romacs-mail--set-spec 'romacs-mail-quoted (list :foreground (romacs-mail--blend 0.25 5.5))
                         '(:inherit romacs-mail-snippet))
  (romacs-mail--set-spec 'romacs-mail-quoted-deep
                         (list :foreground (romacs-mail--blend 0.56 3.5) :slant 'italic)
                         '(:inherit romacs-mail-context :slant italic))
  (romacs-mail--set-spec 'romacs-mail-snippet (list :foreground (romacs-mail--blend 0.3)) '(:inherit shadow))
  (romacs-mail--set-spec 'romacs-mail-rail (list :foreground (romacs-mail--blend 0.6 3.0)) '(:inherit shadow))
  (romacs-mail--set-spec 'romacs-mail-context (list :foreground (romacs-mail--blend 0.65 3.0)) '(:inherit shadow))
  (pcase-let ((`(,fill ,text) (romacs-mail--match-colours))
              (bg (romacs-color-hex (face-background 'default nil t))))
    (romacs-mail--set-spec 'romacs-mail-match (list :background fill :foreground text :weight 'bold)
                           '(:inherit isearch))
    (romacs-mail--set-spec 'romacs-mail-hit-mark (list :foreground (and fill bg (romacs-color-legible fill bg 3.0)))
                           '(:inherit isearch)))
  (romacs-mail--set-spec 'romacs-mail-selected-away
                         (list :background (romacs-mail--half-selection) :extend t)
                         '(:inherit romacs-list-row)))

(defun romacs-mail--derive-faces (&rest _)
  "Give the author, snippet, rail, quote and selection faces the theme's colours."
  (when (display-graphic-p)
    (cl-loop for hue in romacs-mail--author-hues
             for i from 0
             do (romacs-mail--set-spec (aref romacs-mail-author-faces i)
                                       (list :foreground (romacs-mail--hue-colour hue))
                                       `(:inherit ,(aref romacs-mail--author-fallbacks i))))
    (cl-loop for hue in romacs-mail--chip-hues
             for i from 0
             do (romacs-mail--set-spec (intern (format "romacs-mail-tag-%d" i))
                                       (list :foreground (romacs-mail--hue-colour hue) :inherit 'romacs-mail-tag)
                                       '(:inherit romacs-mail-tag)))
    (let ((unread (romacs-mail--hue-colour romacs-mail--unread-hue)))
      (romacs-mail--set-spec 'romacs-mail-unread-mark (list :foreground unread) '(:inherit romacs-icons-blue))
      (romacs-mail--set-spec 'romacs-mail-tag-unread
                             (list :foreground unread :weight 'bold :inherit 'romacs-mail-tag)
                             '(:inherit (romacs-icons-blue romacs-mail-tag) :weight bold)))
    (let ((amber (romacs-mail--hue-colour romacs-mail--amber-hue))
          (chain (romacs-mail--hue-colour 38)))
      (romacs-mail--set-spec 'romacs-mail-flag-mark (list :foreground amber) '(:inherit warning))
      (romacs-mail--set-spec 'romacs-mail-tag-flagged (list :foreground amber :inherit 'romacs-mail-tag)
                             '(:inherit (warning romacs-mail-tag)))
      (romacs-mail--set-spec 'romacs-mail-tree-active (list :foreground chain) '(:inherit warning)))
    (romacs-mail--set-spec 'romacs-mail-muted (list :foreground (romacs-mail--blend 0.3)) '(:inherit font-lock-doc-face))
    (let ((fg (romacs-color-hex (face-foreground 'default nil t)))
          (bg (romacs-color-hex (face-background 'default nil t))))
      (romacs-mail--set-spec 'romacs-mail-subject (list :foreground (and fg bg (romacs-color-legible fg bg 7.0)))
                             '(:inherit default)))
    (romacs-mail--derive-neutral-faces)))

(add-hook 'enable-theme-functions #'romacs-mail--derive-faces)
(add-hook 'disable-theme-functions #'romacs-mail--derive-faces)
(romacs-mail--derive-faces)

(defun romacs-mail-state-slots (glyphs)
  "Lay GLYPHS (strings or nil) in fixed two-column slots from column 1.
An empty slot uses two plain spaces so unmarked rows stay on the native
fast path."
  (let ((col 1) (out (list " ")))
    (dolist (glyph glyphs)
      (setq col (+ col 2))
      (push (if glyph
                (concat glyph (propertize " " 'display `(space :align-to ,col)))
              "  ")
            out))
    (apply #'concat (nreverse out))))

(defun romacs-mail-attribution-p (line)
  "Return non-nil when LINE looks like a reply attribution (`... writes:')."
  (string-match-p "\\(?:writes\\|wrote\\):[ \t]*\\'" line))

(defun romacs-mail-propertize-quote (line &optional key)
  "Propertize quoted LINE with rail markers and depth-appropriate quote face.
When KEY is non-nil, attach `romacs-mail-fold' KEY."
  (let* ((trimmed (string-trim-left line))
         (markers (if (string-match "\\`\\(?:>[ \t]*\\)+" trimmed) (match-end 0) 1))
         (prefix-end (+ (- (length line) (length trimmed)) markers))
         (depth (cl-count ?> (substring line 0 prefix-end)))
         (body-face (if (>= depth 2) 'romacs-mail-quoted-deep 'romacs-mail-quoted))
         (res (concat (propertize (substring line 0 prefix-end) 'face 'romacs-mail-rail)
                      (propertize (substring line prefix-end) 'face body-face)
                      "\n")))
    (when key (put-text-property 0 (length res) 'romacs-mail-fold key res))
    res))

(provide 'romacs-mail-look)
;;; romacs-mail-look.el ends here
