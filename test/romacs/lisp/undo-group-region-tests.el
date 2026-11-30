;;; undo-group-region-tests.el --- Undo in region past a combined change  -*- lexical-binding: t; -*-

;; `combine-change-calls' records its changes as one `apply' element. An
;; older element's position, when the group is not undone, follows each of
;; the group's own changes, as it would had they been recorded one by one.

(require 'ert)
(require 'replace)
(require 'sort)

(defmacro undo-group-region--in (text &rest body)
  "Run BODY in a buffer holding TEXT, its undo list empty, at its start."
  (declare (indent 1) (debug t))
  `(with-temp-buffer
     (buffer-enable-undo)
     (insert ,text)
     (set-buffer-modified-p nil)
     (setq buffer-undo-list nil)
     (goto-char (point-min))
     ,@body))

(defun undo-group-region--insert (at text)
  "Insert TEXT at AT as a command of its own."
  (save-excursion (goto-char at) (insert text))
  (undo-boundary))

(defun undo-group-region--undo (beg end &optional arg)
  "Undo ARG changes in the active region BEG to END.
Return the text, or the error and the text."
  (undo-boundary)
  (goto-char beg)
  (push-mark end t t)
  (let ((transient-mark-mode t) (last-command nil) (this-command 'undo))
    (condition-case err
        (progn (undo-only (or arg 1)) (buffer-string))
      (error (list (car err) (buffer-string))))))

(defun undo-group-region--by-lines (regexp)
  "Delete the lines matching REGEXP from point on, one change each."
  (save-excursion
    (while (re-search-forward regexp nil t)
      (delete-region (pos-bol) (progn (forward-line 1) (point))))))

(defconst undo-group-region--text "x\na\nx\nb12345\nx\nc\n")

(ert-deftest undo-group-region-older-edit-between-deletions ()
  (undo-group-region--in undo-group-region--text
    (undo-group-region--insert 11 "Z")
    (flush-lines "^x")
    (should (equal (buffer-string) "a\nb123Z45\nc\n"))
    (should (equal (undo-group-region--undo 5 8 2) "a\nb12345\nc\n"))
    (should (equal (list (point) (mark t)) '(7 7)))))

(ert-deftest undo-group-region-older-edit-anywhere ()
  "An insertion inside any kept line undoes alone, as after single deletions."
  (dolist (at '(4 9 10 11 12 17))
    (dolist (flush (list (lambda () (flush-lines "^x"))
                         (lambda () (undo-group-region--by-lines "^x"))))
      (undo-group-region--in undo-group-region--text
        (undo-group-region--insert at "Z")
        (funcall flush)
        (let ((z (save-excursion (goto-char (point-min)) (search-forward "Z") (1- (point)))))
          (should (equal (undo-group-region--undo z (1+ z) 2)
                         (replace-regexp-in-string "^x\n" "" undo-group-region--text))))))))

(ert-deftest undo-group-region-two-older-edits ()
  "Older edits before, between and after the group's deletions each undo alone."
  (dolist (undone '(0 1 2))
    (undo-group-region--in undo-group-region--text
      (dolist (at '(17 11 4))
        (undo-group-region--insert at "Z"))
      (flush-lines "^x")
      (let (zs)
        (save-excursion
          (goto-char (point-min))
          (while (search-forward "Z" nil t) (push (1- (point)) zs)))
        (setq zs (nreverse zs))
        (let* ((z (nth undone zs))
               (expected (concat (buffer-substring 1 z) (buffer-substring (1+ z) (point-max)))))
          (should (equal (undo-group-region--undo z (1+ z) 2) expected)))))))

(ert-deftest undo-group-region-covering-the-group ()
  (undo-group-region--in undo-group-region--text
    (flush-lines "^x")
    (should (equal (undo-group-region--undo 1 (point-max)) undo-group-region--text))
    (setq last-command 'undo)
    (undo-boundary)
    (let ((this-command 'undo-redo) (transient-mark-mode nil)) (undo-redo 1))
    (should (equal (buffer-string) "a\nb12345\nc\n"))))

(ert-deftest undo-group-region-redo-leaves-point ()
  "Redo of a group leaves point where the group is redone from."
  (undo-group-region--in "x\nk1\nx\nx\nk2\nx\nk3\nx"
    (keep-lines "^k")
    (undo-boundary)
    (let ((this-command 'undo) (last-command nil)) (undo-only 1))
    (setq last-command 'undo)
    (undo-boundary)
    (let ((this-command 'undo-redo)) (undo-redo 1))
    (should (equal (list (buffer-string) (point))
                   (list "k1\nk2\nk3\n" (if (fboundp 'romacs-instructions) 1 10))))))

(ert-deftest undo-group-region-covering-part-of-the-group ()
  "A region over part of a command's deletions undoes none of them."
  (skip-unless (fboundp 'romacs-instructions))
  (undo-group-region--in undo-group-region--text
    (flush-lines "^x")
    (should (equal (undo-group-region--undo 3 4) '(user-error "a\nb12345\nc\n")))))

(ert-deftest undo-group-region-part-with-an-older-edit ()
  "The older edit inside the region undoes; the group it does not cover stays."
  (skip-unless (fboundp 'romacs-instructions))
  (undo-group-region--in undo-group-region--text
    (undo-group-region--insert 11 "Z")
    (flush-lines "^x")
    (should (equal (undo-group-region--undo 2 8 2) "a\nb12345\nc\n"))))

(ert-deftest undo-group-region-combined-insertions ()
  "Any `combine-change-calls' command: two insertions around an older one."
  (undo-group-region--in "abcdef"
    (undo-group-region--insert 4 "Z")
    (combine-change-calls 1 (point-max)
      (save-excursion (goto-char 2) (insert "[[") (goto-char (point-max)) (insert "]]]")))
    (undo-boundary)
    (should (equal (buffer-string) "a[[bcZdef]]]"))
    (should (equal (undo-group-region--undo 6 7 2)
                   (if (fboundp 'romacs-instructions) "a[[bcdef]]]"
                     '(user-error "a[[bcZdef]]]"))))))

(ert-deftest undo-group-region-nested-group ()
  "A group inside a group gives its own changes, the latest first."
  (skip-unless (fboundp 'romacs-instructions))
  (let* ((inner '(apply 2 (3 . 3) undo--wrap-and-run-primitive-undo 3 3 (("x\n" . 3))))
         (outer `(apply 4 (1 . 3) undo--wrap-and-run-primitive-undo 1 3
                        (,inner ("y\n" . 1) (1 . 3)))))
    (should (equal (undo--add-deltas outer nil) '((1 . -2) (1 . 2) (3 . 2))))))

(ert-deftest undo-group-region-moved-group-counts-whole ()
  "A group whose bounds were adjusted since is one change, at its start."
  (skip-unless (fboundp 'romacs-instructions))
  (should (equal (undo--add-deltas '(apply 2 (5 . 5) undo--wrap-and-run-primitive-undo 3 3 (("x\n" . 3)))
                                   '((9 . 1)))
                 '((5 . 2) (9 . 1)))))

;;; undo-group-region-tests.el ends here
