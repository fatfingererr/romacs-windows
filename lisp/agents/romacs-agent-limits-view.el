;;; romacs-agent-limits-view.el --- The *Limits* buffer: each account's usage, drawn  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; `romacs-agent-limits' shows *Limits*: a section per harness, its
;; accounts in pool order, as T3 Code's usage page.  Under each account a
;; line per window it knows: a bar of its use, drawn to an eighth of a
;; cell, the rest of it the slack thread of the house's working thread
;; (crates/romacs-logo/src/working.rs) and a full window taut; a tick
;; where the window's time is, so a bar past it runs ahead of its pace;
;; its use, a pace mark and its reset.  An account whose limits cannot be
;; asked now says so, and its bars dim: they are as last checked.
;;
;; Rows are plists made by pure functions of the accounts' rows
;; (`romacs-agent-limits-accounts'); the buffer is a list (romacs-list.el)
;; drawn again only as limits change, and while it shows.  As a report
;; changes a window, its bar eases to its new use and a light sweeps over
;; its account (`romacs-agent-limits-animate'): a short animation on the
;; one frame clock (romacs-animate.el), which runs only while the buffer
;; shows in the focused frame and stops as it ends.  Every mark is a role
;; of `romacs-agent-glyph-alist'.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-agent)
(require 'romacs-agent-usage)
(require 'romacs-agent-limits)
(require 'romacs-agent-glyphs)
(require 'romacs-agent-ui)
(require 'romacs-list)
(require 'romacs-key-hint)
(require 'romacs-truncate)
(require 'romacs-animate)

(declare-function romacs-color-legible "romacs-theme" (color &optional background contrast))
(declare-function romacs-color-mix "romacs-theme" (a b amount))
(declare-function romacs-color-hex "romacs-theme" (color))

(defcustom romacs-agent-limits-animate t
  "Whether *Limits* moves as a report changes it: each changed bar eases
to its new use, and a light sweeps over its account.  Motion stops
wherever Romacs's own motion is off (`romacs-animation')."
  :type 'boolean :group 'romacs-agent)

;;; Faces

