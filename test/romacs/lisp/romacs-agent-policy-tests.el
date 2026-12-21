;;; romacs-agent-policy-tests.el --- Full permissions: tool calls allowed unasked -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-claude))

(defmacro romacs-agent-policy-tests--with (live &rest body)
  "BODY with `session', registered, its records live when LIVE; `answered'
collects what it answers; timers run at once."
  (declare (indent 1))
  `(let* ((romacs-agent--sessions (make-hash-table :test #'equal))
          ;; A run launched under `allow' (`romacs-agent--run-approval').
          (session (romacs-agent--make :id "p" :harness 'claude :caught-up ,live :state 'running
                                       :driver-state (list :approval 'allow)))
          (answered nil))
     (puthash "p" session romacs-agent--sessions)
     (cl-letf (((symbol-function 'run-at-time) (lambda (_time _repeat f &rest args) (apply f args)))
               ((symbol-function 'romacs-agent-respond) (lambda (_s id allow &rest _) (push (list id allow) answered))))
       ,@body)))

(defun romacs-agent-policy-tests--ask (session id &optional user)
  (puthash id t (romacs-agent-approvals session))
  (romacs-agent--raise session (list :type 'approval :request-id id :tool "Bash" :user user)))

(defmacro romacs-agent-policy-tests--notes (&rest body)
  "BODY with the notes written to records collected in `notes'."
  (declare (indent 0))
  `(let ((notes nil))
     (cl-letf (((symbol-function 'romacs-agent--note) (lambda (_s note) (push note notes))))
       ,@body)))

(defun romacs-agent-policy-tests--run (session approval)
  "SESSION's run as its record says, APPROVAL its note's word or nil."
  (romacs-agent--raise session (car (romacs-agent--record-note-events
                                     (apply #'romacs-mcp--object "type" "run" (and approval (list "approval" approval)))))))

(ert-deftest romacs-agent-policy-allows-a-tool-call-unasked ()
  (romacs-agent-policy-tests--with t
    (let ((romacs-agent-approval-policy 'allow))
      (romacs-agent-policy-tests--ask session "a1")
      (should (equal answered '(("a1" t))))
      ;; Nothing waits on the user meanwhile.
      (should (eq (romacs-agent-state session) 'running))
      ;; What only the user can answer is theirs, and waits for them.
      (romacs-agent-policy-tests--ask session "q1" t)
      (should (equal answered '(("a1" t))))
      (should (eq (romacs-agent-state session) 'waiting-approval))
      ;; A tool call answered meanwhile leaves the question waiting.
      (romacs-agent--raise session '(:type answered :request-id "a1"))
      (should (eq (romacs-agent-state session) 'waiting-approval))
      ;; Its turn ends, unanswered: moot.
      (romacs-agent--raise session '(:type done :seq 9))
      (should-not (romacs-agent-asks session))
      ;; Two calls at once: each answered once.
      (setq answered nil)
      (romacs-agent-policy-tests--ask session "b1")
      (romacs-agent-policy-tests--ask session "b2")
      (should (equal (sort (mapcar #'car answered) #'string<) '("b1" "b2"))))))

(ert-deftest romacs-agent-policy-ask-asks ()
  ;; An editor that asks, on a run launched under `allow': its user is
  ;; asked once the run's hold is in its records, never before, as until
  ;; then another editor reading them may allow the call.  (Before the
  ;; integration review the call was put to the user as it came, and the
  ;; hold followed it: a window in which both could happen.)  On a run
  ;; that asks, at once.
  (romacs-agent-policy-tests--with t
    (romacs-agent-policy-tests--notes
      (let ((romacs-agent-approval-policy 'ask))
        (romacs-agent-policy-tests--ask session "a1")
        (should-not answered)
        (should-not (romacs-agent-asks session))
        (should (eq (romacs-agent-state session) 'running))
        (should (= (length notes) 1))
        (romacs-agent--raise session (car (romacs-agent--record-note-events (car notes))))
        (should (equal (romacs-agent-asks session) '("a1")))
        (should (eq (romacs-agent-state session) 'waiting-approval))
        (romacs-agent-policy-tests--ask session "a2")
        (should (equal (romacs-agent-asks session) '("a2" "a1")))
        (should (= (length notes) 1))
        (should-not answered)))))

(ert-deftest romacs-agent-policy-catching-up-allows-what-waits ()
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent-approval-policy 'allow))
      ;; Met in the replay: nothing written then.
      (romacs-agent-policy-tests--ask session "late")
      (romacs-agent-policy-tests--ask session "question" t)
      (should-not answered)
      ;; Caught up: the tool call still waiting is allowed, the question kept.
      (setf (romacs-agent-caught-up session) t)
      (romacs-agent--allow-tool-calls session)
      (should (equal answered '(("late" t))))
      ;; A copy drawn again, or a policy turned to ask, answers nothing.
      (setq answered nil)
      (let ((copy (romacs-agent--make :id "p" :harness 'claude :caught-up t)))
        (puthash "x" t (romacs-agent-approvals copy))
        (romacs-agent--allow-tool-calls copy))
      (let ((romacs-agent-approval-policy 'ask)) (romacs-agent--allow-tool-calls session))
      (should-not answered)
      ;; An exit takes what waited with it.
      (romacs-agent--raise session '(:type exit :status 0))
      (should-not (romacs-agent-asks session))
      (romacs-agent--allow-tool-calls session)
      (should-not answered))))

;;; Attached again: what its user was asked stays theirs.

(ert-deftest romacs-agent-policy-a-looser-editor-answers-nothing-asked ()
  ;; The case reported: a run launched under `ask', a tool call waiting,
  ;; its editor gone; the next editor's policy is `allow' (as a start with
  ;; -Q had it while that was the default).  Met in the replay or after.
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent-approval-policy 'allow))
      (romacs-agent-policy-tests--run session "ask")
      (romacs-agent-policy-tests--ask session "r1")
      (setf (romacs-agent-caught-up session) t)
      (romacs-agent--allow-tool-calls session)
      (should-not answered)
      (should (member "r1" (romacs-agent-asks session)))
      (should (eq (romacs-agent-doing session) 'waiting))
      (romacs-agent-policy-tests--ask session "r2")
      (should-not answered))))

(ert-deftest romacs-agent-policy-a-stricter-editor-holds-the-run ()
  ;; A run launched under `allow'; an editor that asks holds it, and asks
  ;; its user a tool call: it journals that the run asks, once, and the
  ;; `allow' editor that folds that note answers nothing.  A question
  ;; alone journals nothing: no policy answers one.
  (romacs-agent-policy-tests--with t
    (romacs-agent-policy-tests--notes
      (let ((romacs-agent-approval-policy 'ask))
        (romacs-agent-policy-tests--ask session "q1" t)
        (should-not notes)
        (romacs-agent-policy-tests--ask session "r1")
        (romacs-agent-policy-tests--ask session "r2")
        (should-not answered)
        (should (equal (mapcar (lambda (n) (list (gethash "type" n) (gethash "approval" n))) notes) '(("policy" "ask")))))
      ;; Another editor, `allow', folds the same records.
      (let ((romacs-agent-approval-policy 'allow)
            (next (romacs-agent--make :id "p2" :harness 'claude :caught-up t :state 'running)))
        (puthash "p2" next romacs-agent--sessions)
        (romacs-agent-policy-tests--run next "allow")
        (romacs-agent--raise next (car (romacs-agent--record-note-events (car notes))))
        (romacs-agent-policy-tests--ask next "r3")
        (romacs-agent--allow-tool-calls next)
        (should-not answered)))))

(ert-deftest romacs-agent-policy-a-stricter-editor-catching-up-holds-it ()
  ;; A tool call met in the replay of an editor that asks: held on
  ;; catching up, as it is put to that editor's user.
  (romacs-agent-policy-tests--with nil
    (romacs-agent-policy-tests--notes
      (let ((romacs-agent-approval-policy 'ask))
        (romacs-agent-policy-tests--ask session "r1")
        (should-not notes)
        (should-not (romacs-agent-asks session))
        (setf (romacs-agent-caught-up session) t)
        (romacs-agent--run-hook 'romacs-agent-caught-up-functions session)
        (romacs-agent--run-hook 'romacs-agent-caught-up-functions session)
        (should (= (length notes) 1))
        (should (eq (romacs-agent--policy session) 'ask))
        (should-not (romacs-agent-asks session))
        (romacs-agent--raise session (car (romacs-agent--record-note-events (car notes))))
        (should (equal (romacs-agent-asks session) '("r1")))))))

(ert-deftest romacs-agent-policy-the-records-say-the-run-s-policy ()
  ;; A run's note says its policy; none, or another word, asks; a `policy'
  ;; note makes it ask and never looser.
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent-approval-policy 'allow))
      (dolist (case '(("allow" . allow) ("ask" . ask) (nil . ask) ("yes" . ask) ("ALLOW" . ask)))
        (romacs-agent-policy-tests--run session (car case))
        (should (eq (romacs-agent--policy session) (cdr case))))
      (romacs-agent-policy-tests--run session "allow")
      (dolist (word '("allow" "yes" nil))
        (romacs-agent--raise session (car (romacs-agent--record-note-events
                                           (apply #'romacs-mcp--object "type" "policy" (and word (list "approval" word))))))
        (should (eq (romacs-agent--policy session) 'allow)))
      (romacs-agent--raise session (car (romacs-agent--record-note-events (romacs-mcp--object "type" "policy" "approval" "ask"))))
      (should (eq (romacs-agent--policy session) 'ask))
      ;; The next run says its own.
      (romacs-agent-policy-tests--run session "allow")
      (should (eq (romacs-agent--policy session) 'allow)))))

(ert-deftest romacs-agent-policy-a-launch-asks-while-a-turn-is-unfinished ()
  ;; A run launched now has its editor's policy, but asks while the last
  ;; turn is unfinished under a run that did not say `allow': resumed, its
  ;; harness may ask again what its user was asked.
  (let ((session (romacs-agent--make :id "l" :harness 'claude)))
    (cl-flet ((launched (editor run input completed)
                (let ((romacs-agent-approval-policy editor))
                  (setf (romacs-agent-driver-state session) (and run (list :approval run))
                        (romacs-agent-input-seq session) input (romacs-agent-completed-seq session) completed)
                  (romacs-agent--run-approval session))))
      (should (eq (launched 'allow nil 0 0) 'allow))
      (should (eq (launched 'allow 'ask 4 4) 'allow))
      (should (eq (launched 'allow 'ask 5 4) 'ask))
      (should (eq (launched 'allow nil 5 4) 'ask))
      (should (eq (launched 'allow 'allow 5 4) 'allow))
      (should (eq (launched 'ask 'allow 0 0) 'ask))
      (should (eq (launched 'something-else nil 0 0) 'ask)))
    (let ((romacs-agent-approval-policy 'allow))
      (setf (romacs-agent-driver-state session) nil (romacs-agent-input-seq session) 0 (romacs-agent-completed-seq session) 0)
      (cl-letf (((symbol-function 'romacs-agent--home-stamp) #'ignore))
        (should (equal (gethash "approval" (json-parse-string (romacs-agent--run-note session))) "allow"))))))

(ert-deftest romacs-agent-policy-an-answer-counts-once ()
  ;; A request is answered once, by whoever answers first: again, an id no
  ;; longer waiting, or a second approval event for it, writes nothing
  ;; more, and the other request still waits on its user.
  (let* ((romacs-agent--sessions (make-hash-table :test #'equal))
         (session (romacs-agent--make :id "o" :harness 'claude :caught-up t :state 'running
                                      :driver-state (list :approval 'allow)))
         (lines nil))
    (puthash "o" session romacs-agent--sessions)
    (dolist (id '("r1" "r2"))
      (puthash id (romacs-mcp--object "tool_name" "Bash" "input" (romacs-mcp--object)) (romacs-agent-approvals session)))
    (cl-letf (((symbol-function 'romacs-agent--line) (lambda (_s line) (push line lines)))
              ((symbol-function 'romacs-agent--note) #'ignore)
              ((symbol-function 'run-at-time) (lambda (_time _repeat f &rest args) (apply f args))))
      (romacs-agent-respond session "r1" t nil 'user)
      (should (= (length lines) 1))
      (should-error (romacs-agent-respond session "r1" t nil 'user) :type 'user-error)
      (should-error (romacs-agent-respond session "gone" t nil 'user) :type 'user-error)
      ;; The policy meets the same request again: nothing more is written.
      (let ((romacs-agent-approval-policy 'allow))
        (romacs-agent--raise session (list :type 'approval :request-id "r1" :tool "Bash")))
      (should (= (length lines) 1))
      ;; Under `ask' the other one waits on its user.
      (let ((romacs-agent-approval-policy 'ask))
        (romacs-agent--allow-tool-calls session))
      (should (= (length lines) 1))
      (should (gethash "r2" (romacs-agent-approvals session))))))

(ert-deftest romacs-agent-policy-a-replay-answers-nothing-again ()
  ;; A replay of a request and its answer allows nothing, nor does
  ;; catching up after it.
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent-approval-policy 'allow))
      (romacs-agent-policy-tests--ask session "r1")
      (remhash "r1" (romacs-agent-approvals session))
      (romacs-agent--raise session '(:type answered :request-id "r1"))
      (setf (romacs-agent-caught-up session) t)
      (romacs-agent--allow-tool-calls session)
      (should-not answered)
      (should-not (romacs-agent-asks session)))))

(ert-deftest romacs-agent-policy-claude-marks-what-is-the-user-s ()
  (let ((session (romacs-agent--make :id "c" :harness 'claude :tools (make-hash-table :test #'equal)
                                     :streamed (make-hash-table :test #'equal)))
        (ask (lambda (tool)
               (romacs-mcp--object "type" "control_request" "request_id" tool
                                   "request" (romacs-mcp--object "subtype" "can_use_tool" "tool_name" tool
                                                                 "input" (romacs-mcp--object))))))
    (should-not (plist-get (car (romacs-agent--decode-driver-record session 'out (funcall ask "Bash"))) :user))
    (should (plist-get (cl-find 'approval (romacs-agent--decode-driver-record session 'out (funcall ask "ExitPlanMode"))
                                :key (lambda (e) (plist-get e :type)))
                       :user))
    (should (plist-get (car (romacs-agent--decode-driver-record session 'out (funcall ask "AskUserQuestion"))) :user))))

(ert-deftest romacs-agent-policy-a-ring-turn-cut-off-stays-unfinished ()
  ;; A detached ring host's session whose supervisor is gone (signed out,
  ;; crashed) is read back from its `status.json' alone: a turn its host
  ;; began and did not end is unfinished, as a journal's prompt would say,
  ;; so a run an `allow' editor resumes on it asks.
  (let* ((dir (file-name-as-directory (make-temp-file "romacs-ring-" t)))
         (session (romacs-agent--make :id "g" :harness 'codex :dir dir)))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent--supervisor-listens-p) #'ignore)
                  ((symbol-function 'romacs-agent--host-pid-gone-p) (lambda (_) t))
                  ((symbol-function 'romacs-agent--unsupervised) #'ignore))
          (with-temp-file (expand-file-name "host.json" dir) (insert "{\"ring\":true}"))
          (cl-flet ((resumed (turn done)
                      (with-temp-file (expand-file-name "status.json" dir)
                        (insert (format "{\"state\":\"ask\",\"seq\":9,\"turnSeq\":%s,\"doneSeq\":%d,\"turns\":2}"
                                        turn done)))
                      (setf (romacs-agent-input-seq session) nil (romacs-agent-completed-seq session) 0
                            (romacs-agent-done-seq session) 0 (romacs-agent-driver-state session) nil)
                      (romacs-agent--load-rest session (make-hash-table :test #'equal))
                      (let ((romacs-agent-approval-policy 'allow)) (romacs-agent--run-approval session))))
            (should (eq (resumed 7 4) 'ask))
            (should (eq (romacs-agent-state session) 'ended))
            (should (eq (resumed 3 4) 'allow))
            (should (eq (resumed "null" 4) 'allow))))
      (delete-directory dir t))))

(ert-deftest romacs-agent-policy-a-run-that-asks-asks-at-once ()
  ;; A run its records say asks: its calls are put to the user as they come,
  ;; whatever the editor, and no hold is written.
  (romacs-agent-policy-tests--with t
    (romacs-agent-policy-tests--notes
      (dolist (policy '(ask allow))
        (let ((romacs-agent-approval-policy policy))
          (romacs-agent-policy-tests--run session "ask")
          (romacs-agent-policy-tests--ask session (symbol-name policy))
          (should (equal (romacs-agent-asks session) (list (symbol-name policy))))
          (romacs-agent--raise session '(:type done :seq 9))))
      (should-not notes)
      (should-not answered))))

(ert-deftest romacs-agent-policy-a-hold-never-recorded-asked-no-one ()
  ;; Gate D's window: the editor that asks is gone (killed, its attachment
  ;; taken) before its hold is in the records.  It asked its user nothing,
  ;; so the `allow' editor attached next allows the call by the run's own
  ;; policy, and no call a user was shown is answered by a policy.
  (romacs-agent-policy-tests--with t
    (romacs-agent-policy-tests--notes
      (let ((romacs-agent-approval-policy 'ask))
        (romacs-agent-policy-tests--ask session "r1")
        (should (= (length notes) 1))
        (should-not (romacs-agent-asks session))
        (should-not (eq (romacs-agent-state session) 'waiting-approval)))
      (let ((romacs-agent-approval-policy 'allow)
            (next (romacs-agent--make :id "p2" :harness 'claude :state 'running)))
        (puthash "p2" next romacs-agent--sessions)
        (romacs-agent-policy-tests--run next "allow")
        (romacs-agent-policy-tests--ask next "r1")
        (setf (romacs-agent-caught-up next) t)
        (romacs-agent--allow-tool-calls next)
        (should (equal answered '(("r1" t))))))))

(ert-deftest romacs-agent-policy-a-hold-after-its-call-puts-it-to-the-user ()
  ;; M3: a hold is recorded after the call it was made for.  An `allow'
  ;; editor folding both puts that call to its user, once, and allows
  ;; nothing; a question met before it stays asked.
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent-approval-policy 'allow)
          (hold (car (romacs-agent--record-note-events (romacs-mcp--object "type" "policy" "approval" "ask")))))
      (romacs-agent-policy-tests--run session "allow")
      (romacs-agent-policy-tests--ask session "r1")
      (romacs-agent-policy-tests--ask session "q1" t)
      (should (equal (romacs-agent-asks session) '("q1")))
      (romacs-agent--raise session hold)
      (should (equal (romacs-agent-asks session) '("r1" "q1")))
      (should (eq (romacs-agent-state session) 'waiting-approval))
      (romacs-agent--raise session hold)
      (should (equal (romacs-agent-asks session) '("r1" "q1")))
      (setf (romacs-agent-caught-up session) t)
      (romacs-agent--allow-tool-calls session)
      (should-not answered))))

(ert-deftest romacs-agent-policy-a-late-hold-asks-nothing-answered ()
  ;; The hold's record comes back after its call was answered (by the
  ;; editor attached meanwhile): nothing is put to the user.
  (romacs-agent-policy-tests--with t
    (romacs-agent-policy-tests--notes
      (let ((romacs-agent-approval-policy 'ask))
        (romacs-agent-policy-tests--ask session "r1")
        (romacs-agent--raise session (romacs-agent--apply-record-event session '(:type answered :request-id "r1")))
        (romacs-agent--raise session (car (romacs-agent--record-note-events (car notes))))
        (should-not (romacs-agent-asks session))
        (should-not answered)))))

(ert-deftest romacs-agent-policy-a-hold-not-written-asks-no-one-yet ()
  ;; A hold refused (detached: another editor may be attached) is asked of
  ;; no one here first, nor answered by a policy: it is made again on
  ;; catching up, and its call is asked once its record comes back.  One
  ;; whose write failed is kept, sent again through the next attachment.
  (romacs-agent-policy-tests--with t
    (let ((romacs-agent-approval-policy 'ask) (inhibit-message t) (notes nil))
      (cl-letf (((symbol-function 'romacs-agent--note) (lambda (&rest _) (error "Detached"))))
        (romacs-agent-policy-tests--ask session "r1")
        (should-not (romacs-agent-asks session))
        (should-not (romacs-agent--user-answers-p session "r1"))
        (should-not (plist-get (romacs-agent-driver-state session) :holding))
        (romacs-agent--allow-tool-calls session))
      (cl-letf (((symbol-function 'romacs-agent--note) (lambda (_s note) (push note notes))))
        (romacs-agent--run-hook 'romacs-agent-caught-up-functions session)
        (should (= (length notes) 1))
        (should-not (romacs-agent-asks session))
        (romacs-agent--raise session (car (romacs-agent--record-note-events (car notes))))
        (should (equal (romacs-agent-asks session) '("r1"))))
      (should-not answered)))
  (romacs-agent-policy-tests--with t
    (let ((romacs-agent-approval-policy 'ask) (inhibit-message t) (romacs-agent--held-notes (make-hash-table :test #'equal)))
      (cl-letf (((symbol-function 'romacs-agent--note)
                 (lambda (s note) (puthash (romacs-agent-id s) (list note) romacs-agent--held-notes) (error "Broken pipe"))))
        (romacs-agent-policy-tests--ask session "r1")
        (should (plist-get (romacs-agent-driver-state session) :holding))
        (should-not (romacs-agent-asks session))))))

(ert-deftest romacs-agent-policy-a-hold-holds-its-own-run-alone ()
  ;; A hold names its run: one of another run tightens nothing (an old run's
  ;; note sent late); one naming none, or this run, does.
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent-approval-policy 'allow))
      (dolist (case '((4 . allow) (5 . ask)))
        (romacs-agent--raise session (append (car (romacs-agent--record-note-events
                                                    (romacs-mcp--object "type" "run" "approval" "allow")))
                                             '(:seq 5)))
        (romacs-agent--raise session (car (romacs-agent--record-note-events
                                           (romacs-mcp--object "type" "policy" "approval" "ask" "run" (car case)))))
        (should (eq (romacs-agent--policy session) (cdr case)))))))

(ert-deftest romacs-agent-policy-a-hold-asks-only-what-still-waits ()
  ;; A call whose answer is on its way is not asked by a hold.  (A turn's
  ;; state no longer decides: the follow-up review found it inconsistent
  ;; with what the chat and the summary show of the same calls.)
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent-approval-policy 'allow)
          (hold (car (romacs-agent--record-note-events (romacs-mcp--object "type" "policy" "approval" "ask")))))
      (romacs-agent-policy-tests--run session "allow")
      (romacs-agent-policy-tests--ask session "r1")
      (romacs-agent-policy-tests--ask session "r2")
      (setf (romacs-agent-driver-state session) (plist-put (romacs-agent-driver-state session) :answered '("r1")))
      (romacs-agent--raise session hold)
      (should (equal (romacs-agent-asks session) '("r2"))))))

(ert-deftest romacs-agent-policy-a-hold-tells-the-parent-what-it-asks ()
  ;; A task's call put to its user by the run's hold is told to its parent
  ;; agent as one asked as it came; a replay's tells no one.
  (dolist (live '(t nil))
    (romacs-agent-policy-tests--with live
      (let ((told 0))
        (cl-letf (((symbol-function 'romacs-agent-tools--ask-parent-pending) (lambda (_s) (cl-incf told))))
          (romacs-agent--raise session '(:type approval-held :approval ask)))
        (should (= told (if live 1 0)))))))

(ert-deftest romacs-agent-policy-an-earlier-run-s-hold-is-let-go ()
  ;; A hold held for an earlier run, written late, would take this run's
  ;; hold's place in its supervisor's replay: let go as a run starts.  A
  ;; replay that folds an older run first keeps a later run's.
  (romacs-agent-policy-tests--with nil
    (let ((romacs-agent--held-notes (make-hash-table :test #'equal))
          (hold (lambda (run) (romacs-mcp--object "type" "policy" "approval" "ask" "run" run)))
          (start (lambda (seq) (romacs-agent--raise session (append (car (romacs-agent--record-note-events
                                                                          (romacs-mcp--object "type" "run" "approval" "allow")))
                                                                     (list :seq seq))))))
      (puthash "p" (list (funcall hold 3) (funcall hold 7)) romacs-agent--held-notes)
      (funcall start 2)
      (should (= (length (gethash "p" romacs-agent--held-notes)) 2))
      (funcall start 7)
      (should (equal (mapcar (lambda (n) (gethash "run" n)) (gethash "p" romacs-agent--held-notes)) '(7)))
      (should (romacs-agent--policy-held-p session))
      (funcall start 9)
      (should-not (gethash "p" romacs-agent--held-notes))
      (should-not (romacs-agent--policy-held-p session)))))

(ert-deftest romacs-agent-policy-a-held-back-call-is-answered-by-no-one ()
  ;; Not by a parent agent naming its id: it is no agent's yet (its user,
  ;; who may answer anything of the session's, is not refused).
  (let ((session (romacs-agent--make :id "h" :harness 'claude :state 'running :caught-up t
                                     :driver-state (list :approval 'allow)))
        (romacs-agent-approval-policy 'ask))
    (puthash "r1" t (romacs-agent-approvals session))
    (should (romacs-agent--held-back-p session "r1"))
    ;; Nor does it count as waiting on one.
    (should (eql 0 (romacs-agent--waiting-count session)))
    (should-error (romacs-agent-respond session "r1" t nil 'agent) :type 'user-error)
    (should-error (romacs-agent-respond session "r1" t nil (list :kind 'agent)) :type 'user-error)))

(provide 'romacs-agent-policy-tests)
;;; romacs-agent-policy-tests.el ends here
