;;; vc-reflog-tests.el --- A reflog's entries, and work brought back from them  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; The parser reads real `git log --walk-reflogs' output; the commands run
;; real git in a scratch repository (vc-ops-tests.el's).

(require 'ert)
(require 'cl-lib)
(require 'vc-git)
(require 'vc-reflog)

(let ((load-path (cons (file-name-directory (or load-file-name buffer-file-name)) load-path)))
  (cl-letf (((symbol-function 'ert-set-test) #'ignore))
    (require 'vc-ops-tests)))

(ert-deftest vc-reflog-parse-reads-each-entry ()
  "Each line is an entry: its place, the time from its selector, what
made it and the rest of its subject."
  (let ((entries (vc-git-reflog-parse
                  (concat "2a787ab70ee1eaeea961313cfd8633cc3024d633\0HEAD@{1796500822}\0checkout: moving from e1b663a to 2a787ab\n"
                          "bea1e519730dce0cfdab7d93f54cfa82724cac8c\0HEAD@{1796500800}\0commit (amend): c5: twice\n"
                          "38436f946717addcec2676fe8ec2c42fb504bd3e\0HEAD@{1796500700}\0initial pull\n"))))
    (should (equal (mapcar (lambda (e) (plist-get e :index)) entries) '(0 1 2)))
    (should (equal (plist-get (nth 0 entries) :action) "checkout"))
    (should (equal (plist-get (nth 0 entries) :message) "moving from e1b663a to 2a787ab"))
    (should (= (plist-get (nth 0 entries) :time) 1796500822))
    (should (equal (plist-get (nth 1 entries) :action) "commit (amend)"))
    (should (equal (plist-get (nth 1 entries) :message) "c5: twice"))
    (should (equal (plist-get (nth 2 entries) :action) ""))
    (should (equal (plist-get (nth 2 entries) :id) "38436f946717addcec2676fe8ec2c42fb504bd3e"))))

(ert-deftest vc-reflog-row-shortens-the-ids-it-names ()
  "A message's full ids show short; other words stay."
  (let ((row (vc-reflog-row (list :index 0 :id "2a787ab70ee1eaeea961313cfd8633cc3024d633" :time 100 :action "checkout"
                                  :message "moving from e1b663a6ea41d77252cdb3526bfd28123aa4d546 to main")
                            160 3)))
    (should (= (aref row 0) 3))
    (should (equal (aref row 1) "2a787ab"))
    (should (equal (aref row 3) "moving from e1b663a to main"))
    (should (equal (aref row 4) "1m"))))

(defun vc-reflog-tests--settle (buffer)
  "Wait until BUFFER's reflog is read and its rows are text."
  (let ((deadline (+ (float-time) 20)))
    (with-current-buffer buffer
      (while (and (< (float-time) deadline)
                  (or vc-reflog--stop romacs-list-rows--ticket romacs-list-rows--due (romacs-list-rows--wants)))
        (accept-process-output nil 0.02)
        (romacs-list-rows-grow)))))

(defmacro vc-reflog-tests--with-lost-commit (&rest body)
  "BODY in HEAD's reflog of a scratch repository whose last commit, `lost',
a hard reset dropped; point on the entry of that commit."
  (declare (indent 0))
  `(vc-ops-tests--with-repo
     (vc-ops-tests--commit root "b.txt" "two\n" "two")
     (let ((lost (vc-ops-tests--head root)))
       (vc-ops-tests--git root "reset" "-q" "--hard" "HEAD~1")
       (let ((reflog (vc-reflog)))
         (set-window-buffer (selected-window) reflog)
         (vc-reflog-tests--settle reflog)
         (with-current-buffer reflog
           (goto-char (point-min))
           (should (search-forward "two" nil t))
           (beginning-of-line)
           (should (equal (vc-reflog--commit-at-point) lost))
           ,@body)))))

(ert-deftest vc-reflog-lists-head-s-entries ()
  "HEAD's reflog lists the reset first, then the commit it dropped."
  (vc-reflog-tests--with-lost-commit
    (should (equal vc-reflog--ref "HEAD"))
    (should (equal (plist-get (aref (aref vc-reflog--rows 0) 5) :action) "reset"))
    (should (equal (plist-get (aref (aref vc-reflog--rows 1) 5) :id) lost))
    (let ((hints (substring-no-properties (romacs-key-hints vc-reflog--hints))))
      (should (string-match-p "b branch from here" hints))
      (should (string-match-p "X reset here" hints)))))

(ert-deftest vc-reflog-shows-an-entry-s-change ()
  "An entry shows as its commit's change from its parent."
  (vc-reflog-tests--with-lost-commit
    (let ((shown nil))
      (cl-letf (((symbol-function 'vc-change-show)
                 (lambda (root base target &optional title) (setq shown (list root base target title)))))
        (vc-reflog-show-commit)
        (let ((deadline (+ (float-time) 10)))
          (while (and (null shown) (< (float-time) deadline)) (accept-process-output nil 0.05))))
      (should (equal (nth 2 shown) lost))
      (should (equal (nth 1 shown) (vc-ops-tests--head root))))))

(ert-deftest vc-reflog-copies-an-entry-s-id ()
  "The entry's commit id goes to the kill ring."
  (vc-reflog-tests--with-lost-commit
    (vc-reflog-copy-id)
    (should (equal (current-kill 0) lost))))

(ert-deftest vc-reflog-branches-from-an-entry ()
  "The branch popup's new branch starts at the entry at point: the lost
commit comes back."
  (vc-reflog-tests--with-lost-commit
    (should-not (vc-ops-tests--do t #'vc-ops-branch-create "rescued" (vc-ops-revision-at-point)))
    (should (equal (vc-ops-tests--head root "rescued") lost))))

(ert-deftest vc-reflog-resets-to-an-entry ()
  "The reset popup moves HEAD to the entry at point; the reflog reads
itself anew after."
  (vc-reflog-tests--with-lost-commit
    (should-not (vc-ops-tests--do t #'vc-ops-reset-mixed (vc-ops-revision-at-point)))
    (should (equal (vc-ops-tests--head root) lost))
    (vc-reflog-tests--settle (current-buffer))
    (should (= (length vc-reflog--rows) 4))
    ;; Rows are known from the oldest: point stays on the entry it was on.
    (should (equal (vc-reflog--commit-at-point) lost))
    (should (equal (plist-get (vc-reflog--entry) :action) "commit"))))

(ert-deftest vc-reflog-lists-a-branch-s-entries ()
  "A branch's reflog lists where it pointed, read from a prompt."
  (vc-ops-tests--with-repo
    (vc-ops-tests--commit root "b.txt" "two\n" "two")
    (let ((reflog (cl-letf (((symbol-function 'completing-read)
                             (lambda (_prompt _collection &optional _predicate _require-match _initial _hist default _inherit)
                               (or default "main"))))
                    (call-interactively #'vc-reflog-branch))))
      (vc-reflog-tests--settle reflog)
      (with-current-buffer reflog
        (should (equal vc-reflog--ref "main"))
        (should (= (length vc-reflog--rows) 2))
        (should (equal (plist-get (aref (aref vc-reflog--rows 0) 5) :message) "two"))))))

(provide 'vc-reflog-tests)
;;; vc-reflog-tests.el ends here
