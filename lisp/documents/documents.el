;;; documents.el --- View documents a page at a time  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; A buffer that visits a document shows one page of it, as an image the
;; engine (documents-engine.el) made.  The document's bytes never enter the
;; buffer.  Which formats there are is `documents-backends'.
;;
;; A page's number is its place in the file, from 1; its label is what the
;; file says is printed on it, which is not always so.

;;; Code:

(require 'cl-lib)
(require 'documents-engine)
(require 'documents-store)

(defcustom documents-fit 'width
  "How large a page is shown at first: fit to the window's width, or whole."
  :type '(choice (const width) (const page) (number :tag "Zoom"))
  :group 'documents)

(defcustom documents-pictures-kept 8
  "How many pages' pictures a buffer keeps.
It keeps the page's and its neighbours' whatever this is."
  :type 'natnum
  :group 'documents)

(defcustom documents-invert nil
  "Whether pages are shown with their colours inverted."
  :type 'boolean
  :group 'documents)

(defface documents-mark '((t :inherit match))
  "A passage an agent or a search points at: its background tints it."
  :group 'documents)
(defface documents-note '((t :inherit highlight))
  "A passage with a note: its background tints it."
  :group 'documents)
(defface documents-title '((t :inherit mode-line-buffer-id)) "The document's title."
  :group 'documents)
(defface documents-page '((t :inherit shadow)) "The page's number and label."
  :group 'documents)
(defface documents-problem '((t :inherit error)) "Why a page is not shown."
  :group 'documents)

(defvar-local documents--password nil "The document's password, or nil.")
(defvar-local documents--reading nil
  "What tells this reading of the document from an earlier one, or nil.")
(defvar-local documents--identity nil "The document's identity, or nil while unknown.")
(defvar-local documents--facts nil "The document's (:pages N :title TITLE), or nil while unknown.")
(defvar-local documents--outline 'unknown "The document's outline, or `unknown'.")
(defvar-local documents--labels nil "The pages' labels, once asked for.")
(defvar-local documents--page 1 "The page shown.")
(defvar-local documents--zoom nil "How large the page is shown: `documents-fit''s values.")
(defvar-local documents--inverted nil "Whether pages are shown inverted.")
(defvar-local documents--notes nil "The document's notes.")
(defvar-local documents--marks nil "Passages pointed at, each (PAGE . AREAS).")
(defvar-local documents--pictures nil "Pictures made, latest first: each (KEY . PICTURE).")
(defvar-local documents--asked nil "The picture key being made, or nil.")
(defvar-local documents--back nil "Pages left by a jump, latest first.")
(defvar-local documents--forward nil "Pages left by going back, latest first.")
(defvar-local documents--sought nil "The text last searched for, or nil.")
(defvar-local documents--seeking nil "What identifies the search running, or nil.")
(defvar-local documents--problem nil "Why the page is not shown, or nil.")
(defvar-local documents--chosen nil "Whether a page was asked for, so the place left is not gone to.")
(defvar-local documents--place nil
  "Where on the page to scroll once it is shown, or nil.
It is `top', `bottom', a height in points to show a third of the way
down, or (top . HEIGHT) to show at the window's top.")

(defvar documents-shown-functions nil
  "Called with no argument in a document's buffer whenever a page is shown.")

;;;; Pure parts

(defun documents--clamp (page pages)
  "PAGE within 1 and PAGES."
  (max 1 (min page (max 1 pages))))

(defun documents--tint (face areas)
  "AREAS as marks of FACE's background colour."
  (let ((colour (or (color-values (or (face-background face nil t) "yellow")) '(65535 65535 0))))
    (mapcar (lambda (area) (append (mapcar (lambda (part) (documents--pale (/ part 65535.0))) colour) area))
            areas)))

(defun documents--pale (part)
  "PART of a colour, 0 to 1, light enough to leave black text readable."
  (+ 0.55 (* 0.45 part)))

(defun documents--areas (page passages)
  "The areas on PAGE of PASSAGES, each (PAGE . AREAS)."
  (cl-loop for (at . areas) in passages when (= at page) append areas))

(defun documents--page-marks (page)
  "The marks to paint on PAGE of this buffer's document."
  (append (documents--tint 'documents-note
                           (cl-loop for note in documents--notes
                                    when (= page (plist-get note :page)) append (plist-get note :areas)))
          (documents--tint 'documents-mark (documents--areas page documents--marks))))

(defun documents-parse-pages (text pages)
  "The (FIRST . LAST) TEXT, \"N\" or \"N-M\", names of PAGES pages."
  (unless (string-match "\\`[ \t]*\\([0-9]+\\)\\(?:[ \t]*-[ \t]*\\([0-9]+\\)\\)?[ \t]*\\'" text)
    (user-error "Pages are N or N-M, not %s" text))
  (let* ((first (documents--clamp (string-to-number (match-string 1 text)) pages))
         (last (if (match-string 2 text) (string-to-number (match-string 2 text)) first)))
    (cons first (max first (documents--clamp last pages)))))

(defun documents--title ()
  "The document's title, or its file's name."
  (let ((title (plist-get documents--facts :title)))
    (if (or (null title) (string-blank-p title)) (file-name-base (or buffer-file-name (buffer-name))) title)))

;;;; Asking the engine

(defun documents--source ()
  "This buffer's (FILE . PASSWORD)."
  (cons buffer-file-name documents--password))

(defun documents--ask (callback operation &rest arguments)
  "Ask the engine for OPERATION on this document with ARGUMENTS.
CALLBACK gets the outcome here, or nil elsewhere if this reading is over."
  (let ((buffer (current-buffer)) (reading documents--reading))
    (apply #'documents-engine-request (documents--source)
           (lambda (outcome)
             (if (and (buffer-live-p buffer) (eq reading (buffer-local-value 'documents--reading buffer)))
                 (with-current-buffer buffer (funcall callback outcome))
               (with-temp-buffer (funcall callback nil))))
           operation arguments)))

(defun documents--request (callback operation &rest arguments)
  "Ask for OPERATION with ARGUMENTS; CALLBACK gets its value, the user its error."
  (apply #'documents--ask
         (pcase-lambda (`(,state . ,value))
           (pcase state
             ('ok (funcall callback value))
             ('error (message "%s" (error-message-string value)))))
         operation arguments))

(defun documents--show-problem (condition)
  "Say in the page's stead that CONDITION keeps it from being shown."
  (setq documents--problem (if (eq (nth 3 condition) 1)
                               (substitute-command-keys
                                "It needs a password: \\<documents-mode-map>\\[documents-password]")
                             (error-message-string condition)))
  (documents--draw))

(defun documents-password (password)
  "Open this document with PASSWORD."
  (interactive (list (read-passwd "Password: ")) documents-mode)
  (setq documents--password password)
  (documents--start))

(defun documents--start ()
  "Learn of this buffer's document, then show the page it was left at."
  (setq documents--reading (list buffer-file-name (float-time)) documents--problem nil documents--asked nil
        documents--seeking nil)
  (documents--ask (pcase-lambda (`(,state . ,value))
                    (pcase state
                      ('ok (documents--learned value))
                      ('error (documents--show-problem value))))
                  'documents-backend-info)
  (documents--ask (pcase-lambda (`(,state . ,value)) (when (eq state 'ok) (documents--identified value)))
                  'documents-engine-identity buffer-file-name))

(defun documents--learned (facts)
  "Keep FACTS of the document, show its page, and read its outline."
  (unless documents--facts (documents-with-outline #'ignore))
  (setq documents--facts facts
        documents--problem nil
        documents--page (documents--clamp documents--page (plist-get facts :pages)))
  (documents--refresh))

(defun documents--identified (identity)
  "Keep the document's IDENTITY; go to its place, and read its notes."
  (setq documents--identity identity
        documents--notes (documents-store-notes identity))
  (when-let* ((page (and (not documents--chosen) (documents-store-page identity))))
    (setq documents--page page))
  (when documents--facts (documents--learned documents--facts)))

(defun documents--pages ()
  "How many pages the document has."
  (or (plist-get documents--facts :pages) (user-error "The document is still opening")))

;;;; Places

(defvar documents--place-timer nil "The timer that records places, or nil.")

(defun documents--leave ()
  "Record the page this document is at."
  (when (and documents--identity documents--facts buffer-file-name)
    (documents-store-visit documents--identity buffer-file-name (documents--title) documents--page)))

(defun documents--leave-all ()
  "Record the page each document is at."
  (setq documents--place-timer nil)
  (dolist (buffer (buffer-list))
    (with-current-buffer buffer
      (when (derived-mode-p 'documents-mode) (documents--leave)))))

(defun documents--leave-soon ()
  "Record the pages documents are at once Romacs is idle."
  (unless documents--place-timer
    (setq documents--place-timer (run-with-idle-timer 2 nil #'documents--leave-all))))

;;;; Pictures

(defvar documents--directory nil "Where pictures are kept, made as it is needed.")

(defun documents-directory ()
  "The private directory pictures are kept in, in memory where the system has one."
  (unless (and documents--directory (file-directory-p documents--directory))
    (let ((runtime (getenv "XDG_RUNTIME_DIR")))
      (let ((temporary-file-directory (if (and runtime (file-writable-p runtime)) runtime temporary-file-directory)))
        (setq documents--directory (make-temp-file "romacs-documents-" t)))))
  documents--directory)

(defun documents--end ()
  "Record every place and drop every picture, as Romacs ends."
  (with-demoted-errors "Documents: %S" (documents--leave-all))
  (when documents--directory
    (with-demoted-errors "Documents: %S" (delete-directory documents--directory t))))

(add-hook 'kill-emacs-hook #'documents--end)

(defun documents--picture-options (window)
  "How pages are made for WINDOW."
  (list :fit documents--zoom :body (cons (window-body-width window t) (window-body-height window t))
        :scale (romacs-device-scale (window-frame window)) :invert documents--inverted))

(defun documents--picture-key (page window)
  "What tells PAGE's picture in WINDOW from any other."
  (append (list page documents--reading :marks (documents--page-marks page)) (documents--picture-options window)))

(defun documents--window ()
  "The window this buffer is shown in, or nil."
  (if (eq (window-buffer) (current-buffer)) (selected-window) (get-buffer-window nil t)))

(defun documents--refresh ()
  "Show the page, making its picture if there is none, and those beside it."
  (when-let* ((window (documents--window)))
    (cond ((null documents--reading) (documents--start))
          (documents--facts
           (documents--draw)
           (unless documents--asked
             (when-let* ((key (documents--missing window))) (documents--make key)))))))

(defun documents--missing (window)
  "The key of the next picture to make for WINDOW, or nil."
  (cl-loop for page in (list documents--page (1+ documents--page) (1- documents--page))
           for key = (and (<= 1 page (documents--pages)) (documents--picture-key page window))
           when (and key (not (assoc key documents--pictures))) return key))

(defun documents--make (key)
  "Ask for the picture KEY names."
  (let ((file (make-temp-name (expand-file-name "page-" (documents-directory)))))
    (setq documents--asked key)
    (apply #'documents--ask (lambda (outcome) (documents--made key file outcome))
           'documents-engine-show (car key) file (cddr key))))

(defun documents--made (key file outcome)
  "Keep OUTCOME's picture in FILE, the one KEY names, and show the page."
  (unless (eq (car outcome) 'ok) (ignore-errors (delete-file file)))
  (when outcome (setq documents--asked nil))
  (pcase outcome
    (`(ok . ,picture)
     (setq documents--problem nil)
     (documents--keep (cons key picture))
     (documents--refresh))
    (`(error . ,condition)
     (when (eql (car key) documents--page) (documents--show-problem condition)))))

(defun documents--keep (entry)
  "Keep ENTRY, a (KEY . PICTURE), as the latest used; drop what is past the limit."
  (let ((kept (cons entry (remq entry documents--pictures))) (limit (max 4 documents-pictures-kept)))
    (mapc #'documents--drop-picture (nthcdr limit kept))
    (setq documents--pictures (take limit kept))))

(defun documents--drop-picture (entry)
  "Forget ENTRY, a (KEY . PICTURE)."
  (image-flush (documents--image (cdr entry)) t)
  (ignore-errors (delete-file (plist-get (cdr entry) :file))))

(defun documents--image (picture)
  "PICTURE as an image."
  (list 'image :type 'pbm :file (plist-get picture :file) :scale 1
        :width (round (plist-get picture :shown-width)) :height (round (plist-get picture :shown-height))
        :ascent 100))

(defun documents--picture ()
  "The picture of the page in the window it is in, or nil."
  (when-let* ((window (documents--window)))
    (cdr (assoc (documents--picture-key documents--page window) documents--pictures))))

(defun documents-page-facts ()
  "What is known of the page shown: its :page, :label, :width, :height and :links."
  (cl-loop for (key . picture) in documents--pictures
           when (= (car key) documents--page) return picture))

;;;; Drawing

(defun documents--draw ()
  "Show the page's picture, or why there is none; keep the old one meanwhile."
  (let ((picture (documents--picture)) (inhibit-read-only t))
    (cond (picture (documents--draw-picture picture))
          (documents--problem (documents--draw-text documents--problem 'documents-problem))
          ((= (buffer-size) 0) (documents--draw-text "Opening…" 'documents-page)))
    (force-mode-line-update)))

(defun documents--draw-text (text face)
  "Show TEXT in FACE in the page's stead."
  (with-silent-modifications
    (erase-buffer)
    (insert (propertize text 'face face) "\n")))

(defun documents--draw-picture (picture)
  "Show PICTURE, centred, scrolled to where it is to be."
  (let* ((image (documents--image picture))
         (spare (- (window-body-width (documents--window) t) (plist-get (cdr image) :width))))
    (documents--keep (rassq picture documents--pictures))
    (unless (equal image (get-text-property (max 1 (1- (point-max))) 'display))
      (with-silent-modifications
        (erase-buffer)
        (when (> spare 1) (insert (propertize " " 'display `(space :width (,(/ spare 2))))))
        (insert (propertize " " 'display image 'pointer 'arrow)))
      (goto-char (point-min))
      (run-hooks 'documents-shown-functions))
    (documents--settle picture)))

(defun documents--settle (picture)
  "Scroll the windows of PICTURE's page to `documents--place', within the page."
  (dolist (window (get-buffer-window-list nil nil t))
    (let* ((shown (plist-get picture :shown-height))
           (most (max 0 (- (round shown) (window-body-height window t))))
           (points (/ shown (float (plist-get picture :height))))
           (to (pcase documents--place
                 ('top 0)
                 ('bottom most)
                 ((and height (pred numberp)) (round (- (* height points) (/ (window-body-height window t) 3.0))))
                 (`(top . ,height) (round (* height points)))
                 (_ (window-vscroll window t)))))
      (set-window-vscroll window (max 0 (min most to)) t t)))
  (setq documents--place nil))

(defun documents--header ()
  "The header line: the document, its page and what is going on."
  (let ((label (plist-get (documents-page-facts) :label)))
    (concat " "
            (propertize (concat (format "%d" documents--page)
                                (when documents--facts (format " of %d" (plist-get documents--facts :pages)))
                                (when (and label (not (equal label (number-to-string documents--page))))
                                  (format " (label %s)" label)))
                        'face 'documents-page)
            "  " (propertize (documents--title) 'face 'documents-title)
            (when documents--seeking (propertize "  searching…" 'face 'documents-page)))))

;;;; Going about

(defun documents--show-page (page &optional place)
  "Show PAGE at PAGE's PLACE, `documents--place''s values, its top if nil."
  (setq documents--page (documents--clamp page (documents--pages))
        documents--place (or place 'top)
        documents--chosen t)
  (documents--leave-soon)
  (documents--refresh))

(defun documents-goto-page (page &optional place)
  "Go to PAGE, its number in the file, at PLACE; `documents-back' returns."
  (interactive (list (read-number "Page: " documents--page)) documents-mode)
  (unless (= page documents--page)
    (push documents--page documents--back)
    (setq documents--forward nil))
  (documents--show-page page place))

(defun documents-goto-label (label)
  "Go to the page the document labels LABEL."
  (interactive "sPage label: " documents-mode)
  (documents-with-labels
   (lambda (labels)
     (documents-goto-page (or (documents-label-page label labels) (user-error "No page is labelled %s" label))))))

(defun documents-label-page (label labels)
  "The page whose label among LABELS is LABEL, or nil."
  (when-let* ((index (cl-position label labels :test #'equal))) (1+ index)))

(defun documents-with-labels (callback)
  "Call CALLBACK with the pages' labels in order, here."
  (if documents--labels (funcall callback documents--labels)
    (documents--request (lambda (labels) (setq documents--labels labels) (funcall callback labels))
                        'documents-engine-labels)))

(defun documents-next-page (&optional count)
  "Go COUNT pages on."
  (interactive "p" documents-mode)
  (let ((page (+ documents--page (or count 1))))
    (when (> page (documents--pages)) (user-error "The last page"))
    (when (< page 1) (user-error "The first page"))
    (documents--show-page page)))

(defun documents-previous-page (&optional count)
  "Go COUNT pages back."
  (interactive "p" documents-mode)
  (documents-next-page (- (or count 1))))

(defun documents-first-page () "Go to the first page." (interactive nil documents-mode) (documents-goto-page 1))

(defun documents-last-page ()
  "Go to the last page."
  (interactive nil documents-mode)
  (documents-goto-page (documents--pages)))

(defun documents-back ()
  "Go to the page the last jump left."
  (interactive nil documents-mode)
  (let ((page (or (pop documents--back) (user-error "No jump to go back from"))))
    (push documents--page documents--forward)
    (documents--show-page page)))

(defun documents-forward ()
  "Go to the page `documents-back' left."
  (interactive nil documents-mode)
  (let ((page (or (pop documents--forward) (user-error "No jump to go forward to"))))
    (push documents--page documents--back)
    (documents--show-page page)))

(defun documents--scroll (pixels)
  "Scroll PIXELS down the page, to the next page past its end.
Nothing happens while the page's picture is still being made."
  (when-let* ((picture (documents--picture)))
    (let* ((at (window-vscroll nil t))
           (end (max 0 (- (round (plist-get picture :shown-height)) (window-body-height nil t)))))
      (cond ((and (> pixels 0) (>= (+ at (frame-char-height)) end)) (documents-next-page))
            ((and (< pixels 0) (<= at 0))
             (when (> documents--page 1) (documents--show-page (1- documents--page) 'bottom)))
            (t (set-window-vscroll nil (max 0 (min (+ at pixels) end)) t t))))))

(defun documents-scroll-down-page ()
  "Scroll a windowful on."
  (interactive nil documents-mode)
  (documents--scroll (- (window-body-height nil t) (* 2 (frame-char-height)))))

(defun documents-scroll-up-page ()
  "Scroll a windowful back."
  (interactive nil documents-mode)
  (documents--scroll (- (* 2 (frame-char-height)) (window-body-height nil t))))

(defun documents-scroll-line (&optional count)
  "Scroll COUNT lines on."
  (interactive "p" documents-mode)
  (documents--scroll (* (or count 1) 3 (frame-char-height))))

(defun documents-scroll-line-back (&optional count)
  "Scroll COUNT lines back."
  (interactive "p" documents-mode)
  (documents-scroll-line (- (or count 1))))

;;;; Size and colours

(defun documents--set-zoom (zoom)
  "Show pages at ZOOM."
  (setq documents--zoom zoom)
  (documents--refresh))

(defun documents-fit-width () "Fit the page to the window's width." (interactive nil documents-mode)
  (documents--set-zoom 'width))

(defun documents-fit-page () "Fit the whole page in the window." (interactive nil documents-mode)
  (documents--set-zoom 'page))

(defun documents--zoom-now ()
  "The zoom the page is shown at, 1.0 for 96 pixels an inch."
  (let ((picture (documents-page-facts)))
    (if picture (/ (plist-get picture :shown-width) (* (/ 96 72.0) (plist-get picture :width))) 1.0)))

(defun documents-enlarge (&optional factor)
  "Show the page larger by FACTOR, 1.25 if nil."
  (interactive nil documents-mode)
  (documents--set-zoom (max 0.1 (min 4.0 (* (documents--zoom-now) (or factor 1.25))))))

(defun documents-shrink () "Show the page smaller." (interactive nil documents-mode) (documents-enlarge 0.8))

(defun documents-toggle-invert ()
  "Show pages with their colours inverted, or not."
  (interactive nil documents-mode)
  (setq documents--inverted (not documents--inverted))
  (documents--refresh))

(defun documents--resized (&rest _)
  "Show the page as its window is now."
  (dolist (buffer (delete-dups (mapcar #'window-buffer (window-list nil 'no-minibuffer))))
    (when (eq (buffer-local-value 'major-mode buffer) 'documents-mode)
      (with-current-buffer buffer (documents--refresh)))))

;;;; Links and text

(defun documents-follow-link ()
  "Choose a link of the page and follow it."
  (interactive nil documents-mode)
  (let* ((links (cl-loop for (_x1 _y1 _x2 _y2 target) in (plist-get (documents-page-facts) :links)
                         collect (cons (or (plist-get target :uri) (format "Page %d" (plist-get target :page))) target)))
         (chosen (completing-read "Link: " (or links (user-error "The page has no links")) nil t)))
    (documents--follow (cdr (assoc chosen links)))))

(defun documents--follow (target)
  "Go to TARGET, a link's."
  (pcase target
    (`(:page ,page) (documents-goto-page page))
    (`(:uri ,uri) (browse-url uri))))

(defvar-local documents-text--origin nil "The (BUFFER . PAGE) whose text this buffer holds.")

(defvar-keymap documents-text-mode-map
  :doc "Keys of `documents-text-mode'."
  :parent special-mode-map
  "t" #'documents-text-add-note "RET" #'documents-text-mark)

(define-derived-mode documents-text-mode special-mode "Document Text"
  "The text of a document's page, to copy from or to note.

\\{documents-text-mode-map}"
  :interactive nil)

(defun documents-page-text ()
  "Show the page's text beside it, to copy from or to note."
  (interactive nil documents-mode)
  (let ((origin (cons (current-buffer) documents--page)))
    (documents--request (lambda (text) (documents--show-text origin text)) 'documents-backend-text documents--page)))

(defun documents--show-text (origin text)
  "Show TEXT, that of ORIGIN, a (BUFFER . PAGE)."
  (with-current-buffer (get-buffer-create "*Document text*")
    (documents-text-mode)
    (setq documents-text--origin origin)
    (let ((inhibit-read-only t))
      (erase-buffer)
      (insert (if (string-blank-p text) "The page has no text: it is a scan." text))
      (goto-char (point-min)))
    (pop-to-buffer (current-buffer))))

(defun documents-text--region ()
  "The selected text, as one line."
  (unless (use-region-p) (user-error "Select the text first"))
  (string-join (split-string (buffer-substring-no-properties (region-beginning) (region-end))) " "))

(defun documents-text--with-areas (callback)
  "Call CALLBACK, in the document, with the page, the selected text and its areas."
  (pcase-let ((`(,buffer . ,page) documents-text--origin) (quoted (documents-text--region)))
    (with-current-buffer buffer
      (documents--request (lambda (areas) (funcall callback page quoted areas)) 'documents-backend-find page quoted))))

(defun documents-text-add-note (note)
  "Keep NOTE, which may be empty, on the selected text."
  (interactive "sNote: " documents-text-mode)
  (documents-text--with-areas
   (lambda (page quoted areas)
     (documents-keep-note page :quote quoted :areas (take 1 areas) :note (unless (string-empty-p note) note)))))

(defun documents-text-mark ()
  "Point at the selected text on its page."
  (interactive nil documents-text-mode)
  (documents-text--with-areas
   (lambda (page _quoted areas)
     (if areas (documents-mark page areas) (message "Not on the page as selected")))))

;;;; Searching

(defun documents-search (text)
  "Go to the next page with TEXT; none means the text last searched for."
  (interactive (list (read-string (format-prompt "Search" documents--sought))) documents-mode)
  (documents--search (if (string-empty-p text) (or documents--sought (user-error "Nothing to search for")) text) 1))

(defun documents-search-again ()
  "Go to the next page with the text last searched for."
  (interactive nil documents-mode)
  (documents-search ""))

(defun documents-search-back ()
  "Go to the previous page with the text last searched for."
  (interactive nil documents-mode)
  (documents--search (or documents--sought (user-error "Nothing to search for")) -1))

(defun documents--search (text step)
  "Go to the first page with TEXT from here, STEP pages at a time."
  (let ((from (if (equal text documents--sought) (+ documents--page step) documents--page))
        (seeking (list text)))
    (documents--pages)
    (setq documents--sought text documents--seeking seeking)
    (documents--seek seeking text from step)))

(defun documents--seek (seeking text page step)
  "Look for TEXT on PAGE, then STEP pages on, while SEEKING is the search."
  (if (not (<= 1 page (documents--pages)))
      (documents--seek-end (format "No more %s" text))
    (documents--ask
     (pcase-lambda (`(,state . ,value))
       (when (and state (eq seeking documents--seeking))
         (cond ((eq state 'error) (documents--seek-end (error-message-string value)))
               (value (documents--found text page value))
               (t (documents--seek seeking text (+ page step) step)))))
     'documents-backend-find page text)))

(defun documents--seek-end (why)
  "Stop the search, saying WHY."
  (setq documents--seeking nil)
  (message "%s" why)
  (force-mode-line-update))

(defun documents--found (text page areas)
  "Show TEXT found on PAGE in AREAS."
  (setq documents--seeking nil)
  (documents-mark page areas)
  (message "%s: %d on page %d" text (length areas) page))

(defun documents-cancel ()
  "Stop the search, and drop the marks."
  (interactive nil documents-mode)
  (setq documents--seeking nil documents--marks nil)
  (documents--refresh))

(defun documents-mark (page areas)
  "Point at AREAS of PAGE, and go to the first of them."
  (setq documents--marks (list (cons page areas)))
  (documents-goto-page page (nth 1 (car areas))))

;;;; The outline

(defun documents-with-outline (callback)
  "Call CALLBACK with the document's outline, here."
  (if (listp documents--outline) (funcall callback documents--outline)
    (documents--request (lambda (outline) (setq documents--outline outline) (funcall callback outline))
                        'documents-backend-outline)))

(defun documents-outline ()
  "Choose a heading of the document and go to its page."
  (interactive nil documents-mode)
  (let ((buffer (current-buffer)))
    (documents-with-outline
     (lambda (outline)
       (unless outline (user-error "It has no outline"))
       (run-at-time 0 nil #'documents--choose-heading buffer outline)))))

(defun documents--headings (outline)
  "OUTLINE's headings with pages, each (TEXT . PAGE)."
  (cl-loop for entry in outline
           for page = (plist-get entry :page)
           when page
           collect (cons (format "%s%s  %d" (make-string (* 2 (1- (plist-get entry :level))) ?\s)
                                 (plist-get entry :title) page)
                         page)))

(defun documents--choose-heading (buffer outline)
  "Read one of OUTLINE's headings and go to its page in BUFFER."
  (let* ((headings (documents--headings outline))
         (chosen (completing-read "Heading: "
                                  (lambda (string predicate action)
                                    (if (eq action 'metadata) '(metadata (display-sort-function . identity))
                                      (complete-with-action action headings string predicate)))
                                  nil t)))
    (with-current-buffer buffer (documents-goto-page (cdr (assoc chosen headings))))))

;;;; Imenu, registers and bookmarks

(defun documents-imenu-index (outline)
  "OUTLINE's headings with pages as an imenu index, nested by level."
  (car (documents--imenu-level outline 1)))

(defun documents--imenu-level (outline level)
  "The entries OUTLINE starts with at LEVEL or deeper, and the rest of it."
  (let (entries)
    (while (and outline (>= (plist-get (car outline) :level) level))
      (pcase-let* ((heading (pop outline))
                   (`(,children . ,rest) (documents--imenu-level outline (1+ (plist-get heading :level))))
                   (title (plist-get heading :title)) (page (plist-get heading :page)))
        (setq outline rest)
        (cond (children (push (cons title (if page (cons (cons title page) children) children)) entries))
              (page (push (cons title page) entries)))))
    (cons (nreverse entries) outline)))

(defun documents--imenu ()
  "The document's outline as an imenu index; its pages when it has none."
  (let ((outline (and (listp documents--outline) documents--outline)))
    (unless (listp documents--outline)
      (documents-with-outline #'ignore)
      (user-error "The outline is still being read; try again"))
    (or (documents-imenu-index outline)
        (cl-loop for page from 1 to (documents--pages) collect (cons (format "Page %d" page) page)))))

(defun documents--imenu-goto (_name page &rest _)
  "Go to PAGE, imenu's position."
  (documents-goto-page page))

(cl-defstruct (documents-register (:constructor documents--make-register))
  "A place in a document a register holds."
  file page height)

(defun documents--top ()
  "How far down the page the window's top is, in points."
  (let ((picture (documents--picture)))
    (if picture
        (* (window-vscroll nil t) (/ (plist-get picture :height) (float (plist-get picture :shown-height))))
      0)))

(defun documents-point-to-register (register)
  "Keep the place shown in REGISTER, for \\[jump-to-register]."
  (interactive (list (register-read-with-preview "Place to register: ")) documents-mode)
  (set-register register (documents--make-register :file buffer-file-name :page documents--page
                                                   :height (cons 'top (documents--top)))))

(declare-function register-read-with-preview "register" (prompt &optional pred))

(defun documents-visit-place (file page height)
  "Show FILE at PAGE, HEIGHT points down it."
  (switch-to-buffer (find-file-noselect file))
  (if (derived-mode-p 'documents-mode)
      (if documents--facts (documents-goto-page page height)
        (setq documents--page page documents--chosen t documents--place height))
    (user-error "%s is not viewed as a document" file)))

(with-eval-after-load 'register
  (cl-defmethod register-val-jump-to ((value documents-register) _arg)
    (documents-visit-place (documents-register-file value) (documents-register-page value)
                           (documents-register-height value)))
  (cl-defmethod register-val-describe ((value documents-register) _verbose)
    (princ (format "%s, page %d" (file-name-nondirectory (documents-register-file value))
                   (documents-register-page value)))))

(defun documents-bookmark-record ()
  "A bookmark of the place shown."
  `(,(format "%s, p. %d" (documents--title) documents--page)
    (filename . ,buffer-file-name) (page . ,documents--page) (height . (top . ,(documents--top)))
    (handler . documents-bookmark-jump)))

;;;###autoload
(defun documents-bookmark-jump (bookmark)
  "Show the place BOOKMARK holds."
  (documents-visit-place (bookmark-get-filename bookmark) (or (bookmark-prop-get bookmark 'page) 1)
                         (bookmark-prop-get bookmark 'height)))

(declare-function bookmark-get-filename "bookmark" (bookmark-name-or-record))
(declare-function bookmark-prop-get "bookmark" (bookmark-name-or-record prop))

;;;; Notes

(defun documents-add-note (note)
  "Keep NOTE on the page; `documents-page-text' keeps one on a passage."
  (interactive "sNote: " documents-mode)
  (documents-keep-note documents--page :note note))

(defun documents-keep-note (page &rest note)
  "Keep NOTE on PAGE, `documents-store-add-note''s keywords: its id."
  (unless (and documents--identity documents--facts) (user-error "The document is still opening"))
  (documents--leave)
  (prog1 (apply #'documents-store-add-note documents--identity page note)
    (setq documents--notes (documents-store-notes documents--identity))
    (documents--refresh)))

(defun documents-goto-note ()
  "Choose one of the document's notes and go to its page."
  (interactive nil documents-mode)
  (let* ((notes (cl-loop for note in documents--notes
                         collect (cons (format "%d  %s  %s" (plist-get note :page) (or (plist-get note :note) "")
                                               (truncate-string-to-width
                                                (string-replace "\n" " " (or (plist-get note :quote) "")) 60 nil nil t))
                                       (plist-get note :page))))
         (chosen (completing-read "Note: " (or notes (user-error "It has no notes")) nil t)))
    (documents-goto-page (cdr (assoc chosen notes)))))

;;;; Citing and links

(defun documents-citation (&optional page)
  "A link to PAGE, the one shown if nil: (LINK . DESCRIPTION)."
  (let ((page (or page documents--page)))
    (cons (format "docview:%s::%d" (abbreviate-file-name buffer-file-name) page)
          (format "%s, p. %d" (documents--title) page))))

(declare-function org-link-store-props "ol" (&rest plist))
(declare-function org-link-set-parameters "ol" (type &rest parameters))
(declare-function org-open-file "org" (path &optional in-emacs line search))
(declare-function org-store-link "ol" (arg &optional interactive?))
(declare-function org-docview-open "ol-docview" (link _))
(declare-function org-docview-store-link "ol-docview" (&optional interactive?))

;;;###autoload
(defun documents-store-link (&optional interactive)
  "Store an Org link to the page shown; in doc-view, GNU's, for INTERACTIVE."
  (cond ((derived-mode-p 'documents-mode)
         (pcase-let ((`(,link . ,description) (documents-citation)))
           (org-link-store-props :type "docview" :link link :description description)))
        ((derived-mode-p 'doc-view-mode) (org-docview-store-link interactive))))

;;;###autoload
(defun documents-open-link (path &optional argument)
  "Open PATH: FILE, FILE::PAGE or FILE::PAGE++HEIGHT.
A file no document backend reads goes to `org-docview-open', with ARGUMENT."
  (string-match "\\`\\(.*?\\)\\(?:::\\([0-9]+\\)\\(?:\\+\\+.*\\)?\\)?\\'" path)
  (let ((file (match-string 1 path)) (page (match-string 2 path)))
    (if (not (documents-viewable-p file))
        (progn (require 'ol-docview) (org-docview-open path argument))
      (org-open-file file 1)
      (when (and page (derived-mode-p 'documents-mode)) (documents-jump (string-to-number page))))))

(defun documents-jump (page)
  "Go to PAGE, once the document is open if it is not yet."
  (if documents--facts (documents-goto-page page)
    (setq documents--page page documents--chosen t)))

;;;###autoload
(with-eval-after-load 'ol
  (org-link-set-parameters "pdfview" :follow #'documents-open-link))

;;;###autoload
(with-eval-after-load 'ol-docview
  (org-link-set-parameters "docview" :follow #'documents-open-link :store #'documents-store-link))

;;;; The mode

(defvar-keymap documents-mode-map
  :doc "Keys of `documents-mode'."
  :parent special-mode-map
  "n" #'documents-next-page "<next>" #'documents-scroll-down-page
  "p" #'documents-previous-page "<prior>" #'documents-scroll-up-page
  "SPC" #'documents-scroll-down-page "S-SPC" #'documents-scroll-up-page
  "DEL" #'documents-scroll-up-page "C-v" #'documents-scroll-down-page "M-v" #'documents-scroll-up-page
  "C-n" #'documents-scroll-line "C-p" #'documents-scroll-line-back
  "<down>" #'documents-scroll-line "<up>" #'documents-scroll-line-back
  "<right>" #'documents-next-page "<left>" #'documents-previous-page
  "M-<" #'documents-first-page "M->" #'documents-last-page
  "M-g g" #'documents-goto-page "M-g M-g" #'documents-goto-page "M-g l" #'documents-goto-label
  "l" #'documents-back "r" #'documents-forward
  "+" #'documents-enlarge "=" #'documents-enlarge "-" #'documents-shrink
  "W" #'documents-fit-width "P" #'documents-fit-page "i" #'documents-toggle-invert
  "o" #'documents-outline "t" #'documents-add-note "T" #'documents-goto-note
  "C-s" #'documents-search "s" #'documents-search-again "C-r" #'documents-search-back
  "v" #'documents-page-text "f" #'documents-follow-link "C-g" #'documents-quit-or-cancel
  "C-c C-l" #'org-store-link "m" #'documents-point-to-register "'" #'jump-to-register
  "<remap> <point-to-register>" #'documents-point-to-register
  "<remap> <save-buffer>" #'documents-save-copy "<remap> <write-file>" #'documents-save-copy)

(defun documents-quit-or-cancel ()
  "Drop the search and marks, or quit as usual when there are none."
  (interactive nil documents-mode)
  (if (or documents--seeking documents--marks) (documents-cancel) (keyboard-quit)))

(defun documents-save-copy (file)
  "Copy this document into FILE; the document itself is never written."
  (interactive "FCopy document to: " documents-mode)
  (copy-file buffer-file-name file 1))

(defun documents--refuse-save ()
  "Refuse to write this buffer over its document, whatever mode it is in."
  (user-error "A document is viewed, not saved"))

(defun documents--forget ()
  "Record this document's place, and drop its pictures."
  (documents--leave)
  (mapc #'documents--drop-picture documents--pictures)
  (setq documents--pictures nil documents--reading nil))

(defun documents--revert (&rest _)
  "Show this document as its file is now."
  (set-visited-file-modtime)
  (setq documents--facts nil documents--outline 'unknown documents--labels nil documents--chosen t)
  (documents--start))

(defun documents--guard ()
  "Keep this buffer from being written over its document, or read into."
  (setq buffer-read-only t)
  (auto-save-mode -1)
  (setq-local revert-buffer-function #'documents--revert)
  (add-hook 'write-file-functions #'documents--refuse-save nil t)
  (add-hook 'write-contents-functions #'documents--refuse-save nil t))

(defun documents--renamed ()
  "Go on viewing the document under the name it has now."
  (documents--guard)
  (set-buffer-modified-p nil))

(define-derived-mode documents-mode special-mode "Document"
  "View a document a page at a time.

\\{documents-mode-map}"
  :interactive nil
  (buffer-disable-undo)
  (documents--guard)
  (setq-local documents--zoom documents-fit
              documents--inverted documents-invert
              desktop-save-buffer #'documents--desktop-data
              imenu-create-index-function #'documents--imenu
              imenu-default-goto-function #'documents--imenu-goto
              bookmark-make-record-function #'documents-bookmark-record
              header-line-format '((:eval (documents--header)))
              cursor-type nil
              truncate-lines t
              auto-hscroll-mode nil
              make-cursor-line-fully-visible nil)
  (when (fboundp 'display-line-numbers-mode) (display-line-numbers-mode -1))
  (add-hook 'kill-buffer-hook #'documents--forget nil t)
  (add-hook 'change-major-mode-hook #'documents--forget nil t)
  (add-hook 'after-set-visited-file-name-hook #'documents--renamed nil t)
  (add-hook 'window-configuration-change-hook #'documents--resized nil t)
  (add-hook 'window-buffer-change-functions #'documents--resized nil t)
  (add-hook 'window-size-change-functions #'documents--resized nil t)
  (let ((inhibit-read-only t))
    (documents--draw-text "Opening…" 'documents-page))
  (when buffer-file-name (documents--refresh)))

(put 'documents-mode 'mode-class 'special)

(defvar desktop-save-buffer)
(defvar imenu-create-index-function)
(defvar imenu-default-goto-function)
(defvar bookmark-make-record-function)

(defun documents--desktop-data (_directory)
  "What a saved session keeps of this buffer."
  (list :page documents--page))

;;;###autoload
(defun documents-restore (file _name data)
  "The buffer of FILE, a document a saved session had at DATA's page."
  (let ((buffer (find-file-noselect file t)))
    (with-current-buffer buffer
      (when-let* (((derived-mode-p 'documents-mode)) (page (plist-get data :page)))
        (documents-jump page)))
    buffer))

;;;###autoload
(with-eval-after-load 'desktop
  (add-to-list 'desktop-buffer-mode-handlers '(documents-mode . documents-restore)))
(defvar desktop-buffer-mode-handlers)

(defun documents-viewable-p (file)
  "Whether FILE is a local document a backend reads."
  (and (documents-backend-for file) (not (file-remote-p file))
       (file-regular-p file) (file-readable-p file)))

;;;###autoload
(defun documents-visit (file)
  "A new buffer that views the document FILE, or nil if no backend reads it."
  (let ((file (expand-file-name file)))
    (when (documents-viewable-p file)
      (with-current-buffer (create-file-buffer file)
        (setq buffer-file-name file
              buffer-file-truename (abbreviate-file-name (file-truename file))
              default-directory (file-name-directory file))
        (set-visited-file-modtime)
        (documents-mode)
        (run-hooks 'find-file-hook)
        (current-buffer)))))

;;;###autoload
(autoload 'documents-mode "documents" "View a document a page at a time.")
;;;###autoload
(add-hook 'find-file-viewer-functions #'documents-visit)
;; What runs `normal-mode' on a document's buffer keeps its mode.
;;;###autoload
(add-to-list 'auto-mode-alist '("\\.[pP][dD][fF]\\'" . documents-mode))

(provide 'documents)
;;; documents.el ends here
