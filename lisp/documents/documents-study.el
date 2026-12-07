;;; documents-study.el --- A topic's pages across its sources  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; An Org heading can list where its topic is read, in a property
;; (`documents-study-sources-property'):
;;
;;   :STUDY_SOURCES: [[id:...][Lecture 6]] PDF pp. 4, 7, 13-19; [[file:atlas.pdf][Atlas]] p. 412
;;
;; `documents-open-study-sources' opens one of them at its first page, and
;; while `documents-study-mode' is on its pages are a set the view steps
;; through (`documents-page-set-next').  A source is a document link (file:,
;; docview:, pdfview:) or an id: link to a heading that links to one.
;; In Org, opening a link of the property (a click, or `org-open-at-point')
;; opens that source at its pages.

;;; Code:

(require 'cl-lib)
(require 'documents)

(declare-function org-entry-get "org" (epom property &optional inherit literal-nil))
(declare-function org-id-find "org-id" (id &optional markerp))
(declare-function org-end-of-subtree "org" (&optional invisible-ok to-heading element))

(defcustom documents-study-sources-property "STUDY_SOURCES"
  "The Org property that lists a topic's sources and their pages."
  :type 'string :group 'documents)

(defconst documents-study--most-pages 1000 "The most pages one source of a topic lists.")

(defvar-local documents-study--pages nil "The topic's pages in this document, in order.")
(defvar-local documents-study--title nil "The topic's source, as its link describes it.")

;;;; Pure parts

(defun documents-study-pages (text)
  "The pages TEXT lists, as \"pp. 4, 7, 13-19\": in order, ranges expanded.
A range is joined by a hyphen or a dash; anything else is skipped."
  (let ((pages nil) (start 0))
    (while (and (string-match "\\([0-9]+\\)\\(?:[ \t]*[-‐‑‒–—][ \t]*\\([0-9]+\\)\\)?" text start)
                (< (length pages) documents-study--most-pages))
      (let ((first (string-to-number (match-string 1 text)))
            (last (string-to-number (or (match-string 2 text) (match-string 1 text)))))
        (setq start (match-end 0))
        (when (<= first last (+ first documents-study--most-pages))
          (setq pages (nconc pages (number-sequence first last))))))
    (take documents-study--most-pages (delete-dups (cl-remove-if-not #'cl-plusp pages)))))

(defun documents-study-sources (value)
  "The sources a study sources property VALUE names: each (LINK DESCRIPTION PAGES).
Sources are separated by semicolons, each an Org link and its pages."
  (cl-loop for part in (split-string value ";" t "[ \t\n]+")
           when (string-match "\\[\\[\\([^]]+\\)\\]\\(?:\\[\\([^]]*\\)\\]\\)?\\]" part)
           collect (list (match-string 1 part)
                         (or (match-string 2 part) (match-string 1 part))
                         (documents-study-pages (substring part (match-end 0))))))

(defun documents-study-step (pages page count)
  "The page COUNT steps from PAGE through the set PAGES, or nil past its end.
Forward is the next page of the set after PAGE, back the one before it."
  (let ((sorted (sort (copy-sequence pages) #'<)))
    (if (> count 0)
        (nth (1- count) (cl-remove-if-not (lambda (p) (> p page)) sorted))
      (nth (1- (- count)) (reverse (cl-remove-if-not (lambda (p) (< p page)) sorted))))))

;;;; Sources

(defun documents-study--linked-document (end)
  "The first document a link before END leads to, from point, or nil."
  (cl-loop while (re-search-forward "\\[\\[\\(?:file:\\|docview:\\|pdfview:\\)?\\([^]]+\\)\\]" end t)
           for file = (expand-file-name (car (documents-link-target (match-string 1))))
           when (documents-viewable-p file) return file))

(defun documents-study--id-file (id)
  "The document the Org heading with ID links to first, or nil."
  (require 'org-id)
  (pcase (org-id-find id)
    (`(,file . ,position)
     (with-current-buffer (find-file-noselect file)
       (save-excursion
         (save-restriction
           (widen)
           (goto-char position)
           (let ((default-directory (file-name-directory file)))
             (documents-study--linked-document (save-excursion (org-end-of-subtree t t))))))))))

(defun documents-study-link-file (link)
  "The document file the Org link target LINK leads to, or nil."
  (cond ((string-match "\\`id:\\(.+\\)\\'" link) (documents-study--id-file (match-string 1 link)))
        ((string-match "\\`\\(?:file\\|docview\\|pdfview\\):\\(.+\\)\\'" link)
         (expand-file-name (car (documents-link-target (match-string 1 link)))))
        ((file-name-absolute-p link) (car (documents-link-target link)))))

