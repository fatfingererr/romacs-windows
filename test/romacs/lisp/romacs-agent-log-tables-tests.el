;;; romacs-agent-log-tables-tests.el --- A chat reply's tables as grids -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-log))

(defmacro romacs-agent-log-tables-tests--with (width &rest body)
  "BODY in a chat whose windows leave WIDTH columns (a variable `width'
BODY may set), its events drawn by `draw', a reply by `reply'."
  (declare (indent 1))
  `(let ((width ,width)
         (actual-width (symbol-function 'romacs-agent-log-tables--window-width))
         (session (romacs-agent--make :id "T" :harness 'claude :state 'running
                                      :tools (make-hash-table :test #'equal)
                                      :streamed (make-hash-table :test #'equal))))
     (with-temp-buffer
       (romacs-agent-log-mode)
       (setq romacs-agent-log--session session
             romacs-agent-log--end (point-min-marker)
             romacs-agent-log--input (point-min-marker))
       (set-marker-insertion-type romacs-agent-log--end t)
       (cl-letf (((symbol-function 'romacs-agent-log-tables--window-width) (lambda () (or width (funcall actual-width)))))
         (save-window-excursion
           (when width (set-window-buffer (selected-window) (current-buffer)))
           (cl-flet* ((draw (&rest event) (romacs-agent-log-draw session event))
                    (reply (text) (draw :type 'delta :text text) (draw :type 'message-end))
                    (transcript () (buffer-substring-no-properties (point-min) romacs-agent-log--end)))
             (ignore #'reply #'transcript)
             ,@body))))))

(defconst romacs-agent-log-tables-tests--table
  "| Name | Cost |\n|---|---|\n| `ls` | **low** |\n")

(ert-deftest romacs-agent-log-tables-a-reply-draws-its-table-as-a-grid ()
  (romacs-agent-log-tables-tests--with 70
    (reply (concat "Here it is:\n\n" romacs-agent-log-tables-tests--table "\nThat's all."))
    (let ((text (transcript)))
      (should-not (string-match-p "|---|" text))
      (should-not (string-match-p "[*`]" text))
      (should (string-match-p "^\\+-" text))
      (should (string-match-p "That's all\\." text)))
    ;; The grid keeps its cells' Markdown faces, its source on RET's side.
    (goto-char (point-min))
    (search-forward "ls")
    (should (memq 'romacs-markdown-code (ensure-list (get-text-property (1- (point)) 'face))))
    (search-forward "low")
    (should (memq 'romacs-markdown-strong (ensure-list (get-text-property (1- (point)) 'face))))
    (should (equal (car (get-text-property (1- (point)) 'romacs-agent-log-table))
                   romacs-agent-log-tables-tests--table))))

