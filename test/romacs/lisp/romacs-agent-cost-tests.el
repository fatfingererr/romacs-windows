;;; romacs-agent-cost-tests.el --- What a start spends is counted  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent-cost)

(defvar romacs-agent-cost-tests--clock 0)
(defvar romacs-usage-log-file)

(defun romacs-agent-cost-tests--spend (n) (cl-incf romacs-agent-cost-tests--clock n))
(defun romacs-agent-cost-tests--inner () (romacs-agent-cost-tests--spend 10) 'inner)
(defun romacs-agent-cost-tests--outer (n)
  (romacs-agent-cost-tests--spend n)
  (romacs-agent-cost-tests--inner)
  (romacs-agent-cost-tests--inner)
  'outer)
(defun romacs-agent-cost-tests--fails () (romacs-agent-cost-tests--spend 7) (error "Failed"))

(defmacro romacs-agent-cost-tests--measured (&rest body)
  "Run BODY with three parts of a start measured by a clock of its own;
what was noted is in `noted'."
  `(let ((romacs-agent-cost-tests--clock 100) (noninteractive nil) (noted nil) (timers nil) (late nil)
         (romacs-usage-log-file "/dev/null") (romacs-agent-cost--noted nil)
         (romacs-agent-restored-hook nil)
         (romacs-agent-cost--begun nil) (romacs-agent-cost--spent nil)
         (romacs-agent-cost--inner 0) (romacs-agent-cost--restored nil)
         (romacs-agent-cost--parts '((outer . romacs-agent-cost-tests--outer)
                                     (inner . romacs-agent-cost-tests--inner)
                                     (fails . romacs-agent-cost-tests--fails))))
     (cl-letf (((symbol-function 'romacs-instructions) (lambda () romacs-agent-cost-tests--clock))
               ((symbol-function 'romacs-usage-log-note) (lambda (&rest fields) (push fields noted)))
               ((symbol-function 'run-with-timer)
                (lambda (seconds _ function)
                  (if (= seconds romacs-agent-cost--longest) (push function late) (push function timers)))))
       (unwind-protect (progn ,@body)
         (romacs-agent-cost--advise nil)))))

(ert-deftest romacs-agent-cost-notes-each-part-once ()
  (romacs-agent-cost-tests--measured
   (romacs-agent-cost-start)
   (romacs-agent-cost-start)
   (should (eq (romacs-agent-cost-tests--outer 5) 'outer))
   (should (eq (romacs-agent-cost-tests--inner) 'inner))
   (should-error (romacs-agent-cost-tests--fails))
   (run-hooks 'romacs-agent-restored-hook)
   (should-not romacs-agent-restored-hook)
   (romacs-agent-cost-tests--spend 3)
   (mapc #'funcall (append timers late))
   (pcase noted
     (`(("agent-start" . ,fields))
      (should (equal (plist-get fields :before) 100))
      (should (equal (plist-get fields :restored) 142))
      (should (equal (plist-get fields :end) 145))
      (should (equal (sort (append (plist-get fields :parts) nil)
                           (lambda (a b) (string< (plist-get a :part) (plist-get b :part))))
                     '((:part "fails" :n 1 :own 7 :all 7)
                       (:part "inner" :n 3 :own 30 :all 30)
                       (:part "outer" :n 1 :own 5 :all 25)))))
     (_ (ert-fail noted)))
   ;; Measured no more.
   (should-not (advice-member-p 'romacs-agent-cost 'romacs-agent-cost-tests--outer))))

(ert-deftest romacs-agent-cost-counts-a-function-loaded-after-the-start ()
  (romacs-agent-cost-tests--measured
   (let ((romacs-agent-cost--parts '((late . romacs-agent-cost-tests--late))))
     (unwind-protect
         (progn
           (romacs-agent-cost-start)
           (defalias 'romacs-agent-cost-tests--late (lambda () (romacs-agent-cost-tests--spend 4)))
           (romacs-agent-cost-tests--late)
           (should (equal romacs-agent-cost--spent '((late 1 4 4))))
           (romacs-agent-cost--advise nil))
       (fmakunbound 'romacs-agent-cost-tests--late)))))

(ert-deftest romacs-agent-cost-ends-when-the-restore-does-not ()
  (romacs-agent-cost-tests--measured
   (romacs-agent-cost-start)
   (romacs-agent-cost-tests--inner)
   (mapc #'funcall late)
   (should-not (advice-member-p 'romacs-agent-cost 'romacs-agent-cost-tests--inner))
   (should-not romacs-agent-restored-hook)
   (should (eq (plist-get (cdr (car noted)) :restored) :null))
   (should (json-serialize (cdr (car noted))))))

(ert-deftest romacs-agent-cost-measures-nothing-without-a-log ()
  (romacs-agent-cost-tests--measured
   (setq romacs-usage-log-file nil)
   (romacs-agent-cost-start)
   (should-not romacs-agent-cost--begun)))

(ert-deftest romacs-agent-cost-measures-nothing-without-a-counter ()
  (romacs-agent-cost-tests--measured
   (cl-letf (((symbol-function 'romacs-instructions) #'ignore))
     (romacs-agent-cost-start))
   (should-not romacs-agent-cost--begun)
   (should-not (advice-member-p 'romacs-agent-cost 'romacs-agent-cost-tests--outer))))

(ert-deftest romacs-agent-cost-names-functions-there-are ()
  (require 'romacs-agent)
  (require 'romacs-agent-service)
  (require 'romacs-agent-log)
  (pcase-dolist (`(,_ . ,function) romacs-agent-cost--parts)
    (should (fboundp function))))

(provide 'romacs-agent-cost-tests)
;;; romacs-agent-cost-tests.el ends here
