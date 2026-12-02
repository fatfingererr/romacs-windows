;;; command-dispatch-tests.el --- The command step's native dispatch -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; The command step runs `command-execute' and the undo boundary natively
;; while their Lisp is the world's own and would do nothing more
;; (crates/romacs-vm/src/command_loop/dispatch.rs).  These tests hold each
;; case to what the Lisp does.  None advises or redefines those functions:
;; that would send every later command through the Lisp for the rest of
;; the process.

;;; Code:

(require 'ert)

(defvar command-dispatch-tests--log nil)

(defmacro command-dispatch-tests--with-input (events &rest body)
  "Run BODY in a fresh buffer shown in the selected window, EVENTS queued,
then a recursive edit that runs them up to [f12]."
  (declare (indent 1) (debug (form body)))
  `(save-window-excursion
     (with-temp-buffer
       (set-window-buffer (selected-window) (current-buffer))
       (let ((unread-command-events ,events)
             (pre-command-hook nil)
             (post-command-hook nil)
             (command-error-function nil)
             (prefix-arg nil)
             (current-prefix-arg nil)
             (undo-auto--this-command-amalgamating nil)
             (command-dispatch-tests--log nil))
         (use-local-map (make-sparse-keymap))
         (local-set-key [f12] #'exit-recursive-edit)
         ,@body))))

(defun command-dispatch-tests--frames ()
  "The functions on the backtrace."
  (let (frames)
    (mapbacktrace (lambda (_evald function _args _flags) (push function frames)))
    frames))

(defun command-dispatch-tests--record ()
  "Log the prefix argument, whether `command-execute' is on the stack, as
it always is, and whether the Lisp request `romacs--command-execute' is."
  (interactive)
  (let ((frames (command-dispatch-tests--frames)))
    (push (list current-prefix-arg prefix-arg
                (and (memq 'command-execute frames) t)
                (and (memq 'romacs--command-execute frames) t))
          command-dispatch-tests--log)))

(ert-deftest command-dispatch-tests-native-and-prefixed ()
  "A plain command skips the Lisp; a prefix argument takes it, as before."
  (skip-unless (not (romacs--written-p 'command-execute)))
  (command-dispatch-tests--with-input (list 'f5 ?\C-u 'f5 'f12)
    (local-set-key [f5] #'command-dispatch-tests--record)
    (recursive-edit)
    (should (equal (reverse command-dispatch-tests--log) '((nil nil t nil) ((4) nil t t))))
    (should-not prefix-arg)))

(ert-deftest command-dispatch-tests-disabled ()
  "A disabled command runs `disabled-command-function' instead."
  (command-dispatch-tests--with-input (list 'f5 'f12)
    (defalias 'command-dispatch-tests--disabled #'command-dispatch-tests--record)
    (put 'command-dispatch-tests--disabled 'disabled t)
    (local-set-key [f5] 'command-dispatch-tests--disabled)
    (let ((disabled-command-function
           (lambda (&rest _) (push 'disabled command-dispatch-tests--log))))
      (recursive-edit))
    (should (equal command-dispatch-tests--log '(disabled)))))

(ert-deftest command-dispatch-tests-macro ()
  "A command whose function is a keyboard macro runs the macro."
  (command-dispatch-tests--with-input nil
    (defalias 'command-dispatch-tests--macro [f5])
    (local-set-key [f5] #'command-dispatch-tests--record)
    (local-set-key [f6] 'command-dispatch-tests--macro)
    (execute-kbd-macro [f6])
    (should (= (length command-dispatch-tests--log) 1))))

(ert-deftest command-dispatch-tests-obsolete ()
  "An obsolete command warns once, and runs."
  (command-dispatch-tests--with-input (list 'f5 'f12)
    (defalias 'command-dispatch-tests--old #'command-dispatch-tests--record)
    (put 'command-dispatch-tests--old 'command-execute-obsolete-warned nil)
    (put 'command-dispatch-tests--old 'byte-obsolete-info '(ignore nil "30.1"))
    (local-set-key [f5] 'command-dispatch-tests--old)
    (recursive-edit)
    (should (get 'command-dispatch-tests--old 'command-execute-obsolete-warned))
    (should (= (length command-dispatch-tests--log) 1))))

(ert-deftest command-dispatch-tests-undo-boundary ()
  "A change gets its boundary before the next command, in every changed
buffer; a list already at a boundary is left as it is."
  (let ((other (generate-new-buffer " *dispatch-other*")))
    (unwind-protect
        (command-dispatch-tests--with-input (list 'f5 'f5 'f12)
          (buffer-enable-undo)
          (with-current-buffer other (buffer-enable-undo) (insert "x"))
          (insert "a")
          (setq undo-auto--undoably-changed-buffers (list other))
          (local-set-key [f5] (lambda () (interactive)
                                (push buffer-undo-list command-dispatch-tests--log)))
          (recursive-edit)
          (let ((first (cadr command-dispatch-tests--log))
                (second (car command-dispatch-tests--log)))
            (should (null (car first)))
            (should (eq second first)))
          (should (null (car (buffer-local-value 'buffer-undo-list other))))
          (should-not undo-auto--undoably-changed-buffers))
      (kill-buffer other))))

(ert-deftest command-dispatch-tests-amalgamating ()
  "A command that amalgamates leaves the next boundary's cause
`amalgamate', and the flag is cleared."
  (command-dispatch-tests--with-input (list 'f5 'f6 'f12)
    (buffer-enable-undo)
    (local-set-key [f5] (lambda () (interactive) (insert "a") (undo-auto-amalgamate)))
    (local-set-key [f6] #'ignore)
    (recursive-edit)
    (should-not undo-auto--this-command-amalgamating)
    (should (consp undo-auto--last-boundary-cause))))

;; `call-interactively' reads a subr's spec in place, and skips
;; `handle-shift-selection' while it would do nothing.

(ert-deftest command-dispatch-tests-subr-spec ()
  "A subr's own spec takes the prefix argument; an `interactive-form'
property on an alias wins over it."
  (command-dispatch-tests--with-input (list ?\C-u ?3 'f5 'f6 'f12)
    (insert "abcdefghij")
    (goto-char 1)
    (defalias 'command-dispatch-tests--two 'forward-char)
    (put 'command-dispatch-tests--two 'interactive-form '(interactive (list 2)))
    (local-set-key [f5] #'forward-char)
    (local-set-key [f6] 'command-dispatch-tests--two)
    (local-set-key "\C-u" #'universal-argument)
    (recursive-edit)
    (should (= (point) 6))))

(ert-deftest command-dispatch-tests-shift-selection ()
  "A shift-translated motion selects; the next plain one deselects."
  (command-dispatch-tests--with-input (list 'S-f5 'S-f5 'f5 'f12)
    (insert "abcdefghij")
    (goto-char 1)
    (setq-local transient-mark-mode t)
    (let ((shift-select-mode t) (log nil))
      (local-set-key [f5] #'forward-char)
      (setq post-command-hook
            (list (lambda () (push (list (point) mark-active (and mark-active (mark))) log))))
      (recursive-edit)
      ;; The first entry is the hook's run as the recursive edit starts.
      (should (equal (reverse log) '((1 nil nil) (2 t 1) (3 t 1) (4 nil nil)))))))

(provide 'command-dispatch-tests)
;;; command-dispatch-tests.el ends here
