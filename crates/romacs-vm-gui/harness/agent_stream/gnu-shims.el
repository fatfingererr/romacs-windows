;;; gnu-shims.el --- The least the pinned GNU needs to run stream.el  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Each stands in for something Romacs does natively; its cost is GNU's.

;;; Code:

;; Romacs frames a process's output in lines (`set-process-framing'): the
;; filter gets a list of whole lines.  Here a Lisp filter does it.
(unless (fboundp 'set-process-framing)
  (defun set-process-framing (process _how &optional _limit)
    (let ((filter (process-filter process)) (pending ""))
      (set-process-filter
       process
       (lambda (proc string)
         (let ((lines (split-string (concat pending string) "\n")))
           (setq pending (car (last lines)))
           (when (cdr lines)
             (funcall filter proc (mapcar (lambda (l) (concat l "\n")) (butlast lines))))))))
    process))

;; Romacs's window-change bookkeeping (lisp/vm/window-change.el), read by
;; romacs-animate: no window changes in batch.
(unless (fboundp 'romacs--window-old-buffers)
  (defun romacs--window-old-buffers (_frame) nil))

;;; gnu-shims.el ends here
