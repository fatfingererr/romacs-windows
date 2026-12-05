;;; romacs-agent-held-notes-tests.el --- Notes held until their host writes them -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)
(require 'romacs-test-socket)
(require 'romacs-test-notes)
(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-claude))

(ert-deftest romacs-agent-held-notes-a-note-for-a-starting-supervisor-goes-through-it ()
  (let ((romacs-agent--launched (make-hash-table :test #'equal))
        (romacs-agent--held-notes (make-hash-table :test #'equal))
        (session (romacs-agent--make :id "h" :harness 'claude :dir temporary-file-directory :seq 7 :state 'starting))
        (sent nil) (hosts 0))
    (puthash "h" t romacs-agent--launched)
    (cl-letf (((symbol-function 'romacs-agent-host-socket) (lambda (_) "/nonexistent/h.sock"))
              ((symbol-function 'process-send-string) (lambda (_p text) (push text sent)))
              (romacs-agent--notes-host (lambda (_s) (cl-incf hosts))))
      (romacs-agent--note session (romacs-mcp--object "type" "plan"))
      (should (= (romacs-agent-seq session) 7))
      (should (= (romacs-agent-held-notes-count) 1))
      (should (zerop hosts))
      ;; Its attachment acknowledged: through it, kept until it comes back.
      (romacs-agent--send-held session 'process)
      (should (string-search "\"plan\"" (car sent)))
      (should (= (romacs-agent-held-notes-count) 1))
      (should-not (gethash "h" romacs-agent--launched))
      ;; Refused or stolen, it goes again with the next acknowledgement.
      (romacs-agent--send-held session 'process)
      (should (= (length sent) 2))
      ;; Its record back from the supervisor: let go.
      (let ((note (car (gethash "h" romacs-agent--held-notes))))
        (romacs-agent--held-echoed session (romacs-mcp--object "seq" 8 "note" note)))
      (should (zerop (romacs-agent-held-notes-count)))
      ;; None may run: a notes-only host, one for two notes.
      (romacs-agent--note session (romacs-mcp--object "type" "selection"))
      (puthash "h" t romacs-agent--launched)
      (romacs-agent--note session (romacs-mcp--object "type" "plan"))
      (should (= hosts 1))
      (should (= (romacs-agent-held-notes-count) 2))
      ;; Launched, and it never starts: no longer awaited, its notes go
      ;; through a notes-only host.
      (romacs-agent--no-supervisor session)
      (should-not (gethash "h" romacs-agent--launched))
      (should (= hosts 2)))))

(ert-deftest romacs-agent-held-notes-stay-when-their-connection-is-gone ()
  ;; A connection closed as its acknowledgement is read (its attachment
  ;; stolen, its host ended): sending the held notes through it signals
  ;; nothing, in the filter this runs from, and the notes stay held.
  (let* ((romacs-agent--held-notes (make-hash-table :test #'equal))
         (romacs-agent--launched (make-hash-table :test #'equal))
         (session (romacs-agent--make :id "g"))
         (process (make-process :name "gone" :command '("true") :connection-type 'pipe :noquery t)))
    (unwind-protect
        (progn
          (while (process-live-p process) (accept-process-output process 0.05))
          (puthash "g" (list (romacs-mcp--object "type" "plan")) romacs-agent--held-notes)
          (romacs-agent--send-held session process)
          (should (= (length (gethash "g" romacs-agent--held-notes)) 1)))
      (delete-process process))))

(ert-deftest romacs-agent-held-notes-a-note-through-an-attachment-is-held-until-written ()
  ;; Sent through an attached host, a note is held until its record comes
  ;; back: an attachment stolen first sends it again with the next; its
  ;; record read again later (a replay, folded already) lets it go.
  (let ((romacs-agent--held-notes (make-hash-table :test #'equal))
        (session (romacs-agent--make :id "a" :harness 'claude :dir "/nonexistent/a" :seq 7 :state 'idle
                                     :connection 'connection))
        (sent nil))
    (cl-letf (((symbol-function 'process-live-p) (lambda (p) (eq p 'connection)))
              ((symbol-function 'process-send-string) (lambda (_p text) (push text sent))))
      (romacs-agent--note session (romacs-mcp--object "type" "plan"))
      (should (string-search "romacsNote" (car sent)))
      (should (= (romacs-agent-held-notes-count) 1))
      ;; Stolen before it was written: the next attachment sends it again.
      (romacs-agent--send-held session 'connection)
      (should (= (length sent) 2))
      ;; Its record, read again where it was folded already: let go.
      (setf (romacs-agent-seq session) 8)
      (romacs-agent--record session (romacs-mcp--object "seq" 8 "note" (car (gethash "a" romacs-agent--held-notes))))
      (should (zerop (romacs-agent-held-notes-count))))))

(ert-deftest romacs-agent-held-notes-a-notes-host-met-for-a-supervisor-is-let-go ()
  ;; An attachment that meets a notes-only host where a supervisor is
  ;; looked for (one launched while that host ends): let go, so it ends and
  ;; frees the lock, and the supervisor looked for again.
  (let* ((romacs-agent--note-hosts (make-hash-table :test #'equal))
         (session (romacs-agent--make :id "w" :harness 'claude :dir "/nonexistent/w" :seq 3 :state 'starting))
         (process (make-pipe-process :name "w" :noquery t)) (deleted nil) (again nil))
    (process-put process 'romacs-agent session)
    (setf (romacs-agent-connection session) process)
    (unwind-protect
        (cl-letf (((symbol-function 'delete-process) (lambda (p) (push p deleted)))
                  ((symbol-function 'run-at-time) (lambda (_time _repeat f &rest args) (push (cons f args) again))))
          (romacs-agent--filter process (list (json-serialize (romacs-mcp--object "attached" 1 "notesOnly" t))))
          (should-not (romacs-agent-connection session))
          (should (equal deleted (list process)))
          (should (eq (caar again) #'romacs-agent--attach))
          (should (eq (romacs-agent-state session) 'starting)))
      (delete-process process))))

(ert-deftest romacs-agent-held-notes-a-note-for-a-removed-session-starts-no-host ()
  ;; A session whose directory was removed is gone: a note for it starts
  ;; no host, which would make its directory again, and is let go.
  (let ((romacs-agent--held-notes (make-hash-table :test #'equal))
        (romacs-agent--launched (make-hash-table :test #'equal))
        (session (romacs-agent--make :id "r" :harness 'claude :dir "/nonexistent/removed" :seq 4 :state 'ended))
        (hosts 0))
    (cl-letf (((symbol-function 'romacs-agent-host-socket) (lambda (_) "/nonexistent/removed.sock"))
              (romacs-agent--notes-host (lambda (_s) (cl-incf hosts))))
      (romacs-agent--note session (romacs-mcp--object "type" "plan"))
      (should (zerop hosts))
      (should (zerop (romacs-agent-held-notes-count))))))

(ert-deftest romacs-agent-held-notes-a-notes-host-is-not-the-session-s-connection ()
  ;; A notes-only host writing a session's notes is its own connection:
  ;; the session has no supervisor attached, and is resumed as one with
  ;; none; its notes go through that host and its records let them go.
  (let* ((romacs-agent--held-notes (make-hash-table :test #'equal))
         (romacs-agent--note-hosts (make-hash-table :test #'equal))
         ;; Detached, left so by a supervisor gone abruptly: the socket
         ;; answering is its notes-only host's.
         (session (romacs-agent--make :id "n" :harness 'claude :dir temporary-file-directory :seq 2 :state 'detached
                                      :host-socket temporary-file-directory))
         (host (make-pipe-process :name "n" :noquery t)) (sent nil) (resumed nil))
    (process-put host 'romacs-agent session)
    (process-put host 'notes-only t)
    (puthash "n" host romacs-agent--note-hosts)
    (puthash "n" (list (romacs-mcp--object "type" "plan" "romacsNote" 1)) romacs-agent--held-notes)
    (unwind-protect
        (cl-letf (((symbol-function 'process-send-string) (lambda (_p text) (push text sent)))
                  ((symbol-function 'romacs-agent--supervisor-listens-p) (lambda (_) t))
                  ((symbol-function 'romacs-agent--resume-now) (lambda (_) (setq resumed t))))
          (romacs-agent--filter host (list (json-serialize (romacs-mcp--object "attached" 1 "notesOnly" t))))
          (should (string-search "\"plan\"" (car sent)))
          (should-not (romacs-agent-connection session))
          (should (eq (romacs-agent-state session) 'detached))
          ;; A second note goes to it at once.
          (romacs-agent--note session (romacs-mcp--object "type" "title"))
          (should (string-search "\"title\"" (car sent)))
          (romacs-agent-resume session)
          (should resumed)
          ;; Its records come back: let go.
          (romacs-agent--filter host (list (json-serialize (romacs-mcp--object "seq" 3 "note" (car (gethash "n" romacs-agent--held-notes))))))
          (should (= (romacs-agent-held-notes-count) 1)))
      (delete-process host))))

(ert-deftest romacs-agent-held-notes-a-notes-host-ended-with-notes-held-is-tried-again ()
  ;; A notes-only host gone with notes still held: another is started a
  ;; moment later, a few times in a row; none once they are written.  One
  ;; written meanwhile keeps a note made since.
  (let* ((romacs-agent--held-notes (make-hash-table :test #'equal))
         (romacs-agent--note-hosts (make-hash-table :test #'equal))
         (romacs-agent--notes-tried (make-hash-table :test #'equal))
         (romacs-agent--notes-retrying (make-hash-table :test #'equal))
         (session (romacs-agent--make :id "t" :harness 'claude :dir temporary-file-directory :seq 1))
         (later nil))
    (puthash "t" (list (romacs-mcp--object "type" "plan" "romacsNote" 1)) romacs-agent--held-notes)
    (cl-letf (((symbol-function 'run-at-time) (lambda (_time _repeat f &rest args) (push (cons f args) later))))
      (dotimes (_ (1+ romacs-agent--notes-tries))
        (romacs-agent--notes-again session)
        (clrhash romacs-agent--notes-retrying))
      (should (= (length later) romacs-agent--notes-tries))
      (remhash "t" romacs-agent--held-notes)
      (romacs-agent--notes-again session)
      (should-not (gethash "t" romacs-agent--notes-tried))
      ;; Written: let go at once, unless a note came meanwhile.
      (let ((host (make-pipe-process :name "t" :noquery t)))
        (unwind-protect
            (progn
              (puthash "t" host romacs-agent--note-hosts)
              (setq later nil)
              (romacs-agent--notes-written session)
              (puthash "t" (list (romacs-mcp--object "type" "title" "romacsNote" 2)) romacs-agent--held-notes)
              (funcall (caar later))
              (should (process-live-p host)))
          (delete-process host))))))

(ert-deftest romacs-agent-held-notes-a-supervisor-gone-before-acknowledging-leaves-no-note-stranded ()
  ;; A launched supervisor that connected and ended before acknowledging
  ;; the attachment, nothing launched after it: no longer awaited, and the
  ;; notes held for it go through a notes-only host.
  (let* ((romacs-agent--held-notes (make-hash-table :test #'equal))
         (romacs-agent--note-hosts (make-hash-table :test #'equal))
         (romacs-agent--launched (make-hash-table :test #'equal))
         (session (romacs-agent--make :id "g" :harness 'claude :dir temporary-file-directory :seq 3 :state 'starting))
         (process (make-pipe-process :name "g" :noquery t)) (hosts 0))
    (process-put process 'romacs-agent session)
    (setf (romacs-agent-connection session) process)
    (puthash "g" t romacs-agent--launched)
    (puthash "g" (list (romacs-mcp--object "type" "plan" "romacsNote" 1)) romacs-agent--held-notes)
    (delete-process process)
    (cl-letf (((symbol-function 'romacs-agent--reattach-later) #'ignore)
              ((symbol-function 'romacs-agent--raise) #'ignore)
              ((symbol-function 'romacs-agent--changed) #'ignore)
              ((symbol-function 'romacs-agent-host-socket) (lambda (_) "/nonexistent/g.sock"))
              (romacs-agent--notes-host (lambda (_s) (cl-incf hosts))))
      (romacs-agent--sentinel process "deleted")
      (should-not (gethash "g" romacs-agent--launched))
      (should (= hosts 1)))))

(ert-deftest romacs-agent-held-notes-a-batch-exit-starts-a-host-for-stranded-notes ()
  ;; Notes held with no host on its way (one that ended before writing
  ;; them): a batch process's exit starts one for them and waits; they are
  ;; saved.
  (let* ((romacs-agent--held-notes (make-hash-table :test #'equal))
         (romacs-agent--note-hosts (make-hash-table :test #'equal))
         (romacs-agent--launched (make-hash-table :test #'equal))
         (romacs-agent--sessions (make-hash-table :test #'equal))
         (dir (make-temp-file "romacs-stranded-" t))
         (session (romacs-agent--make :id "s" :harness 'claude :dir dir :seq 1 :state 'ended)))
    (puthash "s" session romacs-agent--sessions)
    (puthash "s" (list (romacs-mcp--object "type" "plan" "romacsNote" 1)) romacs-agent--held-notes)
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-host-socket) (lambda (_) (expand-file-name "none.sock" dir))))
          (romacs-agent--flush-batch-notes)
          (should (zerop (romacs-agent-held-notes-count))))
      (delete-directory dir t))))

(ert-deftest romacs-agent-held-notes-not-saved-are-named ()
  ;; Notes still held as a batch process ends are named, to be found: in
  ;; the log and the usage log.
  (let ((romacs-agent--held-notes (make-hash-table :test #'equal)) (said nil) (noted nil))
    (puthash "h" (list (romacs-mcp--object "type" "plan")) romacs-agent--held-notes)
    (cl-letf (((symbol-function 'message) (lambda (format &rest args) (push (apply #'format format args) said)))
              ((symbol-function 'romacs-usage-log-note) (lambda (&rest args) (push args noted))))
      (romacs-agent--held-given-up))
    (should (member "romacs-agent: 1 notes of session h not saved: plan" said))
    (should (equal noted '(("agent-notes-not-saved" :session "h" :notes ["plan"]))))))

(provide 'romacs-agent-held-notes-tests)
;;; romacs-agent-held-notes-tests.el ends here
