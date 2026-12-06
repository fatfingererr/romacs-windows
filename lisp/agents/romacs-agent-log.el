;;; romacs-agent-log.el --- An agent session's chat, as its log  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; An agent session's chat: what its harness did, in order, as text, and
;; a composer below it to write the next message.  It shows every event
;; a session's records give (romacs-agent.el's events): its prompts, its
;; reply as it streams, its thinking, each tool call with its input and
;; its output's first lines, its subagents' work under their calls, every
;; approval it asks for and who answered it, its errors, and each turn's
;; end.  Nothing is folded or hidden.
;;
;; The buffer is the comint model:
;;
;;   transcript   read-only text, appended to
;;   activity     live delegated threads and harness subagents
;;   divider      one line: what the session does now
;;   composer     editable, RET sends
;;
;; Every character is text: no field, no intangible or invisible text,
;; no overlay strings, so motion and search work everywhere at any time.
;; The view never moves point.  What changes in place: a tool's output
;; is put under its call (what a running command printed so far gives way
;; to its whole output as it ends), a subagent's events under its Agent
;; call, a finished message gets its Markdown faces, an answered approval
;; loses its warning, and the separator is rewritten when the state
;; changes.
;;
;; Core state, faces, writing and streaming live in `romacs-agent-log-core';
;; the source protocol, replay and paging in `romacs-agent-log-source';
;; chat lifecycle, commands, keymaps and mode in `romacs-agent-log-commands'.
;; This module owns event/block rendering, the separator/header chrome,
;; and the live-event adapter, and loads the companion chat submodules.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'seq)
(require 'romacs-agent)
(require 'romacs-agent-glyphs)
(require 'romacs-agent-rows)
(require 'romacs-working)
(require 'romacs-agent-log-images)
(require 'romacs-agent-log-activity)
(require 'romacs-agent-composer)
(require 'romacs-agent-log-core)
(require 'romacs-agent-log-source)
(require 'romacs-agent-log-commands)

(declare-function romacs-agent-log-attach-place "romacs-agent-log-attach" ())
(declare-function romacs-agent-log-rounds-you "romacs-agent-log-rounds" (text))
(declare-function romacs-agent-log-rounds-incoming "romacs-agent-log-rounds" (event incoming))
(declare-function romacs-agent-log-rounds-end "romacs-agent-log-rounds" ())
(declare-function romacs-agent-log-faces-output "romacs-agent-log-faces" (text))
(declare-function romacs-agent-log-turns-rolled-back "romacs-agent-log-turns" (event))
(declare-function romacs-agent-incoming-of "romacs-agent-wake" (text))
(declare-function romacs-agent-ui--header-text "romacs-agent-ui" (inputs))
(declare-function romacs-agent-ui-chip-of "romacs-agent-ui" (chat))
(declare-function romacs-agent-ui--header-inputs "romacs-agent-ui" (session &optional summary))
(declare-function romacs-agent-ui--subagent-meta "romacs-agent-ui" (session event))

;;; Blocks and events

(defun romacs-agent-log--lines (text limit)
  "TEXT's first LIMIT lines, each cut to
`romacs-agent-log-output-width' columns, and how many it has:
\(SHOWN . COUNT)."
  (pcase-let ((`(,lines . ,count)
               ;; A character is a column at least: read no more of a line
               ;; than its width needs, and one more for the ellipsis.
               (romacs-agent-rows-glimpse (or text "") limit (1+ romacs-agent-log-output-width) " \t\n\r")))
    (cons (mapconcat (lambda (line) (truncate-string-to-width line romacs-agent-log-output-width nil nil (truncate-string-ellipsis)))
                     lines "\n")
          count)))

(defun romacs-agent-log--more (count limit whole)
  "What a preview of LIMIT lines of WHOLE leaves out, in the note face:
how many more lines of its COUNT, or its size when COUNT is nil (past
what the chat reads), and the key that shows all; nil when nothing is
left out."
  (when (or (not count) (> count limit))
    (propertize (concat (if count
                            (let ((n (- count limit)))
                              (format "… %d more line%s" n (if (= n 1) "" "s")))
                          (format "… %s in all" (romacs-agent-rows-size whole)))
                        (format " · %s shows all" (romacs-agent-log--key 'romacs-agent-log-open)))
                'face 'romacs-agent-log-note)))

(defconst romacs-agent-log--tool-indent "  "
  "Indent of a tool row within its turn, after any subagent bars.")

(defun romacs-agent-log--output (output face full)
  "OUTPUT under its call, its mark first, its first lines in FACE, then how
many more there are.  FULL, (INPUT . OUTPUT), is what RET on it shows."
  (pcase-let ((`(,shown . ,count) (romacs-agent-log--lines output romacs-agent-log-output-lines)))
    ;; OUTPUT may be part of what the call answered: past what the chat
    ;; reads, the answer's size, never the part's count.
    (unless (romacs-agent-rows-readable-p (cdr full)) (setq count nil))
    (let* ((more (romacs-agent-log--more count romacs-agent-log-output-lines (cdr full)))
           (prefix (concat romacs-agent-log--tool-indent "  " (romacs-agent-glyph 'output) " "))
           (hang (concat "\n" (romacs-agent-glyph-hang prefix)))
           (shown (propertize (replace-regexp-in-string "\n" hang (if (string-empty-p shown) "(no output)" shown) t t)
                              'face face))
           (shown (if (eq face 'romacs-agent-log-output) (romacs-agent-log-faces-output shown) shown))
           (text (concat (propertize prefix 'face 'romacs-agent-log-rule)
                         shown
                         (if more (concat hang more) "")
                         "\n")))
      (propertize text 'romacs-agent-log-full full))))

(defun romacs-agent-log--call-row (name input &optional failed)
  "The row of a call of tool NAME with INPUT, a table, as it starts: its
renderer's, else its name and a brief.  FAILED leaves the fallback mark off."
  (let* ((input (if (hash-table-p input) input (make-hash-table :test #'equal)))
         (renderer (romacs-agent-rows-get name))
         (row (and renderer
                   (condition-case err (funcall (plist-get renderer :row) input)
                     (error (message "The row of %s failed: %s" name (error-message-string err)) nil)))))
    (or row (concat (unless failed (concat (romacs-agent-glyph 'tool) " ")) name
                    ;; One line of it, its own description when it gives
                    ;; one: RET shows all of it.
                    (let* ((described (gethash "description" input))
                           (brief (truncate-string-to-width
                                   (car (split-string (if (stringp described) described (romacs-agent-rows--brief input)) "\n"))
                                   48 nil nil (truncate-string-ellipsis))))
                      (cond ((string-empty-p brief) "")
                            ((stringp described) (concat " " brief))
                            (t (concat "(" brief ")"))))))))

(defconst romacs-agent-log--row-chars 240
  "The most characters a call's row holds, whatever its renderer says:
RET shows the rest.")

(defun romacs-agent-log--one-line (text limit)
  "TEXT on one line, cut to LIMIT characters.
Read only a bounded prefix.  RET shows the whole text."
  (and text
       (let* ((read (min (length text) (* 2 limit)))
              (row (replace-regexp-in-string "[ \t]*[\n\r]+[ \t]*" " " (substring text 0 read) t t))
              (ellipsis (truncate-string-ellipsis)))
         (if (or (< read (length text)) (> (length row) limit))
             (concat (substring row 0 (min (length row) (- limit (length ellipsis)))) ellipsis)
           row))))

(defun romacs-agent-log--style-tool-row (row &optional failed)
  "Dim ROW while keeping the renderer's outcome faces.
Mark FAILED calls in the error face."
  (let ((text (romacs-agent-log--one-line
               (if failed (concat (romacs-agent-glyph 'denied) " " row) row)
               (- romacs-agent-log--row-chars (length romacs-agent-log--tool-indent)))))
    (add-face-text-property 0 (length text)
                            (if failed 'romacs-agent-log-tool-failed 'romacs-agent-log-tool)
                            (not failed) text)
    text))

(defun romacs-agent-log--call (name input)
  "The first line of tool NAME with INPUT, indented within the turn."
  (concat romacs-agent-log--tool-indent
          (romacs-agent-log--style-tool-row (romacs-agent-log--call-row name input))))

(defun romacs-agent-log--replace-tool-row (block row &optional failed)
  "Replace BLOCK's row text with ROW, styling it for FAILED."
  (save-excursion
    (let* ((start (romacs-agent-log-call-start block))
           (at (+ start (romacs-agent-log-call-indent block)))
           (mark (romacs-agent-log-call-mark block))
           (prefix (if mark (concat mark " ") romacs-agent-log--tool-indent))
           (body (+ at (length prefix)))
           (end (progn (goto-char at) (line-end-position))))
      (when (and (<= body end) (equal (buffer-substring-no-properties at body) prefix))
        (let ((text (romacs-agent-log--style-tool-row row failed))
              (properties (list 'romacs-agent-log-seq (get-text-property at 'romacs-agent-log-seq)
                                'romacs-agent-log-full (get-text-property at 'romacs-agent-log-full)
                                'romacs-agent-log-tool (get-text-property at 'romacs-agent-log-tool))))
          (romacs-agent-log--writing
            (goto-char body)
            (delete-region body end)
            (insert (romacs-agent-log--sealed (apply #'propertize text properties)))))))))

(defun romacs-agent-log--ended-row (block output)
  "BLOCK's row, its call ended well with OUTPUT, rewritten to say what came
of it (`romacs-agent-rows-ended'), after its mark."
  (let* ((name (romacs-agent-log-call-name block))
         (input (let ((input (romacs-agent-log-call-input block))) (if (hash-table-p input) input (make-hash-table :test #'equal))))
         (ended (condition-case err (romacs-agent-rows-ended name input (romacs-agent-log--call-row name input) output)
                  (error (message "The row of %s failed: %s" name (error-message-string err)) nil))))
    (when ended (romacs-agent-log--replace-tool-row block ended))))

(defun romacs-agent-log--failure (output)
  "A failed call's OUTPUT as its error says it, normalized by its driver."
  (let* ((text (or output ""))
         (cleaner (and romacs-agent-log--session
                       (romacs-agent--harness-get romacs-agent-log--session :tool-error))))
    (string-trim (if cleaner (funcall cleaner text) text))))

(defun romacs-agent-log--failed-text (output full)
  "What goes under a call that failed with OUTPUT: why, RET showing FULL.
Anything else, a command's output or a subagent's report, is RET away:
a call that ended well is its row (while a command runs, its last lines
show)."
  (romacs-agent-log--output (romacs-agent-log--failure (romacs-agent-rows-clip output)) 'romacs-agent-log-denied full))

(defun romacs-agent-log--live (block text)
  "BLOCK's output streamed so far grows by TEXT: its last lines show under
its call, in place of those shown before."
  (let* ((streamed (concat (romacs-agent-log-call-streamed block) text))
         (streamed (substring streamed (max 0 (- (length streamed) 65536))))
         (count (+ (romacs-agent-log-call-count block) (cl-count ?\n text)))
         ;; Lines whole and the one under way.
         (total (+ count (if (string-suffix-p "\n" streamed) 0 1)))
         (shown (last (let ((lines (split-string streamed "\n")))
                        ;; The empty piece after a final newline is no line.
                        (if (string-suffix-p "\n" streamed) (butlast lines) lines))
                      romacs-agent-log-output-lines))
         (prefix (concat romacs-agent-log--tool-indent "  " (romacs-agent-glyph 'running) " "))
         (hang (romacs-agent-glyph-hang prefix))
         (under (romacs-agent-log-call-under block))
         (live (or (romacs-agent-log-call-live block) (copy-marker under))))
    (setf (romacs-agent-log-call-streamed block) streamed
          (romacs-agent-log-call-live block) live
          (romacs-agent-log-call-count block) count)
    (romacs-agent-log--writing (delete-region live under))
    (romacs-agent-log--put (romacs-agent-log--indent
                            (concat (propertize (concat prefix
                                                        (if (> total (length shown))
                                                            (format "running: %d lines so far, the last %d\n" total (length shown))
                                                          (format "running: %d line%s so far\n" total (if (= total 1) "" "s"))))
                                                'face 'romacs-agent-log-note)
                                    (propertize (concat hang (string-join shown (concat "\n" hang)) "\n") 'face 'romacs-agent-log-output))
                            (romacs-agent-log-call-depth block))
                           block)))

(defun romacs-agent-log--tool (event)
  "Draw tool EVENT: its call as it starts, its output under it as it ends."
  (pcase (plist-get event :state)
    ('started (romacs-agent-log--tool-started event))
    ((or 'completed 'failed)
     (let ((block (romacs-agent-log--block (plist-get event :id))))
       (when (equal (plist-get event :id) romacs-agent-log--current) (setq romacs-agent-log--current nil))
       (if (and block (not (romacs-agent-log-call-ended block)))
           (romacs-agent-log--tool-ended block event)
         (romacs-agent-log--tool-unseen event))))))

(defun romacs-agent-log--tool-started (event)
  "Draw EVENT's call as it starts, open for what comes under it."
  (pcase-let ((`(,parent . ,depth) (romacs-agent-log--where event)))
    (if parent (romacs-agent-log--flush parent) (romacs-agent-log--close-stream))
    (let* ((id (plist-get event :id))
           (input (plist-get event :input))
           (name (romacs-agent-rows-name (plist-get event :name)))
           (place (lambda () (copy-marker (if parent (romacs-agent-log-call-under parent) romacs-agent-log--end))))
           (start (funcall place)))
      (romacs-agent-log--put (romacs-agent-log--indent
                              (propertize (romacs-agent-log--entry (romacs-agent-log--call name input) 'tool event)
                                          'romacs-agent-log-full (list input) 'romacs-agent-log-tool name)
                              depth)
                             parent)
      ;; Its row in place: what an earlier call puts after it, at the
      ;; same place, goes before it.
      (set-marker-insertion-type start t)
      (when (zerop depth) (setq romacs-agent-log--current id))
      (unless romacs-agent-log--blocks (setq romacs-agent-log--blocks (make-hash-table :test #'equal)))
      (puthash id (romacs-agent-log-call--make :id id :name name :input input :depth depth
                                               :parent (and parent (romacs-agent-log-call-id parent))
                                               :start start :under (funcall place)
                                               :indent (1- (length (romacs-agent-log--indent "x" depth))))
               romacs-agent-log--blocks)
      (when-let* ((subagent (romacs-agent-ui--subagent-meta romacs-agent-log--session event)))
        (unless romacs-agent-log--subagents
          (setq romacs-agent-log--subagents (make-hash-table :test #'equal)))
        (puthash id subagent romacs-agent-log--subagents))
      (when-let* ((early (alist-get id romacs-agent-log--early nil nil #'equal)))
        (setf (alist-get id romacs-agent-log--early nil t #'equal) nil)
        (romacs-agent-log--live (romacs-agent-log--block id) early)))))

(defun romacs-agent-log--goes-on-p (block)
  "Whether BLOCK's call stays open as it ends: work its harness runs under
it (a subagent, a command in the background) goes on."
  (and (or (romacs-agent-log--block-subagent block)
           (romacs-agent-log-call-task block))
       (not (romacs-agent-log-call-task-ended block))))

(defun romacs-agent-log--tool-ended (block event)
  "Draw BLOCK's call ended, as EVENT says: its row says what came of it,
RET on it shows all."
  (let ((output (or (plist-get event :output) ""))
        (failed (eq (plist-get event :state) 'failed))
        (start (romacs-agent-log-call-start block)))
    (romacs-agent-log--flush block)
    ;; What streamed as it ran gives way to the whole output.
    (when-let* ((live (romacs-agent-log-call-live block)))
      (romacs-agent-log--writing (delete-region live (romacs-agent-log-call-under block)))
      (set-marker live nil))
    ;; Some calls fill their input in only as they end.
    (when-let* ((input (plist-get event :input))) (setf (romacs-agent-log-call-input block) input))
    (let ((full (cons (romacs-agent-log-call-input block) output)))
      (romacs-agent-log--writing
        (put-text-property start (save-excursion (goto-char start) (line-end-position)) 'romacs-agent-log-full full))
      (if failed
          (progn
            (romacs-agent-log--replace-tool-row
             block (romacs-agent-log--call-row (romacs-agent-log-call-name block) (car full) t) t)
            (romacs-agent-log--put (romacs-agent-log--indent (romacs-agent-log--failed-text output full)
                                                             (romacs-agent-log-call-depth block))
                                   block))
        (romacs-agent-log--ended-row block output)))
    (if (romacs-agent-log--goes-on-p block)
        (setf (romacs-agent-log-call-ended block) t)
      (romacs-agent-log--close-block block))))

(defun romacs-agent-log--unseen-row (name output failed)
  "The row of a call of NAME never drawn, ended with OUTPUT, FAILED or not."
  (let ((row (if failed (format "%s failed" name)
               (or (plist-get (romacs-agent-rows-texts name nil output) :ended)
                   (concat (romacs-agent-glyph 'tool) " " name " ended" (romacs-agent-rows-outcome output))))))
    (concat romacs-agent-log--tool-indent
            (romacs-agent-log--style-tool-row row failed))))

(defun romacs-agent-log--tool-unseen (event)
  "Draw EVENT's call, ended but never drawn (it ended after the turn, or
before this chat's first record): at the end, with its output."
  (romacs-agent-log--close-stream)
  (let* ((output (or (plist-get event :output) ""))
         (failed (eq (plist-get event :state) 'failed))
         (full (cons nil output)))
    (romacs-agent-log--put
     (propertize (concat (romacs-agent-log--entry
                          (romacs-agent-log--unseen-row (romacs-agent-rows-name (plist-get event :name)) output failed)
                          'tool event)
                         (if failed (romacs-agent-log--failed-text output full) ""))
                 'romacs-agent-log-full full))))

(defun romacs-agent-log--task-block (event)
  "The call EVENT, a task's, is under: by its tool's id, else its task's."
  (or (romacs-agent-log--block (plist-get event :id))
      (when-let* ((task (plist-get event :task)) (blocks romacs-agent-log--blocks))
        (catch 'found
          (maphash (lambda (_ block) (when (equal (romacs-agent-log-call-task block) task) (throw 'found block))) blocks)
          nil))))

(defun romacs-agent-log--task-text (event block subagent)
  "What task EVENT says in the transcript under BLOCK, its call, if any.
SUBAGENT progress belongs to the live view."
  (let ((state (plist-get event :state)))
    (pcase state
      ('backgrounded "moved to the background")
      ('progress (let ((activity (plist-get event :activity)))
                   (and activity (not subagent)
                        (not (and block (equal activity (romacs-agent-log-call-activity block))))
                        (format "now: %s" activity))))
      ;; Its summary, but a subagent's: its call's output, drawn, is its report.
      ((or 'completed 'failed 'stopped)
       (unless (and subagent (not block) (not (plist-get event :summary)))
         (concat (symbol-name state)
                 (when-let* ((summary (and (not (and subagent block (romacs-agent-log-call-ended block)))
                                           (plist-get event :summary))))
                   (concat ": " summary))))))))

(defun romacs-agent-log--task (session event)
  "Draw SESSION's task EVENT, what work under a call says
of itself, under that call; with its call gone, at the end.  Its work
over, a call already ended closes; one still running closes as it ends."
  (let* ((block (romacs-agent-log--task-block event))
         (state (plist-get event :state))
         (subagent (or (plist-get event :subagent)
                       (and block (romacs-agent-log--block-subagent block))
                       (plist-get (romacs-agent-ui-worker session (plist-get event :id)) :subagent)))
         (text (romacs-agent-log--task-text event block subagent)))
    (when block
      (when (and text (eq state 'progress)) (setf (romacs-agent-log-call-activity block) (plist-get event :activity)))
      (when (and (eq state 'started) (plist-get event :task)) (setf (romacs-agent-log-call-task block) (plist-get event :task))))
    (cond ((not text))
          ((not block) (romacs-agent-log--note event (concat (if subagent "subagent " "task ") text)))
          (t (romacs-agent-log--flush block)
             (romacs-agent-log--put (romacs-agent-log--indent (propertize (concat "· " text "\n") 'face 'romacs-agent-log-note)
                                                              (1+ (romacs-agent-log-call-depth block)))
                                    block)))
    (when (and block (memq state '(completed failed stopped)))
      (if (romacs-agent-log-call-ended block)
          (romacs-agent-log--close-block block)
        (setf (romacs-agent-log-call-task-ended block) t)))))

(defun romacs-agent-log--ask (session event)
  "Draw approval EVENT: a block at the end that waits on the user, unless
Romacs answers it by its policy, which draws that answer and who gave it.
Live, in a chat no window shows, the echo area says so too."
  (unless (romacs-agent-log-source-answers-p romacs-agent-log--source session event)
    (romacs-agent-log--ask-block event)
    (when (and (romacs-agent--live-p session) (not (get-buffer-window (current-buffer) 'visible)))
      (message "%s %s waits on you: %s"
               (propertize (romacs-agent-glyph 'asks) 'face 'romacs-agent-log-ask) (romacs-agent-title session)
               (substitute-command-keys "\\[romacs-agents] shows it")))))

(defun romacs-agent-log--ask-head (event)
  "What EVENT, a request, asks of the user, in a few words."
  (let ((who (if (plist-get event :parent) "A subagent" "The agent")))
    (cond ((plist-get event :questions) (format "%s asks you:" who))
          ((plist-get event :plan) (format "%s presents its plan: proceed?" who))
          (t (format "%s wants to run %s:" who (romacs-agent-rows-name (plist-get event :tool)))))))

(defun romacs-agent-log--ask-body (event)
  "What EVENT, a request, asks about: its questions and their options, a
call's input, or nil for a plan, shown above it."
  (let ((questions (plist-get event :questions)))
    (cond (questions
           (mapconcat (lambda (q)
                        (concat "  " (car q)
                                (when-let* ((options (plist-get (cdr q) :options)))
                                  (concat "\n    " (string-join options " · ")))))
                      questions "\n"))
          ((plist-get event :plan) nil)
          (t (let ((json (romacs-agent-log--json (plist-get event :input))))
               (pcase-let ((`(,shown . ,count) (romacs-agent-log--lines json 30)))
                 (if-let* ((more (romacs-agent-log--more count 30 json)))
                     (concat shown "\n" more)
                   shown)))))))

(defun romacs-agent-log--ask-keys (event)
  "The keys that answer EVENT, a request, and what each does."
  (cond ((plist-get event :questions)
         (romacs-agent-log--keys 'romacs-agent-log-allow "choose" 'romacs-agent-log-deny "decline"))
        ((plist-get event :plan)
         (romacs-agent-log--keys 'romacs-agent-log-allow "proceed" 'romacs-agent-log-deny "keep planning, saying why"))
        (t (romacs-agent-log--keys 'romacs-agent-log-allow "allow" 'romacs-agent-log-allow-always "allow for this session"
                                   'romacs-agent-log-deny "deny"))))

(defun romacs-agent-log--ask-text (event)
  "The approval block of EVENT, a request: heading, why, what it asks, keys."
  (let ((why (plist-get event :description))
        (body (romacs-agent-log--ask-body event)))
    (concat (propertize (concat (romacs-agent-glyph 'asks) " " (romacs-agent-log--ask-head event)) 'face 'romacs-agent-log-ask)
            (if why (concat "\n  " (propertize why 'face 'romacs-agent-log-note)) "")
            ;; Its question and choices in the text's own face: the
            ;; decision reads first, after the heading.
            (if body (concat "\n" (propertize (replace-regexp-in-string "^" "  " body)
                                               'face (if (plist-get event :questions) 'default 'romacs-agent-log-output)))
              "")
            "\n" (propertize (concat "  " (romacs-agent-log--ask-keys event) "\n") 'romacs-agent-log-keys t))))

(defun romacs-agent-log--ask-block (event)
  "Draw EVENT, a request, as a block its keys answer."
  (romacs-agent-log--close-stream)
  (let ((id (plist-get event :request-id))
        (start (copy-marker romacs-agent-log--end)))
    (romacs-agent-log--put (propertize (romacs-agent-log--entry (romacs-agent-log--ask-text event) 'ask event)
                                       'romacs-agent-log-request id
                                       'romacs-agent-log-full (list (plist-get event :input))
                                       'romacs-agent-log-questions (plist-get event :questions)
                                       'romacs-agent-log-plan (plist-get event :plan)
                                       'keymap romacs-agent-log-ask-map))
    (push (romacs-agent-log-ask--make :id id :start start :end (copy-marker romacs-agent-log--end))
          romacs-agent-log--asks)))

(defun romacs-agent-log--settle-ask (id)
  "The approval block of request ID answered: no longer a warning."
  (when-let* ((ask (romacs-agent-log--ask-of id)))
    (let ((start (romacs-agent-log-ask-start ask)) (end (romacs-agent-log-ask-end ask)))
      (romacs-agent-log--writing
        ;; Its keys answer nothing any more: their row goes.
        (when-let* ((keys (text-property-any start end 'romacs-agent-log-keys t)))
          (delete-region keys (or (next-single-property-change keys 'romacs-agent-log-keys nil end) end)))
        (add-face-text-property start end 'romacs-agent-log-note)
        ;; It answers nothing any more: no keys, no request to answer.
        (remove-text-properties start end '(keymap nil romacs-agent-log-request nil))
        (put-text-property start end 'keymap (or romacs-agent-log--text-map romacs-agent-log-transcript-map))))
    (setq romacs-agent-log--asks (delq ask romacs-agent-log--asks))))

(defun romacs-agent-log--close-asks (session event how)
  "SESSION's turn ended or its harness exited (HOW, `turn-end' or `exit',
at EVENT) with approvals drawn open: each it no longer waits on (then,
in a replay) settled, and said why.  One answered was not delivered: a
recorded answer settles its block."
  (let ((approvals (if romacs-agent-log--replaying (romacs-agent-approvals romacs-agent-log--replaying)
                     (romacs-agent-log-source-approvals romacs-agent-log--source session))))
    (dolist (ask romacs-agent-log--asks)
      (let* ((id (romacs-agent-log-ask-id ask))
             (why (cond ((member id romacs-agent-log--attributed) "an answer not delivered: the harness never took it")
                        ((eq how 'exit) "the harness exited with it unanswered")
                        (t "the turn ended with it unanswered"))))
        (cond ((and (not (gethash id approvals)) (not romacs-agent-log--closes-deferred))
               (romacs-agent-log--settle-ask id)
               (romacs-agent-log--note event why)
               (romacs-agent-log--drop-ended id))
              ;; Still listed by a source that says so later, or drawn
              ;; from a source's history before what it waits on now:
              ;; said, where it first ended, once it lets it go, unless
              ;; an answer settles it.  A later turn's end is not its.
              ((and (not romacs-agent-log--replaying) (not (romacs-agent-log--owed id)))
               (romacs-agent-log--close-stream)
               (push (romacs-agent-log-owed--make
                      :id id :entry (romacs-agent-log--entry (propertize (concat "· " why) 'face 'romacs-agent-log-note) 'note event)
                      :at (copy-marker romacs-agent-log--end))
                     romacs-agent-log--ended-asks)))))))

(defun romacs-agent-log--answers-text (by answers)
  "What BY answered to questions, ANSWERS a table of question to answer:
one question, its answer; more, each question with its own."
  (concat (pcase by ("user" "answered: ") ("policy" "answered by Romacs: ")
                 ("harness" "answered by the harness: ") (_ "answered: "))
          (let ((one (= (hash-table-count answers) 1)))
            (mapconcat (lambda (question)
                         (if one (format "%s" (gethash question answers))
                           (format "%s → %s" question (gethash question answers))))
                       (hash-table-keys answers) " · "))))

(defun romacs-agent-log--decision-text (by allowed)
  "Who decided, BY, and whether ALLOWED."
  (pcase by
    ("user" (if allowed "allowed by you" "denied by you"))
    ("policy" (if allowed "allowed by Romacs (romacs-agent-approval-policy)" "denied by Romacs"))
    ("harness" (if allowed "allowed by the harness" "denied by the harness"))
    (_ (if allowed "allowed" "denied"))))

(defun romacs-agent-log--answer-text (actor decision scope reason &optional answers)
  "Who answered, and how: ACTOR a plist of :kind (\"user\", \"policy\",
\"harness\" or \"unknown\"), :login and :client; DECISION allow or deny;
ANSWERS, a table of question to answer, what was answered: a question's
answer says what was chosen, never that a tool was allowed.  An answer
from a client other than this editor says which."
  (let* ((by (plist-get actor :kind))
         (client (plist-get actor :client))
         (via (if (and client (not (equal client "editor"))) (format " (via %s)" client) ""))
         (allowed (equal decision "allow")))
    (if (and (hash-table-p answers) allowed)
        (concat (propertize (concat (romacs-agent-glyph 'allowed) " ") 'face 'romacs-agent-log-allowed) (romacs-agent-log--answers-text by answers) via)
      (concat (propertize (concat (romacs-agent-glyph (if allowed 'allowed 'denied)) " ") 'face (if allowed 'romacs-agent-log-allowed 'romacs-agent-log-denied))
              (romacs-agent-log--decision-text by allowed)
              via
              (if (equal scope "session") " for this session" "")
              (if (and reason (not (string-empty-p reason))) (concat ": " reason) "")))))

(defun romacs-agent-log--answered (event)
  "Draw answer EVENT, from the harness's records: its block settled, and,
unless a note said who gave it, that it was answered."
  (let ((id (plist-get event :request-id)))
    (romacs-agent-log--settle-ask id)
    ;; Settled: no longer left to say its turn ended with it open.
    (romacs-agent-log--drop-ended id)
    ;; Settled by the harness over an answer it never took.
    (when (and (eq (plist-get event :how) 'harness) (member id romacs-agent-log--attributed))
      (romacs-agent-log--note event "an answer not delivered: the harness settled it first"))
    (unless (member id romacs-agent-log--attributed)
      (romacs-agent-log--line event 'answer
                              (pcase (plist-get event :behavior)
                                ("allow" (concat (propertize (concat (romacs-agent-glyph 'allowed) " ") 'face 'romacs-agent-log-allowed) "allowed (who: not recorded)"))
                                ("deny" (concat (propertize (concat (romacs-agent-glyph 'denied) " ") 'face 'romacs-agent-log-denied) "denied (who: not recorded)"))
                                (_ (propertize (if (eq (plist-get event :how) 'harness)
                                                   "· settled by the harness: no longer asked"
                                                 "· settled: the harness no longer asks")
                                               'face 'romacs-agent-log-note)))))))

(defun romacs-agent-log--incomings (event)
  "What input EVENT brought from elsewhere, as plists of :from :state
:text (`romacs-agent-log-rounds-incoming'), or nil for the user's own
words: the messages Romacs delivered, else what its text says it is."
  (if-let* ((messages (plist-get event :messages)))
      ;; Each as Romacs delivered it: whom from, a wake's state or the
      ;; message's kind, its own body.
      (mapcar (lambda (m) (list :from (or (plist-get (plist-get m :from) :name) "a session")
                                :state (or (plist-get (plist-get m :wake) :state) (plist-get m :kind))
                                :text (or (plist-get m :text) (plist-get event :text))))
              messages)
    (romacs-agent-incoming-of (plist-get event :text))))

(defun romacs-agent-log--prompt (event)
  "Draw input EVENT: the user's message, opening a round, or what came
from elsewhere, opening one of its own.  One drawn as it was
sent (`romacs-agent-log--drawn-ahead') is not drawn again."
  (if-let* ((incomings (romacs-agent-log--incomings event)))
      (dolist (incoming incomings) (romacs-agent-log-rounds-incoming event incoming))
    (if-let* ((ahead (assoc (plist-get event :queued) romacs-agent-log--drawn-ahead)))
        (pcase-let ((`(,_ ,start . ,end) ahead))
          (setq romacs-agent-log--drawn-ahead (delq ahead romacs-agent-log--drawn-ahead))
          (romacs-agent-log--writing
            (when-let* ((seq (plist-get event :seq))) (put-text-property start end 'romacs-agent-log-seq seq))
            (when-let* ((request (plist-get event :request))) (put-text-property start end 'romacs-agent-log-turn request)))
          (set-marker start nil)
          (set-marker end nil))
      (romacs-agent-log--prompt-own event))))

(defun romacs-agent-log--prompt-own (event)
  "Draw input EVENT, the user's own message, the images it links under it."
  (let* ((text (or (plist-get event :text) ""))
         (images (plist-get event :images))
         (_ (push (string-trim text) romacs-agent-log--prompts))
         (shown (romacs-agent-log-images-message (propertize (string-trim text) 'face 'romacs-agent-log-prompt)))
         (head (cond ((plist-get event :steer) (propertize (concat (romacs-agent-glyph 'steer) " ") 'face 'romacs-agent-log-prompt))
                     (t (propertize (concat (romacs-agent-glyph 'prompt) " ") 'face 'romacs-agent-log-prompt-mark)))))
    (romacs-agent-log--line event 'prompt
                            (let ((line (concat (if (romacs-agent-log--blank-p) "" "\n")
                                                head
                                                (car shown)
                                                (if images (propertize (format "  [%d image%s]" (length images) (if (cdr images) "s" ""))
                                                                       'face 'romacs-agent-log-note)
                                                  "")
                                                (if (cdr shown) (concat "\n" (cdr shown)) ""))))
                              ;; The turn it starts, by its request, on all of it
                              ;; (where prompt motion lands too): a diff or a
                              ;; rollback of the turn at point reads it.
                              (let ((line (romacs-agent-log-rounds-you line)))
                                (if-let* ((request (plist-get event :request)))
                                    (propertize line 'romacs-agent-log-turn request)
                                  line))))))

(defun romacs-agent-log--done (event)
  "Draw turn end EVENT: a rule with how long it took, when it ended and
why it failed; what it cost RET on it shows, never the rule."
  (romacs-agent-log--line
   event 'turn
   (let ((cost (plist-get event :cost)))
     (concat (when-let* ((reason (or (plist-get event :reason) (and (plist-get event :error) (plist-get event :text)))))
               (concat (propertize (concat (romacs-agent-glyph 'denied) " " reason) 'face 'romacs-agent-log-denied) "\n"))
             (propertize
              (concat (romacs-agent-glyph-styled 'turn-end)
                      (propertize
                       (concat " " (string-join (delq nil (list
                                                           (and (plist-get event :interrupted) "interrupted")
                                                           (when-let* ((s (plist-get event :duration))) (format "%ds" (round s)))
                                                           ;; A transcript's turns may not say when they ended.
                                                           (when-let* ((time (plist-get event :time))) (format-time-string "%H:%M" time))))
                                                " · "))
                       'face 'romacs-agent-log-rule))
              'romacs-agent-log-full (and cost (cons nil (format "This turn cost $%.2f." cost))))))))

(defun romacs-agent-log--note (event text)
  "Draw note line TEXT for EVENT, marking it openable when EVENT has `:journal'."
  (if (plist-get event :journal)
      (romacs-agent-log--line event 'note
                              (propertize (concat "· " text)
                                          'face 'romacs-agent-log-note
                                          'romacs-agent-log-journal t))
    (romacs-agent-log--line event 'note (concat "· " text) 'romacs-agent-log-note)))

(defun romacs-agent-log--retire-offer ()
  "The plan row drawn taking y offers nothing more: its keys are the
transcript's again, as any other row's."
  (save-restriction
    (widen)
    (let ((at (point-min)))
      (while (setq at (text-property-not-all at (point-max) 'romacs-agent-log-proceed nil))
        (let ((end (next-single-property-change at 'romacs-agent-log-proceed nil (point-max))))
          (romacs-agent-log--writing
            (remove-text-properties at end '(romacs-agent-log-proceed nil))
            (put-text-property at end 'keymap (or romacs-agent-log--text-map romacs-agent-log-transcript-map)))
          (setq at end)))))
  (setq romacs-agent-log--offered nil))

(defun romacs-agent-log--offer-moved ()
  "Retire the plan row drawn taking y once its session no longer offers
that plan: replaced, proceeded with or taken back."
  (when (and romacs-agent-log--offered (not (eql romacs-agent-log--offered (romacs-agent-log--proceed-offered))))
    (romacs-agent-log--retire-offer)))

(defun romacs-agent-log--tool-output (event)
  "Draw EVENT, output a call streams as it runs, under its call; before
its call (Codex's first line can be), held for it, its last 64K, until
its turn ends."
  (when-let* ((text (plist-get event :text)))
    (if-let* ((block (romacs-agent-log--block (plist-get event :id))))
        (romacs-agent-log--live block text)
      (let* ((id (plist-get event :id))
             (held (concat (alist-get id romacs-agent-log--early nil nil #'equal) text)))
        (setf (alist-get id romacs-agent-log--early nil nil #'equal)
              (substring held (max 0 (- (length held) 65536))))))))

(defun romacs-agent-log--attributed (event)
  "Draw EVENT, who answered a request: said, its block settled once its
answer is written."
  (push (plist-get event :request-id) romacs-agent-log--attributed)
  (romacs-agent-log--line event 'answer
                          ;; A service older than :actor says who alone.
                          (romacs-agent-log--answer-text (or (plist-get event :actor)
                                                             (list :kind (or (plist-get event :by) "unknown")))
                                                         (plist-get event :decision)
                                                         (plist-get event :scope) (plist-get event :reason)
                                                         (plist-get event :answers))))

(defun romacs-agent-log--plan (session event)
  "Draw EVENT, SESSION's plan; the one it offers to proceed with, its text
alone takes y, for that plan (`romacs-agent-proceed'), until it offers
another or none (`romacs-agent-log--offer-moved')."
  (let ((text (concat (propertize (concat (romacs-agent-glyph 'plan) " Plan\n") 'face 'romacs-agent-log-prompt) (plist-get event :text)))
        (seq (plist-get event :seq)))
    (when (and seq (eql seq (romacs-agent-plan-offered session)))
      (when romacs-agent-log--offered (romacs-agent-log--retire-offer))
      (setq text (propertize text 'romacs-agent-log-proceed seq 'keymap romacs-agent-log-plan-map)
            romacs-agent-log--offered seq))
    (romacs-agent-log--line event 'plan text)))

(defun romacs-agent-log--compacted (event)
  "Draw EVENT, the context compacted: its summary's first lines, all of it
on RET from anywhere in the entry."
  (let* ((summary (or (plist-get event :text) ""))
         (lines (romacs-agent-log--lines summary romacs-agent-log-output-lines)))
    (romacs-agent-log--line event 'note
                            (propertize
                             (concat "· context compacted\n" (car lines)
                                     (if-let* ((more (romacs-agent-log--more (cdr lines) romacs-agent-log-output-lines summary)))
                                         (concat "\n" more)
                                       ""))
                             'romacs-agent-log-full (cons nil summary))
                            'romacs-agent-log-note)))

(defun romacs-agent-log--exit (session event)
  "Draw EVENT, SESSION's harness exited: a turn it cut is a round ended,
and an exit a per-turn driver's turn did not mean is said."
  (setq romacs-agent-log--current nil romacs-agent-log--early nil)
  (romacs-agent-log--close-asks session event 'exit)
  (romacs-agent-log--close-stream)
  (romacs-agent-log-rounds-end)
  (unless (and (romacs-agent--per-turn-p session) (eql (plist-get event :status) 0))
    (romacs-agent-log--note event (format "harness exited (%s)" (plist-get event :status)))))

(defun romacs-agent-log--selection-label (selection)
  "SELECTION, a model and effort, as a note says it."
  (mapconcat #'identity (or (delq nil (list (plist-get selection :model) (plist-get selection :effort)))
                            '("harness's own"))
             " · "))

(defun romacs-agent-log--unknown (event)
  "Draw EVENT, what Romacs does not read of its harness: named, its whole
on RET."
  (let* ((raw (plist-get event :raw))
         (name (or (plist-get event :method)
                   (and (hash-table-p raw) (stringp (gethash "type" raw)) (gethash "type" raw))
                   (and (stringp raw) (truncate-string-to-width (car (split-string raw "\n")) 100
                                                                nil nil (truncate-string-ellipsis)))
                   "a line Romacs does not read")))
    (romacs-agent-log--line event 'note
                            (propertize (concat "· " name)
                                        'romacs-agent-log-full (cons nil (if (stringp raw) raw (romacs-agent-log--json raw))))
                            'romacs-agent-log-note)))

(defun romacs-agent-log--selection-text (event)
  "Describe model/effort selection change EVENT as a transcript note."
  (format "%s → %s"
          (romacs-agent-log--selection-label (plist-get event :from))
          (romacs-agent-log--selection-label (plist-get event :to))))

(defun romacs-agent-log--renewed-text (event)
  "Describe conversation renewal EVENT as a transcript note."
  (if-let* ((provider (plist-get event :provider)))
      (format "switched to %s: a new conversation, briefed on this one" provider)
    (if (equal (plist-get event :why) "clear")
        "cleared: a new conversation"
      (format "renewed: a new conversation%s"
              (if-let* ((why (plist-get event :why))) (format " (%s)" why) "")))))

(defun romacs-agent-log-draw (session event)
  "Draw SESSION's EVENT in the current chat."
  (pcase (plist-get event :type)
    ('input (romacs-agent-log--prompt event))
    ;; A per-turn driver's delivery waiting: its `input' draws it.
    ('incoming nil)
    ('arrival (romacs-agent-log-rounds-incoming event event))
    ('delta (when-let* ((text (plist-get event :text))) (romacs-agent-log--stream event 'text text)))
    ('thinking (when-let* ((text (plist-get event :text))) (romacs-agent-log--stream event 'thinking text)))
    ('message-end (if-let* ((block (romacs-agent-log--block (plist-get event :parent))))
                      (romacs-agent-log--flush block)
                    (romacs-agent-log--close-stream)))
    ('tool (romacs-agent-log--tool event))
    ('task (romacs-agent-log--task session event))
    ('tool-output (romacs-agent-log--tool-output event))
    ('approval (romacs-agent-log--ask session event))
    ;; Who answered: said, the block settled once its answer is written.
    ('attributed (romacs-agent-log--attributed event))
    ('answered (romacs-agent-log--answered event))
    ('plan (romacs-agent-log--plan session event))
    ('done (setq romacs-agent-log--current nil romacs-agent-log--early nil)
           (romacs-agent-log--close-asks session event 'turn-end)
           (romacs-agent-log--done event)
           (romacs-agent-log-rounds-end))
    ('error (romacs-agent-log--line event 'error (concat (romacs-agent-glyph 'denied) " " (or (plist-get event :text) "error")) 'romacs-agent-log-denied))
    ('unstarted (romacs-agent-log--line event 'error (concat (romacs-agent-glyph 'denied) " " (or (plist-get event :text) "never started"))
                                        'romacs-agent-log-denied))
    ;; What a session's state says (the header shows it) is no line.
    ('status (when-let* ((text (plist-get event :text))
                         ((not (member text '("requesting" "selection armed")))))
               (romacs-agent-log--note event text)))
    ('compacted (romacs-agent-log--compacted event))
    ;; A harness transcript's line not going on from the one above it.
    ('seam (romacs-agent-log--note event "goes on from an earlier point"))
    ('large (romacs-agent-log--note event (format "a record of %s (%d bytes), not shown"
                                                  (file-size-human-readable (plist-get event :bytes)) (plist-get event :bytes))))
    ('exit (romacs-agent-log--exit session event))
    ('renewed (romacs-agent-log--note event (romacs-agent-log--renewed-text event)))
    ('forked (romacs-agent-log--note event (format "forked from %s" (or (plist-get event :title) (plist-get event :from)))))
    ('rolled-back (romacs-agent-log-turns-rolled-back event))
    ('replied (romacs-agent-log--note event (format "replied to %s" (plist-get event :message))))
    ('selection (romacs-agent-log--note event (romacs-agent-log--selection-text event)))
    ('unknown (romacs-agent-log--unknown event))
    ;; State, not content: the header and separator say it.
    (_ nil)))

;;; The separator and header

(defun romacs-agent-log--doing (session)
  "What SESSION does now, as the separator says it: (STATE . WORDS).
This chat's own facts come first: a request it shows still pending, or
a plan it offers, waits on the user, though the session's state may not
say so yet (a remote mirror's row comes after its requests).  Else STATE
is the session's own (`romacs-agent-doing').  WORDS is nil when the
working thread says it alone: busy or idle."
  (let ((state (romacs-agent-state session)) (pending (romacs-agent-log--pending)))
    (pcase (if pending 'waiting (romacs-agent-doing session))
      ('waiting
       (let ((question (when-let* ((ask (car pending)))
                         (get-text-property (romacs-agent-log-ask-start ask) 'romacs-agent-log-questions))))
         (cons 'waiting (substitute-command-keys
                         (concat (romacs-agent-glyph 'asks) " waits on you: \\<romacs-agent-log-mode-map>\\[romacs-agent-log-allow] "
                                 (if question "choose" "allow") " · \\[romacs-agent-log-deny] "
                                 (if question "decline" "deny") " · \\[romacs-agent-log-next-ask] goes to it")))))
      ((and 'idle (guard (eq state 'idle)) (guard (romacs-agent-plan-offer-waits session)))
       (cons 'waiting (substitute-command-keys
                       (concat (romacs-agent-glyph 'asks) " plan ready: \\<romacs-agent-log-mode-map>\\[romacs-agent-log-allow] proceeds, leaving plan mode · type to keep planning"))))
      ((guard (romacs-agent-composer-slash-doing (current-buffer)))
       (romacs-agent-composer-slash-doing (current-buffer)))
      ;; Busy or idle, the thread's motion says; what runs, its row does.
      ('working (cons 'working nil))
      ;; A turn that failed and is not yet seen: said so, until the next.
      ('failed (cons 'failed "failed"))
      (_ (cons 'idle (unless (or (eq state 'idle) (romacs-agent--background-waiting-p session))
                       (format "%s" state)))))))

(defvar romacs-agent-log-separator-rows-function nil
  "A function of no arguments giving the rows the separator shows between
its rule and the composer's prompt, each ending in a newline (what waits
to be sent: romacs-agent-log-queue.el), or nil for none.")

(defun romacs-agent-log--divider-text (doing)
  "The divider line for DOING, (STATE . WORDS): its rule is its newline's
face, which each window showing it extends to that window's edge."
  (let ((face (pcase (car doing) ('waiting 'romacs-agent-log-ask) ('working 'romacs-working-running)
                ('failed 'romacs-agent-log-denied) (_ 'romacs-agent-log-rule))))
    (concat (romacs-working-still romacs-agent-log--thread-cols (romacs-agent-log--work doing))
            (if (cdr doing) (concat " " (propertize (cdr doing) 'face (list face 'bold)) " ") " ")
            (propertize "\n" 'face 'romacs-agent-log-rule-line))))

(defun romacs-agent-log--separator-field (text)
  "TEXT as read-only chrome, including its boundary with the composer."
  (propertize (romacs-agent-log--sealed text) 'field 'romacs-agent-log-separator))

(defun romacs-agent-log--write-separator (divider rows)
  "Write DIVIDER and ROWS below the live activity, preserving the composer."
  (let* ((marker (romacs-agent-log--divider-marker))
         (start (marker-position marker))
         (end (marker-position romacs-agent-log--end))
         (old (- romacs-agent-log--input start))
         (prompt (if romacs-agent-log--floating
                     rows
                   (concat rows (propertize (concat (romacs-agent-glyph 'composer) " ")
                                            'face (if romacs-agent-log--sending 'romacs-agent-compose-sending
                                                    'romacs-agent-log-prompt))))))
    (goto-char start)
    (insert (romacs-agent-log--separator-field (concat divider prompt)))
    (delete-region (point) (+ (point) old))
    (set-marker romacs-agent-log--input (point))
    (set-marker marker start)
    (when-let* ((bounds (romacs-agent-log-activity-bounds))) (set-marker (cdr bounds) start))
    (set-marker romacs-agent-log--end end)
    (when romacs-agent-log--floating
      (romacs-agent-composer-refresh-header (current-buffer)))))

(defun romacs-agent-log--activity-refresh ()
  "Show the session's unsettled threads and active subagents above the divider."
  (when romacs-agent-log--input
    (save-restriction
      (widen)
      (let ((text (romacs-agent-log-activity-lines (romacs-agent-children-rows romacs-agent-log--session)
                                                   romacs-agent-log-row-width))
            (end (marker-position romacs-agent-log--end)))
        (romacs-agent-log--writing
          (romacs-agent-log-activity-set (romacs-agent-log--separator-field text) end)
          (set-marker romacs-agent-log--end end))))))

(defun romacs-agent-log--separator (&optional force)
  "Write the separator again when what the session does, or what waits to
be sent, changed; a plan row its session no longer offers takes y no
more (`romacs-agent-log--offer-moved')."
  (romacs-agent-log--offer-moved)
  (let ((doing (romacs-agent-log--doing romacs-agent-log--session))
        (rows (and romacs-agent-log-separator-rows-function (funcall romacs-agent-log-separator-rows-function))))
    (when (or force (not (equal doing romacs-agent-log--state))
              (not (equal-including-properties rows romacs-agent-log--rows)))
      (setq romacs-agent-log--state doing romacs-agent-log--rows rows)
      (let ((on (get-text-property (point) 'romacs-agent-log-queued)))
        (romacs-agent-log--writing
          (save-excursion
            ;; The new one put before the old one goes: a point in the
            ;; composer stays there, one at the transcript's end stays there.
            (romacs-agent-log--write-separator (romacs-agent-log--divider-text doing) rows))
          (romacs-agent-log-attach-place))
      ;; Point on a queued row stays on it while it waits.
      (when-let* ((on) (at (text-property-any romacs-agent-log--end romacs-agent-log--input 'romacs-agent-log-queued on)))
        (goto-char at)))
      ;; The thread moves as the session does, drawn by the display.
      (romacs-working-set (current-buffer) (romacs-agent-log--work doing)))))

(defun romacs-agent-log--marks-changed ()
  "A mark of `romacs-agent-glyph-alist' changed: every chat's separator,
the composer's mark in it, is written again, a narrowed chat's too."
  (dolist (buffer (buffer-list))
    (when (markerp (buffer-local-value 'romacs-agent-log--input buffer))
      (with-current-buffer buffer
        (if (not (buffer-narrowed-p))
            (romacs-agent-log--separator t)
          ;; The narrowing's end stays before the separator written at it.
          (let ((beg (point-min-marker)) (end (copy-marker (point-max))))
            (unwind-protect (progn (widen) (romacs-agent-log--separator t))
              (narrow-to-region beg end)
              (set-marker beg nil)
              (set-marker end nil))))))))

(add-hook 'romacs-agent-glyph-alist-changed-hook #'romacs-agent-log--marks-changed)

(defun romacs-agent-log--header-inputs (session)
  "What SESSION's header reads (`romacs-agent-ui--header-inputs'), its
state as its summary says it when that summary is SESSION's: another
machine's mirror, or the session this editor has loaded.  A record no
registry holds (a transcript's, a copy) says its own, never asking the
store for a row on each tick."
  (romacs-agent-ui--header-inputs
   session (and (or (not (romacs-agent-log-source-commands-p romacs-agent-log--source))
                    (eq (romacs-agent-loaded (romacs-agent-id session)) session))
                (romacs-agent-log--summary))))

(defun romacs-agent-log--waiting-count ()
  "How many things wait on the user here: its approvals, and a plan offered."
  (+ (length romacs-agent-log--asks)
     (if (and romacs-agent-log--session (romacs-agent-plan-offer-waits romacs-agent-log--session)) 1 0)))

(defun romacs-agent-log--header-snapshot (session)
  "Read the values from SESSION and this chat that the header needs."
  (let* ((state (romacs-agent-state session))
         (pending (romacs-agent-log--waiting-count))
         (start (romacs-agent-turn-start session))
         (elapsed (and start (zerop pending) (memq state '(starting running))
                       (not (romacs-agent--background-waiting-p session))
                       (round (- (float-time) start)))))
    (list (romacs-agent-log--header-inputs session) pending elapsed (eq state 'history))))

(defun romacs-agent-log--header-show ()
  "Make the header say what the session says now: a value, never a form,
so a redisplay runs no Lisp for it; made only when what it reads changed."
  (let ((inputs (romacs-agent-log--header-snapshot romacs-agent-log--session))
        (chip (romacs-agent-ui-chip-of (current-buffer))))
    (unless (equal-including-properties inputs romacs-agent-log--header-made)
      (setq romacs-agent-log--header-made inputs)
      (let ((header (string-replace "%" "%%" (apply #'romacs-agent-log--header inputs))))
        (unless (equal-including-properties header header-line-format)
          (setq header-line-format header)
          (force-mode-line-update)))
      ;; The composer shows the chip too: told when it is made anew.
      (when (and romacs-agent-log--floating (not (eq chip (romacs-agent-ui-chip-of (current-buffer)))))
        (romacs-agent-composer-refresh-header (current-buffer))))))

(defun romacs-agent-log--header (inputs pending elapsed history)
  "Render the chat header from INPUTS, PENDING requests and ELAPSED seconds.
HISTORY says the chat shows a read-only transcript."
  (concat (romacs-agent-ui--header-text inputs)
          (when (> pending 0)
            (propertize (format "  %s %d wait%s on you" (romacs-agent-glyph 'asks) pending (if (= pending 1) "s" ""))
                        'face 'romacs-agent-log-ask))
          (when history
            (concat " read-only · "
                    (propertize (substitute-command-keys
                                 "\\<romacs-agent-history-text-map>\\[romacs-agent-history-resume-this]")
                                'face 'romacs-agent-log-header-key)
                    " resumes"))
          (when elapsed
            (propertize (format "  %ds · %s stops" elapsed
                                (substitute-command-keys "\\<romacs-agent-log-mode-map>\\[romacs-agent-log-interrupt]"))
                        'face 'romacs-agent-log-note))))

;;; Events

(defun romacs-agent-log--on-event (session event)
  "Draw SESSION's EVENT in its chat, once: a record drawn already is not.
Its header says what SESSION says after it, drawn or not."
  (when-let* ((buffer (gethash (romacs-agent-id session) romacs-agent-log--chats))
              ((buffer-live-p buffer)))
    (with-current-buffer buffer
      (cond (romacs-agent-log--filled (romacs-agent-log--draw-live session event))
            ;; Not drawn yet: its fill will draw this.  A copy a journal
            ;; is replayed into names the same chat, and says nothing here.
            ((eq romacs-agent-log--session session) (romacs-agent-log--header-show))))))

(defun romacs-agent-log--draw-live (session event)
  "Draw SESSION's live EVENT in the current chat, once: a record drawn
already is not.  Each source's live events come here, and the header
says what the chat's session says after each."
  (let ((seq (plist-get event :seq)))
    (when (or (null seq) (> seq romacs-agent-log--seq))
      (unless (and (eq session romacs-agent-log--session)
                   (equal (romacs-agent-title session) romacs-agent-log--title))
        (setq romacs-agent-log--title (romacs-agent-title session))
        (romacs-agent-log--set-session session))
      (pcase (plist-get event :type)
        ('ring-reattach
         (when (> (or (plist-get event :host-seq) 0) romacs-agent-log--seq)
           (romacs-agent-log--refill-ring session)))
        (_ (romacs-agent-log-draw session event)))
      (romacs-agent-log--progress event)
      (when (and seq (plist-get event :last)) (setq romacs-agent-log--seq seq))
      (romacs-agent-composer-observe-event (current-buffer) session event)
      (romacs-agent-log--separator)
      (when (eq (car romacs-agent-log--state) 'working) (romacs-agent-log--tick-start)))
    (romacs-agent-log--header-show)))

(add-hook 'romacs-agent-event-functions #'romacs-agent-log--on-event)

(defun romacs-agent-log--progress (event)
  "Step the working thread on for EVENT when it is progress: a call begun
or ended, a line of its output, a message ended."
  (pcase (plist-get event :type)
    ((or 'tool 'message-end) (romacs-working-advance (current-buffer)))
    ;; A line of output each.
    ('tool-output (romacs-working-advance (current-buffer) (cl-count ?\n (or (plist-get event :text) ""))))))

(provide 'romacs-agent-log)
;; Its turns' place in the transcript, which needs it loaded.
(require 'romacs-agent-log-turns)
;; Its replies' faces as they stream.
(require 'romacs-agent-log-faces)
(require 'romacs-agent-log-tables)
(require 'romacs-agent-log-attach)
;; Its rounds, told at a glance.
(require 'romacs-agent-log-rounds)
(require 'romacs-agent-log-queue)
;;; romacs-agent-log.el ends here
