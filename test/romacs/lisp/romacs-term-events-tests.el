;;; romacs-term-events-tests.el --- Tests for terminal shell-integration events  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Drives `romacs-term-events' with drained event plists and stubbed
;; native marks: status, progress, exit, notification and output hooks;
;; prompt navigation and last-output bounds; hyperlink opening; the
;; resume command and its desktop round trip.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-term-events)
(require 'romacs-term-keep)

(defmacro romacs-term-events-tests--with-terminal (&rest body)
  "Run BODY in a temporary buffer that owns fake terminal session 7."
  (declare (indent 0) (debug t))
  `(with-temp-buffer
     (setq-local romacs-term-session 7)
     ,@body))

(ert-deftest romacs-term-events-sideband-runs-hooks ()
  "Status, exit, notification and output news reach their hooks once."
  (romacs-term-events-tests--with-terminal
    (let* ((seen nil)
           (romacs-term-status-change-functions
            (list (lambda (old new) (push (list 'status (plist-get old :state) (plist-get new :state)) seen))))
           (romacs-term-command-finished-functions (list (lambda (exit) (push (list 'exit exit) seen))))
           (romacs-term-notification-functions (list (lambda (title body) (push (list 'note title body) seen))))
           (romacs-term-output-hook (list (lambda () (push '(output) seen)))))
      (romacs-term--apply-event (current-buffer)
                                '(:status (:state working :message "hi" :progress 40)
                                  :progress (:state normal :percent 50)
                                  :finished t :exit 3
                                  :notifications (("agent" . "done"))
                                  :output t))
      (romacs-term--apply-event (current-buffer) '(:status (:state done)))
      (should (equal (nreverse seen)
                     '((status nil working) (exit 3) (note "agent" "done") (output) (status working done))))
      (should (eq (plist-get romacs-term-program-status :state) 'done))
      (should (numberp (plist-get romacs-term-program-status :updated)))
      (should (equal romacs-term-progress '(:state normal :percent 50)))
      (should (equal romacs-term-last-exit-code 3)))))

(ert-deftest romacs-term-events-status-cue-names-state-and-percent ()
  "The mode-line cue shows an active state and percent in its face."
  (romacs-term-events-tests--with-terminal
    (setq romacs-term-program-status '(:state working :progress 40 :message "busy"))
    (let ((cue (romacs-term--status-cue)))
      (should (equal cue " working 40%"))
      (should (eq (get-text-property 1 'face cue) 'romacs-term-status-working))
      (should (equal (get-text-property 1 'help-echo cue) "busy")))
    (setq romacs-term-program-status '(:state idle))
    (should-not (romacs-term--status-cue))
    (setq romacs-term-program-status nil romacs-term-progress '(:state indeterminate))
    (should (equal (romacs-term--status-cue) " busy"))))

(ert-deftest romacs-term-events-prompt-navigation-and-output-bounds ()
  "Prompt motion follows the marks; output bounds end at D, else the cursor."
  (romacs-term-events-tests--with-terminal
    (insert "$ ls\nfile\n$ make\nbuilding\n$ ")
    (let ((marks '((1 3 6 11 0) (11 13 18 nil nil))))
      (cl-letf (((symbol-function 'romacs--term-marks) (lambda (_session) marks))
                ((symbol-function 'romacs--term-state) (lambda (_session) '(:cursor 27))))
        (goto-char (point-max))
        (romacs-term-previous-prompt)
        (should (= (point) 13))
        (romacs-term-previous-prompt)
        (should (= (point) 3))
        (should-error (romacs-term-previous-prompt) :type 'user-error)
        (romacs-term-next-prompt 1)
        (should (= (point) 13))
        (should (equal (romacs-term-last-output-bounds) '(18 . 27)))
        (setq marks '((1 3 6 11 0)))
        (should (equal (romacs-term-last-output-bounds) '(6 . 11)))
        (romacs-term-copy-last-output)
        (should (equal (current-kill 0) "file\n"))
        (setq marks '((1 3 20 9 0)))
        (should-not (romacs-term-last-output-bounds))
        (setq marks nil)
        (should-not (romacs-term-last-output-bounds))))))

(ert-deftest romacs-term-events-open-hyperlink-at-point ()
  "The hyperlink under point opens through `browse-url'."
  (romacs-term-events-tests--with-terminal
    (insert "see " (propertize "docs" 'romacs-term-hyperlink "https://example.org/") " now")
    (let ((opened nil))
      (cl-letf (((symbol-function 'browse-url) (lambda (url &rest _) (setq opened url))))
        (goto-char 6)
        (romacs-term-open-hyperlink-at-point)
        (should (equal opened "https://example.org/"))
        (goto-char 2)
        (should-error (romacs-term-open-hyperlink-at-point) :type 'user-error)))))

(ert-deftest romacs-term-events-resume-command-and-desktop ()
  "A resume request becomes a command line kept, never run, across desktop."
  (romacs-term-events-tests--with-terminal
    (romacs-term--apply-event (current-buffer) '(:resume (:argv ("vim" "my notes") :directory "/tmp/")))
    (should (equal romacs-term-resume-command "vim my\\ notes"))
    (should (equal romacs-term-resume-directory "/tmp/"))
    (romacs-term--apply-event (current-buffer) '(:resume (:command "claude --resume x")))
    (should (equal romacs-term-resume-command "claude --resume x"))
    (setq-local romacs-term-handle "h1")
    (let ((misc (romacs-term--desktop-save nil)))
      (should (equal (plist-get misc :resume-command) "claude --resume x"))
      (should-not (plist-get misc :resume-directory)))))

(provide 'romacs-term-events-tests)
;;; romacs-term-events-tests.el ends here
