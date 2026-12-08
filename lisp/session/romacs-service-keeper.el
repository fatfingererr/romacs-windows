;;; romacs-service-keeper.el --- Keeper supervision for external services  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; The `keeper' supervision mode of `romacs-service': the service's daemon
;; is a kept handle of this session's keeper (`romacs-keeper'), which
;; parents it, so it outlives editor restarts.  A handle is found again by
;; its kind, "service", and its note, the service's name and socket: a
;; restarted session adopts the daemon its predecessor left running
;; instead of starting a second one.
;;
;; A handle number names a handle only in the keeper incarnation that
;; gave it out, so this file keeps each as a key (INCARNATION . HANDLE).
;; A `C-g' ends any wait on the keeper (a second one under
;; `inhibit-quit'); a quit while the keeper is asked about a service
;; fails it as `interrupted', then quits.
;;
;; A library that registers a `keeper' service requires this file, which
;; adds the mode to `romacs-service-supervisors'.

;;; Code:

(require 'cl-lib)
(require 'romacs-keeper)
(require 'romacs-service)

(defconst romacs-service-keeper-kind "service"
  "The keeper handle kind of a supervised service's daemon.")

(defcustom romacs-service-keeper-exit-wait 3.0
  "Seconds `romacs-service-restart' waits for a stopped daemon to exit.
The keeper kills a daemon that outlives its SIGTERM by two seconds."
  :type 'number
  :group 'romacs-service)

(defun romacs-service-keeper--incarnation ()
  "The incarnation of the keeper this session is attached to, or nil."
  (and (romacs-keeper-attached-p) (plist-get romacs-keeper-attachment :incarnation)))

