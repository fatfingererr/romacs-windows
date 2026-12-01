;;; romacs-effects.el --- Customization for Romacs visual effects  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; Every renderer effect is configured through `defcustom', the way
;; `blink-cursor-interval' and friends are: one option per property, with a
;; type, a docstring and a group.  There is no public setter function.  Setting
;; an option with `setq' or through \\[customize] is the whole interface.
;;
;; The properties themselves are defined in Rust and published by
;; `romacs-effect-schema', which reports each property's kind, its bounds and,
;; for a symbol-valued property, the names it accepts.  Option
;; `romacs-EFFECT-PROPERTY' holds EFFECT's PROPERTY, and
;; `romacs-effects--connect' watches each one, so any way of setting it
;; reaches the renderer (`setq', `setopt', `let', \[customize]).  It also
;; warns at load time about a property with no option, so a property renamed
;; in Rust is a warning here rather than a value that is silently ignored.

;;; Code:

(defgroup romacs nil
  "The Romacs renderer."
  :group 'frames
  :prefix "romacs-")

(defgroup romacs-cursor nil
  "The cursor's motion and look.
Blinking is GNU's `blink-cursor-mode'."
  :group 'romacs
  :prefix "romacs-cursor-")

;;;; Cursor

(defcustom romacs-cursor-motion-enabled t
  "Whether the cursor slides between positions instead of jumping.
When nil the cursor is drawn at its new position on the next frame."
  :type 'boolean
  :group 'romacs-cursor)

(defcustom romacs-cursor-motion-speed 1.0
  "How fast the cursor travels, as a multiplier.
Higher is faster.  Interacts with `romacs-cursor-motion-style': a style with
its own duration uses `romacs-cursor-motion-duration' instead."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-cursor-motion-style 'neovide
  "The curve the cursor follows between positions.

`neovide' moves each corner on its own spring.  A short move, within two
cells and one row, carries the cursor whole in
`romacs-cursor-motion-short-duration'.  A longer jump, or a move to another
window, stretches the cursor along its travel: the leading corners arrive
first, by `romacs-cursor-motion-trail-size', and the jump takes
`romacs-cursor-motion-duration', longer as it is farther.
`exponential' eases toward the target without a fixed arrival time.
`critically-damped-spring' arrives as fast as possible without overshooting.
The remaining choices are fixed-duration curves and use
`romacs-cursor-motion-duration'."
  :type '(choice (const neovide)
                 (const exponential)
                 (const critically-damped-spring)
                 (const linear)
                 (const ease-out-quad)
                 (const ease-out-cubic)
                 (const ease-out-expo)
                 (const ease-in-out-cubic))
  :group 'romacs-cursor)

(defcustom romacs-cursor-motion-duration 0.1
  "Seconds the cursor takes to reach its new position.
For `neovide', this is the time a long jump's trailing corners take, up to
1.6 times it for the farthest jumps; short moves take
`romacs-cursor-motion-short-duration'.  For `critically-damped-spring', it sets spring timing.
Used directly by fixed-duration styles; ignored by `exponential'."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-cursor-motion-short-duration 0.04
  "Seconds a short cursor move takes in the `neovide' motion style.
A short move stays within two cells and one row of the same window, such as
typing or moving by a line; the cursor slides there whole, without a trail."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-cursor-motion-trail-size 0.7
  "How much of a trail the moving cursor leaves, from 0.0 to 1.0.
Zero draws no trail."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-cursor-motion-distance-length-adjust t
  "Whether longer cursor jumps take longer in the `neovide' motion style.
Scale `romacs-cursor-motion-duration' by the logarithm of the distance in
cells, up to 1.6 times it."
  :type 'boolean
  :group 'romacs-cursor)

(defcustom romacs-cursor-look-style 'soft
  "How the cursor is drawn.

`soft' lights the selected window's cursor with a glow while the frame
has focus, shows an unselected or unfocused cursor as a faint ghost
(`romacs-cursor-look-ghost-opacity'), and morphs between kinds, a bar
becoming a block, in `romacs-cursor-look-morph'.  `plain' draws GNU's
shapes, unlit."
  :type '(choice (const :tag "Soft: lit, with an eased morph" soft)
                 (const :tag "Plain: GNU's shapes" plain))
  :group 'romacs-cursor)

(defcustom romacs-cursor-look-glow-reach 6.0
  "How far, in pixels, the glow around a lit bar or hbar cursor reaches."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-cursor-look-glow-opacity 0.35
  "How strong the glow around a lit cursor is, from 0.0 (none) to 1.0."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-cursor-look-ghost-opacity 0.35
  "How visible an unselected window's or an unfocused frame's cursor is,
from 0.0 (not at all) to 1.0 (as the selected one)."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-cursor-look-morph 0.12
  "Seconds a change of cursor kind or size, and a focus change, take to show.
The kind changes as a bar becoming a block, the size between characters
of different widths; 0 shows both at once, as the `plain' look always
does.  When the cursor also moves, its glide carries the change.  A box
and an hbar do not morph into each other: an hbar's thickness is not a
height the morph eases."
  :type 'number
  :group 'romacs-cursor)

(defcustom romacs-motion-reduced nil
  "Whether to turn every animation off: the cursor's glide and morph,
a layer's glow rising as it appears, and animated effects.  Set from the
desktop's own setting at startup when it asks for less motion."
  :type 'boolean
  :group 'romacs)

;;;; The desktop's motion

(defun romacs-motion--desktop-reduced-p ()
  "Whether the desktop asks for less motion: GNOME's and GTK's
`enable-animations' turned off."
  (and (executable-find "gsettings")
       (equal (car (ignore-errors
                     (process-lines "gsettings" "get" "org.gnome.desktop.interface"
                                    "enable-animations")))
              "false")))

(defcustom romacs-motion-follow-desktop t
  "Whether the desktop's own reduced-motion setting turns on
`romacs-motion-reduced' at startup.  Nil keeps the motion this session
chose, as an init file's (setopt romacs-motion-reduced nil) cannot say."
  :type 'boolean
  :group 'romacs)

(defun romacs-motion--follow-desktop ()
  "Reduce motion when the desktop asks for it and the user has not chosen.
The user's choice is `romacs-motion-follow-desktop' nil, or
`romacs-motion-reduced' saved, customized, or set non-nil."
  (unless (or (not romacs-motion-follow-desktop) romacs-motion-reduced
              (get 'romacs-motion-reduced 'saved-value)
              (get 'romacs-motion-reduced 'customized-value))
    (when (romacs-motion--desktop-reduced-p)
      ;; Not `setopt': running it loads cus-edit (through `setopt--set'),
      ;; which loads cus-start again where the session's world is being
      ;; built.  The watcher reaches the renderer either way.
      (set-default 'romacs-motion-reduced t))))

;;;; Reaching the renderer

(defconst romacs-effects--behavioural
  '(cursor-motion cursor-look motion)
  "The effects whose properties are written out above, one option each.")

(defun romacs-effects--watch (symbol value operation where)
  "Send VALUE, SYMBOL's new global value, to the renderer.
A watcher (`add-variable-watcher') for OPERATION in buffer WHERE.  SYMBOL's
`romacs-effect' property is (EFFECT PROPERTY), the property it holds.  A
value the renderer refuses is an error, before SYMBOL changes: the variable
never holds a value the renderer does not show."
  (when (and (memq operation '(set let unlet)) (null where))
    (pcase-let ((`(,effect ,property) (get symbol 'romacs-effect)))
      (condition-case failure
          (romacs--effect-set effect property value)
        (error (user-error "`%s': %s" symbol (error-message-string failure)))))))

(defun romacs-effects--connect ()
  "Watch each behavioural option, and warn about a property without one.
The options are written by hand, so a property renamed or removed in Rust
would leave an option that silently does nothing; this reports it instead."
  (dolist (effect romacs-effects--behavioural)
    (dolist (entry (romacs-effect-schema effect))
      (let ((symbol (intern (format "romacs-%s-%s" effect
                                    (substring (symbol-name (car entry)) 1)))))
        (if (not (boundp symbol))
            (display-warning
             'romacs
             (format "%s accepts %s but there is no `%s' to set it"
                     effect (car entry) symbol)
             :warning)
          (put symbol 'romacs-effect (list effect (car entry)))
          (add-variable-watcher symbol #'romacs-effects--watch))))))

(romacs-effects--connect)

(provide 'romacs-effects)

;;; romacs-effects.el ends here
