;;; lisp-definition-face-tests.el --- Tests for Lisp definition highlighting -*- lexical-binding: t; -*-

(require 'ert)
(require 'lisp-mode)
(require 'elisp-mode)
(require 'font-lock)

(defconst lisp-definition-face-tests--old-form
  '(let ((type (get (intern-soft (match-string 1)) 'lisp-define-type)))
     (cond ((eq type 'var) 'font-lock-variable-name-face)
           ((eq type 'type) 'font-lock-type-face)
           ((or (not (match-string 2))
                (and (match-string 2) (match-string 4)))
            'font-lock-function-name-face))))

(defun lisp-definition-face-tests--face-form (keyword)
  (cadr (assq 3 (cdr keyword))))

(defun lisp-definition-face-tests--old-keyword ()
  (let ((keyword (copy-tree (car lisp-el-font-lock-keywords-1))))
    (setcar (cdr (assq 3 (cdr keyword))) lisp-definition-face-tests--old-form)
    keyword))

(defun lisp-definition-face-tests--fontify ()
  (font-lock-fontify-region (point-min) (point-max))
  (goto-char (point-min))
  (search-forward "face-test-example")
  (get-text-property (1- (point)) 'face))

(ert-deftest lisp-definition-face-keywords-share-a-named-function ()
  (dolist (keywords (list lisp-el-font-lock-keywords-1
                         lisp-cl-font-lock-keywords-1))
    (should (equal (lisp-definition-face-tests--face-form (car keywords))
                   '(lisp--definition-face))))
  (should (fboundp 'lisp--definition-face)))

(ert-deftest lisp-definition-face-preserves-matches ()
  (dolist (case '((emacs-lisp-mode "(defun (setf face-test-uninterned) (x) x)"
                                  font-lock-function-name-face)
                  (emacs-lisp-mode "(defalias (intern name) #'identity)" nil)
                  (emacs-lisp-mode "(defvar face-test-uninterned nil)"
                                   font-lock-variable-name-face)
                  (emacs-lisp-mode "(define-derived-mode face-test-uninterned prog-mode \"Name\")"
                                   font-lock-function-name-face)
                  (emacs-lisp-mode "(cl-deftype face-test-uninterned () 'integer)"
                                   font-lock-type-face)
                  (lisp-mode "(deftype face-test-uninterned () 'integer)"
                             font-lock-type-face)
                  (lisp-mode "(DEFVAR face-test-uninterned nil)"
                             font-lock-function-name-face)))
    (pcase-let ((`(,mode ,source ,face) case))
      (with-temp-buffer
        (funcall mode)
        (insert source)
        (should-not (intern-soft "face-test-uninterned"))
        (goto-char (point-min))
        (let* ((rules (if (eq mode 'lisp-mode) lisp-cl-font-lock-keywords-1
                        lisp-el-font-lock-keywords-1))
               (keyword (car rules)))
          (should (let ((case-fold-search (eq mode 'lisp-mode)))
                    (looking-at (car keyword))))
          (let ((data (match-data t)) (position (point)) (buffer (current-buffer)))
            (should (eq (eval lisp-definition-face-tests--old-form t) face))
            (should (eq (eval (lisp-definition-face-tests--face-form keyword) t) face))
            (should (equal (match-data t) data))
            (should (= (point) position))
            (should (eq (current-buffer) buffer))
            (should-not (intern-soft "face-test-uninterned"))))))))

(ert-deftest lisp-definition-face-unknown-definer ()
  (with-temp-buffer
    (emacs-lisp-mode)
    (insert "(define-face-test-unknown face-test-example)")
    (should-not (intern-soft "define-face-test-unknown"))
    (goto-char (point-min))
    (should (looking-at "(\\(define-face-test-unknown\\) \\(face-test-example\\)"))
    (let ((data (match-data t))
          (form (lisp-definition-face-tests--face-form (car lisp-el-font-lock-keywords-1))))
      (should (eq (eval form t) (eval lisp-definition-face-tests--old-form t)))
      (should (equal (match-data t) data)))
    (font-lock-fontify-region (point-min) (point-max))
    (goto-char (point-min))
    (search-forward "face-test-example")
    (should-not (get-text-property (1- (point)) 'face))))

(ert-deftest lisp-definition-face-user-keyword-overrides ()
  (let ((old-keyword (lisp-definition-face-tests--old-keyword))
        (font-lock-maximum-decoration 1))
    (dolist (how '(setq add-to-list local-setq add-keywords))
      (let ((lisp-el-font-lock-keywords-1 nil))
        (with-temp-buffer
          (pcase how
            ('setq (setq lisp-el-font-lock-keywords-1 (list old-keyword)))
            ('add-to-list (add-to-list 'lisp-el-font-lock-keywords-1 old-keyword)))
          (emacs-lisp-mode)
          (insert "(defvar face-test-example nil)")
          (font-lock-set-defaults)
          (pcase how
            ('local-setq (setq-local font-lock-keywords (list old-keyword)))
            ('add-keywords (font-lock-add-keywords nil (list old-keyword))))
          (should (eq (lisp-definition-face-tests--fontify) 'font-lock-variable-name-face))
          (font-lock-remove-keywords nil (list (copy-tree old-keyword)))
          (should-not (lisp-definition-face-tests--fontify)))))))

(ert-deftest lisp-definition-face-removal-by-equal ()
  (let* ((font-lock-maximum-decoration 1)
         (keyword (car lisp-el-font-lock-keywords-1))
         (old (lisp-definition-face-tests--old-keyword)))
    (let ((lisp-el-font-lock-keywords-1 (list keyword)))
      (add-to-list 'lisp-el-font-lock-keywords-1 (copy-tree old))
      (should (= (length lisp-el-font-lock-keywords-1)
                 (if (equal keyword old) 1 2))))
    (with-temp-buffer
      (emacs-lisp-mode)
      (insert "(defvar face-test-example nil)")
      (font-lock-remove-keywords nil (list old))
      (should (eq (lisp-definition-face-tests--fontify)
                  (unless (equal keyword old) 'font-lock-variable-name-face)))
      (font-lock-remove-keywords nil (list (copy-tree keyword)))
      (should-not (lisp-definition-face-tests--fontify)))))

(ert-deftest lisp-definition-face-advice-sees-face-form ()
  (with-temp-buffer
    (emacs-lisp-mode)
    (insert "(defvar face-test-example nil)")
    (let* ((expected (lisp-definition-face-tests--face-form (car lisp-el-font-lock-keywords-1)))
           (buffer (current-buffer))
           (eval-seen nil)
           (fontify-seen nil)
           (record-eval (lambda (form &optional lexical)
                          (when (and (eq buffer (current-buffer)) (equal form expected))
                            (push (list form lexical (match-string 1) (match-string 3))
                                  eval-seen))))
           (record-fontify (lambda (&rest _)
                             (when (eq buffer (current-buffer)) (setq fontify-seen t)))))
      (advice-add 'eval :before record-eval)
      (advice-add 'font-lock-fontify-keywords-region :before record-fontify)
      (unwind-protect
          (should (eq (lisp-definition-face-tests--fontify) 'font-lock-variable-name-face))
        (advice-remove 'eval record-eval)
        (advice-remove 'font-lock-fontify-keywords-region record-fontify))
      (should fontify-seen)
      (should (equal eval-seen (list (list expected t "defvar" "face-test-example")))))))
