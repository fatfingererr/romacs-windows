;;; romacs-agent-cut-turn.el --- A turn a run cut short: taken up only on its user's word  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; This fork's (T-ALPHA-AGENT-FINALIZATION Gate E, D72).  Upstream resumes Claude Code with its switch that takes up the
;; turn its last run cut short (`:resume-environment'), so the next message first ran that turn again, its tools called
;; again, after a Stop, the editor's close or a crash.  Here a resume, or a message, goes on with the conversation only:
;; its run note says it leaves any cut turn, and every replay ends such a turn there when the records before it leave one
;; (`romacs-agent--run-note-leaving', `romacs-agent--record-note-events'), so nothing waits for a turn no harness takes up.  The cut turn is taken up only
;; by `romacs-agent-chat-continue-turn' (`romacs-agent--continue-turn'), once, after a warning and a yes.

;;; Code:

(require 'cl-lib)
(require 'romacs-agent-core)
(require 'romacs-agent-drivers)

(defvar romacs-agent--continue-turn (make-hash-table :test #'eq :weakness 'key)
  "Sessions whose user asked their next resume to take up the turn their
last run cut short (`romacs-agent-chat-continue-turn'), until that resume.")

(defun romacs-agent--turn-cut-p (session)
  "Whether SESSION's records have a turn its run ended before it finished:
the message it was given last has no end."
  (> (or (romacs-agent-input-seq session) 0) (or (romacs-agent-completed-seq session) 0)))

(defun romacs-agent--resume-environment (session)
  "What SESSION's resume adds to its harness's environment: the harness's
switch that takes up a turn its last run cut short (`:resume-environment',
Claude Code's), only when its user asked for that
\(`romacs-agent--continue-turn'), once.  Else a resume goes on with the
conversation and retries nothing: a cut turn may have run part way, its
tools called and its model time spent, and taking it up does that again,
whatever ended it (a Stop, the editor's close, a crash).  Its run note
then says it leaves any such turn (`romacs-agent--run-note-leaving')."
  (let ((switch (romacs-agent--harness-get session :resume-environment)))
    (when (and switch (gethash session romacs-agent--continue-turn))
      (remhash session romacs-agent--continue-turn)
      switch)))

(defun romacs-agent--run-note-leaving (session note)
  "NOTE, SESSION's run note (JSON text), saying \"cut\": \"left\" when
its harness could take up a turn its last run cut short
\(`:resume-environment') and is launched without the switch that does
\(not all of it in `process-environment', which the launch is given):
it then takes up none.  Every replay ends such a turn where this run
starts, if the records before it leave one (`romacs-agent--record-note-events'),
so nothing waits for a turn no harness takes up.  Decided from what the
harness is given, not from this editor's view of the records: another
editor, or a supervisor it has not read, may have ended or cut a turn."
  (let ((switch (romacs-agent--harness-get session :resume-environment)))
    (if (and switch (not (cl-every (lambda (entry) (member entry process-environment)) switch)))
        (let ((object (json-parse-string note)))
          (puthash "cut" "left" object)
          (json-serialize object))
      note)))

(provide 'romacs-agent-cut-turn)
;;; romacs-agent-cut-turn.el ends here
