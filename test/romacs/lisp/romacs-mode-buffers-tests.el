;;; romacs-mode-buffers-tests.el --- Switching among one kind of buffer -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mode-buffers)

(define-derived-mode romacs-mode-buffers-tests-mode special-mode "Base")
(define-derived-mode romacs-mode-buffers-tests-child-mode romacs-mode-buffers-tests-mode "Child")
(define-derived-mode romacs-mode-buffers-tests-other-mode special-mode "Other")

(defmacro romacs-mode-buffers-tests--with (specs &rest body)
  "BODY with each (VAR NAME MODE) of SPECS a buffer NAME in MODE, and
`buffer-list' those buffers in SPECS' order; the buffers are killed after."
  (declare (indent 1))
  `(let ,(mapcar (lambda (spec)
                   `(,(car spec) (with-current-buffer (generate-new-buffer ,(nth 1 spec))
                                   (funcall #',(nth 2 spec))
                                   (current-buffer))))
                 specs)
     (unwind-protect
         (cl-letf (((symbol-function 'buffer-list) (lambda (&rest _) (list ,@(mapcar #'car specs)))))
           ,@body)
       (mapc #'kill-buffer (list ,@(mapcar #'car specs))))))

(defun romacs-mode-buffers-tests--read (thunk &optional choose)
  "Run THUNK, reading with a stand-in `completing-read' that chooses what
CHOOSE, a function, returns, else the default; return (VALUE PROMPT NAMES
METADATA DEFAULT), METADATA an alist of what the completion UI reads while
it reads: category, sort functions and annotation function."
  (let (seen)
    (cl-letf (((symbol-function 'completing-read)
               (lambda (prompt names _predicate require-match _initial _history default)
                 (should (eq require-match t))
                 (let ((metadata (completion-metadata "" names nil)))
                   (setq seen (list prompt names
                                    (mapcar (lambda (key) (cons key (completion-metadata-get metadata key)))
                                            '(category display-sort-function cycle-sort-function
                                                       annotation-function))
                                    default)))
                 (if choose (funcall choose) default))))
      (cons (funcall thunk) seen))))

(ert-deftest romacs-mode-buffers-match-modes-derived-and-listed ()
  (romacs-mode-buffers-tests--with ((base "base" romacs-mode-buffers-tests-mode)
                                    (child "child" romacs-mode-buffers-tests-child-mode)
                                    (other "other" romacs-mode-buffers-tests-other-mode)
                                    (hidden " hidden" romacs-mode-buffers-tests-mode))
    (should (equal (romacs-mode-buffers 'romacs-mode-buffers-tests-mode) (list base child)))
    (should (equal (romacs-mode-buffers 'romacs-mode-buffers-tests-child-mode) (list child)))
    (should (equal (romacs-mode-buffers '(romacs-mode-buffers-tests-child-mode romacs-mode-buffers-tests-other-mode))
                   (list child other)))
    (should (equal (romacs-mode-buffers 'romacs-mode-buffers-tests-mode (lambda (buffer) (eq buffer child)))
                   (list child)))
    (should-not (romacs-mode-buffers 'fundamental-mode))))

(ert-deftest romacs-mode-buffers-most-recent-first-current-last ()
  (romacs-mode-buffers-tests--with ((a "a" romacs-mode-buffers-tests-mode)
                                    (b "b" romacs-mode-buffers-tests-mode)
                                    (c "c" romacs-mode-buffers-tests-mode))
    (should (equal (romacs-mode-buffers 'romacs-mode-buffers-tests-mode nil a) (list b c a)))
    (should (equal (romacs-mode-buffers 'romacs-mode-buffers-tests-mode nil (current-buffer)) (list a b c)))))

(ert-deftest romacs-mode-buffers-read-as-buffers-default-the-other ()
  (romacs-mode-buffers-tests--with ((a "a" romacs-mode-buffers-tests-mode)
                                    (b "b" romacs-mode-buffers-tests-mode))
    (with-current-buffer a
      (pcase-let ((`(,value ,prompt ,names ,metadata ,default)
                   (romacs-mode-buffers-tests--read
                    (lambda () (romacs-read-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode)))))
        (should (eq value b))
        (should (equal prompt (format-prompt "Thing" "b")))
        (should (equal names '("b" "a")))
        (should (equal default "b"))
        (should (eq (alist-get 'category metadata) 'buffer))
        (should (equal (funcall (alist-get 'display-sort-function metadata) (list "a" "b"))
                       '("a" "b")))
        (should (equal (funcall (alist-get 'cycle-sort-function metadata) (list "a" "b"))
                       '("a" "b")))
        (should-not (alist-get 'annotation-function metadata))))))

(ert-deftest romacs-mode-buffers-annotations-keep-the-category-and-align ()
  (romacs-mode-buffers-tests--with ((a "a" romacs-mode-buffers-tests-mode)
                                    (long "longer" romacs-mode-buffers-tests-mode))
    (let* ((asked 0)
           (metadata (nth 3 (romacs-mode-buffers-tests--read
                             (lambda () (romacs-read-mode-buffer
                                         "Thing" 'romacs-mode-buffers-tests-mode nil
                                         (lambda (buffer) (cl-incf asked)
                                           (and (eq buffer long) "said")))))))
           (annotate (alist-get 'annotation-function metadata)))
      (should (eq (alist-get 'category metadata) 'buffer))
      (should (equal (funcall annotate "a") ""))
      (should (equal (funcall annotate "longer") "  said"))
      (funcall annotate "longer")
      (should (= asked 2)))
    (let ((annotate (alist-get 'annotation-function
                                (nth 3 (romacs-mode-buffers-tests--read
                                        (lambda () (romacs-read-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode nil
                                                                            (lambda (_) "x"))))))))
      (should (equal (funcall annotate "a") (concat (make-string 7 ?\s) "x"))))))

(ert-deftest romacs-mode-buffers-candidates-carry-buffer-icons ()
  (require 'romacs-icons)
  (romacs-mode-buffers-tests--with ((a "a" romacs-mode-buffers-tests-mode))
    (cl-letf (((symbol-function 'romacs-icons-p) (lambda (&rest _) t))
              ((symbol-function 'romacs-icons-for-buffer) (lambda (buffer) (and (eq buffer a) "I"))))
      (let ((metadata (nth 3 (romacs-mode-buffers-tests--read
                              (lambda () (romacs-read-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode))))))
        (should (equal (romacs-icons-for-completion (alist-get 'category metadata) "a") "I "))))))

(ert-deftest romacs-mode-buffers-read-resolves-names ()
  (romacs-mode-buffers-tests--with ((upper "Build" romacs-mode-buffers-tests-mode)
                                    (lower "build" romacs-mode-buffers-tests-mode))
    (let ((named (list (cons "Build" upper) (cons "build" lower))))
      (should (eq (romacs-mode-buffers--named "build" named) lower))
      (should (eq (romacs-mode-buffers--named "Build" named) upper))
      (should-not (romacs-mode-buffers--named "BUILD" named))
      (should (eq (romacs-mode-buffers--named "BUILD" (list (cons "build" lower))) lower))))
  (romacs-mode-buffers-tests--with ((a "a" romacs-mode-buffers-tests-mode))
    (should-error (romacs-mode-buffers-tests--read
                   (lambda () (romacs-read-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode))
                   (lambda () (kill-buffer a) "a"))
                  :type 'user-error))
  (romacs-mode-buffers-tests--with ()
    (should-not (romacs-read-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode))))

(ert-deftest romacs-mode-buffers-switch-here-or-other-window ()
  (romacs-mode-buffers-tests--with ((a "a" romacs-mode-buffers-tests-mode))
    (let (shown)
      (cl-letf (((symbol-function 'switch-to-buffer)
                 (lambda (buffer norecord same-window)
                   (setq shown (list 'here buffer norecord same-window switch-to-buffer-obey-display-actions))
                   buffer))
                ((symbol-function 'switch-to-buffer-other-window)
                 (lambda (buffer &rest _) (setq shown (list 'other buffer)) buffer)))
        (let ((switch-to-buffer-obey-display-actions t))
          (should (eq (car (romacs-mode-buffers-tests--read
                            (lambda () (romacs-switch-to-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode))))
                      a))
          (should (equal shown (list 'here a nil t nil))))
        (romacs-mode-buffers-tests--read
         (lambda () (romacs-switch-to-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode :other-window t)))
        (should (equal shown (list 'other a)))))))

(ert-deftest romacs-mode-buffers-switch-with-none ()
  (romacs-mode-buffers-tests--with ()
    (cl-letf (((symbol-function 'completing-read) (lambda (&rest _) (error "Nothing to read"))))
      (should (eq (romacs-switch-to-mode-buffer "Thing" 'romacs-mode-buffers-tests-mode
                                                :if-none (lambda () 'none))
                  'none))
      (should (string-match-p "No romacs-mode-buffers-tests-mode buffers"
                              (cadr (should-error (romacs-switch-to-mode-buffer
                                                   "Thing" 'romacs-mode-buffers-tests-mode)
                                                  :type 'user-error)))))))

;;; romacs-mode-buffers-tests.el ends here
