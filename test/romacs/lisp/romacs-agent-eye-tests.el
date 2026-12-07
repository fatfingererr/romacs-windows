;;; romacs-agent-eye-tests.el --- A reply reads as it renders -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-log)
  (require 'romacs-agent-claude)
  (require 'romacs-agent-ui))

(defun romacs-agent-eye-tests--shown (beg end)
  "BEG..END as the window shows it: invisible text left out."
  (let ((shown ""))
    (while (< beg end)
      (let ((next (next-single-property-change beg 'invisible nil end)))
        (unless (invisible-p beg) (setq shown (concat shown (buffer-substring-no-properties beg next))))
        (setq beg next)))
    shown))

(defun romacs-agent-eye-tests--face-p (face faces)
  "Whether FACE is one of FACES, a face property's value, or what one of
them inherits."
  (seq-some (lambda (f) (or (eq f face) (and (symbolp f) (facep f) (memq face (ensure-list (face-attribute f :inherit))))))
            (ensure-list faces)))

(ert-deftest romacs-agent-eye-a-reply-hides-its-inline-marks ()
  (let ((session (romacs-agent--make :id "E" :harness 'claude :state 'running
                                     :tools (make-hash-table :test #'equal)
                                     :streamed (make-hash-table :test #'equal))))
    (with-temp-buffer
      (romacs-agent-log-mode)
      (setq romacs-agent-log--session session
            romacs-agent-log--end (point-min-marker)
            romacs-agent-log--input (point-min-marker))
      (set-marker-insertion-type romacs-agent-log--end t)
      (romacs-agent-log-draw session '(:type delta :text "## Done\n\nSome **bold**, _em_ and `code`.\n\n```sh\nmake\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |"))
      (romacs-agent-log-draw session '(:type message-end))
      (let ((shown (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end)))
        ;; Inline marks and the heading's are gone; its words keep their faces.
        (should (string-search "Done\n" shown))
        (should-not (string-search "##" shown))
        (should (string-search "Some bold, em and code." shown))
        ;; A fence keeps its marks and a table has aligned cells.
        (should (string-search "```sh" shown))
        (should (string-match-p "^| 1 +| 2 +|$" shown)))
      ;; The text itself is whole: copied, it is the Markdown.
      (should (string-search "**bold**" (buffer-substring-no-properties (point-min) romacs-agent-log--end))))))

(ert-deftest romacs-agent-eye-a-mark-no-more-shows-again ()
  (with-temp-buffer
    (insert "a **b**")
    (romacs-markdown-fontify-region (point-min) (point-max))
    (romacs-markdown-hide-markup (point-min) (point-max))
    (should (eq (get-text-property 3 'invisible) 'romacs-markdown-markup))
    ;; Faced again as no mark (its delimiter now text): shown.
    (with-silent-modifications (remove-text-properties (point-min) (point-max) '(face nil)))
    (romacs-markdown-hide-markup (point-min) (point-max))
    (should-not (get-text-property 3 'invisible))
    ;; Another property's invisibility is not ours to take.
    (with-silent-modifications (put-text-property 1 2 'invisible 'fold))
    (romacs-markdown-hide-markup (point-min) (point-max))
    (should (eq (get-text-property 1 'invisible) 'fold))))

(ert-deftest romacs-agent-eye-the-user-stands-behind-a-bar ()
  ;; Each line of the user's message behind a bar in the colour that means
  ;; them; a message from elsewhere behind a thin one; the bar is never
  ;; part of what is copied.
  (let ((session (romacs-agent--make :id "E" :harness 'claude :state 'running
                                     :tools (make-hash-table :test #'equal)
                                     :streamed (make-hash-table :test #'equal))))
    (with-temp-buffer
      (romacs-agent-log-mode)
      (setq romacs-agent-log--session session
            romacs-agent-log--end (point-min-marker)
            romacs-agent-log--input (point-min-marker))
      (set-marker-insertion-type romacs-agent-log--end t)
      (romacs-agent-log-draw session '(:type input :text "first line\nsecond line" :request 1))
      (goto-char (point-min))
      (dolist (words '("first line" "second line"))
        (search-forward words)
        (let ((bol (line-beginning-position)))
          (should (eq (char-after bol) ?▌))
          (should (get-text-property bol 'romacs-agent-decor))
          (should (romacs-agent-eye-tests--face-p 'romacs-agent-log-you-bar (get-text-property bol 'face)))))
      (should (equal (string-trim (romacs-agent-log--undecorated (buffer-substring (point-min) romacs-agent-log--end)))
                     "❯ first line\nsecond line")))))

(ert-deftest romacs-agent-eye-a-message-from-elsewhere-previews-as-it-reads ()
  ;; Its first lines that say something, without their Markdown marks.
  (let ((session (romacs-agent--make :id "E" :harness 'claude :state 'running
                                     :tools (make-hash-table :test #'equal)
                                     :streamed (make-hash-table :test #'equal))))
    (with-temp-buffer
      (romacs-agent-log-mode)
      (setq romacs-agent-log--session session
            romacs-agent-log--end (point-min-marker)
            romacs-agent-log--input (point-min-marker))
      (set-marker-insertion-type romacs-agent-log--end t)
      (romacs-agent-log-draw session (list :type 'input
                                           :text (concat "<romacs-message id=\"m-1\" kind=\"child\" from=\"lane x\">\n"
                                                         "**Done:** the `fix` landed.\n\n- next\n</romacs-message>\n"
                                                         "Reply to this message with romacs_task_reply(messageId=\"m-1\", text=...).")))
      (let ((text (substring-no-properties (romacs-agent-log--undecorated (buffer-substring (point-min) romacs-agent-log--end)))))
        (should (string-search "← lane x · child\nDone: the fix landed.\n- next" text))
        ;; Its Markdown faces, dimmed over: bold reads bold.
        (goto-char (point-min))
        (search-forward "Done:")
        (let ((faces (ensure-list (get-text-property (match-beginning 0) 'face))))
          (should (memq 'romacs-markdown-strong faces))
          (should (memq 'romacs-agent-log-other faces)))
        (should-not (string-search "**" text))))))

(ert-deftest romacs-agent-eye-a-sender-is-cut-at-a-word ()
  (should (equal (romacs-agent-log-rounds--words "lane chat (claude3): agents ADE showcase: visible work" 30)
                 (concat "lane chat (claude3): agents" (truncate-string-ellipsis))))
  (should (equal (romacs-agent-log-rounds--words "short" 30) "short"))
  (should (equal (romacs-agent-log-rounds--words "alpha C++ more text" (+ 9 (string-width (truncate-string-ellipsis))))
                 (concat "alpha C++" (truncate-string-ellipsis))))
  ;; A word that ends at the cut is kept whole.
  (should (equal (romacs-agent-log-rounds--words "alpha beta more" (+ 10 (string-width (truncate-string-ellipsis))))
                 (concat "alpha beta" (truncate-string-ellipsis))))
  (should (equal (romacs-agent-log-rounds--words "lane board-buffer (agent board as a buffer, glanceable + pretty)" 56)
                 (concat "lane board-buffer (agent board as a buffer, glanceable" (truncate-string-ellipsis))))
  ;; One word longer than the room: cut inside it, as nothing else can.
  (should (<= (string-width (romacs-agent-log-rounds--words (make-string 50 ?x) 30)) 30)))

(defun romacs-agent-eye-tests--rendered (text)
  "TEXT, Markdown, as it shows with its marks hidden."
  (with-temp-buffer
    (insert text)
    (romacs-markdown-fontify-region (point-min) (point-max) nil t)
    (romacs-agent-eye-tests--shown (point-min) (point-max))))

(ert-deftest romacs-agent-eye-hidden-marks-keep-lines-and-nested-syntax ()
  ;; A heading's line break and a quote's `>' stay; link syntax carries its
  ;; own `romacs-markdown-link' invisibility rather than `romacs-markdown-markup'.
  (should (equal (romacs-agent-eye-tests--rendered "## Title\nNext") "Title\nNext"))
  (should (string-search "Title\n" (romacs-agent-eye-tests--rendered "Title\n===\n\nNext")))
  (should (equal (romacs-agent-eye-tests--rendered "> **first\n> second**") "> first\n> second"))
  (should (equal (romacs-agent-eye-tests--rendered "**[word](https://example.com)**") "word"))
  (with-temp-buffer
    (setq buffer-invisibility-spec '(romacs-markdown-markup))
    (insert "**[word](https://example.com)**")
    (romacs-markdown-fontify-region (point-min) (point-max) nil t)
    (should (equal (romacs-agent-eye-tests--shown (point-min) (point-max))
                   "[word](https://example.com)"))))

(ert-deftest romacs-agent-eye-a-reply-hides-link-destinations-by-default ()
  (let ((session (romacs-agent--make :id "E" :harness 'claude :state 'running
                                     :tools (make-hash-table :test #'equal)
                                     :streamed (make-hash-table :test #'equal))))
    (with-temp-buffer
      (romacs-agent-log-mode)
      (setq romacs-agent-log--session session
            romacs-agent-log--end (point-min-marker)
            romacs-agent-log--input (point-min-marker))
      (set-marker-insertion-type romacs-agent-log--end t)
      (romacs-agent-log-draw session '(:type delta :text "See [romacs-markdown.el](file:///tmp/romacs-markdown.el) and <https://example.org>."))
      (romacs-agent-log-draw session '(:type message-end))
      (let ((shown (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end)))
        (should (string-search "See romacs-markdown.el and <https://example.org>." shown))
        (should-not (string-search "file:///tmp/romacs-markdown.el" shown)))
      ;; Underlying buffer text stays intact for copying.
      (should (string-search "[romacs-markdown.el](file:///tmp/romacs-markdown.el)"
                             (buffer-substring-no-properties (point-min) romacs-agent-log--end)))
      ;; Toggling link display reveals destinations without unhiding inline markup.
      (romacs-markdown-toggle-link-display)
      (should (string-search "[romacs-markdown.el](file:///tmp/romacs-markdown.el)"
                             (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end))))))

(defmacro romacs-agent-eye-tests--chat (&rest body)
  (declare (indent 0))
  `(let ((session (romacs-agent--make :id "E" :harness 'claude :state 'running
                                      :tools (make-hash-table :test #'equal)
                                      :streamed (make-hash-table :test #'equal))))
     (with-temp-buffer
       (romacs-agent-log-mode)
       (setq romacs-agent-log--session session
             romacs-agent-log--end (point-min-marker)
             romacs-agent-log--input (point-min-marker))
       (set-marker-insertion-type romacs-agent-log--end t)
       (cl-flet ((draw (&rest event) (romacs-agent-log-draw session event)))
         ,@body))))

(ert-deftest romacs-agent-eye-chat-table-follows-link-display-toggle ()
  ;; S5: rendered chat tables preserve empty links/autolinks/images (including
  ;; inside emphasis/strong), resolve reference links defined outside the table,
  ;; and redraw cleanly when descriptive link display is toggled.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta
          :text (concat "| Col |\n|---|\n"
                        "| [a](x) [](y) <https://e.org> ![i](p) |\n"
                        "| **[b](y)** **<https://ex.org>** **![alt](img)** |\n"
                        "| [cell][r] |\n\n"
                        "[r]: https://example.org/r\n"))
    (draw :type 'message-end)
    (let ((shown (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end)))
      (should (string-search "| a [](y) <https://e.org> ![i](p)" shown))
      (should (string-search "| b <https://ex.org> ![alt](img)" shown))
      (should (string-search "| cell " shown)))
    (romacs-markdown-toggle-link-display)
    (let ((shown (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end)))
      (should (string-search "| [a](x) [](y) <https://e.org> ![i](p)" shown))
      (should (string-search "| [b](y) <https://ex.org> ![alt](img)" shown))
      (should (string-search "| [cell][r] " shown)))
    (romacs-markdown-toggle-link-display)
    (let ((shown (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end)))
      (should (string-search "| a [](y) <https://e.org> ![i](p)" shown))
      (should (string-search "| cell " shown)))
    ;; Copying/restoring source still recovers original Markdown table.
    (let ((restored (romacs-agent-log-tables-source (buffer-substring (point-min) romacs-agent-log--end))))
      (should (string-search "| [cell][r] |" restored)))))

(ert-deftest romacs-agent-eye-incoming-preview-follows-link-display-toggle ()
  ;; S8: existing incoming-message previews (including multiline previews under
  ;; subagent calls) re-render cleanly without duplicating or losing indentation
  ;; and preserve point/markers inside surviving text.
  (romacs-agent-eye-tests--chat
    (draw :type 'input
          :text (concat "<romacs-message id=\"m-2\" kind=\"child\" from=\"lane y\">\n"
                        "Please read [docs](https://example.org/docs).\n</romacs-message>\n"
                        "Reply to this message with romacs_task_reply(messageId=\"m-2\", text=...)."))
    (draw :type 'tool :id "sub-1" :name "Agent" :state 'started :input '((description . "dig")))
    (draw :type 'arrival :parent "sub-1" :from "worker" :state "done"
          :at 50 :seq 7 :request 2
          :text "one [site](https://example.org)\ntwo")
    (let* ((shown (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end))
           (indent (concat (romacs-agent-glyph 'subagent) " " (romacs-agent-glyph 'other-bar) " "))
           (mark-top (save-excursion (goto-char (point-min)) (search-forward "read") (copy-marker (match-beginning 0))))
           (mark-sub (save-excursion (goto-char (point-min)) (search-forward "two") (copy-marker (match-beginning 0)))))
      ;; Simulate rollback dimming on the subagent preview.
      (romacs-agent-log--writing
        (romacs-agent-log-turns--dim (save-excursion (goto-char mark-sub) (forward-line -1) (line-beginning-position))
                                     (save-excursion (goto-char mark-sub) (line-end-position))))
      (should (string-search "Please read docs." shown))
      (should (string-search (concat indent "one site\n" indent "two") shown))
      (goto-char mark-top)
      (romacs-markdown-toggle-link-display)
      (let ((lit (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end)))
        (should (string-search "Please read [docs](https://example.org/docs)." lit))
        (should (string-search (concat indent "one [site](https://example.org)\n" indent "two") lit))
        ;; No duplication of the multiline subagent preview.
        (should (= 1 (let ((at 0) (n 0))
                       (while (setq at (string-search "two" lit at))
                         (setq n (1+ n) at (+ at 3)))
                       n)))
        ;; Point and markers remain on their surviving words.
        (should (looking-at "read"))
        (should (save-excursion (goto-char mark-top) (looking-at "read")))
        (should (save-excursion (goto-char mark-sub) (looking-at "two")))
        ;; S11: journal metadata and rollback dimming survive refresh.
        (should (eql (get-text-property mark-sub 'romacs-agent-log-at) 50))
        (should (eql (get-text-property mark-sub 'romacs-agent-log-seq) 7))
        (should (eql (get-text-property mark-sub 'romacs-agent-log-turn) 2))
        (should (get-text-property mark-sub 'romacs-agent-log-dimmed))
        (should (memq 'romacs-agent-log-note (ensure-list (get-text-property mark-sub 'face)))))
      (romacs-markdown-toggle-link-display)
      (let ((desc (romacs-agent-eye-tests--shown (point-min) romacs-agent-log--end)))
        (should (string-search "Please read docs." desc))
        (should (string-search (concat indent "one site\n" indent "two") desc))
        (should (looking-at "read"))
        (should (save-excursion (goto-char mark-sub) (looking-at "two")))
        (should (eql (get-text-property mark-sub 'romacs-agent-log-at) 50))
        (should (memq 'romacs-agent-log-note (ensure-list (get-text-property mark-sub 'face))))))))

(ert-deftest romacs-agent-eye-a-blank-line-keeps-the-bar ()
  (romacs-agent-eye-tests--chat
    (draw :type 'input :text "one\n\ntwo" :request 1)
    (should (equal (buffer-substring-no-properties (point-min) romacs-agent-log--end) "▌ ❯ one\n▌ \n▌ two\n\n"))))

(ert-deftest romacs-agent-eye-a-failure-is-marked ()
  (should (string-match-p "✗ failed" (romacs-agent-rows--said-state "failed")))
  (should (memq 'romacs-agent-error (ensure-list (get-text-property 4 'face (romacs-agent-rows--said-state "failed")))))
  (should (memq 'bold (ensure-list (get-text-property 4 'face (romacs-agent-rows--said-state "failed")))))
  (should-not (string-search "✗" (romacs-agent-rows--said-state "running")))
  ;; An errored turn: idle, its status failed.
  (let ((record (make-hash-table :test #'equal)))
    (puthash "state" "idle" record) (puthash "status" "failed" record)
    (should (string-search "✗ failed" (romacs-agent-rows--state record)))))

(ert-deftest romacs-agent-eye-every-thinking-paragraph-is-marked ()
  (romacs-agent-eye-tests--chat
    (draw :type 'thinking :text "First thought.\n\nSecond")
    (draw :type 'thinking :text " thought.\n\nThird.")
    (should (equal (buffer-substring-no-properties (point-min) romacs-agent-log--end)
                   "💭 First thought.\n\n💭 Second thought.\n\n💭 Third.\n"))))

(ert-deftest romacs-agent-eye-copy-leaves-the-bar-out ()
  (romacs-agent-eye-tests--chat
    (draw :type 'input :text "keep **this**" :request 1)
    (goto-char (point-min))
    (search-forward "keep")
    (let ((kill-ring nil))
      (romacs-agent-log-copy)
      (should (equal (car kill-ring) "❯ keep **this**")))))

(ert-deftest romacs-agent-eye-copy-takes-a-reply-whole ()
  ;; From inside its text, w copies the reply from its first character.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta :text "**keep** this")
    (draw :type 'message-end)
    (goto-char (point-min))
    (search-forward "this")
    (let ((kill-ring nil))
      (romacs-agent-log-copy)
      (should (equal (car kill-ring) "**keep** this")))))

(ert-deftest romacs-agent-eye-copy-in-a-code-block-takes-its-code ()
  ;; In a code block, fences included, w copies its code without them;
  ;; elsewhere in the reply, the reply.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta :text "Run:\n\n```sh\n  make check\nmake install\n```\n\nThen done.")
    (draw :type 'message-end)
    (let ((kill-ring nil))
      (goto-char (point-min))
      (search-forward "install")
      (romacs-agent-log-copy)
      (should (equal (car kill-ring) "  make check\nmake install\n"))
      (search-backward "```sh")
      (romacs-agent-log-copy)
      (should (equal (car kill-ring) "  make check\nmake install\n"))
      (search-forward "Then")
      (romacs-agent-log-copy)
      (should (equal (car kill-ring) "Run:\n\n```sh\n  make check\nmake install\n```\n\nThen done.")))))

(ert-deftest romacs-agent-eye-open-code-in-its-mode ()
  ;; C-c ' on a block: a new buffer of its language's mode, a copy.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta :text "See:\n\n```elisp\n(message \"hi\")\n```\n")
    (draw :type 'message-end)
    (goto-char (point-min))
    (search-forward "message")
    (should (eq (key-binding (kbd "C-c '")) #'romacs-agent-log-open-code))
    (let ((chat (current-buffer))
          (code (save-window-excursion (romacs-agent-log-open-code))))
      (unwind-protect
          (with-current-buffer code
            (should (eq major-mode 'emacs-lisp-mode))
            (should (equal (buffer-string) "(message \"hi\")\n"))
            (should-not buffer-read-only)
            (should-not romacs-markdown-code-edit-mode)
            (insert ";; mine\n")
            (should (string-search "(message \"hi\")\n```" (with-current-buffer chat (buffer-string)))))
        (kill-buffer code)))
    (goto-char (point-min))
    (should-error (romacs-agent-log-open-code) :type 'user-error)))

(ert-deftest romacs-agent-eye-an-open-fence-streams-as-code ()
  ;; A fence not closed yet is code through the stream's end.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta :text "Here:\n\n```python\ndef f():\n")
    (romacs-agent-log-faces--batch (current-buffer))
    (draw :type 'delta :text "    return 1\n\nnot *yet* prose\n")
    (romacs-agent-log-faces--batch (current-buffer))
    (goto-char (point-min))
    (search-forward "return")
    (should (memq 'romacs-markdown-code-block (ensure-list (get-text-property (match-beginning 0) 'face))))
    (search-forward "yet")
    (should (memq 'romacs-markdown-code-block (ensure-list (get-text-property (match-beginning 0) 'face))))
    (should-not (memq 'romacs-markdown-emphasis (ensure-list (get-text-property (match-beginning 0) 'face))))))

(ert-deftest romacs-agent-eye-closing-fence-band-reaches-edge ()
  ;; A reply ending on its closing fence faces the transcript's reserved
  ;; newline with `romacs-markdown-code-block' both before and after
  ;; `message-end', so the band extends to the window edge.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta :text "Here:\n\n```rust\nfn x() {}\n```")
    (romacs-agent-log-faces--batch (current-buffer))
    (goto-char (point-min))
    (search-forward "```rust\nfn x() {}\n```")
    (let ((nl (point)))
      (should (eq (char-after nl) ?\n))
      (should (memq 'romacs-markdown-code-block (ensure-list (get-text-property nl 'face))))
      (draw :type 'message-end)
      (should (memq 'romacs-markdown-code-block (ensure-list (get-text-property nl 'face))))))
  ;; Without an earlier batch, `message-end' also faces that newline.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta :text "```rust\nfn x() {}\n```")
    (draw :type 'message-end)
    (goto-char (point-min))
    (search-forward "fn x() {}\n```")
    (should (memq 'romacs-markdown-code-block (ensure-list (get-text-property (point) 'face)))))
  ;; Further prose after the closing fence leaves the closing fence banded
  ;; and clears the band off the new trailing newline.
  (romacs-agent-eye-tests--chat
    (draw :type 'delta :text "```rust\nfn x() {}\n```")
    (romacs-agent-log-faces--batch (current-buffer))
    (draw :type 'delta :text "\n\nAfter.")
    (draw :type 'message-end)
    (goto-char (point-min))
    (search-forward "fn x() {}\n```")
    (should (memq 'romacs-markdown-code-block (ensure-list (get-text-property (point) 'face))))
    (search-forward "After.")
    (should-not (memq 'romacs-markdown-code-block (ensure-list (get-text-property (point) 'face))))))

(ert-deftest romacs-agent-eye-a-preview-dims-over-its-faces ()
  (let ((line (romacs-markdown-plain-string "see `code`")))
    (add-face-text-property 0 (length line) 'romacs-agent-log-other nil line)
    (should (eq (car (ensure-list (get-text-property 5 'face line))) 'romacs-agent-log-other))))

(ert-deftest romacs-agent-eye-claude-command-lifecycle-is-no-line ()
  (let ((session (romacs-agent--make :harness 'claude)))
    (should-not (romacs-agent--decode-driver-record
                 session 'out (json-parse-string "{\"type\":\"command_lifecycle\",\"state\":\"completed\",\"command_uuid\":\"c\"}")))))

(ert-deftest romacs-agent-eye-a-turn-s-cost-is-ret-away ()
  (romacs-agent-eye-tests--chat
    (draw :type 'done :duration 9 :cost 339.42 :time 0)
    (let ((text (buffer-substring-no-properties (point-min) romacs-agent-log--end)))
      (should-not (string-search "339" text)))
    (goto-char (point-min))
    (search-forward "✻")
    (should (string-search "339.42" (cdr (get-text-property (1- (point)) 'romacs-agent-log-full))))))

(provide 'romacs-agent-eye-tests)
;;; romacs-agent-eye-tests.el ends here
