;;; romacs-rows-tests.el --- Tests of rows' sources  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Code:

(require 'ert)
(require 'romacs-rows)

(defun romacs-rows-tests--ids (source page)
  "The ids of PAGE's rows of SOURCE."
  (let* ((rows (append (plist-get page :rows) nil))
         (rows (nthcdr (or (plist-get page :start) 0) rows)))
    (mapcar (lambda (row) (romacs-rows-id source row)) (if (plist-get page :n) (take (plist-get page :n) rows) rows))))

(defun romacs-rows-tests--walk (source view n backward)
  "Every id of SOURCE's VIEW, N a page, from its end when BACKWARD."
  (let ((page (romacs-rows-ask source view (if backward 'last 'first) n #'ignore)) (ids nil) (more t))
    (while more
      (let ((here (romacs-rows-tests--ids source page)))
        (setq ids (if backward (append here ids) (append ids here))
              more (and here (plist-get page (if backward :less :more))))
        (when more
          (setq page (romacs-rows-ask source view
                                      (if backward `(before ,(car here) . ,(plist-get page :first))
                                        `(after ,(car (last here)) . ,(plist-get page :last)))
                                      n #'ignore)))))
    ids))

(ert-deftest romacs-rows-sequence-pages ()
  (let ((source (romacs-rows-sequence (vconcat (cl-loop for i below 10 collect (vector i (format "row %d" i)))))))
    (dolist (n '(1 3 10 20))
      (should (equal (romacs-rows-tests--walk source nil n nil) (number-sequence 0 9)))
      (should (equal (romacs-rows-tests--walk source nil n t) (number-sequence 0 9))))
    (should (equal (romacs-rows-tests--ids source (romacs-rows-ask source nil '(at 4 . 4) 3 #'ignore)) '(4 5 6)))
    (should-error (romacs-rows-ask source '(:order (("a" . asc))) 'first 3 #'ignore) :type 'romacs-rows-unsupported)))

(ert-deftest romacs-rows-empty-sources ()
  (let ((page (romacs-rows-ask (romacs-rows-sequence []) nil 'first 5 #'ignore)))
    (should (equal (list (plist-get page :n) (plist-get page :less) (plist-get page :more)) '(0 nil nil))))
  (let* ((db (sqlite-open)) (_ (sqlite-execute db "create table item (id integer primary key, a)"))
         (source (romacs-rows-sql db :from "item" :columns '("a")))
         (page (romacs-rows-ask source nil 'last 5 #'ignore)))
    (should-not (plist-get page :rows))
    (should-not (or (plist-get page :less) (plist-get page :more)))))

(defun romacs-rows-tests--table ()
  "A database of rows whose columns repeat and hold null."
  (let ((db (sqlite-open)))
    (sqlite-execute db "create table item (id integer primary key, title text, a integer, b text)")
    (sqlite-execute db "create index item_ab on item (a, b, id)")
    (dotimes (i 60)
      (sqlite-execute db "insert into item values (?, ?, ?, ?)"
                      (list i (format "title %d" i) (and (/= 0 (% i 4)) (% i 5)) (and (/= 0 (% i 3)) (format "b%d" (% i 2))))))
    db))

(ert-deftest romacs-rows-sql-pages-in-order ()
  "Pages of any size, either way, are the whole order: equal keys, null
keys and mixed directions."
  (let ((db (romacs-rows-tests--table)))
    (dolist (order '(nil (("a" . asc)) (("a" . desc)) (("a" . asc) ("b" . desc)) (("a" . desc) ("b" . asc)) (("id" . desc))))
      (let* ((source (romacs-rows-sql db :from "item" :columns '("title") :order order))
             (sql (romacs-rows--sql-by (romacs-rows--sql-order order "id") nil))
             (expected (mapcar #'car (sqlite-select db (concat "select id from item order by " sql)))))
        (dolist (n '(1 2 7 60 100))
          (should (equal (romacs-rows-tests--walk source nil n nil) expected))
          (should (equal (romacs-rows-tests--walk source nil n t) expected)))))))

(ert-deftest romacs-rows-sql-at-a-row-that-went ()
  (let* ((db (romacs-rows-tests--table))
         (source (romacs-rows-sql db :from "item" :columns '("title") :order '(("a" . asc))))
         (page (romacs-rows-ask source nil 'first 60 #'ignore))
         (row (nth 20 (plist-get page :rows))) (key (nthcdr 2 row)))
    (should (equal (car (romacs-rows-tests--ids source (romacs-rows-ask source nil `(at ,(car row) . ,key) 3 #'ignore))) (car row)))
    (sqlite-execute db "delete from item where id = ?" (list (car row)))
    (should (equal (romacs-rows-tests--ids source (romacs-rows-ask source nil `(at ,(car row) . ,key) 3 #'ignore))
                   (mapcar #'car (take 3 (nthcdr 21 (plist-get page :rows))))))
    (should (equal (romacs-rows-tests--ids source (romacs-rows-ask source nil `(at nil . ,key) 3 #'ignore))
                   (mapcar #'car (take 3 (nthcdr 21 (plist-get page :rows))))))))

(ert-deftest romacs-rows-sql-where ()
  (let* ((db (romacs-rows-tests--table))
         (source (romacs-rows-sql db :from "item" :columns '("title" "a") :order '(("a" . desc)) :where "a > ? or b = ?" :args '(1 "b1")))
         (expected (mapcar #'car (sqlite-select db "select id from item where a > 1 or b = 'b1' order by a desc, id asc"))))
    (should (equal (romacs-rows-tests--walk source nil 4 nil) expected))
    (should (equal (romacs-rows-tests--walk source nil 4 t) expected))))

(ert-deftest romacs-rows-sql-plans-are-index-ranges ()
  "No page sorts: each arm is one range of the order's index."
  (let ((db (romacs-rows-tests--table)) (plans nil))
    (cl-letf* ((select (symbol-function 'sqlite-select))
               ((symbol-function 'sqlite-select)
                (lambda (db query &optional values type)
                  (push (funcall select db (concat "explain query plan " query) values) plans)
                  (funcall select db query values type))))
      (romacs-rows-tests--walk (romacs-rows-sql db :from "item" :columns '("title") :order '(("a" . asc) ("b" . asc))) nil 7 nil)
      (romacs-rows-tests--walk (romacs-rows-sql db :from "item" :columns '("title") :order '(("a" . asc) ("b" . asc))) nil 7 t))
    (should plans)
    (should-not (string-match-p "TEMP B-TREE" (format "%S" plans)))))

(provide 'romacs-rows-tests)
;;; romacs-rows-tests.el ends here
