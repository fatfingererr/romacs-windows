;;; line-move-tests.el --- C-n and C-p through `line-move'  -*- lexical-binding: t -*-

;; `line-move' is a shim over the native `romacs--line-move' that keeps
;; simple.el's contract: its value, its signals, NOERROR, the goal
;; column, `track-eol', fields, folds, and the callers that lean on it
;; (`next-line', `move-end-of-line', scroll commands under `goal-column').
;; In batch, as in GNU's, motion is by buffer lines; the same file passes
;; on GNU.

(require 'ert)

(defmacro line-move-tests--with (text point &rest body)
  "Run BODY in a buffer holding TEXT, point at POINT, after no line motion."
  (declare (indent 2))
  `(with-temp-buffer
     (insert ,text)
     (goto-char ,point)
     (let ((last-command nil) (this-command 'next-line) (temporary-goal-column 0)
           (goal-column nil) (track-eol nil) (next-line-add-newlines nil))
       ,@body)))

(ert-deftest line-move-tests-value-and-signals ()
  (line-move-tests--with "abc\ndefgh" 3
    (should (eq (line-move 1) t))
    (should (= (point) 7))
    (should-error (line-move 1) :type 'end-of-buffer)
    (should (= (point) 10))
    (should-not (line-move 1 t))
    (goto-char 2)
    (should-error (line-move -1) :type 'beginning-of-buffer)
    (should (= (point) 1))
    (should-not (line-move -1 t))))

(ert-deftest line-move-tests-goal-column-and-run ()
  (line-move-tests--with "abcdefghij\nab\nabcdefghijkl\n" 9
    (line-move 1)
    (should (= (point) 14))
    (let ((last-command 'next-line)) (line-move 1))
    (should (= (point) 23))
    (goto-char 2)
    (let ((goal-column 5)) (line-move 2))
    (should (= (point) 20))))

(ert-deftest line-move-tests-track-eol ()
  (line-move-tests--with "abcdefghij\nab\nabcdefghijkl\n\nxyz" 11
    (let ((track-eol t))
      (line-move 1)
      (should (= (point) 14))
      (let ((last-command 'next-line)) (line-move 1))
      (should (= (point) 27))
      (goto-char 28)
      (line-move 1)
      (should (= (point) 29)))))

(ert-deftest line-move-tests-folded-lines ()
  (line-move-tests--with (concat "a1" (propertize "\nhidden1\nhidden2" 'invisible t) "\nb1\n") 2
    (line-move 1)
    (should (= (point) 21))
    (line-move -1)
    (should (= (point) 2))))

(ert-deftest line-move-tests-folded-tail ()
  ;; A fold running to the end of the buffer ends no line: going down
  ;; fails there and C-e reaches the end, as on a folded last heading.
  (dolist (text (list (concat "head" (propertize "\nhidden1\nhidden2" 'invisible t))
                      (concat "a1" (propertize "\nhidden\n" 'invisible t) "a2")
                      (concat "a1" (propertize "\nhidden\n" 'invisible t))))
    (dolist (start '(1 2))
      (line-move-tests--with text start
        (should-not (line-move 1 t))
        (should (= (point) (point-max)))
        (goto-char start)
        (should-error (line-move 1) :type 'end-of-buffer)
        (should (= (point) (point-max)))
        (goto-char start)
        (move-end-of-line 1)
        (should (= (point) (point-max)))))))

(ert-deftest line-move-tests-hidden-newline-above ()
  ;; Going up, a hidden newline just before the line above joins it to
  ;; the line before that.
  (line-move-tests--with (concat "head" (propertize "\n" 'invisible t) "tail\nline2") 13
    (should (eq (line-move -1 t) t))
    (should (= (point) 3)))
  (line-move-tests--with "a1\nhidden\nb1\n" 14
    (overlay-put (make-overlay 3 11) 'invisible t)
    (should (eq (line-move -1 t) t))
    (should (= (point) 1))
    (goto-char 12)
    (should-not (line-move -1 t))
    (should (= (point) 1))))

(ert-deftest line-move-tests-unibyte ()
  (line-move-tests--with "abc\ndefgh\nij" 2
    (set-buffer-multibyte nil)
    (should (eq (line-move 1) t))
    (should (= (point) 6))
    (move-end-of-line 1)
    (should (= (point) 10))
    (goto-char 1)
    (insert "xy")
    (goto-char 2)
    (should (eq (line-move 1) t))
    (should (= (point) 8))
    (move-end-of-line 1)
    (should (= (point) 12))
    (should-error (line-move 2) :type 'end-of-buffer)))

(ert-deftest line-move-tests-fields ()
  (line-move-tests--with (concat (propertize "Prompt: " 'field 'prompt 'rear-nonsticky t) "first\nsecond") 16
    (line-move -1)
    (should (= (point) 9))
    (goto-char 16)
    (let ((inhibit-field-text-motion t)) (line-move -1))
    (should (= (point) 2))))

(ert-deftest line-move-tests-callers ()
  (line-move-tests--with "abc\ndefgh\nij" 2
    (move-end-of-line 2)
    (should (= (point) 10))
    (move-end-of-line 2)
    (should (= (point) 13))
    (goto-char 13)
    (let ((next-line-add-newlines t)) (next-line 1))
    (should (= (point) 14))
    (should (equal (buffer-string) "abc\ndefgh\nij\n"))
    (goto-char 2)
    (let ((goal-column 3) (truncate-lines t)) (scroll-command--goto-goal-column))
    (should (= (point) 4))))

(ert-deftest line-move-tests-aliases-and-advice ()
  (line-move-tests--with "abc\ndef\nghi" 1
    (should (eq (line-move-1 1) t))
    (should (= (point) 5))
    (should (eq (line-move-visual 1) t))
    (should (= (point) 9))
    (let* ((calls 0)
           (count (lambda (f &rest args) (setq calls (1+ calls)) (apply f args))))
      (advice-add 'line-move :around count)
      (unwind-protect (next-line -1)
        (advice-remove 'line-move count))
      (should (= calls 1))
      (should (= (point) 5)))))

;;; line-move-tests.el ends here
