;;; romacs-agent-header-tests.el --- A chat hands display values -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; A chat's header is a string its session's setters refresh, and its
;; composer's overlay is written only where it changes: display is handed
;; values, and a value that reads the same is not handed again.

;;; Code:
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

;; Loading romacs-agent installs romacs-agent-tools: the endpoint's
;; registrations are left as they were.
(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-claude)
  (require 'romacs-agent-codex)
  (require 'romacs-agent-ui))

(defconst romacs-agent-header-tests--id "11111111-2222-4333-8444-555555555555")

(ert-deftest romacs-agent-header-watch-words-have-the-unit-on-hover ()
  (let* ((romacs-agent-glyphs nil)
         (unit "forge-queued-heavy-process-path-quitfix2.service")
         (header (romacs-agent-ui--header-text (list :harness 'claude :state 'watching :unit unit)))
         (label "waiting: process path quitfix2")
         (at (string-search label header)))
    (should at)
    (should-not (string-search unit header))
    (should (string-search unit (get-text-property at 'help-echo header)))))

(ert-deftest romacs-agent-header-parent-worker-hover-has-the-unit ()
  (let* ((romacs-agent-glyphs nil)
         (romacs-agent-watch--watches (make-hash-table :test #'equal))
         (unit "forge-watch-20261130T123602-tf-autorevert-10bc5cb2-9e9627308a.service")
         (child (romacs-agent--make :id "child" :title "Worker" :harness 'claude :state 'idle
                                    :options '(:parent "parent"))))
    (puthash "child" (list (list :unit unit)) romacs-agent-watch--watches)
    (let* ((workers (romacs-agent-ui--workers-summary (list (romacs-agent-ui--child-row child))))
           (header (romacs-agent-ui--header-text (list :harness 'claude :state 'waiting :workers workers)))
           (at (string-search workers header)))
      (should at)
      (should (equal (get-text-property at 'help-echo header)
                     (concat "Worker: waiting: landing of tf-autorevert · " unit))))))

(defmacro romacs-agent-header-tests--with (&rest body)
  "BODY in the chat of `session', registered and live, its header made;
`written' counts what is written to display from then on: the header's
string, an overlay."
  (declare (indent 0))
  `(let* ((romacs-agent-glyphs nil)
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--children (make-hash-table :test #'equal))
          (romacs-agent-ui--children-changed (make-hash-table :test #'eq))
          (romacs-agent-ui--children-timer nil)
          (romacs-agent-ui--announced (make-hash-table :test #'eq :weakness 'key))
          (session (romacs-agent--make :id romacs-agent-header-tests--id :harness 'claude :provider "claude" :state 'idle :caught-up t
                                       :model "claude-opus-5-5" :permission-mode "bypassPermissions"
                                       :options (list :effort "high")
                                       :context-used 440000 :context-window 1000000
                                       :tools (make-hash-table :test #'equal)
                                       :streamed (make-hash-table :test #'equal)))
          ;; No temporary buffer: one of those runs no `kill-buffer-hook'.
          (chat (generate-new-buffer "*romacs-agent-header-tests*"))
          (written 0))
     (puthash romacs-agent-header-tests--id session romacs-agent--sessions)
     (cl-letf* ((put (symbol-function 'overlay-put)) (move (symbol-function 'move-overlay))
                (update (symbol-function 'force-mode-line-update))
                ((symbol-function 'overlay-put) (lambda (&rest args) (cl-incf written) (apply put args)))
                ((symbol-function 'move-overlay) (lambda (&rest args) (cl-incf written) (apply move args)))
                ((symbol-function 'force-mode-line-update)
                 (lambda (&rest args) (cl-incf written) (apply update args)))
                ((symbol-function 'romacs-agent--manifest-put) #'ignore)
                ((symbol-function 'romacs-agent--note) #'ignore)
                ((symbol-function 'romacs-agent-ui--dashboard-changed) #'ignore))
       (unwind-protect
           (with-current-buffer chat
             (romacs-agent-log-mode)
             (setq romacs-agent-log--session session romacs-agent-ui--session session
                   romacs-agent-log--end (point-min-marker) romacs-agent-log--input (point-min-marker))
             (set-marker-insertion-type romacs-agent-log--end t)
             (puthash romacs-agent-header-tests--id chat romacs-agent-log--chats)
             (romacs-agent-ui--header-refresh session)
             ;; Its views know its state, as a chat's do once it is shown.
             (romacs-agent-ui--announce session)
             (setq written 0)
             ,@body)
         ;; A batch a test started runs with it, never after it.
         (when (timerp romacs-agent-ui--children-timer) (cancel-timer romacs-agent-ui--children-timer))
         (remhash romacs-agent-header-tests--id romacs-agent-log--chats)
         (when (buffer-live-p chat) (kill-buffer chat))))))

;; What runs before a redisplay: a batch session has no host to run it.
(unless (fboundp 'romacs--run-window-change-functions)
  (load (expand-file-name "../vm/window-change.el" (file-name-directory (locate-library "romacs-agent.el"))) nil t))

(defun romacs-agent-header-tests--header ()
  "The chat's header as its buffer hands it to display."
  (should (stringp header-line-format))
  (substring-no-properties header-line-format))

(ert-deftest romacs-agent-header-of-a-transcript-follows-glyphs ()
  ;; A transcript's view has a session no one records: its header is made
  ;; again with the others' when what draws a glyph changes.
  (require 'romacs-agent-history)
  (let ((romacs-agent-glyphs nil)
        (romacs-agent--sessions (make-hash-table :test #'equal))
        (file (make-temp-file "romacs-header-" nil ".jsonl")) (buffer nil))
    (unwind-protect
        (save-window-excursion
          (setq buffer (romacs-agent-history-open
                        (list :path file :title "h" :harness 'claude :provider "claude" :id "h1" :cwd "/")))
          (with-current-buffer buffer
            (should (string-search "  History" (romacs-agent-header-tests--header)))
            (cl-letf (((symbol-function 'char-displayable-p) (lambda (_) t)))
              (unwind-protect
                  (progn (customize-set-variable 'romacs-agent-glyphs t)
                         (should (string-search "  📜" (romacs-agent-header-tests--header))))
                (customize-set-variable 'romacs-agent-glyphs nil)))
            (should (string-search "  History" (romacs-agent-header-tests--header)))))
      (when (buffer-live-p buffer) (kill-buffer buffer))
      (delete-file file))))

(ert-deftest romacs-agent-header-is-a-string ()
  ;; No form: showing the header runs no Lisp, and its `%' is said literally.
  (romacs-agent-header-tests--with
    (should (equal (romacs-agent-header-tests--header)
                   (concat (romacs-agent-ui--harness-icon 'claude) "  opus-5-5 high  bypass  44%%")))
    ;; Its faces are its own text properties.
    (should (eq (get-text-property (string-search "44" header-line-format) 'face header-line-format)
                'romacs-agent-context))
    (should (eq (get-text-property (string-search "opus" header-line-format) 'face header-line-format)
                'romacs-agent-model))
    (should (eq (get-text-property (string-search "bypass" header-line-format) 'face header-line-format)
                'romacs-agent-mode-bypass))))

(ert-deftest romacs-agent-header-follows-each-event ()
  (romacs-agent-header-tests--with
    (cl-flet ((raise (&rest event) (romacs-agent--raise session event))
              (shows (text) (string-search text (romacs-agent-header-tests--header))))
      ;; Its model, and that it runs.
      (raise :type 'session :model "claude-fable-5-2")
      (should (shows "  fable-5-2 high  "))
      (should (shows "  Working"))
      ;; How full its context is.
      (raise :type 'usage :context-used 500000)
      (should (shows "  50%%"))
      ;; Its permission mode.
      (raise :type 'mode :permission-mode "acceptEdits")
      (should (shows "  edits  "))
      ;; Its state, in the board's words: waiting for the user, then a
      ;; turn's end, failed, while no one has seen it.
      (raise :type 'approval :request-id "r1" :tool "Bash" :user t)
      (should (shows "  Needs approval"))
      (raise :type 'answered :request-id "r1" :behavior "allow")
      (should (shows "  Working"))
      (raise :type 'done :text "over" :error t :seq 5)
      (should (shows "  Failed"))
      ;; An unseen failure outranks the next turn's work.
      (raise :type 'input :text "again" :time 10.0 :seq 6)
      (should (shows "  Failed"))
      (raise :type 'done :text "over" :seq 7)
      (should (shows "  Completed"))
      ;; Seen, it says nothing more: no event of its harness says so.
      (romacs-agent-mark-seen session)
      (should-not (shows "Completed"))
      (should (string-suffix-p "50%%" (romacs-agent-header-tests--header)))
      ;; The model a selection put in effect.
      (raise :type 'selection :from '(:model "claude-fable-5-2") :to '(:model "claude-sonnet-5-5"))
      (should (shows "  sonnet-5-5 high")))))

(ert-deftest romacs-agent-header-follows-what-no-event-says ()
  (romacs-agent-header-tests--with
    (cl-flet ((shows (text) (string-search text (romacs-agent-header-tests--header))))
      ;; Its options: an effort, plan mode and back.
      (romacs-agent--set-options session '(:effort "max"))
      (should (shows "  opus-5-5 max  "))
      (romacs-agent-set-plan session t)
      (should (shows "  plan  "))
      (romacs-agent-set-plan session nil)
      (should-not (shows "plan"))
      (should (shows "  bypass  "))
      ;; A selection waiting for its turn's end, then in effect.
      (romacs-agent--raise session (list :type 'input :text "go" :time 1.0))
      (romacs-agent-select session "claude-sonnet-5-5" "low")
      (should (shows "  → claude-sonnet-5-5 · low  "))
      (romacs-agent--raise session (list :type 'done :text "over"))
      (romacs-agent--settle session)
      (should-not (shows "→"))
      (should (shows " low  "))
      ;; A transcript's facts, where the session has none of its own.
      (setf (romacs-agent-context-used session) nil)
      (require 'romacs-agent-history)
      (romacs-agent-history--keep-facts session '(:context-used 900000))
      (should (shows "  90%%")))))

(ert-deftest romacs-agent-header-follows-the-harness-coming-and-going ()
  ;; A session's state set where no event says so: a turn launched, the
  ;; startup over, the connection gone, a resume, a restart for a selection.
  (romacs-agent-header-tests--with
    (let ((dir (make-temp-file "romacs-header-" t)) (live nil))
      (setf (romacs-agent-dir session) dir
            ;; No such socket, and a name short enough to be one.
            (romacs-agent-host-socket session) "/nonexistent/romacs-agent.sock")
      ;; A supervisor ran it once: its journal is there.
      (write-region "" nil (expand-file-name "journal.jsonl" dir) nil 'silent)
      (unwind-protect
          (cl-letf (((symbol-function 'romacs-agent--check-config-dir) #'ignore)
                    ((symbol-function 'romacs-agent--check-companions) #'ignore)
                    ((symbol-function 'romacs-agent--launch) #'ignore)
                    ((symbol-function 'romacs-agent--refork) #'ignore)
                    ((symbol-function 'romacs-agent--drop-relays) #'ignore)
                    ((symbol-function 'romacs-agent--caught-up-p) #'ignore)
                    ((symbol-function 'romacs-agent--stop-then) (lambda (_session then) (funcall then)))
                    ((symbol-function 'process-live-p) (lambda (_) live)))
            (cl-flet ((shows (text) (string-search text (romacs-agent-header-tests--header))))
              ;; A turn launched: starting.
              (should-not (shows "Working"))
              (cl-letf (((symbol-function 'romacs-agent--attach) #'ignore))
                (romacs-agent--turn session "go"))
              (should (shows "  Working"))
              ;; No supervisor to attach to: detached.
              (romacs-agent--attach session 0)
              (should (shows "  Detached"))
              ;; Resumed: starting.
              (cl-letf (((symbol-function 'romacs-agent--attach) #'ignore))
                (romacs-agent-resume session))
              (should (shows "  Working"))
              ;; Its startup over with no turn to take up: idle.
              (setq live t)
              (setf (romacs-agent-caught-up session) t)
              (cl-letf (((symbol-function 'romacs-agent--harness-get)
                         (lambda (_session key) (and (eq key :next) (lambda (_) :ready)))))
                (romacs-agent--step session))
              (should-not (shows "Working"))
              ;; Its connection gone.
              (setq live nil)
              (let ((process (make-pipe-process :name "romacs-agent-header-tests" :noquery t)))
                (delete-process process)
                (process-put process 'romacs-agent session)
                (setf (romacs-agent-connection session) process)
                (romacs-agent--sentinel process "finished\n"))
              (should (shows "  Detached"))
              ;; Stopped here, its supervisor not answering: ended, which
              ;; no event says.
              (write-region "" nil (expand-file-name "stopped" dir) nil 'silent)
              (romacs-agent--attach session 0)
              (should (shows "  Ended"))
              (delete-file (expand-file-name "stopped" dir))
              ;; No journal: its supervisor never started, a failure no one
              ;; has seen yet, which outranks saying it never started.
              (delete-file (expand-file-name "journal.jsonl" dir))
              (romacs-agent--attach session 0)
              (should (shows "  Failed"))
              (should (eq (romacs-agent-state session) 'unstarted))
              ;; A selection its harness is restarted for: waiting, then in
              ;; effect and the harness resuming, then nothing waiting.
              (setf (romacs-agent-pending-selection session)
                    (list :state 'armed :model "claude-sonnet-5-5" :effort "low"))
              (cl-letf (((symbol-function 'romacs-agent-resume) #'ignore))
                (romacs-agent--restart session))
              (should (shows " low  bypass  → harness's own"))
              (romacs-agent--settle session)
              (should-not (shows "→"))))
        (delete-directory dir t)))))

(ert-deftest romacs-agent-header-follows-its-workers-and-glyphs ()
  (romacs-agent-header-tests--with
    (let ((child (romacs-agent--make :id "c" :harness 'codex :provider "codex" :title "task" :state 'running
                                     :options (list :parent romacs-agent-header-tests--id))))
      (puthash "c" child romacs-agent--sessions)
      (romacs-agent--index child)
      ;; Its workers' line, made at the end of a batch of their events.
      (romacs-agent-ui--children-changed session)
      (should (timerp romacs-agent-ui--children-timer))
      (cancel-timer romacs-agent-ui--children-timer)
      (romacs-agent-ui--children-flush)
      ;; Idle while a worker works: it waits on its workers.
      (should (string-search "  Waiting on its workers  " (romacs-agent-header-tests--header)))
      (should (string-search "  1 threads live  " (romacs-agent-header-tests--header)))
      ;; Glyphs turned on: the line and the state are said by them.
      (setf (romacs-agent-state session) 'running)
      (cl-letf (((symbol-function 'char-displayable-p) (lambda (_) t))
                ((symbol-function 'romacs-agent-sessions) (lambda () (list session))))
        (unwind-protect
            (progn (customize-set-variable 'romacs-agent-glyphs t)
                   (should (string-suffix-p "  🛠️  opus-5-5 high  bypass  🧵1  44%%" (romacs-agent-header-tests--header))))
          (customize-set-variable 'romacs-agent-glyphs nil))
        (should (string-suffix-p "  Working  opus-5-5 high  bypass  1 threads live  44%%" (romacs-agent-header-tests--header))))
      ;; A font set that cannot draw the harness's icon: its name.
      (cl-letf (((symbol-function 'char-displayable-p) #'ignore)
                ((symbol-function 'romacs-agent-sessions) (lambda () (list session))))
        (run-hooks 'after-setting-font-hook)
        (should (string-prefix-p "claude  " (romacs-agent-header-tests--header)))))))

(ert-deftest romacs-agent-changed-moves-views-only-with-the-state ()
  ;; A write no harness event says is a `changed' event: the chat's header
  ;; follows it, and the board's batch (rows, status bar, the board) runs
  ;; only when the session's state key moved.
  (romacs-agent-header-tests--with
    (cl-flet ((flush () (when (timerp romacs-agent-ui--children-timer)
                          (cancel-timer romacs-agent-ui--children-timer)
                          (romacs-agent-ui--children-flush))))
      (romacs-agent--raise session (list :type 'done :text "over" :seq 3))
      (flush)
      (should (string-search "  Completed  " (romacs-agent-header-tests--header)))
      ;; An option changes no state: the header follows, the views do not.
      (romacs-agent--set-options session '(:effort "max"))
      (should (string-search " max  " (romacs-agent-header-tests--header)))
      (should-not romacs-agent-ui--children-timer)
      ;; Seen, its state moves from completed to idle: the views follow.
      (romacs-agent-mark-seen session)
      (should-not (string-search "Completed" (romacs-agent-header-tests--header)))
      (should (timerp romacs-agent-ui--children-timer))
      (flush))))

(ert-deftest romacs-agent-header-refreshes-a-workers-tooltip-without-a-count-change ()
  (romacs-agent-header-tests--with
    (let ((worker "First worker"))
      (cl-letf (((symbol-function 'romacs-agent-children-summary)
                 (lambda (_) (propertize "Workers" 'help-echo worker))))
        (romacs-agent-ui--header-refresh session)
        (should (equal (get-text-property (string-search "Workers" header-line-format) 'help-echo header-line-format)
                       "First worker"))
        (setq worker "Next worker")
        (romacs-agent-ui--header-refresh session)
        (should (equal (get-text-property (string-search "Workers" header-line-format) 'help-echo header-line-format)
                       "Next worker"))))))

(ert-deftest romacs-agent-header-unchanged-is-not-written ()
  (romacs-agent-header-tests--with
    (let ((shown header-line-format))
      ;; Events that change nothing the header reads: a streamed delta, a
      ;; token count inside the same percent, a selection's bookkeeping.
      (romacs-agent--raise session (list :type 'usage :context-used 441000))
      (romacs-agent--raise session (list :type 'status :text "requesting"))
      (romacs-agent--changed session)
      (romacs-agent-ui--header-refresh session)
      (should (eq header-line-format shown))
      (should (= written 0))
      ;; Its views were told its state already: the board's batch waits on nothing.
      (should-not (timerp romacs-agent-ui--children-timer))
      ;; Made again, it reads the same: not written.
      (setq romacs-agent-log--header-made nil)
      (romacs-agent-ui--header-refresh session)
      (should (eq header-line-format shown))
      (should (= written 0))
      ;; A copy a journal is replayed into is not the chat's session.
      (let ((scratch (romacs-agent--scratch session)))
        (setf (romacs-agent-state scratch) 'running)
        (romacs-agent--changed scratch)
        (should (eq header-line-format shown)))
      ;; A change is written once.
      (romacs-agent--raise session (list :type 'usage :context-used 600000))
      (should-not (eq header-line-format shown))
      (should (= written 1)))))

(ert-deftest romacs-agent-header-is-one-line-for-every-window ()
  ;; Nothing of the header is a window's: two windows of one chat, one too
  ;; narrow for it, are handed the same string, which display clips where
  ;; each ends.  So what matters most comes first: the state, then the model.
  (romacs-agent-header-tests--with
    (romacs-agent--raise session (list :type 'input :text "go" :time (float-time)))
    (romacs-agent--raise session (list :type 'mode :permission-mode "acceptEdits"))
    ;; Then the chat's own: how long the turn has run, and how to stop it.
    (should (string-prefix-p (concat (romacs-agent-ui--harness-icon 'claude) "  Working  opus-5-5 high  edits  44%%  ")
                             (romacs-agent-header-tests--header)))
    (save-window-excursion
      (delete-other-windows)
      (switch-to-buffer chat)
      (let* ((wide (selected-window))
             (narrow (split-window wide (- (window-total-width wide) 14) t)))
        (should (< (window-body-width narrow) (string-width header-line-format) (window-body-width wide)))
        ;; The header changes; then what runs before a redisplay runs, in
        ;; the host's order (prepare_menu_bars, then the window change
        ;; functions, which see the split): nothing writes to a window.
        (romacs-agent--raise session (list :type 'mode :permission-mode "default"))
        (redisplay--pre-redisplay-functions nil)
        (romacs--run-window-change-functions)
        (dolist (window (list wide narrow))
          (should-not (seq-some (lambda (parameter) (stringp (cdr parameter))) (window-parameters window)))
          (should (eq (buffer-local-value 'header-line-format (window-buffer window)) header-line-format)))))))

(ert-deftest romacs-agent-header-says-every-harness-s-mode-alike ()
  ;; Each harness names its permission modes its own way; the header says
  ;; them in the same five words, each in its colour, else a shadowed "?".
  (cl-flet ((codex (json) (romacs-agent--codex-mode-kind
                           (romacs-agent--codex-mode (json-parse-string json))))
            (shown (session)
              (let ((text (romacs-agent-ui--header-text (romacs-agent-ui--header-inputs session))))
                (string-match "  \\([a-z?]+\\)\\'" text)
                (list (match-string-no-properties 1 text)
                      (get-text-property (match-beginning 1) 'face text)))))
    (should (equal (mapcar #'romacs-agent--claude-mode-kind
                           '("bypassPermissions" "auto" "default" "acceptEdits" "plan" "dontAsk"))
                   '(bypass auto ask edits plan nil)))
    (should (eq (codex "{\"approvalPolicy\":\"never\",\"sandbox\":{\"type\":\"dangerFullAccess\"},\"approvalsReviewer\":\"user\"}")
                'bypass))
    (should (eq (codex "{\"approvalPolicy\":\"on-request\",\"sandbox\":{\"type\":\"dangerFullAccess\"},\"approvalsReviewer\":\"auto_review\"}")
                'auto))
    (should (eq (codex "{\"approvalPolicy\":\"on-request\",\"sandbox\":{\"type\":\"workspaceWrite\"}}") 'edits))
    (should (eq (codex "{\"approvalPolicy\":\"untrusted\",\"sandbox\":{\"type\":\"readOnly\"}}") 'ask))
    (should-not (romacs-agent--codex-mode (json-parse-string "{\"model\":\"gpt\"}")))
    (let ((romacs-agent-glyphs nil)
          (session (romacs-agent--make :id "S-mode" :harness 'codex :provider "codex" :state 'idle
                                       :model "gpt-6.2-sol")))
      ;; A Codex that has not said its mode yet.
      (should (equal (shown session) '("?" romacs-agent-mode-unknown)))
      (setf (romacs-agent-permission-mode session) "never dangerFullAccess user")
      (should (equal (shown session) '("bypass" romacs-agent-mode-bypass)))
      (setf (romacs-agent-options session) '(:plan t))
      (should (equal (shown session) '("plan" romacs-agent-mode-plan))))))

(provide 'romacs-agent-header-tests)
;;; romacs-agent-header-tests.el ends here
