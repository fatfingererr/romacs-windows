;;; message-log-tests.el --- Tests for the Messages log  -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)

(defmacro message-log-tests--with-log (&rest body)
  (declare (indent 0) (debug t))
  `(let ((messages-buffer-name (make-temp-name " *message-log-test*"))
         (message-log-max t))
     (unwind-protect
         (progn ,@body)
       (let ((buffer (get-buffer messages-buffer-name)))
         (when buffer (kill-buffer buffer))))))

(defun message-log-tests--text ()
  (with-current-buffer messages-buffer-name (buffer-string)))

(ert-deftest message-log-tests-limit-and-mode ()
  (message-log-tests--with-log
    (let ((message-log-max nil))
      (message "unlogged"))
    (should-not (get-buffer messages-buffer-name))
    (message "one")
    (with-current-buffer messages-buffer-name
      (should (eq major-mode 'messages-buffer-mode))
      (should buffer-read-only)
      (should (eq buffer-undo-list t)))
    (message "two")
    (message "three")
    (should (equal (message-log-tests--text) "one\ntwo\nthree\n"))
    (let ((message-log-max 2))
      (message "four")
      (should (equal (message-log-tests--text) "three\nfour\n"))
      (message "five")
      (should (equal (message-log-tests--text) "four\nfive\n")))
    (let ((message-log-max 0))
      (message "six")
      (should (equal (message-log-tests--text) "")))))

(ert-deftest message-log-tests-multiline-and-duplicates ()
  (message-log-tests--with-log
    (let ((message-log-max 3))
      (message "α\nβ\nγ\nγ")
      (should (equal (message-log-tests--text) "α\nβ\nγ [2 times]\n"))
      (message "γ")
      (should (equal (message-log-tests--text) "α\nβ\nγ [3 times]\n"))
      (message "Counting...")
      (message "Counting...done")
      (should (equal (message-log-tests--text)
                     "β\nγ [3 times]\nCounting...done\n")))))

(ert-deftest message-log-tests-trim-edited-and-narrowed-log ()
  (message-log-tests--with-log
    (message "one")
    (with-current-buffer messages-buffer-name
      (let ((inhibit-read-only t))
        (goto-char (point-max))
        (insert "α\nβ\n"))
      (narrow-to-region 5 6)
      (let ((message-log-max 3))
        (message "last"))
      (should (equal (buffer-string) "α"))
      (should (= (point-min) 1))
      (should (= (point) (point-max)))
      (widen)
      (should (equal (buffer-string) "α\nβ\nlast\n")))))

(ert-deftest message-log-tests-unibyte-log ()
  (message-log-tests--with-log
    (with-current-buffer (get-buffer-create messages-buffer-name)
      (set-buffer-multibyte nil))
    (let ((message-log-max 2))
      (message "one")
      (should (equal (message-log-tests--text) "one\n"))
      (message "two")
      (message "two")
      (should (equal (message-log-tests--text) "one\ntwo [2 times]\n"))
      (message "three")
      (should (equal (message-log-tests--text) "two [2 times]\nthree\n")))))

(ert-deftest message-log-tests-part-lines ()
  (skip-unless (fboundp 'romacs--message-dolog))
  (message-log-tests--with-log
    (let ((message-log-max 2))
      (message "one")
      (message "two")
      (romacs--message-dolog "par" t)
      (romacs--message-dolog "t" 'extend)
      (should (equal (message-log-tests--text) "one\ntwo\npart"))
      (let ((message-log-max nil))
        (message "unlogged"))
      (should (equal (message-log-tests--text) "one\ntwo\npart"))
      (message nil)
      (should (equal (message-log-tests--text) "two\npart\n"))
      (romacs--message-dolog "next" t)
      (message "end")
      (should (equal (message-log-tests--text) "next\nend\n")))))

;;; message-log-tests.el ends here
