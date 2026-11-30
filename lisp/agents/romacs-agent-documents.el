;;; romacs-agent-documents.el --- Documents for agents  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; MCP tools over documents.el: an agent shows the user a page, reads what
;; the user sees, and points at it.  A tool with no file acts on the
;; document the user is looking at.  `page' is a page's number in the file,
;; `label' what the file calls it; every answer gives both.

;;; Code:

(require 'cl-lib)
(require 'romacs-mcp)

(declare-function documents-viewable-p "documents" (file))
(declare-function documents-directory "documents" ())
(declare-function documents--source "documents" ())
(declare-function documents--start "documents" ())
(declare-function documents-goto-page "documents" (page &optional place))
(declare-function documents-mark "documents" (page areas))
(declare-function documents-cancel "documents" ())
(declare-function documents-keep-note "documents" (page &rest note))
(declare-function documents-label-page "documents" (label labels))
(declare-function documents-page-facts "documents" ())
(declare-function documents-parse-pages "documents" (text pages))
(declare-function documents-engine-request "documents-engine" (source callback operation &rest arguments))
(defvar documents--facts)
(defvar documents--identity)
(defvar documents--notes)
(defvar documents--page)
(defvar documents--problem)
(defvar documents--reading)
(defvar documents-text--origin)

(defcustom documents-ocr-language "eng"
  "The languages tesseract reads a page in, as its -l takes them."
  :type 'string :group 'documents)

(defconst romacs-agent-documents--read-limit 20 "The most pages one call reads.")
(defconst romacs-agent-documents--search-step 8 "The pages a search reads at a time.")
(defconst romacs-agent-documents--search-time 40 "Seconds a search reads before it answers what it has.")
(defconst romacs-agent-documents--wait 120 "Seconds a call may take.")

;;;; Arguments and buffers

(defun romacs-agent-documents--arg (arguments name)
  "ARGUMENTS' NAME, JSON null as nil."
  (let ((value (gethash name arguments)))
    (unless (eq value :null) value)))

(defun romacs-agent-documents--seen ()
  "The documents' buffers windows show, the selected window's first."
  (cl-loop for window in (cons (frame-selected-window) (cl-mapcan (lambda (frame) (window-list frame 'no-minibuffer))
                                                                  (cons (selected-frame) (visible-frame-list))))
           for buffer = (window-buffer window)
           when (eq (buffer-local-value 'major-mode buffer) 'documents-mode)
           collect buffer into buffers
           finally return (delete-dups buffers)))

(defun romacs-agent-documents--buffer (arguments)
  "The buffer of the document ARGUMENTS name, or the one the user looks at."
  (require 'documents)
  (if-let* ((file (romacs-agent-documents--arg arguments "file")))
      (romacs-agent-documents--visit (expand-file-name file))
    (or (car (romacs-agent-documents--seen))
        (user-error "The user is looking at no document; give a file"))))

(defun romacs-agent-documents--visit (file)
  "The buffer that views the document FILE, reading it."
  (unless (documents-viewable-p file) (user-error "Not a document Romacs views: %s" file))
  (with-current-buffer (find-file-noselect file t)
    (unless (derived-mode-p 'documents-mode) (user-error "%s is open otherwise, in %s" file (buffer-name)))
    (unless documents--reading (documents--start))
    (current-buffer)))

;;;; Waiting

(defun romacs-agent-documents--deferred (start)
  "A tool result START supplies: called with a function that takes the value,
and one that takes an error message."
  (let (outcome)
    (funcall start
             (lambda (value) (setq outcome (list value)) (romacs-mcp-deferred-wake))
             (lambda (message) (setq outcome (list 'error message)) (romacs-mcp-deferred-wake)))
    (romacs-mcp-defer
     (lambda ()
       (when (and (eq (car outcome) 'error) (cdr outcome)) (user-error "%s" (cadr outcome)))
       outcome)
     (+ (float-time) romacs-agent-documents--wait))))

(defun romacs-agent-documents--ask (buffer done failed operation &rest arguments)
  "Ask the engine for OPERATION on BUFFER's document with ARGUMENTS.
DONE gets its value, FAILED the message of its error."
  (apply #'documents-engine-request (with-current-buffer buffer (documents--source))
         (pcase-lambda (`(,state . ,value))
           (if (eq state 'ok)
               (condition-case err (funcall done value)
                 (error (funcall failed (error-message-string err))))
             (funcall failed (error-message-string value))))
         operation arguments))

(defun romacs-agent-documents--page (buffer arguments done failed)
  "Call DONE with the page ARGUMENTS name in BUFFER, the one shown if none."
  (let ((page (romacs-agent-documents--arg arguments "page"))
        (label (romacs-agent-documents--arg arguments "label")))
    (cond ((integerp page)
           (romacs-agent-documents--ask
            buffer
            (lambda (facts)
              (unless (<= 1 page (plist-get facts :pages)) (error "It has pages 1 to %d" (plist-get facts :pages)))
              (funcall done page))
            failed 'documents-backend-info))
          (label (romacs-agent-documents--ask
                  buffer
                  (lambda (labels)
                    (funcall done (or (documents-label-page label labels) (error "No page is labelled %s" label))))
                  failed 'documents-engine-labels))
          (t (funcall done (buffer-local-value 'documents--page buffer))))))

;;;; Results

(defun romacs-agent-documents--state (buffer)
  "What BUFFER's document is and shows."
  (with-current-buffer buffer
    (let ((facts (documents-page-facts)))
      (romacs-mcp--object
       "file" buffer-file-name
       "title" (or (plist-get documents--facts :title) "")
       "page" documents--page
       "label" (or (plist-get facts :label) :null)
       "pages" (or (plist-get documents--facts :pages) :null)
       "problem" (or documents--problem :null)
       "selection" (or (romacs-agent-documents--selection buffer) :null)
       "notes" (length documents--notes)))))

(defun romacs-agent-documents--selection (buffer)
  "The text selected in BUFFER's page text, or nil."
  (when-let* ((text (get-buffer "*Document text*"))
              ((eq buffer (car (buffer-local-value 'documents-text--origin text)))))
    (with-current-buffer text
      (when (use-region-p) (buffer-substring-no-properties (region-beginning) (region-end))))))

(defun romacs-agent-documents--text (entry)
  "ENTRY, (PAGE LABEL TEXT), as an object."
  (pcase-let ((`(,page ,label ,text) entry))
    (romacs-mcp--object "page" page "label" (or label :null) "text" text)))

(defun romacs-agent-documents--snippet (text sought)
  "Where TEXT has SOUGHT, the words around it, or nil."
  (let ((case-fold-search t) (flat (replace-regexp-in-string "[ \t\n\f]+" " " text)))
    (when (string-match (regexp-quote (replace-regexp-in-string "[ \t\n]+" " " sought)) flat)
      (substring flat (max 0 (- (match-beginning 0) 80)) (min (length flat) (+ (match-end 0) 120))))))

(defun romacs-agent-documents--hits (entries sought)
  "Those of ENTRIES, each (PAGE LABEL TEXT), that have SOUGHT, as objects."
  (cl-loop for (page label text) in entries
           for snippet = (romacs-agent-documents--snippet text sought)
           when snippet
           collect (romacs-mcp--object "page" page "label" (or label :null) "snippet" snippet)))

;;;; The tools' work

(defun romacs-agent-documents--show (buffer)
  "Show BUFFER in a window, beside what the user is in."
  (unless (get-buffer-window buffer 'visible)
    (save-selected-window
      (display-buffer buffer '((display-buffer-reuse-window display-buffer-use-some-window display-buffer-pop-up-window)
                               (inhibit-same-window . t)))))
  (with-current-buffer buffer (documents--refresh)))

(declare-function documents--refresh "documents" ())

(defun romacs-agent-documents--point-at (buffer page text done failed)
  "Point at TEXT on PAGE of BUFFER, then call DONE with how often it is there."
  (romacs-agent-documents--ask
   buffer
   (lambda (areas)
     (with-current-buffer buffer (if areas (documents-mark page areas) (documents-goto-page page)))
     (funcall done (length areas)))
   failed 'documents-backend-find page text))

(defun romacs-agent-documents--open (arguments)
  "Show the page ARGUMENTS name, and the passage they quote on it."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (quote-text (romacs-agent-documents--arg arguments "mark")))
    (romacs-agent-documents--show buffer)
    (romacs-agent-documents--deferred
     (lambda (done failed)
       (romacs-agent-documents--when-open
        buffer
        (lambda ()
          (romacs-agent-documents--page
           buffer arguments
           (lambda (page)
             (if quote-text
                 (romacs-agent-documents--point-at
                  buffer page quote-text
                  (lambda (count) (romacs-agent-documents--opened buffer page count done failed)) failed)
               (with-current-buffer buffer (documents-goto-page page))
               (romacs-agent-documents--opened buffer page nil done failed)))
           failed))
        failed)))))

(defun romacs-agent-documents--opened (buffer page marked done failed)
  "Call DONE with what BUFFER shows at PAGE, MARKED passages pointed at."
  (romacs-agent-documents--ask
   buffer
   (lambda (facts)
     (let ((state (romacs-agent-documents--state buffer)))
       (puthash "label" (or (plist-get facts :label) :null) state)
       (puthash "marked" (or marked :null) state)
       (funcall done state)))
   failed 'documents-backend-page page))

(defun romacs-agent-documents--when-open (buffer done failed)
  "Call DONE once the engine has opened BUFFER's document, FAILED if it cannot."
  (romacs-agent-documents--ask
   buffer
   (lambda (facts)
     (with-current-buffer buffer (unless documents--facts (documents--learned facts)))
     (funcall done))
   failed 'documents-backend-info))

(declare-function documents--learned "documents" (facts))

(defun romacs-agent-documents--view (_arguments)
  "What documents the user sees, and the text of the page in the first."
  (require 'documents)
  (let ((buffers (romacs-agent-documents--seen)))
    (if (null buffers) (romacs-mcp--object "documents" [])
      (romacs-agent-documents--deferred
       (lambda (done failed)
         (romacs-agent-documents--ask
          (car buffers)
          (lambda (texts)
            (let ((states (mapcar #'romacs-agent-documents--state buffers)))
              (puthash "text" (nth 2 (car texts)) (car states))
              (funcall done (romacs-mcp--object "documents" (vconcat states)))))
          failed 'documents-engine-texts
          (buffer-local-value 'documents--page (car buffers)) (buffer-local-value 'documents--page (car buffers))))))))

(defun romacs-agent-documents--read (arguments)
  "The text of the pages ARGUMENTS name."
  (let ((buffer (romacs-agent-documents--buffer arguments)))
    (romacs-agent-documents--deferred
     (lambda (done failed)
       (romacs-agent-documents--ask
        buffer
        (lambda (facts)
          (pcase-let* ((shown (number-to-string (buffer-local-value 'documents--page buffer)))
                       (`(,first . ,last) (documents-parse-pages (or (romacs-agent-documents--arg arguments "pages") shown)
                                                                 (plist-get facts :pages)))
                       (last (min last (+ first romacs-agent-documents--read-limit -1))))
            (if (eq (romacs-agent-documents--arg arguments "ocr") t)
                (romacs-agent-documents--ocr buffer first done failed)
              (romacs-agent-documents--ask
               buffer
               (lambda (texts)
                 (funcall done (romacs-mcp--object "pages" (vconcat (mapcar #'romacs-agent-documents--text texts))
                                                   "of" (plist-get facts :pages))))
               failed 'documents-engine-texts first last))))
        failed 'documents-backend-info)))))

(defun romacs-agent-documents--picture (buffer page width done failed)
  "Make PAGE of BUFFER a PNG WIDTH pixels wide; DONE gets its :file."
  (let ((file (concat (make-temp-name (expand-file-name (format "page-%d-" page) (documents-directory))) ".png")))
    (romacs-agent-documents--ask
     buffer done
     (lambda (message) (ignore-errors (delete-file file)) (funcall failed message))
     'documents-backend-render page (list :width width :type 'png) file)))

(defun romacs-agent-documents--ocr (buffer page done failed)
  "Read PAGE of BUFFER by tesseract."
  (unless (executable-find "tesseract") (error "Tesseract is not installed"))
  (romacs-agent-documents--picture
   buffer page 2400
   (lambda (picture)
     (let ((file (plist-get picture :file)))
       (romacs-agent-documents--tesseract
        file
        (lambda (text)
          (ignore-errors (delete-file file))
          (if (stringp text)
              (funcall done (romacs-mcp--object
                             "pages" (vector (romacs-agent-documents--text (list page nil text))) "ocr" t))
            (funcall failed (format "Tesseract failed: %s" text)))))))
   failed))

(defun romacs-agent-documents--tesseract (file callback)
  "Read FILE by tesseract; CALLBACK gets its text, or a list of what went wrong."
  (condition-case err
      (let* ((output (generate-new-buffer " *document ocr*" t))
             (process (make-process
                       :name "document-ocr" :buffer output :stderr (get-buffer-create " *document ocr errors*" t)
                       :noquery t :command (list "tesseract" file "-" "-l" documents-ocr-language)
                       :sentinel (lambda (process _event) (romacs-agent-documents--ocr-ended process callback)))))
        (run-at-time romacs-agent-documents--wait nil
                     (lambda () (when (process-live-p process) (delete-process process)))))
    (error (funcall callback (list err)))))

(defun romacs-agent-documents--ocr-ended (process callback)
  "Give CALLBACK what PROCESS, a tesseract, read once it has ended."
  (unless (process-live-p process)
    (let* ((output (process-buffer process))
           (text (with-current-buffer output (buffer-string))))
      (kill-buffer output)
      (funcall callback (if (= 0 (process-exit-status process)) text (list (process-exit-status process)))))))

(defun romacs-agent-documents--page-image (arguments)
  "The path of a picture of the page ARGUMENTS name."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (width (or (romacs-agent-documents--arg arguments "width") 1400)))
    (romacs-agent-documents--deferred
     (lambda (done failed)
       (romacs-agent-documents--page
        buffer arguments
        (lambda (page)
          (romacs-agent-documents--picture
           buffer page (max 100 (min width 4000))
           (lambda (picture)
             (funcall done (romacs-mcp--object "page" page "path" (plist-get picture :file)
                                               "width" (plist-get picture :width) "height" (plist-get picture :height))))
           failed))
        failed)))))

(defun romacs-agent-documents--search (arguments)
  "The pages with the text ARGUMENTS name."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (text (romacs-agent-documents--arg arguments "text"))
        (from (or (romacs-agent-documents--arg arguments "from") 1))
        (limit (max 1 (min 50 (or (romacs-agent-documents--arg arguments "limit") 20)))))
    (romacs-agent-documents--deferred
     (lambda (done failed)
       (romacs-agent-documents--ask
        buffer
        (lambda (facts)
          (romacs-agent-documents--search-on
           (list :buffer buffer :text text :limit limit :pages (plist-get facts :pages)
                 :until (+ (float-time) romacs-agent-documents--search-time))
           (max 1 from) nil done failed))
        failed 'documents-backend-info)))))

(defun romacs-agent-documents--search-on (search page hits done failed)
  "Go on with SEARCH at PAGE, HITS found, until its limit, its time or the end."
  (if (or (> page (plist-get search :pages)) (>= (length hits) (plist-get search :limit))
          (> (float-time) (plist-get search :until)))
      (funcall done (romacs-mcp--object
                     "hits" (vconcat hits) "next" (if (> page (plist-get search :pages)) :null page)
                     "pages" (plist-get search :pages)))
    (let ((last (min (plist-get search :pages) (+ page romacs-agent-documents--search-step -1))))
      (romacs-agent-documents--ask
       (plist-get search :buffer)
       (lambda (texts)
         (romacs-agent-documents--search-on
          search (1+ last) (append hits (romacs-agent-documents--hits texts (plist-get search :text))) done failed))
       failed 'documents-engine-texts page last))))

(defun romacs-agent-documents--outline (arguments)
  "The outline of the document ARGUMENTS name."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (depth (or (romacs-agent-documents--arg arguments "depth") 2)))
    (romacs-agent-documents--deferred
     (lambda (done failed)
       (romacs-agent-documents--ask
        buffer
        (lambda (outline)
          (funcall done (romacs-mcp--object
                         "headings" (vconcat (cl-loop for entry in outline
                                                      when (<= (plist-get entry :level) depth)
                                                      collect (romacs-agent-documents--heading entry))))))
        failed 'documents-backend-outline)))))

(defun romacs-agent-documents--heading (entry)
  "The outline's ENTRY as an object."
  (romacs-mcp--object "level" (plist-get entry :level) "title" (plist-get entry :title)
                      "page" (or (plist-get entry :page) :null)))

(defun romacs-agent-documents--mark (arguments)
  "Point at the text ARGUMENTS quote, or at nothing."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (text (romacs-agent-documents--arg arguments "text")))
    (if (null text)
        (with-current-buffer buffer (documents-cancel) (romacs-agent-documents--state buffer))
      (romacs-agent-documents--deferred
       (lambda (done failed)
         (romacs-agent-documents--page
          buffer arguments
          (lambda (page)
            (romacs-agent-documents--point-at
             buffer page text
             (lambda (count) (romacs-agent-documents--opened buffer page count done failed)) failed))
          failed))))))

(defun romacs-agent-documents--note (arguments)
  "Keep the note ARGUMENTS hold."
  (let ((buffer (romacs-agent-documents--buffer arguments))
        (quoted (romacs-agent-documents--arg arguments "quote")))
    (romacs-agent-documents--deferred
     (lambda (done failed)
       (romacs-agent-documents--identified
        buffer
        (lambda ()
          (romacs-agent-documents--page
           buffer arguments
           (lambda (page)
             (romacs-agent-documents--quoted-areas
              buffer page quoted
              (lambda (areas)
                (funcall done
                         (with-current-buffer buffer
                           (romacs-mcp--object
                            "id" (documents-keep-note page :quote quoted :areas areas :author "agent"
                                                      :note (romacs-agent-documents--arg arguments "note"))
                            "page" page "found" (if areas t :false)))))
              failed))
           failed))
        failed)))))

(defun romacs-agent-documents--quoted-areas (buffer page quoted done failed)
  "Call DONE with the first area of QUOTED on PAGE of BUFFER, as a list."
  (if (null quoted) (funcall done nil)
    (romacs-agent-documents--ask buffer (lambda (areas) (funcall done (take 1 areas))) failed
                                 'documents-backend-find page quoted)))

(defun romacs-agent-documents--identified (buffer done failed)
  "Call DONE once BUFFER's document is identified."
  (if (buffer-local-value 'documents--identity buffer) (funcall done)
    (romacs-agent-documents--ask
     buffer
     (lambda (identity)
       (with-current-buffer buffer (unless documents--identity (documents--identified identity)))
       (funcall done))
     failed 'documents-engine-identity (buffer-file-name buffer))))

(declare-function documents--identified "documents" (identity))

(defun romacs-agent-documents--notes (arguments)
  "The notes of the document ARGUMENTS name."
  (let ((buffer (romacs-agent-documents--buffer arguments)))
    (romacs-agent-documents--deferred
     (lambda (done failed)
       (romacs-agent-documents--identified
        buffer
        (lambda ()
          (funcall done (romacs-mcp--object
                         "notes" (vconcat (mapcar #'romacs-agent-documents--note-object
                                                  (buffer-local-value 'documents--notes buffer))))))
        failed)))))

(defun romacs-agent-documents--note-object (note)
  "NOTE as an object."
  (romacs-mcp--object "id" (plist-get note :id) "page" (plist-get note :page)
                      "quote" (or (plist-get note :quote) :null) "note" (or (plist-get note :note) :null)
                      "author" (or (plist-get note :author) "user")))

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
  "Show the user a page of a document (PDF) beside what they are doing, without moving their focus. page is its \
number in the file from 1, label the file's own name for it, often but not always the number printed on it; \
neither: where the user left it. mark: text on that page to point at. Answers what is shown."
  (append romacs-agent-documents--place '(("mark" . "string"))) nil romacs-agent-documents--open)

(romacs-agent-documents--tool "document_view"
  "What documents the user is looking at now, the selected window's first: file, page, label, selected text, and \
the first one's page text."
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
at most limit (20). next is where to go on, null at the end: a long book takes several calls."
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
