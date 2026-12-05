;;; documents-tests.el --- Documents viewed a page at a time  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'documents)
(require 'romacs-agent-documents)

;;;; A PDF of our own

(defun documents-tests--objects ()
  "The objects of a PDF of three pages, each saying which, with an outline."
  (let ((page (lambda (text) (let ((content (format "BT /F1 24 Tf 72 700 Td (%s) Tj ET" text)))
                               (format "<< /Length %d >>\nstream\n%s\nendstream" (length content) content)))))
    (list "<< /Type /Catalog /Pages 2 0 R /Outlines 9 0 R /PageLabels << /Nums [0 << /S /r >> 1 << /S /D /St 1 >>] >> >>"
          "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>"
          "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 6 0 R /Resources << /Font << /F1 11 0 R >> >> /Annots [<< /Type /Annot /Subtype /Link /Rect [72 690 300 730] /Dest [5 0 R /Fit] >>] >>"
          "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 7 0 R /Resources << /Font << /F1 11 0 R >> >> >>"
          "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 8 0 R /Resources << /Font << /F1 11 0 R >> >> >>"
          (funcall page "First page") (funcall page "Second kidney page") (funcall page "Third page")
          "<< /Type /Outlines /First 10 0 R /Last 10 0 R /Count 1 >>"
          "<< /Title (Renal) /Parent 9 0 R /Dest [4 0 R /Fit] >>"
          "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")))

(defun documents-tests--pdf (file)
  "Write FILE, a PDF of three pages."
  (let ((offsets nil) (coding-system-for-write 'binary))
    (with-temp-file file
      (set-buffer-multibyte nil)
      (insert "%PDF-1.4\n")
      (cl-loop for object in (documents-tests--objects) for n from 1
               do (push (1- (point)) offsets)
               (insert (format "%d 0 obj\n%s\nendobj\n" n object)))
      (let ((xref (1- (point))))
        (insert (format "xref\n0 %d\n0000000000 65535 f \n" (1+ (length offsets))))
        (dolist (offset (reverse offsets)) (insert (format "%010d 00000 n \n" offset)))
        (insert (format "trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" (1+ (length offsets)) xref))))
    file))

(defmacro documents-tests--with-pdf (file &rest body)
  "Evaluate BODY with FILE the name of a PDF of three pages."
  (declare (indent 1))
  `(let* ((directory (make-temp-file "documents-tests-" t))
          (,file (expand-file-name "book.pdf" directory))
          (documents-database (expand-file-name "documents.sqlite" directory)))
     (documents-tests--pdf ,file)
     (unwind-protect (progn ,@body)
       (delete-directory directory t))))

(defun documents-tests--query (file query)
  "QUERY of the document FILE."
  (romacs-document-query file nil query))

;;;; Pure parts

(ert-deftest documents-parse-pages-reads-a-page-or-a-range ()
  (should (equal '(3 . 3) (documents-parse-pages "3" 10)))
  (should (equal '(3 . 5) (documents-parse-pages " 3 - 5 " 10)))
  (should (equal '(9 . 10) (documents-parse-pages "9-40" 10)))
  (should-error (documents-parse-pages "three" 10) :type 'user-error))

(ert-deftest documents-snippet-crosses-lines ()
  (should (string-search "Kidney disease" (romacs-agent-documents--snippet "the Kidney\n disease is" "kidney disease")))
  (should-not (romacs-agent-documents--snippet "the liver" "kidney")))

(ert-deftest documents-imenu-index-nests-by-level ()
  (should (equal '(("Preface" . 2) ("Kidney" ("Kidney" . 5) ("Tubule" . 7) ("Glomerulus" ("Podocyte" . 9))) ("Index" . 99))
                 (documents-imenu-index '((:level 1 :title "Preface" :page 2) (:level 1 :title "Kidney" :page 5)
                                          (:level 2 :title "Tubule" :page 7) (:level 2 :title "Glomerulus")
                                          (:level 3 :title "Podocyte" :page 9) (:level 1 :title "Index" :page 99))))))

(ert-deftest documents-viewable-goes-by-the-name ()
  (documents-tests--with-pdf file
    (should (documents-viewable-p file))
    (should-not (documents-viewable-p (concat file ".txt")))
    (should-not (documents-viewable-p (file-name-directory file)))))

;;;; The engine

(ert-deftest documents-engine-reads-a-book ()
  (documents-tests--with-pdf file
    (should (= 3 (plist-get (documents-tests--query file '(info)) :pages)))
    (should (string-search "Second kidney page" (documents-tests--query file '(text 2))))
    (should (equal '("i" "1" "2") (documents-tests--query file '(labels))))
    (should (equal '((:level 1 :title "Renal" :page 2)) (documents-tests--query file '(outline))))
    (should-error (documents-tests--query file '(text 4)) :type 'document-error)))

(ert-deftest documents-engine-places-text-and-links-from-the-top ()
  (documents-tests--with-pdf file
    (pcase-let ((`((2 (,x1 ,y1 ,x2 ,y2))) (documents-tests--query file '(search 1 3 "KIDNEY"))))
      (should (< 72 x1 x2 600))
      (should (< 70 y1 y2 120))
      (should (string-search "kidney" (plist-get (documents-tests--query file (list 'select 2 x1 (+ y1 2) x2 (- y2 2))) :text))))
    (pcase-let ((`((,rect . ,target)) (documents-tests--query file '(links 1))))
      (should (equal 3 (plist-get target :page)))
      (should (< 60 (nth 1 rect) (nth 3 rect) 120)))))

(ert-deftest documents-engine-makes-a-picture ()
  (documents-tests--with-pdf file
    (let ((png (concat file ".png")))
      (should (equal '(:width 300 :height 400) (documents-tests--query file (list 'picture 1 300 png))))
      (should (equal "\x89PNG" (with-temp-buffer (set-buffer-multibyte nil) (insert-file-contents-literally png nil 0 4) (buffer-string)))))))

(ert-deftest documents-engine-tells-a-bad-file ()
  (documents-tests--with-pdf file
    (write-region "not a pdf" nil file nil 'silent)
    (should-error (documents-tests--query file '(info)) :type 'document-error)))

;;;; Places and notes

(ert-deftest documents-store-keeps-places-and-notes ()
  (documents-tests--with-pdf file
    (let ((id (documents-store-identity file)))
      (should-not (documents-store-page id))
      (documents-store-visit id file "Book" 2)
      (should (= 2 (documents-store-page id)))
      (let ((note (documents-store-add-note id 2 :quote "kidney" :note "Learn" :areas '((1 2 3 4)))))
        (should (equal '((1 2 3 4)) (plist-get (car (documents-store-notes id)) :areas)))
        (documents-store-delete-note note)
        (should-not (documents-store-notes id)))
      (copy-file file (concat file "-moved.pdf"))
      (should (equal id (documents-store-identity (concat file "-moved.pdf")))))))

;;;; Visiting

(ert-deftest documents-find-file-reads-none-of-the-file ()
  (documents-tests--with-pdf file
    (let ((buffer (find-file-noselect file)))
      (unwind-protect
          (with-current-buffer buffer
            (should (eq major-mode 'documents-mode))
            (should (equal file buffer-file-name))
            (should (< (buffer-size) 200)))
        (kill-buffer buffer)))
    (let ((buffer (find-file-noselect file nil t)))
      (unwind-protect
          (with-current-buffer buffer
            (should-not (eq major-mode 'documents-mode))
            (should (> (buffer-size) 500)))
        (kill-buffer buffer)))))

(ert-deftest documents-buffer-is-guarded-in-any-mode ()
  (documents-tests--with-pdf file
    (let ((buffer (find-file-noselect file)) (size (file-attribute-size (file-attributes file))))
      (unwind-protect
          (with-current-buffer buffer
            (set-buffer-modified-p t)
            (should-error (basic-save-buffer) :type 'user-error)
            (text-mode)
            (let ((inhibit-read-only t)) (insert "x"))
            (should-error (basic-save-buffer) :type 'user-error)
            (should (= size (file-attribute-size (file-attributes file))))
            (normal-mode t)
            (should (eq major-mode 'documents-mode)))
        (with-current-buffer buffer (set-buffer-modified-p nil))
        (kill-buffer buffer)))))

(ert-deftest documents-buffer-follows-a-rename ()
  (documents-tests--with-pdf file
    (let ((buffer (find-file-noselect file)) (new (concat file "-new.pdf")))
      (unwind-protect
          (with-current-buffer buffer
            (rename-file file new)
            (set-visited-file-name new t t)
            (should (eq revert-buffer-function #'documents--revert))
            (should buffer-read-only)
            (should (string-search "Second" (documents-query '(text 2))))
            (set-buffer-modified-p t)
            (should-error (basic-save-buffer) :type 'user-error))
        (with-current-buffer buffer (set-buffer-modified-p nil))
        (kill-buffer buffer)))))

(ert-deftest documents-agent-tools-read-without-a-view ()
  (documents-tests--with-pdf file
    (let ((arguments (make-hash-table :test #'equal)))
      (puthash "file" file arguments)
      (puthash "pages" "2" arguments)
      (should (string-search "kidney" (gethash "text" (aref (gethash "pages" (romacs-agent-documents--read arguments)) 0))))
      (puthash "text" "kidney" arguments)
      (should (= 2 (gethash "page" (aref (gethash "hits" (romacs-agent-documents--search arguments)) 0))))
      (kill-buffer (find-buffer-visiting file)))))

(ert-deftest documents-query-file-reuses-open-buffer-password ()
  (documents-tests--with-pdf file
    (let ((buffer (find-file-noselect file))
          (real-query (symbol-function 'romacs-document-query))
          seen)
      (unwind-protect
          (progn
            (with-current-buffer buffer
              (setq documents--password "top-secret"))
            (cl-letf (((symbol-function 'romacs-document-query)
                       (lambda (path password query)
                         (setq seen (list path password query))
                         (funcall real-query path nil query))))
              (should (= 3 (plist-get (documents-query-file file '(info)) :pages)))
              (should (equal (nth 1 seen) "top-secret"))))
        (when (buffer-live-p buffer) (kill-buffer buffer))))))

;;; documents-tests.el ends here
