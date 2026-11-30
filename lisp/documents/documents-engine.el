;;; documents-engine.el --- The process documents are read in  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; Backends (documents-backend.el) run in one owner process
;; (lisp/vm/owner.el), so a book that hangs or crashes its library costs
;; that process and no more: the next request starts another.  Requests run
;; in order, one at a time; each opens its file if it is not open yet.

;;; Code:

(require 'cl-lib)
(require 'documents-backend)

(defgroup documents nil "Viewing documents." :group 'files :prefix "documents-")

(defcustom documents-engine-timeout 30
  "Seconds a request may take before its engine process is ended."
  :type 'number :group 'documents)

(defcustom documents-engine-open-files 8
  "How many files the engine process keeps open."
  :type 'natnum :group 'documents)

;;;; The engine's side

(defvar documents-engine--documents nil
  "The open documents, latest used first: each (KEY BACKEND HANDLE).
KEY is the file, its modification time and size, and the password.")

(defun documents-engine--key (file password)
  "What identifies FILE as it is now, opened with PASSWORD."
  (let ((attributes (or (file-attributes file) (signal 'documents-error (list "No such file" file)))))
    (list file (file-attribute-modification-time attributes) (file-attribute-size attributes) password)))

(defun documents-engine--keep (entry documents)
  "DOCUMENTS with ENTRY first; those past the limit are closed."
  (let ((kept (cons entry (remq entry documents))))
    (pcase-dolist (`(,_ ,backend ,handle) (nthcdr documents-engine-open-files kept))
      (documents-backend-close backend handle))
    (take documents-engine-open-files kept)))

(defun documents-engine--document (file password)
  "FILE's (BACKEND HANDLE), opened with PASSWORD if it is not open."
  (pcase-let* ((`(,backend ,library) (or (documents-backend-for file)
                                         (signal 'documents-error (list "No backend reads" file))))
               (key (documents-engine--key file password)))
    (require library)
    (let ((entry (or (assoc key documents-engine--documents)
                     (list key backend (documents-backend-open backend file password)))))
      (setq documents-engine--documents (documents-engine--keep entry documents-engine--documents))
      (cdr entry))))

(defun documents-engine--serve (file password operation arguments)
  "Run OPERATION, a `documents-backend-' generic, on FILE with ARGUMENTS."
  (pcase-let ((`(,backend ,handle) (documents-engine--document file password)))
    (apply operation backend handle arguments)))

(defun documents-engine-width (fit page body scale)
  "The logical pixels PAGE, (WIDTH . HEIGHT) in points, is wide as FIT says.
FIT is `width', `page' or a zoom, 1.0 for 96 pixels an inch.  BODY is the
window's (WIDTH . HEIGHT), and SCALE the device's pixels a logical one."
  (let* ((per-height (/ (car page) (float (cdr page))))
         (width (pcase fit
                  ('width (car body))
                  ('page (min (car body) (* per-height (cdr body))))
                  (_ (* fit (/ 96 72.0) (car page))))))
    (/ (* 4 (max 4 (floor (* width scale) 4))) (float scale))))

(cl-defun documents-engine-show (backend document page file &key fit body scale marks invert)
  "PAGE of BACKEND's DOCUMENT, and its picture in FILE, as it is shown."
  (let* ((facts (documents-backend-page backend document page))
         (width (documents-engine-width fit (cons (plist-get facts :width) (plist-get facts :height)) body scale))
         (picture (documents-backend-render backend document page
                                            (list :width (round (* width scale)) :type 'ppm :marks marks :invert invert)
                                            file)))
    (append facts (list :file file
                        :shown-width (/ (plist-get picture :width) (float scale))
                        :shown-height (/ (plist-get picture :height) (float scale))))))

(defun documents-engine-texts (backend document first last)
  "The texts of BACKEND's DOCUMENT's pages FIRST to LAST: each (PAGE LABEL TEXT)."
  (cl-loop for page from first to last
           collect (list page (documents-backend-label backend document page)
                         (documents-backend-text backend document page))))

(defun documents-engine-labels (backend document)
  "The labels of BACKEND's DOCUMENT's pages, in order."
  (cl-loop for page from 1 to (plist-get (documents-backend-info backend document) :pages)
           collect (documents-backend-label backend document page)))

(defun documents-engine-identity (_backend _document file)
  "What FILE is wherever it lies: a digest of its size and its two ends."
  (let* ((size (file-attribute-size (file-attributes file)))
         (end 65536))
    (with-temp-buffer
      (set-buffer-multibyte nil)
      (insert (number-to-string size) "\n")
      (insert-file-contents-literally file nil 0 (min end size))
      (goto-char (point-max))
      (when (> size end)
        (insert-file-contents-literally file nil (max end (- size end)) size))
      (secure-hash 'sha256 (current-buffer)))))

;;;; Romacs's side

(defvar documents-engine--owner nil "The engine's process, an owner, or nil.")
(defvar documents-engine--waiting nil
  "Requests not sent yet, oldest first.
Each is (SOURCE CALLBACK OPERATION . ARGUMENTS).")
(defvar documents-engine--running nil "The request the engine is on, or nil.")

(declare-function owner--spawn "owner" (&optional require))
(declare-function owner-state "owner" (owner))
(declare-function owner-call "owner" (owner function &rest args))
(declare-function owner-kill "owner" (owner))
(declare-function isolate-on-done "isolate" (future callback))
(declare-function isolate-await "isolate" (future &optional timeout))

(defun documents-engine--process ()
  "The engine's process, started if there is none."
  (unless (and documents-engine--owner
               (memq (owner-state documents-engine--owner) '(starting live wedged)))
    (setq documents-engine--owner (owner--spawn '(documents-engine))))
  documents-engine--owner)

(defun documents-engine-stop ()
  "End the engine's process; the next request starts another."
  (interactive)
  (when documents-engine--owner
    (owner-kill documents-engine--owner)
    (setq documents-engine--owner nil)))

(defun documents-engine--settled (future)
  "FUTURE's outcome: (ok . VALUE) or (error . CONDITION)."
  (condition-case err (cons 'ok (isolate-await future))
    (error (cons 'error err))))

(defun documents-engine-request (source callback operation &rest arguments)
  "Run OPERATION on SOURCE with ARGUMENTS in the engine.
SOURCE is (FILE . PASSWORD).  CALLBACK gets (ok . VALUE) or
\(error . CONDITION).  OPERATION is a `documents-backend-' generic, or a
function that takes a backend and its document likewise.  The engine gets
one request at a time, so `documents-engine-timeout' counts its own work."
  (setq documents-engine--waiting
        (append documents-engine--waiting (list (cl-list* source callback operation arguments))))
  (documents-engine--next))

(defun documents-engine--next ()
  "Send the next request, if the engine is on none."
  (unless documents-engine--running
    (when-let* ((request (pop documents-engine--waiting)))
      (setq documents-engine--running request)
      (condition-case err (documents-engine--send request)
        (error (documents-engine--done request (cons 'error err)))))))

(defun documents-engine--send (request)
  "Send REQUEST to the engine, whose process is ended if it takes too long."
  (pcase-let* ((`((,file . ,password) ,_ ,operation . ,arguments) request)
               (future (owner-call (documents-engine--process) 'documents-engine--serve
                                   file password operation arguments))
               (watch (run-at-time documents-engine-timeout nil #'documents-engine-stop)))
    (isolate-on-done future (lambda (done)
                              (cancel-timer watch)
                              (documents-engine--done request (documents-engine--settled done))))))

(defun documents-engine--done (request outcome)
  "Give REQUEST's callback its OUTCOME, and go on."
  (setq documents-engine--running nil)
  (unwind-protect (funcall (nth 1 request) outcome)
    (documents-engine--next)))

(provide 'documents-engine)
;;; documents-engine.el ends here
