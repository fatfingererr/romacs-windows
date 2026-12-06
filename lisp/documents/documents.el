;;; documents.el --- View documents  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; A buffer that visits a document (a PDF) shows it in one native view: the
;; render thread lays its pages out in a column, scrolls and zooms it at the
;; display's rate and draws pages the document engine renders on its own
;; threads (crates/romacs-documents).  The document's bytes never enter the
;; buffer, and Lisp does no work per frame: keys send the view requests
;; (`romacs-document--scroll' and the others), and the view's events
;; (`romacs-document ID TYPE PLIST') tell Lisp where it is.  Questions about
;; the document (text, outline, labels, search) are
;; `romacs-document-query'.
;;
;; A page's number is its place in the file, from 1; its label is what the
;; file calls it, often the number printed on it.  Points count from a
;; page's top left.

;;; Code:

(require 'cl-lib)
(require 'documents-store)

(declare-function romacs-document--create "prims/document.rs" (path password width height))
(declare-function romacs-document--scroll "prims/document.rs" (id lines pages))
(declare-function romacs-document--goto "prims/document.rs" (id page y center))
(declare-function romacs-document--fit "prims/document.rs" (id fit))
(declare-function romacs-document--zoom "prims/document.rs" (id factor))
(declare-function romacs-document--invert "prims/document.rs" (id flag))
(declare-function romacs-document--marks "prims/document.rs" (id marks))
(declare-function romacs-document--resize "prims/document.rs" (id width height))
(declare-function romacs-document--background "prims/document.rs" (id color))
(declare-function romacs-document--unselect "prims/document.rs" (id))
(declare-function romacs-document-query "prims/document.rs" (path password query))
(declare-function romacs-surface-destroy "prims/model.rs" (id))

(define-error 'document-error "Document error")

(defgroup documents nil "Viewing documents." :group 'files :prefix "documents-")

;;;###autoload
(defcustom documents-extensions
  '("pdf" "xps" "oxps" "epub" "fb2" "mobi" "cbz")
  "The extensions of files Romacs views as documents."
  :type '(repeat string))

;;;###autoload
(defconst documents-unviewable-extensions
  '("djvu" "dvi" "odt" "ods" "odp" "odg" "odf" "docx" "xlsx" "pptx" "hwpx")
  "Document formats Romacs visits as plain files rather than in the viewer.")

(defcustom documents-fit 'width
  "How large pages are shown at first: to the window's width, whole, or a scale."
  :type '(choice (const width) (const page) (number :tag "Logical pixels per point")))

(defcustom documents-invert nil
  "Whether pages are shown with their colours inverted."
  :type 'boolean)

(defface documents-mark '((t :background "#ffd75f"))
  "A passage a search or an agent points at: its background tints the page.")
(defface documents-note '((t :background "#87d7af"))
  "A passage with a note: its background tints the page.")
(defface documents-title '((t :inherit mode-line-buffer-id)) "The document's title.")
(defface documents-page '((t :inherit shadow)) "The page's number and label.")
(defface documents-problem '((t :inherit error)) "Why a document is not shown.")

(defvar-local documents--id nil "The view's surface id, or nil.")
(defvar-local documents--password nil "The document's password, or nil.")
(defvar-local documents--pages nil "How many pages it has, once open.")
(defvar-local documents--page 1 "The page the view shows.")
(defvar-local documents--top 0 "How far down the page the window's top is, in points.")
(defvar-local documents--title nil "The document's title, once known.")
(defvar-local documents--labels 'unknown "The pages' labels, or `unknown'.")
(defvar-local documents--outline 'unknown "The document's outline, or `unknown'.")
(defvar-local documents--identity nil "The document's identity in the notes store.")
(defvar-local documents--notes nil "The document's notes.")
(defvar-local documents--marks nil "Passages pointed at: each (PAGE RECT), in points.")
(defvar-local documents--selection nil "The text selected with the pointer: (:page :text :rects).")
(defvar-local documents--problem nil "Why the document is not shown, or nil.")
(defvar-local documents--size nil "The view's size, (WIDTH . HEIGHT).")
(defvar-local documents--back nil "Pages left by a jump, latest first.")
(defvar-local documents--forward nil "Pages left by going back, latest first.")
(defvar-local documents--sought nil "The text last searched for, or nil.")
(defvar-local documents--seeking nil "The search running, or nil.")
(defvar-local documents--pending nil "Where to go once the document is open: (PAGE . TOP), or nil.")

(defvar documents--views nil "Each live view's (ID . BUFFER).")

(defvar documents-moved-functions nil
  "Called with no argument in a document's buffer after its view moves.")

;;;; Pure parts

(defun documents-viewable-p (file)
  "Whether FILE is a local document Romacs views."
  (and (member (downcase (or (file-name-extension file) "")) documents-extensions)
       (not (file-remote-p file)) (file-regular-p file) (file-readable-p file)))

(defun documents-parse-pages (text pages)
  "The (FIRST . LAST) TEXT, \"N\" or \"N-M\", names of PAGES pages."
  (unless (string-match "\\`[ \t]*\\([0-9]+\\)\\(?:[ \t]*-[ \t]*\\([0-9]+\\)\\)?[ \t]*\\'" text)
    (user-error "Pages are N or N-M, not %s" text))
  (let* ((first (max 1 (min pages (string-to-number (match-string 1 text)))))
         (last (if (match-string 2 text) (string-to-number (match-string 2 text)) first)))
    (cons first (max first (min pages last)))))

