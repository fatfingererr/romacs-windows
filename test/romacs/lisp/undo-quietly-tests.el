;;; undo-quietly-tests.el --- primitive-undo's native leading entries match simple.el's  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; `primitive-undo' hands its list to `romacs--undo-quietly' first, which
;; applies the leading point and (TEXT . POS) entries whose reinsertion
;; runs no Lisp, and leaves the rest to simple.el's loop.  Each case undoes
;; the same edits twice, once with the native step and once with it
;; overridden to do nothing, and the two buffers must agree on everything
;; an undo leaves behind: text, point, markers, the undo list and the
;; modified flag.

(require 'ert)
(require 'nadvice)

(defun undo-quietly-tests--marker-free (value markers)
  "VALUE with each of MARKERS replaced by its index and position."
  (cond ((markerp value)
         (list :marker (seq-position markers value #'eq) (marker-position value)))
        ((consp value)
         (cons (undo-quietly-tests--marker-free (car value) markers)
               (undo-quietly-tests--marker-free (cdr value) markers)))
        (t value)))

(defun undo-quietly-tests--state (markers)
  "What an undo left in the current buffer, MARKERS by position."
  (list (buffer-substring (point-min) (point-max))
        (point) (point-min) (point-max) (buffer-modified-p)
        (mapcar #'marker-position markers)
        (undo-quietly-tests--marker-free buffer-undo-list markers)))

(defun undo-quietly-tests--run (native edit &optional undo)
  "Run EDIT in a fresh buffer, then UNDO, natively when NATIVE.
EDIT gets the buffer's markers list to push to; UNDO defaults to
`primitive-undo' of the first record.  Return the end state, or the
error UNDO signalled and the state."
  (with-temp-buffer
    (buffer-enable-undo)
    (insert (mapconcat (lambda (i) (format "line %d%s\n" i (if (zerop (% i 3)) "" " x")))
                       (number-sequence 1 60) ""))
    (set-buffer-modified-p nil)
    (setq buffer-undo-list nil)
    (goto-char (point-min))
    (let* ((markers (list nil))
           (skip (lambda (list) list))
           (outcome nil))
      (funcall edit markers)
      (undo-boundary)
      (unless native (advice-add 'romacs--undo-quietly :override skip))
      (unwind-protect
          (setq outcome
                (condition-case err
                    (progn (funcall (or undo (lambda () (primitive-undo 1 (cdr buffer-undo-list))))) nil)
                  (error err)))
        (advice-remove 'romacs--undo-quietly skip))
      (list outcome (undo-quietly-tests--state (cdr markers))))))

(defun undo-quietly-tests--same (edit &optional undo)
  "Assert EDIT then UNDO end the same natively and in Lisp; return it."
  (let ((native (undo-quietly-tests--run t edit undo))
        (lisp (undo-quietly-tests--run nil edit undo)))
    (should (equal native lisp))
    native))

(defun undo-quietly-tests--flush (markers)
  "Delete every third line, with a marker in each, as `flush-lines' would."
  (ignore markers)
  (flush-lines "^line [0-9]*$"))

(ert-deftest undo-quietly-reinsertions-match-lisp ()
  (let ((end (undo-quietly-tests--same #'undo-quietly-tests--flush)))
    (should (null (car end)))
    (should (string-prefix-p "line 1 x\nline 2 x\nline 3\n" (car (cadr end))))))

(ert-deftest undo-quietly-marker-adjustments-match-lisp ()
  (undo-quietly-tests--same
   (lambda (markers)
     (dolist (at '(5 12 30 31))
       (let ((m (copy-marker at (= at 31))))
         (setcdr markers (cons m (cdr markers)))))
     (delete-region 3 40)
     (goto-char 10)
     (delete-region 10 20))))

(ert-deftest undo-quietly-point-records-match-lisp ()
  (undo-quietly-tests--same
   (lambda (_)
     (goto-char 50)
     (undo-boundary)
     (delete-region 20 25)
     (goto-char 100)
     (delete-char -3))))

(ert-deftest undo-quietly-propertized-text-matches-lisp ()
  (undo-quietly-tests--same
   (lambda (_)
     (put-text-property 10 30 'face 'bold)
     (setq buffer-undo-list nil)
     (delete-region 5 40))))

(ert-deftest undo-quietly-change-hooks-run-alike ()
  (let ((calls nil))
    (let ((end (undo-quietly-tests--same
                (lambda (_)
                  (delete-region 5 9)
                  (delete-region 30 33)
                  (add-hook 'after-change-functions
                            (lambda (b e l) (push (list b e l) calls)) nil t)))))
      (should (null (car end))))
    (should (equal (length calls) 4))))

(ert-deftest undo-quietly-narrowing-error-matches-lisp ()
  (let ((end (undo-quietly-tests--same
              (lambda (_)
                (delete-region 100 105)
                (delete-region 5 9))
              (lambda ()
                (narrow-to-region 20 (point-max))
                (primitive-undo 1 (cdr buffer-undo-list))))))
    (should (equal (car end)
                   '(error "Changes to be undone are outside visible portion of buffer")))))

(ert-deftest undo-quietly-multibyte-text-matches-lisp ()
  (undo-quietly-tests--same
   (lambda (_)
     (goto-char 20)
     (insert "λ € 😀\n")
     (setq buffer-undo-list nil)
     (delete-region 15 30)
     (delete-region 3 8))))

(ert-deftest undo-quietly-read-only-buffer-matches-lisp ()
  (undo-quietly-tests--same
   (lambda (_)
     (delete-region 5 9)
     (setq buffer-read-only t))))

(defun undo-quietly-tests--entry (marker-records)
  "A reinsertion of \"x\" at 2 with MARKER-RECORDS after it.
MARKER-RECORDS gets a marker at 2 and returns the list's tail."
  (cons (cons "x" 2) (funcall marker-records (copy-marker 2))))

(ert-deftest undo-quietly-circular-marker-records-go-to-lisp ()
  "A deletion whose marker records never end is handed back whole."
  (with-temp-buffer
    (insert "abc")
    (let ((list (undo-quietly-tests--entry
                 (lambda (m) (let ((records (list (cons m 0))))
                               (setcdr records records))))))
      (should (eq (romacs--undo-quietly list) list))
      (should (equal (buffer-string) "abc")))))

(ert-deftest undo-quietly-narrowing-signals-before-marker-records ()
  "Outside the narrowing, the error comes first, whatever the records."
  (with-temp-buffer
    (insert "abcdefgh")
    (narrow-to-region 5 9)
    (let ((list (undo-quietly-tests--entry
                 (lambda (m) (let ((records (list (cons m 0))))
                               (setcdr records records))))))
      (should (equal (cadr (should-error (primitive-undo 1 list)))
                     "Changes to be undone are outside visible portion of buffer"))
      (widen)
      (should (equal (buffer-string) "abcdefgh")))))

(ert-deftest undo-quietly-dotted-tail-signals-before-inserting ()
  "A dotted tail after the records signals with the text not put back."
  (dolist (tail (list (lambda (m) (cons (cons m 0) 'foo))
                      (lambda (_) 'foo)))
    (with-temp-buffer
      (insert "abc")
      (should-error (primitive-undo 1 (undo-quietly-tests--entry tail))
                    :type 'wrong-type-argument)
      (should (equal (buffer-string) "abc")))))

(ert-deftest undo-quietly-undo-and-redo-round-trip ()
  (undo-quietly-tests--same
   #'undo-quietly-tests--flush
   (lambda ()
     (let ((last-command nil)) (undo-boundary) (undo))
     (let ((last-command 'undo)) (undo-boundary) (undo)))))

;;; undo-quietly-tests.el ends here
