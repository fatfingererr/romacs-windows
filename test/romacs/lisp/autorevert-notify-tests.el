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

(defun autorevert-notify-tests--drain ()
  "Drain queued file-notification events in batch mode."
  (if (fboundp 'romacs--file-notify-dispatch)
      (romacs--file-notify-dispatch)
    (while (read-event nil nil 0.05))))

(ert-deftest autorevert-notify-tests-save-by-rename-500 ()
  "Save-by-rename with 500 watched files in one dir delivers at most 1 event and 0 timers."
  (skip-unless file-notify--library)
  (let* ((root (make-temp-file "autorevert-rn500" t))
         (auto-revert-verbose nil)
         (auto-revert-use-notify t)
         (ev 0)
         (counter (lambda (&rest _) (setq ev (1+ ev))))
         bufs)
    (unwind-protect
        (progn
          (dotimes (i 500)
            (let ((f (expand-file-name (format "f%03d.txt" i) root)))
              (write-region "x\n" nil f nil 'silent)
              (push (find-file-noselect f) bufs)))
          (global-auto-revert-mode 1)
          (sleep-for 0.2)
          (autorevert-notify-tests--drain)
          (advice-add 'file-notify-handle-event :before counter)
          (let* ((buf (car bufs))
                 (f (buffer-file-name buf))
                 (tmp (concat f ".tmp"))
                 (before (copy-sequence timer-list)))
            (write-region "renamed in\n" nil tmp nil 'silent)
            (rename-file tmp f t)
            (sleep-for 0.2)
            (autorevert-notify-tests--drain)
            (let ((added (cl-remove-if
                          (lambda (tm)
                            (or (memq tm before)
                                (eq (timer--function tm) 'undo-auto--boundary-timer)))
                          timer-list)))
              (should (<= ev 1))
              (should (= (length added) 0))
              (should (equal (with-current-buffer buf (buffer-string)) "renamed in\n")))))
      (advice-remove 'file-notify-handle-event counter)
      (global-auto-revert-mode -1)
      (dolist (b bufs) (when (buffer-live-p b) (kill-buffer b)))
      (delete-directory root t))))

(ert-deftest autorevert-notify-tests-deferred-revert-after-undo ()
  "A modified buffer defers reverting until undo restores it to unmodified."
  (skip-unless file-notify--library)
  (let* ((root (make-temp-file "autorevert-defer" t))
         (file (expand-file-name "doc.txt" root))
         (auto-revert-verbose nil)
         (auto-revert-use-notify t)
         (auto-revert-interval 0.2)
         buf)
    (unwind-protect
        (progn
          (write-region "initial\n" nil file nil 'silent)
          (setq buf (find-file-noselect file))
          (with-current-buffer buf
            (auto-revert-mode 1)
            (should (autorevert-notify-tests--watched-p buf))
            (buffer-enable-undo)
            (undo-boundary)
            (insert "unsaved\n")
            (undo-boundary)
            (should (buffer-modified-p))
            (write-region "on-disk\n" nil file nil 'silent)
            (sleep-for 0.2)
            (autorevert-notify-tests--drain)
            (should (equal (buffer-string) "unsaved\ninitial\n"))
            (undo)
            (should-not (buffer-modified-p))
            (let ((deadline (+ (float-time) 3.0)))
              (while (and (not (equal (buffer-string) "on-disk\n"))
                          (< (float-time) deadline))
                (read-event nil nil 0.05)))
            (should (equal (buffer-string) "on-disk\n"))))
      (when (buffer-live-p buf)
        (with-current-buffer buf
          (set-buffer-modified-p nil)
          (auto-revert-mode -1))
        (kill-buffer buf))
      (delete-directory root t))))

(ert-deftest autorevert-notify-tests-own-save-delivers-zero-events ()
  "Saving a watched buffer from Romacs delivers 0 Lisp file-notify events."
  (skip-unless (and file-notify--library (fboundp 'romacs--file-watch-add)))
  (let* ((root (make-temp-file "autorevert-ownsave" t))
         (file (expand-file-name "own.txt" root))
         (auto-revert-verbose nil)
         (auto-revert-use-notify t)
         (make-backup-files nil)
         (create-lockfiles nil)
         (ev 0)
         (counter (lambda (&rest _) (setq ev (1+ ev))))
         buf)
    (unwind-protect
        (progn
          (write-region "v1\n" nil file nil 'silent)
          (setq buf (find-file-noselect file))
          (with-current-buffer buf
            (auto-revert-mode 1)
            (sleep-for 0.1)
            (autorevert-notify-tests--drain)
            (advice-add 'file-notify-handle-event :before counter)
            (insert "v2\n")
            (save-buffer)
            (sleep-for 0.2)
            (autorevert-notify-tests--drain)
            (should (= ev 0))))
      (advice-remove 'file-notify-handle-event counter)
      (when (buffer-live-p buf)
        (with-current-buffer buf (auto-revert-mode -1))
        (kill-buffer buf))
      (delete-directory root t))))

;;; autorevert-notify-tests.el ends here
