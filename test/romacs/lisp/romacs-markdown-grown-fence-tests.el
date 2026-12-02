;;; romacs-markdown-grown-fence-tests.el --- Native fence growth  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'cl-lib)
(require 'ert)
(require 'romacs-markdown)

(defun romacs-markdown-grown-fence-tests--fontify (&optional from)
  "Call the native region fontifier with FROM and return CODES."
  (with-silent-modifications
    (cddr (romacs-markdown--fontify (point-min) (point-max) romacs-markdown-faces from))))

(ert-deftest romacs-markdown-grown-fence-codes-keep-the-faced-prefix ()
  "A grown fence reports where, and its faced start is left alone."
  (with-temp-buffer
    (insert "```rust\n")
    (let ((body (point)))
      (insert "fn café() {}\n")
      (let ((grown-from (point)))
        (insert "fn m")
        (romacs-markdown-grown-fence-tests--fontify)
        (let* ((prefix-face '(bold romacs-markdown-code-block))
               (from (point)))
          (put-text-property body grown-from 'face prefix-face)
          (insert "ain() {}\n")
          (should (equal (romacs-markdown-grown-fence-tests--fontify from)
                         (list (list "rust" body (point-max) grown-from))))
          (should-not (text-property-not-all body grown-from 'face prefix-face))
          (should (eq (get-text-property grown-from 'face) 'romacs-markdown-code-block))
          (should (eq (get-text-property (1- (point-max)) 'face) 'romacs-markdown-code-block)))))))

(ert-deftest romacs-markdown-grown-fence-codes-fall-back-to-full-body ()
  "A fence that is written whole says so: no place it grew from."
  (let ((failures
         (cl-loop for (name from bad-face) in
                  '((absent nil nil)
                    (before 1 nil)
                    (at-body 9 nil)
                    (on-first-line 10 nil)
                    (first-face 16 (9 romacs-markdown-code-block bold))
                    (first-face-missing 16 (9))
                    (last-prefix-face 16 (12 bold))
                    (last-prefix-face-missing 16 (12)))
                  for actual = (with-temp-buffer
                                 (let ((text "```rust\nabc\ndef\n"))
                                   (insert (substring text 0 (if from (1- from) (length text))))
                                   (romacs-markdown-grown-fence-tests--fontify)
                                   (when from (insert (substring text (1- from)))))
                                 (when bad-face
                                   (put-text-property (car bad-face) (1+ (car bad-face))
                                                      'face (cdr bad-face)))
                                 (romacs-markdown-grown-fence-tests--fontify from))
                  unless (equal actual '(("rust" 9 17 nil)))
                  collect (cons name actual))))
    (should (null failures))))

(ert-deftest romacs-markdown-grown-fence-codes-reject-indented-code ()
  "Indented code is written whole."
  (with-temp-buffer
    (insert "    abc\n")
    (romacs-markdown-grown-fence-tests--fontify)
    (let ((from (point)))
      (insert "    def\n")
      (should (equal (romacs-markdown-grown-fence-tests--fontify from)
                     (list (list nil 5 (point-max) nil)))))))

(provide 'romacs-markdown-grown-fence-tests)
;;; romacs-markdown-grown-fence-tests.el ends here
