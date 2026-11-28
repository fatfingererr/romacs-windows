;;; romacs-agent-limits-tests.el --- Each account's usage limits -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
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
  (require 'romacs-agent-limits))

(defmacro romacs-agent-limits-tests--with (&rest body)
  "BODY with Claude accounts claude and claude2 pooled, in a private state
root, their limits in a fresh table; `kept' counts writes to disk."
  (declare (indent 0))
  `(let* ((root (make-temp-file "romacs-limits-" t))
          (process-environment (cons (concat "XDG_STATE_HOME=" root "/state") process-environment))
          (romacs-agent-providers (list (cons "claude" (expand-file-name "one" root))
                                        (cons "claude2" (expand-file-name "two" root))))
          (romacs-agent-pools nil)
          (romacs-agent-room-check-interval nil)
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--room (make-hash-table :test #'equal))
          (romacs-agent--room-loaded t)
          (kept 0))
     (dolist (dir '("one" "two")) (make-directory (expand-file-name dir root) t))
     (cl-letf (((symbol-function 'romacs-agent--keep-room) (lambda () (cl-incf kept))))
       (unwind-protect (progn ,@body) (delete-directory root t)))))

(defun romacs-agent-limits-tests--json (text)
  (json-parse-string text :object-type 'hash-table :null-object nil :false-object nil))

(defun romacs-agent-limits-tests--line (text)
  "TEXT, a line Claude Code wrote, decoded as its sessions' are."
  (romacs-agent--claude-events (romacs-agent--make :id "x" :harness 'claude)
                               (json-parse-string text :object-type 'hash-table)))

;; Captured from Claude Code 2.1 sessions: a turn's report of its weekly
;; window, and one refused at the overage its plan includes.
(defconst romacs-agent-limits-tests--weekly
  "{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"isUsingOverage\":false,\"overageDisabledReason\":\"org_level_disabled\",\"overageStatus\":\"rejected\",\"rateLimitType\":\"seven_day\",\"resetsAt\":1794801600,\"status\":\"allowed\",\"unifiedWindows\":{\"seven_day\":{\"resetsAt\":1794801600,\"status\":\"allowed\",\"utilization\":0.65}}}}")

(defconst romacs-agent-limits-tests--overage
  "{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"rateLimitType\":\"seven_day_overage_included\",\"resetsAt\":1794801600,\"status\":\"rejected\",\"unifiedWindows\":{\"seven_day\":{\"resetsAt\":1794801600,\"status\":\"allowed_warning\",\"surpassedThreshold\":0.75,\"utilization\":0.98},\"seven_day_overage_included\":{\"resetsAt\":1794801600,\"status\":\"rejected\",\"surpassedThreshold\":1,\"utilization\":1}}}}")

;; The usage endpoint's answer for an account just signed in: the windows
;; that do not apply null, the weekly allowance spent, and its overage
;; model's in `limits'.
(defconst romacs-agent-limits-tests--endpoint
  "{\"five_hour\":null,\"seven_day\":{\"utilization\":100.0,\"resets_at\":\"2026-11-30T08:00:00+00:00\"},\"seven_day_oauth_apps\":null,\"seven_day_opus\":null,\"seven_day_sonnet\":null,\"iguana_necktie\":null,\"seven_day_breakdown\":{\"by_model\":[]},\"spend\":null,\"extra_usage\":{\"is_enabled\":false,\"monthly_limit\":null,\"used_credits\":null,\"utilization\":null},\"limits\":[{\"kind\":\"weekly_all\",\"percent\":100,\"severity\":\"critical\",\"resets_at\":\"2026-11-30T08:00:00+00:00\"},{\"kind\":\"weekly_scoped\",\"percent\":4,\"resets_at\":\"2026-11-30T08:00:00+00:00\",\"scope\":{\"model\":{\"display_name\":\"Fable\"}}}]}")

;; Claude Code's answer to get_usage, the shape its control protocol
;; declares.
(defconst romacs-agent-limits-tests--get-usage
  "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"romacs-usage-3\",\"response\":{\"subscription_type\":\"max\",\"rate_limits_available\":true,\"rate_limits\":{\"five_hour\":{\"utilization\":54,\"resets_at\":\"2026-11-28T14:39:00Z\"},\"seven_day\":{\"utilization\":18.4,\"resets_at\":\"2026-12-03T08:59:00+00:00\"},\"seven_day_opus\":null,\"seven_day_sonnet\":null,\"model_scoped\":[{\"display_name\":\"Fable\",\"utilization\":73,\"resets_at\":\"2026-12-03T08:59:00Z\"},{\"display_name\":\"Ghost\",\"utilization\":null,\"resets_at\":null}],\"extra_usage\":{\"is_enabled\":true,\"used_credits\":4631,\"monthly_limit\":50000,\"utilization\":9.26},\"spend\":null}}}}")

;; Captured from Codex: its weekly window as its first.
(defconst romacs-agent-limits-tests--codex
  "{\"method\":\"account/rateLimits/updated\",\"params\":{\"rateLimits\":{\"credits\":{\"balance\":\"56283.09\",\"hasCredits\":true,\"unlimited\":false},\"individualLimit\":null,\"limitId\":\"codex\",\"limitName\":null,\"planType\":\"prolite\",\"primary\":{\"resetsAt\":1794984238,\"usedPercent\":41,\"windowDurationMins\":10080},\"rateLimitReachedType\":null,\"secondary\":null}}}")

(defun romacs-agent-limits-tests--ids (event)
  (mapcar (lambda (w) (list (car w) (plist-get (cdr w) :used))) (plist-get event :windows)))

(ert-deftest romacs-agent-limits-a-turns-report-patches-its-window ()
  (let ((weekly (car (romacs-agent-limits-tests--line romacs-agent-limits-tests--weekly)))
        (overage (romacs-agent-limits-tests--line romacs-agent-limits-tests--overage)))
    (should (equal (romacs-agent-limits-tests--ids weekly) '(("seven_day" 0.65))))
    (should (equal (plist-get (cdr (assoc "seven_day" (plist-get weekly :windows))) :resets) 1794801600))
    (should-not (plist-get weekly :snapshot))
    ;; Refused at its overage: that window alone, full, but no refusal of
    ;; the account, so no turn's end is said to be at its limit.
    (should (equal (romacs-agent-limits-tests--ids (car overage)) '(("seven_day_overage_included" 1.0))))
    (should-not (romacs-agent-refuses-account-p (car overage)))
    (should-not (cdr overage))
    ;; A model's own window in a turn's report is not the account's: it
    ;; refuses that model alone, as the account keeps its room.
    (let ((opus (romacs-agent-limits-tests--line
                 "{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"rateLimitType\":\"seven_day_opus\",\"status\":\"rejected\",\"resetsAt\":1794801600,\"unifiedWindows\":{\"seven_day_opus\":{\"status\":\"rejected\",\"utilization\":1}}}}")))
      (should-not (plist-get (car opus) :windows))
      (should-not (romacs-agent-refuses-account-p (car opus)))
      (should (equal (cadr opus) '(:type handshake :state (:refused model))))
      (should (eq (plist-get (car (romacs-agent--claude-result-events
                                   (romacs-mcp--object "type" "result" "is_error" t "result" "limit") nil 'model))
                             :limit)
                  'model)))
    ;; Rejected at its own window: full, whatever its use said.
    (let ((spent (romacs-agent-limits-tests--line
                  "{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"rateLimitType\":\"five_hour\",\"status\":\"rejected\",\"resetsAt\":1794801600}}")))
      (should (equal (romacs-agent-limits-tests--ids (car spent)) '(("five_hour" 1.0))))
      (should (equal (cadr spent) '(:type handshake :state (:refused t)))))))

(ert-deftest romacs-agent-limits-the-endpoint-names-no-phantoms ()
  (let ((report (romacs-agent--claude-usage-report (romacs-agent-limits-tests--json romacs-agent-limits-tests--endpoint) 5.0)))
    ;; A null window is not known, never 0%; the scoped one named by its model.
    (should (plist-get report :snapshot))
    (should (equal (romacs-agent-limits-tests--ids report) '(("seven_day" 1.0) ("seven_day_overage_included" 0.04))))
    (let ((fable (cdr (assoc "seven_day_overage_included" (plist-get report :windows)))))
      (should (equal (plist-get fable :label) "Weekly · Fable"))
      (should (equal (plist-get fable :scope) "Fable")))
    (should (eq (plist-get (romacs-agent-usage-summary (romacs-agent-usage-apply nil report 5.0) 0) :status) 'rejected))
    ;; The weekly allowance said in `limits' alone still binds.
    (let ((object (romacs-agent-limits-tests--json romacs-agent-limits-tests--endpoint)))
      (remhash "seven_day" object)
      (should (equal (car (romacs-agent-limits-tests--ids (romacs-agent--claude-usage-report object 5.0)))
                     '("seven_day" 1.0))))
    ;; Nothing named: none applies, the windows known before go.
    (let ((empty (romacs-agent--claude-usage-report (romacs-agent-limits-tests--json "{\"five_hour\":null}") 7.0)))
      (should (plist-get empty :snapshot))
      (should-not (plist-get (romacs-agent-usage-apply (romacs-agent-usage-apply nil report 5.0) empty 7.0) :windows)))))

(ert-deftest romacs-agent-limits-a-session-answers-get-usage ()
  (let* ((session (romacs-agent--make :id "x" :harness 'claude :driver-state '(:initialized t)))
         (request (romacs-agent--claude-usage-request session))
         (event (car (romacs-agent-limits-tests--line romacs-agent-limits-tests--get-usage))))
    (should (equal (gethash "subtype" (gethash "request" request)) "get_usage"))
    (should (eq (gethash "skip_behaviors" (gethash "request" request)) t))
    (should (string-prefix-p "romacs-usage-" (gethash "request_id" request)))
    (should-not (romacs-agent--claude-usage-request (romacs-agent--make :id "y" :harness 'claude)))
    ;; Its windows, the first model's as the overage's, a null one left
    ;; out, and its spend beyond the plan.
    (should (plist-get event :snapshot))
    (should (equal (plist-get event :plan) "max"))
    (should (equal (mapcar #'car (plist-get event :windows))
                   '("five_hour" "seven_day" "seven_day_overage_included" "monthly_spend")))
    (should (< (abs (- (plist-get (cdr (assoc "monthly_spend" (plist-get event :windows))) :used) 0.0926)) 0.001))
    ;; One with no plan limits, and one refused: its limits paused, and why.
    (should (equal (plist-get (car (romacs-agent-limits-tests--line
                                    "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"romacs-usage-4\",\"response\":{\"rate_limits_available\":false,\"rate_limits\":null}}}"))
                              :paused)
                   "its sign-in has no plan limits"))
    (should (string-match-p "could not say: Unknown request"
                            (plist-get (car (romacs-agent-limits-tests--line
                                             "{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\"request_id\":\"romacs-usage-5\",\"error\":\"Unknown request\"}}"))
                                       :paused)))))

(ert-deftest romacs-agent-limits-codex-decodes-into-the-same-shape ()
  (let ((event (car (romacs-agent--codex-events (romacs-agent--make :id "c" :harness 'codex)
                                                (json-parse-string romacs-agent-limits-tests--codex :object-type 'hash-table)))))
    (should (equal (romacs-agent-limits-tests--ids event) '(("seven_day" 0.41))))
    (should (equal (plist-get event :plan) "prolite"))
    (should (eq (plist-get (cdr (car (plist-get event :windows))) :kind) 'weekly))
    (should (= (plist-get (cdr (car (plist-get event :windows))) :minutes) 10080))))

(ert-deftest romacs-agent-limits-a-snapshot-replaces-a-report-patches ()
  (let* ((later (+ (float-time) 86400))
         (snapshot (list :snapshot t :windows (list (romacs-agent-usage-window "five_hour" 0.4 later)
                                                    (romacs-agent-usage-window "seven_day" 0.2 (+ later 9))
                                                    (romacs-agent-usage-window romacs-agent-usage-overage 0.1 later
                                                                               :label "Weekly · Fable" :scope "Fable"))))
         (known (romacs-agent-usage-apply nil snapshot 10.0)))
    ;; A report patches its window by id, its reset kept when it says none.
    (let ((patched (romacs-agent-usage-apply known (list :windows (list (romacs-agent-usage-window "five_hour" 0.5 nil))) 11.0)))
      (should (equal (romacs-agent-limits-tests--ids patched)
                     '(("five_hour" 0.5) ("seven_day" 0.2) ("seven_day_overage_included" 0.1))))
      (should (= (plist-get (cdr (assoc "five_hour" (plist-get patched :windows))) :resets) later))
      ;; Older than what is known: a replay's, nothing changes.
      (should-not (romacs-agent-usage-apply patched (list :windows (list (romacs-agent-usage-window "five_hour" 0.1 nil))) 10.5))
      ;; The overage's full window keeps its name, and refuses no account.
      (let ((full (romacs-agent-usage-apply patched (car (romacs-agent-limits-tests--line romacs-agent-limits-tests--overage)) 12.0)))
        (should (equal (plist-get (cdr (assoc romacs-agent-usage-overage (plist-get full :windows))) :label) "Weekly · Fable"))
        (should (= (plist-get (cdr (assoc "seven_day" (plist-get full :windows))) :used) 0.2))
        (should (eq (plist-get (romacs-agent-usage-summary full (float-time)) :status) 'allowed)))
      ;; A snapshot replaces: a window it does not name goes.
      (let ((replaced (romacs-agent-usage-apply patched (list :snapshot t :windows (list (romacs-agent-usage-window "seven_day" 0.3 nil))) 13.0)))
        (should (equal (romacs-agent-limits-tests--ids replaced) '(("seven_day" 0.3)))))))
  ;; The overage's window goes nowhere until a snapshot has named it.
  (should-not (romacs-agent-usage-apply nil (list :windows (list (romacs-agent-usage-window romacs-agent-usage-overage 1.0 nil))) 1.0)))

(ert-deftest romacs-agent-limits-what-binds-an-account ()
  (romacs-agent-limits-tests--with
    (let ((now (float-time)))
      (romacs-agent-note-room "claude" (list :snapshot t :time now
                                             :windows (list (romacs-agent-usage-window "five_hour" 0.2 (+ now 100))
                                                            (romacs-agent-usage-window "seven_day" 1.0 (+ now 900)))))
      ;; Its weekly window full: spent until it resets, new work elsewhere.
      (should-not (romacs-agent-room "claude"))
      (should (equal (plist-get (romacs-agent-room-of "claude") :window) "seven_day"))
      (should (= (plist-get (romacs-agent-room-of "claude") :resets) (+ now 900)))
      (should (equal (plist-get (romacs-agent-pool-pick 'claude) :name) "claude2"))
      ;; A full window of one model's binds no account.
      (romacs-agent-note-room "claude2" (list :snapshot t :time now
                                              :windows (list (romacs-agent-usage-window "seven_day_opus" 1.0 nil :scope "Opus"))))
      (should (romacs-agent-room "claude2"))
      ;; A full window whose reset is not known binds, a full one reset
      ;; since does not hide it.
      (let ((mixed (list :windows (list (romacs-agent-usage-window "five_hour" 1.0 (- now 5))
                                        (romacs-agent-usage-window "seven_day" 1.0 nil)))))
        (should (equal (romacs-agent-usage-summary mixed now) '(:status rejected :window "seven_day" :used 1.0 :resets nil))))
      ;; Full again with no reset said, its old one past: spent, its reset not known.
      (let ((again (romacs-agent-usage-apply (list :time 1.0 :windows (list (romacs-agent-usage-window "five_hour" 1.0 (- now 5))))
                                             (list :windows (list (romacs-agent-usage-window "five_hour" 1.0 nil))) now)))
        (should (equal (plist-get (romacs-agent-usage-summary again now) :status) 'rejected))
        (should-not (plist-get (romacs-agent-usage-summary again now) :resets)))
      ;; Its reset passed: room again.
      (romacs-agent-note-room "claude" (list :time (1+ now) :windows (list (romacs-agent-usage-window "seven_day" 1.0 (- now 5)))))
      (should (romacs-agent-room "claude")))))

(ert-deftest romacs-agent-limits-kept-as-a-restart-needs ()
  ;; Written as an account's status, reset or windows change: not for
  ;; each request's use.
  (romacs-agent-limits-tests--with
    (cl-flet ((report (time used &optional id)
                (romacs-agent-note-room "claude" (list :time time :windows (list (romacs-agent-usage-window (or id "five_hour") used 9e9))))))
      (report 1.0 0.40)
      (report 2.0 0.41)
      (report 3.0 0.47)
      (should (= kept 1))
      (report 4.0 0.5 "seven_day")
      (report 5.0 1.0 "seven_day")
      (should (= kept 3)))))

(ert-deftest romacs-agent-limits-an-account-not-asked-is-paused ()
  (romacs-agent-limits-tests--with
    (let* ((changed nil)
           (romacs-agent-limits-functions (list (lambda (name) (push name changed)))))
      (romacs-agent-note-room "claude" (list :snapshot t :time 5.0 :windows (list (romacs-agent-usage-window "seven_day" 1.0 9e9))))
      ;; Its sign-in lapsed: its windows as last checked, marked paused.
      (romacs-agent--note-paused "claude" "its sign-in is due to renew: its next session renews it")
      (let ((room (romacs-agent-room-of "claude")))
        (should (= (plist-get room :time) 5.0))
        (should (string-match-p "due to renew" (plist-get room :paused)))
        (should (eq (plist-get room :status) 'rejected)))
      ;; Its next report is current again.
      (romacs-agent-note-room "claude" (list :time 9.0 :windows (list (romacs-agent-usage-window "seven_day" 0.1 nil))))
      (should-not (plist-get (romacs-agent-room-of "claude") :paused))
      (should (equal changed '("claude" "claude" "claude")))
      ;; A failed ask that began before a check made since marks nothing.
      (romacs-agent--note-paused "claude" "no answer" 8.0)
      (should-not (plist-get (romacs-agent-room-of "claude") :paused))
      ;; Never checked, then paused: known as never checked.
      (romacs-agent--note-paused "claude2" "not signed in")
      (should (eql (plist-get (romacs-agent-room-of "claude2") :time) 0))
      (should (romacs-agent-room "claude2")))))

(ert-deftest romacs-agent-limits-an-older-romacs-kept-them ()
  (romacs-agent-limits-tests--with
    (let ((later (+ (float-time) 86400)) (file (romacs-agent--room-file)))
      (make-directory (file-name-directory file) t)
      (with-temp-file file
        (prin1 (list (cons "claude" (list :status 'rejected :resets later :window "seven_day" :time 5.0
                                          :windows (list (cons "seven_day" (list :status 'rejected :used 0.9 :resets later :time 5.0))
                                                         (cons "five_hour" (list :status 'allowed :used 0.0 :time 5.0))
                                                         (cons "seven_day_overage_included" (list :status 'rejected :used 1.0 :time 5.0)))))
                     (cons "claude2" (list :status 'rejected :resets later :window "300 minutes" :time 4.0)))
               (current-buffer)))
      (let ((kept (romacs-agent--room-kept)))
        ;; Its rejected window full; a phantom 0% and an unnamed overage gone.
        (should (equal (romacs-agent-limits-tests--ids (cdr (assoc "claude" kept))) '(("seven_day" 1.0))))
        (should (equal (romacs-agent-limits-tests--ids (cdr (assoc "claude2" kept))) '(("five_hour" 1.0)))))
      ;; Read as this server's: still spent.
      (setq romacs-agent--room-loaded nil)
      (cl-letf (((symbol-function 'romacs-agent--room-watch) #'ignore))
        (should-not (romacs-agent-room "claude"))
        ;; One left in this editor's table by its Lisp of before, too.
        (puthash "claude2" (list :status 'rejected :resets later :time 4.0) romacs-agent--room)
        (should-not (romacs-agent-room "claude2"))))))

(ert-deftest romacs-agent-limits-the-newer-check-wins-on-disk ()
  (romacs-agent-limits-tests--with
    (let ((later (+ (float-time) 600)) (file (romacs-agent--room-file)))
      (make-directory (file-name-directory file) t)
      (with-temp-file file
        (prin1 (list (cons "claude" (list :time 3.0 :windows (list (romacs-agent-usage-window "five_hour" 1.0 later))))
                     (cons "claude2" (list :time 1.0 :windows (list (romacs-agent-usage-window "five_hour" 1.0 later)))))
               (current-buffer)))
      (romacs-agent-note-room "claude" (list :time 2.0 :windows (list (romacs-agent-usage-window "five_hour" 0.3 later))))
      (romacs-agent-note-room "claude2" (list :time 2.0 :windows (list (romacs-agent-usage-window "five_hour" 0.3 later))))
      (romacs-agent--merge-room)
      (should-not (romacs-agent-room "claude"))
      (should (romacs-agent-room "claude2")))))

(ert-deftest romacs-agent-limits-resumes-after-merging-a-report ()
  (romacs-agent-limits-tests--with
    (let* ((reset (+ (float-time) 600))
           (spent (list (romacs-agent-usage-window "five_hour" 1.0 reset)))
           (file (romacs-agent--room-file))
           (resumed nil)
           (romacs-agent-room-functions (list (lambda (provider) (push provider resumed)))))
      (puthash "claude" (list :time 1.0 :windows spent) romacs-agent--room)
      (make-directory (file-name-directory file) t)
      (with-temp-file file
        (prin1 (list (cons "claude" (list :time 3.0 :windows spent))) (current-buffer)))
      (cl-letf (((symbol-function 'romacs-agent--keep-room) #'romacs-agent--merge-room)
                ((symbol-function 'romacs-agent--room-watch) #'ignore))
        (romacs-agent-note-room "claude" (list :snapshot t :time 2.0 :windows (list (romacs-agent-usage-window "five_hour" 0.3 reset))))
        (should-not (romacs-agent-room "claude"))
        (should-not resumed)
        (romacs-agent-note-room "claude" (list :snapshot t :time 4.0 :windows (list (romacs-agent-usage-window "five_hour" 0.3 reset))))
        (should (romacs-agent-room "claude"))
        (should (equal resumed '("claude")))))))

(ert-deftest romacs-agent-limits-a-live-session-is-asked-first ()
  ;; Its Claude Code says its account's usage: no sign-in of Romacs's is
  ;; read, no curl run.  With none, the endpoint; failing that, paused.
  (romacs-agent-limits-tests--with
    (let* ((live (make-process :name "romacs-limits-live" :command '("cat") :noquery t))
           (session (romacs-agent--make :id "lane" :harness 'claude :provider "claude" :state 'idle
                                        :connection live :caught-up t :driver-state '(:initialized t)))
           (lines nil) (asked nil) (outcomes nil) (later nil))
      (unwind-protect
          (cl-letf (((symbol-function 'romacs-agent--line) (lambda (_s line) (push line lines)))
                    ((symbol-function 'run-at-time) (lambda (_delay _repeat function &rest _) (push function later)))
                    ((symbol-function 'romacs-agent--claude-usage)
                     (lambda (home callback) (push (file-name-nondirectory home) asked)
                       (funcall callback nil "its sign-in is due to renew: its next session renews it"))))
            (puthash "lane" session romacs-agent--sessions)
            (dolist (name '("claude" "claude2"))
              (romacs-agent--ask-usage (cl-find name (romacs-agent-instances) :key (lambda (i) (plist-get i :name)) :test #'equal) (lambda (outcome) (push outcome outcomes))))
            (should (equal (gethash "subtype" (gethash "request" (car lines))) "get_usage"))
            (should (equal asked '("two")))
            (should (equal (reverse outcomes)
                           '((:asked "lane") (:error "its sign-in is due to renew: its next session renews it"))))
            (should (plist-get (romacs-agent-room-of "claude2") :paused))
            (should-not (romacs-agent-room-of "claude"))
            ;; Its session never answered (it ended, say): its harness is asked after all.
            (should (= (length later) 1))
            (funcall (car later))
            (should (equal asked '("one" "two")))
            (should (plist-get (romacs-agent-room-of "claude") :paused)))
        (delete-process live)))))

(ert-deftest romacs-agent-limits-a-usage-report-is-no-activity ()
  ;; A session asked its account's usage while idle stays as idle: its
  ;; reaper's clock and its place on the board are its turns'.
  (romacs-agent-limits-tests--with
    (let ((session (romacs-agent--make :id "idle" :harness 'claude :provider "claude" :caught-up t :last-time 5.0)))
      (romacs-agent--raise session (list :type 'rate-limit :snapshot t :time 50.0
                                         :windows (list (romacs-agent-usage-window "seven_day" 0.3 nil))))
      (should (= (romacs-agent-last-time session) 5.0))
      (should (= (plist-get (romacs-agent-room-of "claude") :time) 50.0)))))

(ert-deftest romacs-agent-limits-say-where-work-goes ()
  (romacs-agent-limits-tests--with
    (let* ((now (float-time))
           (live (make-process :name "romacs-limits-live" :command '("cat") :noquery t))
           (lane (romacs-agent--make :id "lane" :provider "claude" :state 'running :connection live)))
      (unwind-protect
          (progn
            (puthash "lane" lane romacs-agent--sessions)
            (should (equal (gethash "suggestion" (car (romacs-agent-limits '(claude))))
                           "No limit reported yet: new work goes to claude."))
            (romacs-agent-note-room "claude" (list :snapshot t :time now :plan "max"
                                                   :windows (list (romacs-agent-usage-window "five_hour" 0.85 (+ now 4320))
                                                                  (romacs-agent-usage-window "seven_day" 0.40 (+ now 300000))
                                                                  (romacs-agent-usage-window romacs-agent-usage-overage 0.1 nil
                                                                                             :label "Weekly · Fable" :scope "Fable"))))
            (romacs-agent-note-room "claude2" (list :time now :windows (list (romacs-agent-usage-window "five_hour" 1.0 (+ now 600)))))
            (romacs-agent--note-paused "claude2" "its sign-in is due to renew: its next session renews it")
            (let* ((row (car (romacs-agent-limits '(claude))))
                   (accounts (append (gethash "accounts" row) nil))
                   (claude (car accounts)) (claude2 (cadr accounts)))
              (should (string-match-p "\\`New work goes to claude (Session at 85%, resets in 1h1[12]m); claude2 at the limit; claude2 not asked now (its sign-in is due to renew: its next session renews it)\\.\\'"
                                      (gethash "suggestion" row)))
              (should (eq (gethash "pick" claude) t))
              (should (eq (gethash "pick" claude2) :false))
              (should (= (gethash "sessions" claude) 1))
              (should (= (gethash "busy" claude) 1))
              (should (equal (gethash "plan" claude) "max"))
              ;; A row per window known, each by its label: none for a window not known.
              (should (equal (mapcar (lambda (w) (list (gethash "window" w) (gethash "used" w) (gethash "model" w)))
                                     (gethash "windows" claude))
                             '(("Session" 85 :null) ("Weekly" 40 :null) ("Weekly · Fable" 10 "Fable"))))
              (should (string-match-p "(in 1h1[12]m)\\'" (gethash "resets" (aref (gethash "windows" claude) 0))))
              (should (eq (gethash "paused" claude) :null))
              (should (string-match-p "due to renew" (gethash "paused" claude2)))
              (should (= (length (gethash "windows" claude2)) 1)))
            ;; Both spent: who is back first.
            (romacs-agent-note-room "claude" (list :time (1+ now) :windows (list (romacs-agent-usage-window "five_hour" 1.0 (+ now 4320)))))
            (should (string-match-p "\\`Every claude account is at its limit: claude2 is back first, in [0-9]+m\\.\\'"
                                    (gethash "suggestion" (car (romacs-agent-limits '(claude))))))
            ;; A window past its reset: said to be, its use no longer told.
            (romacs-agent-note-room "claude2" (list :time (+ now 2) :windows (list (romacs-agent-usage-window "five_hour" 1.0 (- now 5)))))
            (let ((window (aref (gethash "windows" (aref (gethash "accounts" (car (romacs-agent-limits '(claude)))) 1)) 0)))
              (should (equal (gethash "resets" window) "reset since"))
              (should (eq (gethash "used" window) :null))))
        (delete-process live)))))

(ert-deftest romacs-agent-limits-the-tool ()
  (romacs-agent-limits-tests--with
    (let ((answer (romacs-agent-limits--tool (romacs-mcp--object "harness" "claude"))))
      (should (= (length (gethash "harnesses" answer)) 1)))
    (should-error (romacs-agent-limits--tool (romacs-mcp--object "harness" "nope")) :type 'user-error)))

;;; romacs-agent-limits-tests.el ends here
