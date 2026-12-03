;;; show-paren-parity-tests.el --- Show Paren overlays against pinned GNU  -*- lexical-binding: t; -*-

;; The overlays `show-paren-function' leaves at every position of each case
;; in show-paren-gnu-record.el, under each set of options, compared with
;; pinned GNU's (show-paren-gnu.eld).

(require 'ert)

(eval-and-compile
  (defconst show-paren-parity--directory
    (file-name-directory (or load-file-name buffer-file-name)))
  (load (expand-file-name "show-paren-gnu-record.el" show-paren-parity--directory) nil t))

(defconst show-paren-parity--gnu
  (with-temp-buffer
    (insert-file-contents (expand-file-name "show-paren-gnu.eld" show-paren-parity--directory))
    (read (current-buffer))))

(ert-deftest show-paren-parity-overlays-match-gnu ()
  (let ((romacs (show-paren-parity--record)) differences)
    (should (= (length romacs) (length show-paren-parity--gnu)))
    (cl-loop for (name options gnu) in show-paren-parity--gnu
             for (_ _ shown) in romacs
             unless (equal shown gnu)
             do (push (list name options
                            :gnu (cl-set-difference gnu shown :test #'equal)
                            :romacs (cl-set-difference shown gnu :test #'equal))
                      differences))
    (should-not (nreverse differences))))

(ert-deftest show-paren-parity-repeat-run-keeps-overlays ()
  ;; A second run with nothing changed skips the work and leaves the
  ;; overlays as the first left them; a changed option runs again.
  (with-temp-buffer
    (insert "(a [b] c)")
    (text-mode)
    (let ((show-paren-mode t))
      (goto-char (point-max))
      (show-paren-function)
      (let ((shown (show-paren-parity--overlay show-paren--overlay)))
        (should (equal shown '(1 2 show-paren-match 1000)))
        (show-paren-function)
        (should (equal (show-paren-parity--overlay show-paren--overlay) shown))
        (let ((show-paren-style 'expression))
          (show-paren-function)
          (should (equal (show-paren-parity--overlay show-paren--overlay)
                         '(1 10 show-paren-match-expression 1000))))
        (with-temp-buffer
          (insert "(x)")
          (show-paren-function)
          (should (show-paren-parity--overlay show-paren--overlay)))
        (show-paren-function)
        (should (equal (show-paren-parity--overlay show-paren--overlay) shown))
        (show-paren-mode -1)
        (should-not (show-paren-parity--overlay show-paren--overlay))
        (show-paren-mode 1)
        (show-paren-function)
        (should (equal (show-paren-parity--overlay show-paren--overlay) shown))))))

;;; show-paren-parity-tests.el ends here
