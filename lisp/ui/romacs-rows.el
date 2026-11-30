;;; romacs-rows.el --- Where a list's rows come from  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; A source of rows: what a list (romacs-list-rows.el) shows, asked for a
;; page at a time.  Make one with `romacs-rows-source', or with
;; `romacs-rows-sequence' over a Lisp vector and `romacs-rows-sql' over an
;; SQLite query.
;;
;; A source's ASK is called with VIEW, ANCHOR, N and LAND:
;;
;;   VIEW    what is shown, a plist: :filter (any value the source takes)
;;           and :order ((COLUMN . DIRECTION)...), DIRECTION `asc' or `desc'
;;   ANCHOR  `first' or `last'; (after ID . KEY), (before ID . KEY) or
;;           (at ID . KEY), next to or from a row of a page before, KEY its
;;           place in the order as the page gave it (ID nil: from KEY on)
;;   N       how many rows at most
;;   LAND    called with the page when it comes later
;;
;; It returns a page now, or a ticket (any value but a page, which
;; `romacs-rows-cancel' gives back to the source's :cancel) and calls LAND
;; with the page later.  A page is a plist:
;;
;;   :rows   a sequence of rows, each a vector or a list, its element at the
;;           source's :id naming it
;;   :start, :n   which of :rows, by default all
;;   :first, :last   KEYs of its first and last row
;;   :less, :more   whether rows come before or after it.  A page of no row
;;           with :more t (:less t when asked `before' a row or for the
;;           `last') says none came yet: the source lands another, or calls
;;           `romacs-rows-changed'; nothing polls
;;   :stamp  what the source's rows are read at, `equal' while they don't
;;           change: a page stamped otherwise is not added to one read before
;;
;; A row that has gone anchors by its KEY: `at' it are the rows after it.

;;; Code:

(require 'cl-lib)

(cl-defstruct (romacs-rows-source (:constructor romacs-rows--make) (:copier nil))
  "A source of rows (romacs-rows.el)."
  ask (id 0) key cancel listeners)

(define-error 'romacs-rows-unsupported "This source of rows can't show that")

(defun romacs-rows-source (ask &rest props)
  "A source whose pages ASK gives (romacs-rows.el).
PROPS: :id, the index in a row of what names it (0), :key, a function of a
row, the KEY of the first one shown and how many rows after it, to the row's
KEY when it was read, and :cancel, called with a ticket no longer wanted."
  (apply #'romacs-rows--make :ask ask props))

(defun romacs-rows-ask (source view anchor n land)
  "Ask SOURCE for N rows of VIEW at ANCHOR: their page, or a ticket, LAND
called with the page later."
  (funcall (romacs-rows-source-ask source) view anchor n land))

(defun romacs-rows-page-p (page)
  "Whether PAGE is a page, else a ticket."
  (and (keywordp (car-safe page)) (plist-member page :rows) t))

(defun romacs-rows-cancel (source ticket)
  "Give SOURCE back TICKET, whose page is no longer wanted."
  (when-let* ((cancel (romacs-rows-source-cancel source))) (funcall cancel ticket)))

(defun romacs-rows-id (source row)
  "What names ROW of SOURCE."
  (elt row (romacs-rows-source-id source)))

(defun romacs-rows-listen (source who listener)
  "Call LISTENER, WHO's, with the ids when SOURCE's rows change."
  (setf (alist-get who (romacs-rows-source-listeners source)) listener))

(defun romacs-rows-unlisten (source who)
  "Call WHO's listener no more."
  (setf (alist-get who (romacs-rows-source-listeners source) nil t) nil))

(defun romacs-rows-changed (source &optional ids)
  "Tell the lists showing SOURCE its rows changed: those named IDS, or any.
Whoever changes a vector's rows says so."
  (pcase-dolist (`(,_ . ,listener) (romacs-rows-source-listeners source)) (funcall listener ids)))

