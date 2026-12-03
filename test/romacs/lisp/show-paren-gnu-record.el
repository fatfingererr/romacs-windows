;;; show-paren-gnu-record.el --- Record GNU's Show Paren overlays  -*- lexical-binding: t; -*-

;; Run from the repository root with the pinned oracle:
;;   "$ROMACS_GNU_ORACLE" -Q --batch -l test/romacs/lisp/show-paren-gnu-record.el \
;;     -f show-paren-gnu-record > test/romacs/lisp/show-paren-gnu.eld
;; show-paren-parity-tests.el runs the same cases and compares.

(require 'paren)
(require 'org)

(defconst show-paren-parity--cases
  '((text-plain text-mode "Words (a [b] c) and {d} end.\n  (indented) \n\t(tab)\t\n")
    (text-multibyte text-mode "αβγ (δ [ε] ζ) η\nλ (μ\n")
    (text-adjacent text-mode "(a)(b) [c](d)")
    (text-unbalanced text-mode "(a (b c)\nx y) z]\n")
    (text-mismatch text-mode "(a] [b) {c}")
    (elisp-escapes emacs-lisp-mode "(list ?\\( ?\\) \"a\\\"(b\" foo\\(bar)\n'(x) `(y ,z)\n")
    (elisp-comments emacs-lisp-mode ";; (a) b\n(c ; )\n d)\n  (e\n   f)  \n")
    (elisp-strings emacs-lisp-mode "(setq x \"abc (def) ghi\")\n(foo \"(\" \")\")\n")
    (elisp-narrowed emacs-lisp-mode "(setq x \"abc (def) ghi\")\n(foo \"(\" \")\")\n" 13 40)
    (org org-mode "* Head (a)\nText $x^2$ (b [c]) d.\n- item (e\n#+begin_src elisp\n(f)\n#+end_src\n"))
  "Each (NAME MODE TEXT [BEG END]): a buffer in MODE holding TEXT, narrowed
to BEG..END when given.")

(defconst show-paren-parity--options
  '((default)
    (inside (show-paren-when-point-inside-paren . t))
    (periphery (show-paren-when-point-in-periphery . t))
    (expression (show-paren-style . expression))
    (no-openparen (show-paren-highlight-openparen . nil))
    (distance-nil (blink-matching-paren-distance . nil))
    (distance-small (blink-matching-paren-distance . 4))
    (not-in-strings (show-paren-not-in-comments-or-strings . all)))
  "Each (NAME (VARIABLE . VALUE)...): the options a pass binds.")

(defun show-paren-parity--overlay (overlay)
  "OVERLAY's start, end, face and priority, or nil when not in this buffer."
  (when (eq (overlay-buffer overlay) (current-buffer))
    (list (overlay-start overlay) (overlay-end overlay)
          (overlay-get overlay 'face) (overlay-get overlay 'priority))))

(defun show-paren-parity--pass (bindings)
  "Run `show-paren-function' at each accessible position under BINDINGS.
Return (POS OVERLAY OVERLAY-1) for each position that shows anything."
  (let ((show-paren-mode t) shown)
    (cl-progv (mapcar #'car bindings) (mapcar #'cdr bindings)
      (show-paren--delete-overlays)
      (dotimes (i (1+ (- (point-max) (point-min))))
        (goto-char (+ (point-min) i))
        (show-paren-function)
        (let ((overlay (show-paren-parity--overlay show-paren--overlay))
              (overlay-1 (show-paren-parity--overlay show-paren--overlay-1)))
          (when (or overlay overlay-1)
            (push (list (point) overlay overlay-1) shown)))))
    (nreverse shown)))

(defun show-paren-parity--record ()
  "Each case's passes: ((CASE OPTIONS SHOWN)...)."
  (let (record)
    (dolist (case show-paren-parity--cases)
      (pcase-let ((`(,name ,mode ,text ,beg ,end) case))
        (with-temp-buffer
          (insert text)
          (funcall mode)
          (when beg (narrow-to-region beg end))
          (dolist (options show-paren-parity--options)
            (push (list name (car options) (show-paren-parity--pass (cdr options)))
                  record)))))
    (nreverse record)))

(defun show-paren-gnu-record ()
  "Print the record for show-paren-gnu.eld."
  (princ ";; Pinned GNU Emacs recording. See show-paren-gnu-record.el.\n(\n")
  (dolist (entry (show-paren-parity--record))
    (prin1 entry)
    (terpri))
  (princ ")\n"))

;;; show-paren-gnu-record.el ends here
