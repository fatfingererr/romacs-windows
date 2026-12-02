;;; undo-auto-quiet-tests.el --- The edit funnel's undo-auto notice, skipped only when it changes nothing -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; Every undoable edit calls `undo-auto--undoable-change' in GNU.  Romacs's
;; edit funnel skips the call while it would change nothing: the buffer
;; already on `undo-auto--undoably-changed-buffers', the boundary timer set,
;; and both functions as simple.el defined them.  Whatever could observe the
;; call, or needs its effect, makes it.

(require 'ert)
(require 'nadvice)

(defmacro undo-auto-quiet-tests--with-buffer (&rest body)
  "Run BODY in a fresh buffer with undo on, its notice already made."
  (declare (indent 0))
  `(with-temp-buffer
     (setq buffer-undo-list nil)
     (insert "warm")
     ,@body))

(ert-deftest undo-auto-quiet-records-both-definitions ()
  (dolist (f '(undo-auto--undoable-change undo-auto--boundary-ensure-timer))
    (should (eq (get f 'romacs--undo-auto-definition) (symbol-function f)))))

(ert-deftest undo-auto-quiet-first-change-lists-and-arms ()
  (with-temp-buffer
    (setq buffer-undo-list nil)
    (let ((undo-auto--undoably-changed-buffers nil))
      (insert "a")
      (should (memq (current-buffer) undo-auto--undoably-changed-buffers))
      (should undo-auto-current-boundary-timer))))

(ert-deftest undo-auto-quiet-advice-on-the-notice-is-heard ()
  (let ((n 0))
    (undo-auto-quiet-tests--with-buffer
      (let ((count (lambda (&rest _) (setq n (1+ n)))))
        (advice-add 'undo-auto--undoable-change :before count)
        (unwind-protect (progn (insert "b") (insert "c"))
          (advice-remove 'undo-auto--undoable-change count))))
    (should (= n 2))))

(ert-deftest undo-auto-quiet-advice-on-the-timer-helper-is-heard ()
  (let ((n 0))
    (undo-auto-quiet-tests--with-buffer
      (let ((count (lambda (&rest _) (setq n (1+ n)))))
        (advice-add 'undo-auto--boundary-ensure-timer :before count)
        (unwind-protect (insert "b")
          (advice-remove 'undo-auto--boundary-ensure-timer count))))
    (should (= n 1))))

(ert-deftest undo-auto-quiet-a-cold-timer-is-armed ()
  (undo-auto-quiet-tests--with-buffer
    (let ((saved undo-auto-current-boundary-timer))
      (unwind-protect
          (progn
            (setq undo-auto-current-boundary-timer nil)
            (insert "b")
            (should undo-auto-current-boundary-timer))
        (when (and undo-auto-current-boundary-timer (not (eq saved undo-auto-current-boundary-timer)))
          (cancel-timer undo-auto-current-boundary-timer))
        (setq undo-auto-current-boundary-timer saved)))))

(ert-deftest undo-auto-quiet-a-dead-buffer-is-dropped ()
  (undo-auto-quiet-tests--with-buffer
    ;; As GNU's, the notice drops a dead buffer with another after it; a
    ;; last one stays.
    (let* ((dead (generate-new-buffer "dead"))
           (other (generate-new-buffer "other"))
           (undo-auto--undoably-changed-buffers (list dead other)))
      (unwind-protect
          (progn
            (kill-buffer dead)
            (insert "b")
            (should (equal undo-auto--undoably-changed-buffers (list (current-buffer) other))))
        (kill-buffer other)))))

(ert-deftest undo-auto-quiet-first-change-hook-still-runs ()
  (let ((n 0))
    (undo-auto-quiet-tests--with-buffer
      (set-buffer-modified-p nil)
      (add-hook 'first-change-hook (lambda () (setq n (1+ n))) nil t)
      (insert "b"))
    (should (= n 1))))

(ert-deftest undo-auto-quiet-undo-still-restores ()
  (undo-auto-quiet-tests--with-buffer
    (undo-boundary)
    (insert "b") (insert "c")
    (undo-boundary)
    ;; Past the boundary just made, where `primitive-undo' would stop.
    (primitive-undo 1 (cdr buffer-undo-list))
    (should (equal (buffer-string) "warm"))))

(ert-deftest undo-auto-quiet-a-cancelled-change-group-leaves-no-trace ()
  (with-temp-buffer
    (setq buffer-undo-list t)
    (insert "base")
    (let ((group (prepare-change-group)))
      (activate-change-group group)
      (insert "x")
      (cancel-change-group group))
    (should (equal (buffer-string) "base"))
    (should (eq buffer-undo-list t))))