(defface romacs-agent-limits-heading '((t :inherit bold))
  "A harness's name over its accounts."
  :group 'romacs-agent)
(defface romacs-agent-limits-account '((t :weight bold))
  "An account's name."
  :group 'romacs-agent)
(defface romacs-agent-limits-label '((t :inherit romacs-agent-dim))
  "A window's name, and what an account's line says beside its name."
  :group 'romacs-agent)
(defface romacs-agent-limits-ok '((t :inherit success))
  "A window with room: under `romacs-agent-limits-warn-at' used."
  :group 'romacs-agent)
(defface romacs-agent-limits-warn '((t :inherit warning))
  "A window nearly used: from `romacs-agent-limits-warn-at'."
  :group 'romacs-agent)
(defface romacs-agent-limits-full '((t :inherit error))
  "A window used up."
  :group 'romacs-agent)
(defface romacs-agent-limits-track '((t :inherit shadow))
  "The unused rest of a window's bar, and a bar as last checked."
  :group 'romacs-agent)
(defface romacs-agent-limits-tick '((t :inherit default :weight bold))
  "The tick on a bar where its window's time is."
  :group 'romacs-agent)
(defface romacs-agent-limits-paused '((t :inherit romacs-working-waiting))
  "An account whose limits cannot be asked now."
  :group 'romacs-agent)
(defface romacs-agent-limits-refused '((t :inherit error))
  "An account whose sign-in is refused."
  :group 'romacs-agent)
(defface romacs-agent-limits-sweep '((t :inherit highlight))
  "The core of the light that sweeps over an account just checked."
  :group 'romacs-agent)
(defface romacs-agent-limits-sweep-edge '((t :inherit highlight))
  "The soft edges of the light that sweeps over an account just checked."
  :group 'romacs-agent)

(defconst romacs-agent-limits-warn-at 0.75
  "The use from which a window's bar warns.")

(defun romacs-agent-limits--apart-p (a b)
  "Whether colours A and B, #rrggbb, are told apart by hue: 30 degrees."
  (let* ((la (romacs-color-oklab a)) (lb (romacs-color-oklab b))
         (turn (abs (- (atan (nth 2 la) (nth 1 la)) (atan (nth 2 lb) (nth 1 lb))))))
    (>= (min turn (- (* 2 float-pi) turn)) (/ float-pi 6))))

(defun romacs-agent-limits--levels ()
  "Each bar face, its colour and the face it falls back on: room, nearly
used and used up are the theme's success,
warning and error, but where one's hue is too near the next one's, the
working thread's running colour for room and its waiting colour for
nearly used (romacs-working.el chooses those apart by hue)."
  (let* ((colour (lambda (face) (romacs-color-hex (face-foreground face nil t))))
         (full (funcall colour 'error))
         (warn (funcall colour 'warning))
         (warn (if (and warn full (romacs-agent-limits--apart-p warn full)) warn (funcall colour 'romacs-working-waiting)))
         (ok (funcall colour 'success))
         (ok (if (and ok warn (romacs-agent-limits--apart-p ok warn) (or (null full) (romacs-agent-limits--apart-p ok full)))
                 ok
               (funcall colour 'romacs-working-running))))
    (list (list 'romacs-agent-limits-ok ok 'success) (list 'romacs-agent-limits-warn warn 'warning)
          (list 'romacs-agent-limits-full full 'error) (list 'romacs-agent-limits-track (funcall colour 'shadow) 'shadow)
          (list 'romacs-agent-limits-refused full 'error))))

(defun romacs-agent-limits--derive (&rest _)
  "Make the bars' colours (`romacs-agent-limits--levels') read at 3:1 on
the theme's background (a bar is no text, but must read), and the sweep
a soft tint of its running colour: each as its default spec, so a
theme's or the user's own spec still wins."
  (when (fboundp 'romacs-color-legible)
    (pcase-dolist (`(,face ,colour ,from) (romacs-agent-limits--levels))
      (let ((colour (and colour (romacs-color-legible colour nil 3.0))))
        (face-spec-set face (if colour `((t :foreground ,colour)) `((t :inherit ,from))) 'face-defface-spec)))
    (let* ((bg (romacs-color-hex (face-background 'default nil t)))
           (glow (romacs-color-hex (face-foreground 'romacs-working-running nil t))))
      (pcase-dolist (`(,face . ,amount) '((romacs-agent-limits-sweep . 0.2) (romacs-agent-limits-sweep-edge . 0.09)))
        (face-spec-set face (if (and bg glow) `((t :background ,(romacs-color-mix bg glow amount))) '((t :inherit highlight)))
                       'face-defface-spec)))))

(add-hook 'enable-theme-functions #'romacs-agent-limits--derive)
(add-hook 'disable-theme-functions #'romacs-agent-limits--derive)
(romacs-agent-limits--derive)

;;; Drawing a window: pure

(defun romacs-agent-limits--level-face (used)
  "The face of a bar USED (a fraction): room, nearly used, used up."
  (cond ((>= used 1.0) 'romacs-agent-limits-full)
        ((>= used romacs-agent-limits-warn-at) 'romacs-agent-limits-warn)
        (t 'romacs-agent-limits-ok)))

(defun romacs-agent-limits--cells (glyph width)
  "WIDTH columns of GLYPH repeated: a glyph two columns wide, half as many."
  (let ((w (max 1 (string-width glyph))))
    (concat (apply #'concat (make-list (/ width w) glyph)) (make-string (% width w) ?\s))))

(defun romacs-agent-limits--tick (bar at fill)
  "BAR with the `limits-tick' mark at column AT: a notch cut in the fill
within FILL columns, a mark on the thread past them."
  (concat (substring bar 0 at)
          (propertize (romacs-agent-glyph 'limits-tick)
                      'face (if (< at fill) (get-text-property at 'face bar) 'romacs-agent-limits-tick))
          (substring bar (1+ at))))

(defun romacs-agent-limits-bar (used width &optional tick face)
  "A bar WIDTH columns of USED (a fraction): whole cells filled solid,
then the eighths of a cell the rest makes (`romacs-agent-glyph'
`limits-bar', one eighth to seven), the unused rest the slack thread
\(`limits-slack'); a full bar is solid, the taut thread (`limits-taut')
its texture.  TICK (a fraction) puts the `limits-tick' mark where it
falls.  FACE, when given, draws the bar's use in it, not its level's."
  (let* ((used (min 1.0 (max 0.0 used)))
         (face (or face (romacs-agent-limits--level-face used)))
         (solid (list :inherit face :inverse-video t))
         (eighths (romacs-agent-glyph 'limits-bar))
         (cell (max 1 (string-width (substring eighths 0 1))))
         (cells (/ width cell))
         (filled (round (* used cells 8)))
         (part (and (< 0 (% filled 8)) (<= (% filled 8) (length eighths)) (aref eighths (1- (% filled 8)))))
         (bar (if (>= used 1.0)
                  (propertize (romacs-agent-limits--cells (romacs-agent-glyph 'limits-taut) (* cells cell)) 'face solid)
                (concat (propertize (make-string (* cell (/ filled 8)) ?\s) 'face solid)
                        (if part (propertize (romacs-list-cell (string part) cell) 'face face) "")
                        (propertize (romacs-agent-limits--cells (romacs-agent-glyph 'limits-slack)
                                                                (* cell (- cells (/ filled 8) (if part 1 0))))
                                    'face 'romacs-agent-limits-track)))))
    (romacs-list-cell (if (and tick (< tick 1.0) (> cells 2))
                          (romacs-agent-limits--tick bar (min (1- (length bar)) (floor (* tick (length bar))))
                                                     (if (>= used 1.0) (length bar) (* cell (/ filled 8))))
                        bar)
                      width)))

(defun romacs-agent-limits--pace-mark (pace)
  "The mark of PACE (`romacs-agent-usage-pace''s): ahead, on or under."
  (pcase pace
    ('ahead (propertize (romacs-agent-glyph 'limits-ahead) 'face 'romacs-agent-limits-warn))
    ('on (propertize (romacs-agent-glyph 'limits-on) 'face 'romacs-agent-limits-label))
    ('under (propertize (romacs-agent-glyph 'limits-under) 'face 'romacs-agent-limits-ok))
    (_ " ")))

(defun romacs-agent-limits--when (resets now)
  "When RESETS is from NOW, as a window's line says it: how long, then
its local time, as 1d22h · Mon 08:00; nil when it is not known."
  (cond ((not (numberp resets)) nil)
        ((<= resets now) "reset · unchecked")
        (t (format "%s · %s" (romacs-agent-limits--in (- resets now))
                   (format-time-string (if (< (- resets now) 86400) "%H:%M" "%a %H:%M") resets)))))

(defun romacs-agent-limits--reset-text (resets now)
  "When RESETS is from NOW, faced: how long in the text's face, the clock
time dim."
  (let ((text (or (romacs-agent-limits--when resets now) "")))
    (if (string-match " · " text)
        (concat (substring text 0 (match-beginning 0))
                (propertize (substring text (match-beginning 0)) 'face 'romacs-agent-limits-label))
      (propertize text 'face 'romacs-agent-limits-label))))

(defun romacs-agent-limits--ago (time now)
  "TIME from NOW, as an account's line says when it was checked."
  (cond ((null time) "never checked")
        ((< (- now time) 60) "checked just now")
        (t (format "checked %s ago" (romacs-agent-limits--in (- now time))))))

(defconst romacs-agent-limits--label-width 16 "Columns a window's name takes.")
(defconst romacs-agent-limits--indent "      " "What a window's line starts with.")

(defun romacs-agent-limits--bar-width (width)
  "The columns a window's bar takes in a line WIDTH wide."
  (max 10 (min 48 (- width (length romacs-agent-limits--indent) romacs-agent-limits--label-width 30))))

(defun romacs-agent-limits--gauge (window used width stale)
  "WINDOW's bar at USED and its use in percent, the part of its line an
animation draws again.  STALE, as last checked: dim, no tick.  Past its
reset, its use is not known: empty."
  (let ((past (plist-get window :past)))
    (concat (romacs-agent-limits-bar (if past 0.0 used) (romacs-agent-limits--bar-width width)
                                     (and (not past) (not stale) (car (plist-get window :pace)))
                                     (and stale 'romacs-agent-limits-track))
            (propertize (format " %4s" (if past "--" (format "%d%%" (round (* 100 used)))))
                        'face (if (or stale past) 'romacs-agent-limits-label (romacs-agent-limits--level-face used))))))

(defun romacs-agent-limits--window-line (row used width)
  "ROW, a window's, drawn at USED, WIDTH wide."
  (let ((window (plist-get row :window)))
    (romacs-truncate
     (concat romacs-agent-limits--indent
             (propertize (romacs-list-cell (plist-get window :label) romacs-agent-limits--label-width)
                         'face 'romacs-agent-limits-label)
             " "
             (propertize (romacs-agent-limits--gauge window used width (plist-get row :stale))
                         'romacs-agent-limits-gauge (plist-get row :id))
             "  " (romacs-agent-limits--pace-mark (and (not (plist-get row :stale)) (cdr (plist-get window :pace))))
             "  " (romacs-agent-limits--reset-text (plist-get window :resets) (plist-get row :now)))
     width)))

;;; Drawing an account and a harness: pure

(defun romacs-agent-limits--state (account now)
  "What ACCOUNT's line says after its name, as of NOW."
  (let ((ago (romacs-agent-limits--ago (plist-get account :time) now)))
    (cond
     ((eq (plist-get account :status) 'unavailable)
      (propertize (format "%s sign-in refused: %s" (romacs-agent-glyph 'denied) (or (plist-get account :reason) ""))
                  'face 'romacs-agent-limits-refused))
     ((plist-get account :paused)
      (concat (propertize (format "%s paused" (romacs-agent-glyph 'limits-paused)) 'face 'romacs-agent-limits-paused)
              (propertize (format " · %s · %s" ago (plist-get account :paused)) 'face 'romacs-agent-limits-label)))
     (t (propertize (string-join (delq nil (list (plist-get account :plan)
                                                 (and (> (plist-get account :live) 0) (format "%d live" (plist-get account :live)))
                                                 (and (> (plist-get account :busy) 0) (format "%d busy" (plist-get account :busy)))
                                                 ago))
                                 " · ")
                    'face 'romacs-agent-limits-label)))))

(defun romacs-agent-limits--account-line (row width)
  "ROW, an account's, WIDTH wide: its pick mark, name and state."
  (let ((account (plist-get row :account)))
    (romacs-truncate
     (concat "  " (if (plist-get account :pick) (romacs-agent-glyph-padded 'picked 'unpicked)
                    (propertize (romacs-agent-glyph-padded 'unpicked 'picked) 'face 'romacs-agent-limits-label))
             " " (propertize (romacs-list-cell (plist-get account :name) 14) 'face 'romacs-agent-limits-account)
             " " (romacs-agent-limits--state account (plist-get row :now)))
     width)))

(defun romacs-agent-limits-pool (accounts now)
  "What ACCOUNTS (`romacs-agent-limits-accounts') hold as one pool as of
NOW: (:room N :of N :kinds ((KIND . USED) ...)), USED the mean of the
accounts' unscoped windows of KIND not reset since, of those whose
limits are current: a paused account's are as last checked."
  (list :room (cl-count-if (lambda (a) (plist-get a :room)) accounts) :of (length accounts)
        :kinds (cl-loop for kind in '(session weekly monthly)
                        for uses = (cl-loop for account in (cl-remove-if (lambda (a) (or (plist-get a :paused)
                                                                                         (eq (plist-get a :status) 'unavailable)))
                                                                         accounts)
                                            for window = (cl-find-if (lambda (w) (and (eq (plist-get w :kind) kind) (not (plist-get w :scope))
                                                                                      (not (plist-get w :past))))
                                                                     (plist-get account :windows))
                                            when window collect (plist-get window :used))
                        when uses collect (cons kind (/ (apply #'+ uses) (length uses))))))

(defun romacs-agent-limits--pool-kind (kind used compact)
  "A pool's mean USED of KIND as its heading says it; COMPACT, its
initial alone and no bar."
  (let ((name (pcase kind ('session "Session") ('weekly "Weekly") (_ "Monthly"))))
    (concat (format "  %s " (if compact (substring name 0 1) name))
            (if compact "" (concat (romacs-agent-limits-bar used 8) " "))
            (propertize (format "%d%%" (round (* 100 used))) 'face (romacs-agent-limits--level-face used)))))

(defun romacs-agent-limits--harness-line (row width)
  "ROW, a harness's heading with its pool, WIDTH wide: compact under 90
columns."
  (let ((pool (plist-get row :pool)) (compact (< width 90)))
    (romacs-truncate
     (concat (romacs-agent-ui--harness-icon (plist-get row :harness)) " "
             (propertize (romacs-agent--harness-display (plist-get row :harness)) 'face 'romacs-agent-limits-heading)
             (format "   %d/%d with room   mean" (plist-get pool :room) (plist-get pool :of))
             (mapconcat (pcase-lambda (`(,kind . ,used)) (romacs-agent-limits--pool-kind kind used compact))
                        (plist-get pool :kinds) " "))
     width)))

(defun romacs-agent-limits-rows (now)
  "The rows of *Limits* as of NOW: each harness with an enabled account
\(`romacs-agent-limits-harnesses'), then its accounts, each followed by
its windows."
  (cl-loop for harness in (romacs-agent-limits-harnesses)
           for accounts = (romacs-agent-limits-accounts harness now)
           append (cons (list :id (list 'harness harness) :kind 'harness :harness harness
                              :pool (romacs-agent-limits-pool accounts now))
                        (cl-loop for account in accounts
                                 for name = (plist-get account :name)
                                 append (cons (list :id (list 'account name) :kind 'account :account account :now now)
                                              (mapcar (lambda (w)
                                                        (list :id (list 'window name (plist-get w :id)) :kind 'window :account account
                                                              :window w :now now
                                                              :stale (and (or (plist-get account :paused)
                                                                              (eq (plist-get account :status) 'unavailable))
                                                                          t)))
                                                      (plist-get account :windows)))))))

;;; Motion

(defconst romacs-agent-limits--duration 0.5 "Seconds a change moves for.")
(defconst romacs-agent-limits--sweep-width 10 "Columns the sweep's light spans.")

(defvar-local romacs-agent-limits--drawn nil
  "Each window's use as last drawn at rest, by its row's id: what a change
eases from.")
(defvar-local romacs-agent-limits--motion nil
  "The change moving now, or nil: (:start TIME :from ALIST :accounts NAMES).")
(defvar-local romacs-agent-limits--sweep nil "The overlays of the sweep's light, while it moves.")

(defun romacs-agent-limits-eased (from to progress)
  "From FROM to TO at PROGRESS (0 to 1) of the way, easing out."
  (let ((p (min 1.0 (max 0.0 progress)))) (+ from (* (- to from) (- 1.0 (expt (- 1.0 p) 3))))))

(defun romacs-agent-limits--uses (rows)
  "Each window row of ROWS' use, by its id."
  (cl-loop for row in rows when (eq (plist-get row :kind) 'window)
           collect (cons (plist-get row :id) (plist-get (plist-get row :window) :used))))

(defun romacs-agent-limits-changes (drawn rows)
  "What moves from DRAWN (`romacs-agent-limits--drawn', nil when nothing
was drawn yet: every bar grows from empty) to ROWS: (FROM . ACCOUNTS),
FROM each changed window's use before by its id, ACCOUNTS the names of
their accounts; nil when nothing changed."
  (let ((from nil) (accounts nil))
    (pcase-dolist (`(,id . ,used) (romacs-agent-limits--uses rows))
      (let ((before (if drawn (cdr (assoc id drawn)) 0.0)))
        (unless (and before (= before used))
          (push (cons id (or before 0.0)) from)
          (cl-pushnew (nth 1 id) accounts :test #'equal))))
    (and from (cons from accounts))))

(defun romacs-agent-limits--used-at (row)
  "ROW's use as the motion now draws it."
  (let ((used (plist-get (plist-get row :window) :used)))
    (if-let* ((motion romacs-agent-limits--motion)
              (from (cdr (assoc (plist-get row :id) (plist-get motion :from)))))
        (romacs-agent-limits-eased from used (/ (- (float-time) (plist-get motion :start)) romacs-agent-limits--duration))
      used)))

(defun romacs-agent-limits--gauges ()
  "Draw each moving bar of the buffer again where it stands, in place."
  (let ((inhibit-read-only t) (at (point-min)))
    (save-excursion
      (while (setq at (text-property-not-all at (point-max) 'romacs-agent-limits-gauge nil))
        (let* ((end (next-single-property-change at 'romacs-agent-limits-gauge nil (point-max)))
               (row (get-text-property at 'romacs-list-row))
               (gauge (propertize (romacs-agent-limits--gauge (plist-get row :window) (romacs-agent-limits--used-at row)
                                                              romacs-list--width (plist-get row :stale))
                                  'romacs-agent-limits-gauge (plist-get row :id) 'romacs-list-row row)))
          (if (not (assoc (plist-get row :id) (plist-get romacs-agent-limits--motion :from)))
              (setq at end)
            (goto-char at)
            (delete-region at end)
            (insert gauge)
            (setq at (point))))))))

(defun romacs-agent-limits--sweep-spans (bol eol progress)
  "Where the sweep's light is on a line from BOL to EOL, PROGRESS (0 to 1)
of the way: ((START END FACE) ...), its core between two soft edges."
  (let* ((band romacs-agent-limits--sweep-width) (edge 3)
         (start (+ bol (round (- (* progress (+ (- eol bol) band)) band)))))
    (cl-loop for (from to face) in `((0 ,edge romacs-agent-limits-sweep-edge)
                                     (,edge ,(- band edge) romacs-agent-limits-sweep)
                                     (,(- band edge) ,band romacs-agent-limits-sweep-edge))
             for a = (max bol (+ start from)) for b = (min eol (+ start to))
             when (< a b) collect (list a b face))))

(defun romacs-agent-limits--sweep-at (progress)
  "Put the sweep's light PROGRESS (0 to 1) of the way along each moving
account's line; at 1, take it away."
  (mapc #'delete-overlay romacs-agent-limits--sweep)
  (setq romacs-agent-limits--sweep nil)
  (when (< progress 1.0)
    (save-excursion
      (goto-char (point-min))
      (let ((names (plist-get romacs-agent-limits--motion :accounts)))
        (while (not (eobp))
          (let ((row (get-text-property (point) 'romacs-list-row)))
            (when (and (eq (plist-get row :kind) 'account) (member (plist-get (plist-get row :account) :name) names))
              (pcase-dolist (`(,a ,b ,face) (romacs-agent-limits--sweep-spans (pos-bol) (pos-eol) progress))
                (let ((overlay (make-overlay a b)))
                  (overlay-put overlay 'face face)
                  (push overlay romacs-agent-limits--sweep)))))
          (forward-line 1))))))

(defun romacs-agent-limits--settle ()
  "End the motion: every bar where it is going, the light gone."
  (romacs-animate-stop 'romacs-agent-limits)
  (romacs-agent-limits--gauges)
  (setq romacs-agent-limits--motion nil)
  (romacs-agent-limits--sweep-at 1.0))

(defun romacs-agent-limits--frame (_dt)
  "One frame of the motion: the bars eased, the light moved on; with
none, the clock stops."
  (if (not romacs-agent-limits--motion)
      (romacs-animate-stop 'romacs-agent-limits)
    (let ((progress (/ (- (float-time) (plist-get romacs-agent-limits--motion :start)) romacs-agent-limits--duration)))
      (if (>= progress 1.0)
          (romacs-agent-limits--settle)
        (romacs-agent-limits--gauges)
        (romacs-agent-limits--sweep-at progress)))))

(defun romacs-agent-limits--watched-p ()
  "Whether the selected frame shows the buffer and has focus, or had no
focus change yet: where the frame clock runs (romacs-animate.el).  A
motion started elsewhere would hold its first frame until then."
  (and (get-buffer-window-list (current-buffer) 'nomini (selected-frame))
       (let ((update (assq 'last-focus-update (frame-parameters)))) (or (null update) (cdr update)))))

(defun romacs-agent-limits--shown ()
  "Each bar's use as it shows now: where the motion under way has it,
else where it was drawn at rest."
  (let ((motion romacs-agent-limits--motion))
    (mapcar (pcase-lambda (`(,id . ,used))
              (let ((from (and motion (cdr (assoc id (plist-get motion :from))))))
                (cons id (if from
                             (romacs-agent-limits-eased from used (/ (- (float-time) (plist-get motion :start))
                                                                     romacs-agent-limits--duration))
                           used))))
            romacs-agent-limits--drawn)))

(defun romacs-agent-limits--retargeted (changes)
  "CHANGES (`romacs-agent-limits-changes' of the targets drawn), each
changed bar moving from where it shows now (`romacs-agent-limits--shown')."
  (when changes
    (let ((shown (romacs-agent-limits--shown)))
      (cons (mapcar (lambda (change) (cons (car change) (or (cdr (assoc (car change) shown)) (cdr change))))
                    (car changes))
            (cdr changes)))))

(defun romacs-agent-limits--move (rows)
  "Move what ROWS change of what was drawn, while the buffer shows and
motion is wanted; else draw it at rest.  What was drawn becomes ROWS'."
  (let ((changes (romacs-agent-limits--retargeted (romacs-agent-limits-changes romacs-agent-limits--drawn rows))))
    (setq romacs-agent-limits--drawn (romacs-agent-limits--uses rows))
    (cond ((and changes romacs-agent-limits-animate (romacs-animate-motion-p) (romacs-agent-limits--watched-p))
           (setq romacs-agent-limits--motion (list :start (float-time) :from (car changes) :accounts (cdr changes)))
           (romacs-animate-start 'romacs-agent-limits (current-buffer) 60 #'romacs-agent-limits--frame))
          ;; Nothing new: a motion under way goes on.
          ((and (not changes) romacs-agent-limits--motion))
          (t (romacs-animate-stop 'romacs-agent-limits)
             (setq romacs-agent-limits--motion nil)))))

;;; The buffer

(defconst romacs-agent-limits--name "*Limits*")

(defvar-local romacs-agent-limits--asking nil
  "Whether the accounts are being asked now (`romacs-agent-limits-refresh'):
the banner's thread waves until every answer is in.")

(defun romacs-agent-limits--line (row width)
  "ROW as a line WIDTH wide."
  (pcase (plist-get row :kind)
    ('harness (romacs-agent-limits--harness-line row width))
    ('account (romacs-agent-limits--account-line row width))
    ('window (romacs-agent-limits--window-line row (romacs-agent-limits--used-at row) width))))

(defvar romacs-agent-limits-mode-map)

(defun romacs-agent-limits--keys-text (width)
  "The view's keys within WIDTH."
  (romacs-truncate
   (romacs-key-hint (concat "\\<romacs-agent-limits-mode-map>\\[romacs-agent-limits-refresh] check now  "
                            "\\[romacs-agent-limits-open] sessions  \\[romacs-agent-limits-start] start a session  "
                            "\\[quit-window] quit")
                    'romacs-agent-dim)
   width))

(defun romacs-agent-limits--empty ()
  (romacs-key-hint "No agent account is enabled." 'romacs-agent-dim))

(defun romacs-agent-limits--redraw (&rest _)
  "Draw *Limits* anew, what changed moving there."
  (let ((rows (romacs-agent-limits-rows (float-time))))
    (romacs-agent-limits--move rows)
    (romacs-list-render (current-buffer) rows)))

(defvar romacs-agent-limits--soon nil "The timer drawing *Limits* after a batch of changes.")

(defun romacs-agent-limits--changed (&rest _)
  "Draw *Limits* again once this batch of changes is done, while it shows;
hidden, it is drawn as it shows again (`romacs-list-mode')."
  (when-let* ((buffer (get-buffer romacs-agent-limits--name))
              ((romacs-list-windows buffer))
              ((not romacs-agent-limits--soon)))
    (setq romacs-agent-limits--soon
          (run-at-time 0 nil (lambda ()
                               (setq romacs-agent-limits--soon nil)
                               (when (buffer-live-p buffer)
                                 (with-current-buffer buffer (romacs-agent-limits--redraw))))))))

(defun romacs-agent-limits--event (_session event)
  "Draw *Limits* again as EVENT changes what it says of an account: its
sessions, live or busy."
  (when (memq (plist-get event :type) '(session input done exit))
    (romacs-agent-limits--changed)))

(add-hook 'romacs-agent-limits-functions #'romacs-agent-limits--changed)
(add-hook 'romacs-agent-event-functions #'romacs-agent-limits--event)
(add-hook 'romacs-agent-glyph-alist-changed-hook #'romacs-agent-limits--changed)

(defconst romacs-agent-limits--banner-faces '(romacs-working-running romacs-working-waiting romacs-agent-done)
  "The banner's colours, as the board's.")

(defun romacs-agent-limits--live-p (_rows)
  "Whether the banner's thread moves: while the accounts are asked."
  romacs-agent-limits--asking)

(defun romacs-agent-limits--account-at ()
  "The account of the row at point, or a `user-error'."
  (or (plist-get (romacs-list-row) :account) (user-error "No account on this line")))

(defun romacs-agent-limits-refresh ()
  "Ask every account its usage now (`romacs-agent-refresh'), the banner's
thread moving until every answer is in."
  (interactive nil romacs-agent-limits-mode)
  (let ((buffer (current-buffer)))
    (setq romacs-agent-limits--asking t)
    (romacs-agent-limits--redraw)
    (romacs-agent-refresh (lambda (results)
                            (when (buffer-live-p buffer)
                              (with-current-buffer buffer
                                (setq romacs-agent-limits--asking nil)
                                (romacs-agent-limits--redraw)))
                            (message "%s" (mapconcat #'romacs-agent--refresh-line results "\n"))))))

(defun romacs-agent-limits--sessions-of (name)
  "The sessions this editor has of instance NAME, live ones first."
  (let ((sessions (cl-remove-if-not (lambda (s) (equal (romacs-agent-provider s) name)) (romacs-agent-sessions))))
    (append (cl-remove-if-not (lambda (s) (process-live-p (romacs-agent-connection s))) sessions)
            (cl-remove-if (lambda (s) (process-live-p (romacs-agent-connection s))) sessions))))

(defun romacs-agent-limits-open ()
  "Open a session of the account at point: its only one, else one read."
  (interactive nil romacs-agent-limits-mode)
  (let* ((name (plist-get (romacs-agent-limits--account-at) :name))
         (sessions (or (romacs-agent-limits--sessions-of name)
                       (user-error (substitute-command-keys
                                    (format "No session on %s: \\<romacs-agent-limits-mode-map>\\[romacs-agent-limits-start] starts one" name)))))
         (titles (mapcar (lambda (s) (cons (format "%s  %s" (romacs-agent-title s) (romacs-agent-state s)) s)) sessions)))
    (romacs-agent-show (if (cdr sessions)
                           (cdr (assoc (completing-read (format "Session on %s: " name) titles nil t) titles))
                         (car sessions)))))

(defun romacs-agent-limits-start (directory)
  "Start a session on the account at point, in DIRECTORY: its sign-in
renewed by its harness as it starts, a paused account's limits can be
asked again."
  (interactive (list (read-directory-name (format "Start a session on %s in: " (plist-get (romacs-agent-limits--account-at) :name))
                                          (romacs-agent--project-default)))
               romacs-agent-limits-mode)
  (romacs-agent-show (romacs-agent-start directory nil nil (plist-get (romacs-agent-limits--account-at) :name))))

(defvar-keymap romacs-agent-limits-mode-map
  :doc "Keys of *Limits*."
  :parent romacs-list-mode-map
  "g" #'romacs-agent-limits-refresh
  "RET" #'romacs-agent-limits-open
  "s" #'romacs-agent-limits-start)

(define-derived-mode romacs-agent-limits-mode romacs-list-mode "Limits"
  "Each agent account's usage limits, by harness.
\\{romacs-agent-limits-mode-map}"
  :interactive nil
  (setq-local cursor-type nil
              romacs-list-redraw-function #'romacs-agent-limits--redraw
              romacs-list-line-function #'romacs-agent-limits--line
              romacs-list-group-kind 'harness
              romacs-list-rule-face 'romacs-agent-rule
              romacs-list-empty-function #'romacs-agent-limits--empty
              romacs-list-hint-function #'romacs-agent-limits--keys-text
              romacs-list-banner 'thread
              romacs-list-banner-faces romacs-agent-limits--banner-faces
              romacs-list-live-function #'romacs-agent-limits--live-p)
  (add-hook 'kill-buffer-hook (lambda () (romacs-animate-stop 'romacs-agent-limits)) nil t))

;;;###autoload
(defun romacs-agent-limits ()
  "Show each agent account's usage limits, by harness, in *Limits*."
  (interactive)
  (let ((buffer (or (get-buffer romacs-agent-limits--name)
                    (with-current-buffer (get-buffer-create romacs-agent-limits--name)
                      (romacs-agent-limits-mode)
                      (current-buffer)))))
    (pop-to-buffer buffer)
    (with-current-buffer buffer (romacs-agent-limits--redraw))))

(provide 'romacs-agent-limits-view)
;;; romacs-agent-limits-view.el ends here
