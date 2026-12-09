;;; vc-log-graph-tests.el --- The log graph and its git backend  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'vc-git)
(require 'vc-log-graph)

;;; Parsing git's lines

(defconst vc-log-graph-tests--commit
  (concat "\e[32m|\e[m * \0" "a24c3c85b284081b788d0bb84e8154645f55d2fb\0a24c3c85b\0"
          "8935c4b85c10134a755d05e9634b3258deeb154d f2983a5b0a968787b9d3ee5391ad00b187161673\0"
          "HEAD -> refs/heads/feat, refs/heads/main, refs/remotes/origin/main, tag: refs/tags/v1.0, refs/stash\0"
          "Ann Author\0" "1796492849\0" "Merge: a subject, with\0 a NUL-free tail")
  "A merge commit's line of `git log --graph' as `vc-git-log-graph' runs it.")

(ert-deftest vc-log-graph-git-parses-a-commit-line ()
  (let ((record (vc-git-log-graph-parse vc-log-graph-tests--commit)))
    (should (equal (plist-get record :id) "a24c3c85b284081b788d0bb84e8154645f55d2fb"))
    (should (equal (plist-get record :short) "a24c3c85b"))
    (should (equal (plist-get record :parents)
                   '("8935c4b85c10134a755d05e9634b3258deeb154d" "f2983a5b0a968787b9d3ee5391ad00b187161673")))
    (should (equal (plist-get record :refs)
                   '((current . "feat") (branch . "main") (remote . "origin/main") (tag . "v1.0") (other . "stash"))))
    (should (equal (plist-get record :author) "Ann Author"))
    (should (equal (plist-get record :time) 1796492849))
    (should (equal (plist-get record :subject) "Merge: a subject, with\0 a NUL-free tail"))
    (let ((graph (plist-get record :graph)))
      (should (equal (substring-no-properties graph) "| *"))
      (should (equal (get-text-property 0 'vc-log-lane graph) 1))
      (should-not (get-text-property 2 'vc-log-lane graph)))))

(ert-deftest vc-log-graph-git-parses-graph-lines ()
  (let ((record (vc-git-log-graph-parse "\e[34m|\e[m\e[35m\\\e[m \e[1;33m\\\e[m  ")))
    (should (equal (plist-get record :graph) (propertize "|\\ \\" 'vc-log-lane nil)))
    (should-not (plist-get record :id))
    (let ((graph (plist-get record :graph)))
      (should (equal (mapcar (lambda (i) (get-text-property i 'vc-log-lane graph)) '(0 1 2 3)) '(3 4 nil 2)))))
  (should (equal (plist-get (vc-git-log-graph-parse "...") :graph) "...")))

(ert-deftest vc-log-graph-git-reads-decorations ()
  (should (equal (vc-git--log-ref "HEAD") '(head . "HEAD")))
  (should (equal (vc-git--log-ref "refs/remotes/origin/HEAD") '(remote . "origin/HEAD")))
  (should (equal (vc-git--log-ref "refs/heads/origin/x") '(branch . "origin/x")))
  (should (equal (vc-git--log-ref "refs/notes/x") '(other . "notes/x"))))

(ert-deftest vc-log-graph-git-args ()
  (let ((args (vc-git--log-args nil)))
    (should (equal (last args 3) '("--end-of-options" "HEAD" "--")))
    (should (member "--graph" args))
    (should (member "--no-show-signature" args)))
  (should (equal (last (vc-git--log-args '(:all t)) 2) '("--end-of-options" "--")))
  (should (member "--all" (vc-git--log-args '(:all t))))
  (should (equal (last (vc-git--log-args '(:revisions ("feat") :exclude ("main"))) 4)
                 '("--end-of-options" "feat" "^main" "--")))
  (let ((args (vc-git--log-args '(:file "-odd name"))))
    (should (member "--follow" args))
    (should (equal (last args 4) '("--end-of-options" "HEAD" "--" "-odd name")))))

;;; Rows

(ert-deftest vc-log-graph-row-of-a-commit ()
  (let* ((vc-log-graph-glyphs '((?* . "●") (?| . "│")))
         (row (vc-log-graph-row 3 (vc-git-log-graph-parse vc-log-graph-tests--commit) (+ 1796492849 7200)))
         (text (aref row 2)))
    (should (equal (aref row 0) "a24c3c85b284081b788d0bb84e8154645f55d2fb"))
    (should (equal (aref row 1) "a24c3c85b"))
    (should (equal (aref row 3) "Ann Author"))
    (should (equal (aref row 4) "2h"))
    (should (equal (aref row 5) 3))
    (should (string-prefix-p "│ ● " text))
    (should (eq (get-text-property 0 'face text) 'vc-log-graph-lane-2))
    (should (eq (get-text-property 2 'face text) 'vc-log-graph-commit))
    (should (string-suffix-p "Merge: a subject, with\0 a NUL-free tail" text))
    (dolist (chip '(("feat" . vc-log-graph-current) ("main" . vc-log-graph-branch)
                    ("origin/main" . vc-log-graph-remote) ("v1.0" . vc-log-graph-tag) ("stash" . vc-log-graph-ref)))
      (let ((at (string-search (concat (car chip) " ") text)))
        (should at)
        (should (memq (cdr chip) (ensure-list (get-text-property at 'face text))))))
    ;; The checked-out branch's chip comes first.
    (should (< (string-search "feat" text) (string-search "main" text)))))

(ert-deftest vc-log-graph-row-of-graph-alone ()
  (let* ((vc-log-graph-glyphs nil)
         (row (vc-log-graph-row 7 (list :graph "|\\") 0)))
    (should (equal (aref row 0) 7))
    (should (equal (substring-no-properties (aref row 2)) "|\\"))
    (should (equal (aref row 1) ""))))

;; A wide merge's lanes are cut past the width, never its commit's mark.
(ert-deftest vc-log-graph-graph-is-cut-past-its-width ()
  (let ((vc-log-graph-glyphs nil) (truncate-string-ellipsis "…"))
    (should (equal (substring-no-properties (vc-log-graph--graph "| * | | | | |" 6)) "| * | …"))
    ;; A mark past the width: the columns ending at it, after an ellipsis.
    (should (equal (substring-no-properties (vc-log-graph--graph "| | | | | | *" 6)) "…| | *"))
    (should (equal (substring-no-properties (vc-log-graph--graph "| | | | | | * | |" 6)) "…| | *…"))
    (should (equal (substring-no-properties (vc-log-graph--graph "| *" 6)) "| *"))))

;; At 80 columns the graph takes a quarter, chips are cut, the subject keeps room.
(ert-deftest vc-log-graph-row-fits-a-narrow-cell ()
  (let* ((vc-log-graph-glyphs nil) (truncate-string-ellipsis "…")
         (subject "A subject that says what the commit does at some length")
         (record (list :graph (string-join (make-list 30 "|") " ") :id "c" :short "c" :time 0 :author "a"
                       :refs '((branch . "a-rather-long-branch-name") (tag . "v1.0.0-release-candidate"))
                       :subject subject))
         (text (aref (vc-log-graph-row 0 record 0 80) 2)))
    ;; A quarter of the cell for the graph, whole chips that fit, then a count.
    (should (string-match-p "\\`\\(| \\)\\{10\\}… " text))
    (should (string-search " a-rather-long-branch-name  +1 " text))
    (should-not (string-search "v1.0.0" text))
    (should (>= (- 80 (string-width (substring text 0 (string-search subject text)))) vc-log-graph--subject-room))
    ;; A chip too long for the room is cut inside its box.
    (let* ((one (plist-put (copy-sequence record) :refs '((branch . "agent/a-branch-with-a-long-name"))))
           (text (aref (vc-log-graph-row 0 one 0 60) 2))
           (cut (string-search "…" text 16)))
      (should cut)
      (should (memq 'vc-log-graph-branch (ensure-list (get-text-property cut 'face text))))
      (should-not (string-search "+1" text)))
    ;; Nothing fits beside a long graph in a cell this narrow: only the count.
    (should (string-search "… +2 A subject" (aref (vc-log-graph-row 0 record 0 48) 2))))
  ;; Unbounded, nothing is cut.
  (let ((text (aref (vc-log-graph-row 0 (list :graph "*" :id "c" :short "c" :time 0 :refs '((tag . "v1")) :subject "s") 0) 2)))
    (should (string-search "v1" text))))

;;; The feed

(defun vc-log-graph-tests--line (i)
  "A commit line I, as the tests' parser reads it."
  (format "c%d|s%d|author%d" i i (% i 3)))

(defun vc-log-graph-tests--parse (line)
  "LINE of the tests as a record: id, subject, author; `|' alone for graph."
  (if (equal line "|") (list :graph "|")
    (pcase-let ((`(,id ,subject ,author) (split-string line "|")))
      (list :graph "*" :id id :short id :subject subject :author author :time 0 :parents nil))))

(defun vc-log-graph-tests--feed ()
  "A feed of the tests' lines."
  (vc-log-graph--feed-make :parse #'vc-log-graph-tests--parse :now 0))

(defun vc-log-graph-tests--ids (page)
  "The ids of PAGE's rows."
  (let ((rows (plist-get page :rows)) (start (or (plist-get page :start) 0)))
    (mapcar (lambda (i) (aref (elt rows (+ start i)) 0))
            (number-sequence 0 (1- (or (plist-get page :n) (length rows)))))))

(ert-deftest vc-log-graph-feed-lands-pages-as-lines-come ()
  (let* ((feed (vc-log-graph-tests--feed))
         (source (vc-log-graph-source feed))
         (landed nil)
         (ticket (romacs-rows-ask source nil 'first 3 (lambda (page) (push page landed)))))
    (should-not (romacs-rows-page-p ticket))
    (vc-log-graph--feed-add feed (list (vc-log-graph-tests--line 0) "|"))
    (vc-log-graph--feed-land feed)
    (should (= (length landed) 1))
    (should (equal (vc-log-graph-tests--ids (car landed)) '("c0" 1)))
    (should (plist-get (car landed) :more))
    ;; Asked past what came, it waits again.
    (should-not (romacs-rows-page-p (romacs-rows-ask source nil '(after nil . 1) 3 (lambda (page) (push page landed)))))
    (vc-log-graph--feed-add feed (mapcar #'vc-log-graph-tests--line '(2 3 4 5)))
    (vc-log-graph--feed-land feed)
    (should (equal (vc-log-graph-tests--ids (car landed)) '("c2" "c3" "c4")))
    ;; A page there is now comes at once; the end says no more.
    (let ((page (romacs-rows-ask source nil '(after nil . 4) 3 #'ignore)))
      (should (romacs-rows-page-p page))
      (should (equal (vc-log-graph-tests--ids page) '("c5")))
      (should (plist-get page :more)))
    (should-not (romacs-rows-page-p (romacs-rows-ask source nil '(after nil . 5) 3 (lambda (page) (push page landed)))))
    (vc-log-graph--feed-end feed nil)
    (should (= (plist-get (car landed) :n) 0))
    (should-not (plist-get (car landed) :more))))

(ert-deftest vc-log-graph-feed-waits-for-a-row-asked-by-id ()
  ;; A new listing streams in with a commit on top: the row kept at line 3
  ;; is at line 4 now.  Lines 0..3 come first: its old line is no answer.
  (let* ((feed (vc-log-graph-tests--feed)) (source (vc-log-graph-source feed)) (landed nil))
    (should-not (romacs-rows-page-p (romacs-rows-ask source nil '(at "c3" . 3) 2 (lambda (page) (push page landed)))))
    (vc-log-graph--feed-add feed (mapcar #'vc-log-graph-tests--line '(9 0 1 2)))
    (vc-log-graph--feed-land feed)
    (should-not landed)
    (vc-log-graph--feed-add feed (mapcar #'vc-log-graph-tests--line '(3 4)))
    (vc-log-graph--feed-land feed)
    (should (equal (vc-log-graph-tests--ids (car landed)) '("c3" "c4"))))
  ;; Gone: once a page past where it was came, or the log ended, from its
  ;; old line.
  (let* ((feed (vc-log-graph-tests--feed)) (source (vc-log-graph-source feed)) (landed nil))
    (romacs-rows-ask source nil '(at "gone" . 1) 2 (lambda (page) (push page landed)))
    (vc-log-graph--feed-add feed (mapcar #'vc-log-graph-tests--line '(0 1)))
    (vc-log-graph--feed-land feed)
    (should-not landed)
    (vc-log-graph--feed-add feed (mapcar #'vc-log-graph-tests--line '(2 3)))
    (vc-log-graph--feed-land feed)
    (should (equal (vc-log-graph-tests--ids (car landed)) '("c1" "c2")))
    (setq landed nil)
    (romacs-rows-ask source nil '(at "gone" . 3) 5 (lambda (page) (push page landed)))
    (vc-log-graph--feed-end feed nil)
    (should (equal (vc-log-graph-tests--ids (car landed)) '("c3")))))

(ert-deftest vc-log-graph-id-width-is-the-first-commits ()
  (let ((feed (vc-log-graph-tests--feed)))
    (vc-log-graph--feed-add feed '("|"))
    (should-not (vc-log-graph--id-width feed 0))
    (vc-log-graph--feed-add feed (list (vc-log-graph-tests--line 123456789)))
    (should (= (vc-log-graph--id-width feed 1) 10))))

(ert-deftest vc-log-graph-feed-ends-empty ()
  (let* ((feed (vc-log-graph-tests--feed)) (landed :none))
    (romacs-rows-ask (vc-log-graph-source feed) nil 'first 10 (lambda (page) (setq landed page)))
    (vc-log-graph--feed-end feed "bad revision")
    (should (= (plist-get landed :n) 0))
    (should-not (plist-get landed :more))
    (should (equal (vc-log-graph--feed-error feed) "bad revision"))))

(ert-deftest vc-log-graph-feed-cancel-drops-a-ticket ()
  (let* ((feed (vc-log-graph-tests--feed)) (source (vc-log-graph-source feed)) (landed nil)
         (ticket (romacs-rows-ask source nil 'first 10 (lambda (page) (push page landed)))))
    (romacs-rows-cancel source ticket)
    (vc-log-graph--feed-add feed (list (vc-log-graph-tests--line 0)))
    (vc-log-graph--feed-land feed)
    (should-not landed)))

(ert-deftest vc-log-graph-feed-finds-a-row-by-id ()
  (let ((feed (vc-log-graph-tests--feed)))
    (vc-log-graph--feed-add feed (mapcar #'vc-log-graph-tests--line (number-sequence 0 9)))
    (vc-log-graph--feed-end feed nil)
    (let ((source (vc-log-graph-source feed)))
      (romacs-rows-ask source nil 'first 10 #'ignore)
      (should (equal (vc-log-graph-tests--ids (romacs-rows-ask source nil '(at "c6" . 2) 2 #'ignore)) '("c6" "c7")))
      (should (equal (vc-log-graph-tests--ids (romacs-rows-ask source nil '(at "c4" . 4) 1 #'ignore)) '("c4")))
      (should (equal (vc-log-graph-tests--ids (romacs-rows-ask source nil '(before nil . 3) 2 #'ignore)) '("c1" "c2")))
      (should (equal (funcall (romacs-rows-source-key source) (aref (vc-log-graph--feed-lines feed) 6) 0 0) 6)))))

(ert-deftest vc-log-graph-feed-lays-rows-out-for-its-width ()
  (let* ((width 200)
         (feed (vc-log-graph--feed-make :parse #'vc-log-graph-tests--parse :now 0 :width (lambda () width))))
    (vc-log-graph--feed-add feed (list (vc-log-graph-tests--line 0)))
    (vc-log-graph--feed-read feed 0 1)
    (let ((row (aref (vc-log-graph--feed-lines feed) 0)))
      (should (= (aref row 7) 200))
      (vc-log-graph--feed-read feed 0 1)
      (should (eq row (aref (vc-log-graph--feed-lines feed) 0)))
      (setq width 40)
      (vc-log-graph--feed-read feed 0 1)
      (should (= (aref (aref (vc-log-graph--feed-lines feed) 0) 7) 40)))))

(ert-deftest vc-log-graph-filter-matches-refs-folded-away ()
  (let ((feed (vc-log-graph--feed-make
               :parse (lambda (line)
                        (append (vc-log-graph-tests--parse line)
                                (and (equal line (vc-log-graph-tests--line 3))
                                     (list :refs '((branch . "a-long-branch") (tag . "hidden-tag"))))))
               :now 0 :width (lambda () 30))))
    (vc-log-graph--feed-add feed (mapcar #'vc-log-graph-tests--line (number-sequence 0 9)))
    (vc-log-graph--feed-end feed nil)
    (let ((page (romacs-rows-ask (vc-log-graph-source feed) (list :filter "hidden-tag" :cells '(1 2 3 4)) 'first 10 #'ignore)))
      (should (equal (mapcar (lambda (row) (aref row 0)) (seq-subseq (plist-get page :rows) (or (plist-get page :start) 0)
                                                                     (+ (or (plist-get page :start) 0) (or (plist-get page :n) (length (plist-get page :rows))))))
                     '("c3")))
      (should-not (string-search "hidden-tag" (aref (car (append (plist-get page :rows) nil)) 2))))))

(ert-deftest vc-log-graph-filter-matches-subject-author-and-id ()
  (let ((feed (vc-log-graph-tests--feed)))
    (vc-log-graph--feed-add feed (append (mapcar #'vc-log-graph-tests--line (number-sequence 0 29)) '("|")))
    (vc-log-graph--feed-end feed nil)
    (let ((source (vc-log-graph-source feed))
          (cells (mapcar #'cadr (vc-log-graph--columns 9))))
      (cl-flet ((found (filter)
                  (let ((page (romacs-rows-ask source (list :filter filter :cells cells) 'first 100 #'ignore)))
                    (mapcar (lambda (row) (aref row 0)) (plist-get page :rows)))))
        (should (equal (found "s17") '("c17")))
        (should (equal (found "c23") '("c23")))
        (should (equal (length (found "author2")) 10))
        (should-not (found "nothing-here"))))))

;;; A repository

(defmacro vc-log-graph-tests--with-repo (&rest body)
  "BODY with `root', a fresh repository whose trunk is main, git
configured only there."
  (declare (indent 0) (debug t))
  `(let* ((scratch (make-temp-file "vc-log-graph-" t))
          (root (file-name-as-directory (expand-file-name "repo" scratch)))
          (process-environment
           (append (list (concat "HOME=" scratch)
                         (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" scratch))
                         "GIT_CONFIG_NOSYSTEM=1")
                   process-environment)))
     (unwind-protect
         (progn
           (make-directory root)
           (vc-log-graph-tests--git root "init" "-q" "-b" "main")
           (vc-log-graph-tests--git root "config" "user.name" "Tess Tester")
           (vc-log-graph-tests--git root "config" "user.email" "t@t")
           (vc-log-graph-tests--git root "config" "commit.gpgsign" "false")
           ,@body)
       (delete-directory scratch t))))

(defun vc-log-graph-tests--git (root &rest args)
  "Run git ARGS in ROOT and return its output."
  (with-temp-buffer
    (let ((default-directory root))
      (should (zerop (apply #'call-process "git" nil t nil args)))
      (string-trim (buffer-string)))))

(defun vc-log-graph-tests--commit (root file text message)
  "Write TEXT to FILE in ROOT and commit it with MESSAGE; return its id."
  (write-region text nil (expand-file-name file root) nil 'silent)
  (vc-log-graph-tests--git root "add" "--" file)
  (vc-log-graph-tests--git root "commit" "-q" "-m" message)
  (vc-log-graph-tests--git root "rev-parse" "HEAD"))

(defun vc-log-graph-tests--records (root scope)
  "The records `vc-git-log-graph' lists of SCOPE in ROOT, and its error."
  (let ((lines nil) (done :none) (deadline (+ (float-time) 20)))
    (vc-git-log-graph root scope (lambda (batch) (setq lines (append lines batch))) (lambda (error) (setq done error)))
    (while (and (eq done :none) (< (float-time) deadline)) (accept-process-output nil 0.05))
    (should-not (eq done :none))
    (list (mapcar #'vc-git-log-graph-parse lines) done)))

(defun vc-log-graph-tests--subjects (records)
  "The subjects of RECORDS' commits."
  (delq nil (mapcar (lambda (r) (plist-get r :subject)) records)))

(ert-deftest vc-log-graph-git-range-and-merge ()
  (vc-log-graph-tests--with-repo
    (let ((base (vc-log-graph-tests--commit root "a.txt" "a\n" "trunk one")))
      (vc-log-graph-tests--git root "checkout" "-q" "-b" "feat")
      (vc-log-graph-tests--commit root "b.txt" "b\n" "feature one")
      (vc-log-graph-tests--git root "checkout" "-q" "main")
      (let* ((trunk (vc-log-graph-tests--commit root "a.txt" "a2\n" "trunk two"))
             (merge (progn (vc-log-graph-tests--git root "merge" "-q" "--no-ff" "-m" "merge feat" "feat")
                           (vc-log-graph-tests--git root "rev-parse" "HEAD"))))
        (pcase-let ((`(,records ,error) (vc-log-graph-tests--records root nil)))
          (should-not error)
          (should (equal (vc-log-graph-tests--subjects records) '("merge feat" "feature one" "trunk two" "trunk one")))
          ;; Lines of graph alone come between the merge and its parents.
          (should (seq-some (lambda (r) (null (plist-get r :id))) records))
          (let ((top (car records)))
            (should (equal (plist-get top :id) merge))
            (should (equal (car (plist-get top :parents)) trunk))
            (should (equal (plist-get top :refs) '((current . "main"))))
            (should (equal (plist-get top :author) "Tess Tester"))))
        (pcase-let ((`(,records ,_) (vc-log-graph-tests--records root (list :revisions '("feat") :exclude '("main~1")))))
          (should (equal (vc-log-graph-tests--subjects records) '("feature one"))))
        (pcase-let ((`(,records ,_) (vc-log-graph-tests--records root (list :revisions (list base) :exclude (list base)))))
          (should-not records))
        (pcase-let ((`(,records ,error) (vc-log-graph-tests--records root '(:revisions ("no-such-rev")))))
          (should-not records)
          (should (stringp error)))))))

(ert-deftest vc-log-graph-git-follows-a-file ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "old.txt" "one\ntwo\nthree\nfour\n" "add old")
    (vc-log-graph-tests--commit root "other.txt" "x\n" "unrelated")
    (vc-log-graph-tests--git root "mv" "old.txt" "new.txt")
    (vc-log-graph-tests--git root "commit" "-q" "-m" "rename")
    (vc-log-graph-tests--commit root "new.txt" "one\ntwo\nthree\nfour\nfive\n" "grow new")
    (pcase-let ((`(,records ,error) (vc-log-graph-tests--records root '(:file "new.txt"))))
      (should-not error)
      (should (equal (vc-log-graph-tests--subjects records) '("grow new" "rename" "add old"))))))

;;; The view

(defun vc-log-graph-tests--settle (buffer)
  "Wait until BUFFER's log has all its rows as text."
  (let ((deadline (+ (float-time) 20)))
    (with-current-buffer buffer
      (while (and (< (float-time) deadline)
                  (or (not (vc-log-graph--feed-done vc-log-graph--feed)) romacs-list-rows--ticket
                      romacs-list-rows--due (romacs-list-rows--wants)))
        (accept-process-output nil 0.02)
        (romacs-list-rows-grow)))))

;; Commands run against the real backend and the real change view.

(defmacro vc-log-graph-tests--in-log (buffer &rest body)
  "BODY in BUFFER, a log shown in the selected window once it has all its
rows; BUFFER and the change views opened are killed after."
  (declare (indent 1) (debug t))
  `(let ((log ,buffer) (before (buffer-list)))
     (unwind-protect
         (save-window-excursion
           (set-window-buffer (selected-window) log)
           (vc-log-graph-tests--settle log)
           (with-current-buffer log ,@body))
       (dolist (b (seq-difference (buffer-list) before)) (kill-buffer b))
       (kill-buffer log))))

(defun vc-log-graph-tests--goto (subject)
  "Move to the line of the commit whose subject is SUBJECT."
  (goto-char (point-min))
  (should (search-forward subject nil t))
  (beginning-of-line))

(defun vc-log-graph-tests--opened (command)
  "Run COMMAND, which opens a change view; return the view's (ROOT BASE
TARGET) once its files are listed, and the files."
  (let ((view (save-window-excursion (funcall command))) (deadline (+ (float-time) 20)))
    (should (bufferp view))
    (with-current-buffer view
      (while (and (vc-change-busy-p) (< (float-time) deadline)) (accept-process-output nil 0.02))
      (should-not vc-change--error)
      (list (list (vc-change-root vc-change--change) (vc-change-base vc-change--change)
                  (vc-change-target vc-change--change))
            (mapcar (lambda (f) (plist-get f :file)) vc-change--files)))))

(ert-deftest vc-log-graph-view-shows-and-opens-commits ()
  (vc-log-graph-tests--with-repo
    (let ((first (vc-log-graph-tests--commit root "a.txt" "a\n" "first commit"))
          (second (vc-log-graph-tests--commit root "b.txt" "b\n" "second commit")))
      (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-show root nil "head"))
        (should (string-match-p "Tess Tester" (buffer-string)))
        (vc-log-graph-tests--goto "second commit")
        (should (equal (vc-log-graph-tests--opened #'vc-log-graph-show-commit)
                       (list (list root first second) '("b.txt"))))
        (vc-log-graph-tests--goto "first commit")
        ;; A root commit's change is from the empty tree.
        (should (equal (vc-log-graph-tests--opened #'vc-log-graph-show-commit)
                       (list (list root nil first) '("a.txt"))))
        ;; Marked below, the change runs from the mark up to point.
        (vc-log-graph-mark)
        (should (equal vc-log-graph--mark first))
        (vc-log-graph-tests--goto "second commit")
        (should (equal (car (vc-log-graph-tests--opened #'vc-log-graph-show-marked)) (list root first second)))
        (vc-log-graph-copy-id)
        (should (equal (current-kill 0) second))
        (let ((inspector (save-window-excursion (vc-log-graph-describe)))
              (deadline (+ (float-time) 20)))
          (unwind-protect
              (with-current-buffer inspector
                (while (and (or (null vc-commit--info) vc-commit--stop) (< (float-time) deadline))
                  (accept-process-output nil 0.02))
                (should (derived-mode-p 'vc-commit-mode))
                (should (string-match-p "second commit" (buffer-string)))
                (should (string-match-p "b.txt" (buffer-string))))
            (when (buffer-live-p inspector) (kill-buffer inspector))))
        (vc-log-graph-tests--commit root "c.txt" "c\n" "third commit")
        (vc-log-graph-refresh)
        (vc-log-graph-tests--settle (current-buffer))
        (should (string-match-p "third commit" (buffer-string)))))))

(ert-deftest vc-log-graph-merge-opens-from-its-first-parent ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "a.txt" "a\n" "trunk one")
    (vc-log-graph-tests--git root "checkout" "-q" "-b" "feat")
    (vc-log-graph-tests--commit root "b.txt" "b\n" "feature one")
    (vc-log-graph-tests--git root "checkout" "-q" "main")
    (let ((trunk (vc-log-graph-tests--commit root "a.txt" "a2\n" "trunk two")))
      (vc-log-graph-tests--git root "merge" "-q" "--no-ff" "-m" "merge feat" "feat")
      (let ((default-directory root) (merge (vc-log-graph-tests--git root "rev-parse" "HEAD")))
        (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-repository))
          (should (equal vc-log-graph--scope nil))
          (vc-log-graph-tests--goto "merge feat")
          (should (equal (vc-log-graph-tests--opened #'vc-log-graph-show-commit)
                         (list (list root trunk merge) '("b.txt"))))
          ;; A line of graph alone is no commit.
          (goto-char (point-min))
          (while (and (not (eobp)) (stringp (plist-get (romacs-list-row) :id))) (forward-line 1))
          (should (integerp (plist-get (romacs-list-row) :id)))
          (should-error (vc-log-graph-show-commit) :type 'user-error))
        (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-repository t))
          (should (equal vc-log-graph--scope '(:all t)))
          (should (string-match-p "feature one" (buffer-string))))))))

(ert-deftest vc-log-graph-file-log-follows-renames-with-real-parents ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "old.txt" "one\ntwo\nthree\nfour\n" "add old")
    (let ((unrelated (vc-log-graph-tests--commit root "other.txt" "x\n" "unrelated")))
      (vc-log-graph-tests--git root "mv" "old.txt" "new.txt")
      (vc-log-graph-tests--git root "commit" "-q" "-m" "rename")
      (let ((rename (vc-log-graph-tests--git root "rev-parse" "HEAD"))
            (file (find-file-noselect (expand-file-name "new.txt" root))))
        (unwind-protect
            (vc-log-graph-tests--in-log (with-current-buffer file (save-window-excursion (vc-log-graph-file)))
              (should (equal vc-log-graph--scope '(:file "new.txt")))
              (should-not (string-match-p "unrelated" (buffer-string)))
              (vc-log-graph-tests--goto "rename")
              ;; Its parent is the commit before it, shown or not.
              (should (equal (car (vc-log-graph-tests--opened #'vc-log-graph-show-commit))
                             (list root unrelated rename))))
          (kill-buffer file))))))

(ert-deftest vc-log-graph-range-command-lists-the-range ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "a.txt" "a\n" "trunk one")
    (vc-log-graph-tests--git root "checkout" "-q" "-b" "feat")
    (vc-log-graph-tests--commit root "b.txt" "b\n" "feature one")
    (let ((default-directory root))
      (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-range "main" "feat"))
        (should (string-match-p "feature one" (buffer-string)))
        (should-not (string-match-p "trunk one" (buffer-string)))))))

;; The mark is compared by its place in the log, whatever a filter hides.
(ert-deftest vc-log-graph-marked-under-a-filter-opens-older-to-newer ()
  (vc-log-graph-tests--with-repo
    (let ((first (vc-log-graph-tests--commit root "a.txt" "a\n" "first commit"))
          (second (vc-log-graph-tests--commit root "b.txt" "b\n" "second commit")))
      (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-show root nil "head"))
        (vc-log-graph-tests--goto "second commit")
        (vc-log-graph-mark)
        (romacs-list-rows--filter "first" (romacs-list-rows--window-spots))
        (vc-log-graph-tests--settle (current-buffer))
        (should-not (string-match-p "second commit" (buffer-string)))
        (vc-log-graph-tests--goto "first commit")
        (should (equal (car (vc-log-graph-tests--opened #'vc-log-graph-show-marked)) (list root first second)))))))

(ert-deftest vc-log-graph-refresh-while-reading-says-nothing ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "a.txt" "a\n" "one")
    (let ((buffer (save-window-excursion (vc-log-graph-show root '(:all t) "all"))) (said nil))
      (unwind-protect
          (with-current-buffer buffer
            (cl-letf (((symbol-function 'message) (lambda (format &rest args) (push (apply #'format format args) said))))
              (vc-log-graph-refresh)
              (vc-log-graph--stop)
              (accept-process-output nil 0.2))
            (should-not (seq-some (lambda (m) (string-match-p "signal\\|Log:" m)) said)))
        (kill-buffer buffer)))))

(ert-deftest vc-log-graph-goes-to-the-end-once-read ()
  (vc-log-graph-tests--with-repo
    (dotimes (i 120) (vc-log-graph-tests--commit root "a.txt" (format "%d\n" i) (format "commit %d" i)))
    (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-show root nil "head"))
      ;; Asked before the listing is read, it waits, then shows the last
      ;; page alone; a command meanwhile would have left it.
      (setq vc-log-graph--to-end t)
      (vc-log-graph-refresh)
      (should-not vc-log-graph--to-end)
      (vc-log-graph-last)
      (should vc-log-graph--to-end)
      (let ((deadline (+ (float-time) 20)))
        (while (and (or vc-log-graph--to-end romacs-list-rows--ticket romacs-list-rows--due) (< (float-time) deadline))
          (accept-process-output nil 0.02)))
      (should-not vc-log-graph--to-end)
      (should (string-match-p "commit 0 " (buffer-substring-no-properties (pos-bol) (pos-eol))))
      (let ((first (save-excursion (goto-char (point-min)) (buffer-substring-no-properties (pos-bol) (pos-eol)))))
        (should-not (string-match-p "commit 119" first)))
      ;; The mark waits for the row the jump left; popping it goes there.
      (let ((this-command 'set-mark-command) (current-prefix-arg '(4)))
        (run-hooks 'pre-command-hook))
      (goto-char (mark t))
      (should (string-match-p "commit 119 " (buffer-substring-no-properties (pos-bol) (pos-eol))))
      (vc-log-graph-refresh)
      (vc-log-graph-last)
      (run-hooks 'pre-command-hook)
      (should-not vc-log-graph--to-end))))

(ert-deftest vc-log-graph-file-log-with-a-prefix-asks-as-vc-does ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "a.txt" "a\n" "one")
    (let ((file (find-file-noselect (expand-file-name "a.txt" root))) (called nil))
      (unwind-protect
          (with-current-buffer file
            (cl-letf (((symbol-function 'vc-print-log) (lambda (&optional working-revision limit)
                                                         (interactive) (setq called (list working-revision limit)))))
              (let ((current-prefix-arg '(4))) (call-interactively #'vc-log-graph-file)))
            (should called))
        (kill-buffer file)))))

(ert-deftest vc-log-graph-view-kills-its-process ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "a.txt" "a\n" "one")
    (let* ((before (process-list))
           (buffer (save-window-excursion (vc-log-graph-show root '(:all t) "all")))
           (mine (seq-difference (process-list) before)))
      (should mine)
      (kill-buffer buffer)
      (accept-process-output nil 0.05)
      (should-not (seq-some #'process-live-p mine)))))

(ert-deftest vc-log-graph-view-says-why-it-is-empty ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "a.txt" "a\n" "one")
    (let ((buffer (save-window-excursion (vc-log-graph-show root '(:revisions ("nope")) "nope"))))
      (unwind-protect
          (save-window-excursion
            (set-window-buffer (selected-window) buffer)
            (vc-log-graph-tests--settle buffer)
            (with-current-buffer buffer
              (should (vc-log-graph--feed-error vc-log-graph--feed))
              (should (string-match-p "nope" (buffer-string)))))
        (kill-buffer buffer)))))

(ert-deftest vc-log-graph-filter-args-and-scope ()
  (let ((args (vc-git--log-args '(:grep "Reported-by:.*debacle"
                                        :author "Thanos" :pickaxe "foo" :diff-regexp "bar"
                                        :since "2026-01-01" :no-merges t))))
    (should (member "--extended-regexp" args))
    (should (member "--regexp-ignore-case" args))
    (should (member "--grep=Reported-by:.*debacle" args))
    (should (member "--author=Thanos" args))
    (should (member "-S" args))
    (should (member "-G" args))
    (should (member "--since=2026-01-01" args))
    (should (member "--no-merges" args)))
  (let ((args (vc-git--log-args '(:grep "Reported-by:" :case-sensitive t :invert-grep t))))
    (should (member "--grep=Reported-by:" args))
    (should (member "--invert-grep" args))
    (should-not (member "--regexp-ignore-case" args)))
  ;; Pure scope helpers and badges.
  (let* ((s1 (vc-log-filter-set '(:file "a.el") :author "Thanos"))
         (s2 (vc-log-filter-set s1 :grep "Reported-by: debacle")))
    (should (vc-log-filter-active-p s2))
    (should (string-search "author: Thanos" (vc-log-filter-badges s2)))
    (should (string-search "msg: Reported-by: debacle" (vc-log-filter-badges s2)))
    (should (equal (vc-log-filter-highlight-regexp s2) "Reported-by: debacle"))
    (should (equal (vc-log-filter-clear-scope s2) '(:file "a.el")))))

(ert-deftest vc-log-graph-searches-messages-and-diffs ()
  (vc-log-graph-tests--with-repo
    (vc-log-graph-tests--commit root "a.txt" "alpha\n"
                                "fix crash\n\nBody mentions timeout.\n\nReported-by: debacle")
    (vc-log-graph-tests--commit root "b.txt" "beta\n"
                                "add feature\n\nReported-by: wgreenhouse")
    (vc-log-graph-tests--commit root "c.txt" "gamma\n"
                                "refactor parser\n\nNo trailer here.")
    (let ((default-directory root))
      ;; Search commit message body via `vc-log-graph-search'.
      (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-search "timeout"))
        (should (string-match-p "fix crash" (buffer-string)))
        (should-not (string-match-p "add feature" (buffer-string)))
        (should-not (string-match-p "refactor parser" (buffer-string)))
        (should (string-search "msg: timeout" (vc-log-graph--header))))
      ;; Search message for `Reported-by: debacle' directly via `:grep'.
      (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-search "Reported-by:.*debacle"))
        (should (string-match-p "fix crash" (buffer-string)))
        (should-not (string-match-p "add feature" (buffer-string)))
        ;; Clearing filters restores all commits.
        (vc-log-filter-clear)
        (vc-log-graph-tests--settle (current-buffer))
        (should (string-match-p "refactor parser" (buffer-string))))
      ;; Search any commit mentioning `Reported-by:'.
      (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-search "Reported-by:"))
        (should (string-match-p "fix crash" (buffer-string)))
        (should (string-match-p "add feature" (buffer-string)))
        (should-not (string-match-p "refactor parser" (buffer-string))))
      ;; Pickaxe (-S) filter finds commit introducing "gamma".
      (vc-log-graph-tests--in-log (save-window-excursion (vc-log-graph-show root '(:pickaxe "gamma") "pickaxe"))
        (should (string-match-p "refactor parser" (buffer-string)))
        (should-not (string-match-p "fix crash" (buffer-string)))))))

(ert-deftest vc-prefix-map-romacs-bindings ()
  (should (eq (keymap-lookup vc-prefix-map "/") #'vc-log-graph-search))
  (should (eq (keymap-lookup vc-prefix-map "h") #'vc-region-history-view))
  (should (eq (keymap-lookup vc-prefix-map "D") #'vc-change-root-diff))
  (should (eq (keymap-lookup vc-prefix-map "b L") #'vc-log-graph-branch))
  (should (eq (keymap-lookup vc-prefix-map "b l") #'vc-log-graph-file-branch))
  (should (eq (keymap-lookup vc-prefix-map "I") #'vc-log-graph-incoming))
  (should (eq (keymap-lookup vc-prefix-map "O") #'vc-log-graph-outgoing))
  (should (eq (keymap-lookup vc-prefix-map "M L") #'vc-log-graph-mergebase))
  (should (eq (keymap-lookup vc-prefix-map "M D") #'vc-change-mergebase)))

;;; vc-log-graph-tests.el ends here
