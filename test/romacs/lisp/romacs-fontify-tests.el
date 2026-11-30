;;; romacs-fontify-tests.el --- Fontification worker capacity tests  -*- lexical-binding: t; -*-

(require 'ert)
(require 'cl-lib)
(require 'romacs-fontify)

(defun romacs-fontify-tests--stop-workers ()
  (isolate-kill-all)
  (let ((deadline (+ (float-time) 10)))
    (while (and (isolate-list) (< (float-time) deadline))
      (romacs--isolate-pump 0.1))
    (should-not (isolate-list))))

(ert-deftest romacs-fontify-retries-only-when-a-worker-will-free-room ()
  (let ((isolate-boot 'bare)
        (isolate-zygotes nil)
        (isolate-pool-size 1))
    (with-temp-buffer
      (cl-letf (((symbol-function 'romacs-fontify--wanted-p) (lambda () t)))
        (unwind-protect
            (progn
              (let ((isolate-queue-limit 0))
                (romacs-fontify--start)
                (should-not romacs-fontify--timer)
                (should-not (isolate-list)))
              (let ((isolate-process-limit 0))
                (romacs-fontify--start)
                (should-not romacs-fontify--timer))
              (let ((job (isolate-spawn 'list)))
                (romacs-fontify--start)
                (should (timerp romacs-fontify--timer))
                (should (eq (timer--function romacs-fontify--timer) #'romacs-fontify--retry))
                (should-not romacs-fontify--state)
                (should-not (isolate-await job 10))))
          (romacs-fontify--drop)
          (romacs-fontify-tests--stop-workers))))))

(ert-deftest romacs-fontify-retries-after-preparation-frees-the-only-queue-slot ()
  (let ((isolate-boot 'source)
        (isolate-zygotes nil)
        (isolate-queue-limit 1)
        (romacs-fontify-isolate-delay 60))
    (with-temp-buffer
      (insert "(defun f () t)")
      (emacs-lisp-mode)
      (font-lock-set-defaults)
      (cl-letf (((symbol-function 'romacs-fontify--wanted-p) (lambda () t)))
        (unwind-protect
            (progn
              (romacs-fontify--start)
              (should (timerp romacs-fontify--timer))
              (let* ((worker (car (isolate-list)))
                     (deadline (+ (float-time) 20)))
                (while (and (> (isolate-pending worker) 0) (< (float-time) deadline))
                  (romacs--isolate-pump 0.1))
                (should (zerop (isolate-pending worker)))
                (cancel-timer romacs-fontify--timer)
                (romacs-fontify--start)
                (should-not romacs-fontify--timer)
                (let ((future (aref romacs-fontify--state 2)))
                  (should (eq worker (isolate-future-isolate future)))
                  (isolate-await future 20)
                  (should (isolate-future-done-p future)))))
          (romacs-fontify--drop)
          (romacs-fontify-tests--stop-workers))))))

(ert-deftest romacs-fontify-retries-a-busy-pool-only-after-the-idle-delay ()
  (with-temp-buffer
    (let ((started 0)
          (romacs-fontify-isolate-delay 2.0))
      (cl-letf (((symbol-function 'romacs-fontify--start) (lambda (_buffer) (cl-incf started))))
        (unwind-protect
            (progn
              ;; Even in a pause between keys: nothing runs now; an idle
              ;; timer of the full delay waits.
              (romacs-fontify--retry (current-buffer))
              (should (zerop started))
              (should (timer--idle-delay romacs-fontify--timer))
              (should (= (float-time (timer--time romacs-fontify--timer)) 2.0))
              (should (eq (timer--function romacs-fontify--timer) #'romacs-fontify--start)))
          (when (timerp romacs-fontify--timer) (cancel-timer romacs-fontify--timer)))))))

(defun romacs-fontify-tests--visit (dir count)
  "COUNT Emacs Lisp files in DIR, visited as a session visits them (Font
Lock on) and not shown."
  (let (buffers)
    (dotimes (i count)
      (let ((file (expand-file-name (format "f%d.el" i) dir)))
        (with-temp-file file (insert "(defun f (x)\n  \"Doc.\"\n  (list x 'a \"s\"))\n"))
        ;; Font Lock on as a session's `global-font-lock-mode' turns it
        ;; on, before `find-file-hook' runs.
        (let ((noninteractive nil)
              (after-change-major-mode-hook (cons (lambda () (font-lock-mode 1)) after-change-major-mode-hook)))
          (push (find-file-noselect file) buffers))))
    (nreverse buffers)))

(defun romacs-fontify-tests--kill (buffers dir)
  (dolist (buffer buffers)
    (when (buffer-live-p buffer)
      (with-current-buffer buffer (romacs-fontify--drop))
      (kill-buffer buffer)))
  (delete-directory dir t))

(ert-deftest romacs-fontify-starts-for-shown-buffers-only ()
  (let ((dir (make-temp-file "romacs-fontify" t))
        (isolate-boot 'world) (isolate-world t)
        (romacs-fontify-isolate t) (romacs-fontify-isolate-size 1)
        (jit-lock-stealth-time nil)
        (submitted nil) (buffers nil))
    (cl-letf (((symbol-function 'isolate-pooled-worker) (lambda (&rest _) 'worker))
              ((symbol-function 'romacs-fontify--submit)
               (lambda (&rest _) (push (current-buffer) submitted))))
      (unwind-protect
          (progn
            (setq buffers (romacs-fontify-tests--visit dir 20))
            ;; Redisplay's window change step: no window shows them.
            (romacs--run-window-change-functions)
            (dolist (buffer buffers)
              (with-current-buffer buffer
                (should (and font-lock-mode jit-lock-mode))
                (should-not romacs-fontify--timer)
                ;; A timer armed before (a retry, an edit) starts nothing.
                (romacs-fontify--start)
                (should-not romacs-fontify--timer)))
            (should-not submitted)
            (set-window-buffer (selected-window) (car buffers))
            (romacs--run-window-change-functions)
            (dolist (buffer (cdr buffers))
              (should-not (buffer-local-value 'romacs-fontify--timer buffer)))
            (let ((timer (buffer-local-value 'romacs-fontify--timer (car buffers))))
              (should (timerp timer))
              (should (timer--idle-delay timer))
              (apply (timer--function timer) (timer--args timer)))
            (should (equal submitted (list (car buffers)))))
        (romacs-fontify-tests--kill buffers dir)))))

(ert-deftest romacs-fontify-leaves-stealth-to-jit-lock ()
  ;; A user's `jit-lock-stealth-time' fontifies hidden buffers in the
  ;; session, as GNU's.
  (let ((dir (make-temp-file "romacs-fontify" t))
        (jit-lock-stealth-time 0.1) (jit-lock-stealth-load nil) (jit-lock-stealth-nice nil)
        (buffers nil))
    (unwind-protect
        (let (buffer)
          (setq buffers (romacs-fontify-tests--visit dir 1) buffer (car buffers))
          (should (timerp jit-lock-stealth-timer))
          (should-not (get-buffer-window buffer t))
          (should-not (with-current-buffer buffer (get-text-property (point-min) 'fontified)))
          (jit-lock-stealth-fontify)
          (let ((n 0))
            ;; Each step as its repeat timer runs it, once idle.
            (while (and jit-lock-stealth-buffers (< n 100))
              (cancel-timer jit-lock-stealth-repeat-timer)
              (jit-lock-stealth-fontify t)
              (setq n (1+ n))))
          (with-current-buffer buffer
            (should (eq (get-text-property (point-min) 'fontified) t))
            (should (text-property-not-all (point-min) (point-max) 'face nil))))
      (dolist (timer (list jit-lock-stealth-timer jit-lock-stealth-repeat-timer))
        (when (timerp timer) (cancel-timer timer)))
      (setq jit-lock-stealth-timer nil jit-lock-stealth-repeat-timer nil)
      (romacs-fontify-tests--kill buffers dir))))

(provide 'romacs-fontify-tests)
;;; romacs-fontify-tests.el ends here
