;;; romacs-ui-faces.el --- The in-buffer UI kit's theme-derived faces  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; The faces of lisp/ui/romacs-ui.el's rules, pills, chips, hues, callouts
;; and motion marks.  Each `defface' inherits a semantic face, so batch
;; and a theme without colours still draw; on a graphic display
;; `romacs-ui-faces-derive' computes their colours from the theme's own
;; (default, glow, glass, `success', `warning', `error', `shadow') and the
;; Oklch hue wheel, every foreground floored for contrast against what it
;; is drawn over: the buffer, and the floating glass a badge shows on.
;; They follow every theme switch on `romacs-chrome-faces-functions'.
;;
;; Derivation is pure: `romacs-ui-faces-derive' maps a plist of colours to
;; (FACE . ATTRIBUTES); `romacs-ui-faces-refresh' reads the theme and
;; applies what changed.

;;; Code:

(require 'cl-lib)
(require 'romacs-theme)
(require 'romacs-faces)

(defvar romacs-chrome-faces-functions)
(defvar romacs-chrome-mark-red)
(declare-function romacs-chrome--chromatic "romacs-chrome" (color))
(declare-function romacs-color-from-oklab "crates/romacs-vm/src/prims/colour.rs" (lab))
(declare-function romacs-color--oklch "crates/romacs-vm/src/prims/colour.rs" (l chroma hue))
(declare-function romacs-color-oklab "crates/romacs-vm/src/prims/colour.rs" (hex))

(defgroup romacs-ui nil
  "Romacs's shared in-buffer UI kit: rules, pills, chips, callouts, motion."
  :group 'romacs)

(defconst romacs-ui-tones '(accent info success warning error muted)
  "The tones pills and chips come in, each a theme role.")

(defconst romacs-ui-callout-tones '(info warning note error)
  "The tones a callout comes in.")

(defconst romacs-ui-hues '(70 110 150 185 220 255 290 325)
  "Oklch hues, in degrees, of `romacs-ui-hue-faces': evenly apart, none of
them the red an error is shown in (about 30).")

(defconst romacs-ui-faces--fallbacks
  '((accent . romacs-layer-glow) (info . font-lock-type-face) (success . success)
    (warning . warning) (error . error) (muted . shadow) (note . romacs-layer-glow))
  "What each tone's faces inherit until a theme gives them colours.")

;;;; Faces

(defface romacs-ui-rule '((t :inherit shadow))
  "A crisp hairline rule: the GPU draws it in this face's foreground.")

(defface romacs-ui-rule-accent '((t :inherit romacs-layer-glow))
  "An accented rule, in the theme's accent.")

(defface romacs-ui-rule-label '((t :inherit shadow))
  "The label and meta text of a labelled rule.")

(defface romacs-ui-pill '((t :inherit romacs-layer-glass))
  "A lifted glass pill: a band standing off the buffer's background.")

(defface romacs-ui-chip '((t :inherit shadow :box (:line-width (-1 . -1))))
  "A compact chip with a 1px inset hairline box.")

(defun romacs-ui-faces--tone-face (kind tone)
  "The face of KIND (`pill', `chip', `callout' or `callout-rail') in TONE."
  (intern (format "romacs-ui-%s-%s" kind tone)))

(dolist (tone romacs-ui-tones)
  (let ((base (alist-get tone romacs-ui-faces--fallbacks)))
    (custom-declare-face (romacs-ui-faces--tone-face 'pill tone)
                         `((t :inherit (,base romacs-ui-pill)))
                         (format "A glass pill in the %s tone." tone) :group 'romacs-ui)
    (custom-declare-face (romacs-ui-faces--tone-face 'chip tone)
                         `((t :inherit ,base :box (:line-width (-1 . -1))))
                         (format "A boxed chip in the %s tone." tone) :group 'romacs-ui)))

(defconst romacs-ui-hue-faces
  (vconcat (mapcar (lambda (i) (intern (format "romacs-ui-hue-%d" i)))
                   (number-sequence 0 (1- (length romacs-ui-hues)))))
  "One face per hue of `romacs-ui-hues'; `romacs-ui-hue-face' picks one by key.")

(let ((fallbacks [font-lock-constant-face font-lock-string-face font-lock-type-face
                  font-lock-function-name-face font-lock-keyword-face font-lock-variable-name-face
                  font-lock-builtin-face font-lock-preprocessor-face]))
  (dotimes (i (length romacs-ui-hue-faces))
    (custom-declare-face (aref romacs-ui-hue-faces i) `((t :inherit ,(aref fallbacks i)))
                         (format "Hue %d of the Oklch wheel, legible on the background." i)
                         :group 'romacs-ui)))

(defface romacs-ui-kv-label '((t :inherit shadow))
  "The label column of a key-value block.")

(defface romacs-ui-section-heading '((t :inherit bold))
  "A section heading's title.")

(defface romacs-ui-callout-rail '((t :inherit romacs-layer-glow))
  "A callout's left rail, in the accent where its tone gives no colour.")

(dolist (tone romacs-ui-callout-tones)
  (let ((base (alist-get tone romacs-ui-faces--fallbacks)))
    (custom-declare-face (romacs-ui-faces--tone-face 'callout tone) '((t :extend t))
                         (format "A %s callout's tinted band." tone) :group 'romacs-ui)
    (custom-declare-face (romacs-ui-faces--tone-face 'callout-rail tone)
                         `((t :inherit (,base romacs-ui-callout-rail)))
                         (format "A %s callout's rail and title." tone) :group 'romacs-ui)))

(defface romacs-ui-mark '((t :inherit error :weight bold))
  "The Romacs mark's R: the brand red, legible on the background.")

(defface romacs-ui-mark-accent '((t :inherit romacs-layer-glow))
  "The Romacs mark's accent (its crescent and glints).")

(defface romacs-ui-beacon '((t :inherit success))
  "A status beacon's dot.")

(defface romacs-ui-flash '((t :inherit romacs-layer-glow))
  "The colour a flash washes text in.")

;;;; Colours

(defun romacs-ui-hue-colour (degrees &optional bg fg contrast)
  "The colour at Oklch hue DEGREES that reads on BG at CONTRAST (5.5:1 by
default), one chroma for every hue, so that hues alone tell colours apart.
BG and FG, #rrggbb, default to the theme's.  It starts nearer BG than FG
and moves toward FG only until it reads: a light theme's colours stay
colours, not near-black.  Nil when the theme has no colours."
  (let ((fg (or fg (romacs-color-hex (face-foreground 'default nil t))))
        (bg (or bg (romacs-color-hex (face-background 'default nil t))))
        (contrast (or contrast 5.5)))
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
                      (and (< (romacs-color-contrast colour bg) contrast) (< 0 lightness 1)))
          (setq lightness (+ lightness step)))
        colour))))

(defun romacs-ui-faces--on (colour backgrounds minimum)
  "COLOUR floored at MINIMUM on every one of BACKGROUNDS, or nil."
  (and colour (romacs-color-floor-on colour (delq nil backgrounds) minimum)))

(defun romacs-ui-faces--tint (bg tone fg)
  "BG tinted toward TONE, at most 20%, as far as FG still reads on it at
7:1, or a low-contrast theme's text at nine tenths of its own contrast."
  (let ((floor (min 7.0 (* 0.92 (romacs-color-contrast fg bg)))) (amount 0.2) tint)
    (while (progn (setq tint (romacs-color-mix bg tone amount))
                  (and (< (romacs-color-contrast fg tint) floor) (> amount 0.02)))
      (setq amount (- amount 0.02)))
    tint))

(defun romacs-ui-faces--surface (bg fg)
  "The pills' lifted surface: BG banded toward FG, as `romacs-color-band'."
  (or (romacs-color-band bg fg 1.15) (romacs-color-mix bg fg 0.12)))

;;;; Derivation

(defun romacs-ui-faces--tone (colours tone)
  "TONE's source colour in COLOURS (`romacs-ui-faces-derive')."
  (pcase tone
    ('note (or (plist-get colours :note) (plist-get colours :accent)))
    ('muted (or (plist-get colours :muted) (romacs-color-mix (plist-get colours :fg) (plist-get colours :bg) 0.45)))
    (_ (or (plist-get colours (intern (format ":%s" tone))) (plist-get colours :accent)))))

(defun romacs-ui-faces--rules (colours)
  "The rule faces' attributes from COLOURS."
  (let ((bg (plist-get colours :bg)) (fg (plist-get colours :fg)) (glass (plist-get colours :glass)))
    `((romacs-ui-rule :foreground ,(romacs-ui-faces--on (romacs-color-mix bg fg 0.26) (list bg glass) 1.6))
      (romacs-ui-rule-accent :foreground ,(romacs-ui-faces--on (plist-get colours :accent) (list bg glass) 3.0))
      (romacs-ui-rule-label :foreground ,(romacs-ui-faces--on (romacs-color-mix fg bg 0.4) (list bg glass) 4.5)))))

(defun romacs-ui-faces--pills (colours)
  "The pill faces' attributes from COLOURS: tone text on a lifted surface."
  (let* ((bg (plist-get colours :bg)) (fg (plist-get colours :fg))
         (surface (romacs-ui-faces--surface bg fg)))
    (cons `(romacs-ui-pill :background ,surface :foreground ,(romacs-ui-faces--on fg (list surface) 7.0))
          (mapcar (lambda (tone)
                    (list (romacs-ui-faces--tone-face 'pill tone) :inherit 'romacs-ui-pill
                          :foreground (romacs-ui-faces--on (romacs-ui-faces--tone colours tone) (list surface) 4.5)
                          :weight (if (eq tone 'muted) 'normal 'semibold)))
                  romacs-ui-tones))))

(defun romacs-ui-faces--chip (colours tone)
  "TONE's chip attributes from COLOURS: tone text, a hairline box of it."
  (let* ((bg (plist-get colours :bg)) (glass (plist-get colours :glass))
         (ink (romacs-ui-faces--on (if tone (romacs-ui-faces--tone colours tone) (plist-get colours :fg))
                                   (list bg glass) 4.5)))
    (list :foreground ink
          :box (list :line-width '(-1 . -1)
                     :color (romacs-ui-faces--on (romacs-color-mix bg ink 0.5) (list bg glass) 2.0)))))

(defun romacs-ui-faces--chips (colours)
  "The chip faces' attributes from COLOURS."
  (cons (cons 'romacs-ui-chip (romacs-ui-faces--chip colours 'muted))
        (mapcar (lambda (tone) (cons (romacs-ui-faces--tone-face 'chip tone) (romacs-ui-faces--chip colours tone)))
                romacs-ui-tones)))

(defun romacs-ui-faces--hues (colours)
  "The hue wheel's attributes from COLOURS."
  (let ((bg (plist-get colours :bg)) (fg (plist-get colours :fg)) (i -1))
    (mapcar (lambda (hue)
              (list (aref romacs-ui-hue-faces (setq i (1+ i))) :foreground (romacs-ui-hue-colour hue bg fg)))
            romacs-ui-hues)))

(defun romacs-ui-faces--callouts (colours)
  "The callout bands' and rails' attributes from COLOURS."
  (let ((bg (plist-get colours :bg)) (fg (plist-get colours :fg)))
    (cons `(romacs-ui-callout-rail :foreground ,(romacs-ui-faces--on (plist-get colours :accent) (list bg) 3.0))
          (mapcan (lambda (tone)
                    (let* ((ink (romacs-ui-faces--tone colours tone))
                           (tint (romacs-ui-faces--tint bg ink fg)))
                      (list (list (romacs-ui-faces--tone-face 'callout tone) :background tint :extend t)
                            (list (romacs-ui-faces--tone-face 'callout-rail tone) :weight 'bold
                                  :foreground (romacs-ui-faces--on ink (list tint) 4.5)))))
                  romacs-ui-callout-tones))))

(defun romacs-ui-faces--structure (colours)
  "The key-value, heading and motion faces' attributes from COLOURS."
  (let* ((bg (plist-get colours :bg)) (fg (plist-get colours :fg)) (glass (plist-get colours :glass))
         (on (list bg glass)))
    `((romacs-ui-kv-label :foreground ,(romacs-ui-faces--on (romacs-color-mix fg bg 0.42) on 4.5))
      (romacs-ui-section-heading :weight bold :foreground ,(romacs-ui-faces--on fg on 7.0))
      (romacs-ui-mark :weight bold :foreground ,(romacs-ui-faces--on (plist-get colours :mark) on 3.0))
      (romacs-ui-mark-accent :foreground ,(romacs-ui-faces--on (plist-get colours :accent) on 3.0))
      (romacs-ui-beacon :foreground ,(romacs-ui-faces--on (plist-get colours :success) on 3.0))
      (romacs-ui-flash :foreground ,(plist-get colours :accent)))))

(defun romacs-ui-faces-derive (colours)
  "The kit's faces as ((FACE . ATTRIBUTES) ...) for COLOURS, a plist of
#rrggbb colours: :bg and :fg (required, else nil), :glass (the floating
layers' background), :accent, :info, :note, :success, :warning, :error,
:muted and :mark (the Romacs R's red).  Pure: every foreground is floored for
contrast against the backgrounds it is drawn on."
  (when (and (plist-get colours :bg) (plist-get colours :fg))
    (let ((colours (if (plist-get colours :accent) colours
                     (plist-put (copy-sequence colours) :accent (plist-get colours :fg)))))
      (append (romacs-ui-faces--rules colours) (romacs-ui-faces--pills colours)
              (romacs-ui-faces--chips colours) (romacs-ui-faces--hues colours)
              (romacs-ui-faces--callouts colours) (romacs-ui-faces--structure colours)))))

;;;; The theme's colours

(defun romacs-ui-faces--hex (face &optional background)
  "FACE's realised foreground, or background when BACKGROUND, as #rrggbb;
nil for a face not defined."
  (and (facep face)
       (romacs-color-hex (if background (face-background face nil t) (face-foreground face nil t)))))

(defun romacs-ui-faces--accent ()
  "The theme's accent: its glow when that has a hue, else its link, else text."
  (let ((glow (romacs-ui-faces--hex 'romacs-layer-glow)) (link (romacs-ui-faces--hex 'link)))
    (or (and (fboundp 'romacs-chrome--chromatic)
             (or (and glow (romacs-chrome--chromatic glow)) (and link (romacs-chrome--chromatic link))))
        glow link)))

(defun romacs-ui-faces-colours ()
  "The theme's colours `romacs-ui-faces-derive' takes, read from its faces."
  (let ((bg (romacs-ui-faces--hex 'default t)) (fg (romacs-ui-faces--hex 'default)))
    (list :bg bg :fg fg
          :glass (romacs-ui-faces--hex 'romacs-layer-glass t)
          :accent (romacs-ui-faces--accent)
          :info (and bg fg (romacs-ui-hue-colour 245 bg fg))
          :note (and bg fg (romacs-ui-hue-colour 295 bg fg))
          :success (romacs-ui-faces--hex 'success) :warning (romacs-ui-faces--hex 'warning)
          :error (romacs-ui-faces--hex 'error) :muted (romacs-ui-faces--hex 'shadow)
          :mark (or (and (boundp 'romacs-chrome-mark-red) romacs-chrome-mark-red)
                    (romacs-ui-faces--hex 'error)))))

(defun romacs-ui-faces--set (face attributes)
  "Make ATTRIBUTES, those with a value, FACE's default spec, when it changed."
  (let* ((kept (cl-loop for (key value) on attributes by #'cddr when value append (list key value)))
         (spec `((t ,@kept))))
    (when (and kept (facep face) (not (equal spec (get face 'face-defface-spec))))
      (face-spec-set face spec 'face-defface-spec))))

(defun romacs-ui-faces-refresh (&rest _)
  "Give the kit's faces the theme's colours (`romacs-ui-faces-derive').
On `romacs-chrome-faces-functions', once the chrome set the glow and glass;
a display without colours (batch) keeps their inherited specs."
  (pcase-dolist (`(,face . ,attributes) (romacs-ui-faces-derive (romacs-ui-faces-colours)))
    (romacs-ui-faces--set face attributes)))

(add-hook 'romacs-chrome-faces-functions #'romacs-ui-faces-refresh)
(romacs-ui-faces-refresh)

(provide 'romacs-ui-faces)
;;; romacs-ui-faces.el ends here
