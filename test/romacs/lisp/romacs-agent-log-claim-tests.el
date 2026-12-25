;;; romacs-agent-log-claim-tests.el --- A chat written by a turn whose first write waited for another -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; A turn's first write of a buffer another turn holds waits for that turn,
;; which may write the buffer meanwhile; the write's primitive then runs
;; again with the arguments it was given (crates/romacs-vm/src/turn_claims.rs).
;; A batch editor runs no such turns, so these tests run that order: the
;; chat code's first call that writes the chat (its claim,
;; `romacs-agent-log--claim', or else the separator's text made just before
;; it is put, or a record's text put) first lets the other turn's writing
;; run.  Primitives are called directly, so the stand-ins are those calls.
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-claude)
  (require 'romacs-agent-log))

(defvar romacs-agent-log-claim-tests--rows ""
  "What the test chat's separator shows waiting to be sent.")

(defmacro romacs-agent-log-claim-tests--with (&rest body)
  "BODY in a chat of `session' whose separator shows
`romacs-agent-log-claim-tests--rows'."
  (declare (indent 0))
  `(let ((session (romacs-agent--make :id "C" :harness 'claude :state 'idle
                                      :tools (make-hash-table :test #'equal)
                                      :streamed (make-hash-table :test #'equal)))
         (romacs-agent--held nil) (romacs-agent--admitting 0)
         (romacs-agent-log-claim-tests--rows ""))
     (with-temp-buffer
       (romacs-agent-log-mode)
       (setq romacs-agent-log--session session
             romacs-agent-log--title (romacs-agent-title session)
             romacs-agent-log--end (point-min-marker)
             romacs-agent-log--input (point-min-marker))
       (set-marker-insertion-type romacs-agent-log--end t)
       (setq-local romacs-agent-log-separator-rows-function (lambda () romacs-agent-log-claim-tests--rows))
       (romacs-agent-log--separator t)
       ,@body)))

(defconst romacs-agent-log-claim-tests--writers
  '(romacs-agent-log--claim romacs-agent-log--separator-field romacs-agent-log--put)
  "The chat code's calls that write the chat or come just before a write of it.")

(defun romacs-agent-log-claim-tests--first-write-waits (other thunk &optional writers)
  "Call THUNK as a turn whose first write of the current buffer waits
while OTHER, a turn holding it, writes it to its end; the write then
goes on.  WRITERS (by default `romacs-agent-log-claim-tests--writers')
are the calls taken for writes.  Whether it waited."
  (let* ((buffer (current-buffer)) (waited nil)
         (writers (or writers romacs-agent-log-claim-tests--writers))
         (wait (lambda (&rest _) (when (and (not waited) (eq (current-buffer) buffer))
                                   (setq waited t)
                                   (save-excursion (funcall other))))))
    (dolist (f writers)
      (when (fboundp f) (advice-add f :before wait '((name . romacs-agent-log-claim-tests--wait)))))
    (unwind-protect (funcall thunk)
      (dolist (f writers)
        (advice-remove f 'romacs-agent-log-claim-tests--wait)))
    waited))

(defun romacs-agent-log-claim-tests--separators ()
  "The separators of the current chat: how many runs of its field."
  (let ((n 0) (at (point-min)))
    (while (< at (point-max))
      (let ((next (or (next-single-property-change at 'field) (point-max))))
        (when (eq (get-text-property at 'field) 'romacs-agent-log-separator) (setq n (1+ n)))
        (setq at next)))
    n))

(ert-deftest romacs-agent-log-claim-separator-written-after-another-turns ()
  "A separator written while another turn, holding the chat, writes it
shorter: written once, whole and as things are then, the transcript
before it as it was, no position out of range."
  (romacs-agent-log-claim-tests--with
    (romacs-agent-log-draw session (list :type 'input :text "a prompt"))
    (setq romacs-agent-log-claim-tests--rows "a long row of what waits to be sent: AAAAAAAAAAAAAAAA\n")
    (romacs-agent-log--separator t)
    (let ((transcript (buffer-substring-no-properties (point-min) romacs-agent-log--end)))
      (should (romacs-agent-log-claim-tests--first-write-waits
               (lambda () (setq romacs-agent-log-claim-tests--rows "") (romacs-agent-log--separator t))
               (lambda () (setq romacs-agent-log-claim-tests--rows "BB\n") (romacs-agent-log--separator t))))
      (should (equal (buffer-substring-no-properties (point-min) romacs-agent-log--end) transcript))
      (should (= (romacs-agent-log-claim-tests--separators) 1))
      ;; It shows what waits now (nothing: the other turn's), not what either read before.
      (let ((separator (buffer-substring-no-properties romacs-agent-log--end (point-max))))
        (should (equal romacs-agent-log-claim-tests--rows ""))
        (should-not (string-search "AAAA" separator))
        (should-not (string-search "BB" separator)))
      (should (= (marker-position romacs-agent-log--input) (point-max))))))

(ert-deftest romacs-agent-log-claim-record-drawn-once-when-another-turn-drew-it ()
  "A live record whose first write waited while another turn's fill
drew it: drawn once."
  (romacs-agent-log-claim-tests--with
    (let ((event (list :type 'input :text "UNIQUE-PROMPT" :seq 7 :last t)))
      (should (romacs-agent-log-claim-tests--first-write-waits
               (lambda () (romacs-agent-log-draw session event) (setq romacs-agent-log--seq 7))
               (lambda () (romacs-agent-log--draw-live session event))))
      (should (= (how-many "UNIQUE-PROMPT" (point-min) (point-max)) 1))
      (should (= (romacs-agent-log-claim-tests--separators) 1)))))

(ert-deftest romacs-agent-log-claim-activity-placed-after-another-turns-record ()
  "The live activity view written while another turn, holding the chat,
draws a record: placed after that record, the transcript's end before it."
  (romacs-agent-log-claim-tests--with
    (romacs-agent-log-draw session (list :type 'input :text "a prompt"))
    (cl-letf (((symbol-function 'romacs-agent-log--activity-text)
               (lambda () (romacs-agent-log--separator-field "ACTIVITY-ROW\n"))))
      (should (romacs-agent-log-claim-tests--first-write-waits
               (lambda () (romacs-agent-log-draw session (list :type 'input :text "LATER-PROMPT")))
               #'romacs-agent-log--activity-refresh
               '(romacs-agent-log--claim romacs-agent-log-activity-set))))
    (let ((text (buffer-substring-no-properties (point-min) (point-max))))
      (should (< (string-search "LATER-PROMPT" text) (string-search "ACTIVITY-ROW" text)))
      (should (<= (marker-position romacs-agent-log--end) (1+ (string-search "ACTIVITY-ROW" text)))))))

(provide 'romacs-agent-log-claim-tests)
;;; romacs-agent-log-claim-tests.el ends here
