;;; autorevert-notify-tests.el --- Auto-Revert polls only the buffers no notification covers  -*- lexical-binding: t -*-

;; With `auto-revert-avoid-polling' t, a buffer whose file notifies its
;; changes is left out of the periodic scan, and one whose file cannot be
;; watched (here in a directory `auto-revert-notify-exclude-dir-regexp'
;; matches, as on a network file system) is still polled.  The global
;; mode decides on its timer after its first scan: before it, no buffer
;; is tracked, and the unwatched one would never be polled.

(require 'ert)
(require 'autorevert)
(require 'filenotify)

(defun autorevert-notify-tests--visit (directory)
  "Visit a new file in the new DIRECTORY, and return its buffer."
  (make-directory directory t)
  (let ((file (expand-file-name "file" directory)))
    (write-region "text\n" nil file nil 'silent)
    (find-file-noselect file)))

(defun autorevert-notify-tests--call (function)
  "Call FUNCTION with a buffer whose file notifies and one whose file cannot.
Polling is avoided where notification is available; the second
file's directory is excluded from notification."
  (let* ((root (file-name-as-directory (make-temp-file "autorevert-notify" t)))
         (auto-revert-avoid-polling t)
         (auto-revert-use-notify t)
         (auto-revert-notify-exclude-dir-regexp (regexp-quote (concat root "unwatched/")))
         (notified (autorevert-notify-tests--visit (concat root "watched/")))
         (polled (autorevert-notify-tests--visit (concat root "unwatched/"))))
    (unwind-protect (funcall function notified polled)
      (dolist (buffer (list notified polled))
        (when (buffer-live-p buffer) (kill-buffer buffer)))
      (delete-directory root t))))

(defun autorevert-notify-tests--watched-p (buffer)
  "Whether BUFFER's file has a notification watch."
  (and (buffer-local-value 'auto-revert-notify-watch-descriptor buffer) t))

(ert-deftest autorevert-notify-tests-mode-polls-only-unwatched ()
  "Of two buffers in `auto-revert-mode', only the unwatched one is polled."
  (skip-unless file-notify--library)
  (autorevert-notify-tests--call
   (lambda (notified polled)
     (unwind-protect
         (progn
           (dolist (buffer (list notified polled))
             (with-current-buffer buffer (auto-revert-mode 1)))
           (should (equal (mapcar #'autorevert-notify-tests--watched-p (list notified polled))
                          '(t nil)))
           (should (memq polled (auto-revert--polled-buffers)))
           (should-not (memq notified (auto-revert--polled-buffers)))
           (should (timerp auto-revert-timer))
           ;; Only the watched buffer left: nothing is polled.
           (with-current-buffer polled (auto-revert-mode -1))
           (should-not (auto-revert--need-polling-p))
           (should-not auto-revert-timer))
       (dolist (buffer (list notified polled))
         (when (buffer-live-p buffer)
           (with-current-buffer buffer (auto-revert-mode -1))))))))

(ert-deftest autorevert-notify-tests-global-mode-polls-only-unwatched ()
  "Under `global-auto-revert-mode', a scan watches what it can and keeps
polling only the buffer it cannot watch."
  (skip-unless file-notify--library)
  (autorevert-notify-tests--call
   (lambda (notified polled)
     (unwind-protect
         (progn
           (global-auto-revert-mode 1)
           (auto-revert-buffers)
           (should (equal (mapcar #'autorevert-notify-tests--watched-p (list notified polled))
                          '(t nil)))
           (should (memq polled (auto-revert--polled-buffers)))
           (should-not (memq notified (auto-revert--polled-buffers)))
           (should (auto-revert--need-polling-p))
           (should (timerp auto-revert-timer))
           ;; Only the watched buffer left: the next scan stops the timer.
           (kill-buffer polled)
           (auto-revert-buffers)
           (should-not (auto-revert--need-polling-p))
           (should-not auto-revert-timer))
       (global-auto-revert-mode -1)))))

;;; autorevert-notify-tests.el ends here