(ert-deftest romacs-agent-log-tables-a-table-is-drawn-while-the-reply-streams ()
  (romacs-agent-log-tables-tests--with 70
    (draw :type 'delta :text (concat "Here it is:\n\n" romacs-agent-log-tables-tests--table "\nMore"))
    (romacs-agent-log-faces--batch (current-buffer))
    (let ((text (transcript)))
      (should-not (string-match-p "|---|" text))
      (should (string-match-p "^\\+-" text)))
    (draw :type 'delta :text " to come.")
    (draw :type 'message-end)
    (should (equal (car (get-text-property (text-property-not-all (point-min) romacs-agent-log--end 'romacs-agent-log-table nil)
                                           'romacs-agent-log-table))
                   romacs-agent-log-tables-tests--table))
    (should (string-match-p "More to come\\." (transcript)))))

(ert-deftest romacs-agent-log-tables-a-row-streamed-in-pieces-joins-the-grid ()
  (romacs-agent-log-tables-tests--with 70
    (draw :type 'delta :text (concat "Here it is:\n\n" romacs-agent-log-tables-tests--table "|"))
    (romacs-agent-log-faces--batch (current-buffer))
    (should-not (string-match-p "^\\+-" (transcript)))
    (draw :type 'delta :text " more | rows |\n\nAfter.")
    (romacs-agent-log-faces--batch (current-buffer))
    (draw :type 'message-end)
    (should (string-match-p "| more +| rows +|\n\\+-+\\+-+\\+\n\nAfter\\." (transcript)))
    (let ((at (text-property-not-all (point-min) romacs-agent-log--end 'romacs-agent-log-table nil)))
      (should (equal (car (get-text-property at 'romacs-agent-log-table))
                     (concat romacs-agent-log-tables-tests--table "| more | rows |\n")))
      (should-not (text-property-not-all (next-single-property-change at 'romacs-agent-log-table)
                                         romacs-agent-log--end 'romacs-agent-log-table nil)))))

(ert-deftest romacs-agent-log-tables-a-table-refits-as-the-window-resizes ()
  (romacs-agent-log-tables-tests--with 70
    (let ((table "| A | B |\n|---|---|\n| one | a rather long cell of text that has to wrap somewhere |\n"))
      (reply table)
      (reply (concat "Again:\n\n" table))
      (let ((wide (transcript)))
        (setq width 30)
        (romacs-agent-log-tables-refit)
        (let ((narrow (transcript)))
          (should-not (equal narrow wide))
          ;; Every line of both grids within the narrower width.
          (dolist (line (split-string narrow "\n"))
            (when (string-match-p "\\`[+|]" line) (should (<= (string-width line) 28)))))
        (setq width 70)
        (romacs-agent-log-tables-refit)
        (should (equal (transcript) wide))))))

(ert-deftest romacs-agent-log-tables-a-table-drawn-hidden-fits-the-window-showing-it ()
  (romacs-agent-log-tables-tests--with nil
    (ignore #'transcript)
    (reply (concat "| Name | Cost |\n|---|---|\n| " (make-string 120 ?a) " | low |\n"))
    (let ((drawn (lambda ()
                   (let ((start (text-property-not-all (point-min) (point-max) 'romacs-agent-log-table nil)))
                     (cdr (nth 1 (get-text-property start 'romacs-agent-log-table)))))))
      (should (= (funcall drawn) 78))
      (save-window-excursion
        (delete-other-windows)
        (let ((window (split-window-right)))
          (set-window-buffer window (current-buffer))
          (romacs--run-window-change-functions)
          (should (= (funcall drawn) (- (window-body-width window) 2))))))))

(ert-deftest romacs-agent-log-tables-refits-when-the-narrower-window-switches-away ()
  (romacs-agent-log-tables-tests--with nil
    (save-window-excursion
      (let ((chat (current-buffer))
            (other (get-buffer-create " *table refit control*")))
        (unwind-protect
            (progn
              (delete-other-windows)
              (switch-to-buffer chat)
              (let* ((wide (selected-window))
                     (narrow (split-window-right (- (window-total-width) 25)))
                     (width (- (window-body-width wide) 2))
                     (source (concat "| A | B |\n|---|---|\n| one | " (make-string 90 ?b) " |\n"))
                     (grid (lambda (columns)
                             (substring-no-properties (romacs-agent-log-tables--grid source columns)))))
                (reply source)
                (romacs--run-window-change-functions)
                (should (string-search (funcall grid (- (window-body-width narrow) 2)) (transcript)))
                (set-window-buffer narrow other)
                (romacs--run-window-change-functions)
                (should (string-search (funcall grid width) (transcript)))))
          (kill-buffer other))))))

(ert-deftest romacs-agent-log-tables-a-table-keeps-its-reply-s-marks ()
  ;; A reply that opens with its table: its entry still starts there, on
  ;; its first character alone, so n and p find it; it stays sealed.
  (romacs-agent-log-tables-tests--with 70
    (reply romacs-agent-log-tables-tests--table)
    (let ((start (text-property-any (point-min) romacs-agent-log--end 'romacs-agent-log-entry 'text)))
      (should start)
      (should (get-text-property start 'romacs-agent-log-table))
      (should-not (get-text-property (+ start 5) 'romacs-agent-log-entry))
      (should (get-text-property (+ start 5) 'read-only)))))

(ert-deftest romacs-agent-log-tables-no-table-no-change ()
  (romacs-agent-log-tables-tests--with 70
    (reply "Plain words | with a pipe, but no table.")
    (should (string-match-p "with a pipe" (transcript)))
    (should-not (text-property-not-all (point-min) romacs-agent-log--end 'romacs-agent-log-table nil))))

(ert-deftest romacs-agent-log-tables-resize-preserves-selection-and-copy ()
  (romacs-agent-log-tables-tests--with nil
    (save-window-excursion
      (let ((chat (current-buffer)))
        (delete-other-windows)
        (switch-to-buffer chat))
      (romacs-agent-log--separator t)
      (let ((table "| Old | New |\n|---|---|\n| selected | a long description of the changes made in this revision |"))
        (reply table)
        (romacs--run-window-change-functions)
        (goto-char (point-min))
        (search-forward "selected")
        (set-mark (- (point) 8))
        (let ((wide (transcript)))
          (split-window-right)
          (romacs--run-window-change-functions)
          (should-not (equal (transcript) wide))
          (should (equal (filter-buffer-substring (mark) (point)) "selected"))
          (romacs-agent-log-copy)
          (should (equal (current-kill 0) table)))))))

(ert-deftest romacs-agent-log-tables-refit-preserves-narrowed-rolled-back-table ()
  (romacs-agent-log-tables-tests--with 70
    (reply romacs-agent-log-tables-tests--table)
    (let ((wide (transcript)))
      (with-silent-modifications (romacs-agent-log-turns--dim (point-min) romacs-agent-log--end))
      (save-restriction
        (narrow-to-region (+ (point-min) 6) (- romacs-agent-log--end 5))
        (setq width 25)
        (romacs-agent-log-tables-refit))
      (setq width 70)
      (romacs-agent-log-tables-refit)
      (should (equal (transcript) wide))
      (should (memq 'romacs-agent-log-note (ensure-list (get-text-property (point-min) 'face)))))))

(defmacro romacs-agent-log-tables-tests--fit (name source &optional panel)
  `(ert-deftest ,name ()
     (let* ((source ,source)
            (natural (string-width (car (split-string (romacs-markdown-table-grid source 300) "\n")))))
       (should (>= natural 20))
       (romacs-agent-log-tables-tests--with (+ natural 2)
         (when ,panel
           (setq width 22))
         (reply source)
         (when ,panel
           (let ((squeezed (transcript)))
             (setq width (+ natural 2))
             (romacs-agent-log-tables-refit)
             (should-not (equal (transcript) squeezed))))
         (let ((text (transcript))
               (tick (buffer-chars-modified-tick))
               (grid (symbol-function 'romacs-agent-log-tables--grid))
               (draws 0))
           (cl-letf (((symbol-function 'romacs-agent-log-tables--grid)
                      (lambda (&rest args) (cl-incf draws) (apply grid args))))
             (cl-incf width 9)
             (romacs-agent-log-tables-refit)
             (cl-decf width 9)
             (romacs-agent-log-tables-refit))
           (should (equal (transcript) text))
           (should (= (buffer-chars-modified-tick) tick))
           (should (zerop draws)))))))

(romacs-agent-log-tables-tests--fit romacs-agent-log-tables-keeps-fitting-wide-columns
  "| Item | Detail |\n|---|---|\n| Report | This description has room on a wide page |\n")

(romacs-agent-log-tables-tests--fit romacs-agent-log-tables-keeps-fitting-narrow-columns
  "| A | B | C | D |\n|---|---|---|---|\n| a | b | c | d |\n")

(romacs-agent-log-tables-tests--fit romacs-agent-log-tables-keeps-fitting-one-column
  "| Path |\n|---|\n| name-with-a-long-suffix |\n")

(romacs-agent-log-tables-tests--fit romacs-agent-log-tables-keeps-fitting-wide-characters
  "| 都市 | 駅 |\n|---|---|\n| 東京都千代田区 | 岩本町 |\n")

(romacs-agent-log-tables-tests--fit romacs-agent-log-tables-keeps-fitting-hidden-markup
  "| Command | Result |\n|---|---|\n| `ls -l` | **Everything is already checked** |\n")

(romacs-agent-log-tables-tests--fit romacs-agent-log-tables-keeps-fitting-former-panels
  "| A | B | C | D | E | F |\n|---|---|---|---|---|---|\n| a | b | c | d | e | f |\n" t)

(ert-deftest romacs-agent-log-tables-earlier-page-leaves-older-grid-below ()
  (romacs-agent-log-tables-tests--with 25
    (ignore #'transcript)
    (let* ((body "| Name | Note |\n|---|---|\n| tail | This entire cell needs the wider grid |")
           (early "| Name | Note |\n|---|---|\n| page | This entire cell needs the wider grid |"))
      (reply body)
      (let* ((start (text-property-not-all (point-min) romacs-agent-log--end 'romacs-agent-log-table nil))
             (end (next-single-property-change start 'romacs-agent-log-table nil romacs-agent-log--end))
             (old (buffer-substring-no-properties start end)))
        (setq width 70)
        (romacs-agent-log--draw-above session nil (lambda () (reply early)))
        (let* ((first (text-property-not-all (point-min) romacs-agent-log--end 'romacs-agent-log-table nil))
               (between (next-single-property-change first 'romacs-agent-log-table nil romacs-agent-log--end))
               (last (text-property-not-all between romacs-agent-log--end 'romacs-agent-log-table nil))
               (stop (next-single-property-change last 'romacs-agent-log-table nil romacs-agent-log--end)))
          (should (equal (car (get-text-property first 'romacs-agent-log-table)) early))
          (should (equal (substring-no-properties (romacs-agent-log-tables--grid early 68))
                         (buffer-substring-no-properties first between)))
          (should (equal (car (get-text-property last 'romacs-agent-log-table)) body))
          (should (equal (buffer-substring-no-properties last stop) old)))))))

(defun romacs-agent-log-tables-tests--grid-near (label)
  "Return the grid around LABEL as (START . TEXT)."
  (save-excursion
    (goto-char (point-min))
    (search-forward label)
    (let* ((start (previous-single-property-change (point) 'romacs-agent-log-table nil (point-min)))
           (end (next-single-property-change (point) 'romacs-agent-log-table nil romacs-agent-log--end)))
      (cons start (buffer-substring-no-properties start end)))))

(ert-deftest romacs-agent-log-tables-visible-windows-before-idle ()
  (romacs-agent-log-tables-tests--with nil
    (ignore #'transcript)
    (save-window-excursion
      (let ((chat (current-buffer))
            (table (lambda (label)
                     (format "| Name | Note |\n|---|---|\n| %s | %s |"
                             label (make-string 120 ?a)))))
        (delete-other-windows)
        (switch-to-buffer chat)
        (dolist (label '("top-grid" "idle-grid" "late-grid" "away-grid" "bottom-grid"))
          (reply (concat (mapconcat #'identity (make-list 300 "A line of reply.") "\n")
                         "\n\n" (funcall table label))))
        (romacs--run-window-change-functions)
        (let* ((away (cdr (romacs-agent-log-tables-tests--grid-near "away-grid")))
               (idle (cdr (romacs-agent-log-tables-tests--grid-near "idle-grid")))
               (left (selected-window))
               (right (split-window-right)))
          (dolist (pair (list (cons left "top-grid") (cons right "bottom-grid")))
            (let ((start (car (romacs-agent-log-tables-tests--grid-near (cdr pair)))))
              (set-window-point (car pair) start)
              (set-window-start (car pair) start)))
          (romacs--pre-redisplay (list left right))
          (romacs--run-window-change-functions)
          (let ((width (romacs-agent-log-tables--width)))
            (dolist (label '("top-grid" "bottom-grid"))
              (should (equal (cdr (romacs-agent-log-tables-tests--grid-near label))
                             (substring-no-properties
                              (romacs-agent-log-tables--grid (funcall table label) width))))))
          (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "away-grid")) away))
          ;; A frame can skip pre-redisplay. A jump's next hook must repair it.
          (let ((start (car (romacs-agent-log-tables-tests--grid-near "away-grid"))))
            (set-window-start left start)
            (set-window-point left start)
            (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "away-grid")) away))
            (romacs--pre-redisplay (list left))
            (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "away-grid"))
                           (substring-no-properties
                            (romacs-agent-log-tables--grid (funcall table "away-grid")
                                                           (romacs-agent-log-tables--width))))))
          ;; Redisplay may choose a start outside the span scanned by the hook.
          (let* ((late (romacs-agent-log-tables-tests--grid-near "late-grid"))
                 (start (car late)))
            (romacs--pre-redisplay (list left))
            (set-window-start left start)
            (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "late-grid"))
                           (cdr late)))
            (romacs--pre-redisplay (list left))
            (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "late-grid"))
                           (substring-no-properties
                            (romacs-agent-log-tables--grid (funcall table "late-grid")
                                                           (romacs-agent-log-tables--width))))))
          (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "idle-grid")) idle))
          (while romacs-agent-log-tables--next (romacs-agent-log-tables-tests--idle))
          (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "idle-grid"))
                         (substring-no-properties
                          (romacs-agent-log-tables--grid (funcall table "idle-grid")
                                                         (romacs-agent-log-tables--width)))))
          (should-not (memq #'romacs-agent-log-tables--before-redisplay pre-redisplay-functions)))))))

(ert-deftest romacs-agent-log-tables-unchanged-window-size-does-not-walk-again ()
  (romacs-agent-log-tables-tests--with 25
    (ignore #'transcript)
    (reply "| Name | Note |\n|---|---|\n| tail | This entire cell needs the wider grid |\n")
    (let ((find (symbol-function 'text-property-not-all))
          (visits 0))
      (cl-letf (((symbol-function 'text-property-not-all)
                 (lambda (start end prop value &optional object)
                   (when (and (eq prop 'romacs-agent-log-table) (null object)) (cl-incf visits))
                   (funcall find start end prop value object))))
        (setq width 70)
        (romacs-agent-log-tables-refit)
        (should (> visits 0))
        (setq visits 0)
        (romacs-agent-log-tables-refit)
        (should (zerop visits))))))

(defun romacs-agent-log-tables-tests--idle ()
  (cancel-timer romacs-agent-log-tables--timer)
  (romacs-agent-log-tables--slice (current-buffer)))

(ert-deftest romacs-agent-log-tables-idle-yields-and-cancels ()
  (romacs-agent-log-tables-tests--with 80
    (ignore #'transcript)
    (reply (concat (mapconcat #'identity (make-list 300 "A line of reply.") "\n")
                   "\n\n| Detail |\n|---|\n| " (make-string 90 ?a) " |"))
    (set-window-start (selected-window) (point-min))
    (goto-char (point-min))
    (setq width 38)
    (romacs-agent-log-tables-refit)
    (let ((position (marker-position romacs-agent-log-tables--next)))
      (cl-letf (((symbol-function 'input-pending-p) (lambda (&rest _) t)))
        (romacs-agent-log-tables-tests--idle))
      (should (= (marker-position romacs-agent-log-tables--next) position)))
    (let ((first romacs-agent-log-tables--timer))
      (setq width 46)
      (romacs-agent-log-tables-refit)
      (should-not (memq first timer-idle-list))
      (should-not (eq first romacs-agent-log-tables--timer)))
    (set-window-buffer (selected-window) (get-buffer-create " *table idle control*"))
    (romacs-agent-log-tables-tests--idle)
    (should-not romacs-agent-log-tables--next)
    (should-not (memq #'romacs-agent-log-tables--before-redisplay pre-redisplay-functions))))

(ert-deftest romacs-agent-log-tables-idle-finishes-a-fitting-chat ()
  (romacs-agent-log-tables-tests--with 70
    (let ((grid (symbol-function 'romacs-agent-log-tables--grid)) (draws 0))
      (reply romacs-agent-log-tables-tests--table)
      (let ((text (transcript)))
        (cl-letf (((symbol-function 'romacs-agent-log-tables--grid)
                   (lambda (&rest args) (cl-incf draws) (apply grid args))))
          (setq width 80)
          (romacs-agent-log-tables-refit)
          (while romacs-agent-log-tables--next (romacs-agent-log-tables-tests--idle)))
        (should (equal text (transcript)))
        (should (zerop draws))
        (should-not (memq #'romacs-agent-log-tables--before-redisplay pre-redisplay-functions))))))

(ert-deftest romacs-agent-log-tables-kill-clears-a-pending-timer ()
  (let ((chat (generate-new-buffer " *table refit pending*")) timer)
    (unwind-protect
        (with-current-buffer chat
          (romacs-agent-log-mode)
          (romacs-agent-log-tables--schedule)
          (setq timer romacs-agent-log-tables--timer)
          (should (memq timer timer-idle-list)))
      (kill-buffer chat))
    (should-not (memq timer timer-idle-list))))

(defun romacs-agent-log-tables-tests--at (s)
  (save-excursion (goto-char (point-min)) (search-forward s) (match-beginning 0)))

(ert-deftest romacs-agent-log-tables-refit-moves-two-window-starts-with-their-text ()
  (romacs-agent-log-tables-tests--with 80
    (ignore #'transcript)
    (let ((long (make-string 100 ?a))
          (left (selected-window))
          (right (split-window-right)))
      (reply (format "| Name | Detail |\n|---|---|\n| first-grid | %s |\n\nAnchor below the first grid" long))
      (reply (format "| Name | Detail |\n|---|---|\n| second-grid | %s |" long))
      (let ((left-start (romacs-agent-log-tables-tests--at "Anchor below"))
            (right-start (car (romacs-agent-log-tables-tests--grid-near "second-grid"))))
        (set-window-start left left-start)
        (goto-char (+ left-start 7))
        (set-mark (+ left-start 12))
        (set-window-start right right-start)
        (set-window-point right (romacs-agent-log-tables-tests--at "second-grid"))
        (setq width 38)
        (romacs-agent-log-tables-refit)
        (let ((anchor (romacs-agent-log-tables-tests--at "Anchor below")))
          (should (/= anchor left-start))
          (should (= (window-start left) anchor))
          (should (= (point) (+ anchor 7)))
          (should (= (mark) (+ anchor 12))))
        (should (/= (window-start right) right-start))
        (should (= (window-start right) (car (romacs-agent-log-tables-tests--grid-near "second-grid"))))
        (should (= (window-point right) (romacs-agent-log-tables-tests--at "second-grid")))))))

(ert-deftest romacs-agent-log-tables-refit-keeps-stream-draft-and-undo ()
  (romacs-agent-log-tables-tests--with 80
    (romacs-agent-log--separator t)
    (reply (format "| Name | Detail |\n|---|---|\n| first-grid | %s |" (make-string 100 ?a)))
    (draw :type 'delta :text "live part")
    (let ((stream (romacs-agent-log--reply-stream))
          (before (transcript)))
      (should stream)
      (romacs-agent-log-composer)
      (buffer-enable-undo)
      (insert "draft")
      (undo-boundary)
      (insert " tail")
      (undo-boundary)
      (should (equal (buffer-substring-no-properties romacs-agent-log--input (point-max)) "draft tail"))
      (setq width 38)
      (romacs-agent-log-tables-refit)
      (should (eq stream (romacs-agent-log--reply-stream)))
      (should-not (equal (transcript) before))
      (should (equal (buffer-substring-no-properties romacs-agent-log--input (point-max)) "draft tail"))
      (draw :type 'delta :text " plus more")
      (should (string-match-p "live part plus more" (transcript)))
      (let ((last-command 'self-insert-command) (this-command 'undo) (pending-undo-list nil))
        (call-interactively #'undo))
      (should (equal (buffer-substring-no-properties romacs-agent-log--input (point-max)) "draft")))))

(ert-deftest romacs-agent-log-tables-hidden-draws-use-the-last-width ()
  (dolist (page '(nil t))
    (dolist (drained '(nil t))
      (romacs-agent-log-tables-tests--with nil
        (ignore #'transcript)
        (let ((chat (current-buffer))
              (body-width 110)
              (source (format "| Name | Detail |\n|---|---|\n| hidden-grid | %s |"
                              (make-string 180 ?a))))
          (with-temp-buffer
            (let ((control (current-buffer)))
              (with-current-buffer chat
                (cl-letf (((symbol-function 'window-body-width)
                           (lambda (&rest _) body-width)))
                  (set-window-buffer (selected-window) chat)
                  (romacs-agent-log-tables-refit)
                  (when drained
                    (while romacs-agent-log-tables--next
                      (romacs-agent-log-tables-tests--idle)))
                  (set-window-buffer (selected-window) control)
                  (unless drained
                    (romacs-agent-log-tables-tests--idle)
                    (should-not romacs-agent-log-tables--target))
                  (if page
                      (romacs-agent-log--draw-above session nil (lambda () (reply source)))
                    (reply source))
                  (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "hidden-grid"))
                                 (substring-no-properties
                                  (romacs-agent-log-tables--grid source (if drained 108 78)))))
                  (set-window-buffer (selected-window) chat)
                  (dolist (width '(110 95))
                    (setq body-width width)
                    (let ((start (car (romacs-agent-log-tables-tests--grid-near "hidden-grid"))))
                      (set-window-start (selected-window) start)
                      (goto-char start))
                    (romacs-agent-log-tables-refit)
                    (should (equal (cdr (romacs-agent-log-tables-tests--grid-near "hidden-grid"))
                                   (substring-no-properties
                                    (romacs-agent-log-tables--grid source (- width 2)))))))))))))))

(defun romacs-agent-log-tables-tests--source (label &optional rows)
  (concat "| Name | Detail |\n|---|---|\n"
          (mapconcat (lambda (i) (format "| %s-%03d | %s |" label i (make-string 170 (+ ?a (% i 21)))))
                     (number-sequence 1 (or rows 1)) "\n")))
(defun romacs-agent-log-tables-tests--state (label)
  (let* ((pos (romacs-agent-log-tables-tests--at label))
         (prop (get-text-property pos 'romacs-agent-log-table)))
    (cdr (nth 1 prop))))
(defun romacs-agent-log-tables-tests--drain ()
  (let ((left 40))
    (while (and romacs-agent-log-tables--next (> left 0))
      (setq left (1- left))
      (timer-event-handler romacs-agent-log-tables--timer))
    (should-not romacs-agent-log-tables--next)))
(ert-deftest romacs-agent-log-tables-tests--mode-change ()
  (romacs-agent-log-tables-tests--with 110
    (ignore #'transcript)
    (reply (romacs-agent-log-tables-tests--source "mode-grid"))
    (setq width 47)
    (romacs-agent-log-tables-refit)
    (let ((timer romacs-agent-log-tables--timer)
          (cursor romacs-agent-log-tables--next))
      (fundamental-mode)
      (message "mode=%S queue=%S cursor=%S hook=%S" major-mode
               (and (memq timer timer-idle-list) t) (marker-position cursor)
               (memq #'romacs-agent-log-tables--before-redisplay pre-redisplay-functions))
      (unwind-protect
          (progn
            (should-not (memq timer timer-idle-list))
            (should-not (marker-position cursor)))
        (cancel-timer timer)))))
(ert-deftest romacs-agent-log-tables-tests--quit-window-change ()
  (romacs-agent-log-tables-tests--with nil
    (ignore #'transcript)
    (let ((win (selected-window)) (quit-flag nil)
          (injected nil))
      (set-frame-size (selected-frame) 110 32)
      (set-window-buffer win (current-buffer))
      (reply (romacs-agent-log-tables-tests--source "quit-grid"))
      (romacs--run-window-change-functions)
      (romacs-agent-log-tables-tests--drain)
      (goto-char (point-min))
      (set-window-start win (point-min))
      (set-window-margins win 9 9)
      (let ((caught
             (condition-case nil
                 (cl-letf (((symbol-function 'romacs-agent-log-tables--grid)
                            (lambda (&rest _)
                              (setq injected t)
                              (signal 'quit nil))))
                   (romacs--run-window-change-functions)
                   nil)
               (quit t))))
        (setq quit-flag nil)
        (run-hook-with-args 'window-size-change-functions win)
        (should injected)
        (message "quit=%S state=%S target=%S next=%S" caught (romacs-agent-log-tables-tests--state "quit-grid")
                 romacs-agent-log-tables--target romacs-agent-log-tables--next)
        (should (= (romacs-agent-log-tables-tests--state "quit-grid") (romacs-agent-log-tables--width)))))))
(ert-deftest romacs-agent-log-tables-tests--quit-during-table-replacement ()
  (romacs-agent-log-tables-tests--with nil
    (ignore #'transcript)
    (let* ((quit-flag nil)
           (win (selected-window))
           (chat (current-buffer))
           (set-props (symbol-function 'set-text-properties))
           (source (concat "| Name | Detail |\n|---|---|\n| quit-copy | "
                           (make-string 140 ?a) " |"))
           interrupted)
      (set-window-buffer win chat)
      (romacs-agent-log--separator t)
      (reply source)
      (romacs--run-window-change-functions)
      (let ((before (filter-buffer-substring (point-min) romacs-agent-log--end)))
        (should (equal before (concat source "\n")))
        (set-window-margins win 9 9)
        (condition-case nil
            (cl-letf (((symbol-function 'set-text-properties)
                       (lambda (beg end props &optional object)
                         (if (and (eq (current-buffer) chat) (null object)
                                  (plist-get props 'romacs-agent-log-table) (not interrupted))
                             (progn (setq interrupted t quit-flag t)
                                    (unless inhibit-quit (signal 'quit nil))
                                    (funcall set-props beg end props object))
                           (funcall set-props beg end props object)))))
              (romacs--run-window-change-functions))
          (quit nil))
        (setq quit-flag nil)
        (should interrupted)
        (set-window-margins win 7 7)
        (romacs--run-window-change-functions)
        (let ((limit 20))
          (while (and (> limit 0) (bound-and-true-p romacs-agent-log-tables--next))
            (setq limit (1- limit))
            (timer-event-handler romacs-agent-log-tables--timer))
          (should-not (bound-and-true-p romacs-agent-log-tables--next)))
        (let* ((after (filter-buffer-substring (point-min) romacs-agent-log--end))
               (copies (count-matches "quit-copy" (point-min) romacs-agent-log--end)))
          (message "before chars=%S after=%S transcript copies=%S" (length before) (length after) copies)
          (should (= copies 1))
          (should (equal after before)))))))
(defun romacs-agent-log-tables-tests--nested-chat (buffer session)
  (with-current-buffer buffer
    (romacs-agent-log-mode)
    (setq romacs-agent-log--session session
          romacs-agent-log--end (point-min-marker)
          romacs-agent-log--input (point-min-marker))
    (set-marker-insertion-type romacs-agent-log--end t)))
(defun romacs-agent-log-tables-tests--nested-reply (session word)
  (romacs-agent-log-draw session
                         (list :type 'delta :text
                               (format "| Name | Detail |\n|---|---|\n| %s | %s |" word (make-string 140 ?a))))
  (romacs-agent-log-draw session '(:type message-end)))
(ert-deftest romacs-agent-log-tables-tests--nested-page-with-live-reply-in-another-chat ()
  (romacs-agent-log-tables-tests--with nil
    (ignore #'transcript #'reply)
    (let* ((outer (current-buffer))
           (inner (generate-new-buffer " *review inner chat*"))
           (other-session (romacs-agent--make :id "Other" :harness 'claude :state 'running
                                             :tools (make-hash-table :test #'equal)
                                             :streamed (make-hash-table :test #'equal)))
           (left (selected-window))
           (right (split-window-right 52))
           (entered nil)
           (romacs-agent-log-mode-hook
            (list (lambda ()
                    (when (and (not entered) (not (memq (current-buffer) (list outer inner))))
                      (setq entered t)
                      (with-current-buffer inner
                        (romacs-agent-log--draw-above
                         other-session nil (lambda () (romacs-agent-log-tables-tests--nested-reply other-session "inner-page")))
                        (romacs-agent-log-tables-tests--nested-reply other-session "incoming")))))))
      (unwind-protect
          (progn
            (romacs-agent-log-tables-tests--nested-chat inner other-session)
            (set-window-buffer left outer)
            (set-window-buffer right inner)
            (romacs--run-window-change-functions)
            (dolist (chat (list outer inner))
              (with-current-buffer chat
                (while romacs-agent-log-tables--next
                  (timer-event-handler romacs-agent-log-tables--timer))))
            (romacs-agent-log--draw-above session nil (lambda () (romacs-agent-log-tables-tests--nested-reply session "outer-page")))
            (with-current-buffer inner
              (let* ((inner-width (romacs-agent-log-tables--width))
                     (page (car (romacs-agent-log-tables-tests--grid-near "inner-page")))
                     (get-width (lambda (pos) (cdr (nth 1 (get-text-property pos 'romacs-agent-log-table))))))
                (while romacs-agent-log-tables--next
                  (timer-event-handler romacs-agent-log-tables--timer))
                (message "inner=%S page=%S incoming=%S" inner-width
                         (funcall get-width page)
                         (funcall get-width (car (romacs-agent-log-tables-tests--grid-near "incoming"))))
                (should (= (funcall get-width (car (romacs-agent-log-tables-tests--grid-near "incoming"))) inner-width)))))
        (kill-buffer inner)))))

(provide 'romacs-agent-log-tables-tests)
;;; romacs-agent-log-tables-tests.el ends here
