;;; kotlin-syntax-narrow-edit.el --- scaling probe  -*- lexical-binding: t -*-

(require 'scaling-kotlin-syntax
         (expand-file-name "../kotlin-syntax.el" (file-name-directory load-file-name)))

;; Repeated edits at the lower bound of the same small restriction. Measured
;; 0.60 extra instructions per row per step. 20 leaves room for indexing.
;; Eight edits keep the body over the harness's 1M-instruction floor.
(scaling-probe kotlin-syntax-narrow-edit :n 22000 :k 4 :slope 20
  :setup (let ((buffer (scaling--kotlin-syntax-at-tail
                        " scaling-kotlin-syntax-narrow" ""
                        "val text = \"value ${name}\"\n" n "val edit = 0\n")))
           (with-current-buffer buffer
             (narrow-to-region (point) (point-max)))
           buffer)
  :body (with-current-buffer it
          (dotimes (_ 8)
            (goto-char (point-min))
            (insert "x")
            (when (nth 8 (syntax-ppss))
              (error "Edit entered a string or comment")))))
