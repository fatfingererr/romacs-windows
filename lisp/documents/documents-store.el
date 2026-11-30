;;; documents-store.el --- Where documents' notes and places are kept  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; One SQLite database holds each document's place and its notes.  A
;; document is known by what is in it (`documents-store-identity'), so one
;; moved or renamed keeps them.  The document's own file is never written.

;;; Code:

(require 'cl-lib)

(defcustom documents-database (locate-user-emacs-file "documents.sqlite")
  "The database of documents' places and notes."
  :type 'file :group 'documents)

(defconst documents-store--schema
  '("CREATE TABLE IF NOT EXISTS documents (id TEXT PRIMARY KEY, file TEXT NOT NULL, title TEXT,
       page INTEGER NOT NULL DEFAULT 1, opened REAL NOT NULL)"
    "CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, document TEXT NOT NULL REFERENCES documents(id),
       page INTEGER NOT NULL, label TEXT, quote TEXT, note TEXT, areas TEXT, author TEXT, created REAL NOT NULL)"
    "CREATE INDEX IF NOT EXISTS notes_document ON notes (document, page)")
  "The database's tables.")

(defvar documents-store--connection nil "The open database: (FILE . CONNECTION), or nil.")

(defun documents-store--database ()
  "The open database `documents-database' names."
  (unless (and (equal (car documents-store--connection) documents-database)
               (sqlitep (cdr documents-store--connection)))
    (make-directory (file-name-directory (expand-file-name documents-database)) t)
    (let ((database (sqlite-open documents-database)))
      (sqlite-pragma database "journal_mode = WAL")
      (dolist (form documents-store--schema) (sqlite-execute database form))
      (setq documents-store--connection (cons documents-database database))))
  (cdr documents-store--connection))

(defun documents-store-identity (file)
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

(defun documents-store-page (id)
  "The page document ID was last left at, or nil."
  (caar (sqlite-select (documents-store--database) "SELECT page FROM documents WHERE id = ?" (list id))))

(defun documents-store-visit (id file title page)
  "Record that document ID, TITLE in FILE, is at PAGE."
  (sqlite-execute (documents-store--database)
                  "INSERT INTO documents (id, file, title, page, opened) VALUES (?, ?, ?, ?, ?)
                   ON CONFLICT (id) DO UPDATE SET file = excluded.file, title = excluded.title,
                     page = excluded.page, opened = excluded.opened"
                  (list id file title page (float-time))))

(cl-defun documents-store-add-note (id page &key label quote note areas author)
  "Keep a note on PAGE, labelled LABEL, of document ID: its id.
QUOTE is the text it is about, over AREAS; NOTE what it says; AUTHOR who
wrote it, nil the user."
  (caar (sqlite-select (documents-store--database)
                       "INSERT INTO notes (document, page, label, quote, note, areas, author, created)
                        VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id"
                       (list id page label quote note (prin1-to-string areas) author (float-time)))))

(defun documents-store-notes (id)
  "Document ID's notes by page.
Each is (:id :page :label :quote :note :areas :author)."
  (mapcar (pcase-lambda (`(,note ,page ,label ,quote ,text ,areas ,author))
            (list :id note :page page :label label :quote quote :note text
                  :areas (and areas (read areas)) :author author))
          (sqlite-select (documents-store--database)
                         "SELECT id, page, label, quote, note, areas, author FROM notes
                          WHERE document = ? ORDER BY page, id" (list id))))

(defun documents-store-delete-note (note)
  "Delete the note with id NOTE."
  (sqlite-execute (documents-store--database) "DELETE FROM notes WHERE id = ?" (list note)))

(provide 'documents-store)
;;; documents-store.el ends here