(defun documents-label-page (label labels)
  "The page whose label among LABELS is LABEL, or nil."
  (when-let* ((index (cl-position label labels :test #'equal))) (1+ index)))

(defun documents--color (face)
  "FACE's background as (R G B A), A the alpha a tint is drawn with."
  (append (or (color-name-to-rgb (or (face-background face nil t) "yellow")) '(1.0 1.0 0.0)) '(0.4)))

(defun documents--background ()
  "The background pages are shown on: the default face's, as (R G B)."
  (or (color-name-to-rgb (or (face-background 'default nil t) "gray50")) '(0.5 0.5 0.5)))

;;;; Asking the engine

(defun documents-query (query)
  "QUERY of this buffer's document, as `romacs-document-query' takes it."
  (romacs-document-query buffer-file-name documents--password query))

(defun documents-find-buffer (file)
  "Return a live `documents-mode' buffer visiting local FILE, or nil.
Prefer a buffer that holds a password when more than one matches."
  (let ((expanded (expand-file-name file))
        match)
    (dolist (buffer (buffer-list) match)
      (with-current-buffer buffer
        (when (and (derived-mode-p 'documents-mode)
                   buffer-file-name
                   (not (file-remote-p buffer-file-name))
                   (or (equal expanded (expand-file-name buffer-file-name))
                       (and (file-exists-p expanded)
                            (file-exists-p buffer-file-name)
                            (file-equal-p expanded buffer-file-name))))
          (when (or (null match) documents--password)
            (setq match buffer)))))))

(defun documents-query-file (file query)
  "QUERY of local document FILE, as `romacs-document-query' takes it.
Reuse the password of a live `documents-mode' buffer visiting FILE when
one is open."
  (let* ((buffer (documents-find-buffer file))
         (password (and buffer (buffer-local-value 'documents--password buffer))))
    (romacs-document-query file password query)))

(defun documents-labels ()
  "The pages' labels, read once."
  (when (eq documents--labels 'unknown)
    (setq documents--labels (documents-query '(labels))))
  documents--labels)

(defun documents-outline ()
  "The document's headings, read once: each (:level :title :page)."
  (when (eq documents--outline 'unknown)
    (setq documents--outline (documents-query '(outline))))
  documents--outline)

(defun documents-label (page)
  "PAGE's label, or nil."
  (nth (1- page) (documents-labels)))

;;;; The view

(defun documents--window ()
  "The window this buffer is shown in, or nil."
  (if (eq (window-buffer) (current-buffer)) (selected-window) (get-buffer-window nil t)))

(defun documents--window-size (window)
  "WINDOW's text area, (WIDTH . HEIGHT) in pixels.
The width leaves a column for the line's end, which would truncate it."
  (cons (max 32 (- (window-body-width window t) (frame-char-width (window-frame window))))
        (max 32 (window-body-height window t))))

(defun documents--draw ()
  "Show the view in the buffer, or why there is none."
  (let ((inhibit-read-only t))
    (with-silent-modifications
      (erase-buffer)
      (if (and documents--id (not documents--problem))
          (insert (propertize " " 'display `(surface :id ,documents--id :width ,(car documents--size)
                                                     :height ,(cdr documents--size))))
        (insert (propertize (or documents--problem "Opening...") 'face
                            (if documents--problem 'documents-problem 'documents-page))))
      (goto-char (point-min)))))

(defun documents--open ()
  "Show this buffer's document in a new view, the size of its window."
  (documents--close)
  (if (display-graphic-p)
      (documents--show)
    (setq documents--problem "Documents are shown on a graphical display; the agent tools still read them")
    (documents--draw)))

(defun documents--show ()
  "Make this buffer's view, the size of its window."
  (let ((size (documents--window-size (or (documents--window) (selected-window)))))
    (setq documents--size size
          documents--problem nil
          documents--id (romacs-document--create buffer-file-name documents--password (car size) (cdr size)))
    (push (cons documents--id (current-buffer)) documents--views)
    (romacs-document--background documents--id (documents--background))
    (romacs-document--fit documents--id documents-fit)
    (when documents-invert (romacs-document--invert documents--id t))
    (documents--draw)))

(defun documents--close ()
  "Let go of this buffer's view."
  (when documents--id
    (setq documents--views (assq-delete-all documents--id documents--views))
    (romacs-surface-destroy documents--id)
    (setq documents--id nil)))

(defun documents--resized (&rest _)
  "Fit each shown document's view to its window."
  (dolist (window (window-list nil 'no-minibuffer))
    (with-current-buffer (window-buffer window)
      (when (and (derived-mode-p 'documents-mode) documents--id)
        (let ((size (documents--window-size window)))
          (unless (equal size documents--size)
            (setq documents--size size)
            (romacs-document--resize documents--id (car size) (cdr size))
            (documents--draw)))))))

;;;; Events

(defun documents--event (event)
  "Run EVENT, (romacs-document ID TYPE PLIST), in its view's buffer."
  (interactive "e")
  (pcase-let* ((`(,_ ,id ,type ,plist) event)
               (buffer (cdr (assq id documents--views))))
    (when (buffer-live-p buffer)
      (with-current-buffer buffer
        (pcase type
          ('ready (documents--ready (plist-get plist :pages)))
          ('failed (documents--failed plist))
          ('moved (documents--moved plist))
          ('link (documents--follow plist))
          ('selected (setq documents--selection plist)
                     (message "%s" (substitute-command-keys "Selected: \\<documents-mode-map>\\[documents-copy] copies it"))))))))

(define-key special-event-map [romacs-document] #'documents--event)

(defun documents--ready (pages)
  "The document is open, with PAGES pages: go where it was left."
  (setq documents--pages pages documents--problem nil)
  (documents--identify)
  (pcase (or documents--pending (and documents--identity (cons (documents-store-page documents--identity) 0)))
    (`(,(and page (pred integerp)) . ,top)
     (romacs-document--goto documents--id page (and (numberp top) (> top 0) top) nil)))
  (setq documents--pending nil)
  (documents--paint-marks)
  (force-mode-line-update))

(defun documents--failed (plist)
  "The document could not be opened: say why PLIST does."
  (setq documents--problem
        (if (plist-get plist :password)
            (substitute-command-keys "It needs a password: \\<documents-mode-map>\\[documents-password]")
          (plist-get plist :error)))
  (documents--draw))

(defun documents--moved (plist)
  "The view moved where PLIST says."
  (setq documents--page (plist-get plist :page) documents--top (plist-get plist :top))
  (documents--leave-soon)
  (run-hooks 'documents-moved-functions)
  (force-mode-line-update))

(defun documents--follow (plist)
  "Follow the link PLIST names."
  (cond ((plist-get plist :uri) (browse-url (plist-get plist :uri)))
        ((plist-get plist :page) (documents-goto-page (plist-get plist :page) (plist-get plist :y)))))

;;;; Places and notes

(defvar documents--place-timer nil "The timer that records places, or nil.")

(defun documents--identify ()
  "Know the document by its identity, and read its notes."
  (unless documents--identity
    (setq documents--identity (documents-store-identity buffer-file-name)
          documents--notes (documents-store-notes documents--identity))))

(defun documents--leave ()
  "Record the page this document is at."
  (when (and documents--identity documents--pages buffer-file-name)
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

(add-hook 'kill-emacs-hook #'documents--leave-all)

(defun documents--paint-marks ()
  "Tint the marks and the passages with notes."
  (when documents--id
    (romacs-document--marks
     documents--id
     (append (cl-loop with color = (documents--color 'documents-note)
                      for note in documents--notes
                      append (cl-loop for rect in (plist-get note :areas)
                                      collect (list (plist-get note :page) rect color)))
             (cl-loop with color = (documents--color 'documents-mark)
                      for (page rect) in documents--marks collect (list page rect color))))))

(defun documents-mark (hits)
  "Point at HITS, each (PAGE RECT), going to the first."
  (setq documents--marks hits)
  (documents--paint-marks)
  (when hits
    (documents-goto-page (caar hits) (nth 1 (cadar hits)) t)))

(defun documents-keep-note (page &rest note)
  "Keep NOTE on PAGE, `documents-store-add-note''s keywords: its id."
  (documents--identify)
  (prog1 (apply #'documents-store-add-note documents--identity page :label (documents-label page) note)
    (setq documents--notes (documents-store-notes documents--identity))
    (documents--paint-marks)))

;;;; Going about

(defun documents--live ()
  "This buffer's view, which must be open."
  (or (and documents--pages documents--id) (user-error "The document is still opening")))

(defun documents-goto-page (page &optional y center)
  "Go to PAGE, its number in the file, Y points down it; `documents-back' returns.
CENTER shows Y a third of the way down the window rather than at its top."
  (interactive (list (read-number "Page: " documents--page)) documents-mode)
  (if (not documents--pages)
      (setq documents--pending (cons page (or y 0)))
    (unless (= page documents--page)
      (push documents--page documents--back)
      (setq documents--forward nil))
    (romacs-document--goto (documents--live) (max 1 (min page documents--pages)) y center)))

(defun documents-goto-label (label)
  "Go to the page the document labels LABEL."
  (interactive (list (completing-read "Page label: " (delq nil (copy-sequence (documents-labels)))))
               documents-mode)
  (documents-goto-page (or (documents-label-page label (documents-labels))
                           (user-error "No page is labelled %s" label))))

(defun documents-next-page (&optional count)
  "Go COUNT pages on."
  (interactive "p" documents-mode)
  (romacs-document--goto (documents--live) (max 1 (min documents--pages (+ documents--page (or count 1)))) nil nil))

(defun documents-previous-page (&optional count)
  "Go COUNT pages back."
  (interactive "p" documents-mode)
  (documents-next-page (- (or count 1))))

(defun documents-first-page () "Go to the first page." (interactive nil documents-mode) (documents-goto-page 1))

(defun documents-last-page ()
  "Go to the last page."
  (interactive nil documents-mode)
  (documents-goto-page (or documents--pages 1)))

(defun documents-back ()
  "Go to the page the last jump left."
  (interactive nil documents-mode)
  (let ((page (or (pop documents--back) (user-error "No jump to go back from"))))
    (push documents--page documents--forward)
    (romacs-document--goto (documents--live) page nil nil)))

(defun documents-forward ()
  "Go to the page `documents-back' left."
  (interactive nil documents-mode)
  (let ((page (or (pop documents--forward) (user-error "No jump to go forward to"))))
    (push documents--page documents--back)
    (romacs-document--goto (documents--live) page nil nil)))

(defun documents-scroll-down-page (&optional count)
  "Scroll COUNT windowfuls on."
  (interactive "p" documents-mode)
  (romacs-document--scroll (documents--live) 0 (or count 1)))

(defun documents-scroll-up-page (&optional count)
  "Scroll COUNT windowfuls back."
  (interactive "p" documents-mode)
  (romacs-document--scroll (documents--live) 0 (- (or count 1))))

(defun documents-scroll-line (&optional count)
  "Scroll COUNT lines on."
  (interactive "p" documents-mode)
  (romacs-document--scroll (documents--live) (or count 1) 0))

(defun documents-scroll-line-back (&optional count)
  "Scroll COUNT lines back."
  (interactive "p" documents-mode)
  (romacs-document--scroll (documents--live) (- (or count 1)) 0))

;;;; Size and colours

(defun documents-fit-width () "Fit pages to the window's width." (interactive nil documents-mode)
  (romacs-document--fit (documents--live) 'width))

(defun documents-fit-page () "Fit whole pages in the window." (interactive nil documents-mode)
  (romacs-document--fit (documents--live) 'page))

(defun documents-enlarge (&optional factor)
  "Show pages larger by FACTOR, 1.25 if nil."
  (interactive nil documents-mode)
  (romacs-document--zoom (documents--live) (or factor 1.25)))

(defun documents-shrink () "Show pages smaller." (interactive nil documents-mode) (documents-enlarge 0.8))

(defvar-local documents--inverted nil "Whether pages are shown inverted.")

(defun documents-toggle-invert ()
  "Show pages with their colours inverted, or not."
  (interactive nil documents-mode)
  (romacs-document--invert (documents--live) (setq documents--inverted (not documents--inverted))))

;;;; Searching

(defconst documents--search-step 64 "Pages a search reads between two looks at the keyboard.")

(defun documents-search (text)
  "Go to the next page with TEXT; empty searches again for the last."
  (interactive (list (read-string (format-prompt "Search" documents--sought))) documents-mode)
  (documents--search (if (string-empty-p text) (or documents--sought (user-error "Nothing to search for")) text) 1))

(defun documents-search-again ()
  "Go to the next page with the text last searched for."
  (interactive nil documents-mode)
  (documents--search (or documents--sought (user-error "Nothing to search for")) 1))

(defun documents-search-back ()
  "Go to the previous page with the text last searched for."
  (interactive nil documents-mode)
  (documents--search (or documents--sought (user-error "Nothing to search for")) -1))

(defun documents--search (text step)
  "Find TEXT from the page after the current one, STEP 1 or -1 pages at a time."
  (documents--live)
  (let ((again (equal text documents--sought)) (seeking (list text)))
    (setq documents--sought text documents--seeking seeking)
    (documents--seek (current-buffer) seeking text (+ documents--page (if again step 0)) step)))

(defun documents--seek (buffer seeking text page step)
  "Look for TEXT from PAGE in BUFFER while SEEKING is its search; then on."
  (when (buffer-live-p buffer)
    (with-current-buffer buffer
      (when (eq seeking documents--seeking)
        (let* ((first (if (> step 0) page (max 1 (- page documents--search-step -1))))
               (last (if (> step 0) (min documents--pages (+ page documents--search-step -1)) page))
               (hits (and (<= 1 first last documents--pages) (documents-query (list 'search first last text))))
               (hits (if (> step 0) hits (let ((on (car (last hits)))) (and on (cl-remove-if-not (lambda (h) (= (car h) (car on))) hits))))))
          (cond (hits (setq documents--seeking nil)
                      (documents-mark (cl-remove-if-not (lambda (h) (= (car h) (caar hits))) hits))
                      (message "%s: page %d" text (caar hits)))
                ((not (<= 1 first last documents--pages))
                 (setq documents--seeking nil)
                 (message "No more %s" text))
                (t (force-mode-line-update)
                   (run-with-timer 0 nil #'documents--seek buffer seeking text
                                   (if (> step 0) (1+ last) (1- first)) step))))))))

(defun documents-cancel ()
  "Stop the search, and drop the marks and the selection."
  (interactive nil documents-mode)
  (setq documents--seeking nil documents--marks nil documents--selection nil)
  (when documents--id (romacs-document--unselect documents--id))
  (documents--paint-marks))

(defun documents-quit-or-cancel ()
  "Drop the search, marks and selection, or quit as usual when there are none."
  (interactive nil documents-mode)
  (if (or documents--seeking documents--marks documents--selection) (documents-cancel) (keyboard-quit)))

;;;; Text, links and notes

(defun documents-copy ()
  "Copy the text selected with the pointer, else the page's text."
  (interactive nil documents-mode)
  (kill-new (or (plist-get documents--selection :text) (documents-query (list 'text documents--page))))
  (message (if documents--selection "Copied the selection" "Copied the page's text")))

(defun documents-page-text ()
  "Show the page's text in a buffer of its own, to read or copy from."
  (interactive nil documents-mode)
  (let ((text (documents-query (list 'text documents--page))) (page documents--page) (origin (current-buffer)))
    (with-current-buffer (get-buffer-create "*Document text*")
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert (if (string-blank-p text) "The page has no text: it is a scan." text)))
      (special-mode)
      (setq header-line-format (format " %s, page %d" (buffer-name origin) page))
      (goto-char (point-min))
      (pop-to-buffer (current-buffer)))))

(defun documents-follow-link ()
  "Choose a link of the page and follow it."
  (interactive nil documents-mode)
  (let* ((links (cl-loop for (_rect . target) in (documents-query (list 'links documents--page))
                         collect (cons (or (plist-get target :uri) (format "Page %d" (plist-get target :page))) target)))
         (chosen (completing-read "Link: " (or links (user-error "The page has no links")) nil t)))
    (documents--follow (cdr (assoc chosen links)))))

(defun documents-add-note (note)
  "Keep NOTE on the text selected with the pointer, or on the page."
  (interactive "sNote: " documents-mode)
  (let ((selection documents--selection))
    (documents-keep-note (or (plist-get selection :page) documents--page)
                         :quote (plist-get selection :text) :areas (plist-get selection :rects)
                         :note (unless (string-empty-p note) note))
    (documents-cancel)))

(defun documents-goto-note ()
  "Choose one of the document's notes and go to it."
  (interactive nil documents-mode)
  (let* ((notes (cl-loop for note in documents--notes
                         collect (cons (format "%d  %s  %s" (plist-get note :page) (or (plist-get note :note) "")
                                               (truncate-string-to-width
                                                (string-replace "\n" " " (or (plist-get note :quote) "")) 60 nil nil t))
                                       note)))
         (note (cdr (assoc (completing-read "Note: " (or notes (user-error "It has no notes")) nil t) notes))))
    (documents-goto-page (plist-get note :page) (nth 1 (car (plist-get note :areas))) t)))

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
  (or (documents-imenu-index (documents-outline))
      (cl-loop for page from 1 to (or documents--pages 0)
               collect (cons (format "Page %d" page) page))))

(defun documents--imenu-goto (_name page &rest _)
  "Go to PAGE, imenu's position."
  (documents-goto-page page))

(cl-defstruct (documents-register (:constructor documents--make-register))
  "A place in a document a register holds."
  file page top)

(declare-function register-read-with-preview "register" (prompt &optional pred))

(defun documents-point-to-register (register)
  "Keep the place shown in REGISTER, for \\[jump-to-register]."
  (interactive (list (register-read-with-preview "Place to register: ")) documents-mode)
  (set-register register (documents--make-register :file buffer-file-name :page documents--page :top documents--top)))

(defun documents-visit-place (file page top)
  "Show FILE with PAGE's point TOP at the window's top."
  (switch-to-buffer (find-file-noselect file))
  (unless (derived-mode-p 'documents-mode) (user-error "%s is not viewed as a document" file))
  (if documents--pages
      (romacs-document--goto documents--id page (and top (> top 0) top) nil)
    (setq documents--pending (cons page (or top 0)))))

(with-eval-after-load 'register
  (cl-defmethod register-val-jump-to ((value documents-register) _arg)
    (documents-visit-place (documents-register-file value) (documents-register-page value)
                           (documents-register-top value)))
  (cl-defmethod register-val-describe ((value documents-register) _verbose)
    (princ (format "%s, page %d" (file-name-nondirectory (documents-register-file value))
                   (documents-register-page value)))))

(defun documents-bookmark-record ()
  "A bookmark of the place shown."
  `(,(format "%s, p. %d" (documents--title) documents--page)
    (filename . ,buffer-file-name) (page . ,documents--page) (top . ,documents--top)
    (handler . documents-bookmark-jump)))

(declare-function bookmark-get-filename "bookmark" (bookmark-name-or-record))
(declare-function bookmark-prop-get "bookmark" (bookmark-name-or-record prop))

;;;###autoload
(defun documents-bookmark-jump (bookmark)
  "Show the place BOOKMARK holds."
  (documents-visit-place (bookmark-get-filename bookmark) (or (bookmark-prop-get bookmark 'page) 1)
                         (bookmark-prop-get bookmark 'top)))

;;;; Citing and Org links

(defun documents--title ()
  "The document's title, or its file's name."
  (unless documents--title
    (setq documents--title (or (ignore-errors (plist-get (documents-query '(info)) :title)) "")))
  (if (string-blank-p documents--title) (file-name-base (or buffer-file-name (buffer-name))) documents--title))

(defun documents-current-page ()
  "Return the 1-based physical page shown in this document buffer."
  (or (car-safe documents--pending) documents--page 1))

(defun documents-citation (&optional page)
  "A link to PAGE, the one shown if nil: (LINK . DESCRIPTION)."
  (let ((page (or page (documents-current-page))))
    (cons (format "docview:%s::%d" (abbreviate-file-name buffer-file-name) page)
          (format "%s, p. %d" (documents--title) page))))

(declare-function org-link-store-props "ol" (&rest plist))
(declare-function org-link-set-parameters "ol" (type &rest parameters))
(declare-function org-open-file "org" (path &optional in-emacs line search))
(declare-function org-store-link "ol" (arg &optional interactive?))

;;;###autoload
(defun documents-store-link (&optional _interactive)
  "Store an Org link to the page shown."
  (when (derived-mode-p 'documents-mode)
    (pcase-let ((`(,link . ,description) (documents-citation)))
      (org-link-store-props :type "docview" :link link :description description))))

;;;###autoload
(defun documents-open-link (path &optional _argument)
  "Open PATH: FILE, FILE::PAGE or FILE::PAGE++HEIGHT."
  (string-match "\\`\\(.*?\\)\\(?:::\\([0-9]+\\)\\(?:\\+\\+.*\\)?\\)?\\'" path)
  (let ((file (match-string 1 path)) (page (match-string 2 path)))
    (unless (file-exists-p file) (user-error "No such file: %s" file))
    (org-open-file file 1)
    (when (and page (derived-mode-p 'documents-mode)) (documents-goto-page (string-to-number page)))))

;;;###autoload
(with-eval-after-load 'ol
  (org-link-set-parameters "pdfview" :follow #'documents-open-link))


;;;; Saved sessions

(defvar desktop-save-buffer)
(defvar desktop-buffer-mode-handlers)
(defvar imenu-create-index-function)
(defvar imenu-default-goto-function)
(defvar bookmark-make-record-function)

(defun documents--desktop-data (_directory)
  "What a saved session keeps of this buffer."
  (list :page documents--page :top documents--top))

;;;###autoload
(defun documents-restore (file _name data)
  "The buffer of FILE, a document a saved session had at DATA's place."
  (let ((buffer (find-file-noselect file t)))
    (with-current-buffer buffer
      (when (derived-mode-p 'documents-mode)
        (setq documents--pending (cons (or (plist-get data :page) 1) (or (plist-get data :top) 0)))))
    buffer))

;;;###autoload
(with-eval-after-load 'desktop
  (add-to-list 'desktop-buffer-mode-handlers '(documents-mode . documents-restore)))

;;;; The mode

(defun documents--header ()
  "The header line: the page, the document and what goes on."
  (let ((label (and documents--pages (not (eq documents--labels 'unknown)) (documents-label documents--page))))
    (concat " "
            (propertize (concat (format "%d" documents--page)
                                (when documents--pages (format " of %d" documents--pages))
                                (when (and label (not (equal label (number-to-string documents--page))))
                                  (format " (label %s)" label)))
                        'face 'documents-page)
            "  " (propertize (if documents--pages (documents--title) (file-name-nondirectory buffer-file-name))
                             'face 'documents-title)
            (when documents--seeking (propertize "  searching..." 'face 'documents-page)))))

(defvar-keymap documents-mode-map
  :doc "Keys of `documents-mode'."
  :parent special-mode-map
  "n" #'documents-next-page "p" #'documents-previous-page
  "<next>" #'documents-scroll-down-page "<prior>" #'documents-scroll-up-page
  "SPC" #'documents-scroll-down-page "S-SPC" #'documents-scroll-up-page "DEL" #'documents-scroll-up-page
  "C-v" #'documents-scroll-down-page "M-v" #'documents-scroll-up-page
  "C-n" #'documents-scroll-line "C-p" #'documents-scroll-line-back
  "<down>" #'documents-scroll-line "<up>" #'documents-scroll-line-back
  "<right>" #'documents-next-page "<left>" #'documents-previous-page
  "M-<" #'documents-first-page "M->" #'documents-last-page
  "M-g g" #'documents-goto-page "M-g M-g" #'documents-goto-page "M-g l" #'documents-goto-label
  "l" #'documents-back "r" #'documents-forward
  "+" #'documents-enlarge "=" #'documents-enlarge "-" #'documents-shrink
  "W" #'documents-fit-width "P" #'documents-fit-page "i" #'documents-toggle-invert
  "o" #'imenu "t" #'documents-add-note "T" #'documents-goto-note
  "C-s" #'documents-search "s" #'documents-search-again "C-r" #'documents-search-back
  "M-w" #'documents-copy "w" #'documents-copy "v" #'documents-page-text "f" #'documents-follow-link
  "m" #'documents-point-to-register "'" #'jump-to-register
  "<remap> <point-to-register>" #'documents-point-to-register
  "C-g" #'documents-quit-or-cancel "C-c C-l" #'org-store-link
  "<remap> <save-buffer>" #'documents-save-copy "<remap> <write-file>" #'documents-save-copy
  "<down-mouse-1>" #'ignore "<mouse-1>" #'ignore "<drag-mouse-1>" #'ignore "<double-mouse-1>" #'ignore)

(defun documents-password (password)
  "Open this document with PASSWORD."
  (interactive (list (read-passwd "Password: ")) documents-mode)
  (setq documents--password password)
  (documents--open))

(defun documents-save-copy (file)
  "Copy this document into FILE; the document itself is never written."
  (interactive "FCopy document to: " documents-mode)
  (copy-file buffer-file-name file 1))

(defun documents--refuse-save ()
  "Refuse to write this buffer over its document, whatever mode it is in."
  (user-error "A document is viewed, not saved"))

(defun documents--forget ()
  "Record this document's place, and let go of its view."
  (documents--leave)
  (documents--close))

(defun documents--revert (&rest _)
  "Show this document as its file is now."
  (set-visited-file-modtime)
  (setq documents--pages nil documents--outline 'unknown documents--labels 'unknown documents--title nil
        documents--identity nil documents--notes nil documents--selection nil documents--marks nil documents--seeking nil
        documents--pending (cons documents--page documents--top))
  (documents--open))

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
  (set-buffer-modified-p nil)
  (documents--open))

(define-derived-mode documents-mode special-mode "Document"
  "View a document.

\\{documents-mode-map}"
  :interactive nil
  (buffer-disable-undo)
  (documents--guard)
  (setq-local desktop-save-buffer #'documents--desktop-data
              imenu-create-index-function #'documents--imenu
              imenu-default-goto-function #'documents--imenu-goto
              bookmark-make-record-function #'documents-bookmark-record
              header-line-format '((:eval (documents--header)))
              cursor-type nil
              truncate-lines t
              auto-hscroll-mode nil
              left-fringe-width 0 right-fringe-width 0
              make-cursor-line-fully-visible nil)
  (when (fboundp 'display-line-numbers-mode) (display-line-numbers-mode -1))
  (add-hook 'kill-buffer-hook #'documents--forget nil t)
  (add-hook 'change-major-mode-hook #'documents--forget nil t)
  (add-hook 'after-set-visited-file-name-hook #'documents--renamed nil t)
  (add-hook 'window-size-change-functions #'documents--resized nil t)
  (add-hook 'window-buffer-change-functions #'documents--resized nil t)
  (when buffer-file-name (documents--open)))

(put 'documents-mode 'mode-class 'special)

;;;###autoload
(defun documents-visit (file)
  "A new buffer that views the document FILE, or nil if Romacs does not view it."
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
(defun documents-unviewable-mode ()
  "Visit a document Romacs does not view as the plain file it is, saying so."
  (fundamental-mode)
  (message "Romacs does not view %s files; this is the file as it is"
           (upcase (or (file-name-extension (or buffer-file-name "")) "such"))))

;;;###autoload
(autoload 'documents-mode "documents" "View a document.")
;;;###autoload
(defalias 'doc-view-mode #'documents-mode)
;;;###autoload
(add-hook 'find-file-viewer-functions #'documents-visit)
;; What runs `normal-mode' on a document's buffer keeps its mode.  The
;; matching ignores case (`auto-mode-case-fold').
;;;###autoload
(add-to-list 'auto-mode-alist (cons (concat "\\." (regexp-opt documents-extensions) "\\'") 'documents-mode))
;;;###autoload
(add-to-list 'auto-mode-alist (cons (concat "\\." (regexp-opt documents-unviewable-extensions) "\\'")
                                    'documents-unviewable-mode))

(provide 'documents)
;;; documents.el ends here
