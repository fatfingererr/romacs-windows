;;; romacs-agent-documents.el --- Documents for agents  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; MCP tools over documents.el: an agent shows the user a page, reads what
;; the user sees, and points at it.  A tool with no file acts on the
;; document the user is looking at.  `page' is a page's number in the file,
;; `label' what the file calls it; every answer gives both.  Questions go
;; to the document engine (`romacs-document-query'), which answers on its
;; own threads in milliseconds.

;;; Code:

(require 'cl-lib)
(require 'romacs-mcp)

(declare-function documents-viewable-p "documents" (file))
(declare-function documents-goto-page "documents" (page &optional y center))
(declare-function documents-mark "documents" (hits))
(declare-function documents-cancel "documents" ())
(declare-function documents-keep-note "documents" (page &rest note))
(declare-function documents-label-page "documents" (label labels))
(declare-function documents-label "documents" (page))
(declare-function documents-labels "documents" ())
(declare-function documents-outline "documents" ())
(declare-function documents-query "documents" (query))
(declare-function documents-parse-pages "documents" (text pages))
(declare-function documents--title "documents" ())
(declare-function documents--identify "documents" ())
(declare-function romacs-document-query "prims/document.rs" (path password query))
(defvar documents--pages)
(defvar documents--page)
(defvar documents--selection)
(defvar documents--notes)
(defvar documents--problem)

(defcustom documents-ocr-language "eng"
  "The languages tesseract reads a page in, as its -l takes them."
  :type 'string :group 'documents)

(defconst romacs-agent-documents--read-limit 20 "The most pages one call reads.")
(defconst romacs-agent-documents--search-time 20 "Seconds a search reads before it answers what it has.")
(defconst romacs-agent-documents--search-step 64 "Pages a search reads at a time.")

;;;; Arguments and buffers

(defun romacs-agent-documents--arg (arguments name)
  "ARGUMENTS' NAME, JSON null as nil."
  (let ((value (gethash name arguments)))
    (unless (eq value :null) value)))

(defun romacs-agent-documents--seen ()
  "The documents' buffers windows show, the selected window's first."
  (delete-dups
   (cl-loop for window in (cons (frame-selected-window)
                                (cl-mapcan (lambda (frame) (window-list frame 'no-minibuffer))
                                           (cons (selected-frame) (visible-frame-list))))
            for buffer = (window-buffer window)
            when (eq (buffer-local-value 'major-mode buffer) 'documents-mode)
            collect buffer)))

(defun romacs-agent-documents--visit (file)
  "The buffer that views the document FILE."
  (unless (documents-viewable-p file) (user-error "Not a document Romacs views: %s" file))
  (with-current-buffer (find-file-noselect file t)
    (unless (derived-mode-p 'documents-mode) (user-error "%s is open otherwise, in %s" file (buffer-name)))
    (current-buffer)))

(defun romacs-agent-documents--buffer (arguments)
  "The buffer of the document ARGUMENTS name, or the one the user looks at."
  (require 'documents)
  (if-let* ((file (romacs-agent-documents--arg arguments "file")))
      (romacs-agent-documents--visit (expand-file-name file))
    (or (car (romacs-agent-documents--seen))
        (user-error "The user is looking at no document; give a file"))))

(defun romacs-agent-documents--pages (buffer)
  "BUFFER's document's page count, asked of the engine if its view is not open yet."
  (with-current-buffer buffer
    (or documents--pages (plist-get (documents-query '(info)) :pages))))

(defun romacs-agent-documents--page (buffer arguments)
  "The page ARGUMENTS name in BUFFER, the one shown if none."
  (with-current-buffer buffer
    (let ((page (romacs-agent-documents--arg arguments "page"))
          (label (romacs-agent-documents--arg arguments "label"))
          (pages (romacs-agent-documents--pages buffer)))
      (cond ((integerp page)
             (unless (<= 1 page pages) (user-error "It has pages 1 to %d" pages))
             page)
            (label (or (documents-label-page label (documents-labels)) (user-error "No page is labelled %s" label)))
            (documents--pages documents--page)
            ((integerp (car documents--pending)) (car documents--pending))
            (t (or (documents-store-page (documents-store-identity buffer-file-name)) 1))))))

;;;; Results

(defun romacs-agent-documents--state (buffer &optional page)
  "What BUFFER's document is, at PAGE or the page it shows."
  (with-current-buffer buffer
    (let ((page (or page documents--page)))
      (romacs-mcp--object
       "file" buffer-file-name "title" (documents--title)
       "page" page "label" (or (documents-label page) :null)
       "pages" (romacs-agent-documents--pages buffer)
       "problem" (or documents--problem :null)
       "selection" (or (plist-get documents--selection :text) :null)
       "notes" (length documents--notes)))))

(defun romacs-agent-documents--text (buffer page text)
  "TEXT of PAGE of BUFFER's document as an object."
  (with-current-buffer buffer
    (romacs-mcp--object "page" page "label" (or (documents-label page) :null) "text" text)))

(defun romacs-agent-documents--snippet (text sought)
  "Where TEXT has SOUGHT, the words around it, or nil."
  (let ((case-fold-search t) (flat (replace-regexp-in-string "[ \t\n\f]+" " " text)))
    (when (string-match (regexp-quote (replace-regexp-in-string "[ \t\n]+" " " sought)) flat)
      (substring flat (max 0 (- (match-beginning 0) 80)) (min (length flat) (+ (match-end 0) 120))))))

(defun romacs-agent-documents--show (buffer)
  "Show BUFFER in a window, beside what the user is in."
  (unless (get-buffer-window buffer 'visible)
    (save-selected-window
      (display-buffer buffer '((display-buffer-reuse-window display-buffer-use-some-window display-buffer-pop-up-window)
                               (inhibit-same-window . t))))))

(defun romacs-agent-documents--point-at (buffer page text)
  "Point at TEXT on PAGE of BUFFER's document, or go to PAGE.
Answer how often TEXT is there."
  (with-current-buffer buffer
    (let ((hits (and text (documents-query (list 'search page page text)))))
      (if hits (documents-mark hits) (documents-goto-page page))
      (length hits))))

;;;; The tools' work

(defun romacs-agent-documents--open (arguments)
  "Show the page ARGUMENTS name, and the passage they quote on it."
  (let* ((buffer (romacs-agent-documents--buffer arguments))
         (page (romacs-agent-documents--page buffer arguments))
         (named (or (romacs-agent-documents--arg arguments "page") (romacs-agent-documents--arg arguments "label")
                    (romacs-agent-documents--arg arguments "mark")))
         (marked (and named (romacs-agent-documents--point-at buffer page (romacs-agent-documents--arg arguments "mark")))))
    (romacs-agent-documents--show buffer)
    (let ((state (romacs-agent-documents--state buffer page)))
      (puthash "marked" (if (romacs-agent-documents--arg arguments "mark") marked :null) state)
      state)))

(defun romacs-agent-documents--view (_arguments)
  "What documents the user sees, and the text of the page in the first."
  (require 'documents)
  (let ((states (mapcar #'romacs-agent-documents--state (romacs-agent-documents--seen))))
    (when states
      (with-current-buffer (car (romacs-agent-documents--seen))
        (puthash "text" (documents-query (list 'text documents--page)) (car states))))
    (romacs-mcp--object "documents" (vconcat states))))

(defun romacs-agent-documents--read (arguments)
  "The text of the pages ARGUMENTS name."
  (let* ((buffer (romacs-agent-documents--buffer arguments))
         (pages (romacs-agent-documents--pages buffer))
         (range (documents-parse-pages (or (romacs-agent-documents--arg arguments "pages")
                                           (number-to-string (buffer-local-value 'documents--page buffer)))
                                       pages))
         (last (min (cdr range) (+ (car range) romacs-agent-documents--read-limit -1))))
    (if (eq (romacs-agent-documents--arg arguments "ocr") t)
        (romacs-agent-documents--ocr buffer (car range))
      (romacs-mcp--object
       "pages" (vconcat (cl-loop for page from (car range) to last
                                 collect (romacs-agent-documents--text
                                          buffer page (with-current-buffer buffer (documents-query (list 'text page))))))
       "of" pages))))

(defun romacs-agent-documents--picture (buffer page width)
  "A PNG of PAGE of BUFFER's document, WIDTH pixels wide: its file and size."
  (let ((file (make-temp-file "romacs-page-" nil ".png")))
    (condition-case err
        (cons file (with-current-buffer buffer (documents-query (list 'picture page width file))))
      (error (delete-file file) (signal (car err) (cdr err))))))

(defun romacs-agent-documents--page-image (arguments)
  "The path of a picture of the page ARGUMENTS name."
  (let* ((buffer (romacs-agent-documents--buffer arguments))
         (page (romacs-agent-documents--page buffer arguments))
         (made (romacs-agent-documents--picture buffer page (max 100 (min 4000 (or (romacs-agent-documents--arg arguments "width") 1400))))))
    (romacs-mcp--object "page" page "path" (car made) "width" (plist-get (cdr made) :width) "height" (plist-get (cdr made) :height))))

(defun romacs-agent-documents--ocr (buffer page)
  "Read PAGE of BUFFER's document with tesseract: a deferred result."
  (unless (executable-find "tesseract") (user-error "Tesseract is not installed"))
  (let* ((file (car (romacs-agent-documents--picture buffer page 2400)))
         (output (generate-new-buffer " *document ocr*" t))
         result
         (process (make-process
                   :name "document-ocr" :buffer output :noquery t
                   :stderr (get-buffer-create " *document ocr errors*" t)
                   :command (list "tesseract" file "-" "-l" documents-ocr-language)
                   :sentinel (lambda (process _event)
                               (unless (process-live-p process)
                                 (setq result (if (= 0 (process-exit-status process))
                                                  (list (with-current-buffer output (buffer-string)))
                                                (list 'error (process-exit-status process))))
                                 (romacs-mcp-deferred-wake))))))
    (romacs-mcp-defer
     (lambda ()
       (pcase result
         (`(error ,status) (user-error "Tesseract failed (%s)" status))
         (`(,text) (list (romacs-mcp--object "pages" (vector (romacs-agent-documents--text buffer page text)) "ocr" t)))))
     (+ (float-time) 120)
     (lambda ()
       (when (process-live-p process) (delete-process process))
       (when (buffer-live-p output) (kill-buffer output))
       (ignore-errors (delete-file file))))))

(defun romacs-agent-documents--search (arguments)
  "The pages with the text ARGUMENTS name, from a page on, for a while."
  (let* ((buffer (romacs-agent-documents--buffer arguments))
         (text (romacs-agent-documents--arg arguments "text"))
         (pages (romacs-agent-documents--pages buffer))
         (limit (max 1 (min 50 (or (romacs-agent-documents--arg arguments "limit") 20))))
         (until (+ (float-time) romacs-agent-documents--search-time))
         (page (max 1 (or (romacs-agent-documents--arg arguments "from") 1)))
         hits)
    (with-current-buffer buffer
      (while (and (<= page pages) (< (length hits) limit) (< (float-time) until))
        (let ((last (min pages (+ page romacs-agent-documents--search-step -1))))
          (setq hits (append hits (delete-dups (mapcar #'car (documents-query (list 'search page last text)))))
                page (1+ last))))
      (romacs-mcp--object
       "hits" (vconcat (cl-loop for hit in (take limit hits)
                                collect (romacs-mcp--object
                                         "page" hit "label" (or (documents-label hit) :null)
                                         "snippet" (or (romacs-agent-documents--snippet (documents-query (list 'text hit)) text) :null))))
       "next" (cond ((> (length hits) limit) (1+ (nth (1- limit) hits)))
                    ((> page pages) :null)
                    (t page))
       "pages" pages))))

(defun romacs-agent-documents--outline (arguments)
  "The outline of the document ARGUMENTS name."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (depth (or (romacs-agent-documents--arg arguments "depth") 2)))
    (with-current-buffer buffer
      (romacs-mcp--object
       "headings" (vconcat (cl-loop for entry in (documents-outline)
                                    when (<= (plist-get entry :level) depth)
                                    collect (romacs-mcp--object "level" (plist-get entry :level) "title" (plist-get entry :title)
                                                                "page" (or (plist-get entry :page) :null))))))))

(defun romacs-agent-documents--mark (arguments)
  "Point at the text ARGUMENTS quote, or at nothing."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (text (romacs-agent-documents--arg arguments "text")))
    (if (null text)
        (progn (with-current-buffer buffer (documents-cancel)) (romacs-agent-documents--state buffer))
      (let* ((page (romacs-agent-documents--page buffer arguments))
             (marked (romacs-agent-documents--point-at buffer page text))
             (state (romacs-agent-documents--state buffer page)))
        (puthash "marked" marked state)
        state))))

(defun romacs-agent-documents--note (arguments)
  "Keep the note ARGUMENTS hold."
  (let* ((buffer (romacs-agent-documents--buffer arguments))
         (page (romacs-agent-documents--page buffer arguments))
         (quoted (romacs-agent-documents--arg arguments "quote")))
    (with-current-buffer buffer
      (let ((areas (and quoted (take 1 (mapcar #'cadr (documents-query (list 'search page page quoted)))))))
        (romacs-mcp--object
         "id" (documents-keep-note page :quote quoted :areas areas :author "agent"
                                   :note (romacs-agent-documents--arg arguments "note"))
         "page" page "found" (if areas t :false))))))

(defun romacs-agent-documents--notes (arguments)
  "The notes of the document ARGUMENTS name."
  (let ((buffer (romacs-agent-documents--buffer arguments)))
    (with-current-buffer buffer
      (documents--identify)
      (romacs-mcp--object
       "notes" (vconcat (cl-loop for note in documents--notes
                                 collect (romacs-mcp--object
                                          "id" (plist-get note :id) "page" (plist-get note :page)
                                          "quote" (or (plist-get note :quote) :null) "note" (or (plist-get note :note) :null)
                                          "author" (or (plist-get note :author) "user"))))))))

;;;; The tools

(defmacro romacs-agent-documents--tool (name description properties required function &rest annotations)
  "Register document tool NAME, which FUNCTION answers."
  (declare (indent 1))
  `(romacs-mcp-register-tool
    ,name ,description
    (romacs-mcp--schema (append '(("instance" . "string")) ,properties) ,required)
    (lambda (arguments) (romacs-mcp--instance arguments) (,function arguments))
    ,@annotations))

(defconst romacs-agent-documents--place '(("file" . "string") ("page" . "integer") ("label" . "string"))
  "How a tool names a page.")

(romacs-agent-documents--tool "document_open"
  "Show the user a page of a document (PDF, EPUB, XPS, CBZ) beside what they are doing, without moving their \
focus. page is its number in the file from 1, label the file's own name for it, often but not always the number \
printed on it; neither: where the user left it. mark: text on that page to point at. Answers what is shown."
  (append romacs-agent-documents--place '(("mark" . "string"))) nil romacs-agent-documents--open)

(romacs-agent-documents--tool "document_view"
  "What documents the user is looking at now, the selected window's first: file, page, label, the text they \
selected, and the first one's page text."
  nil nil romacs-agent-documents--view (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-documents--tool "document_read"
  "The text of pages of a document, \"N\" or \"N-M\" (numbers in the file, at most 20; default the page shown), \
without showing it. file: default the one the user looks at. Empty text means a scan: ocr true reads page N with \
tesseract, or look at document_page_image."
  '(("file" . "string") ("pages" . "string") ("ocr" . "boolean")) nil romacs-agent-documents--read
  (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-documents--tool "document_page_image"
  "Make a PNG of a page and answer its path, for you to look at: figures, atlases, scans. width in pixels \
(default 1400)."
  (append romacs-agent-documents--place '(("width" . "integer"))) nil romacs-agent-documents--page-image)

(romacs-agent-documents--tool "document_search"
  "Pages of one document that have text, whatever its case, with the words around it, from page from (default 1), \
at most limit (20). next is where to go on, null at the end."
  '(("file" . "string") ("text" . "string") ("from" . "integer") ("limit" . "integer")) '("text")
  romacs-agent-documents--search (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-documents--tool "document_outline"
  "A document's headings with their pages, to depth levels (default 2). Many books have none."
  '(("file" . "string") ("depth" . "integer")) nil romacs-agent-documents--outline
  (romacs-mcp--object "readOnlyHint" t))

(romacs-agent-documents--tool "document_mark"
  "Point at text on a page of the document, going there; without text, drop the marks. Nothing is kept."
  (append romacs-agent-documents--place '(("text" . "string"))) nil romacs-agent-documents--mark)

(romacs-agent-documents--tool "document_note"
  "Keep a note on a page in the user's notes, optionally on quote, text of that page, which stays highlighted."
  (append romacs-agent-documents--place '(("quote" . "string") ("note" . "string"))) '("note")
  romacs-agent-documents--note)

(romacs-agent-documents--tool "document_notes"
  "The notes kept on a document, the user's and agents'."
  '(("file" . "string")) nil romacs-agent-documents--notes (romacs-mcp--object "readOnlyHint" t))

(provide 'romacs-agent-documents)
;;; romacs-agent-documents.el ends here
