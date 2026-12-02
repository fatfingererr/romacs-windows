;;; syntax-propertize-cut-tests.el --- A propertizing pass cut short -*- lexical-binding: t; -*-

;;; Commentary:

;; A quit or a throw out of `syntax-propertize' leaves the frontier where
;; the pass began, so that the next exact caller propertizes what it did
;; not; an error leaves it past the text, as in GNU.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'elisp-mode)
(require 'jit-lock)
(require 'eldoc)
(require 'python)

(defconst syntax-propertize-cut-tests--texts
  `((emacs-lisp-mode . ,(mapconcat (lambda (i) (format "(defun f%d (a)\n  \"Doc %d.\"\n  `(,a ,@b ?\\N{DASH} #s(r 1) (g x 'c)))\n\n" i i))
                                   (number-sequence 1 3000) ""))
    (python-mode . ,(mapconcat (lambda (i) (format "def f%d(a):\n    \"\"\"Doc's %d.\n    more\"\"\"\n    return 'x' + a\n\n" i i))
                               (number-sequence 1 400) ""))))

(defmacro syntax-propertize-cut-tests--each (&rest body)
  "BODY in a buffer of each text in its mode, MODE, the text ready to 400."
  (declare (indent 0) (debug t))
  `(pcase-dolist (`(,mode . ,text) syntax-propertize-cut-tests--texts)
     (ert-info ((symbol-name mode))
       (with-temp-buffer
         (insert text)
         (funcall mode)
         (syntax-propertize 400)
         ,@body))))

