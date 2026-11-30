;;; syntax-list-match-edit.el --- scaling probe  -*- lexical-binding: t -*-

;; The same after an edit near the opener that leaves the propertize
;; frontier at the edit, as `syntax-ppss-flush-cache' does: the scan
;; stops for `internal--syntax-propertize' there, which has nothing to
;; propertize (no `syntax-propertize-function') and moves the frontier to
;; the end, and folds the rest: nothing in N.
(scaling-probe syntax-list-match-edit :n 1000 :k 64 :budget 0.5
  :setup (with-current-buffer (scaling--syntax-buffer " scaling-list-match-edit" n)
           (setq-local parse-sexp-ignore-comments t)
           (goto-char (point-min))
           (insert "{\n")
           (goto-char (point-max))
           (insert "}\n")
           (setq-local parse-sexp-lookup-properties t)
           (setq-local syntax-propertize-function nil)
           (setq syntax-propertize--done (point-max))
           (scan-lists 1 1 0)
           (current-buffer))
  :body (with-current-buffer it
          (dotimes (_ 20)
            (goto-char 100)
            (insert "x")
            (setq syntax-propertize--done 100)
            (scan-lists 1 1 0))))
