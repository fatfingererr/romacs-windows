;;; gnosis-test-review-session-cache.el --- Checkpoint decode reuse -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;;; Commentary:
;; An encounter checks its retained checkpoint many times per card.  The
;; checkpoint is decoded once per database revision, and any local,
;; external or rolled-back write is still seen at the next check.

;;; Code:
(require 'gnosis-review-test-support)

(defmacro gnosis-test-session-cache--with (&rest body)
  "Run BODY in a review buffer with a retained due checkpoint for thema 222."
  (declare (indent 0) (debug t))
  `(gnosis-test-with-db
     (gnosis-test-content--add "basic")
     (with-temp-buffer
       (gnosis-test-content--state 'due)
       (let ((gnosis-review--stored-session-cache nil))
         ,@body))))

(defun gnosis-test-session-cache--decodes (thunk)
  "Call THUNK; return how many times the checkpoint was decoded."
  (let ((count 0) (decode (symbol-function 'gnosis-review--decode-session)))
    (cl-letf (((symbol-function 'gnosis-review--decode-session)
               (lambda (data) (cl-incf count) (funcall decode data))))
      (funcall thunk))
    count))

(defun gnosis-test-session-cache--replacement ()
  "A copy of the current checkpoint with another session id."
  (let ((replacement (copy-gnosis-review-state gnosis-review--state)))
    (setf (gnosis-review-state-session-id replacement) "replacement-session")
    replacement))

(ert-deftest gnosis-test-session-cache-decodes-once-while-unchanged ()
  (gnosis-test-session-cache--with
    (let ((owner (gnosis-review--content-owner 222)))
      (should (= 1 (gnosis-test-session-cache--decodes
                    (lambda () (dotimes (_ 15) (gnosis-review--content-check 222 owner)))))))))

(ert-deftest gnosis-test-session-cache-sees-a-local-write ()
  (gnosis-test-session-cache--with
    (let ((owner (gnosis-review--content-owner 222)))
      (gnosis-review--content-check 222 owner)
      (gnosis-review--save-session (gnosis-test-session-cache--replacement))
      (should-error (gnosis-review--content-check 222 owner)
                    :type 'gnosis-review-content-changed))))

(ert-deftest gnosis-test-session-cache-sees-another-connection ()
  (gnosis-test-session-cache--with
    (let ((owner (gnosis-review--content-owner 222))
          (other (gnosis-sqlite-open gnosis-test--db-file)))
      (unwind-protect
          (progn
            (gnosis-review--content-check 222 owner)
            (let ((gnosis-db other))
              (gnosis-review--save-session (gnosis-test-session-cache--replacement))))
        (gnosis-sqlite-close other))
      (should-error (gnosis-review--content-check 222 owner)
                    :type 'gnosis-review-content-changed))))

(ert-deftest gnosis-test-session-cache-survives-a-rollback ()
  "A write rolled back leaves the cache on the committed checkpoint."
  (gnosis-test-session-cache--with
    (let ((owner (gnosis-review--content-owner 222))
          (committed (gnosis-review--state-data gnosis-review--state)))
      (should (equal committed (gnosis-review--stored-session-data)))
      (should-error
       (gnosis-sqlite-with-transaction gnosis-db
         (gnosis-review--save-session (gnosis-test-session-cache--replacement))
         (should-not (equal committed (gnosis-review--stored-session-data)))
         (should-error (gnosis-review--content-check 222 owner)
                       :type 'gnosis-review-content-changed)
         (error "Roll back")))
      (should (equal committed (gnosis-review--stored-session-data)))
      (gnosis-review--content-check 222 owner))))

(ert-deftest gnosis-test-session-cache-survives-raw-savepoint-rollback ()
  "A raw SQLite SAVEPOINT + ROLLBACK TO bypasses transaction tracking yet
leaves the cache aligned with the committed row."
  (gnosis-test-session-cache--with
    (let ((owner (gnosis-review--content-owner 222))
          (committed (gnosis-review--state-data gnosis-review--state)))
      (should (equal committed (gnosis-review--stored-session-data)))
      (sqlite-execute gnosis-db "SAVEPOINT sp_raw")
      (unwind-protect
          (progn
            (gnosis-review--save-session (gnosis-test-session-cache--replacement))
            (should-not (equal committed (gnosis-review--stored-session-data)))
            (should-error (gnosis-review--content-check 222 owner)
                          :type 'gnosis-review-content-changed)
            (sqlite-execute gnosis-db "ROLLBACK TO SAVEPOINT sp_raw"))
        (sqlite-execute gnosis-db "RELEASE SAVEPOINT sp_raw"))
      (should (equal committed (gnosis-review--stored-session-data)))
      (gnosis-review--content-check 222 owner)
      (should (= 0 (gnosis-test-session-cache--decodes
                    (lambda () (dotimes (_ 5) (gnosis-review--content-check 222 owner)))))))))

(ert-deftest gnosis-test-session-cache-follows-the-connection ()
  "Another connection to the same file decodes afresh."
  (gnosis-test-session-cache--with
    (let ((data (gnosis-review--stored-session-data))
          (other (gnosis-sqlite-open gnosis-test--db-file)))
      (unwind-protect
          (let ((gnosis-db other))
            (should (= 1 (gnosis-test-session-cache--decodes
                          (lambda () (should (equal data (gnosis-review--stored-session-data))))))))
        (gnosis-sqlite-close other)))))

(provide 'gnosis-test-review-session-cache)
;;; gnosis-test-review-session-cache.el ends here