;;; A Lisp sequence

(defun romacs-rows--span (from to size)
  "FROM..TO of SIZE rows as a page's bounds: (START . N)."
  (let* ((start (max 0 (min from size))) (end (max start (min to size)))) (cons start (- end start))))

(defun romacs-rows-sequence (rows &rest props)
  "A source over the vector ROWS, in its order.
PROPS are `romacs-rows-source''s.  A row's KEY is its index."
  (let* ((source (apply #'romacs-rows-source nil props))
         (size (length rows))
         (find (lambda (id) (cl-position id rows :test #'equal :key (lambda (row) (romacs-rows-id source row))))))
    ;; Of filtered rows it is only near: an id there is finds its own.
    (setf (romacs-rows-source-key source) (lambda (_row first n) (+ first n)))
    (setf (romacs-rows-source-ask source)
          (lambda (view anchor n _land)
            (when (or (plist-get view :filter) (plist-get view :order)) (signal 'romacs-rows-unsupported (list view)))
            (pcase-let* ((`(,start . ,n)
                          (pcase anchor
                            ('first (romacs-rows--span 0 n size))
                            ('last (romacs-rows--span (- size n) size size))
                            (`(after ,_ . ,key) (romacs-rows--span (1+ key) (+ 1 key n) size))
                            (`(before ,_ . ,key) (romacs-rows--span (- key n) key size))
                            (`(at ,id . ,key)
                             (let ((at (if (or (null id) (and (< -1 key size) (equal id (romacs-rows-id source (aref rows key))))) key
                                         (or (funcall find id) key))))
                               (romacs-rows--span at (+ at n) size)))))
                         (end (+ start n)))
              (list :rows rows :start start :n n :first start :last (1- end) :less (> start 0) :more (< end size)))))
    source))

;;; An SQLite query

(defun romacs-rows--sql-order (order id)
  "ORDER, ((COLUMN . DIRECTION)...), ending in the column ID."
  (if (assoc id order) order (append order (list (cons id 'asc)))))

(defun romacs-rows--sql-up-p (direction backward)
  "Whether DIRECTION goes up, read BACKWARD or not."
  (eq (eq direction 'desc) backward))

(defun romacs-rows--sql-by (order backward)
  "ORDER as SQL, read BACKWARD or not."
  (mapconcat (lambda (o) (concat (car o) (if (romacs-rows--sql-up-p (cdr o) backward) " asc" " desc"))) order ", "))

(defun romacs-rows--sql-arms (order key backward at)
  "The stretches of rows past KEY in ORDER, nearest first, and before them
KEY's own row when AT: each (CONDITIONS . VALUES).  One after another they
are in ORDER, and each is one range of an index on it.  Null sorts first."
  (let ((conditions nil) (values nil) (arms nil))
    (cl-loop for (column . direction) in order for value in key
             for up = (romacs-rows--sql-up-p direction backward)
             do (cl-flet ((arm (condition &rest bound) (push (cons (append conditions (list condition)) (append values bound)) arms)))
                  (cond ((and value up) (arm (concat column " > ?") value))
                        ;; Pushed first: farther than the smaller values.
                        (value (arm (concat column " is null")) (arm (concat column " < ?") value))
                        (up (arm (concat column " is not null")))))
                (setq conditions (append conditions (list (concat column (if value " = ?" " is null"))))
                      values (append values (and value (list value)))))
    (if at (cons (cons conditions values) arms) arms)))

(defun romacs-rows--sql-select (db columns from where args order backward limit arms)
  "Up to LIMIT rows of the ARMS of FROM in ORDER, or of all of it."
  (let ((rows nil))
    (dolist (arm (or arms '(nil)))
      (when (> limit 0)
        (let* ((conditions (append (and where (list where)) (car arm)))
               (found (sqlite-select db (concat "select " columns " from " from
                                                (and conditions (concat " where " (mapconcat (lambda (c) (concat "(" c ")")) conditions " and ")))
                                                " order by " (romacs-rows--sql-by order backward) " limit " (number-to-string limit))
                                     (append args (cdr arm)))))
          (setq limit (- limit (length found)) rows (nconc rows found)))))
    rows))

(defun romacs-rows--sql-stamp (db)
  "What changes when DB or one attached to it does: by this connection, or
by another."
  (cons (caar (sqlite-select db "select total_changes()"))
        (mapcar (pcase-lambda (`(,name))
                  (cons name (caar (sqlite-select db (format "pragma \"%s\".data_version" (string-replace "\"" "\"\"" name))))))
                (sqlite-select db "select name from pragma_database_list"))))