;;;; Commands

(defun documents-study--choose (sources &optional link)
  "The one of SOURCES whose link is LINK, else the only one, else one asked for."
  (cond ((and link (assoc link sources)))
        ((null (cdr sources)) (car sources))
        (t (let ((choices (cl-loop for source in sources
                                   collect (cons (format "%s  (%d pages)" (nth 1 source) (length (nth 2 source)))
                                                 source))))
             (cdr (assoc (completing-read "Source: " choices nil t) choices))))))

;;;###autoload
(defun documents-open-study-sources (&optional link)
  "Open the pages the Org heading at point lists as its topic's sources.
Its `documents-study-sources-property' property names them: the source
whose link is LINK opens, else the only one, else the one asked for.  The
document opens at the first page, and `documents-study-mode' steps
through the rest."
  (interactive)
  (require 'org)
  (let* ((value (or (org-entry-get nil documents-study-sources-property)
                    (user-error "This heading has no %s property" documents-study-sources-property)))
         (source (documents-study--choose (or (documents-study-sources value)
                                              (user-error "No source links in %s" value))
                                          link))
         (file (or (documents-study-link-file (car source))
                   (user-error "No document found for %s" (nth 1 source)))))
    (documents-study-open (documents-link-file file) (nth 2 source) (nth 1 source))))

(defun documents-study--link-at-point ()
  "The target of the Org link point is on, on its line, or nil."
  (save-excursion
    (let ((here (point)) (target nil))
      (beginning-of-line)
      (while (and (not target) (re-search-forward "\\[\\[\\([^]]+\\)\\]\\(?:\\[[^]]*\\]\\)?\\]" (line-end-position) t))
        (when (<= (match-beginning 0) here (match-end 0))
          (setq target (match-string-no-properties 1))))
      target)))

;;;###autoload
(defun documents-study-open-at-point ()
  "Open study sources from their property line, for `org-open-at-point-functions'.
On the line of a heading's `documents-study-sources-property', the source
whose link is at point opens at its pages, or one asked for off a link;
anywhere else nil, leaving Org to open what is there."
  (when (save-excursion
          (beginning-of-line)
          (let ((case-fold-search t))
            (looking-at-p (format "[ \t]*:%s:" (regexp-quote documents-study-sources-property)))))
    (documents-open-study-sources (documents-study--link-at-point))
    t))

;;;###autoload (with-eval-after-load 'org (add-hook 'org-open-at-point-functions #'documents-study-open-at-point))

(defun documents-study-open (file pages &optional title)
  "Show document FILE at the first of PAGES, with `documents-study-mode' on.
TITLE names the set, by default FILE's name."
  (unless (documents-viewable-p file) (user-error "Not a document Romacs views: %s" file))
  (pop-to-buffer (find-file-noselect file))
  (unless (derived-mode-p 'documents-mode) (user-error "%s is not viewed as a document" file))
  (setq documents-study--pages pages
        documents-study--title (or title (file-name-nondirectory file)))
  (documents-study-mode (if pages 1 -1))
  (when pages
    (documents-goto-page (car pages))
    (message "%s: %d pages; %s" documents-study--title (length pages)
             (substitute-command-keys "\\<documents-study-mode-map>\\[documents-page-set-next] \
and \\[documents-page-set-previous] step through them"))))

(defun documents-page-set-next (&optional count)
  "Go to the topic's COUNT-th page after the one shown."
  (interactive "p" documents-mode)
  (let ((page (documents-study-step documents-study--pages (documents-current-page) (or count 1))))
    (if page
        (progn (documents-goto-page page) (force-mode-line-update))
      (message "No more pages of %s %s" documents-study--title (if (> (or count 1) 0) "after this" "before this")))))

(defun documents-page-set-previous (&optional count)
  "Go to the topic's COUNT-th page before the one shown."
  (interactive "p" documents-mode)
  (documents-page-set-next (- (or count 1))))

(defun documents-study--lighter ()
  "The mode line's word on the topic: where the page shown is in its set."
  (let ((place (cl-position (documents-current-page) documents-study--pages)))
    (format " Topic %s/%d" (if place (1+ place) "-") (length documents-study--pages))))

(defvar-keymap documents-study-mode-map
  :doc "Keys of `documents-study-mode': step through a topic's pages."
  "n" #'documents-page-set-next "p" #'documents-page-set-previous)

(define-minor-mode documents-study-mode
  "Step through a topic's pages of this document (`documents-open-study-sources').

\\{documents-study-mode-map}"
  :lighter (:eval (documents-study--lighter))
  (unless documents-study-mode (setq documents-study--pages nil)))

(provide 'documents-study)
;;; documents-study.el ends here
