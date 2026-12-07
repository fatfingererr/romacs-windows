;;; romacs-sections-tests.el --- Foldable nested sections  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'romacs-sections)

(defmacro romacs-sections-tests--with (&rest body)
  "BODY in a fresh `romacs-sections-mode' buffer."
  (declare (indent 0))
  `(with-temp-buffer
     (romacs-sections-mode)
     ,@body))

(defun romacs-sections-tests--shown ()
  "The buffer's text that shows, invisible text left out."
  (let ((pos (point-min)) (out ""))
    (while (< pos (point-max))
      (let ((next (next-single-property-change pos 'invisible nil (point-max))))
        (unless (invisible-p pos) (setq out (concat out (buffer-substring-no-properties pos next))))
        (setq pos next)))
    out))

(defun romacs-sections-tests--tree ()
  "Two sections, the first with two children holding a line each."
  (list (romacs-sections-insert
         "a" :data 'a
         :body (lambda ()
                 (romacs-sections-insert "a1" :data 'a1 :body (lambda () (insert "x\n")))
                 (romacs-sections-insert "a2" :data 'a2 :body (lambda () (insert "y\n")))))
        (romacs-sections-insert "b" :data 'b :body (lambda () (insert "z\n")))))

(ert-deftest romacs-sections-nest ()
  (romacs-sections-tests--with
    (pcase-let ((`(,a ,b) (romacs-sections-tests--tree)))
      (should (equal (buffer-string) "a\na1\nx\na2\ny\nb\nz\n"))
      (should (equal (mapcar #'romacs-section-data (romacs-sections-roots)) '(a b)))
      (should (equal (mapcar #'romacs-section-data (romacs-section-children a)) '(a1 a2)))
      (goto-char (point-min))
      (search-forward "x")
      (should (eq (romacs-section-data (romacs-sections-at)) 'a1))
      (should (eq (romacs-section-parent (romacs-sections-at)) a))
      (should (eq (romacs-sections-top (romacs-sections-at)) a))
      (should (eq (romacs-sections-at (point-max)) b)))))

(ert-deftest romacs-sections-fold-keeps-inner-state ()
  (romacs-sections-tests--with
    (pcase-let* ((`(,a ,_) (romacs-sections-tests--tree))
                 (a1 (car (romacs-section-children a))))
      (romacs-sections-collapse a1)
      (should (equal (romacs-sections-tests--shown) "a\na1\na2\ny\nb\nz\n"))
      (romacs-sections-collapse a)
      (should (equal (romacs-sections-tests--shown) "a\nb\nz\n"))
      ;; The text is folded, never deleted.
      (should (equal (buffer-string) "a\na1\nx\na2\ny\nb\nz\n"))
      (romacs-sections-expand a)
      (should (equal (romacs-sections-tests--shown) "a\na1\na2\ny\nb\nz\n"))
      (romacs-sections-collapse-all)
      (should (equal (romacs-sections-tests--shown) "a\nb\n"))
      (romacs-sections-expand-all)
      (should (equal (romacs-sections-tests--shown) (buffer-string))))))

(ert-deftest romacs-sections-collapse-moves-point-out ()
  (romacs-sections-tests--with
    (pcase-let ((`(,a ,_) (romacs-sections-tests--tree)))
      (goto-char (point-min))
      (search-forward "y")
      (romacs-sections-collapse a)
      (should (= (point) (romacs-section-start a))))))

(ert-deftest romacs-sections-fill-once-lazily ()
  (romacs-sections-tests--with
    (let* ((calls 0)
           (a (romacs-sections-insert "a" :fill (lambda (s)
                                                  (setq calls (1+ calls))
                                                  (romacs-sections-fill s (lambda () (insert "body\n"))))))
           (b (romacs-sections-insert "b")))
      (should (romacs-section-hidden a))
      (should (equal (buffer-string) "a\nb\n"))
      (romacs-sections-expand a)
      (romacs-sections-collapse a)
      (romacs-sections-expand a)
      (should (= calls 1))
      (should (equal (romacs-sections-tests--shown) "a\nbody\nb\n"))
      ;; The section after keeps its bounds.
      (should (equal (buffer-substring (romacs-section-start b) (romacs-section-end b)) "b\n"))
      (should (eq (romacs-sections-at (romacs-section-start b)) b)))))

(ert-deftest romacs-sections-fill-late ()
  (romacs-sections-tests--with
    (let* ((pending nil)
           (a (romacs-sections-insert
               "a" :fill (lambda (s) (setq pending s))))
           (b (romacs-sections-insert "b" :body (lambda () (insert "z\n")))))
      (romacs-sections-expand a)
      ;; Folded again before the body comes: it lands folded.
      (romacs-sections-collapse a)
      (romacs-sections-fill
       pending (lambda () (romacs-sections-insert "h" :body (lambda () (insert "+1\n")))))
      (should (equal (romacs-sections-tests--shown) "a\nb\nz\n"))
      (should (equal (buffer-substring (romacs-section-start a) (romacs-section-end a)) "a\nh\n+1\n"))
      (should (equal (buffer-substring (romacs-section-start b) (romacs-section-end b)) "b\nz\n"))
      (romacs-sections-expand a)
      (should (equal (romacs-sections-tests--shown) "a\nh\n+1\nb\nz\n"))
      ;; A refresh erased the buffer: a body that comes later is dropped.
      (let ((inhibit-read-only t)) (erase-buffer))
      (romacs-sections-reset)
      (romacs-sections-insert "c")
      (romacs-sections-fill a (lambda () (insert "stale\n")))
      (should (equal (buffer-string) "c\n")))))

(ert-deftest romacs-sections-fill-many ()
  (romacs-sections-tests--with
    (let* ((each 0) (many nil)
           (fill (lambda (_) (setq each (1+ each)))))
      (romacs-sections-insert "a" :fill fill)
      (romacs-sections-insert "b" :fill fill)
      (setq romacs-sections-fill-many-function
            (lambda (sections)
              (setq many (length sections))
              (dolist (s sections)
                (romacs-sections-fill s (lambda () (insert "body\n"))))))
      (romacs-sections-expand-all)
      (should (= each 0))
      (should (= many 2))
      (should (equal (romacs-sections-tests--shown) "a\nbody\nb\nbody\n")))))

(ert-deftest romacs-sections-motion ()
  (romacs-sections-tests--with
    (pcase-let ((`(,a ,b) (romacs-sections-tests--tree)))
      (goto-char (point-min))
      (romacs-sections-forward)
      (should (looking-at "a1"))
      (romacs-sections-forward 2)
      (should (looking-at "b"))
      (romacs-sections-backward)
      (should (looking-at "a2"))
      (romacs-sections-up)
      (should (= (point) (romacs-section-start a)))
      (romacs-sections-forward-sibling)
      (should (= (point) (romacs-section-start b)))
      (should-error (romacs-sections-forward-sibling) :type 'user-error)
      (romacs-sections-backward-sibling)
      (should (= (point) (romacs-section-start a)))
      ;; Folded headings are skipped.
      (romacs-sections-collapse a)
      (romacs-sections-forward)
      (should (= (point) (romacs-section-start b)))
      ;; From inside a body, back goes to its own heading.
      (search-forward "z")
      (romacs-sections-backward)
      (should (= (point) (romacs-section-start b))))))

(ert-deftest romacs-sections-set-heading ()
  (romacs-sections-tests--with
    (pcase-let ((`(,a ,b) (romacs-sections-tests--tree)))
      (romacs-sections-set-heading a "A!")
      (should (equal (buffer-string) "A!\na1\nx\na2\ny\nb\nz\n"))
      (should (eq (romacs-sections-at (point-min)) a))
      (should (eq (romacs-sections-at (1+ (point-min))) a))
      (should (equal (buffer-substring (romacs-section-start b) (romacs-section-end b)) "b\nz\n")))))

(ert-deftest romacs-sections-heading-function-follows-the-fold ()
  "A heading function draws the line for the fold state each time it
changes, keeping point's column and the folded parent's invisibility."
  (romacs-sections-tests--with
    (let* ((label (lambda (name) (lambda (open) (concat (if open "v " "> ") name))))
           (a (romacs-sections-insert
               (funcall label "a")
               :body (lambda () (romacs-sections-insert (funcall label "a1") :body (lambda () (insert "x\n"))))))
           (a1 (car (romacs-section-children a))))
      (should (equal (buffer-string) "v a\nv a1\nx\n"))
      (goto-char 3)
      (romacs-sections-toggle)
      (should (equal (buffer-substring-no-properties (point-min) (line-end-position)) "> a"))
      (should (= (point) 3))
      (romacs-sections-collapse a1)
      (should (equal (romacs-sections-tests--shown) "> a\n"))
      (romacs-sections-toggle)
      (should (equal (romacs-sections-tests--shown) "v a\n> a1\n")))))

(ert-deftest romacs-sections-toggle-all ()
  (romacs-sections-tests--with
    (romacs-sections-tests--tree)
    (goto-char (point-min))
    (romacs-sections-toggle)
    (should (equal (romacs-sections-tests--shown) "a\nb\nz\n"))
    (romacs-sections-toggle-all)
    (should (equal (romacs-sections-tests--shown) (buffer-string)))
    (romacs-sections-toggle-all)
    (should (equal (romacs-sections-tests--shown) "a\nb\n"))))

(provide 'romacs-sections-tests)
;;; romacs-sections-tests.el ends here
