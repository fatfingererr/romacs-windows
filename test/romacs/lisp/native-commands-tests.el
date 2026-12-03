;;; native-commands-tests.el --- Native command twins against their Lisp  -*- lexical-binding: t -*-

;; The command loop calls a native twin in place of a command's Lisp while
;; that Lisp is the world's own (command_loop/dispatch.rs `native').  Each
;; case here runs the Lisp and the twin from the same state and compares
;; what they leave.

(require 'ert)
(require 'cl-lib)

(defconst native-commands--other-window
  (cons (symbol-function 'other-window) (romacs--native-command 'other-window))
  "The Lisp `other-window' and its twin, taken before any test rebinds a
function the twin's dispatch checks.")

(defun native-commands--windows (layout)
  "Split the frame's one window as LAYOUT says: the window list."
  (delete-other-windows)
  (dotimes (_ (car layout)) (split-window (get-largest-window) nil (quote right)))
  (pcase-dolist (`(,index . ,parameters) (cdr layout))
    (pcase-dolist (`(,key . ,value) parameters)
      (set-window-parameter (nth index (window-list)) key value)))
  (window-list))

(defun native-commands--other-window-run (function layout args &optional bindings)
  "FUNCTION's call on ARGS over LAYOUT under BINDINGS, an alist of
variables: its value or error, the selected window's index and the
messages it showed."
  (save-window-excursion
    (let* ((windows (native-commands--windows layout))
           (messages nil)
           (result (cl-progv (mapcar #'car bindings) (mapcar #'cdr bindings)
                     (cl-letf (((symbol-function 'message)
                                (lambda (format &rest args) (push (apply #'format format args) messages))))
                       (condition-case err (apply function args) (error (list 'error err)))))))
      (list result (cl-position (selected-window) windows) messages))))

(ert-deftest native-commands-other-window-matches-lisp ()
  (pcase-let ((`(,lisp . ,native) native-commands--other-window))
    (should (subrp native))
    (let ((custom (lambda (count all-frames) (list 'custom count all-frames)))
          differences)
      (dolist (case `(((0) (1 nil t) ((noninteractive . nil)))
                      ((0) (1 nil t))
                      ((2) (1)) ((2) (2)) ((2) (3)) ((2) (7)) ((2) (0))
                      ((2) (-1)) ((2) (-2)) ((2) (-5))
                      ((2 (1 (no-other-window . t))) (1))
                      ((2 (1 (no-other-window . t))) (2))
                      ((2 (1 (no-other-window . t))) (-1))
                      ((2 (1 (no-other-window . t)) (2 (no-other-window . t))) (1 nil t)
                       ((noninteractive . nil)))
                      ((2 (1 (no-other-window . t)) (2 (no-other-window . t))) (-3))
                      ((2 (1 (no-other-window . t))) (1) ((ignore-window-parameters . t)))
                      ((2 (0 (other-window . ,custom))) (2 visible))
                      ((2 (0 (other-window . ,custom))) (1) ((ignore-window-parameters . t)))
                      ((3 (2 (no-other-window . t))) (-1 nil t))))
        (pcase-let* ((`(,layout ,args ,bindings) case)
                     (want (native-commands--other-window-run lisp layout args bindings))
                     (got (native-commands--other-window-run native layout args bindings)))
          (unless (equal want got) (push (list case :lisp want :native got) differences))))
      (should-not differences))))

(ert-deftest native-commands-yield-to-advice ()
  ;; Advice on a function the twin does not call by name sends the loop
  ;; back to the Lisp, for the rest of the session.
  (should (romacs--native-command 'other-window))
  (should-not (romacs--native-command 'forward-char))
  (advice-add 'next-window :around #'funcall '((name . native-commands-test)))
  (unwind-protect (should-not (romacs--native-command 'other-window))
    (advice-remove 'next-window 'native-commands-test)))

;;; native-commands-tests.el ends here
