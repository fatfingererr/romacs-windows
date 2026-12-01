;;; kotlin-syntax-deep-edit.el --- scaling probe  -*- lexical-binding: t -*-

(require 'scaling-kotlin-syntax
         (expand-file-name "../kotlin-syntax.el" (file-name-directory load-file-name)))

;; The same local edit as the distance from its raw opener grows. Measured
;; 1.26 extra instructions per row per step. 20 leaves room for indexing.
(scaling-probe kotlin-syntax-deep-edit :n 22000 :k 4 :slope 20
  :setup (scaling--kotlin-syntax-at-tail
          " scaling-kotlin-syntax-deep" "val raw = \"\"\"\n"
          "Raw content with ${name} and \"quotes\".\n" n "edit here\n\"\"\"\n")
  :body (with-current-buffer it
          (dotimes (_ 4)
            (insert "x")
            (unless (nth 3 (syntax-ppss))
              (error "Edit left the raw literal")))))
