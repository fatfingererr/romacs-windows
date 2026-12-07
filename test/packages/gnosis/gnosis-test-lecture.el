;;; gnosis-test-lecture.el --- Lecture attachments and portability -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;;; Commentary:
;; Native draft, native MuPDF document rendering, `documents-mode' citation
;; bridging, and immutable media exchange regressions.

;;; Code:

(require 'ert)
(require 'documents)
(require 'gnosis-test-helpers)
(require 'gnosis-lecture)
(require 'gnosis-export-import)
(require 'gnosis-review)

(defun gnosis-test-lecture--png ()
  "Return a tiny original RGB PNG in the disposable test directory."
  (let ((file (expand-file-name "Διάλεξη [image] #51.png" gnosis-dir))
        (coding-system-for-write 'no-conversion))
    (with-temp-file file
      (set-buffer-multibyte nil)
      (insert (base64-decode-string
               "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAGCAIAAABxZ0isAAAAEUlEQVR4nGP4UKGBFTEMpAQAIGBLAbAg65EAAAAASUVORK5CYII=")))
    file))

(defun gnosis-test-lecture--pdf (&optional name)
  "Write a three-page PDF fixture in `gnosis-dir' and return its path.
Page 1 is portrait (600x800), page 2 is landscape (800x500), and page 3 is
tall portrait (200x1200)."
  (let* ((file (expand-file-name (or name "lecture.pdf") gnosis-dir))
         (page (lambda (text)
                 (let ((content (format "BT /F1 24 Tf 36 300 Td (%s) Tj ET" text)))
                   (format "<< /Length %d >>\nstream\n%s\nendstream" (length content) content))))
         (objects
          (list "<< /Type /Catalog /Pages 2 0 R >>"
                "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>"
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 6 0 R /Resources << /Font << /F1 9 0 R >> >> >>"
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 800 500] /Contents 7 0 R /Resources << /Font << /F1 9 0 R >> >> >>"
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 1200] /Contents 8 0 R /Resources << /Font << /F1 9 0 R >> >> >>"
                (funcall page "Portrait page")
                (funcall page "Landscape page")
                (funcall page "Tall page")
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"))
         (offsets nil)
         (coding-system-for-write 'binary))
    (with-temp-file file
      (set-buffer-multibyte nil)
      (insert "%PDF-1.4\n")
      (cl-loop for object in objects for n from 1
               do (push (1- (point)) offsets)
               (insert (format "%d 0 obj\n%s\nendobj\n" n object)))
      (let ((xref (1- (point))))
        (insert (format "xref\n0 %d\n0000000000 65535 f \n" (1+ (length offsets))))
        (dolist (offset (nreverse offsets))
          (insert (format "%010d 00000 n \n" offset)))
        (insert (format "trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n"
                        (1+ (length offsets)) xref))))
    file))

(defmacro gnosis-test-lecture--draft (&rest body)
  "Run BODY in an owned native draft."
  (declare (indent 0) (debug t))
  `(with-temp-buffer
     (gnosis-edit-mode)
     (setq gnosis--draft-db gnosis-db)
     (gnosis-export--insert-thema "NEW" "basic" "Question" "Hint" "Answer" "Explanation")
     ,@body))

(defun gnosis-test-lecture--retired (job)
  "Assert that JOB owns no live attachment resources in the current draft."
  (should-not gnosis-lecture--job)
  (when-let* ((directory (plist-get job :directory)))
    (should-not (file-exists-p directory))))

(ert-deftest gnosis-lecture-image-native-save-reopen ()
  (gnosis-test-with-db
   (let ((file (gnosis-test-lecture--png)))
     (gnosis-test-lecture--draft
      (should (eq (key-binding (kbd "C-c C-l")) #'gnosis-lecture-attach))
      (gnosis-lecture-attach file)
      (let* ((thema (car (gnosis-export-parse-themata)))
             (text (nth 5 thema))
             (reference (car (gnosis-image-references text)))
             (source (cdar (gnosis-lecture-sources text))))
        (should (equal (nth 2 thema) "Question"))
        (should (equal (gnosis-lecture--target (cdr source)) (list file nil)))
        (should (equal (alist-get 'source (gnosis-image-resolve reference))
                       (gnosis-lecture--citation file nil)))
        (gnosis-save-thema thema)
        (let ((id (car (gnosis-select 'id 'themata nil t))))
          (should (equal text (gnosis-get 'parathema 'extras `(= id ,id))))
          (let ((inhibit-read-only t)) (erase-buffer))
          (gnosis-export--insert-themata (list id))
          (should (equal text (nth 5 (car (gnosis-export-parse-themata)))))))))))

