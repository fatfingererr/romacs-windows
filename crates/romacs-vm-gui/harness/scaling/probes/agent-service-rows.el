;;; agent-service-rows.el --- scaling probe  -*- lexical-binding: t -*-

;; The service's list of N sessions, half delegated: ten delegates change
;; their last activity time.  The service checks their parents' summaries
;; and records the ten changed rows.  A slope budget of 50 leaves room
;; for variation in table lookups and none for a pass over the list.
(scaling-probe agent-service-rows :n 400 :slope 50
  :setup (progn (scaling--agent) (require 'romacs-agent-service)
                (clrhash romacs-agent--sessions)
                (clrhash romacs-agent--children)
                (dotimes (i n)
                  (let ((s (romacs-agent--make :id (format "%08d-service" i) :harness 'claude :provider "claude"
                                               :title (format "session %d" i) :cwd (format "/tmp/project-%d" (% i 7))
                                               :last-time (+ 1e9 i) :state 'idle :turns 1
                                               :options (and (cl-oddp i) (list :parent (format "%08d-service" (1- i)))))))
                    (puthash (romacs-agent-id s) s romacs-agent--sessions)
                    (romacs-agent--index s)))
                (let ((list (romacs-agent-service--list-make))
                      (warm (mapcar (lambda (i) (format "%08d-service" i)) (number-sequence 0 18 2))))
                  (romacs-agent-service--apply list (romacs-agent-service--whole-updates list))
                  ;; One round of the body's work on other sessions: what a
                  ;; first round pays once is not counted as the body's.
                  (dolist (id warm)
                    (let ((session (gethash id romacs-agent--sessions)))
                      (romacs-agent--raise session (list :type 'changed :time (1+ (romacs-agent-last-time session))))))
                  (romacs-agent-service--apply list (romacs-agent-service--rows-of list warm))
                  list))
  :body (let ((ids (mapcar (lambda (i) (format "%08d-service" i)) (number-sequence 1 19 2)))
              (romacs-agent-event-functions nil))
          (dolist (id ids)
            (let ((session (gethash id romacs-agent--sessions)))
              (romacs-agent--raise session (list :type 'changed :time (1+ (romacs-agent-last-time session))))))
          (let ((change (romacs-agent-service--apply it (romacs-agent-service--rows-of it ids))))
            (unless (= (length (nth 1 change)) (length ids))
              (error "Expected %d changed agent service rows" (length ids))))))
