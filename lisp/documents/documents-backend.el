;;; documents-backend.el --- What a document format provides  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; A document format is a backend: a symbol, and methods of the generics
;; here on it.  The methods run in the engine's process
;; (documents-engine.el); their arguments and values but the document
;; handle cross to Romacs, so they are plain data.  Pages count from 1.
;; An area is (X1 Y1 X2 Y2) in the page's points from its top left.
;;
;; A format needs open, close, info, page and render.  One that has no
;; outline, text, search or selection leaves those out: they are empty.
;; To add one: define its methods in a library, and name it in
;; `documents-backends'.

;;; Code:

(require 'cl-lib)

(define-error 'documents-error "Document error")

(defvar documents-backends '(("pdf" pdf documents-poppler))
  "The formats: each (EXTENSION BACKEND LIBRARY), LIBRARY a feature.")

(defun documents-backend-for (file)
  "The (BACKEND LIBRARY) FILE's name says it needs, or nil."
  (cdr (assoc (downcase (or (file-name-extension file) "")) documents-backends)))

(cl-defgeneric documents-backend-open (backend file password)
  "Open FILE, with PASSWORD or nil, as BACKEND does: its document handle.")

(cl-defgeneric documents-backend-close (backend document)
  "Let go of DOCUMENT.")

(cl-defgeneric documents-backend-info (backend document)
  "DOCUMENT's (:pages N :title STRING-OR-NIL).")

(cl-defgeneric documents-backend-page (backend document page)
  "PAGE's (:page :width :height :label :links), sizes in points.
:links holds (X1 Y1 X2 Y2 TARGET), TARGET (:page N) or (:uri URI).")

(cl-defgeneric documents-backend-label (backend document page)
  "PAGE's label, or nil."
  (ignore backend document page))

(cl-defgeneric documents-backend-render (backend document page options file)
  "Write PAGE's picture into FILE: (:page :file :width :height), in pixels.
OPTIONS: :width in pixels, :type `ppm' or `png', :invert, and :marks,
each (RED GREEN BLUE X1 Y1 X2 Y2), an area tinted by a colour of 0 to 1.")

(cl-defgeneric documents-backend-outline (backend document)
  "DOCUMENT's headings in order, each (:level N :title STRING [:page N])."
  (ignore backend document))

(cl-defgeneric documents-backend-text (backend document page)
  "PAGE's text."
  (ignore backend document page) "")

(cl-defgeneric documents-backend-find (backend document page text)
  "The areas where TEXT is on PAGE, whatever its case."
  (ignore backend document page text))

(cl-defgeneric documents-backend-select (backend document page area)
  "The text from AREA's one corner to the other: (:text STRING :areas AREAS)."
  (ignore backend document page area)
  (list :text "" :areas nil))

(provide 'documents-backend)
;;; documents-backend.el ends here
