;;; symbol-with-pos-tests.el --- Symbols with position for their readers  -*- lexical-binding: t -*-

;; `read-positioning-symbols' is how the byte compiler and elisp-scope
;; read source: each symbol comes back with the buffer position it was
;; read at, and behaves as its symbol while `symbols-with-pos-enabled'
;; is non-nil.  The same file passes on GNU.

(require 'ert)
(require 'elisp-scope)

(ert-deftest symbol-with-pos-read-from-a-buffer ()
  "A buffer read starts at point, counts buffer positions and moves point."
  (with-temp-buffer
    (insert "(a (b)) c")
    (goto-char (point-min))
    (let ((form (read-positioning-symbols (current-buffer))))
      (should (= (point) 8))
      (should (= (symbol-with-pos-pos (car form)) 2))
      (should (= (symbol-with-pos-pos (car (nth 1 form))) 5))
      (should-not (equal form '(a (b))))
      (let ((symbols-with-pos-enabled t))
        (should (equal form '(a (b))))
        (should (eq (car form) 'a))))
    (should (= (symbol-with-pos-pos (read-positioning-symbols (current-buffer))) 9))))

(ert-deftest symbol-with-pos-elisp-scope-roles ()
  "elisp-scope reports each symbol's role at the position it was read at."
  (with-temp-buffer
    (insert "(defun foo (x) (let ((y x)) (+ x y)))")
    (goto-char (point-min))
    (let (roles)
      (elisp-scope-analyze-form (lambda (&rest role) (push role roles)))
      (should (equal (nreverse roles)
                     '((macro 2 defun nil nil) (defun 8 foo nil nil)
                       (binding-variable 13 x 13 13) (special-form 17 let nil nil)
                       (binding-variable 23 y 23 23) (bound-variable 25 x 13 13)
                       (function 30 + nil nil) (bound-variable 32 x 13 13)
                       (bound-variable 34 y 23 23)))))))

;;; symbol-with-pos-tests.el ends here
