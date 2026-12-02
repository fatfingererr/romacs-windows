;;; paren-lazy-state-tests.el --- Syntax state for Show Paren -*- lexical-binding: t; -*-

(require 'ert)
(require 'paren)
(require 'elisp-mode)

(defun paren-lazy-state-tests--calls (mode text)
  "Return parse and propertize call counts for MODE and TEXT at EOF."
  (with-temp-buffer
    (funcall mode)
    (insert text)
    (let* ((show-paren-when-point-inside-paren t)
           (show-paren-when-point-in-periphery t)
           (parses 0)
           (properties 0)
           (parse (lambda (&rest _) (setq parses (1+ parses))))
           (propertize (lambda (&rest _) (setq properties (1+ properties)))))
      (advice-add 'syntax-ppss :before parse)
      (advice-add 'syntax-propertize :before propertize)
      (unwind-protect
          (progn
            (should-not (show-paren--default))
            (list parses properties))
        (advice-remove 'syntax-ppss parse)
        (advice-remove 'syntax-propertize propertize)))))

(ert-deftest paren-lazy-state-fundamental ()
  (should (equal (paren-lazy-state-tests--calls 'fundamental-mode "words")
                 '(0 0))))

(ert-deftest paren-lazy-state-elisp ()
  (should (equal (paren-lazy-state-tests--calls 'emacs-lisp-mode "(+ 1 2) words")
                 '(0 0))))

(ert-deftest paren-lazy-state-comment ()
  (should (equal (paren-lazy-state-tests--calls 'emacs-lisp-mode ";; (x) words")
                 '(0 0))))

(ert-deftest paren-lazy-state-matches-in-comment ()
  (with-temp-buffer
    (emacs-lisp-mode)
    (insert ";; (test)")
    (let ((parse-sexp-ignore-comments t)
          (blink-matching-paren-distance 20))
      (string-match "test" "test")
      (let ((pos (point))
            (match (match-data)))
        (should (equal (show-paren--default) '(9 10 4 5 nil)))
        (should (= (point) pos))
        (should (equal (match-data) match))
        (should parse-sexp-ignore-comments)))))

;;; paren-lazy-state-tests.el ends here