(defun romacs-rows--sql-at-once (db read)
  "The page READ returns, :stamp'ed, read again while DB changes meanwhile:
one that kept changing has a stamp of its own."
  (let* ((stamp (romacs-rows--sql-stamp db)) (page (funcall read)) (now (romacs-rows--sql-stamp db)) (reads 1))
    (while (and (not (equal stamp now)) (< reads 3))
      (setq stamp now page (funcall read) now (romacs-rows--sql-stamp db) reads (1+ reads)))
    (append page (list :stamp (if (equal stamp now) now (list 'changing stamp now))))))

(defun romacs-rows--sql-key (db from id where args order row-id)
  "The KEY in ORDER of the row of FROM whose ID is ROW-ID now, or nil."
  (car (sqlite-select db (concat "select " (mapconcat #'car order ", ") " from " from " where " id " = ?"
                                 (and where (concat " and (" where ")")))
                      ;; WHERE's values come after the id's.
                      (cons row-id args))))

(cl-defun romacs-rows-sql (db &key from columns (id "id") order where args)
  "A source over the rows of FROM in the SQLite database DB: each a list of
ID and COLUMNS, column names, then of ORDER's.  ORDER is ((COLUMN .
DIRECTION)...), WHERE SQL the rows meet and ARGS its `?' values, bound
before any other (number none).  An index on ORDER and ID keeps a page's
cost its own.  Writes to DB, by any connection, are noticed.  What DB
itself is made to do besides is not: whoever rolls back what the rows were
read in, defines FROM anew, or attaches or detaches what it reads, says so
\(`romacs-rows-changed')."
  (let* ((key-of (lambda (row) (nthcdr (1+ (length columns)) row)))
         (source (romacs-rows-source nil :key (lambda (row &rest _) (funcall key-of row)))))
    (setf (romacs-rows-source-ask source)
          (lambda (view anchor n _land)
            (when (plist-get view :filter) (signal 'romacs-rows-unsupported (list view)))
            (let* ((order (romacs-rows--sql-order (or (plist-get view :order) order) id))
                   (select (string-join (append (list id) columns (mapcar #'car order)) ", "))
                   (backward (or (eq anchor 'last) (eq (car-safe anchor) 'before))))
              (romacs-rows--sql-at-once
               db
               (lambda ()
                 (let* ((key (and (consp anchor)
                                  (or (and (eq (car anchor) 'at) (cadr anchor)
                                           (romacs-rows--sql-key db from id where args order (cadr anchor)))
                                      (cddr anchor))))
                        (arms (and (consp anchor) (romacs-rows--sql-arms order key backward (eq (car anchor) 'at))))
                        ;; One more than asked says whether there is more.
                        (found (romacs-rows--sql-select db select from where args order backward (1+ n) arms))
                        (more (nthcdr n found))
                        (found (take n found))
                        (rows (if backward (nreverse found) found)))
                   (list :rows rows :first (funcall key-of (car rows)) :last (funcall key-of (car (last rows)))
                         :less (if backward (and more t) (consp anchor))
                         :more (if backward (consp anchor) (and more t)))))))))
    source))

(provide 'romacs-rows)
;;; romacs-rows.el ends here