(defun syntax-propertize-cut-tests--exact-p ()
  "Whether exact answers are those of a fresh buffer of this text and mode."
  (let* ((text (save-restriction (widen) (buffer-substring-no-properties 1 (point-max))))
         (mode major-mode)
         (ask (lambda ()
                (save-restriction
                  (widen)
                  (let (found (pos 1))
                    (dolist (place (list (/ (point-max) 5) (/ (point-max) 2) (- (point-max) 9) (point-max)))
                      (let ((state (save-excursion (syntax-ppss place))))
                        (push (list (nth 0 state) (nth 1 state) (nth 3 state) (nth 4 state) (nth 8 state) (nth 9 state)) found)))
                    (while (setq pos (next-single-property-change pos 'syntax-table))
                      (push (cons pos (get-text-property pos 'syntax-table)) found))
                    found)))))
    (equal (funcall ask)
           (with-temp-buffer (insert text) (funcall mode) (funcall ask)))))

(defun syntax-propertize-cut-tests--cutting (exit)
  "A propertizer that does half its text and then calls EXIT, once."
  (let ((real syntax-propertize-function) (left 1))
    (lambda (start end)
      (if (= left 0)
          (funcall real start end)
        (setq left 0)
        (funcall real start (/ (+ start end) 2))
        (funcall exit)))))

(defun syntax-propertize-cut-tests--spin ()
  "Evaluate until a pending quit or input ends it."
  (let ((i 0)) (while (< i 100000) (setq i (1+ i))))
  (error "Nothing cut it"))

(defconst syntax-propertize-cut-tests--exits
  `((quit . ,(lambda () (signal 'quit nil)))
    (c-g . ,(lambda () (setq quit-flag t) (syntax-propertize-cut-tests--spin)))
    (throw . ,(lambda () (throw 'cut 'cut)))
    (input . ,(lambda () (setq quit-flag throw-on-input) (syntax-propertize-cut-tests--spin))))
  "What ends a pass, each by name.")

(defun syntax-propertize-cut-tests--end (exit function)
  "Call FUNCTION, which the pass's end by EXIT must leave: t if it did."
  (pcase exit
    ('input (eq t (while-no-input (funcall function) 'whole)))
    (_ (eq 'cut (catch 'cut (condition-case nil (progn (funcall function) 'whole) (quit 'cut)))))))

(ert-deftest syntax-propertize-cut-leaves-the-frontier-where-it-was ()
  (pcase-dolist (`(,name . ,exit) syntax-propertize-cut-tests--exits)
    (ert-info ((symbol-name name))
      (syntax-propertize-cut-tests--each
        (let ((before syntax-propertize--done))
          (setq syntax-propertize-function (syntax-propertize-cut-tests--cutting exit))
          (should (syntax-propertize-cut-tests--end name (lambda () (syntax-propertize (point-max)))))
          (should (<= syntax-propertize--done before))
          (should (syntax-propertize-cut-tests--exact-p)))))))

(ert-deftest syntax-propertize-cut-by-an-error-is-done ()
  (syntax-propertize-cut-tests--each
    (setq syntax-propertize-function (syntax-propertize-cut-tests--cutting (lambda () (error "Rule"))))
    (should-error (syntax-propertize (point-max)))
    (should (= syntax-propertize--done (point-max)))))

(ert-deftest syntax-propertize-cut-error-the-propertizer-handles ()
  ;; An error it handles itself says nothing of how the pass ends.
  (syntax-propertize-cut-tests--each
    (let ((before syntax-propertize--done))
      (setq syntax-propertize-function
            (syntax-propertize-cut-tests--cutting (lambda () (ignore-errors (error "Rule")) (signal 'quit nil))))
      (should (syntax-propertize-cut-tests--end 'quit (lambda () (syntax-propertize (point-max)))))
      (should (<= syntax-propertize--done before))
      (should (syntax-propertize-cut-tests--exact-p)))))

(ert-deftest syntax-propertize-cut-goes-back-to-where-the-pass-was-extended ()
  (syntax-propertize-cut-tests--each
    (add-hook 'syntax-propertize-extend-region-functions
              (lambda (start end) (and (> start 150) (cons 100 end))) nil t)
    (setq syntax-propertize-function (syntax-propertize-cut-tests--cutting (lambda () (signal 'quit nil))))
    (should (syntax-propertize-cut-tests--end 'quit (lambda () (syntax-propertize (point-max)))))
    (should (<= syntax-propertize--done 100))))

(ert-deftest syntax-propertize-cut-in-a-nested-call ()
  (syntax-propertize-cut-tests--each
    (let ((before syntax-propertize--done))
      (setq syntax-propertize-function
            (syntax-propertize-cut-tests--cutting
             (lambda () (syntax-propertize (point-max)) (syntax-ppss (/ (point-max) 2)) (signal 'quit nil))))
      (should (syntax-propertize-cut-tests--end 'quit (lambda () (syntax-ppss (point-max)))))
      (should (<= syntax-propertize--done before))
      (should (syntax-propertize-cut-tests--exact-p)))))

(ert-deftest syntax-propertize-cut-narrowed ()
  ;; To a start the frontier has passed, and to one it has not reached.
  (dolist (from '(-50 900))
    (syntax-propertize-cut-tests--each
      (let ((before syntax-propertize--done))
        (narrow-to-region (+ before from) (- (point-max) 100))
        (setq syntax-propertize-function (syntax-propertize-cut-tests--cutting (lambda () (signal 'quit nil))))
        (should (syntax-propertize-cut-tests--end 'quit (lambda () (syntax-propertize (point-max)))))
        (should (<= syntax-propertize--done before))
        (widen)
        (should (syntax-propertize-cut-tests--exact-p))))))

(ert-deftest syntax-propertize-cut-in-the-extension ()
  (syntax-propertize-cut-tests--each
    (let ((before syntax-propertize--done) (left 1))
      (add-hook 'syntax-propertize-extend-region-functions
                (lambda (&rest _) (when (= left 1) (setq left 0) (signal 'quit nil))) nil t)
      (should (syntax-propertize-cut-tests--end 'quit (lambda () (syntax-propertize (point-max)))))
      (should (<= syntax-propertize--done before))
      (should (syntax-propertize-cut-tests--exact-p)))))

(ert-deftest syntax-propertize-cut-each-idle-reader-then-exact ()
  (pcase-dolist (`(,reader . ,function)
                 `((eldoc . ,(lambda () (goto-char (- (point-max) 12)) (elisp--fnsym-in-current-sexp)))
                   (exact . ,(lambda () (font-lock-ensure (- (point-max) 100) (point-max))))
                   (display . ,(lambda () (jit-lock-function (- (point-max) 900))))))
    (pcase-dolist (`(,name . ,exit) syntax-propertize-cut-tests--exits)
      (ert-info ((format "%s %s" reader name))
        (with-temp-buffer
          ;; Font Lock leaves a hidden buffer alone.
          (rename-buffer "syntax-propertize-cut" t)
          (insert (cdr (assq 'emacs-lisp-mode syntax-propertize-cut-tests--texts)))
          (emacs-lisp-mode)
          (let ((noninteractive nil)) (font-lock-mode 1))
          (should jit-lock-mode)
          (syntax-propertize 400)
          (let ((before syntax-propertize--done))
            (setq syntax-propertize-function (syntax-propertize-cut-tests--cutting exit))
            (should (syntax-propertize-cut-tests--end name function))
            (should (<= syntax-propertize--done before))
            (should (syntax-propertize-cut-tests--exact-p))))))))

(provide 'syntax-propertize-cut-tests)
;;; syntax-propertize-cut-tests.el ends here