(ert-deftest gnosis-lecture-attaches-a-symlinked-image ()
  (skip-unless (fboundp 'make-symbolic-link))
  (gnosis-test-with-db
   (let ((link (expand-file-name "linked.png" gnosis-dir)))
     ;; Relative, so the link's own size (its target's name) is not the image's.
     (make-symbolic-link (file-name-nondirectory (gnosis-test-lecture--png)) link)
     (gnosis-test-lecture--draft
      (should (equal (gnosis-lecture--digest link) (gnosis-lecture--digest (file-truename link))))
      (gnosis-lecture-attach link)
      (should (= 1 (length (gnosis-image-references (buffer-string)))))
      (should-not gnosis-lecture--job)))))

(ert-deftest gnosis-lecture-narrowed-draft-and-alias-section ()
  (gnosis-test-with-db
   (let ((file (gnosis-test-lecture--png)))
     (gnosis-test-lecture--draft
      (goto-char (point-max))
      (insert "** Accepted aliases\n- Other\n")
      (narrow-to-region (point-min) (1+ (point-min)))
      (gnosis-lecture-attach file)
      (widen)
      (let ((thema (car (gnosis-export-parse-themata))))
        (should (gnosis-image-references (nth 5 thema)))
        (should (equal (nth 8 thema) '("Other"))))))))

(ert-deftest gnosis-lecture-source-unicode-and-physical-page ()
  (let* ((file "/tmp/Διάλεξη [physical pages] #51.pdf")
         (citation (gnosis-lecture--citation file 2))
         (path (cddar (gnosis-lecture-sources citation))))
    (should (equal (gnosis-lecture--target path) (list file 2)))
    (dolist (bad '("0:/ssh:host:/tmp/file.pdf" "2:relative.pdf" "bad"
                   "docview:/ssh:host:/tmp/file.pdf::2"
                   "docview:relative.pdf::2"
                   "docview:/tmp/file.pdf::0"))
      (should-error (gnosis-lecture--target bad)))))

(ert-deftest gnosis-lecture-render-width-bounds-longest-edge ()
  (should (= 1800 (gnosis-lecture--render-width 64 40 1800 t)))
  (should (<= (gnosis-lecture--render-width 64 85 1800 t) 1350))
  (should (<= (gnosis-lecture--render-width 64 384 1800 t) 300))
  (should (= 16 (gnosis-lecture--render-width 64 20000 1800 t))))

(ert-deftest gnosis-lecture-native-pdf-render-without-poppler ()
  (gnosis-test-with-db
   (let ((pdf (gnosis-test-lecture--pdf "Διάλεξη [slides].pdf")))
     (cl-letf (((symbol-function 'make-process)
                (lambda (&rest _) (ert-fail "Native render must not spawn subprocesses")))
               ((symbol-function 'process-file)
                (lambda (&rest _) (ert-fail "Native render must not invoke pdfinfo"))))
       (dolist (page '(1 2 3))
         (gnosis-test-lecture--draft
          (let ((job (gnosis-lecture-attach pdf page)))
            (gnosis-test-lecture--retired job)
            (let* ((text (nth 5 (car (gnosis-export-parse-themata))))
                   (reference (car (gnosis-image-references text)))
                   (scene (gnosis-image-resolve reference))
                   (width (alist-get 'width scene))
                   (height (alist-get 'height scene)))
              (should (<= width gnosis-lecture--max-edge))
              (should (<= height gnosis-lecture--max-edge))
              (should (>= (max width height) 1700))
              (should (equal (alist-get 'source scene)
                             (gnosis-lecture--citation pdf page)))
              (should (equal (gnosis-lecture--target (cddar (gnosis-lecture-sources text)))
                             (list pdf page)))))))))))

(ert-deftest gnosis-lecture-image-copy-drift-preserves-draft ()
  (gnosis-test-with-db
   (let ((file (gnosis-test-lecture--png)) (copy (symbol-function 'copy-file)))
     (gnosis-test-lecture--draft
      (let ((before (buffer-string)))
        (cl-letf (((symbol-function 'copy-file)
                   (lambda (from to &rest args)
                     (apply copy from to args)
                     (with-temp-file to (insert "replacement")))))
          (should-error (gnosis-lecture-attach file)))
        (should (equal before (buffer-string)))
        (should-not gnosis-lecture--job)
        (should-not (file-exists-p (gnosis-assets-root))))))))

(defun gnosis-test-lecture--render-failure-retry (fault)
  "Inject native render FAULT, assert cleanup, then retry in the same draft."
  (gnosis-test-with-db
   (let* ((pdf (gnosis-test-lecture--pdf))
          (real-query (symbol-function 'romacs-document-query))
          job)
     (gnosis-test-lecture--draft
      (let ((before (buffer-string)))
        (cl-letf (((symbol-function 'romacs-document-query)
                   (lambda (path password query)
                     (if (eq (car query) 'picture)
                         (progn
                           (setq job gnosis-lecture--job)
                           (pcase fault
                             ('error (signal 'document-error '("Render failed")))
                             ('quit (signal 'quit nil))
                             ('drift
                              (prog1 (funcall real-query path password query)
                                (with-temp-buffer
                                  (set-buffer-multibyte nil)
                                  (insert-file-contents-literally path)
                                  (goto-char (point-max))
                                  (insert "\n% modified\n")
                                  (let ((coding-system-for-write 'binary))
                                    (write-region (point-min) (point-max) path nil 'silent)))))))
                       (funcall real-query path password query)))))
          (should
           (eq (pcase fault ('error 'user-error) ('quit 'quit) ('drift 'user-error))
               (condition-case err (gnosis-lecture-attach pdf 2)
                 ((error quit) (car err))))))
        (should job)
        (should (equal before (buffer-string)))
        (gnosis-test-lecture--retired job)
        (should-not (file-exists-p (gnosis-assets-root)))
        (let ((retry (gnosis-lecture-attach pdf 2)))
          (gnosis-test-lecture--retired retry)
          (let* ((text (nth 5 (car (gnosis-export-parse-themata))))
                 (references (gnosis-image-references text)))
            (should (= (length references) 1))
            (should (equal (alist-get 'source (gnosis-image-resolve (car references)))
                           (gnosis-lecture--citation pdf 2))))))))))

(ert-deftest gnosis-lecture-pdf-render-error-cleanup-and-retry ()
  (gnosis-test-lecture--render-failure-retry 'error))

(ert-deftest gnosis-lecture-pdf-render-quit-cleanup-and-retry ()
  (gnosis-test-lecture--render-failure-retry 'quit))

(ert-deftest gnosis-lecture-pdf-render-drift-cleanup-and-retry ()
  (gnosis-test-lecture--render-failure-retry 'drift))

(ert-deftest gnosis-lecture-prompts-cannot-retarget-draft ()
  (gnosis-test-with-db
   (let ((file (gnosis-test-lecture--png)))
     (gnosis-test-lecture--draft
      (cl-letf (((symbol-function 'read-file-name)
                 (lambda (&rest _) (goto-char (point-max)) (insert "new text") file)))
        (should-error (call-interactively #'gnosis-lecture-attach)))
      (should-not (gnosis-image-references (buffer-string)))
      (should-not gnosis-lecture--job)))))

(ert-deftest gnosis-lecture-late-publication-refuses-owner-changes ()
  (gnosis-test-with-db
   (let ((file (gnosis-test-lecture--png)))
     (dolist (change '(edit mode file cancel database))
       (gnosis-test-lecture--draft
        (let* ((job (list :buffer (current-buffer) :database gnosis-db
                          :tick (buffer-chars-modified-tick) :position (point-max)
                          :file file :digest (gnosis-lecture--digest file)))
               (other nil))
          (setq gnosis-lecture--job job)
          (unwind-protect
              (progn
                (pcase change
                  ('edit (insert "successor"))
                  ('mode (text-mode))
                  ('file (setq buffer-file-name (expand-file-name "other.org" gnosis-dir)))
                  ('cancel (gnosis-lecture-cancel))
                  ('database (setq other (gnosis-sqlite-open (expand-file-name "other.db" gnosis-dir)))))
                (let ((before (buffer-string)) (gnosis-db (or other gnosis-db)))
                  (should-error (gnosis-lecture--publish job file))
                  (should (equal before (buffer-string)))))
            (when other (sqlite-close other))
            (gnosis-lecture--cleanup job))))))))

(ert-deftest gnosis-lecture-unavailable-input-preserves-draft ()
  (gnosis-test-with-db
   (let ((bad (expand-file-name "bad.pdf" gnosis-dir))
         (pdf (gnosis-test-lecture--pdf)))
     (with-temp-file bad (insert "%PDF-invalid"))
     (gnosis-test-lecture--draft
      (let ((before (buffer-string)))
        (dolist (page '(0 -1 1.5))
          (should-error (gnosis-lecture-attach pdf page)))
        (should-error (gnosis-lecture-attach bad 1))
        (should-error (gnosis-lecture-attach pdf 4))
        (should-error (gnosis-lecture-attach "/ssh:host:/lecture.pdf" 1))
        (should-error (gnosis-lecture-attach (concat bad "-missing") 1))
        (should (equal before (buffer-string)))
        (should-not gnosis-lecture--job)
        (should-not (file-exists-p (gnosis-assets-root))))))))

(ert-deftest gnosis-lecture-original-shorter-refuses-before-navigation ()
  (gnosis-test-with-db
   (let ((pdf (gnosis-test-lecture--pdf "short.pdf"))
         (opened nil))
     (cl-letf (((symbol-function 'find-file) (lambda (&rest _) (setq opened t))))
       (should-error (gnosis-lecture-open (gnosis-lecture--path pdf 4))
                     :type 'gnosis-lecture-error)
       (should-error (gnosis-lecture-open (format "docview:%s::4" pdf))
                     :type 'gnosis-lecture-error)
       (should-not opened)))))

(ert-deftest gnosis-lecture-sources-bridges-docview-and-pdfview-links ()
  (gnosis-test-with-db
   (let* ((pdf (gnosis-test-lecture--pdf "renal.pdf"))
          (abbreviated (abbreviate-file-name pdf))
          (text (concat
                 (format "[[docview:%s::2][Renal, p. 2]]\n" abbreviated)
                 (format "[[docview:%s::3++1.5][Renal, p. 3]]\n" pdf)
                 (format "[[pdfview:%s::1][Renal, p. 1]]\n" pdf)
                 (format "[[docview:%s][Renal]]\n" pdf)
                 "[[docview:relative.pdf::2][Bad relative]]\n"
                 "[[docview:/ssh:host:/tmp/remote.pdf::2][Bad remote]]\n"
                 "[[docview:/tmp/zero.pdf::0][Bad page]]\n"))
          (sources (gnosis-lecture-sources text)))
     (should (= 4 (length sources)))
     (should (equal (mapcar (lambda (s) (gnosis-lecture--target (cddr s))) sources)
                    (list (list pdf 2) (list pdf 3) (list pdf 1) (list pdf nil))))
     (let* ((both (concat (format "[[docview:%s::2][Doc]]\n" abbreviated)
                          (gnosis-lecture--citation pdf 2)))
            (deduped (delete-dups (gnosis-lecture-sources both))))
       (should (= 1 (length deduped)))
       (should (equal (gnosis-lecture--target (cddar deduped)) (list pdf 2)))))))

(ert-deftest gnosis-lecture-open-docview-source-in-documents-mode ()
  (gnosis-test-with-db
   (let* ((pdf (gnosis-test-lecture--pdf "anatomy.pdf"))
          (citation (format "[[docview:%s::2][Anatomy, p. 2]]" pdf))
          (source (car (gnosis-lecture-sources citation)))
          (documents-database (expand-file-name "documents.sqlite" gnosis-dir))
          opened)
     (unwind-protect
         (progn
           (gnosis-lecture-open (cddr source))
           (setq opened (current-buffer))
           (should (derived-mode-p 'documents-mode))
           (should (file-equal-p pdf buffer-file-name))
           (should (= 2 (documents-current-page))))
       (when (buffer-live-p opened) (kill-buffer opened))))))

(ert-deftest gnosis-lecture-attach-from-open-document-buffer ()
  (gnosis-test-with-db
   (let* ((pdf (gnosis-test-lecture--pdf "physiology.pdf"))
          (documents-database (expand-file-name "documents.sqlite" gnosis-dir))
          (doc-buf (find-file-noselect pdf)))
     (unwind-protect
         (progn
           (with-current-buffer doc-buf
             (should (derived-mode-p 'documents-mode))
             (documents-goto-page 2)
             (should (= 2 (documents-current-page))))
           (gnosis-test-lecture--draft
            (call-interactively #'gnosis-lecture-attach-from-document)
            (let* ((text (nth 5 (car (gnosis-export-parse-themata))))
                   (references (gnosis-image-references text)))
              (should (= 1 (length references)))
              (should (equal (gnosis-lecture--target (cddar (gnosis-lecture-sources text)))
                             (list pdf 2)))
              (should (equal (alist-get 'source (gnosis-image-resolve (car references)))
                             (gnosis-lecture--citation pdf 2))))))
       (when (buffer-live-p doc-buf) (kill-buffer doc-buf))))))

(ert-deftest gnosis-lecture-attach-defaults-to-visible-document ()
  (gnosis-test-with-db
   (let* ((pdf (gnosis-test-lecture--pdf "visible.pdf"))
          (other (gnosis-test-lecture--pdf "other.pdf"))
          (documents-database (expand-file-name "documents.sqlite" gnosis-dir))
          (doc-buf (find-file-noselect pdf))
          seen-default-file seen-default-page)
     (unwind-protect
         (progn
           (with-current-buffer doc-buf (documents-goto-page 3))
           (gnosis-test-lecture--draft
            (cl-letf (((symbol-function 'gnosis-lecture--visible-document)
                       (lambda () (cons pdf 3)))
                      ((symbol-function 'read-file-name)
                       (lambda (_prompt _dir default _mustmatch)
                         (setq seen-default-file default)
                         default))
                      ((symbol-function 'read-number)
                       (lambda (_prompt default)
                         (setq seen-default-page default)
                         default)))
              (call-interactively #'gnosis-lecture-attach))
            (should (equal seen-default-file pdf))
            (should (= 3 seen-default-page))
            (should (equal (gnosis-lecture--target
                            (cddar (gnosis-lecture-sources
                                    (nth 5 (car (gnosis-export-parse-themata))))))
                           (list pdf 3))))
           (gnosis-test-lecture--draft
            (cl-letf (((symbol-function 'gnosis-lecture--visible-document)
                       (lambda () (cons pdf 3)))
                      ((symbol-function 'read-file-name)
                       (lambda (&rest _) other))
                      ((symbol-function 'read-number)
                       (lambda (_prompt default)
                         (setq seen-default-page default)
                         default)))
              (call-interactively #'gnosis-lecture-attach))
            (should (= 1 seen-default-page))))
       (when (buffer-live-p doc-buf) (kill-buffer doc-buf))))))

(ert-deftest gnosis-lecture-attach-from-document-requires-open-buffer ()
  (gnosis-test-with-db
   (gnosis-test-lecture--draft
    (cl-letf (((symbol-function 'gnosis-lecture--visible-document-buffers) (lambda () nil))
              ((symbol-function 'gnosis-lecture--document-buffers) (lambda () nil)))
      (should-error (call-interactively #'gnosis-lecture-attach-from-document)
                    :type 'user-error)))))

(ert-deftest gnosis-lecture-attach-non-pdf-document-natively ()
  (gnosis-test-with-db
   (let ((fb2 (expand-file-name "notes.fb2" gnosis-dir))
         (documents-database (expand-file-name "documents.sqlite" gnosis-dir))
         opened)
     (with-temp-file fb2
       (insert "<?xml version=\"1.0\" encoding=\"utf-8\"?>"
               "<FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\">"
               "<body><section><p>Renal physiology</p></section></body></FictionBook>"))
     (unwind-protect
         (progn
           (should (documents-viewable-p fb2))
           (gnosis-test-lecture--draft
            (gnosis-lecture-attach fb2 1)
            (let* ((text (nth 5 (car (gnosis-export-parse-themata))))
                   (reference (car (gnosis-image-references text)))
                   (scene (gnosis-image-resolve reference))
                   (source (car (gnosis-lecture-sources text))))
              (should (<= (alist-get 'width scene) gnosis-lecture--max-edge))
              (should (<= (alist-get 'height scene) gnosis-lecture--max-edge))
              (should (equal (gnosis-lecture--target (cddr source)) (list fb2 1)))
              (gnosis-lecture-open (cddr source))
              (setq opened (current-buffer))
              (should (derived-mode-p 'documents-mode))
              (should (file-equal-p fb2 buffer-file-name))
              (should (= 1 (documents-current-page))))))
       (when (buffer-live-p opened) (kill-buffer opened))))))

(ert-deftest gnosis-lecture-view-linked-node-opens-docview-citation ()
  (gnosis-test-with-db
   (let* ((pdf (gnosis-test-lecture--pdf "cited.pdf"))
          (documents-database (expand-file-name "documents.sqlite" gnosis-dir))
          (citation (format "[[docview:%s::2][Cited, p. 2]]" (abbreviate-file-name pdf)))
          opened)
     (unwind-protect
         (progn
           (gnosis-add-thema-fields "basic" "Question" nil '("Answer")
                                    citation nil 0 nil nil 301)
           (cl-letf (((symbol-function 'completing-read)
                      (lambda (&rest _) (ert-fail "Sole docview source prompted"))))
             (let ((entry (gnosis-view-linked-node 301 #'ignore)))
               (unwind-protect
                   (progn
                     (setq opened (current-buffer))
                     (should (derived-mode-p 'documents-mode))
                     (should (file-equal-p pdf buffer-file-name))
                     (should (= 2 (documents-current-page))))
                 (gnosis-link-view--cleanup entry)))))
       (when (buffer-live-p opened) (kill-buffer opened))))))

(ert-deftest gnosis-lecture-attach-from-multiple-documents-and-edit-guard ()
  (gnosis-test-with-db
   (let* ((pdf1 (gnosis-test-lecture--pdf "first.pdf"))
          (pdf2 (gnosis-test-lecture--pdf "second.pdf"))
          (documents-database (expand-file-name "documents.sqlite" gnosis-dir))
          (buf1 (find-file-noselect pdf1))
          (buf2 (find-file-noselect pdf2)))
     (unwind-protect
         (progn
           (with-current-buffer buf1 (documents-goto-page 1))
           (with-current-buffer buf2 (documents-goto-page 3))
           (gnosis-test-lecture--draft
            (cl-letf (((symbol-function 'gnosis-lecture--visible-document-buffers)
                       (lambda () (list buf1 buf2)))
                      ((symbol-function 'completing-read)
                       (lambda (_prompt choices &rest _) (caar (last choices)))))
              (call-interactively #'gnosis-lecture-attach-from-document))
            (should (equal (gnosis-lecture--target
                            (cddar (gnosis-lecture-sources
                                    (nth 5 (car (gnosis-export-parse-themata))))))
                           (list pdf2 3))))
           (gnosis-test-lecture--draft
            (cl-letf (((symbol-function 'gnosis-lecture--visible-document-buffers)
                       (lambda () (list buf1 buf2)))
                      ((symbol-function 'completing-read)
                       (lambda (_prompt choices &rest _)
                         (goto-char (point-max))
                         (insert "edited")
                         (caar choices))))
              (should-error (call-interactively #'gnosis-lecture-attach-from-document)
                            :type 'user-error))
            (should-not (gnosis-image-references (buffer-string)))))
       (when (buffer-live-p buf1) (kill-buffer buf1))
       (when (buffer-live-p buf2) (kill-buffer buf2))))))

(ert-deftest gnosis-lecture-attaches-a-source-over-100-mib ()
  (gnosis-test-with-db
   (let ((pdf (gnosis-test-lecture--pdf "atlas.pdf"))
         (real-attrs (symbol-function 'file-attributes)))
     (gnosis-test-lecture--draft
      (cl-letf (((symbol-function 'file-attributes)
                 (lambda (file &rest args)
                   (let ((attrs (copy-sequence (apply real-attrs file args))))
                     (when (and attrs (equal (file-truename file) (file-truename pdf)))
                       (setf (nth 7 attrs) (* 400 1024 1024)))
                     attrs))))
        (should (equal (gnosis-lecture--digest pdf t) (documents-store-identity pdf)))
        (gnosis-lecture-attach pdf 1))
      (should (= 1 (length (gnosis-image-references (buffer-string)))))
      (should-not gnosis-lecture--job)))))

(ert-deftest gnosis-lecture-refuses-an-oversized-image-unread ()
  (gnosis-test-with-db
   (let ((png (gnosis-test-lecture--png)) (read nil)
         (real-attributes (symbol-function 'file-attributes))
         (real-insert (symbol-function 'insert-file-contents-literally)))
     (cl-letf (((symbol-function 'file-attributes)
                (lambda (file &rest args)
                  (let ((attributes (copy-sequence (apply real-attributes file args))))
                    (when (and attributes (equal (file-truename file) (file-truename png)))
                      (setf (nth 7 attributes) (1+ gnosis-image-max-bytes)))
                    attributes)))
               ((symbol-function 'insert-file-contents-literally)
                (lambda (file &rest args)
                  (when (equal (file-truename file) (file-truename png)) (setq read t))
                  (apply real-insert file args))))
       (should-error (gnosis-lecture--digest png) :type 'user-error)
       (should-not read)))))

(ert-deftest gnosis-lecture-digest-reads-only-the-ends ()
  (skip-unless (executable-find "truncate"))
  (let* ((directory (make-temp-file "gnosis-lecture-" t))
         (big (expand-file-name "sparse.pdf" directory)))
    (unwind-protect
        (progn
          (should (= 0 (call-process "truncate" nil nil nil "-s" "300M" big)))
          (let ((start (float-time)))
            (should (equal (documents-store-identity big) (gnosis-lecture--digest big t)))
            (should (< (- (float-time) start) 5))))
      (delete-directory directory t))))

(ert-deftest gnosis-lecture-exchange-bundles-only-referenced-raster ()
  (gnosis-test-with-db
   (let* ((file (gnosis-test-lecture--png))
          (copy (expand-file-name "image.png" gnosis-dir))
          (export (expand-file-name "portable.gnosis" gnosis-dir)))
     (copy-file file copy)
     (let* ((reference (gnosis-image-import copy nil (gnosis-lecture--citation file 2)))
            (text (format "[[gnosis-image:%s]]\n%s" reference (gnosis-lecture--citation file 2)))
            (id (gnosis-test--add-basic-thema "Question" "Answer" nil text)))
       (gnosis-export-db export nil nil t)
       (should (= 5 (gnosis-import--format-version export)))
       (delete-file file)
       (gnosis-test-with-db
        (let ((diff (gnosis-import--diff export)))
          (should-not (file-exists-p (gnosis-assets-root)))
          (gnosis-import--apply-changes export (list id) nil (nth 2 diff) (nth 3 diff))
          (should (equal text (gnosis-get 'parathema 'extras `(= id ,id))))
          (should (gnosis-image-resolve reference))
          (should-error (gnosis-lecture-open (cddar (gnosis-lecture-sources text)))
                        :type 'gnosis-lecture-error)
          (should-not (gnosis-select '* 'review-events))
          (should-not (gnosis-select '* 'practice-encounters))))))))

(ert-deftest gnosis-lecture-exchange-corruption-and-paths-refused ()
  (gnosis-test-with-db
   (let* ((file (gnosis-test-lecture--png))
          (copy (expand-file-name "image.png" gnosis-dir))
          (export (expand-file-name "portable.gnosis" gnosis-dir)))
     (copy-file file copy)
     (let* ((reference (gnosis-image-import copy))
            (text (format "[[gnosis-image:%s]]" reference)))
       (gnosis-test--add-basic-thema "Question" "Answer" nil text)
       (gnosis-export-db export nil nil t)
       (dolist (sql '("UPDATE gnosis_media SET raster = 'broken'"
                      "UPDATE gnosis_media SET reference = '../image.json'"
                      "DELETE FROM gnosis_media"))
         (let ((bad (make-temp-file "gnosis-bad-bundle-" nil ".db")))
           (unwind-protect
               (progn
                 (copy-file export bad t)
                 (let ((db (sqlite-open bad)))
                   (unwind-protect (sqlite-execute db sql) (sqlite-close db)))
                 (gnosis-test-with-db
                  (should-error (gnosis-import--diff bad))
                  (should-not (gnosis-select '* 'themata))
                  (should-not (file-exists-p (gnosis-assets-root)))))
             (delete-file bad))))))))

(ert-deftest gnosis-lecture-attach-reuses-open-document-password ()
  "Attaching a page from an open password-protected PDF passes its password."
  (gnosis-test-with-db
   (let* ((pdf (gnosis-test-lecture--pdf "locked.pdf"))
          (documents-database (expand-file-name "documents.sqlite" gnosis-dir))
          (doc-buf (find-file-noselect pdf))
          (real-query (symbol-function 'romacs-document-query))
          seen-passwords)
     (unwind-protect
         (progn
           (with-current-buffer doc-buf
             (should (derived-mode-p 'documents-mode))
             (setq documents--password "secret-pass")
             (documents-goto-page 2))
           (gnosis-test-lecture--draft
            (cl-letf (((symbol-function 'romacs-document-query)
                       (lambda (path password query)
                         (push (list (car query) password) seen-passwords)
                         (unless (equal password "secret-pass")
                           (signal 'document-error '("document requires a password")))
                         (funcall real-query path nil query))))
              (call-interactively #'gnosis-lecture-attach-from-document)
              (let* ((text (nth 5 (car (gnosis-export-parse-themata))))
                     (references (gnosis-image-references text)))
                (should (= 1 (length references)))
                (should (assoc 'info seen-passwords))
                (should (assoc 'picture seen-passwords))
                (should (cl-every (lambda (entry) (equal (cadr entry) "secret-pass"))
                                  seen-passwords))))))
       (when (buffer-live-p doc-buf) (kill-buffer doc-buf))))))

(provide 'gnosis-test-lecture)
;;; gnosis-test-lecture.el ends here
