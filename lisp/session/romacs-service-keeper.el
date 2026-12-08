;;; romacs-service-keeper.el --- Keeper supervision for external services  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; The `keeper' supervision mode of `romacs-service': the service's daemon
;; is a kept handle of this session's keeper (`romacs-keeper'), which
;; parents it, so it outlives editor restarts.  A handle is found again by
;; its kind, "service", and its note, the service's name: a restarted
;; session adopts the daemon its predecessor left running instead of
;; starting a second one.  A `C-g' ends any wait on the keeper (a second
;; one under `inhibit-quit'), and a quit mid-start leaves the service
;; `failed' (`romacs-service--step').

;;; Code:

(require 'cl-lib)
(require 'romacs-keeper)

(defconst romacs-service-keeper-kind "service"
  "The keeper handle kind of a supervised service's daemon.")

(defun romacs-service-keeper--note (name)
  "The keeper handle note naming service NAME, a unibyte string."
  (encode-coding-string (symbol-name name) 'utf-8))

(defun romacs-service-keeper--running-p (row)
  "Return non-nil when keeper handle ROW's child is running."
  (eq (car-safe (plist-get row :status)) 'running))

(defun romacs-service-keeper-attach ()
  "Attach this session to its keeper, or signal why it cannot."
  (unless romacs-keeper-enabled
    (error "Keeper supervision needs a keeper, and `romacs-keeper-enabled' is nil"))
  (unless (romacs-keeper-attached-p)
    (romacs-keeper-attach)))

(defun romacs-service-keeper-running-p (handle)
  "Return non-nil when keeper HANDLE exists and its child runs.
Nil when this session has no keeper attached or the keeper fails to
answer: nothing then vouches for the handle."
  (and (romacs-keeper-attached-p)
       (cl-some (lambda (row)
                  (and (eql (plist-get row :handle) handle)
                       (romacs-service-keeper--running-p row)))
                (ignore-errors (romacs-keeper-handles)))))

(defun romacs-service-keeper-find (name &optional retired)
  "The handle of a running daemon of service NAME, or nil.
Handles in RETIRED, which this session closed, are not adopted: a
closed handle stays listed until its child is reaped."
  (let ((note (romacs-service-keeper--note name)))
    (cl-loop for row in (romacs-keeper-handles)
             when (and (equal (plist-get row :kind) romacs-service-keeper-kind)
                       (equal (plist-get row :metadata) note)
                       (romacs-service-keeper--running-p row)
                       (not (memql (plist-get row :handle) retired)))
             return (plist-get row :handle))))

(defun romacs-service-keeper-start (name argv &optional retired)
  "Return the handle of service NAME's daemon, adopted or spawned from ARGV.
A running daemon a previous session left is adopted, unless its handle
is in RETIRED.  Otherwise ARGV is spawned as a kept handle in a session
of its own, which outlives this editor's quit and restart."
  (romacs-service-keeper-attach)
  (or (romacs-service-keeper-find name retired)
      (plist-get (romacs-keeper-spawn romacs-service-keeper-kind 1 argv
                                      :kept t :session t
                                      :metadata (romacs-service-keeper--note name)
                                      :environment process-environment
                                      :descriptors '((0 . null) (1 . null) (2 . null)))
                 :handle)))

(defun romacs-service-keeper-stop (name handle &optional retired)
  "Close service NAME's daemon HANDLE with SIGTERM; the handle closed, or nil.
With nil HANDLE, the running daemon `romacs-service-keeper-find' finds
outside RETIRED is closed, as after a restart nothing tracked it yet."
  (when-let* ((handle (or handle
                          (ignore-errors
                            (romacs-service-keeper-attach)
                            (romacs-service-keeper-find name retired)))))
    (ignore-errors (romacs-keeper-close handle 15))
    handle))

(provide 'romacs-service-keeper)
;;; romacs-service-keeper.el ends here
