;;; romacs-agent-markdown-fence-cost-tests.el --- Face writes per append  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'cl-lib)
(require 'ert)
(require 'romacs-agent-log-faces)
(require 'romacs-treesit-code)
(require 'treesit)

(defun romacs-agent-markdown-fence-cost-tests--measure (before action)
  "Measure face work in the current buffer when ACTION changes BEFORE onward.
Count Lisp face writes overlapping the old prefix and all Lisp face
runs replayed into the reply.  Also count the tree-sitter fontification
range and effective native property edits, wherever they occur."
  (let ((target (current-buffer))
        (outside 0) (runs 0) (tree 0) (native 0)
        (add (symbol-function 'add-face-text-property))
        (put (symbol-function 'put-text-property))
        (fontify (symbol-function 'treesit-font-lock-fontify-region))
        (markdown (symbol-function 'romacs-markdown--fontify)))
    (cl-flet ((record (beg end object)
                (when (and (eq (or object (current-buffer)) target) (< beg end))
                  (cl-incf runs)
                  (when (< beg before) (cl-incf outside)))))
      (cl-letf (((symbol-function 'add-face-text-property)
                 (lambda (beg end face &optional append object)
                   (record beg end object)
                   (funcall add beg end face append object)))
                ((symbol-function 'put-text-property)
                 (lambda (beg end key value &optional object)
                   (when (eq key 'face) (record beg end object))
                   (funcall put beg end key value object)))
                ((symbol-function 'treesit-font-lock-fontify-region)
                 (lambda (beg end &optional loudly)
                   (cl-incf tree (- end beg))
                   (funcall fontify beg end loudly)))
                ((symbol-function 'romacs-markdown--fontify)
                 (lambda (&rest args)
                   (let ((tick (buffer-modified-tick)))
                     (prog1 (apply markdown args)
                       (cl-incf native (- (buffer-modified-tick) tick)))))))
        (funcall action)))
    (list :outside outside :runs runs :tree tree :native native)))

(defun romacs-agent-markdown-fence-cost-tests--appends (language line kib &optional head)
  "Measure two single-line appends to a LANGUAGE fence of about KIB KiB.
HEAD is text before it."
  (with-current-buffer (generate-new-buffer " *markdown cost*")
    (unwind-protect
        (progn
          (insert (or head "") "```" language "\n")
          (let ((seed-line (concat (substring line 0 -1) (make-string 58 ?\s) "\n")))
            (dotimes (_ (ceiling (* kib 1024) (length seed-line))) (insert seed-line)))
          (romacs-agent-log-faces--reface (point-min) (point-max))
          (should-not romacs-agent-log-faces--failed)
          (let ((body-size (- (buffer-size) (+ 4 (length language)))))
            (cl-loop for chunk in (list line line)
                     for from = (point-max)
                     do (goto-char from) (insert chunk)
                     for work = (romacs-agent-markdown-fence-cost-tests--measure
                                 from (lambda () (romacs-agent-log-faces--reface
                                                  (point-min) (point-max))))
                     do (should-not romacs-agent-log-faces--failed)
                     collect (cons body-size work)
                     do (cl-incf body-size (length chunk)))))
      (kill-buffer (current-buffer)))))

(ert-deftest romacs-agent-markdown-fence-cost-counter-control ()
  "Passes now and verifies both face APIs and the old-prefix boundary."
  (with-temp-buffer
    (insert "```\nx\n")
    (should (equal (romacs-agent-markdown-fence-cost-tests--measure
                    5 (lambda () (add-face-text-property 2 5 'bold)
                        (put-text-property 4 6 'face 'italic)
                        (put-text-property 5 6 'face 'bold)
                        (put-text-property 2 3 'help-echo "other property")
                        (treesit-font-lock-fontify-region 2 5)))
                   '(:outside 2 :runs 3 :tree 3 :native 0)))
    (should (> (plist-get
                (romacs-agent-markdown-fence-cost-tests--measure
                 5 (lambda () (romacs-markdown-fontify-region (point-min) (point-max))))
                :native)
               0))))

(defun romacs-agent-markdown-fence-cost-tests--check (language line)
  "Check bounded face work for similarly sized LANGUAGE appends of LINE."
  (let* ((rust (equal language "rust"))
         ;; A lexed fence is gone over once, its first time grown.
         (samples (cl-loop for kib in '(2 20 80)
                           for appends = (romacs-agent-markdown-fence-cost-tests--appends language line kib)
                           append (if rust appends (cdr appends)))))
    (message "Fence face work %s (body bytes before append . counts): %S" language samples)
    (should-not
     (cl-loop for (_ . work) in samples
              unless (and (zerop (plist-get work :outside))
                          (<= 1 (plist-get work :runs) 24)
                          (<= (plist-get work :native) 12)
                          (if rust
                              (<= (length line) (plist-get work :tree) (* 3 (length line)))
                            (zerop (plist-get work :tree))))
              collect work))))

(ert-deftest romacs-agent-markdown-fence-cost-rust-append ()
  "An append to a rust fence writes by what came, not by the fence."
  (should (romacs-treesit-code-language-p 'rust))
  (romacs-agent-markdown-fence-cost-tests--check "rust" "fn f() { let n = 1; }\n"))

(ert-deftest romacs-agent-markdown-fence-cost-elisp-append ()
  "An append to an Emacs Lisp fence writes by what came, not by the fence."
  (should-not (romacs-treesit-code-language-p 'emacs-lisp))
  (romacs-agent-markdown-fence-cost-tests--check "elisp" "(defun f () \"text\")\n"))

(ert-deftest romacs-agent-markdown-fence-cost-quoted-fence-before ()
  "A quoted fence, coloured whole each time, leaves the growing one its line."
  (let ((work (cdadr (romacs-agent-markdown-fence-cost-tests--appends
                      "elisp" "(defun f () \"text\")\n" 20 "> ```elisp\n> (list 1)\n> ```\n"))))
    (should (<= (plist-get work :runs) 24))))

(provide 'romacs-agent-markdown-fence-cost-tests)
;;; romacs-agent-markdown-fence-cost-tests.el ends here
