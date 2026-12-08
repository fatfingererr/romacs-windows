;;; romacs-service.el --- scaling probe  -*- lexical-binding: t -*-

;; N registered services, none running: the registry listed, then each
;; service looked up, inspected, sent a request (queued, then failed when
;; its missing socket refuses the connect), switched to `child' and back,
;; and closed.  Each service's work is constant; only the sorted list
;; grows as n log n.  A failed connect that left its process in
;; `process-list' made each later connect scan them all.
(scaling-probe romacs-service :n 200
  :setup (progn
           (require 'romacs-service)
           (let ((romacs-service-registry-hook nil))
             (mapcar (lambda (i)
                       (let ((sock (format "/nonexistent/romacs-service-probe-%d.sock" i)))
                         (romacs-service-register (intern (format "probe-service-%05d" i))
                                                  :socket-option (lambda () sock) :reconnect nil)))
                     (number-sequence 1 n))))
  :body (let ((romacs-service-registry-hook nil) (romacs-service-change-hook nil)
              (romacs-service-activity-hook nil) (failed 0))
          (unless (= (length (romacs-service-list)) n) (error "Services missing"))
          (dolist (svc it)
            (let ((name (romacs-service-spec-name (romacs-service-spec svc))))
              (unless (eq (romacs-service-get name) svc) (error "Lookup missed %s" name))
              (romacs-service-status svc)
              (romacs-service-request svc "probe" nil #'ignore (lambda (_err) (cl-incf failed)))
              (unless (and (romacs-service-set-supervise svc 'child)
                           (romacs-service-set-supervise svc 'external))
                (error "Supervise refused on %s" name))
              (romacs-service-close svc)))
          (unless (= failed n) (error "Expected %d failed requests, got %d" n failed)))
  :cleanup (let ((romacs-service-registry-hook nil))
             (dolist (svc it) (romacs-service-unregister (romacs-service-spec-name (romacs-service-spec svc))))))