(defun romacs-service-keeper--note (svc)
  "SVC's keeper handle note: its name and socket, a unibyte string."
  (encode-coding-string
   (format "%s\n%s" (romacs-service-spec-name (romacs-service-spec svc))
           (or (romacs-service-state-socket (romacs-service-state svc))
               (romacs-service-socket-path svc)))
   'utf-8))

(defun romacs-service-keeper--asking (svc fn)
  "Call FN, which asks the keeper about SVC, and return its value.
A quit in it fails SVC as `interrupted', unless SVC moved on meanwhile,
then quits."
  (let ((generation (romacs-service-generation svc)))
    (condition-case err
        (funcall fn)
      (quit (when (eql generation (romacs-service-generation svc))
              (romacs-service--step svc '(fail interrupted . "Interrupted while asking the keeper")))
            (signal (car err) (cdr err))))))

(defun romacs-service-keeper--attach ()
  "Attach this session to its keeper, or signal why it cannot."
  (unless romacs-keeper-enabled
    (error "Keeper supervision needs a keeper, and `romacs-keeper-enabled' is nil"))
  (unless (romacs-keeper-attached-p)
    (romacs-keeper-attach)))

(defun romacs-service-keeper--rows (svc)
  "The keeper's rows of SVC's daemons whose child has not ended.
A row whose child ended holds nothing but keeps the keeper from idling
out, so it is closed on the way."
  (let ((note (romacs-service-keeper--note svc))
        (rows nil))
    (dolist (row (romacs-keeper-handles))
      (when (and (equal (plist-get row :kind) romacs-service-keeper-kind)
                 (equal (plist-get row :metadata) note))
        (if (memq (car-safe (plist-get row :status)) '(exited signaled))
            (ignore-errors (romacs-keeper-close (plist-get row :handle) 0))
          (push row rows))))
    (nreverse rows)))

(defun romacs-service-keeper--running-p (svc handle)
  "Return non-nil when HANDLE is one of SVC's daemons and runs.
Nil when the keeper fails to answer: nothing then vouches for it."
  (cl-some (lambda (row) (eql (plist-get row :handle) handle))
           (ignore-errors (romacs-service-keeper--rows svc))))

(defun romacs-service-keeper-live-p (svc)
  "Return non-nil when SVC's tracked daemon runs in the attached keeper.
A handle of another incarnation, or one gone or ended, is forgotten."
  (when-let* ((key (romacs-service-keeper-handle svc)))
    (or (and (equal (car key) (romacs-service-keeper--incarnation))
             (romacs-service-keeper--asking
              svc (lambda () (romacs-service-keeper--running-p svc (cdr key)))))
        (setf (romacs-service-keeper-handle svc) nil))))

(defun romacs-service-keeper--find (svc)
  "The key of a running daemon of SVC this session did not retire, or nil.
A closed handle stays listed until its child is reaped."
  (when-let* ((incarnation (romacs-service-keeper--incarnation)))
    (cl-loop for row in (romacs-service-keeper--rows svc)
             for key = (cons incarnation (plist-get row :handle))
             unless (member key (romacs-service-keeper-retired svc))
             return key)))

(defun romacs-service-keeper-start (svc argv)
  "Track SVC's daemon in the keeper: a running one adopted, else ARGV spawned.
A spawned daemon is a kept handle in a session of its own, which
outlives this editor's quit and restart."
  (romacs-service-keeper--asking
   svc
   (lambda ()
     (romacs-service-keeper--attach)
     (setf (romacs-service-keeper-handle svc)
           (or (romacs-service-keeper--find svc)
               (cons (romacs-service-keeper--incarnation)
                     (plist-get (romacs-keeper-spawn romacs-service-keeper-kind 1 argv
                                                     :kept t :session t
                                                     :metadata (romacs-service-keeper--note svc)
                                                     :environment process-environment
                                                     :descriptors '((0 . null) (1 . null) (2 . null)))
                                :handle)))))))

(defun romacs-service-keeper--close (svc key)
  "Close KEY's handle with SIGTERM.
A refusal signals, unless the handle is no longer one of SVC's daemons."
  (condition-case err
      (romacs-keeper-close (cdr key) 15)
    (error (when (romacs-service-keeper--running-p svc (cdr key))
             (signal (car err) (cdr err))))))

(defun romacs-service-keeper-stop (svc)
  "Close SVC's daemon with SIGTERM and retire its handle; its key, or nil.
With nothing tracked, the running daemon found is closed: after a
restart nothing tracked it yet.  A close the keeper refuses signals, and
the handle stays tracked."
  (ignore-errors (romacs-service-keeper--attach))
  (when (romacs-keeper-attached-p)
    (romacs-service-keeper--asking
     svc
     (lambda ()
       (when-let* ((key (if (romacs-service-keeper-live-p svc)
                            (romacs-service-keeper-handle svc)
                          (romacs-service-keeper--find svc))))
         (romacs-service-keeper--close svc key)
         (setf (romacs-service-keeper-handle svc) nil)
         (push key (romacs-service-keeper-retired svc))
         key)))))

(defun romacs-service-keeper-restart (svc)
  "Stop SVC's daemon, then connect SVC once the keeper confirms its exit.
A timer polls the keeper for at most `romacs-service-keeper-exit-wait'
seconds, so the new connection never reaches the dying daemon; a
connect or close meanwhile cancels it."
  (let ((key (romacs-service-keeper-stop svc)))
    (if (null key)
        (romacs-service-connect svc)
      (let ((deadline (+ (float-time) romacs-service-keeper-exit-wait))
            (timer nil))
        (setq timer (run-with-timer
                     0.05 0.05
                     (lambda ()
                       (when (or (> (float-time) deadline)
                                 (not (romacs-service-keeper--running-p svc (cdr key))))
                         (cancel-timer timer)
                         (setf (romacs-service-reconnect-timer svc) nil)
                         (romacs-service-connect svc)))))
        (setf (romacs-service-reconnect-timer svc) timer)))))

(setf (alist-get 'keeper romacs-service-supervisors)
      (list :live-p #'romacs-service-keeper-live-p :start #'romacs-service-keeper-start
            :stop #'romacs-service-keeper-stop :restart #'romacs-service-keeper-restart))

(provide 'romacs-service-keeper)
;;; romacs-service-keeper.el ends here
