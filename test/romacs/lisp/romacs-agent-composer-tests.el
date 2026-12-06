;;; romacs-agent-composer-tests.el --- Floating glass composer for agent chats -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-agy)
  (require 'romacs-agent-log)
  (require 'romacs-agent-log-queue)
  (require 'romacs-agent-composer))

(defmacro romacs-agent-composer-tests--in-composer (&rest body)
  "Run BODY in a buffer with the composer's keys, as its header is built."
  (declare (indent 0) (debug t))
  `(with-temp-buffer
     (use-local-map romacs-agent-composer-mode-map)
     ,@body))

(ert-deftest romacs-agent-composer-pure-geometry-and-header ()
  ;; Geometry uses 16px symmetric margins (32px total) and clamps to [min, max] + 1 header row.
  ;; It says whether the whole draft fits in max-lines rows.
  (should (equal (romacs-agent-composer--geometry 800 10 10 "" 1 10) '(74 2 . t)))
  (should (equal (romacs-agent-composer--geometry 800 10 10 "a\nb\nc\nd" 1 10) '(74 5 . t)))
  (should (equal (romacs-agent-composer--geometry 800 10 10 (make-string 300 ?x) 1 10) '(74 6 . t)))
  (should (equal (romacs-agent-composer--geometry 800 10 10 (mapconcat #'number-to-string (number-sequence 1 10) "\n") 1 10)
                 '(74 11 . t)))
  (should (equal (romacs-agent-composer--geometry 800 10 10 (mapconcat #'number-to-string (number-sequence 1 20) "\n") 1 10)
                 '(74 11)))
  ;; Draft pill is nil when blank, descriptive with Romacs mark when non-blank.
  (should-not (romacs-agent-composer--draft-pill ""))
  (should-not (romacs-agent-composer--draft-pill "   \n  "))
  (let ((pill (romacs-agent-composer--draft-pill "hello world")))
    (should (string-match-p "draft (11 chars)" pill))
    (should (string-match-p (regexp-quote (romacs-agent-composer--mark 'romacs-agent-composer-pill-mark)) pill)))
  ;; Header shows clean Romacs R mark alone when idle/default, mode/status when relevant, no crescent or "compose".
  (let ((s-plan (romacs-agent--make :id "c1" :harness 'agy :state 'idle :options '(:mode "plan")))
        (s-ask (romacs-agent--make :id "c2" :harness 'agy :state 'idle :options '(:mode "default")))
        (s-run (romacs-agent--make :id "c3" :harness 'agy :state 'running :options '(:mode "default"))))
    (should (eq (romacs-agent-composer--rim-face s-plan nil nil) 'romacs-agent-mode-plan))
    (should (eq (romacs-agent-composer--rim-face s-ask nil nil) 'romacs-layer-glow))
    (should (eq (romacs-agent-composer--rim-face s-run t nil) 'romacs-layer-glow))
    (should (eq (romacs-agent-composer--rim-face s-plan nil t) 'romacs-agent-glyph-mutate))
    (let ((h-plan (romacs-agent-composer-tests--in-composer (romacs-agent-composer--header s-plan 90 nil nil nil)))
          (h-ask (romacs-agent-composer--header s-ask 90 nil nil nil))
          (h-steer (romacs-agent-composer--header s-run 90 t nil nil))
          (h-edit (romacs-agent-composer--header s-plan 90 nil t nil))
          (h-send (romacs-agent-composer--header s-plan 90 nil nil t)))
      (should (<= (string-width h-plan) 89))
      (should-not (string-match-p "[✦◜◠◝◞◡◟]" h-plan))
      (should (string-match-p "plan" h-plan))
      (should-not (string-match-p "compose" h-plan))
      (should-not (string-match-p "compose" h-ask))
      (should (string-match-p "ESC hide" h-plan))
      (should (string-match-p "steer" h-steer))
      (should-not (string-match-p "ask" h-steer))
      (should (string-match-p "editing queued" h-edit))
      (should (string-match-p "sending" h-send)))))

;; Rows as the display wraps them at words (`row_break',
;; crates/romacs-layout/src/wrap.rs), where counting characters undercounts.
(ert-deftest romacs-agent-composer-counts-word-wrapped-rows ()
  ;; A word that does not fit whole moves to the next row: one word a row.
  (should (= (romacs-agent-composer--wrapped-lines "aaaaa bbbbb ccccc ddddd eeeee" 10) 5))
  ;; A word wider than a row breaks at the glyph that does not fit.
  (should (= (romacs-agent-composer--wrapped-lines (make-string 25 ?x) 10) 3))
  ;; A line as wide as the row is one row: its cursor shows in the
  ;; column the window keeps for the continuation glyph.
  (should (= (romacs-agent-composer--wrapped-lines (make-string 10 ?x) 10) 1))
  (should (= (romacs-agent-composer--wrapped-lines "aaaaa bbbbb ccccc ddddd eeeee" 10 3) 3))
  ;; Seven 40-column words at 100 columns: two a row, four rows, 286 characters.
  (with-temp-buffer
    (insert (mapconcat (lambda (_) (make-string 40 ?w)) (number-sequence 1 7) " "))
    (should (= (romacs-agent-composer--buffer-lines (current-buffer) 100 10) 4)))
  ;; A tab stops at the line's columns, not its row's: after 71 columns
  ;; and an `a' it goes to column 80, and 63 `b's no longer fit the row.
  (let ((tab-width 8))
    (should (= (romacs-agent-composer--wrapped-lines
                (concat (make-string 72 ?a) "\t" (make-string 63 ?b)) 71)
               3)))
  ;; A tab width that is no positive integer stops tabs every 8 columns.
  (let ((tab-width 0))
    (should (= (romacs-agent-composer--wrapped-lines "a\tb" 10) 1))
    (should (= (romacs-agent-composer--wrapped-lines "aaaaaa\tb" 8) 2)))
  ;; Wide characters take two columns: four to a 9-column row.
  (should (= (string-width "漢") 2))
  (should (= (romacs-agent-composer--wrapped-lines (make-string 13 ?漢) 9) 4)))

(ert-deftest romacs-agent-composer-counts-display-strings-as-shown ()
  ;; Where overlays overlap, each position shows the one that wins there:
  ;; "0123" shows X, then "45" the long one, then "6789".
  (with-temp-buffer
    (insert "0123456789")
    (overlay-put (make-overlay 1 5) 'display "X")
    (overlay-put (make-overlay 3 7) 'display (make-string 30 ?y))
    (should (= (romacs-agent-composer--buffer-lines (current-buffer) 10 10) 4))
    (should (equal (car (romacs-agent-composer--display-line (point-min)))
                   (concat "X" (make-string 30 ?y) "6789"))))
  ;; The higher-priority overlay shows.
  (with-temp-buffer
    (insert "0123456789")
    (overlay-put (make-overlay 1 5) 'display "s")
    (let ((long (make-overlay 1 5)))
      (overlay-put long 'display (make-string 30 ?y))
      (overlay-put long 'priority 10))
    (should (= (romacs-agent-composer--buffer-lines (current-buffer) 10 10) 4))
    (should (equal (car (romacs-agent-composer--display-line (point-min)))
                   (concat (make-string 30 ?y) "456789"))))
  ;; An overlay over a newline joins its lines and shows once.
  (with-temp-buffer
    (insert "ab\ncd\nef")
    (overlay-put (make-overlay 2 5) 'display "Z")
    (should (= (romacs-agent-composer--buffer-lines (current-buffer) 10 10) 2))
    (should (equal (romacs-agent-composer--display-line (point-min)) '("aZd" . 6))))
  ;; So does one starting at the newline itself.
  (with-temp-buffer
    (insert "ab\ncd")
    (overlay-put (make-overlay 3 4) 'display "")
    (should (= (romacs-agent-composer--buffer-lines (current-buffer) 10 10) 1))
    (should (equal (romacs-agent-composer--display-line (point-min)) '("abcd" . 6)))))

(ert-deftest romacs-agent-composer-numbers-no-lines ()
  ;; Global line numbers would take the columns the draft's wrapping counts on.
  (let ((was global-display-line-numbers-mode))
    (unwind-protect
        (progn
          (global-display-line-numbers-mode 1)
          (with-temp-buffer
            (romacs-agent-composer-mode)
            (should-not display-line-numbers)))
      (unless was (global-display-line-numbers-mode -1)))))

(ert-deftest romacs-agent-composer-fit-shows-a-fitting-draft-from-its-top ()
  (let* ((chat (generate-new-buffer " *test-fc-top*"))
         (comp (generate-new-buffer " *test-fc-top-comp*"))
         (chat-win (selected-window))
         (comp-win (split-window chat-win))
         (frame-root-window (symbol-function 'frame-root-window)))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer--window-for) (lambda (&rest _) chat-win))
                  ((symbol-function 'romacs-agent-composer--busy-p) #'ignore)
                  ((symbol-function 'romacs-agent-composer-refresh-header) #'ignore)
                  ((symbol-function 'romacs-layer--frame) (lambda (_) 'comp-frame))
                  ((symbol-function 'romacs-layer-show) #'ignore)
                  ((symbol-function 'modify-frame-parameters) #'ignore)
                  ((symbol-function 'frame-visible-p) (lambda (_) t))
                  ((symbol-function 'frame-root-window)
                   (lambda (&optional f) (if (eq f 'comp-frame) comp-win (funcall frame-root-window f)))))
          (set-window-buffer chat-win chat)
          (set-window-buffer comp-win comp)
          (with-current-buffer comp
            (setq-local romacs-agent-composer--chat chat)
            (insert "one\ntwo\nthree"))
          ;; A start scrolled forward while the frame was short comes back.
          (set-window-start comp-win 5)
          (romacs-agent-composer-fit comp)
          (should (= (window-start comp-win) 1))
          ;; So it does when the geometry is unchanged, with any scroll.
          (let ((shown 0))
            (cl-letf (((symbol-function 'romacs-layer-show) (lambda (&rest _) (cl-incf shown))))
              (set-window-start comp-win 5)
              (set-window-hscroll comp-win 3)
              (set-window-vscroll comp-win 2 t)
              (should (= (window-hscroll comp-win) 3))
              (should (> (window-vscroll comp-win t) 0))
              (romacs-agent-composer-fit comp)
              (should (= shown 0))
              (should (= (window-start comp-win) 1))
              (should (= (window-hscroll comp-win) 0))
              (should (= (window-vscroll comp-win t) 0))))
          ;; A draft longer than the composer keeps its scrolled view.
          (with-current-buffer comp
            (dotimes (i 20) (insert (format "\nline %d" i))))
          (set-window-start comp-win 5)
          (romacs-agent-composer-fit comp)
          (should (= (window-start comp-win) 5))
          ;; Deleting back to a fitting draft brings its top back.
          (with-current-buffer comp
            (delete-region (point-min) (point-max))
            (insert "one\ntwo"))
          (set-window-start comp-win 5)
          (romacs-agent-composer-fit comp)
          (should (= (window-start comp-win) 1)))
      (when (window-live-p comp-win) (delete-window comp-win))
      (kill-buffer chat)
      (kill-buffer comp))))

(ert-deftest romacs-agent-composer-header-shows-the-chats-chip ()
  ;; What the chat runs on, after the mark and before its state: the chip
  ;; its header made, its click and help with it.
  (let* ((session (romacs-agent--make :id "c4" :harness 'agy :state 'running :options '(:mode "default")))
         (chip (propertize "✦ gemini-4-neon · high" 'help-echo "full"))
         (header (romacs-agent-composer--header session 90 t nil nil nil nil chip)))
    (should (string-match-p "  ✦ gemini-4-neon · high  .*steer" header))
    (should (< (string-search "gemini" header) (string-search "steer" header)))
    (should (equal (get-text-property (string-search "gemini" header) 'help-echo header) "full"))
    ;; Its glyph quiet, not in the bright title; the chat's own chip untouched.
    (should (eq (get-text-property (string-search "✦" header) 'face header) 'shadow))
    (should-not (get-text-property 0 'face chip))
    (should (<= (string-width header) 89))))

(ert-deftest romacs-agent-composer-inline-mode-keeps-self-insert ()
  (let ((chat (generate-new-buffer " *test-inline-chat*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () nil)))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (should-not romacs-agent-log--floating)
            ;; At the inline composer, typing resolves straight to `self-insert-command'.
            (should (eq (key-binding "a") 'self-insert-command))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-undo-restores-text-and-draft-id ()
  (let* ((session (romacs-agent--make :id "fc-undo" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-undo*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (let ((comp (romacs-agent-composer-buffer chat)))
              (with-current-buffer comp
                (should (listp buffer-undo-list))
                (undo-boundary)
                (insert "retry me")
                (undo-boundary))
              (setq romacs-agent-log--draft-id "draft-42")
              (with-current-buffer comp
                (delete-region (point-min) (point-max))
                (undo-boundary))
              (should-not romacs-agent-log--draft-id)
              (should (equal (romacs-agent-log--draft) ""))
              ;; Undoing in the composer restores both the text and the chat's draft id.
              (with-current-buffer comp
                (let ((last-command nil))
                  (undo)))
              (should (equal (romacs-agent-log--draft) "retry me"))
              (should (equal romacs-agent-log--draft-id "draft-42")))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-attach-reads-chat-owner-state ()
  (let* ((session (romacs-agent--make :id "fc-att" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-att*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore)
                  ((symbol-function 'romacs-attach-clipboard-image-type) (lambda () "image/png")))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (let ((comp (romacs-agent-composer-buffer chat))
                  (pasted nil))
              ;; Remote chat: commands-p is nil, so C-y in composer must yank text, not paste local image.
              (cl-letf (((symbol-function 'romacs-agent-log--commands-p) (lambda () nil))
                        ((symbol-function 'romacs-agent-log-attach-paste) (lambda (&rest _) (setq pasted t))))
                (with-current-buffer comp
                  (let ((kill-ring '("plain yank")))
                    (romacs-agent-log-attach-yank))
                  (should-not pasted)
                  (should (equal (buffer-string) "plain yank"))))
              ;; Sending chat: async clipboard paste callback must not insert into locked draft.
              (setq romacs-agent-log--sending "draft-9")
              (with-current-buffer comp
                (let ((marker (copy-marker (point-max))))
                  (setq romacs-agent-log-attach--paste marker)
                  (romacs-agent-log-attach--pasted comp marker "/tmp/shot.png" t)
                  (should (equal (buffer-string) "plain yank")))))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-lifecycle-history-queue-and-desktop ()
  (let* ((session (romacs-agent--make :id "fc-1" :harness 'agy :provider "agy" :state 'idle
                                      :caught-up t :options '(:mode "auto")))
         (shown nil)
         (pill-shown nil)
         (hidden 0)
         (submitted nil)
         (romacs-agent-composer--open nil)
         (chat (generate-new-buffer " *test-fc-chat*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-visible-p)
                   (lambda (c) (and shown (eq (buffer-local-value 'romacs-agent-log--composer c) shown))))
                  ((symbol-function 'romacs-agent-composer-open)
                   (lambda (c &optional _w ch)
                     (let ((comp (romacs-agent-composer-buffer c)))
                       (setq shown comp pill-shown nil)
                       (cl-pushnew comp romacs-agent-composer--open)
                       (when ch
                         (with-current-buffer comp
                           (goto-char (point-max))
                           (insert (if (characterp ch) (char-to-string ch) ch))))
                       comp)))
                  ((symbol-function 'romacs-agent-composer-hide)
                   (lambda (c &optional _rf)
                     (let ((comp (buffer-local-value 'romacs-agent-log--composer c)))
                       (setq shown nil
                             romacs-agent-composer--open (delq comp romacs-agent-composer--open))
                       (cl-incf hidden)
                       (romacs-agent-composer-sync-pill c))))
                  ((symbol-function 'romacs-agent-composer-sync-pill)
                   (lambda (c &optional _w)
                     (let* ((comp (buffer-local-value 'romacs-agent-log--composer c))
                            (txt (and (buffer-live-p comp)
                                      (with-current-buffer comp (buffer-string)))))
                       (setq pill-shown (and (not shown) (romacs-agent-composer--draft-pill txt))))))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore)
                  ((symbol-function 'romacs-agent-log--act)
                   (lambda (fn &rest args)
                     (when (eq fn #'romacs-agent-log-source-submit)
                       (let ((intent (car args)) (cb (cadr args)))
                         (push intent submitted)
                         (funcall cb (list :status 'accepted :draft-id (plist-get intent :draft-id))))))))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker)
                  romacs-agent-log--prompts '("older prompt"))
            (set-marker-insertion-type romacs-agent-log--end t)
            (romacs-agent-log--separator t)
            ;; No inline composer prompt glyph in floating mode.
            (should-not (string-match-p "❯ " (buffer-substring-no-properties (point-min) (point-max))))
            ;; Typing opens the floating composer and inserts there; placeholder hides.
            (let ((last-command-event ?h))
              (romacs-agent-log-type 1))
            (should (buffer-live-p romacs-agent-log--composer))
            (with-current-buffer romacs-agent-log--composer
              (should-not (overlay-get romacs-agent-composer--placeholder 'after-string))
              (insert "ello"))
            (should (equal (romacs-agent-log--draft) "hello"))
            ;; Dismissing hides the floater and surfaces the bottom floating draft pill.
            (with-current-buffer romacs-agent-log--composer
              (romacs-agent-composer-dismiss))
            (should (= hidden 1))
            (should (and pill-shown (string-match-p "draft (5 chars)" pill-shown)))
            ;; Desktop save captures the floating composer's draft.
            (should (equal (plist-get (romacs-agent-log--desktop-save nil) :draft) "hello"))
            ;; Sending from the composer submits, clears draft, hides floater & pill, restores placeholder.
            (romacs-agent-composer-open chat)
            (with-current-buffer romacs-agent-log--composer
              (romacs-agent-composer-send)
              (should (overlay-get romacs-agent-composer--placeholder 'after-string)))
            (should (= (length submitted) 1))
            (should (equal (plist-get (car submitted) :text) "hello"))
            (should (equal (romacs-agent-log--draft) ""))
            (should-not pill-shown)
            ;; Accepted, it is in the transcript at once, before its record.
            (should (string-match-p "hello" (buffer-substring-no-properties (point-min) romacs-agent-log--end)))
            ;; M-p history recall opens the floater with the recalled
            ;; prompt: the one just sent, then the older.
            (romacs-agent-log-history-previous)
            (should shown)
            (should (equal (romacs-agent-log--draft) "hello"))
            (romacs-agent-log-history-previous)
            (should (equal (romacs-agent-log--draft) "older prompt"))
            ;; Yanking on the transcript opens the floater and appends there.
            (with-current-buffer romacs-agent-log--composer (erase-buffer))
            (let ((kill-ring '("pasted text")))
              (romacs-agent-log-yank-to-composer))
            (should (equal (romacs-agent-log--draft) "pasted text"))
            ;; Killing chat cleans up its companion composer buffer.
            (let ((comp romacs-agent-log--composer))
              (kill-buffer chat)
              (should-not (buffer-live-p comp)))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-read-only-focus-and-follow-lifecycle ()
  ;; Pure focus-return policy: async hides never steal focus unless composer was selected.
  (should-not (romacs-agent-composer--should-return-focus-p nil 'other-frame 'comp-frame))
  (should (romacs-agent-composer--should-return-focus-p nil 'comp-frame 'comp-frame))
  (should (romacs-agent-composer--should-return-focus-p t 'other-frame 'comp-frame))
  ;; Floating chat buffer is read-only so stray C-j / S-RET never insert into chat.
  (let* ((session (romacs-agent--make :id "fc-ro" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-ro*"))
         (romacs-agent-composer--open nil)
         (romacs-agent-composer--pills nil)
         (romacs-agent-composer--drafts nil))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (should buffer-read-only)
            (should-error (newline) :type 'buffer-read-only)
            ;; Buffer line counter counts exact visual lines and caps cleanly at max-lines.
            (let ((comp (romacs-agent-composer-buffer chat)))
              (with-current-buffer comp
                (insert "line 1\nline 2"))
              (should (= (romacs-agent-composer--buffer-lines comp 80 10) 2))
              (with-current-buffer comp
                (dotimes (_ 30) (insert "\nline")))
              (should (= (romacs-agent-composer--buffer-lines comp 40 10) 10))
              ;; Follow re-syncs saved drafts when chat returns to a window and cleans hooks when gone.
              (let ((synced 0))
                (push chat romacs-agent-composer--drafts)
                (romacs-agent-composer--hooks t)
                (should (memq #'romacs-agent-composer--follow (default-value 'window-configuration-change-hook)))
                (cl-letf (((symbol-function 'get-buffer-window) (lambda (b &optional _) (and (eq b chat) 'fake-win)))
                          ((symbol-function 'romacs-agent-composer-sync-pill)
                           (lambda (c &optional _w) (when (eq c chat) (cl-incf synced)))))
                  (romacs-agent-composer--follow)
                  (should (= synced 1)))
                (kill-buffer chat)
                (should-not (memq chat romacs-agent-composer--drafts))
                (should-not (memq #'romacs-agent-composer--follow (default-value 'window-configuration-change-hook)))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (romacs-agent-composer--hooks nil))))

(ert-deftest romacs-agent-composer-anchors-to-the-split-in-use ()
  ;; A chat shown in two splits anchors its floater to the selected one, not
  ;; the first; from the composer, to the split it is anchored to.
  (let ((chat (generate-new-buffer " *test-fc-split*"))
        (config (current-window-configuration)))
    (unwind-protect
        (progn
          (delete-other-windows)
          (set-window-buffer (selected-window) chat)
          (let* ((first (selected-window))
                 (second (split-window-right)))
            (should (eq (get-buffer-window chat t) first))
            (select-window second)
            (should (eq (romacs-agent-composer--window-for chat) second))
            (should (eq (romacs-agent-composer--window-for chat first) first))
            (let ((comp (with-current-buffer chat
                          (setq-local romacs-agent-log--composer (generate-new-buffer " *test-fc-split-comp*")))))
              (unwind-protect
                  (progn
                    (with-current-buffer comp (setq-local romacs-agent-composer--window second))
                    (let ((other (split-window-below)))
                      (set-window-buffer other "*scratch*")
                      (select-window other))
                    (should (eq (romacs-agent-composer--window-for chat) second)))
                (kill-buffer comp)))
            (set-window-buffer first "*scratch*")
            (set-window-buffer second "*scratch*")
            (should-not (romacs-agent-composer--window-for chat))))
      (set-window-configuration config)
      (kill-buffer chat))))

(ert-deftest romacs-agent-composer-pill-stays-on-its-split ()
  ;; A draft pill moved to split B of a chat shown in A and B stays on B when
  ;; an unrelated window is selected, though the hidden composer was on A.
  (let ((chat (generate-new-buffer " *test-fc-pill-split*"))
        (config (current-window-configuration))
        (romacs-agent-composer--open nil)
        (romacs-agent-composer--pills nil)
        (romacs-agent-composer--drafts nil)
        (romacs-agent-composer--fx-chats nil)
        (shown nil))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-visible-p) #'ignore)
                  ((symbol-function 'romacs-agent-composer--pill-show)
                   (lambda (c win _label &optional _rim)
                     (let ((pill (romacs-agent-composer--pill-buffer c)))
                       (with-current-buffer pill (setq romacs-agent-composer--window win))
                       (cl-pushnew pill romacs-agent-composer--pills)
                       (push win shown))))
                  ((symbol-function 'romacs-agent-composer--pill-hide)
                   (lambda (_c) (push 'hidden shown))))
          (delete-other-windows)
          (set-window-buffer (selected-window) chat)
          (with-current-buffer chat (setq-local romacs-agent-log--floating t))
          (let* ((a (selected-window))
                 (b (split-window-right))
                 (comp (romacs-agent-composer-buffer chat)))
            (with-current-buffer comp
              (insert "a draft")
              (setq romacs-agent-composer--window a))
            (select-window b)
            (romacs-agent-composer-sync-pill chat)
            (should (equal shown (list b)))
            (let ((other (split-window-below)))
              (set-window-buffer other "*scratch*")
              (select-window other))
            (setq shown nil)
            (romacs-agent-composer--follow)
            (should shown)
            (should (cl-every (lambda (w) (eq w b)) shown))))
      (romacs-agent-composer--hooks nil)
      (set-window-configuration config)
      (kill-buffer chat))))

(ert-deftest romacs-agent-composer-slash-recognition-and-fx-pills ()
  ;; Exact matching on strings (with optional args and leading space); non-commands ignored.
  (let ((m-compact (romacs-agent-composer-slash-match "/compact keep api notes"))
        (m-clear (romacs-agent-composer-slash-match "  /clear")))
    (should (equal (car m-compact) "compact"))
    (should (equal (list (nth 1 m-compact) (nth 2 m-compact)) '(0 8)))
    (should (equal (car m-clear) "clear"))
    (should (equal (list (nth 1 m-clear) (nth 2 m-clear)) '(2 8)))
    (should-not (romacs-agent-composer-slash-match "/compacting"))
    (should-not (romacs-agent-composer-slash-match "/unknown"))
    (should-not (romacs-agent-composer-slash-match "hello /compact"))
    ;; Rim, header, hints, and draft pill adapt to /compact and /clear.
    (let ((s (romacs-agent--make :id "sl-1" :harness 'agy :state 'idle :options '(:mode "default"))))
      (should (eq (romacs-agent-composer--rim-face s nil nil m-compact) 'romacs-agent-mode-plan))
      (should (eq (romacs-agent-composer--rim-face s nil nil m-clear) 'romacs-working-waiting))
      (let ((h-compact (romacs-agent-composer-tests--in-composer
                        (romacs-agent-composer--header s 96 nil nil nil m-compact)))
            (h-clear (romacs-agent-composer-tests--in-composer
                      (romacs-agent-composer--header s 96 nil nil nil m-clear))))
        (should (string-match-p "/compact" h-compact))
        (should (string-match-p "compress context" h-compact))
        (should (string-match-p "RET compact" h-compact))
        (should (string-match-p "queue" h-compact))
        (should (string-match-p "/clear" h-clear))
        (should (string-match-p "new conversation" h-clear))
        (should (string-match-p "RET clear" h-clear))
        (should-not (string-match-p "queue" h-clear)))
      (should (string-match-p "/compact" (romacs-agent-composer--draft-pill 8 m-compact)))
      (should (string-match-p "/clear" (romacs-agent-composer--draft-pill 6 m-clear)))))
  ;; FX pill rendering across active, done (with context % drop), failed, and deferred phases.
  (let* ((fx-run (list :name "compact" :phase 'active :start 10.0 :before-pct 74))
         (fx-ok (list :name "compact" :phase 'done :start 10.0 :before-pct 74 :after-pct 18))
         (fx-fail (list :name "compact" :phase 'failed :start 10.0))
         (fx-clr (list :name "clear" :phase 'active :start 10.0 :deferred t))
         (fx-clr-ok (list :name "clear" :phase 'done :start 10.0)))
    (should (eq (romacs-agent-composer--fx-rim fx-run) 'romacs-agent-mode-plan))
    (should (eq (romacs-agent-composer--fx-rim fx-ok) 'romacs-agent-glyph-ok))
    (should (eq (romacs-agent-composer--fx-rim fx-fail) 'romacs-agent-glyph-fail))
    (should (eq (romacs-agent-composer--fx-rim fx-clr) 'romacs-working-waiting))
    (should (string-match-p "compacting context\\.\\.\\.  74%" (romacs-agent-composer--fx-pill fx-run)))
    (should (string-match-p "context compacted · 74% → 18%" (romacs-agent-composer--fx-pill fx-ok)))
    (should (string-match-p "compaction failed" (romacs-agent-composer--fx-pill fx-fail)))
    (should (string-match-p "clears after this turn\\.\\.\\." (romacs-agent-composer--fx-pill fx-clr)))
    (should (string-match-p "fresh conversation" (romacs-agent-composer--fx-pill fx-clr-ok)))))

(ert-deftest romacs-agent-composer-slash-overlay-and-event-lifecycle ()
  (let* ((session (romacs-agent--make :id "sl-lc" :harness 'agy :provider "agy" :state 'idle
                                      :caught-up t :context-used 74000 :context-window 100000))
         (romacs-agent-composer--open nil)
         (romacs-agent-composer--pills nil)
         (romacs-agent-composer--drafts nil)
         (romacs-agent-composer--fx-chats nil)
         (chat (generate-new-buffer " *test-sl-chat*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore)
                  ((symbol-function 'romacs-agent-composer-sync-pill) #'ignore)
                  ((symbol-function 'romacs-agent-composer-refresh-header) #'ignore))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            ;; Typing /compact in the composer creates a styled overlay; breaking it removes it.
            (let ((comp (romacs-agent-composer-buffer chat)))
              (with-current-buffer comp
                (insert "/compact focus on tests")
                (should (overlayp romacs-agent-composer--slash-overlay))
                (should (eq (overlay-get romacs-agent-composer--slash-overlay 'face)
                            'romacs-agent-composer-slash-compact))
                (should (= (overlay-start romacs-agent-composer--slash-overlay) 1))
                (should (= (overlay-end romacs-agent-composer--slash-overlay) 9))
                ;; Plain draft text stays clean of font properties.
                (should (equal (romacs-agent-log--draft-raw) "/compact focus on tests"))
                (erase-buffer)
                (should-not romacs-agent-composer--slash-overlay)))
            ;; /compact lifecycle: start captures before-pct, divider reports compacting, done settles with after-pct.
            (romacs-agent-composer-slash-start chat "compact")
            (should (equal (romacs-agent-composer-slash-doing chat) '(working . "compacting context...")))
            (should (= (plist-get romacs-agent-composer--fx :before-pct) 74))
            (setf (romacs-agent-context-used session) 18000)
            (romacs-agent-composer-observe-event chat session '(:type done))
            (should (eq (plist-get romacs-agent-composer--fx :phase) 'done))
            (should (= (plist-get romacs-agent-composer--fx :after-pct) 18))
            (should-not (romacs-agent-composer-slash-doing chat))
            ;; Deferred /clear transitions on done, then settles on renewed.
            (romacs-agent-composer-slash-start chat "clear" :deferred t)
            (should-not (romacs-agent-composer-slash-doing chat))
            (romacs-agent-composer-observe-event chat session '(:type done))
            (should-not (plist-get romacs-agent-composer--fx :deferred))
            (should (equal (romacs-agent-composer-slash-doing chat) '(working . "clearing conversation...")))
            (romacs-agent-composer-observe-event chat session '(:type renewed :why "clear"))
            (should (eq (plist-get romacs-agent-composer--fx :phase) 'done))
            ;; Killing chat cleans up settle timer and tracking list cleanly.
            (let ((timer romacs-agent-composer--fx-settle-timer))
              (should (timerp timer))
              (should (memq timer timer-list))
              (kill-buffer chat)
              (should-not (memq chat romacs-agent-composer--fx-chats))
              (should-not (memq timer timer-list)))))
      (when (buffer-live-p chat)
        (romacs-agent-composer-slash-clear chat)
        (kill-buffer chat))
      (romacs-agent-composer--hooks nil))))

(ert-deftest romacs-agent-composer-accounts-for-attach-tray-and-link-display ()
  (let* ((session (romacs-agent--make :id "fc-att-lines" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-att-lines*"))
         (romacs-agent-composer--open nil))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (let ((comp (romacs-agent-composer-buffer chat))
                  (fit-calls 0))
              (with-current-buffer comp
                ;; Long markdown link shortened by a display overlay counts its displayed width.
                (insert "Check [image](/a/very/long/path/that/would/otherwise/wrap/twice/across/the/line/shot.png) ok")
                (let ((ov (make-overlay 7 90 nil t nil)))
                  (overlay-put ov 'display "▣ shot.png")
                  (should (= (romacs-agent-composer--buffer-lines comp 60 10) 1))
                  (delete-overlay ov))
                ;; An image thumbnail chip adds 3 visual rows (2-em + margin); a file chip adds 1.
                (cl-letf (((symbol-function 'romacs-attach-tray-string)
                           (lambda () "  shot.png 1400×900 · 61 kB\n")))
                  (let ((romacs-attach-items (list (list :id "1" :pixels '(1400 . 900) :name "shot.png"))))
                    (should (= (romacs-agent-composer--attach-lines comp 80) 3)))
                  (let ((romacs-attach-items (list (list :id "2" :name "notes.txt"))))
                    (should (= (romacs-agent-composer--attach-lines comp 80) 1))))
                ;; Redisplaying the attachment tray refits an open floating composer.
                (push comp romacs-agent-composer--open)
                (cl-letf (((symbol-function 'romacs-agent-composer-fit)
                           (lambda (b &rest _) (when (eq b comp) (cl-incf fit-calls)))))
                  (let ((romacs-agent-log-attach--reading t))
                    (romacs-agent-log-attach--redisplay)))
                (should (= fit-calls 1))))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-draft-replaced-hook-and-child-frame-display ()
  (let* ((session (romacs-agent--make :id "fc-hooks" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-hooks*"))
         (romacs-agent-composer--open nil))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (let ((comp (romacs-agent-composer-buffer chat))
                  (chat-fires 0)
                  (comp-fires 0))
              (add-hook 'romacs-agent-log-draft-replaced-hook (lambda () (cl-incf chat-fires)) nil t)
              (with-current-buffer comp
                (add-hook 'romacs-agent-log-draft-replaced-hook (lambda () (cl-incf comp-fires)) nil t))
              (romacs-agent-log--edit-draft (lambda () (erase-buffer) (insert "draft")) :replaced t)
              (should (= chat-fires 1))
              (should (= comp-fires 1)))
            ;; Displaying from a focused child frame switches back to root frame & owner window.
            (let* ((events nil)
                   (romacs-agent-composer--window 'owner-win)
                   (romacs-agent-display-function (lambda (buf) (push (list 'display buf) events))))
              (cl-letf (((symbol-function 'frame-parent) (lambda (&optional _) 'root-frame))
                        ((symbol-function 'romacs-layer--root-frame) (lambda () 'root-frame))
                        ((symbol-function 'select-frame-set-input-focus)
                         (lambda (frame) (push (list 'focus frame) events)))
                        ((symbol-function 'window-live-p) (lambda (w) (eq w 'owner-win)))
                        ((symbol-function 'select-window)
                         (lambda (w &optional _) (push (list 'win w) events))))
                (romacs-agent-display chat))
              (should (equal (nreverse events)
                             (list (list 'focus 'root-frame)
                                   (list 'win 'owner-win)
                                   (list 'display chat)))))
            ;; `romacs-agent-log-show' from the chat's focused composer restores root frame
            ;; and re-opens the floating composer anchored to the shown chat window.
            (let* ((comp (romacs-agent-composer-buffer chat))
                   (events nil)
                   (orig-window-buffer (symbol-function 'window-buffer))
                   (romacs-agent-composer--window 'owner-win)
                   (romacs-agent-display-function (lambda (buf) (push (list 'display buf) events))))
              (cl-letf (((symbol-function 'frame-parent) (lambda (&optional _) 'root-frame))
                        ((symbol-function 'romacs-layer--root-frame) (lambda () 'root-frame))
                        ((symbol-function 'select-frame-set-input-focus)
                         (lambda (frame) (push (list 'focus frame) events)))
                        ((symbol-function 'window-live-p) (lambda (w) (eq w 'owner-win)))
                        ((symbol-function 'select-window)
                         (lambda (w &optional _) (push (list 'win w) events)))
                        ((symbol-function 'selected-window) (lambda () 'child-win))
                        ((symbol-function 'window-buffer)
                         (lambda (&optional w)
                           (cond ((eq (or w 'child-win) 'child-win) comp)
                                 ((windowp w) (funcall orig-window-buffer w)))))
                        ((symbol-function 'romacs-agent-composer-visible-p) (lambda (_) t))
                        ((symbol-function 'romacs-agent-log-chat) (lambda (&rest _) chat))
                        ((symbol-function 'romacs-agent-log--show-end) #'ignore)
                        ((symbol-function 'romacs-agent-log-source-seen) #'ignore)
                        ((symbol-function 'get-buffer-window) (lambda (b &optional _) (when (eq b chat) 'shown-win)))
                        ((symbol-function 'romacs-agent-composer-open)
                         (lambda (buf win) (push (list 'reopen buf win) events))))
                (romacs-agent-log-show session))
              (should (equal (nreverse events)
                             (list (list 'focus 'root-frame)
                                   (list 'win 'owner-win)
                                   (list 'display chat)
                                   (list 'reopen chat 'shown-win)))))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(provide 'romacs-agent-composer-tests)
;;; romacs-agent-composer-tests.el ends here
