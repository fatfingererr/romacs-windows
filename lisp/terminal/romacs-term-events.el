;;; romacs-term-events.el --- What a terminal's program reports beside its text -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; A terminal's helper reports metadata beside the grid: the window title,
;; the working directory, the bell and OSC 52 clipboard writes.  Romacs
;; drains them natively after each publication and calls
;; `romacs-term--on-events', which applies them to each terminal buffer.
;; Focus changes go the other way, to programs that asked for them.

;;; Code:

(require 'romacs-term)

(declare-function romacs--term-drain-events "terminal.rs" ())
(declare-function romacs--term-state "terminal.rs" (session))
(declare-function romacs--term-send "terminal.rs" (session bytes))

(defun romacs-term--send-focus (focused)
  "Forward focus event FOCUSED to visible terminals requesting focus reporting."
  (let ((bytes (if focused "\e[I" "\e[O")))
    (dolist (buffer (buffer-list))
      (when (buffer-live-p buffer)
        (with-current-buffer buffer
          (when (and romacs-term-session (get-buffer-window buffer t))
            (condition-case nil
                (let ((state (romacs--term-state romacs-term-session)))
                  (when (and (plist-get state :running) (plist-get state :focus-events))
                    (romacs--term-send romacs-term-session bytes)))
              (error nil))))))))

(defun romacs-term--focus-in ()
  "Notify visible terminals with focus reporting that the frame gained focus."
  (romacs-term--send-focus t))

(defun romacs-term--focus-out ()
  "Notify visible terminals with focus reporting that the frame lost focus."
  (romacs-term--send-focus nil))

(defun romacs-term--live-session-p (buffer)
  "Return non-nil when BUFFER is live and still owns a terminal session."
  (and (buffer-live-p buffer) (buffer-local-value 'romacs-term-session buffer)))

(defun romacs-term--apply-event (buffer props)
  "Apply one drained metadata event plist PROPS to terminal BUFFER."
  (when (romacs-term--live-session-p buffer)
    (with-current-buffer buffer
      (when (plist-member props :cwd)
        (condition-case nil
            (let* ((raw (plist-get props :cwd))
                   (prefix (and (stringp default-directory) (fboundp 'file-remote-p) (file-remote-p default-directory)))
                   (cwd (if (and prefix (stringp raw) (not (file-remote-p raw))) (concat prefix raw) raw)))
              (when (and romacs-term-track-directory (stringp cwd) (file-directory-p cwd))
                (setq default-directory (file-name-as-directory cwd))))
          (error nil)))
      (when (and (plist-member props :title) (romacs-term--live-session-p buffer))
        (setq romacs-term-title (plist-get props :title))
        (condition-case err
            (run-hook-with-args 'romacs-term-title-functions romacs-term-title)
          (error (message "Terminal title hook error: %s" (error-message-string err)))))
      (when (and (plist-get props :bell) (functionp romacs-term-bell-function)
                 (romacs-term--live-session-p buffer))
        (condition-case err (funcall romacs-term-bell-function)
          (error (message "Terminal bell error: %s" (error-message-string err)))))
      (let ((clip (plist-get props :clipboard)))
        (when (and romacs-term-osc52-clipboard (stringp clip) (fboundp 'kill-new)
                   (romacs-term--live-session-p buffer))
          (condition-case err (kill-new clip)
            (error (message "Terminal clipboard error: %s" (error-message-string err))))))
      (let ((fail (plist-get props :attach-failed)))
        (when (and (stringp fail) (buffer-live-p buffer))
          (condition-case err
              (run-hook-with-args 'romacs-term-attach-failed-functions fail)
            (error (message "Terminal attach hook error: %s" (error-message-string err)))))))))

(defun romacs-term--on-events ()
  "Drain and dispatch pending native metadata events for all terminals."
  (when (fboundp 'romacs--term-drain-events)
    (dolist (entry (romacs--term-drain-events))
      (romacs-term--apply-event (car entry) (cdr entry)))))

(provide 'romacs-term-events)
;;; romacs-term-events.el ends here
