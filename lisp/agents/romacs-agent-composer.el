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
(require 'romacs-layer)
(require 'romacs-popup)
(require 'romacs-key-hint)
(require 'romacs-truncate)
(require 'romacs-icons)
(require 'romacs-agent-glyphs)
(require 'romacs-agent-log-attach)

(defvar romacs-agent-log--floating)
(defvar romacs-agent-log--session)
(defvar romacs-agent-log--sending)
(defvar romacs-agent-log--end)
(defvar romacs-agent-log--input)
(defvar romacs-agent-log--composer)
(defvar romacs-agent-log-queue--editing)
(defvar romacs-agent-log-draft-replaced-hook)
(defvar romacs-attach-items)
(declare-function romacs-attach-tray-string "romacs-attach" ())
(declare-function romacs-agent-id "romacs-agent-core" (session))
(declare-function romacs-agent-state "romacs-agent-core" (session))
(declare-function romacs-agent-harness "romacs-agent-core" (session))
(declare-function romacs-agent-options "romacs-agent-core" (session))
(declare-function romacs-agent-context-used "romacs-agent-core" (session))
(declare-function romacs-agent-context-window "romacs-agent-core" (session))
(declare-function romacs-agent-compacting "romacs-agent-core" (session))
(declare-function romacs-agent-mode-kind-of "romacs-agent-drivers" (harness mode &optional plan))
(declare-function romacs-agent--background-waiting-p "romacs-agent-drivers" (session))
(declare-function romacs-agent-log--running-p "romacs-agent-log-draft" (&optional session))
(declare-function romacs-agent-log--submit "romacs-agent-log-draft" (kind))
(declare-function romacs-agent-log--separator "romacs-agent-log-render" (&optional force))
(declare-function romacs-agent-log-interrupt "romacs-agent-log" ())
(declare-function romacs-agent-log-interrupt-and-send "romacs-agent-log" ())
(declare-function romacs-agent-log-history-previous "romacs-agent-log-draft" ())
(declare-function romacs-agent-log-history-next "romacs-agent-log-draft" ())
(declare-function romacs-agent-log--draft-emptied "romacs-agent-log-draft" (beg end length))
(declare-function romacs-agent-log--composer-plain "romacs-agent-log-draft" (beg end length))
(declare-function romacs-agent-chat-attach "romacs-agent-menu" (&optional files))
(declare-function romacs-agent-menu-map-popup "romacs-agent-menu" ())
(declare-function romacs-agent-chat-switch "romacs-agent-menu" (provider model effort))
(declare-function romacs-agent-ui-chip-of "romacs-agent-ui" (chat))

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

(defface romacs-agent-composer-mark '((t :inherit (romacs-mode-line-mark bold)))
  "Romacs R mark in the floating composer header."
  :group 'romacs-agent)

(defface romacs-agent-composer-pill-mark '((t :inherit (romacs-mode-line-mark bold)))
  "Romacs R mark in the floating action/draft pill."
  :group 'romacs-agent)

(defface romacs-agent-composer-slash-compact '((t :inherit (romacs-agent-mode-plan bold)))
  "Highlight face for the /compact slash command."
  :group 'romacs-agent)

(defface romacs-agent-composer-slash-clear '((t :inherit (romacs-working-waiting bold)))
  "Highlight face for the /clear slash command."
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

;;; Slash command UI registry

(defvar romacs-agent-composer-slash-commands nil
  "UI metadata for slash commands recognized by the floating composer.
Alist of NAME (string without leading `/') to a plist:
  :verb            action word shown in the RET key hint
  :summary         short description shown in the composer header
  :face            face for the /NAME token and header badge
  :rim             face for the floating card rim and outer glow
  :queueable       non-nil when the C-c C-q queue hint applies
  :status          label while the command runs in-flight
  :deferred-status label when queued to run after the current turn
  :done            label on completion settle
  :fail            label on failure settle")

(defun romacs-agent-composer-define-slash (name &rest spec)
  "Register UI recognition SPEC for slash command /NAME."
  (setf (alist-get name romacs-agent-composer-slash-commands nil nil #'equal) spec))

(romacs-agent-composer-define-slash
 "compact"
 :verb "compact"
 :summary "compress context"
 :face 'romacs-agent-composer-slash-compact
 :rim 'romacs-agent-mode-plan
 :queueable t
 :status "compacting context"
 :done "context compacted"
 :fail "compaction failed")

(romacs-agent-composer-define-slash
 "clear"
 :verb "clear"
 :summary "new conversation"
 :face 'romacs-agent-composer-slash-clear
 :rim 'romacs-working-waiting
 :queueable nil
 :status "clearing conversation"
 :deferred-status "clears after this turn"
 :done "fresh conversation"
 :fail "clear failed")

(defun romacs-agent-composer-slash-spec (name)
  "UI plist registered for slash command NAME, or nil."
  (and (stringp name)
       (alist-get name romacs-agent-composer-slash-commands nil nil #'equal)))

(defun romacs-agent-composer-slash-match (text-or-buffer)
  "Match a registered slash command at the start of TEXT-OR-BUFFER.
Returns (NAME BEG END . SPEC) where BEG..END bounds the `/NAME' token
\(buffer positions for a buffer, 0-based indices for a string), or nil."
  (cond
   ((bufferp text-or-buffer)
    (when (buffer-live-p text-or-buffer)
      (with-current-buffer text-or-buffer
        (save-excursion
          (save-restriction
            (widen)
            (goto-char (point-min))
            (skip-chars-forward " \t\n\r")
            (when (eq (char-after) ?/)
              (let ((beg (point)))
                (forward-char 1)
                (let ((name-beg (point)))
                  (skip-chars-forward "[:alnum:]-")
                  (let ((end (point)))
                    (when (and (> end name-beg)
                               (or (eobp) (memq (char-after) '(?\s ?\t ?\n ?\r))))
                      (let* ((name (buffer-substring-no-properties name-beg end))
                             (spec (romacs-agent-composer-slash-spec name)))
                        (when spec (cons name (cons beg (cons end spec)))))))))))))))
   ((stringp text-or-buffer)
    (when (string-match "\\`[ \t\n\r]*\\(/\\([[:alnum:]-]+\\)\\)\\(?:[ \t\n\r]\\|\\'\\)" text-or-buffer)
      (let* ((name (match-string 2 text-or-buffer))
             (spec (romacs-agent-composer-slash-spec name)))
        (when spec
          (cons name (cons (match-beginning 1) (cons (match-end 1) spec)))))))))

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

(defun romacs-agent-composer--slash-badge (slash)
  "Formatted header badge for matched SLASH command, or nil."
  (when slash
    (let* ((name (car slash))
           (spec (cdddr slash))
           (face (or (plist-get spec :face) 'romacs-popup-title))
           (summary (plist-get spec :summary)))
      (concat (propertize (concat "/" name) 'face face)
              (when summary
                (propertize (concat " · " summary) 'face 'romacs-agent-composer-hint))))))

(defun romacs-agent-composer--rim-face (session _running editing &optional slash)
  "Glass rim & glow face reflecting SESSION, EDITING, and SLASH."
  (cond (editing 'romacs-agent-glyph-mutate)
        ((and slash (plist-get (cdddr slash) :rim)))
        ((when-let* ((kind (romacs-agent-composer--mode-kind session)))
           (romacs-agent-composer--mode-face kind)))
        (t 'romacs-layer-glow)))

(defun romacs-agent-composer--fx-status-text (fx)
  "Short in-flight status phrase for slash FX plist, or nil."
  (when (and fx (eq (plist-get fx :phase) 'active))
    (when-let* ((spec (romacs-agent-composer-slash-spec (plist-get fx :name))))
      (concat (or (and (plist-get fx :deferred) (plist-get spec :deferred-status))
                  (plist-get spec :status))
              "..."))))

(defun romacs-agent-composer--status-label (running editing sending &optional fx)
  "Left-hand status label for RUNNING, EDITING, SENDING, FX, or nil when idle."
  (cond (sending
         (propertize (concat (romacs-agent-glyph 'watching) " sending...")
                     'face 'romacs-agent-composer-hint))
        (editing
         (propertize (concat (romacs-agent-glyph 'queue-held) " editing queued")
                     'face 'romacs-agent-glyph-mutate))
        ((when-let* ((fx-text (romacs-agent-composer--fx-status-text fx))
                     (spec (romacs-agent-composer-slash-spec (plist-get fx :name))))
           (propertize fx-text 'face (or (plist-get spec :face) 'romacs-agent-composer-hint))))
        (running
         (propertize (concat (romacs-agent-glyph 'steer) " steer")
                     'face 'romacs-agent-glyph-agent))))

(defun romacs-agent-composer--accent-keys (hint)
  "HINT, a key hint, with its keys in the accent face.
Replaces `<escape>' with `key-description''s short Escape label."
  (let* ((raw (copy-sequence hint))
         (s (if-let* ((pos (string-search "<escape>" raw)))
                (concat (substring raw 0 pos)
                        (propertize (key-description [?\e]) 'face (get-text-property pos 'face raw))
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

(defun romacs-agent-composer--hints (width editing &optional slash)
  "Key hint string fitting WIDTH columns for the composer header."
  (let* ((spec (and (not editing) slash (cdddr slash)))
         (verb (or (plist-get spec :verb) "send"))
         (queueable (if spec (plist-get spec :queueable) t))
         (short `((romacs-agent-composer-send . ,verb) (romacs-agent-composer-dismiss . "hide")))
         (full (cond
                (editing '((romacs-agent-composer-send . "save") (newline . "line")
                           (romacs-agent-composer-dismiss . "hide")))
                (queueable `((romacs-agent-composer-send . ,verb) (romacs-agent-composer-queue . "queue")
                             (romacs-agent-composer-dismiss . "hide")))
                (t short)))
         (text (romacs-agent-composer--keys full)))
    (if (<= (string-width text) width)
        text
      (let ((compact (romacs-agent-composer--keys short)))
        (if (<= (string-width compact) width) compact "")))))

(defun romacs-agent-composer--keys (commands)
  "The composer's hint line for COMMANDS, (COMMAND . LABEL) pairs."
  (romacs-agent-composer--accent-keys
   (romacs-key-hints commands 'romacs-agent-composer-hint nil "  ")))

(defun romacs-agent-composer--mark (face)
  "The Romacs R mark in FACE."
  (propertize (or (romacs-icon 'romacs) (romacs-agent-glyph 'romacs)) 'face face))

(defun romacs-agent-composer--chip (chip)
  "CHIP as the composer draws it: a glyph the band's own (unstyled, as the
chat's header line keeps it) quiet, not in the composer's bright title."
  (let ((end (string-search " " chip)))
    (if (or (null end) (get-text-property 0 'face chip)) chip
      (let ((chip (copy-sequence chip)))
        (put-text-property 0 end 'face 'shadow chip)
        chip))))

(defun romacs-agent-composer--header (session width running editing sending &optional slash fx chip)
  "Build the 1-line Romacs HUD header for SESSION at WIDTH columns: the
mark, CHIP (what the chat runs on, `romacs-agent-ui-chip-of'), its state,
and the keys that fit."
  (let* ((inner (max 1 (- width 3)))
         (mark (romacs-agent-composer--mark 'romacs-agent-composer-mark))
         (mark (if chip (concat mark "  " (romacs-agent-composer--chip chip)) mark))
         (slash-badge (and (not editing) (romacs-agent-composer--slash-badge slash)))
         (badge (romacs-agent-composer--mode-badge session))
         (status (unless slash-badge
                   (romacs-agent-composer--status-label running editing sending fx)))
         (meta (string-join (delq nil (list slash-badge status badge))
                            (propertize " · " 'face 'romacs-agent-composer-hint)))
         (left (if (string-empty-p meta) mark (concat mark "  " meta)))
         (room (max 0 (- inner (string-width left) 2)))
         (right (romacs-agent-composer--hints room editing slash)))
    (if (string-empty-p right)
        (concat " " (romacs-truncate left inner) " ")
      ;; The keys end at the band's right edge in pixels: a glyph drawn
      ;; wider than its column on the left moves nothing.
      (concat " " (romacs-truncate left (max 1 (- inner (string-width right) 2)))
              (propertize " " 'display `(space :align-to (- right ,(1+ (string-width right)))))
              right " "))))

(defun romacs-agent-composer--line-rows (text columns &optional limit)
  "Rows the display wraps TEXT, one line without its newline, into at
COLUMNS, at most LIMIT.  As `word-wrap' breaks rows (`row_break' in
crates/romacs-layout/src/wrap.rs): a row ends where its next glyph would
pass COLUMNS, at its last wrap point (the first non-blank after a blank),
or at that glyph when the row has none.  A tab stops at the line's
columns, the rows before carrying the width up to each break (a tab
breaking a row with no wrap point, all COLUMNS), every `tab-width'
columns, 8 when that is not a positive integer, as redisplay reads it."
  (let ((cols (max 1 columns)) (len (length text))
        (tab (if (and (integerp tab-width) (> tab-width 0)) tab-width 8))
        (i 0) (start 0) (x 0) (carry 0) (rows 1) (blank nil) (wrap nil))
    (while (and (< i len) (or (not limit) (< rows limit)))
      (let* ((ch (aref text i))
             (white (memq ch '(?\s ?\t)))
             (advance (if (eq ch ?\t)
                          (- tab (% (+ carry x) tab))
                        (char-width ch))))
        (when (and blank (not white)) (setq wrap (cons i x)))
        (setq blank white)
        (if (and (> i start) (> (+ x advance) cols))
            (setq carry (+ carry (cond (wrap (cdr wrap)) ((eq ch ?\t) cols) (t x)))
                  rows (1+ rows) i (if wrap (car wrap) i) start i x 0 blank nil wrap nil)
          (setq x (+ x advance) i (1+ i)))))
    rows))

(defun romacs-agent-composer--wrapped-lines (text columns &optional limit)
  "Number of visual lines TEXT occupies when wrapped to COLUMNS, capped at LIMIT."
  (let ((total 0))
    (cl-loop for line in (split-string (or text "") "\n")
             while (or (not limit) (< total limit))
             do (setq total (+ total (romacs-agent-composer--line-rows
                                      line columns (and limit (- limit total))))))
    (max 1 total)))

(defun romacs-agent-composer--attach-lines (buffer columns)
  "Visual text rows occupied by BUFFER's attachment chip tray at COLUMNS.
Thumbnail chips use a 2-em + 2px-margin image (~2.2 text rows per wrapped
row); non-image file chips occupy 1 text row per wrapped line."
  (if (not (buffer-live-p buffer))
      0
    (with-current-buffer buffer
      (let ((items (and (boundp 'romacs-attach-items) romacs-attach-items)))
        (if (not items)
            0
          (let* ((has-thumb (cl-some (lambda (it) (plist-get it :pixels)) items))
                 (tray (and (fboundp 'romacs-attach-tray-string) (romacs-attach-tray-string)))
                 (text (if (and (stringp tray) (string-suffix-p "\n" tray))
                           (substring tray 0 -1)
                         (or tray "")))
                 (thumb-extra (* 4 (cl-count-if (lambda (it) (plist-get it :pixels)) items)))
                 (cols (max 1 columns))
                 (w (+ (string-width text) thumb-extra))
                 (rows (max 1 (ceiling (max 1 (1+ w)) (float cols)))))
            (if has-thumb (1+ (* rows 2)) rows)))))))

(defun romacs-agent-composer--display-line (pos)
  "The current buffer's line from POS as it shows, as (TEXT . END): its
text with string `display' values, such as shortened image attachment
links, in place of the text they cover; END the newline ending it, or the
buffer's end.  As redisplay reads them (`handle_stop' in
crates/romacs-vm/src/prim/leaf/display_elements.rs): at each position the
highest-priority value there, its text skipped to its overlay's end, so
a value over a newline joins two lines and shows once."
  (let ((parts nil))
    (while (and (< pos (point-max))
                (or (not (eq (char-after pos) ?\n))
                    (stringp (get-char-property pos 'display))))
      (pcase-let ((`(,disp . ,ov) (get-char-property-and-overlay pos 'display)))
        (if (stringp disp)
            (setq parts (cons disp parts)
                  pos (if ov (overlay-end ov) (next-single-char-property-change pos 'display)))
          (let ((next (next-single-char-property-change
                       pos 'display nil (save-excursion (goto-char pos) (line-end-position)))))
            (setq parts (cons (buffer-substring-no-properties pos next) parts)
                  pos next)))))
    (cons (apply #'concat (nreverse parts)) pos)))

(defun romacs-agent-composer--buffer-lines (buffer columns limit)
  "Visual line count of BUFFER (including attachment tray) wrapped to COLUMNS,
stopping once LIMIT is reached."
  (with-current-buffer buffer
    (save-restriction
      (widen)
      (let ((total (romacs-agent-composer--attach-lines buffer columns))
            (pos (point-min))
            (done nil))
        (while (and (not done) (< total limit))
          (pcase-let ((`(,line . ,end) (romacs-agent-composer--display-line pos)))
            (setq total (+ total (romacs-agent-composer--line-rows line columns (- limit total))))
            (if (>= end (point-max))
                (setq done t)
              (setq pos (1+ end)))))
        (max 1 (min total limit))))))

(defun romacs-agent-composer--geometry (window-width char-width border text min-lines max-lines)
  "Compute (COLUMNS LINES . FITS) for a floating composer over WINDOW-WIDTH pixels.
LINES includes 1 row for the composer's header strip; FITS is non-nil when
all of TEXT shows in at most MAX-LINES rows.  Text wraps at COLUMNS less
the two margin columns and the one a window without fringes keeps for its
continuation glyph.  TEXT may be a string or a live buffer (counted in
O(MAX-LINES) without copying all of it)."
  (let* ((inner-px (max char-width (- window-width 32 (* 2 border))))
         (cols (max 24 (/ inner-px (max 1 char-width))))
         (wrap-cols (max 1 (- cols 3)))
         (limit (1+ max-lines))
         (wrapped (if (bufferp text)
                      (romacs-agent-composer--buffer-lines text wrap-cols limit)
                    (romacs-agent-composer--wrapped-lines text wrap-cols limit)))
         (body-lines (max min-lines (min max-lines wrapped))))
    (cons cols (cons (1+ body-lines) (<= wrapped max-lines)))))

(defun romacs-agent-composer--draft-pill (text-or-count &optional slash)
  "Return the saved-draft pill text for TEXT-OR-COUNT and optional SLASH."
  (let ((count (if (integerp text-or-count)
                   text-or-count
                 (length (string-trim (or text-or-count ""))))))
    (when (> count 0)
      (let* ((spec (and slash (cdddr slash)))
             (lead (if slash
                       (propertize (concat "/" (car slash))
                                   'face (or (plist-get spec :face) 'romacs-agent-composer-draft-pill))
                     (propertize (format "draft (%d chars)" count)
                                 'face 'romacs-agent-composer-draft-pill))))
        (concat
         " "
         (romacs-agent-composer--mark 'romacs-agent-composer-pill-mark)
         " "
         lead
         (romacs-agent-composer--accent-keys
          (romacs-key-hint " · type or \\<romacs-agent-log-transcript-map>\\[romacs-agent-log-composer] to resume "
                           'romacs-agent-composer-hint)))))))

(defun romacs-agent-composer--context-pct (session)
  "Integer context usage percentage for SESSION, or nil when unknown."
  (when-let* ((session)
              (used (romacs-agent-context-used session))
              (window (romacs-agent-context-window session))
              ((and (numberp used) (numberp window) (> window 0))))
    (min 100 (max 0 (round (* 100.0 (/ (float used) window)))))))

(defun romacs-agent-composer--fx-rim (fx)
  "Glass rim & glow face for slash action FX plist."
  (pcase (plist-get fx :phase)
    ('done 'romacs-agent-glyph-ok)
    ('failed 'romacs-agent-glyph-fail)
    (_ (or (plist-get (romacs-agent-composer-slash-spec (plist-get fx :name)) :rim)
           'romacs-layer-glow))))

(defun romacs-agent-composer--fx-pill (fx)
  "Format the 1-line floating glass action pill for slash FX."
  (when-let* ((fx)
              (spec (romacs-agent-composer-slash-spec (plist-get fx :name))))
    (let ((mark (romacs-agent-composer--mark 'romacs-agent-composer-pill-mark))
          (phase (plist-get fx :phase))
          (face (or (plist-get spec :face) 'romacs-agent-composer-draft-pill))
          (before (plist-get fx :before-pct))
          (after (plist-get fx :after-pct)))
      (pcase phase
        ('done
         (let ((delta (cond
                       ((and (integerp before) (integerp after) (< after before))
                        (propertize (format " · %d%% → %d%%" before after) 'face 'romacs-agent-glyph-ok))
                       ((integerp after)
                        (propertize (format " · %d%%" after) 'face 'romacs-agent-composer-hint))
                       (t ""))))
           (concat " " mark "  "
                   (propertize (romacs-agent-glyph 'ok) 'face 'romacs-agent-glyph-ok)
                   " "
                   (propertize (or (plist-get spec :done) "done") 'face 'romacs-agent-composer-draft-pill)
                   delta " ")))
        ('failed
         (concat " " mark "  "
                 (propertize (romacs-agent-glyph 'failed) 'face 'romacs-agent-glyph-fail)
                 " "
                 (propertize (or (plist-get spec :fail) "failed") 'face 'romacs-agent-composer-draft-pill)
                 " "))
        (_
         (let* ((status (romacs-agent-composer--fx-status-text fx))
                (pct (if (integerp before)
                         (propertize (format "  %d%%" before) 'face 'romacs-agent-composer-hint)
                       "")))
           (concat " " mark "  "
                   (propertize (romacs-agent-glyph 'working) 'face face)
                   "  "
                   (propertize (or status "") 'face 'romacs-agent-composer-draft-pill)
                   pct " ")))))))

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
      (cursor-type . bar))))

(defun romacs-agent-composer--pill-parameters (&optional rim)
  "Child-frame parameters for the collapsed 1-line floating pill with RIM."
  (let ((edge (or rim 'romacs-layer-glow)))
    `(,@(romacs-layer-glass-parameters romacs-layer-glass 'romacs-agent-composer-glass
                                       8 romacs-agent-composer--radius)
      ,@(when romacs-layer-glass
          `((romacs-layer-outline-face . ,edge)
            (romacs-layer-glow-face . ,edge)))
      (no-accept-focus . t)
      (no-focus-on-map . t)
      (cursor-type . nil))))

;;; State and lifecycle

(defvar-local romacs-agent-composer--chat nil
  "The agent chat buffer that owns this composer or draft-pill buffer.")

(defvar-local romacs-agent-composer--window nil
  "The window showing `romacs-agent-composer--chat' that anchors this floater.")

(defvar-local romacs-agent-composer--last-geom nil
  "Last rendered geometry of this composer or pill frame to skip no-op resizes.")

(defvar-local romacs-agent-composer--last-rim nil
  "Last applied rim face on this composer frame to skip no-op updates.")

(defvar-local romacs-agent-composer--placeholder nil
  "Overlay displaying a dimmed placeholder when the composer buffer is empty.")

(defvar-local romacs-agent-composer--slash-overlay nil
  "Overlay highlighting a recognized leading `/command' token in the composer.")

(defvar-local romacs-agent-composer--last-slash nil
  "Last matched slash command name in this composer buffer.")

(defvar-local romacs-agent-composer--pill nil
  "Companion floating draft-pill buffer owned by an agent chat buffer.")
(put 'romacs-agent-composer--pill 'permanent-local t)

(defvar-local romacs-agent-composer--fx nil
  "Active or settling slash-command state plist owned by a chat buffer.")
(put 'romacs-agent-composer--fx 'permanent-local t)

(defvar-local romacs-agent-composer--fx-settle-timer nil
  "One-shot timer clearing a settled slash-command pill for this chat.")
(put 'romacs-agent-composer--fx-settle-timer 'permanent-local t)

(defvar romacs-agent-composer--open nil
  "List of companion composer buffers currently shown in floating layers.")

(defvar romacs-agent-composer--pills nil
  "List of companion draft-pill buffers currently shown in floating layers.")

(defvar romacs-agent-composer--drafts nil
  "List of floating chat buffers holding a saved draft while hidden, so
their bottom pill reappears when the chat comes back into a window.")

(defvar romacs-agent-composer--fx-chats nil
  "List of chat buffers currently running or settling a slash-command effect.")

(defun romacs-agent-composer--window-for (chat &optional window)
  "The window showing CHAT that anchors its floater, or nil if none shows it.
WINDOW if it shows CHAT, else the selected window if it does, else the
window CHAT's shown pill is anchored to, else the one its composer is,
else any window showing CHAT: a chat split across windows anchors to the
split in use, and a floater stays where it is when another is selected."
  (let ((shows (lambda (w) (and (window-live-p w) (eq (window-buffer w) chat) w)))
        (anchor (lambda (buffer) (and (buffer-live-p buffer)
                                      (buffer-local-value 'romacs-agent-composer--window buffer))))
        (pill (buffer-local-value 'romacs-agent-composer--pill chat)))
    (or (funcall shows window)
        (funcall shows (selected-window))
        (and (memq pill romacs-agent-composer--pills) (funcall shows (funcall anchor pill)))
        (funcall shows (funcall anchor (buffer-local-value 'romacs-agent-log--composer chat)))
        (get-buffer-window chat t))))

(defun romacs-agent-composer--any-tracked-p ()
  "Whether any floating composer, pill, saved draft, or slash fx needs tracking."
  (or romacs-agent-composer--open
      romacs-agent-composer--pills
      romacs-agent-composer--drafts
      romacs-agent-composer--fx-chats))

(defun romacs-agent-composer-active-p ()
  "Whether floating glass composers are active in this display."
  (and romacs-agent-composer-floating (display-graphic-p)))

(defun romacs-agent-composer-visible-p (chat)
  "Whether CHAT's floating composer is currently visible."
  (when-let* ((comp (and (buffer-live-p chat) (buffer-local-value 'romacs-agent-log--composer chat)))
              ((buffer-live-p comp))
              (frame (romacs-layer--frame-of comp)))
    (frame-visible-p frame)))

(defun romacs-agent-composer--fx-cancel-settle (chat)
  "Cancel CHAT's pending slash-fx settle timer if any."
  (when (buffer-live-p chat)
    (with-current-buffer chat
      (when (timerp romacs-agent-composer--fx-settle-timer)
        (cancel-timer romacs-agent-composer--fx-settle-timer)
        (setq romacs-agent-composer--fx-settle-timer nil)))))

(defun romacs-agent-composer--chat-killed ()
  "Kill this chat's companion composer, pill, and slash-fx state when it dies."
  (romacs-agent-composer--fx-cancel-settle (current-buffer))
  (setq romacs-agent-composer--fx nil
        romacs-agent-composer--fx-chats (delq (current-buffer) romacs-agent-composer--fx-chats)
        romacs-agent-composer--drafts (delq (current-buffer) romacs-agent-composer--drafts))
  (when (buffer-live-p romacs-agent-log--composer)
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
                   (propertize " Ask anything..." 'face '(shadow italic) 'cursor t)))))

(defun romacs-agent-composer--sync-slash-overlay (slash)
  "Highlight the recognized leading `/command' SLASH in the current composer."
  (if slash
      (let ((beg (nth 1 slash))
            (end (nth 2 slash))
            (face (or (plist-get (cdddr slash) :face) 'romacs-popup-title)))
        (if (overlayp romacs-agent-composer--slash-overlay)
            (move-overlay romacs-agent-composer--slash-overlay beg end)
          (setq romacs-agent-composer--slash-overlay (make-overlay beg end nil t nil)))
        (overlay-put romacs-agent-composer--slash-overlay 'face face))
    (when (overlayp romacs-agent-composer--slash-overlay)
      (delete-overlay romacs-agent-composer--slash-overlay)
      (setq romacs-agent-composer--slash-overlay nil))))

(defun romacs-agent-composer--on-change (beg end length)
  "Keep composer draft plain, track slash recognition, and refit."
  (romacs-agent-composer--sync-placeholder)
  (when (buffer-live-p romacs-agent-composer--chat)
    (let* ((comp (current-buffer))
           (chat romacs-agent-composer--chat)
           (slash (romacs-agent-composer-slash-match comp))
           (slash-name (car slash))
           (slash-changed (not (equal slash-name romacs-agent-composer--last-slash))))
      (setq romacs-agent-composer--last-slash slash-name)
      (romacs-agent-composer--sync-slash-overlay slash)
      (romacs-agent-log--composer-plain beg end length)
      (with-current-buffer chat
        (romacs-agent-log--draft-emptied beg end length))
      (when (memq comp romacs-agent-composer--open)
        (romacs-agent-composer-fit comp)
        (when slash-changed
          (romacs-agent-composer-refresh-header chat))))))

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

(defun romacs-agent-composer-attach (&optional ask)
  "Attach a file or image into the composer, forwarding prefix ASK."
  (interactive "P" romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'romacs-agent-chat-attach ask))

(defun romacs-agent-composer-menu ()
  "Hide the composer (keeping its draft) and open the owning chat's menu."
  (interactive nil romacs-agent-composer-mode)
  (let ((chat romacs-agent-composer--chat))
    (unless (buffer-live-p chat)
      (user-error "The chat buffer is gone"))
    (romacs-agent-composer-hide chat t)
    (with-current-buffer chat (romacs-agent-menu-map-popup))))

(defun romacs-agent-composer-switch ()
  "Switch the chat's model or harness (`romacs-agent-chat-switch')."
  (interactive nil romacs-agent-composer-mode)
  (romacs-agent-composer--with-chat #'call-interactively #'romacs-agent-chat-switch))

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
  "C-c C-m" #'romacs-agent-composer-switch
  ;; A click on the chip in the composer's header (`romacs-agent-ui-chip-map').
  "<remap> <romacs-agent-chat-switch>" #'romacs-agent-composer-switch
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
  ;; A gutter takes columns the draft's wrapping counts on, and a draft
  ;; numbers no lines; set here, `global-display-line-numbers-mode' passes
  ;; the buffer by.
  (display-line-numbers-mode -1)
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
    (romacs-agent-composer-open
     chat (romacs-agent-composer--window-for chat (buffer-local-value 'romacs-agent-composer--window buf)))))
(put 'romacs-agent-composer--pill-click 'completion-predicate #'ignore)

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

(defun romacs-agent-composer--pill-write (pill label)
  "Write LABEL into PILL buffer when its text or properties changed."
  (with-current-buffer pill
    (let ((text (propertize label 'mouse-face 'highlight 'keymap romacs-agent-composer--pill-map
                            'help-echo "Click or start typing to open composer")))
      (unless (equal-including-properties text (buffer-string))
        (let ((inhibit-read-only t))
          (erase-buffer)
          (insert text)
          (goto-char (point-min)))))))

(defun romacs-agent-composer--pill-hide (chat)
  "Hide CHAT's collapsed draft or action pill if shown."
  (when-let* ((pill (and (buffer-live-p chat) (buffer-local-value 'romacs-agent-composer--pill chat)))
              ((buffer-live-p pill)))
    (setq romacs-agent-composer--pills (delq pill romacs-agent-composer--pills))
    (with-current-buffer pill (setq romacs-agent-composer--last-geom nil))
    (romacs-layer-hide pill)
    (unless (romacs-agent-composer--any-tracked-p)
      (romacs-agent-composer--hooks nil))))

(defun romacs-agent-composer--pill-show (chat win label &optional rim)
  "Render CHAT's bottom pill with LABEL and RIM over WIN."
  (let* ((pill (romacs-agent-composer--pill-buffer chat))
         (frame (romacs-layer--frame pill))
         (cols (max 20 (+ (string-width label) 4)))
         (edge (or rim 'romacs-layer-glow))
         (geom (list (window-edges win t nil t) edge cols))
         (changed (or (not (frame-visible-p frame))
                      (not (equal geom (buffer-local-value 'romacs-agent-composer--last-geom pill))))))
    (with-current-buffer pill
      (setq romacs-agent-composer--window win
            romacs-agent-composer--last-geom geom))
    (romacs-agent-composer--pill-write pill label)
    (when changed
      (modify-frame-parameters frame (romacs-agent-composer--pill-parameters edge))
      (romacs-layer-show pill :position `(window-bottom ,win 16 22) :columns cols :lines 1 :max-lines 1))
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
  "Show CHAT's bottom action or draft pill when composer is hidden, else hide it.
Active/settling slash commands take precedence over saved drafts."
  (when (buffer-live-p chat)
    (if (not (buffer-local-value 'romacs-agent-log--floating chat))
        (romacs-agent-composer--pill-hide chat)
      (let* ((comp (buffer-local-value 'romacs-agent-log--composer chat))
             (fx (buffer-local-value 'romacs-agent-composer--fx chat))
             (visible (romacs-agent-composer-visible-p chat))
             (count (romacs-agent-composer--trimmed-length comp))
             (slash (and (> count 0) (romacs-agent-composer-slash-match comp)))
             (draft-label (and (not visible) (> count 0)
                               (romacs-agent-composer--draft-pill count slash)))
             (fx-label (and (not visible) fx (romacs-agent-composer--fx-pill fx)))
             (label (or fx-label draft-label))
             (rim (cond (fx-label (romacs-agent-composer--fx-rim fx))
                        (slash (plist-get (cdddr slash) :rim))))
             (win (romacs-agent-composer--window-for chat window)))
        (if draft-label
            (progn
              (cl-pushnew chat romacs-agent-composer--drafts)
              (romacs-agent-composer--hooks t))
          (setq romacs-agent-composer--drafts (delq chat romacs-agent-composer--drafts)))
        (if (and label (window-live-p win) (eq (window-buffer win) chat))
            (romacs-agent-composer--pill-show chat win label rim)
          (romacs-agent-composer--pill-hide chat))))))

;;; Slash command actions

(defun romacs-agent-composer--refresh-separator ()
  "Refresh the current chat buffer's separator when initialized."
  (when (and (fboundp 'romacs-agent-log--separator) romacs-agent-log--end)
    (romacs-agent-log--separator)))

(defun romacs-agent-composer-slash-clear (chat)
  "Remove any active or settling slash command state on CHAT."
  (when (buffer-live-p chat)
    (romacs-agent-composer--fx-cancel-settle chat)
    (with-current-buffer chat
      (setq romacs-agent-composer--fx nil)
      (setq romacs-agent-composer--fx-chats (delq chat romacs-agent-composer--fx-chats))
      (romacs-agent-composer-sync-pill chat)
      (romacs-agent-composer-refresh-header chat)
      (romacs-agent-composer--refresh-separator))))

(cl-defun romacs-agent-composer-slash-start (chat name &key deferred before-pct)
  "Show the in-flight state of slash command NAME on CHAT."
  (when (and (buffer-live-p chat) (romacs-agent-composer-slash-spec name))
    (romacs-agent-composer--fx-cancel-settle chat)
    (with-current-buffer chat
      (let ((pct (or before-pct
                     (and (equal name "compact")
                          (romacs-agent-composer--context-pct romacs-agent-log--session)))))
        (setq romacs-agent-composer--fx
              (list :name name :phase 'active :start (float-time)
                    :deferred (and deferred t) :before-pct pct)))
      (cl-pushnew chat romacs-agent-composer--fx-chats)
      (add-hook 'kill-buffer-hook #'romacs-agent-composer--chat-killed nil t)
      (romacs-agent-composer--hooks t)
      (romacs-agent-composer-sync-pill chat)
      (romacs-agent-composer-refresh-header chat)
      (romacs-agent-composer--refresh-separator))))

(defun romacs-agent-composer-slash-finish (chat phase &optional after-pct)
  "Settle CHAT's active slash command to PHASE (`done' or `failed')."
  (when (buffer-live-p chat)
    (with-current-buffer chat
      (when-let* ((fx romacs-agent-composer--fx)
                  ((eq (plist-get fx :phase) 'active)))
        (romacs-agent-composer--fx-cancel-settle chat)
        (setq romacs-agent-composer--fx
              (plist-put (plist-put (copy-sequence fx) :phase phase) :after-pct after-pct))
        (romacs-agent-composer-sync-pill chat)
        (romacs-agent-composer-refresh-header chat)
        (romacs-agent-composer--refresh-separator)
        (let ((delay (if (eq phase 'failed) 2.5 2.2)))
          (setq romacs-agent-composer--fx-settle-timer
                (run-at-time delay nil #'romacs-agent-composer-slash-clear chat)))))))

(defun romacs-agent-composer-slash-doing (chat)
  "Return divider (STATE . WORDS) for CHAT's active slash effect, or nil."
  (when (buffer-live-p chat)
    (when-let* ((fx (buffer-local-value 'romacs-agent-composer--fx chat))
                ((eq (plist-get fx :phase) 'active))
                ((not (plist-get fx :deferred)))
                (text (romacs-agent-composer--fx-status-text fx)))
      (cons 'working text))))

(defun romacs-agent-composer-observe-event (chat session event)
  "Drive CHAT's slash-command state from SESSION's live EVENT."
  (when (buffer-live-p chat)
    (let* ((type (plist-get event :type))
           (fx (buffer-local-value 'romacs-agent-composer--fx chat))
           (active (and fx (eq (plist-get fx :phase) 'active)))
           (name (and active (plist-get fx :name))))
      ;; Auto-detect compaction started by the harness or a queued /compact.
      (when (and (not active)
                 (or (and (eq type 'record-state) (romacs-agent-compacting session))
                     (and (eq type 'input)
                          (equal (car (romacs-agent-composer-slash-match (plist-get event :text))) "compact"))))
        (romacs-agent-composer-slash-start
         chat "compact" :before-pct (romacs-agent-composer--context-pct session))
        (setq fx (buffer-local-value 'romacs-agent-composer--fx chat)
              active t name "compact"))
      (when active
        (cond
         ((equal name "compact")
          (pcase type
            ('error (romacs-agent-composer-slash-finish chat 'failed))
            ('done (romacs-agent-composer-slash-finish
                    chat 'done (romacs-agent-composer--context-pct session)))
            ('compacted
             (when (eq (romacs-agent-state session) 'idle)
               (romacs-agent-composer-slash-finish
                chat 'done (romacs-agent-composer--context-pct session))))
            ('exit (romacs-agent-composer-slash-finish
                    chat (if (eql (plist-get event :status) 0) 'done 'failed)
                    (romacs-agent-composer--context-pct session)))))
         ((equal name "clear")
          (pcase type
            ('renewed (romacs-agent-composer-slash-finish chat 'done))
            ('done
             (when (plist-get fx :deferred)
               (with-current-buffer chat
                 (setq romacs-agent-composer--fx (plist-put (copy-sequence fx) :deferred nil))
                 (romacs-agent-composer-sync-pill chat))))
            ('error
             (unless (plist-get fx :deferred)
               (romacs-agent-composer-slash-finish chat 'failed))))))))))

;;; Header, geometry, and window tracking

(defun romacs-agent-composer--busy-p (chat)
  "Whether CHAT's session is actively running a foreground turn."
  (with-current-buffer chat
    (and (romacs-agent-log--running-p)
         (not (and romacs-agent-log--session
                   (romacs-agent--background-waiting-p romacs-agent-log--session))))))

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
           (running (romacs-agent-composer--busy-p chat))
           (editing (buffer-local-value 'romacs-agent-log-queue--editing chat))
           (sending (buffer-local-value 'romacs-agent-log--sending chat))
           (fx (buffer-local-value 'romacs-agent-composer--fx chat))
           (slash (romacs-agent-composer-slash-match comp))
           (rim (romacs-agent-composer--rim-face session running editing slash)))
      (with-current-buffer comp
        (when (and frame romacs-layer-glass (not (eq rim romacs-agent-composer--last-rim)))
          (setq romacs-agent-composer--last-rim rim)
          (modify-frame-parameters frame `((romacs-layer-outline-face . ,rim)
                                           (romacs-layer-glow-face . ,rim))))
        (setq-local header-line-format
                    (romacs-agent-composer--header session cols running editing sending slash fx
                                                   (romacs-agent-ui-chip-of chat)))))))

(defun romacs-agent-composer-fit (comp &optional window force)
  "Position and size COMP's glass layer at the bottom of WINDOW.
Skips re-laying out the frame when geometry is unchanged unless FORCE."
  (when (buffer-live-p comp)
    (let* ((chat (buffer-local-value 'romacs-agent-composer--chat comp))
           (win (and (buffer-live-p chat) (romacs-agent-composer--window-for chat window))))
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
               (slash (romacs-agent-composer-slash-match comp))
               (rim (romacs-agent-composer--rim-face
                     (buffer-local-value 'romacs-agent-log--session chat)
                     (romacs-agent-composer--busy-p chat)
                     (buffer-local-value 'romacs-agent-log-queue--editing chat)
                     slash))
               (changed (or force (not (frame-visible-p frame))
                            (not (equal geom (buffer-local-value 'romacs-agent-composer--last-geom comp))))))
          (with-current-buffer comp
            (setq romacs-agent-composer--window win
                  romacs-agent-composer--last-geom geom))
          (when changed
            (with-current-buffer comp (setq romacs-agent-composer--last-rim rim))
            (modify-frame-parameters frame (romacs-agent-composer--frame-parameters rim))
            (romacs-layer-show comp :position `(window-bottom ,win 16 22)
                               :columns (car size) :lines (cadr size)
                               :max-lines (1+ romacs-agent-composer-max-lines))
            (set-window-margins (frame-root-window frame) 1 1)
            (romacs-agent-composer-refresh-header chat))
          (when (cddr size) (romacs-agent-composer--show-top (frame-root-window frame)))
          frame)))))

(defun romacs-agent-composer--show-top (window)
  "Start WINDOW, a composer showing all of its draft, at the draft's top.
A start a too-short frame scrolled forward would otherwise outlive the
frame's growing, hiding the first rows over blank ones."
  (with-current-buffer (window-buffer window)
    (unless (= (window-start window) (point-min))
      ;; NOFORCE: should the draft not fit after all, redisplay scrolls
      ;; to point rather than moving point.
      (set-window-start window (point-min) t))
    (unless (zerop (window-vscroll window)) (set-window-vscroll window 0))
    (unless (zerop (window-hscroll window)) (set-window-hscroll window 0))))

(defun romacs-agent-composer--follow (&optional _frame)
  "Keep open floating composers and pills aligned with their chat windows."
  (dolist (comp (copy-sequence romacs-agent-composer--open))
    (if (not (buffer-live-p comp))
        (progn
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
        (progn
          (setq romacs-agent-composer--pills (delq pill romacs-agent-composer--pills)))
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
      (romacs-agent-composer-sync-pill chat)))
  (dolist (chat (copy-sequence romacs-agent-composer--fx-chats))
    (if (not (buffer-live-p chat))
        (setq romacs-agent-composer--fx-chats (delq chat romacs-agent-composer--fx-chats))
      (romacs-agent-composer-sync-pill chat)))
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
         (win (or (romacs-agent-composer--window-for chat window) (selected-window)))
         (frame (romacs-agent-composer-fit comp win t)))
    (when frame
      (setq romacs-agent-composer--drafts (delq chat romacs-agent-composer--drafts))
      (romacs-agent-composer--pill-hide chat)
      (cl-pushnew comp romacs-agent-composer--open)
      (romacs-agent-composer--hooks t)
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
      (romacs-layer-hide comp)
      (when return-p
        (let ((root (romacs-layer--root-frame)))
          (select-frame-set-input-focus root)
          (when (and (window-live-p win) (eq (window-buffer win) chat))
            (select-window win))))
      (romacs-agent-composer-sync-pill chat win))))

(provide 'romacs-agent-composer)
;;; romacs-agent-composer.el ends here
