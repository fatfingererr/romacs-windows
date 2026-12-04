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

(ert-deftest autorevert-notify-tests-dir-move-self-rebinds-and-reverts ()
  "Renaming a watched directory stops its file watches so auto-revert polls and reverts."
  (skip-unless (and file-notify--library (fboundp 'romacs--file-watch-add)))
  (let* ((root (make-temp-file "autorevert-dirmove" t))
         (dir (expand-file-name "sub" root))
         (moved (expand-file-name "sub-old" root))
         (file (expand-file-name "doc.txt" dir))
         (auto-revert-verbose nil)
         (auto-revert-use-notify t)
         (auto-revert-avoid-polling t)
         buf)
    (unwind-protect
        (progn
          (make-directory dir t)
          (write-region "v1\n" nil file nil 'silent)
          (setq buf (find-file-noselect file))
          (with-current-buffer buf
            (auto-revert-mode 1)
            (should (autorevert-notify-tests--watched-p buf))
            (sleep-for 0.1)
            (autorevert-notify-tests--drain)
            ;; Rename directory away, recreate at original path, write new file.
            (rename-file dir moved)
            (make-directory dir t)
            (write-region "v2-replaced\n" nil file nil 'silent)
            (sleep-for 0.2)
            (autorevert-notify-tests--drain)
            (should-not (autorevert-notify-tests--watched-p buf))
            (should (memq buf (auto-revert--polled-buffers)))
            (auto-revert-buffers)
            (should (equal (buffer-string) "v2-replaced\n"))))
      (when (buffer-live-p buf)
        (with-current-buffer buf (auto-revert-mode -1))
        (kill-buffer buf))
      (delete-directory root t))))

(ert-deftest autorevert-notify-tests-symlinked-parent-polls ()
  "A file visited through a symlinked parent directory falls back to polling."
  (skip-unless file-notify--library)
  (let* ((root (make-temp-file "autorevert-symparent" t))
         (real (expand-file-name "real" root))
         (link (expand-file-name "link" root))
         (real-file (expand-file-name "doc.txt" real))
         (link-file (expand-file-name "doc.txt" link))
         (auto-revert-verbose nil)
         (auto-revert-use-notify t)
         (auto-revert-avoid-polling t)
         (find-file-visit-truename nil)
         buf)
    (unwind-protect
        (progn
          (make-directory real t)
          (make-symbolic-link real link)
          (write-region "v1\n" nil real-file nil 'silent)
          (setq buf (find-file-noselect link-file))
          (with-current-buffer buf
            (auto-revert-mode 1)
            (should-not (autorevert-notify-tests--watched-p buf))
            (should (memq buf (auto-revert--polled-buffers)))
            (write-region "v2\n" nil real-file nil 'silent)
            (auto-revert-buffers)
            (should (equal (buffer-string) "v2\n"))))
      (when (buffer-live-p buf)
        (with-current-buffer buf (auto-revert-mode -1))
        (kill-buffer buf))
      (delete-directory root t))))

(ert-deftest autorevert-notify-tests-stopped-id-never-removes-replacement-watch ()
  "Native watch IDs are never recycled across worker restarts."
  (skip-unless (and file-notify--library (fboundp 'romacs--file-watch-add)))
  (let* ((root (make-temp-file "autorevert-id" t))
         (f1 (expand-file-name "a.txt" root))
         (f2 (expand-file-name "b.txt" root))
         (fired nil)
         d1 d2)
    (unwind-protect
        (progn
          (write-region "a\n" nil f1 nil 'silent)
          (write-region "b\n" nil f2 nil 'silent)
          (setq d1 (file-notify-add-watch f1 '(change) #'ignore))
          (file-notify-rm-watch d1)
          (setq d2 (file-notify-add-watch f2 '(change) (lambda (ev) (push ev fired))))
          (should-not (eql d1 d2))
          ;; Stale unregister and stale queued event for d1 must not affect d2.
          (file-notify-rm-watch d1)
          (romacs--file-watch-event (list d1 'changed f1))
          (romacs--file-watch-event (list d1 'stopped f1))
          (should (file-notify-valid-p d2))
          (should (null fired)))
      (when d2 (file-notify-rm-watch d2))
      (delete-directory root t))))

(ert-deftest autorevert-notify-tests-rm-watch-cancels-ordinary-and-settles-before-stop ()
  "Explicit removal cancels undelivered ordinary events and settles state before `stopped'."
  (skip-unless (and file-notify--library (fboundp 'romacs--file-watch-add)))
  (let* ((root (make-temp-file "autorevert-rm" t))
         (file (expand-file-name "a.txt" root))
         (actions nil)
         (valid-in-stop 'unset)
         (entry-in-stop 'unset)
         desc)
    (unwind-protect
        (progn
          (write-region "v1\n" nil file nil 'silent)
          (setq desc
                (file-notify-add-watch
                 file '(change)
                 (lambda (ev)
                   (push (nth 1 ev) actions)
                   (if (eq (nth 1 ev) 'stopped)
                       (progn
                         (setq valid-in-stop (file-notify-valid-p desc)
                               entry-in-stop (gethash desc file-notify-descriptors))
                         (error "simulated dead process on stop"))
                     (error "ordinary callback should have been cancelled")))))
          ;; Queue an ordinary edit both on disk and in special events.
          (write-region "v2\n" nil file nil 'silent)
          (sleep-for 0.15)
          (push `(file-notify (,desc changed ,file) romacs--file-watch-event)
                romacs--special-events)
          (should-error (file-notify-rm-watch desc))
          (autorevert-notify-tests--drain)
          (should (equal actions '(stopped)))
          (should-not valid-in-stop)
          (should-not entry-in-stop)
          (should-not (file-notify-valid-p desc))
          (should-not (gethash desc file-notify-descriptors)))
      (when desc (ignore-errors (file-notify-rm-watch desc)))
      (delete-directory root t))))

(ert-deftest autorevert-notify-tests-overflow-rescan-refreshes-dired ()
  "A `rescan' overflow delivery refreshes a watched Dired buffer."
  (skip-unless (and file-notify--library (fboundp 'romacs--file-watch-add)))
  (require 'dired)
  (let* ((root (make-temp-file "autorevert-dired-ovf" t))
         (auto-revert-verbose nil)
         (auto-revert-use-notify t)
         (auto-revert-avoid-polling t)
         buf)
    (unwind-protect
        (progn
          (write-region "a\n" nil (expand-file-name "first.txt" root) nil 'silent)
          (setq buf (dired-noselect root))
          (with-current-buffer buf
            (auto-revert-mode 1)
            (should (autorevert-notify-tests--watched-p buf))
            (sleep-for 0.1)
            (autorevert-notify-tests--drain)
            ;; Create a file, discard normal events, then deliver `rescan'.
            (write-region "b\n" nil (expand-file-name "after-overflow.txt" root) nil 'silent)
            (sleep-for 0.15)
            (when (fboundp 'romacs--file-watch-drain)
              (romacs--file-watch-drain))
            (setq romacs--special-events nil)
            (should-not (string-match-p "after-overflow\\.txt" (buffer-string)))
            (let ((desc auto-revert-notify-watch-descriptor))
              (romacs--file-watch-event (list desc 'rescan root)))
            (should (string-match-p "after-overflow\\.txt" (buffer-string)))))
      (when (buffer-live-p buf)
        (with-current-buffer buf (auto-revert-mode -1))
        (kill-buffer buf))
      (delete-directory root t))))

(ert-deftest autorevert-notify-tests-live-image-adoption-clears-watches ()
  "Live-image adoption clears inherited file-notify state and buffer descriptors."
  (skip-unless (and file-notify--library
                    (fboundp 'romacs--file-watch-add)
                    (require 'live-image nil t)))
  (let* ((root (make-temp-file "autorevert-adopt" t))
         (file (expand-file-name "doc.txt" root))
         (other (expand-file-name "other.txt" root))
         (auto-revert-verbose nil)
         (auto-revert-use-notify t)
         buf d-old d-new)
    (unwind-protect
        (progn
          (write-region "v1\n" nil file nil 'silent)
          (write-region "v2\n" nil other nil 'silent)
          (setq buf (find-file-noselect file))
          (with-current-buffer buf
            (auto-revert-mode 1)
            (setq d-old auto-revert-notify-watch-descriptor)
            (should (autorevert-notify-tests--watched-p buf))
            (should (memq #'auto-revert-notify-rm-watch kill-buffer-hook)))
          (let ((timer-list timer-list)
                (timer-idle-list timer-idle-list)
                (kill-emacs-hook kill-emacs-hook)
                (romacs--special-events
                 (list '(file-notify (999 changed "/tmp/stale") romacs--file-watch-event)
                       '(other-event keep-me)))
                (romacs--isolate-zygotes (make-hash-table))
                (romacs--isolate-zygote-images (make-hash-table)))
            (romacs--live-image-adopted)
            (should (= (hash-table-count file-notify-descriptors) 0))
            (should (= (hash-table-count auto-revert--buffer-by-watch-descriptor) 0))
            (should (equal romacs--special-events '((other-event keep-me))))
            (with-current-buffer buf
              (should-not auto-revert-notify-watch-descriptor)
              (should-not (memq #'auto-revert-notify-rm-watch kill-buffer-hook))))
          ;; Killing the inherited buffer must not disturb a new watch added later.
          (setq d-new (file-notify-add-watch other '(change) #'ignore))
          (kill-buffer buf)
          (setq buf nil)
          (should (file-notify-valid-p d-new)))
      (when d-old (romacs--file-watch-rm d-old))
      (when d-new (file-notify-rm-watch d-new))
      (when (buffer-live-p buf)
        (with-current-buffer buf (auto-revert-mode -1))
        (kill-buffer buf))
      (delete-directory root t))))

;;; autorevert-notify-tests.el ends here
