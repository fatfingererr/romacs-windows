;;; perfbench-headline-gui.el --- typing during a corpus filter  -*- lexical-binding: t -*-

(defvar perfbench-headline-gui--worker nil)
(defvar perfbench-headline-gui--buffer nil)
(defvar perfbench-headline-gui--done nil)
(defvar perfbench-headline-gui--start nil)
(defvar perfbench-headline-gui--result nil)
(defvar perfbench-headline-gui--keys nil)
(defvar perfbench-headline-gui--track-keys nil)
(defvar perfbench-headline-gui--pending nil)
(defvar perfbench-headline-gui-external-resume nil)
(defvar perfbench-session-worst-gap)

(defun perfbench-headline-gui--publish (end check failure stall)
  "Publish the job result, including STALL when measuring typing."
  (setq perfbench-headline-gui--result (list perfbench-headline-gui--start end stall check failure))
  (with-temp-file perfbench-headline-gui--done)
  (unless perfbench-headline-gui-external-resume
    (run-with-timer 0.6 nil #'perfbench-gui-resume)))

(defun perfbench-headline-gui--finish (check failure)
  "Record when the job ended, waiting for a served tick when tracking keys."
  (let ((end (float-time)))
    (if perfbench-headline-gui--track-keys
        (setq perfbench-headline-gui--pending (list end check failure))
      (perfbench-headline-gui--publish end check failure nil))))

(defun perfbench-headline-gui--after-tick ()
  "Publish the result after the first served tick following the job's end."
  (when perfbench-headline-gui--pending
    (pcase-let ((`(,end ,check ,failure) perfbench-headline-gui--pending))
      (setq perfbench-headline-gui--pending nil)
      (perfbench-headline-gui--publish end check failure perfbench-session-worst-gap))))

(when (fboundp 'perfbench-session--tick)
  (advice-add 'perfbench-session--tick :after #'perfbench-headline-gui--after-tick))

(defun perfbench-headline-gui--begin ()
  "Start the job while keeping the last actually served tick."
  (when perfbench-headline-gui--track-keys
    (setq perfbench-session-worst-gap 0.0))
  (setq perfbench-headline-gui--start (float-time)))

(defun perfbench-headline-gui--worker-result (future)
  "Finish with the result of the worker's completed FUTURE."
  (condition-case err
      (perfbench-headline-gui--finish (isolate-await future) nil)
    (error (perfbench-headline-gui--finish nil (error-message-string err)))))

(defun perfbench-headline-gui--run ()
  "Run keep-lines on the job buffer, with input going to the typing buffer."
  (interactive)
  (perfbench-headline-gui--begin)
  (condition-case err
      (if perfbench-headline-gui--worker
          (isolate-on-done
           (isolate-spawn '(lambda ()
                             (with-current-buffer " *perfbench-headline*"
                               (perfbench-headline--edit "keep-lines")))
                          :isolate perfbench-headline-gui--worker)
           #'perfbench-headline-gui--worker-result)
        (perfbench-headline-gui--finish
         (with-current-buffer perfbench-headline-gui--buffer
           (perfbench-headline--edit "keep-lines"))
         nil))
    (error (perfbench-headline-gui--finish nil (error-message-string err)))))

(defun perfbench-headline-gui--key ()
  (when (memq this-command '(self-insert-command romacs-agent-log-type))
    (redisplay t)
    (push (float-time) perfbench-headline-gui--keys)))

(defun perfbench-headline-gui--last-key ()
  "Acknowledge every native key ahead of this fence in the input queue."
  (interactive)
  (with-temp-file (concat perfbench-headline-gui--done "-keys")))

(defun perfbench-headline-gui--resume ()
  (interactive)
  (perfbench-gui-resume))

(defun perfbench-headline-gui--arm (command done track-keys)
  "Bind COMMAND and, when TRACK-KEYS is set, the input fence and key hook."
  (when track-keys
    (add-hook 'post-command-hook #'perfbench-headline-gui--key nil t)
    (global-set-key [f8] #'perfbench-headline-gui--last-key))
  (global-set-key [f5] command)
  (global-set-key [f9] #'perfbench-headline-gui--resume)
  (setq perfbench-headline-gui--done done
        perfbench-headline-gui--track-keys track-keys
        perfbench-headline-gui--keys nil
        perfbench-headline-gui--result nil)
  t)

(defun perfbench-headline-gui-start (romacs driver)
  "Prepare the Romacs worker isolate, returning its PID for the counter."
  (when romacs
    (unless (and (require 'isolate nil t) (fboundp 'isolate-create))
      (error "This build has no isolate API for background keep-lines"))
    (setq perfbench-headline-gui--worker (isolate-create :name "perfbench-headline" :require '(replace)))
    (isolate-await
     (isolate-spawn '(lambda (file) (load file nil t t) t) driver :isolate perfbench-headline-gui--worker) 60)
    (or (isolate-await (isolate-spawn #'emacs-pid :isolate perfbench-headline-gui--worker) 60)
        (error "The background keep-lines worker has no live PID"))))

(defun perfbench-headline-gui-arm (file done)
  "Read FILE outside measurement and publish the next job's result at DONE."
  (if perfbench-headline-gui--worker
      (isolate-await
       (isolate-spawn '(lambda (path)
                         (when (get-buffer " *perfbench-headline*") (kill-buffer " *perfbench-headline*"))
                         (perfbench-headline--buffer path)
                         t)
                      file :isolate perfbench-headline-gui--worker) 60)
    (when (buffer-live-p perfbench-headline-gui--buffer)
      (kill-buffer perfbench-headline-gui--buffer))
    (setq perfbench-headline-gui--buffer (perfbench-headline--buffer file)))
  (switch-to-buffer (get-buffer-create "*perfbench typing*"))
  (erase-buffer)
  (fundamental-mode)
  (perfbench-headline-gui--arm #'perfbench-headline-gui--run done t))

(defun perfbench-headline-gui-result ()
  "Return the job result and key completion times in arrival order."
  (list perfbench-headline-gui--result (reverse perfbench-headline-gui--keys)))

;;; perfbench-headline-gui.el ends here
