;;; romacs-agent-limits-view-tests.el --- The *Limits* buffer -*- lexical-binding: t; -*-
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
  (require 'romacs-agent-limits-view))

(defmacro romacs-agent-limits-view-tests--with (&rest body)
  "BODY with Claude accounts claude, claude2, claude3 and a Codex account,
in a private state root: claude2 spent with its token lapsed, claude at
95%, claude3 fresh."
  (declare (indent 0))
  `(let* ((root (make-temp-file "romacs-limits-view-" t))
          (process-environment (cons (concat "XDG_STATE_HOME=" root "/state") process-environment))
          (romacs-agent-providers (mapcar (lambda (name) (let ((dir (expand-file-name name root)))
                                                           (make-directory dir t)
                                                           (cons name dir)))
                                          '("claude" "claude2" "claude3" "codex")))
          (romacs-agent-pools nil)
          (romacs-agent-room-check-interval nil)
          (romacs-agent--room-timer nil)
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent--room (make-hash-table :test #'equal))
          (romacs-agent--room-loaded t)
          (romacs-agent-limits-functions nil)
          (now (float-time)))
     (cl-letf (((symbol-function 'romacs-agent--keep-room) #'ignore))
       (romacs-agent-note-room "claude" (list :snapshot t :time (- now 180) :plan "max"
                                              :windows (list (romacs-agent-usage-window "five_hour" 0.95 (+ now 3600))
                                                             (romacs-agent-usage-window "seven_day" 0.40 (+ now 300000)))))
       (romacs-agent-note-room "claude2" (list :snapshot t :time (- now 7200)
                                               :windows (list (romacs-agent-usage-window "seven_day" 1.0 (+ now 90000)))))
       (romacs-agent--note-paused "claude2" "token lapsed, start a session to refresh")
       (romacs-agent-note-room "claude3" (list :snapshot t :time (- now 60)
                                               :windows (list (romacs-agent-usage-window "five_hour" 0.02 (+ now 17000)))))
       (romacs-agent-note-room "codex" (list :time (- now 30) :plan "prolite"
                                             :windows (list (romacs-agent-usage-window "seven_day" 0.41 (+ now 200000) :minutes 10080))))
       (unwind-protect (progn ,@body)
         (when (get-buffer "*Limits*") (kill-buffer "*Limits*"))
         (delete-directory root t)))))

(defun romacs-agent-limits-view-tests--text (string)
  (substring-no-properties string))

(ert-deftest romacs-agent-limits-view-bar-is-a-stroke-in-its-width ()
  (dolist (used '(0.0 0.03 0.3 0.5 0.55 0.999 1.0 1.4))
    (should (= (string-width (romacs-agent-limits-bar used 20 0.4)) 20)))
  ;; Half of ten cells: five of heavy rule, the rest the light track.
  (let ((half (romacs-agent-limits-bar 0.5 10)))
    (should (equal (romacs-agent-limits-view-tests--text half) "▅▅▅▅▅╌╌╌╌╌"))
    (should (eq (get-text-property 0 'face half) 'romacs-agent-limits-ok))
    (should (eq (get-text-property 5 'face half) 'romacs-agent-limits-track)))
  ;; Whole cells only.
  (should (equal (romacs-agent-limits-view-tests--text (romacs-agent-limits-bar 0.26 10)) "▅▅▅╌╌╌╌╌╌╌"))
  ;; Full: taut end to end, in the full face.
  (let ((full (romacs-agent-limits-bar 1.0 6)))
    (should (equal (romacs-agent-limits-view-tests--text full) "▅▅▅▅▅▅"))
    (should (eq (get-text-property 0 'face full) 'romacs-agent-limits-full)))
  ;; A tick on the stroke takes its colour; on the track, its own.
  (let ((on (romacs-agent-limits-bar 0.6 10 0.3)))
    (should (equal (romacs-agent-limits-view-tests--text on) "▅▅▅⡇▅▅╌╌╌╌"))
    (should (eq (get-text-property 3 'face on) 'romacs-agent-limits-ok)))
  (let ((past (romacs-agent-limits-bar 0.2 10 0.5)))
    (should (equal (romacs-agent-limits-view-tests--text past) "▅▅╌╌╌⡇╌╌╌╌"))
    (should (eq (get-text-property 5 'face past) 'romacs-agent-limits-tick)))
  ;; Thresholds: room, nearly used, used up.
  (should (equal (mapcar #'romacs-agent-limits--level-face '(0.5 0.8 1.0))
                 '(romacs-agent-limits-ok romacs-agent-limits-warn romacs-agent-limits-full))))

(ert-deftest romacs-agent-limits-view-marks-are-the-users ()
  ;; A user's marks, two columns wide too: the bar keeps its width.
  (let ((romacs-agent-glyph-alist (append '((limits-bar . "🟩") (limits-slack . "⬜")) romacs-agent-glyph-alist)))
    (let ((bar (romacs-agent-limits-bar 0.55 10)))
      (should (= (string-width bar) 10))
      (should (string-match-p "🟩" bar))
      (should (string-match-p "⬜" bar)))))

(ert-deftest romacs-agent-limits-view-rows-and-lines ()
  (romacs-agent-limits-view-tests--with
    (let* ((rows (romacs-agent-limits-rows now))
           (ids (mapcar (lambda (r) (plist-get r :id)) rows)))
      ;; Each harness, its accounts in pool order, each followed by its windows.
      (should (equal ids '((harness claude) (account "claude") (window "claude" "five_hour") (window "claude" "seven_day")
                           (account "claude2") (window "claude2" "seven_day")
                           (account "claude3") (window "claude3" "five_hour")
                           (harness codex) (account "codex") (window "codex" "seven_day"))))
      (cl-flet ((line (id) (romacs-agent-limits--line (cl-find id rows :key (lambda (r) (plist-get r :id)) :test #'equal) 100)))
        ;; The pick, its plan, when checked.
        (should (string-match-p "● claude +max · checked 3m ago" (line '(account "claude"))))
        ;; A lapsed token: paused, its window drawn as last checked.
        (should (string-match-p "○ claude2 +⏸ paused · checked 2h ago · token lapsed, start a session to refresh"
                                (line '(account "claude2"))))
        (let ((spent (line '(window "claude2" "seven_day"))))
          ;; As last checked: dim, no tick, no pace.
          (should (string-match-p "Weekly +▅+ 100%     1d1h · " spent))
          (should (eq (get-text-property (string-match "▅" spent) 'face spent) 'romacs-agent-limits-track)))
        ;; 95% of its session, its time a fifth gone: ahead of its pace.
        (let ((hot (line '(window "claude" "five_hour"))))
          (should (string-match-p "Session +[▅╌⡇]+  95%  ⠉  1h · [0-9:]+\\'" hot))
          (should (equal (get-text-property (+ 6 romacs-agent-limits--label-width 2) 'face hot)
                         'romacs-agent-limits-warn)))
        (should (string-match-p "Codex   1/1 with room   mean  Weekly [▅╌]+ 41%" (line '(harness codex))))
        (should (string-match-p "Claude Code   2/3 with room   mean  Session [▅╌]+ 48%   Weekly [▅╌]+ 40%" (line '(harness claude))))
        ;; Narrow: the pool said compactly.
        (should (string-match-p "mean  S 48%   W 40%" (romacs-agent-limits--line (car rows) 80)))
        ;; Every line within its width, wide or narrow.
        (dolist (row rows)
          (dolist (width '(40 100))
            (should (<= (string-width (romacs-agent-limits--line row width)) width))))))))

(ert-deftest romacs-agent-limits-view-a-change-eases ()
  (should (= (romacs-agent-limits-eased 0.2 0.6 0.0) 0.2))
  (should (= (romacs-agent-limits-eased 0.2 0.6 1.0) 0.6))
  (should (< 0.4 (romacs-agent-limits-eased 0.2 0.6 0.5) 0.6))
  (let ((rows (list (list :id '(window "a" "five_hour") :kind 'window :window '(:used 0.5))
                    (list :id '(window "b" "five_hour") :kind 'window :window '(:used 0.1)))))
    ;; Drawn first: every bar grows from empty.
    (should (equal (romacs-agent-limits-changes nil rows)
                   '((((window "b" "five_hour") . 0.0) ((window "a" "five_hour") . 0.0)) "b" "a")))
    ;; One changed: it alone moves, and its account sweeps.
    (should (equal (romacs-agent-limits-changes '(((window "a" "five_hour") . 0.5) ((window "b" "five_hour") . 0.3)) rows)
                   '((((window "b" "five_hour") . 0.3)) "b")))
    ;; Moving: a bar eases from where it was; past its time, it is where it goes.
    (with-temp-buffer
      (setq romacs-agent-limits--motion (list :start (float-time) :from '(((window "b" "five_hour") . 0.3)) :accounts '("b")))
      (should (< 0.1 (romacs-agent-limits--used-at (cadr rows)) 0.31))
      (setq romacs-agent-limits--motion (plist-put romacs-agent-limits--motion :start (- (float-time) 10)))
      (should (= (romacs-agent-limits--used-at (cadr rows)) 0.1))
      ;; A new change mid-motion starts from where the bar shows.
      (setq romacs-agent-limits--drawn '(((window "b" "five_hour") . 0.1))
            romacs-agent-limits--motion (plist-put romacs-agent-limits--motion :start (float-time)))
      (should (< 0.1 (cdar (romacs-agent-limits--shown)) 0.31))
      ;; Drawn again with nothing new, it keeps moving.
      (let ((motion romacs-agent-limits--motion))
        (cl-letf (((symbol-function 'romacs-agent-limits--watched-p) (lambda () t))
                  ((symbol-function 'romacs-animate-motion-p) (lambda () t)))
          (romacs-agent-limits--move (list (list :id '(window "b" "five_hour") :kind 'window :window '(:used 0.1)))))
        (should (eq romacs-agent-limits--motion motion)))
      ;; A buffer no frame shows does not move.
      (should-not (romacs-agent-limits--watched-p)))
    ;; Nothing changed: nothing moves.
    (should-not (romacs-agent-limits-changes '(((window "a" "five_hour") . 0.5) ((window "b" "five_hour") . 0.1)) rows))))

(ert-deftest romacs-agent-limits-view-the-buffer ()
  (romacs-agent-limits-view-tests--with
    (let ((shown nil) (drawn 0) (romacs-agent-limits-functions (list #'romacs-agent-limits--changed)))
      (cl-letf (((symbol-function 'romacs-list-windows) (lambda (_) shown))
                ((symbol-function 'pop-to-buffer) #'set-buffer))
        (romacs-agent-limits)
        (with-current-buffer "*Limits*"
          (should (eq major-mode 'romacs-agent-limits-mode))
          (dolist (key '("g" "RET" "s" "q" "n" "p"))
            (should (commandp (keymap-lookup romacs-agent-limits-mode-map key))))
          (should (string-match-p "⏸ paused · checked 2h ago" (buffer-string)))
          (should (string-match-p "check now" (buffer-string)))
          ;; Nothing moves at rest: no clock.
          (should-not romacs-agent-limits--motion)
          (should-not (romacs-animate--get 'romacs-agent-limits))
          (advice-add 'romacs-agent-limits--redraw :before (lambda (&rest _) (cl-incf drawn)) '((name . count)))
          (unwind-protect
              (progn
                ;; Hidden: a change draws nothing.
                (romacs-agent-note-room "claude3" (list :time now :windows (list (romacs-agent-usage-window "five_hour" 0.3 nil))))
                (should-not romacs-agent-limits--soon)
                ;; Shown: drawn once for the batch.
                (setq shown (list (selected-window)))
                (romacs-agent-note-room "claude3" (list :time (1+ now) :windows (list (romacs-agent-usage-window "five_hour" 0.4 nil))))
                (romacs-agent-note-room "codex" (list :time now :windows (list (romacs-agent-usage-window "seven_day" 0.5 nil))))
                (should (timerp romacs-agent-limits--soon))
                (timer-event-handler romacs-agent-limits--soon)
                (should (= drawn 1))
                (should (string-match-p "Session +[▅╌⡇]+  40%" (buffer-string))))
            (advice-remove 'romacs-agent-limits--redraw 'count))
          ;; Point on an account: its sessions, or how to start one.
          (goto-char (point-min))
          (re-search-forward "claude2")
          (should (equal (plist-get (romacs-agent-limits--account-at) :name) "claude2"))
          (should-error (romacs-agent-limits-open) :type 'user-error))))))

(defun romacs-agent-limits-view-tests--animation (disposition)
  "Open *Limits* with animation, then hide, kill, or keep it shown."
  (romacs-agent-limits-view-tests--with
    (save-window-excursion
      (let ((origin (window-buffer))
            (clock now)
            (real-float-time (symbol-function 'float-time))
            (romacs-agent-limits-animate t)
            (romacs-animate--animations nil)
            (romacs-animate--keys 0)
            (romacs-animate--elements nil)
            (romacs-animate--statistics (vector 0 0.0 0.0))
            (romacs-animate--retry nil)
            (romacs-animate--timer nil)
            (romacs-animate--interval nil)
            (post-command-hook nil)
            (window-size-change-functions nil)
            (after-focus-change-function nil)
            (timer-list nil))
        (cl-letf (((symbol-function 'romacs-animate-motion-p) (lambda () t))
                  ((symbol-function 'float-time)
                   (lambda (&optional time) (if time (funcall real-float-time time) clock)))
                  ((symbol-function 'pop-to-buffer) #'switch-to-buffer))
          (unwind-protect
              (progn
                (romacs-agent-limits)
                (let ((limits (get-buffer "*Limits*")))
                  (should (buffer-live-p limits))
                  (should (eq (romacs-animate-buffer 'romacs-agent-limits) limits))
                  (should (memq #'romacs-animate--wake (default-value 'post-command-hook)))
                  (romacs-animate--wake)
                  (should (timerp romacs-animate--timer))
                  (setq clock (+ now 0.05))
                  (timer-event-handler romacs-animate--timer)
                  (pcase disposition
                    ('hidden
                     (switch-to-buffer origin)
                     (should-not (get-buffer-window limits)))
                    ('killed
                     (kill-buffer limits)
                     (should-not (buffer-live-p limits)))
                    ('shown
                     (should (get-buffer-window limits))
                     (should (romacs-animate-buffer 'romacs-agent-limits))))
                  (run-hooks 'post-command-hook)
                  (setq clock (+ now 2))
                  (let ((deadline (time-add (current-time) 2)))
                    (dolist (timer (copy-sequence timer-list))
                      (when (time-less-p (timer--time timer) deadline)
                        (timer-event-handler timer))))
                  (run-hooks 'post-command-hook)
                  ;; Hidden, the motion waits for its buffer to be shown, and
                  ;; holds no hook on the way.
                  (should-not (memq #'romacs-animate--wake (default-value 'post-command-hook)))
                  (should-not (memq #'romacs-animate--wake (default-value 'window-size-change-functions)))
                  (unless (eq disposition 'hidden)
                    (should-not romacs-animate--animations))))
            (romacs-animate-stop 'romacs-agent-limits)))))))

(ert-deftest romacs-agent-limits-view-animation-holds-no-hook-when-hidden ()
  (romacs-agent-limits-view-tests--animation 'hidden))

(ert-deftest romacs-agent-limits-view-animation-ends-when-killed ()
  (romacs-agent-limits-view-tests--animation 'killed))

(ert-deftest romacs-agent-limits-view-animation-ends-while-shown ()
  (romacs-agent-limits-view-tests--animation 'shown))

;;; romacs-agent-limits-view-tests.el ends here
