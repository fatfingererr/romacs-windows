;;; romacs-agent-composer.el --- Floating glass composer for agent chats -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; A floating glass child-frame composer (`romacs-layer') anchored at the
;; bottom of an agent chat window.  The chat buffer stays a clean, pure
;; read-only transcript until the user starts typing, yanks, recalls
;; history, edits a queued message, or opens the composer explicitly.
;;
;; Dismissing with Escape while a draft exists collapses the composer in
;; place into a compact 1-line floating glass pill at the bottom of the
;; chat window so closing and reopening happen in the exact same spot.
;;
;; Each chat buffer owns at most one companion composer buffer whose
;; `romacs-agent-log--input' marker stays at `point-min', so existing draft
;; admission, undo, history, queue editing, and `romacs-agent-log-attach'
;; image chips work without duplication.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-chrome)
(require 'romacs-theme)
(require 'romacs-mark)
(require 'romacs-layer)
(require 'romacs-popup)
(require 'romacs-key-hint)
(require 'romacs-truncate)
(require 'romacs-agent-glyphs)
(require 'romacs-agent-log-attach)

(defvar romacs-agent-log--session)
(defvar romacs-agent-log--sending)
(defvar romacs-agent-log--input)
(defvar romacs-agent-log--composer)
(defvar romacs-agent-log-queue--editing)
(defvar romacs-agent-log-draft-replaced-hook)
(declare-function romacs-agent-id "romacs-agent" (session))
(declare-function romacs-agent-state "romacs-agent" (session))
(declare-function romacs-agent-harness "romacs-agent" (session))
(declare-function romacs-agent-options "romacs-agent" (session))
(declare-function romacs-agent-mode-kind-of "romacs-agent" (harness mode &optional plan))
(declare-function romacs-agent-log--running-p "romacs-agent-log" (&optional session))
(declare-function romacs-agent-log--submit "romacs-agent-log" (kind))
(declare-function romacs-agent-log-interrupt "romacs-agent-log" ())
(declare-function romacs-agent-log-interrupt-and-send "romacs-agent-log" ())
(declare-function romacs-agent-log-history-previous "romacs-agent-log" ())
(declare-function romacs-agent-log-history-next "romacs-agent-log" ())
(declare-function romacs-agent-log--draft-emptied "romacs-agent-log" (beg end length))
(declare-function romacs-agent-log--composer-plain "romacs-agent-log" (beg end length))
(declare-function romacs-agent-chat-attach "romacs-agent-menu" (&optional files))
(declare-function romacs-agent-menu-map-popup "romacs-agent-menu" ())

(defcustom romacs-agent-composer-floating t
  "Whether agent chats use a floating glass composer on graphic displays.
When non-nil, the chat buffer stays a pure read-only transcript and typing
opens a floating glass child frame anchored at the chat window's bottom."
  :type 'boolean
  :group 'romacs-agent)

(defcustom romacs-agent-composer-min-lines 1
  "Fewest text lines the floating composer shows."
  :type 'natnum
  :group 'romacs-agent)

(defcustom romacs-agent-composer-max-lines 10
  "Most text lines the floating composer grows to before scrolling."
  :type 'natnum
  :group 'romacs-agent)

;;; Faces

(defface romacs-agent-composer-glass '((t :inherit romacs-layer-glass))
  "Elevated glass surface of the floating agent composer."
  :group 'romacs-agent)

(defface romacs-agent-composer-header '((t :inherit (romacs-popup-title romacs-agent-composer-glass)))
  "Header strip inside the floating agent composer."
  :group 'romacs-agent)

(defface romacs-agent-composer-hint '((t :inherit romacs-popup-also))
  "Key hints in the floating composer's header and draft pill."
  :group 'romacs-agent)

(defface romacs-agent-composer-draft-pill '((t :inherit (romacs-popup-title italic)))
  "Saved-draft indicator in the floating pill when the composer is hidden."
  :group 'romacs-agent)

(defface romacs-agent-composer-mark '((t :inherit romacs-mark))
  "Animated Romacs R logo mark in the floating composer header."
  :group 'romacs-agent)

(defun romacs-agent-composer--derive-faces (&rest _)
  "Derive `romacs-agent-composer-glass' so the card looks lifted on every theme.
Dark themes lift toward foreground; light themes lift toward white so the
floating glass card never reads as sunken."
  (when-let* ((bg (face-background 'default nil t))
              (hex (romacs-color-hex bg))
              (surface (if (> (romacs-color-luminance hex) 0.5)
                           (romacs-color-mix hex "#ffffff" 0.72)
                         (romacs-chrome-mix 0.16))))
    (face-spec-set 'romacs-agent-composer-glass `((t :background ,surface)) 'face-defface-spec)))

(add-hook 'romacs-chrome-faces-functions #'romacs-agent-composer--derive-faces)
(romacs-agent-composer--derive-faces)

;;; Pure formatting and geometry

(defconst romacs-agent-composer--padding 10
  "Glass padding in pixels around the floating composer.")

(defconst romacs-agent-composer--radius 10
  "Corner radius in pixels of the floating composer.")

(defun romacs-agent-composer--mode-kind (session)
  "Non-default permission-mode symbol for SESSION, or nil."
  (when-let* ((session)
              (mode (plist-get (romacs-agent-options session) :mode))
              (kind (romacs-agent-mode-kind-of (romacs-agent-harness session) mode))
              ((not (eq kind 'ask))))
    kind))

(defun romacs-agent-composer--mode-face (kind)
  "Face for non-default permission-mode KIND."
  (pcase kind
    ('bypass 'romacs-agent-mode-bypass)
    ('auto 'romacs-agent-mode-auto)
    ('edits 'romacs-agent-mode-edits)
    ('plan 'romacs-agent-mode-plan)
    (_ 'romacs-agent-mode-unknown)))

(defun romacs-agent-composer--mode-badge (session)
  "Short permission-mode pill for SESSION when non-default, or nil."
  (when-let* ((kind (romacs-agent-composer--mode-kind session)))
    (propertize (symbol-name kind) 'face (romacs-agent-composer--mode-face kind))))

(defun romacs-agent-composer--rim-face (session running editing)
  "Glass rim & glow face reflecting SESSION, RUNNING, and EDITING."
  (cond (editing 'romacs-agent-glyph-mutate)
        (running 'romacs-working-running)
        ((when-let* ((kind (romacs-agent-composer--mode-kind session)))
           (romacs-agent-composer--mode-face kind)))
        (t 'romacs-layer-glow)))

(defun romacs-agent-composer--status-label (running editing sending)
  "Left-hand status label for RUNNING, EDITING, SENDING, or nil when idle."
  (cond (sending
         (propertize (concat (romacs-agent-glyph 'watching) " sending…")
                     'face 'romacs-agent-composer-hint))
        (editing
         (propertize (concat (romacs-agent-glyph 'queue-held) " editing queued")
                     'face 'romacs-agent-glyph-mutate))
        (running
         (propertize (concat (romacs-agent-glyph 'steer) " steer")
                     'face 'romacs-agent-glyph-agent))))

(defun romacs-agent-composer--format-key-hint (template)
  "Format TEMPLATE via `romacs-key-hint', using `ESC' and accent key faces."
  (let* ((raw (copy-sequence (romacs-key-hint template 'romacs-agent-composer-hint)))
         (s (if-let* ((pos (string-search "<escape>" raw)))
                (concat (substring raw 0 pos)
                        (propertize "ESC" 'face (get-text-property pos 'face raw))
                        (substring raw (+ pos (length "<escape>"))))
              raw))
         (i 0) (len (length s)))
    (while (< i len)
      (let ((next (next-single-property-change i 'face s len))
            (face (get-text-property i 'face s)))
        (when (or (eq face 'help-key-binding)
                  (and (listp face) (memq 'help-key-binding face)))
          (put-text-property i next 'face 'romacs-popup-key s))
        (setq i next)))
    s))

(defun romacs-agent-composer--hints (width editing)
  "Key hint string fitting WIDTH columns for the composer header."
  (let* ((full (if editing
                   "\\<romacs-agent-composer-mode-map>\\[romacs-agent-composer-send] save  \\[newline] line  \\[romacs-agent-composer-dismiss] hide"
                 "\\<romacs-agent-composer-mode-map>\\[romacs-agent-composer-send] send  \\[romacs-agent-composer-queue] queue  \\[romacs-agent-composer-dismiss] hide"))
         (short "\\<romacs-agent-composer-mode-map>\\[romacs-agent-composer-send] send  \\[romacs-agent-composer-dismiss] hide")
         (text (romacs-agent-composer--format-key-hint full)))
    (if (<= (string-width text) width)
        text
      (let ((compact (romacs-agent-composer--format-key-hint short)))
        (if (<= (string-width compact) width) compact "")))))

(defun romacs-agent-composer--header (session width running editing sending)
  "Build the 1-line Romacs HUD header for SESSION at WIDTH columns."
  (let* ((inner (max 1 (- width 3)))
         (mark (romacs-mark-string 'romacs-agent-composer-mark))
         (badge (romacs-agent-composer--mode-badge session))
         (status (romacs-agent-composer--status-label running editing sending))
         (meta (string-join (delq nil (list status badge))
                            (propertize " · " 'face 'romacs-agent-composer-hint)))
         (left (if (string-empty-p meta) mark (concat mark "  " meta)))
         (room (max 0 (- inner (string-width left) 2)))
         (right (romacs-agent-composer--hints room editing))
         (gap (max 1 (- inner (string-width left) (string-width right)))))
    (concat " " (romacs-truncate (concat left (make-string gap ?\s) right) inner) " ")))

(defun romacs-agent-composer--wrapped-lines (text columns &optional limit)
  "Number of visual lines TEXT occupies when wrapped to COLUMNS, capped at LIMIT."
  (let ((cols (max 1 columns))
        (total 0)
        (pos 0)
        (len (length (or text ""))))
    (if (zerop len)
        1
      (while (and (<= pos len) (or (not limit) (< total limit)))
        (let* ((nl (string-search "\n" text pos))
               (end (or nl len))
               (w (string-width text pos end)))
          (setq total (+ total (max 1 (ceiling (max 1 (1+ w)) (float cols))))
                pos (if nl (1+ nl) (1+ len)))))
      (if limit (min total limit) (max 1 total)))))

(defun romacs-agent-composer--buffer-lines (buffer columns limit)
  "Visual line count of BUFFER wrapped to COLUMNS, stopping once LIMIT is reached."
  (with-current-buffer buffer
    (save-excursion
      (save-restriction
        (widen)
        (goto-char (point-min))
        (let ((cols (max 1 columns))
              (total 0)
              (done nil))
          (while (and (not done) (< total limit))
            (let* ((bol (point))
                   (eol (line-end-position))
                   (w (string-width (buffer-substring-no-properties bol eol))))
              (setq total (+ total (max 1 (ceiling (max 1 (1+ w)) (float cols)))))
              (goto-char eol)
              (if (eobp)
                  (setq done t)
                (forward-char 1))))
          (max 1 (min total limit)))))))

(defun romacs-agent-composer--geometry (window-width char-width border text min-lines max-lines)
  "Compute (COLUMNS . LINES) for a floating composer over WINDOW-WIDTH pixels.
LINES includes 1 row for the composer's header strip.  TEXT may be a
string or a live buffer (counted in O(MAX-LINES) without copying all of it)."
  (let* ((inner-px (max char-width (- window-width 32 (* 2 border))))
         (cols (max 24 (/ inner-px (max 1 char-width))))
         (wrap-cols (max 1 (- cols 3)))
         (wrapped (if (bufferp text)
                      (romacs-agent-composer--buffer-lines text wrap-cols max-lines)
                    (romacs-agent-composer--wrapped-lines text wrap-cols max-lines)))
         (body-lines (max min-lines (min max-lines wrapped))))
    (cons cols (1+ body-lines))))

(defun romacs-agent-composer--draft-pill (text-or-count)
  "Return the saved-draft pill text for TEXT-OR-COUNT (string or char count)."
  (let ((count (if (integerp text-or-count)
                   text-or-count
                 (length (string-trim (or text-or-count ""))))))
    (when (> count 0)
      (concat
       " "
       (romacs-mark-string 'romacs-mark)
       " "
       (propertize (format "draft (%d chars)" count)
                   'face 'romacs-agent-composer-draft-pill)
       (romacs-agent-composer--format-key-hint
        " · type or \\<romacs-agent-log-transcript-map>\\[romacs-agent-log-composer] to resume ")))))

(defun romacs-agent-composer--frame-parameters (&optional rim)
  "Child-frame parameters for the focusable floating glass composer with RIM."
  (let ((edge (or rim 'romacs-layer-glow)))
    `(,@(romacs-layer-glass-parameters romacs-layer-glass 'romacs-agent-composer-glass
                                       romacs-agent-composer--padding romacs-agent-composer--radius)
      ,@(when romacs-layer-glass
          `((romacs-layer-outline-face . ,edge)
            (romacs-layer-glow-face . ,edge)))
      (no-accept-focus . nil)
      (no-focus-on-map . nil)
      (cursor-type . bar)
      (romacs-layer-motion . slide))))

(defun romacs-agent-composer--pill-parameters ()
  "Child-frame parameters for the collapsed 1-line floating draft pill."
  `(,@(romacs-layer-glass-parameters romacs-layer-glass 'romacs-agent-composer-glass
                                     8 romacs-agent-composer--radius)
    ,@(when romacs-layer-glass '((romacs-layer-outline-face . romacs-layer-glow)))
    (no-accept-focus . t)
    (no-focus-on-map . t)
    (cursor-type . nil)
    (romacs-layer-motion . fade)))

;;; State and lifecycle

(defvar-local romacs-agent-composer--chat nil
  "The agent chat buffer that owns this composer or draft-pill buffer.")

(defvar-local romacs-agent-composer--window nil
  "The window showing `romacs-agent-composer--chat' that anchors this floater.")

(defvar-local romacs-agent-composer--last-geom nil
  "Last rendered (EDGES . SIZE) of this composer frame to skip no-op resizes.")

(defvar-local romacs-agent-composer--last-rim nil
  "Last applied rim face on this composer frame to skip no-op updates.")

(defvar-local romacs-agent-composer--placeholder nil
  "Overlay displaying a dimmed placeholder when the composer buffer is empty.")

(defvar-local romacs-agent-composer--pill nil
  "Companion floating draft-pill buffer owned by an agent chat buffer.")
(put 'romacs-agent-composer--pill 'permanent-local t)

(defvar romacs-agent-composer--open nil
  "List of companion composer buffers currently shown in floating layers.")

(defvar romacs-agent-composer--pills nil
  "List of companion draft-pill buffers currently shown in floating layers.")

(defvar romacs-agent-composer--drafts nil
  "List of floating chat buffers holding a saved draft while hidden, so
their bottom pill reappears when the chat comes back into a window.")

(defun romacs-agent-composer--any-tracked-p ()
  "Whether any floating composer, visible pill, or saved draft needs tracking."
  (or romacs-agent-composer--open
      romacs-agent-composer--pills
      romacs-agent-composer--drafts))

(defun romacs-agent-composer-active-p ()
  "Whether floating glass composers are active in this display."
  (and romacs-agent-composer-floating (display-graphic-p)))

(defun romacs-agent-composer-visible-p (chat)
  "Whether CHAT's floating composer is currently visible."
  (when-let* ((comp (and (buffer-live-p chat) (buffer-local-value 'romacs-agent-log--composer chat)))
              ((buffer-live-p comp))
              (frame (romacs-layer--frame-of comp)))
    (frame-visible-p frame)))

(defun romacs-agent-composer--chat-killed ()
  "Kill this chat's companion composer and draft-pill buffers when it dies."
  (setq romacs-agent-composer--drafts (delq (current-buffer) romacs-agent-composer--drafts))
  (when (buffer-live-p romacs-agent-log--composer)
    (romacs-mark-unregister romacs-agent-log--composer)
    (setq romacs-agent-composer--open (delq romacs-agent-log--composer romacs-agent-composer--open))
    (kill-buffer romacs-agent-log--composer))
  (when (buffer-live-p romacs-agent-composer--pill)
    (setq romacs-agent-composer--pills (delq romacs-agent-composer--pill romacs-agent-composer--pills))
    (kill-buffer romacs-agent-composer--pill))
  (unless (romacs-agent-composer--any-tracked-p)
    (romacs-agent-composer--hooks nil)))
(put 'romacs-agent-composer--chat-killed 'permanent-local-hook t)

(defun romacs-agent-composer--sync-placeholder ()
  "Show a dimmed placeholder when the composer buffer is empty, hide otherwise."
  (when (overlayp romacs-agent-composer--placeholder)
    (overlay-put romacs-agent-composer--placeholder 'after-string
                 (when (zerop (buffer-size))
                   (propertize " Ask anything…" 'face '(shadow italic) 'cursor t)))))

(defun romacs-agent-composer--on-change (beg end length)
  "Keep composer draft plain, pulse Romacs mark, update draft-id, and refit."
  (romacs-agent-composer--sync-placeholder)
  (when (buffer-live-p romacs-agent-composer--chat)
    (let ((comp (current-buffer))
          (chat romacs-agent-composer--chat))
      (romacs-agent-log--composer-plain beg end length)
      (with-current-buffer chat
        (romacs-agent-log--draft-emptied beg end length))
      (when (memq comp romacs-agent-composer--open)
        (romacs-mark-pulse comp 0.72)
        (romacs-agent-composer-fit comp)))))

(defun romacs-agent-composer--with-chat (fn &rest args)
  "Run FN with ARGS in the owning chat buffer."
  (let ((chat romacs-agent-composer--chat))
    (unless (buffer-live-p chat)
      (user-error "The chat buffer is gone"))
    (with-current-buffer chat (apply fn args))))

(defun romacs-agent-composer-send ()
  "Send or steer the composer's text in its owning chat."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-log--submit 'send))

(defun romacs-agent-composer-queue ()
  "Queue the composer's text for after the current turn."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-log--submit 'queue))

(defun romacs-agent-composer-interrupt ()
  "Interrupt the turn under way in the owning chat."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-log-interrupt))

(defun romacs-agent-composer-interrupt-and-send ()
  "Interrupt the turn under way and send the composer's text."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-log-interrupt-and-send))

(defun romacs-agent-composer-history-previous ()
  "Recall the previous prompt into the composer."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-log-history-previous))

(defun romacs-agent-composer-history-next ()
  "Recall the next prompt into the composer."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-log-history-next))

(defun romacs-agent-composer-attach ()
  "Attach a file or image into the composer."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-chat-attach))

(defun romacs-agent-composer-menu ()
  "Hide the composer (keeping its draft) and open the owning chat's menu."
  (interactive nil romacs-agent-composer-mode)
  (let ((chat romacs-agent-composer--chat))
    (unless (buffer-live-p chat)
      (user-error "The chat buffer is gone"))
    (romacs-agent-composer-hide chat t)
    (with-current-buffer chat (romacs-agent-menu-map-popup))))

(defun romacs-agent-composer-dismiss ()
  "Hide the floating composer, preserving its draft, and return to the chat."
  (interactive nil romacs-agent-composer-mode)
  (when (buffer-live-p romacs-agent-composer--chat)
    (romacs-agent-composer-hide romacs-agent-composer--chat t)))

(defun romacs-agent-composer-quit ()
  "Dismiss the floating composer via `C-g'.
Separate command from `romacs-agent-composer-dismiss' so key hints show
`<escape> hide' instead of preferring the shorter `C-g'."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer-dismiss))

(defun romacs-agent-composer-other-window (count)
  "Cycle windows on the root frame from inside the floating composer."
  (interactive "p" romacs-agent-composer-mode)
  (let ((win romacs-agent-composer--window)
        (root (romacs-layer--root-frame)))
    (select-frame-set-input-focus root)
    (when (window-live-p win) (select-window win))
    (other-window count)))

(defvar-keymap romacs-agent-composer-mode-map
  :doc "Keys of the floating agent composer."
  "RET" #'romacs-agent-composer-send
  "S-<return>" #'newline
  "C-j" #'newline
  "<escape>" #'romacs-agent-composer-dismiss
  "C-g" #'romacs-agent-composer-quit
  "DEL" #'romacs-agent-log-attach-delete-backward
  "<remap> <yank>" #'romacs-agent-log-attach-yank
  "<remap> <other-window>" #'romacs-agent-composer-other-window
  "C-c C-c" #'romacs-agent-composer-interrupt
  "C-c C-i" #'romacs-agent-composer-interrupt
  "C-c C-k" #'romacs-agent-composer-interrupt-and-send
  "C-c C-q" #'romacs-agent-composer-queue
  "C-c C-s" #'romacs-agent-composer-send
  "C-c C-a" #'romacs-agent-composer-attach
  "C-c C-o" #'romacs-agent-composer-menu
  "M-p" #'romacs-agent-composer-history-previous
  "M-n" #'romacs-agent-composer-history-next)

(define-derived-mode romacs-agent-composer-mode fundamental-mode "Compose"
  "Major mode for a chat's floating glass composer."
  (buffer-enable-undo)
  (setq-local mode-line-format nil
              truncate-lines nil
              word-wrap t
              cursor-type 'bar
              left-margin-width 1
              right-margin-width 1
              romacs-agent-log--input (point-min-marker))
  (face-remap-add-relative 'default 'romacs-agent-composer-glass)
  (face-remap-add-relative 'header-line 'romacs-agent-composer-header)
  (romacs-layer-wrap-words (current-buffer))
  (romacs-agent-log-attach-setup)
  (setq romacs-agent-composer--placeholder (make-overlay (point-min) (point-min) nil t nil))
  (romacs-agent-composer--sync-placeholder)
  (add-hook 'after-change-functions #'romacs-agent-composer--on-change nil t))

(defun romacs-agent-composer--title ()
  "Keep the OS window title on the owning chat buffer while composing."
  (let ((fmt (default-value 'frame-title-format)))
    (if (buffer-live-p romacs-agent-composer--chat)
        (format-mode-line fmt nil (get-buffer-window romacs-agent-composer--chat t)
                          romacs-agent-composer--chat)
      (format-mode-line fmt))))

(defun romacs-agent-composer-buffer (chat)
  "Return CHAT's companion composer buffer, creating it once."
  (with-current-buffer chat
    (if (buffer-live-p romacs-agent-log--composer)
        romacs-agent-log--composer
      (let* ((id (and romacs-agent-log--session (romacs-agent-id romacs-agent-log--session)))
             (buf (generate-new-buffer (format " *agent-composer:%s*" (or id (buffer-name chat))))))
        (with-current-buffer buf
          (romacs-agent-composer-mode)
          (setq-local romacs-agent-composer--chat chat
                      frame-title-format '(:eval (romacs-agent-composer--title))))
        (setq romacs-agent-log--composer buf)
        (add-hook 'kill-buffer-hook #'romacs-agent-composer--chat-killed nil t)
        buf))))

;;; Collapsed floating draft pill

(defun romacs-agent-composer--pill-click (event)
  "Open the owning chat's floating composer when the draft pill is clicked."
  (interactive "e")
  (when-let* ((win (posn-window (event-start event)))
              (buf (and (window-live-p win) (window-buffer win)))
              (chat (buffer-local-value 'romacs-agent-composer--chat buf))
              ((buffer-live-p chat)))
    (romacs-agent-composer-open chat (get-buffer-window chat t))))

(defvar-keymap romacs-agent-composer--pill-map
  :doc "Mouse keymap on the collapsed floating draft pill."
  "<mouse-1>" #'romacs-agent-composer--pill-click)

(defun romacs-agent-composer--pill-buffer (chat)
  "Return CHAT's companion draft-pill buffer, creating it once."
  (with-current-buffer chat
    (if (buffer-live-p romacs-agent-composer--pill)
        romacs-agent-composer--pill
      (let* ((id (and romacs-agent-log--session (romacs-agent-id romacs-agent-log--session)))
             (buf (generate-new-buffer (format " *agent-pill:%s*" (or id (buffer-name chat))))))
        (with-current-buffer buf
          (setq-local mode-line-format nil
                      header-line-format nil
                      truncate-lines t
                      cursor-type nil
                      buffer-read-only t
                      romacs-agent-composer--chat chat)
          (face-remap-add-relative 'default 'romacs-agent-composer-glass)
          (use-local-map romacs-agent-composer--pill-map))
        (setq romacs-agent-composer--pill buf)
        (add-hook 'kill-buffer-hook #'romacs-agent-composer--chat-killed nil t)
        buf))))

(defun romacs-agent-composer--pill-hide (chat)
  "Hide CHAT's collapsed draft pill if shown."
  (when-let* ((pill (and (buffer-live-p chat) (buffer-local-value 'romacs-agent-composer--pill chat)))
              ((buffer-live-p pill)))
    (setq romacs-agent-composer--pills (delq pill romacs-agent-composer--pills))
    (with-current-buffer pill (setq romacs-agent-composer--last-geom nil))
    (romacs-layer-hide pill)
    (unless (romacs-agent-composer--any-tracked-p)
      (romacs-agent-composer--hooks nil))))

(defun romacs-agent-composer--pill-show (chat win label)
  "Render CHAT's bottom draft pill with LABEL over WIN when changed."
  (let* ((pill (romacs-agent-composer--pill-buffer chat))
         (frame (romacs-layer--frame pill))
         (geom (cons (window-edges win t nil t) label))
         (changed (or (not (frame-visible-p frame))
                      (not (equal geom (buffer-local-value 'romacs-agent-composer--last-geom pill))))))
    (with-current-buffer pill
      (setq romacs-agent-composer--window win
            romacs-agent-composer--last-geom geom))
    (when changed
      (let ((cols (max 20 (+ (string-width label) 2))))
        (with-current-buffer pill
          (let ((inhibit-read-only t))
            (erase-buffer)
            (insert (propertize label 'mouse-face 'highlight 'keymap romacs-agent-composer--pill-map
                                'help-echo "Click or start typing to resume editing"))
            (goto-char (point-min))))
        (modify-frame-parameters frame (romacs-agent-composer--pill-parameters))
        (romacs-layer-show pill :position `(window-bottom ,win) :columns cols :lines 1 :max-lines 1)))
    (cl-pushnew pill romacs-agent-composer--pills)
    (romacs-agent-composer--hooks t)))

(defun romacs-agent-composer--trimmed-length (buffer)
  "Trimmed character count of BUFFER without copying its contents."
  (if (not (buffer-live-p buffer))
      0
    (with-current-buffer buffer
      (save-excursion
        (save-restriction
          (widen)
          (goto-char (point-min))
          (skip-chars-forward " \t\n\r")
          (let ((start (point)))
            (goto-char (point-max))
            (skip-chars-backward " \t\n\r")
            (max 0 (- (point) start))))))))

(defun romacs-agent-composer-sync-pill (chat &optional window)
  "Show CHAT's bottom draft pill when hidden with text, else hide it.
Remembers CHAT in `romacs-agent-composer--drafts' while it holds a hidden
draft so the pill reappears whenever CHAT is shown in a window again."
  (when (buffer-live-p chat)
    (let* ((comp (buffer-local-value 'romacs-agent-log--composer chat))
           (count (romacs-agent-composer--trimmed-length comp))
           (label (and (not (romacs-agent-composer-visible-p chat))
                       (romacs-agent-composer--draft-pill count)))
           (win (or window
                    (and (buffer-live-p comp)
                         (let ((w (buffer-local-value 'romacs-agent-composer--window comp)))
                           (and (window-live-p w) (eq (window-buffer w) chat) w)))
                    (get-buffer-window chat t))))
      (if label
          (progn
            (cl-pushnew chat romacs-agent-composer--drafts)
            (romacs-agent-composer--hooks t))
        (setq romacs-agent-composer--drafts (delq chat romacs-agent-composer--drafts)))
      (if (and label (window-live-p win) (eq (window-buffer win) chat))
          (romacs-agent-composer--pill-show chat win label)
        (romacs-agent-composer--pill-hide chat)))))

;;; Header, geometry, and window tracking

(defun romacs-agent-composer-refresh-header (chat)
  "Update CHAT's floating composer header strip and rim face if it exists."
  (when-let* ((comp (and (buffer-live-p chat) (buffer-local-value 'romacs-agent-log--composer chat)))
              ((buffer-live-p comp)))
    (let* ((frame (romacs-layer--frame-of comp))
           (win (and frame (frame-root-window frame)))
           (cols (or (and (window-live-p win) (window-total-width win))
                     (and frame (frame-text-cols frame))
                     72))
           (session (buffer-local-value 'romacs-agent-log--session chat))
           (running (with-current-buffer chat (romacs-agent-log--running-p)))
           (editing (buffer-local-value 'romacs-agent-log-queue--editing chat))
           (sending (buffer-local-value 'romacs-agent-log--sending chat))
           (rim (romacs-agent-composer--rim-face session running editing)))
      (with-current-buffer comp
        (when (and frame romacs-layer-glass (not (eq rim romacs-agent-composer--last-rim)))
          (setq romacs-agent-composer--last-rim rim)
          (modify-frame-parameters frame `((romacs-layer-outline-face . ,rim)
                                           (romacs-layer-glow-face . ,rim))))
        (romacs-mark-set-active comp (or running sending))
        (setq-local header-line-format
                    (romacs-agent-composer--header session cols running editing sending))))))

(defun romacs-agent-composer-fit (comp &optional window force)
  "Position and size COMP's glass layer at the bottom of WINDOW.
Skips re-laying out the frame when geometry is unchanged unless FORCE."
  (when (buffer-live-p comp)
    (let* ((chat (buffer-local-value 'romacs-agent-composer--chat comp))
           (win (or window
                    (and (window-live-p (buffer-local-value 'romacs-agent-composer--window comp))
                         (buffer-local-value 'romacs-agent-composer--window comp))
                    (and (buffer-live-p chat) (get-buffer-window chat t)))))
      (when (and (window-live-p win) (eq (window-buffer win) chat))
        (let* ((root (romacs-layer--root-frame))
               (cw (max 1 (frame-char-width root)))
               (edges (window-edges win t nil t))
               (win-px (- (nth 2 edges) (nth 0 edges)))
               (border (if romacs-layer-glass romacs-agent-composer--padding 1))
               (size (romacs-agent-composer--geometry win-px cw border comp
                                                      romacs-agent-composer-min-lines
                                                      romacs-agent-composer-max-lines))
               (geom (cons edges size))
               (frame (romacs-layer--frame comp))
               (rim (romacs-agent-composer--rim-face
                     (buffer-local-value 'romacs-agent-log--session chat)
                     (with-current-buffer chat (romacs-agent-log--running-p))
                     (buffer-local-value 'romacs-agent-log-queue--editing chat)))
               (changed (or force (not (frame-visible-p frame))
                            (not (equal geom (buffer-local-value 'romacs-agent-composer--last-geom comp))))))
          (with-current-buffer comp
            (setq romacs-agent-composer--window win
                  romacs-agent-composer--last-geom geom))
          (when changed
            (with-current-buffer comp (setq romacs-agent-composer--last-rim rim))
            (modify-frame-parameters frame (romacs-agent-composer--frame-parameters rim))
            (romacs-layer-show comp :position `(window-bottom ,win)
                               :columns (car size) :lines (cdr size)
                               :max-lines (1+ romacs-agent-composer-max-lines))
            (set-window-margins (frame-root-window frame) 1 1)
            (romacs-agent-composer-refresh-header chat))
          frame)))))

(defun romacs-agent-composer--follow (&optional _frame)
  "Keep open floating composers and draft pills aligned with their chat windows."
  (dolist (comp (copy-sequence romacs-agent-composer--open))
    (if (not (buffer-live-p comp))
        (progn
          (romacs-mark-unregister comp)
          (setq romacs-agent-composer--open (delq comp romacs-agent-composer--open)))
      (let* ((chat (buffer-local-value 'romacs-agent-composer--chat comp))
             (win (buffer-local-value 'romacs-agent-composer--window comp)))
        (cond ((or (not (buffer-live-p chat))
                   (not (window-live-p win))
                   (not (eq (window-buffer win) chat)))
               (romacs-agent-composer-hide chat nil))
              (t (romacs-agent-composer-fit comp win))))))
  (dolist (pill (copy-sequence romacs-agent-composer--pills))
    (if (not (buffer-live-p pill))
        (setq romacs-agent-composer--pills (delq pill romacs-agent-composer--pills))
      (let* ((chat (buffer-local-value 'romacs-agent-composer--chat pill))
             (win (buffer-local-value 'romacs-agent-composer--window pill)))
        (if (or (not (buffer-live-p chat))
                (not (window-live-p win))
                (not (eq (window-buffer win) chat)))
            (romacs-agent-composer--pill-hide chat)
          (romacs-agent-composer-sync-pill chat win)))))
  (dolist (chat (copy-sequence romacs-agent-composer--drafts))
    (if (not (buffer-live-p chat))
        (setq romacs-agent-composer--drafts (delq chat romacs-agent-composer--drafts))
      (when-let* ((win (get-buffer-window chat t)))
        (romacs-agent-composer-sync-pill chat win))))
  (unless (romacs-agent-composer--any-tracked-p)
    (romacs-agent-composer--hooks nil)))

(defun romacs-agent-composer--hooks (on)
  "Install or remove window-tracking hooks while floating composers or pills show."
  (dolist (hook '(window-configuration-change-hook window-size-change-functions))
    (if on
        (add-hook hook #'romacs-agent-composer--follow)
      (remove-hook hook #'romacs-agent-composer--follow))))

(defun romacs-agent-composer--should-return-focus-p (return-focus selected-frame composer-frame)
  "Return non-nil when RETURN-FOCUS is set or SELECTED-FRAME is COMPOSER-FRAME."
  (and (or return-focus (and composer-frame (eq selected-frame composer-frame))) t))

(defun romacs-agent-composer-open (chat &optional window initial-char)
  "Open and focus CHAT's floating glass composer over WINDOW.
When INITIAL-CHAR is non-nil (a character or string), insert it at point."
  (let* ((comp (romacs-agent-composer-buffer chat))
         (win (or window (get-buffer-window chat t) (selected-window)))
         (frame (romacs-agent-composer-fit comp win t)))
    (when frame
      (setq romacs-agent-composer--drafts (delq chat romacs-agent-composer--drafts))
      (romacs-agent-composer--pill-hide chat)
      (cl-pushnew comp romacs-agent-composer--open)
      (romacs-agent-composer--hooks t)
      (romacs-mark-register
       comp
       :face 'romacs-agent-composer-mark
       :active (or (with-current-buffer chat (romacs-agent-log--running-p))
                   (buffer-local-value 'romacs-agent-log--sending chat))
       :on-tick (lambda () (when (buffer-live-p comp) (force-mode-line-update t))))
      (select-frame-set-input-focus frame)
      (select-window (frame-root-window frame))
      (when initial-char
        (with-current-buffer comp
          (goto-char (point-max))
          (insert (if (characterp initial-char) (char-to-string initial-char) initial-char))))
      frame)))

(defun romacs-agent-composer-hide (chat &optional return-focus)
  "Hide CHAT's floating composer, optionally returning focus to its chat window.
When a non-empty draft remains and CHAT is visible, collapses into a
1-line floating glass draft pill in the same spot."
  (when-let* ((comp (and (buffer-live-p chat) (buffer-local-value 'romacs-agent-log--composer chat)))
              ((buffer-live-p comp)))
    (let ((win (buffer-local-value 'romacs-agent-composer--window comp))
          (return-p (romacs-agent-composer--should-return-focus-p
                     return-focus (selected-frame) (romacs-layer--frame-of comp))))
      (setq romacs-agent-composer--open (delq comp romacs-agent-composer--open))
      (romacs-mark-unregister comp)
      (romacs-layer-hide comp)
      (when return-p
        (let ((root (romacs-layer--root-frame)))
          (select-frame-set-input-focus root)
          (when (and (window-live-p win) (eq (window-buffer win) chat))
            (select-window win))))
      (romacs-agent-composer-sync-pill chat win))))

(provide 'romacs-agent-composer)
;;; romacs-agent-composer.el ends here
