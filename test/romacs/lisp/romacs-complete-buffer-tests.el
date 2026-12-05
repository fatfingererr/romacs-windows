;;; romacs-complete-buffer-tests.el --- Buffer switch candidates -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'cl-lib)
(require 'romacs-complete)
(require 'romacs-fzf)

(defvar buffer-name-history)

(ert-deftest romacs-buffer-completion-queries-do-not-list-buffers ()
  (let ((table (internal-complete-buffer-except))
        (predicate (lambda (_) (ert-fail "A query called the completion predicate"))))
    (cl-letf (((symbol-function 'buffer-list)
               (lambda (&rest _) (ert-fail "A query walked the buffer list"))))
      (should (equal (completion-boundaries "s" table predicate "u") '(0 . 1)))
      (should (eq (completion-metadata-get (completion-metadata "s" table predicate)
                                           'category)
                  'buffer)))))

(defun romacs-buffer-completion-tests--rows (table)
  (with-temp-buffer
    (dolist (var romacs-complete--locals)
      (set (make-local-variable (car var)) (cdr var)))
    (let ((minibuffer-completion-table table)
          (minibuffer-completion-predicate nil)
          (minibuffer-history-variable 'buffer-name-history)
          (minibuffer-default "subr.el")
          (buffer-name-history '("simple.el" "subr.el"))
          (completion-styles '(fzf))
          (completion-category-defaults nil)
          (completion-category-overrides nil)
          (romacs-complete-count 12)
          (keys "subrfilesimple"))
      (cl-letf (((symbol-function 'romacs-complete--window-width) (lambda () 100)))
        (cl-loop for end from 1 to (length keys)
                 for input = (substring keys 0 end)
                 for state = (let ((romacs-complete--metadata (completion-metadata input table nil)))
                               (romacs-complete--compute (cons input end)))
                 do (dolist (pair state) (set (car pair) (cdr pair)))
                 collect (list input romacs-complete--candidates
                               (romacs-complete--arrange-candidates)
                               romacs-complete--current-line))))))

(ert-deftest romacs-buffer-switch-preserves-candidate-order-and-rows ()
  (let* ((excluded "subrfile")
         (buffers (mapcar #'get-buffer-create
                          (append (list excluded "subr.el" "simple.el" "subrfilesimple.el"
                                        "subr-file-simple.el" "subr-file.el" " *subrfilesimple*")
                                  (cl-loop for n below 16 collect (format "su-example-%02d.el" n)))))
         (reference (apply-partially #'completion-table-with-predicate
                                     #'internal-complete-buffer
                                     (lambda (entry) (not (equal (car entry) excluded))) nil)))
    (unwind-protect
        (let ((expected (romacs-buffer-completion-tests--rows reference))
              (actual (romacs-buffer-completion-tests--rows
                       (internal-complete-buffer-except excluded))))
          (should (= (length actual) 14))
          (should (= (length (nth 2 (car actual))) 12))
          (dolist (pair (cl-mapcar #'cons actual expected))
            (should (equal-including-properties (car pair) (cdr pair)))))
      (mapc #'kill-buffer buffers))))

(ert-deftest romacs-complete-insert-replaces-only-the-field-at-point ()
  "A term completed amid the input keeps the input after it."
  (with-temp-buffer
    (dolist (var romacs-complete--locals)
      (set (make-local-variable (car var)) (cdr var)))
    (let ((minibuffer-completion-table
           (lambda (string pred action)
             (pcase action
               (`(boundaries . ,suffix)
                `(boundaries ,(string-match-p "[^ ]*\\'" string)
                             . ,(or (string-match-p " " suffix) (length suffix))))
               (_ (let ((start (string-match-p "[^ ]*\\'" string)))
                    (completion-table-with-context
                     (substring string 0 start) '("from:alice" "from:bob")
                     (substring string start) pred action))))))
          (minibuffer-completion-predicate nil)
          (completion-styles '(basic))
          (completion-category-defaults nil)
          (completion-category-overrides nil))
      (insert "is:unread from:al tag:inbox")
      (goto-char 18)
      (dolist (pair (romacs-complete--compute (cons (buffer-string) (1- (point)))))
        (set (car pair) (cdr pair)))
      (romacs-complete-insert)
      (should (equal (buffer-string) "is:unread from:alice tag:inbox"))
      (should (= (point) 21)))))

(ert-deftest romacs-complete-layer-stays-inside-its-frame ()
  "A window at the frame's top under a 3-line (81 px) minibuffer window
puts the layer's top above the frame; it is kept inside, as the right
and bottom edges keep it."
  (let* ((border 8) (window-top 6) (line 27) (mini 81)
         (top (- (+ window-top line) mini (* 2 border))))
    (should (< top 0))
    (should (equal (romacs-complete--fit (list 6 top 940 (+ mini (* 10 line))) border 1920 1080)
                   (list 6 0 940 351)))
    (should (equal (romacs-complete--fit (list 966 700 940 500) border 1920 1080)
                   (list 964 564 940 500)))
    (should (equal (romacs-complete--fit (list 10 10 3000 2000) border 1920 1080)
                   (list 0 0 1904 1064)))))

(provide 'romacs-complete-buffer-tests)
;;; romacs-complete-buffer-tests.el ends here
