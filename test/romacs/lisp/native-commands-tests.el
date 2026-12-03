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

;; keyboard-quit

(defconst native-commands--keyboard-quit
  (cons (symbol-function 'keyboard-quit) (romacs--native-command 'keyboard-quit))
  "The Lisp `keyboard-quit' and its twin.")

(defun native-commands--keyboard-quit-run (function setup)
  "FUNCTION's call after SETUP in a fresh buffer: its signal, the
variables it may change and the watcher calls it made."
  (with-temp-buffer
    (insert "one two three")
    (let ((saved-region-selection "saved")
          (transient-mark-mode t)
          (defining-kbd-macro nil)
          (debug-on-quit nil)
          (calls nil))
      (funcall setup)
      (let ((watch (lambda (symbol value op _where) (push (list symbol value op) calls))))
        (when (get 'native-commands 'watch)
          (add-variable-watcher 'saved-region-selection watch))
        (unwind-protect
            (list (condition-case err (progn (funcall function) 'returned) (quit (list 'quit err)))
                  saved-region-selection mark-active defining-kbd-macro calls)
          (remove-variable-watcher 'saved-region-selection watch))))))

(ert-deftest native-commands-keyboard-quit-matches-lisp ()
  (pcase-let ((`(,lisp . ,native) native-commands--keyboard-quit))
    (should (subrp native))
    (let (differences)
      (dolist (setup (list #'ignore
                           (lambda () (set-mark 2) (activate-mark))
                           (lambda () (setq debug-on-quit t))
                           (lambda () (setq saved-region-selection nil))
                           (lambda () (put 'native-commands 'watch t))))
        (let ((want (native-commands--keyboard-quit-run lisp setup))
              (got (native-commands--keyboard-quit-run native setup)))
          (put 'native-commands 'watch nil)
          (unless (equal want got) (push (list setup :lisp want :native got) differences))))
      (should-not differences))))

;; `deactivate-mark' is also a variable every command sets, so its
;; function cell cannot be told unwritten: the twin calls it, advice and
;; all, instead of standing in for it.
(ert-deftest native-commands-keyboard-quit-calls-deactivate-mark ()
  (setq deactivate-mark nil)
  (let ((native (romacs--native-command 'keyboard-quit)) calls)
    (should native)
    (advice-add 'deactivate-mark :before (lambda (&rest _) (push 'deactivate calls)) '((name . native-commands-test)))
    (unwind-protect
        (with-temp-buffer
          (let ((mark-active nil) (defining-kbd-macro nil) (debug-on-quit nil))
            (should (equal (condition-case err (funcall native) (quit err)) '(quit)))))
      (advice-remove 'deactivate-mark 'native-commands-test))
    (should (equal calls '(deactivate)))))

;; scroll-up and scroll-down

(defun native-commands--scroll-run (function setup)
  "FUNCTION's call after SETUP in a buffer of short and long lines in the
selected window: its error, point and the window start."
  (save-window-excursion
    (delete-other-windows)
    (with-current-buffer (get-buffer-create " *native-commands-scroll*")
      (erase-buffer)
      (dotimes (i 300)
        (insert (format "%d %s\n" i (make-string (* 7 (% i 5)) ?x))))
      (set-window-buffer nil (current-buffer))
      (set-buffer (window-buffer))
      (goto-char (point-min))
      (set-window-start nil (point-min))
      (let ((scroll-margin 0) (maximum-scroll-margin 0.25) (next-screen-context-lines 2)
            (scroll-preserve-screen-position nil))
        (funcall setup)
        (let ((result (condition-case err (funcall function) (error (list 'error (car err))))))
          (list result (point) (window-start)))))))

(ert-deftest native-commands-scroll-matches-lisp ()
  (let (differences (cases 0))
    (dolist (place '((1 . 1) (1 . 40) (500 . 520) (500 . 900) (500 . 100)
                     (2000 . 2005) (2000 . 2300) (3000 . 3100)
                     (4700 . 4750) (4900 . 4990) (5100 . 5150) (5400 . 9999) (5580 . 9999)))
      (dolist (arg '(nil - 0 1 3 -3 40 -40 1000))
        (dolist (direction '(1 -1))
          (dolist (options '(() ((scroll-margin . 3)) ((scroll-margin . 30) (maximum-scroll-margin . 0.5))
                             ((next-screen-context-lines . 0)) ((next-screen-context-lines . 50))))
            (let* ((setup (lambda ()
                            (dolist (o options) (set (car o) (cdr o)))
                            (set-window-start nil (save-excursion (goto-char (min (car place) (point-max))) (line-beginning-position)))
                            (goto-char (min (cdr place) (point-max)))))
                   (want (native-commands--scroll-run (lambda () (romacs--scroll-command nil arg direction)) setup))
                   (got (native-commands--scroll-run (lambda () (if (= direction 1) (scroll-up arg) (scroll-down arg))) setup)))
              (setq cases (1+ cases))
              (unless (equal want got)
                (push (list place arg direction options :lisp want :native got) differences)))))))
    (should (> cases 700))
    (should-not differences)))

(ert-deftest native-commands-scroll-commands ()
  (should (romacs--native-command 'scroll-up-command))
  (should (romacs--native-command 'scroll-down-command))
  ;; With `scroll-error-top-bottom' the twin hands the case to the Lisp,
  ;; which moves to the end rather than signalling.
  (should (equal (native-commands--scroll-run
                  (lambda () (let ((scroll-error-top-bottom t)) (funcall (romacs--native-command 'scroll-up-command))))
                  (lambda () (set-window-start nil 4000) (goto-char 4000)))
                 (native-commands--scroll-run
                  (lambda () (let ((scroll-error-top-bottom t)) (scroll-up-command)))
                  (lambda () (set-window-start nil 4000) (goto-char 4000))))))

;;; native-commands-tests.el ends here
