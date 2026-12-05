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

(defcustom romacs-mail-glyphs
  '((selected . "▌") (unread . "●") (replied . "↩")
    (open . "▾") (closed . "▸") (deep . "┄"))
  "Glyphs mail views draw, by role.
`selected' marks the row or message being read; `unread' and `replied'
mark messages; `open' and `closed' lead a fold (a quote, a subtree);
`deep' stands for reply levels cut from a deep thread's graph."
  :type '(alist :key-type symbol :value-type string)
  :group 'romacs-mail)

(defun romacs-mail-glyph (role &optional face)
  "Return the glyph for ROLE from `romacs-mail-glyphs', in FACE."
  (let ((glyph (or (alist-get role romacs-mail-glyphs) "")))
    (if face (propertize glyph 'face face) glyph)))

;;; Dates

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

(defface romacs-mail-snippet '((t :inherit shadow))
  "A message's snippet: quieter than its text, still easy to read."
  :group 'romacs-mail)

(defface romacs-mail-rail '((t :inherit shadow))
  "Reply graph rails: a quiet neutral."
  :group 'romacs-mail)

(defface romacs-mail-context '((t :inherit shadow))
  "A row shown only for its place in the thread, as a filter's ancestors."
  :group 'romacs-mail)

(defface romacs-mail-match '((t :inherit match))
  "A filter's match in the rows it keeps."
  :group 'romacs-mail)

(defface romacs-mail-selected '((t :inherit hl-line :extend t))
  "The row being read, while its list has the focus."
  :group 'romacs-mail)

(defface romacs-mail-selected-away '((t :inherit hl-line :extend t))
  "The row being read, while the focus is elsewhere (its message)."
  :group 'romacs-mail)

(defface romacs-mail-selected-mark '((t :inherit link :underline nil))
  "The `selected' glyph at the row or message being read."
  :group 'romacs-mail)

(defconst romacs-mail--author-hues
  '(blue magenta green yellow cyan orange bright-blue bright-magenta)
  "Theme hues authors are coloured in, in order; never its dim greys.")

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

(defun romacs-mail-author-face (from)
  "Return the face of sender FROM: the same for them everywhere."
  (aref romacs-mail-author-faces
        (mod (sxhash-equal (downcase (or from ""))) (length romacs-mail-author-faces))))

(defun romacs-mail--hue-colour (hue)
  "The theme's colour for HUE: its palette's, else its ANSI face's."
  (or (and (fboundp 'romacs-theme-color) (romacs-theme-color hue))
      (let ((face (intern-soft (format "ansi-color-%s" hue))))
        (and face (facep face) (face-foreground face nil t)))))

(defun romacs-mail--blend (amount &optional contrast)
  "The default foreground AMOUNT of the way to the background, readable at
CONTRAST (4.5:1 by default), or nil when either is no colour."
  (let ((fg (romacs-color-hex (face-foreground 'default nil t)))
        (bg (romacs-color-hex (face-background 'default nil t))))
    (and fg bg (romacs-color-legible (romacs-color-mix fg bg amount) bg (or contrast 4.5)))))

(defun romacs-mail--tint (amount)
  "The default background AMOUNT of the way to the theme's accent, or nil."
  (let ((bg (romacs-color-hex (face-background 'default nil t)))
        (accent (romacs-color-hex (face-foreground 'romacs-mail-selected-mark nil t))))
    (and bg accent (romacs-color-mix bg accent amount))))

(defun romacs-mail--set-spec (face attrs fallback)
  "Make ATTRS FACE's default spec, else FALLBACK's when ATTRS has a nil value."
  (face-spec-set face `((t ,@(if (cl-loop for (_ v) on attrs by #'cddr always v) attrs fallback)))
                 'face-defface-spec))

(defun romacs-mail--derive-faces (&rest _)
  "Give the author, snippet, rail and selection faces the theme's colours."
  (when (display-graphic-p)
    (cl-loop for hue in romacs-mail--author-hues
             for i from 0
             for colour = (romacs-mail--hue-colour hue)
             do (romacs-mail--set-spec (aref romacs-mail-author-faces i)
                                       (list :foreground (and colour (romacs-color-legible colour)))
                                       `(:inherit ,(aref romacs-mail--author-fallbacks i))))
    (romacs-mail--set-spec 'romacs-mail-snippet (list :foreground (romacs-mail--blend 0.3)) '(:inherit shadow))
    (romacs-mail--set-spec 'romacs-mail-rail (list :foreground (romacs-mail--blend 0.6 2.0)) '(:inherit shadow))
    (romacs-mail--set-spec 'romacs-mail-context (list :foreground (romacs-mail--blend 0.5 3.0)) '(:inherit shadow))
    (romacs-mail--set-spec 'romacs-mail-selected (list :background (romacs-mail--tint 0.3) :extend t)
                           '(:inherit hl-line :extend t))
    (romacs-mail--set-spec 'romacs-mail-selected-away (list :background (romacs-mail--tint 0.14) :extend t)
                           '(:inherit hl-line :extend t))))

(add-hook 'enable-theme-functions #'romacs-mail--derive-faces)
(add-hook 'disable-theme-functions #'romacs-mail--derive-faces)
(romacs-mail--derive-faces)

(provide 'romacs-mail-look)
;;; romacs-mail-look.el ends here
