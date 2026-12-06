;;; vc-bisect-tests.el --- Bisecting: the popup, the status banner, log chips  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; The parser reads a real BISECT_LOG; the commands run real git in a
;; scratch repository (vc-ops-tests.el's), whose fault came with c4.

(require 'ert)
(require 'cl-lib)
(require 'vc-git)
(require 'vc-ops)
(require 'vc-status)
(require 'vc-log-graph)

(let ((load-path (cons (file-name-directory (or load-file-name buffer-file-name)) load-path)))
  (cl-letf (((symbol-function 'ert-set-test) #'ignore))
    (require 'vc-ops-tests)))

(defconst vc-bisect-tests--log
  "# bad: [02c4e130bc78b1a2938cd1049783408d2ade8f69] c5
# good: [a0cde226d016a8b25774619f94875d4702ae8aec] c1
git bisect start 'HEAD' 'HEAD~4'
# skip: [11a90315f3b71130ca7a76576a0b67d4d92c7783] c3
git bisect skip 11a90315f3b71130ca7a76576a0b67d4d92c7783
# bad: [71649fbb4d30a36fae1f781797ac2b94e99e65a8] c4
git bisect bad 71649fbb4d30a36fae1f781797ac2b94e99e65a8
# good: [efc4aa3ab45f692961ec6ac25725ba6c4a6d3133] c2
git bisect good efc4aa3ab45f692961ec6ac25725ba6c4a6d3133
# possible first 'bad' commit: [71649fbb4d30a36fae1f781797ac2b94e99e65a8] c4
# first 'bad' commit: [71649fbb4d30a36fae1f781797ac2b94e99e65a8] c4
"
  "A real BISECT_LOG (git 2.56), its last line as git writes it once a
bisect found the first bad commit.")

(ert-deftest vc-bisect-parse-reads-the-log ()
  "Goods and skips in order, the last bad, the first bad commit."
  (let ((state (vc-git-bisect-parse vc-bisect-tests--log)))
    (should (equal (mapcar #'cdr (plist-get state :good)) '("c1" "c2")))
    (should (equal (plist-get state :bad) '("71649fbb4d30a36fae1f781797ac2b94e99e65a8" . "c4")))
    (should (equal (mapcar #'cdr (plist-get state :skip)) '("c3")))
    (should (equal (cdr (plist-get state :first-bad)) "c4"))
    (should-not (plist-get (vc-git-bisect-parse "# bad: [02c4] c5\n") :first-bad))))

(ert-deftest vc-bisect-log-chips-name-the-marked-commits ()
  "Each marked commit gets its chip; a log line of it shows them first."
  (let* ((refs (vc-log-graph-bisect-refs (append (vc-git-bisect-parse vc-bisect-tests--log) '(:expected nil))))
         (parse (vc-log-graph--bisect-parse
                 (lambda (line) (list :id line :refs '((branch . "main")))) refs)))
    (should (equal (gethash "71649fbb4d30a36fae1f781797ac2b94e99e65a8" refs)
                   '((bisect-bad . "bad") (bisect-first . "first bad"))))
    (should (equal (plist-get (funcall parse "efc4aa3ab45f692961ec6ac25725ba6c4a6d3133") :refs)
                   '((bisect-good . "good") (branch . "main"))))
    (should (equal (plist-get (funcall parse "other") :refs) '((branch . "main"))))))

;;;; In a repository

(defmacro vc-bisect-tests--with-repo (&rest body)
  "BODY in a scratch repository of commits c1 to c5 (`commits', their
ids, oldest first) on a file `v' whose line says broken from c4 on."
  (declare (indent 0))
  `(vc-ops-tests--with-repo
     (let ((commits nil))
       (dotimes (i 5)
         (vc-ops-tests--commit root "v" (format (if (>= i 3) "broken %d\n" "fine %d\n") i) (format "c%d" (1+ i)))
         (push (vc-ops-tests--head root) commits))
       (setq commits (nreverse commits))
       ,@body)))

(defun vc-bisect-tests--mark-until-found (root)
  "Mark each commit checked out good or bad by its file until the bisect
in ROOT found the first bad one."
  (let ((steps 0))
    (while (and (< steps 6) (not (plist-get (vc-ops-bisect-state root) :first-bad)))
      (setq steps (1+ steps))
      (should-not (vc-ops-tests--do t (if (string-match-p "broken" (vc-ops-tests--read root "v"))
                                          #'vc-ops-bisect-bad #'vc-ops-bisect-good))))))

(ert-deftest vc-bisect-starts-marks-and-finds ()
  "Starting checks out a commit between; marking finds c4, which the open
status buffer's banner names; resetting goes back to main."
  (vc-bisect-tests--with-repo
    (set-window-buffer (selected-window) (vc-status root))
    (should (vc-ops-bisect-idle-p))
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
    (let ((state (vc-ops-bisect-state root)))
      (should (equal (car (plist-get state :bad)) (nth 4 commits)))
      (should (equal (mapcar #'car (plist-get state :good)) (list (nth 0 commits))))
      (should (equal (plist-get state :expected) (vc-ops-tests--head root))))
    (vc-bisect-tests--mark-until-found root)
    (should (equal (car (plist-get (vc-ops-bisect-state root) :first-bad)) (nth 3 commits)))
    (let ((status (window-buffer (selected-window))) (deadline (+ (float-time) 20)))
      (while (and (vc-change-busy-p status) (< (float-time) deadline)) (accept-process-output nil 0.05))
      (with-current-buffer status
        (goto-char (point-min))
        (should (string-match-p (concat "first bad: " (vc-change-short (nth 3 commits)) " c4")
                                (buffer-substring-no-properties (pos-bol 2) (pos-eol 2))))))
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-reset))
    (should (vc-ops-bisect-idle-p))
    (should (equal (vc-ops-tests--git root "branch" "--show-current") "main"))))

(ert-deftest vc-bisect-start-reads-revisions ()
  "Start reads the bad revision, HEAD by default, then the good one."
  (vc-bisect-tests--with-repo
    (let ((answers (list "" (nth 1 commits))) (prompts nil))
      (cl-letf (((symbol-function 'completing-read)
                 (lambda (prompt _collection &optional _predicate _require-match _initial _hist default _inherit)
                   (push prompt prompts)
                   (let ((answer (pop answers))) (if (and (equal answer "") default) default answer)))))
        (should-not (vc-ops-tests--do t #'call-interactively #'vc-ops-bisect-start)))
      (should (string-match-p "Bad revision" (cadr prompts)))
      (should (string-match-p "Good revision" (car prompts)))
      (should (equal (car (plist-get (vc-ops-bisect-state root) :bad)) (nth 4 commits))))))

(ert-deftest vc-bisect-start-takes-the-log-s-commit-as-bad ()
  "Started from a log, the bad revision offered is the commit at point."
  (vc-bisect-tests--with-repo
    (let ((log (vc-log-graph-show root nil "head")) (prompts nil))
      (set-window-buffer (selected-window) log)
      (vc-ops-tests--settle-log log)
      (with-current-buffer log
        (should (romacs-list-goto (nth 3 commits)))
        (cl-letf (((symbol-function 'completing-read)
                   (lambda (prompt _collection &optional _predicate _require-match _initial _hist default _inherit)
                     (push prompt prompts)
                     (or default (nth 0 commits)))))
          (should-not (vc-ops-tests--do t #'call-interactively #'vc-ops-bisect-start))))
      (should (string-match-p (vc-change-short (nth 3 commits)) (cadr prompts)))
      (should (equal (car (plist-get (vc-ops-bisect-state root) :bad)) (nth 3 commits))))))

(ert-deftest vc-bisect-skips-a-commit ()
  "A skipped commit is listed so, and another is checked out."
  (vc-bisect-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
    (let ((tested (vc-ops-tests--head root)))
      (should-not (vc-ops-tests--do t #'vc-ops-bisect-skip))
      (should (equal (mapcar #'car (plist-get (vc-ops-bisect-state root) :skip)) (list tested)))
      (should-not (equal (vc-ops-tests--head root) tested)))))

(ert-deftest vc-bisect-runs-a-command ()
  "A command run at each commit finds c4; its output shows in a buffer."
  (vc-bisect-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-run "! grep -q broken v"))
    (should (equal (car (plist-get (vc-ops-bisect-state root) :first-bad)) (nth 3 commits)))
    (with-current-buffer (format "*vc-bisect: %s*" (abbreviate-file-name (directory-file-name root)))
      (should (string-match-p (concat (nth 3 commits) " is the first") (buffer-string))))))

(ert-deftest vc-bisect-run-fails-short-and-stops ()
  "A run git gives up on fails naming its output buffer, not the output;
a run stopped ends at once."
  (vc-bisect-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
    (let ((failed (vc-ops-tests--do t #'vc-ops-bisect-run "exit 200")))
      (should (string-match-p "\\`Not bisected: \\*vc-bisect: .*\\* says why\\'" failed)))
    (let ((started (float-time)))
      (vc-ops-bisect-run "sleep 5")
      (should (vc-ops-busy-p root))
      (vc-ops-cancel)
      (vc-ops-tests--wait root)
      (should (< (- (float-time) started) 4)))))

(ert-deftest vc-bisect-shows-the-commits-left-and-the-first-bad ()
  "The log of what is left lists the bad commit's history without the
good one's; once found, the first bad commit shows as its change."
  (vc-bisect-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 1 commits)))
    (with-current-buffer (save-window-excursion (vc-ops-bisect-log))
      (should (equal vc-log-graph--scope (list :revisions (list (nth 4 commits)) :exclude (list (nth 1 commits))))))
    (should-error (vc-ops-bisect-show-first-bad) :type 'user-error)
    (vc-bisect-tests--mark-until-found root)
    (let ((shown nil))
      (cl-letf (((symbol-function 'vc-change-show)
                 (lambda (root base target &optional title) (setq shown (list root base target title)))))
        (vc-ops-bisect-show-first-bad)
        (let ((deadline (+ (float-time) 10)))
          (while (and (null shown) (< (float-time) deadline)) (accept-process-output nil 0.05))))
      (should (equal (nth 2 shown) (nth 3 commits))))))

(ert-deftest vc-bisect-shows-in-the-status-banner ()
  "The status banner says a bisect runs, its marks and the commit being
tested, and offers good, bad, skip and reset from the popup's keys."
  (vc-bisect-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
    (let ((status (vc-status root)))
      (set-window-buffer (selected-window) status)
      (let ((deadline (+ (float-time) 20)))
        (while (and (vc-change-busy-p status) (< (float-time) deadline)) (accept-process-output nil 0.05)))
      (with-current-buffer status
        (goto-char (point-min))
        (let ((banner (buffer-substring-no-properties (pos-bol 2) (pos-eol 2))))
          (should (string-match-p "Bisect in progress" banner))
          (should (string-match-p "1 good · 1 bad · 0 skipped · testing" banner))
          (should (string-match-p "B g good" banner))
          (should (string-match-p "B r reset" banner)))))))

(defun vc-bisect-tests--banners (root)
  "The banner lines of ROOT's status, read anew, as plain text."
  (let ((status (vc-status root)))
    (set-window-buffer (selected-window) status)
    (let ((deadline (+ (float-time) 20)))
      (while (and (vc-change-busy-p status) (< (float-time) deadline)) (accept-process-output nil 0.05)))
    (with-current-buffer status
      (seq-filter (lambda (line) (string-match-p "in progress" line))
                  (split-string (buffer-substring-no-properties (point-min) (point-max)) "\n")))))

(ert-deftest vc-bisect-marks-head-not-the-commit-git-picked ()
  "With another commit checked out than git picked, the banner says both
and marking marks the one checked out."
  (vc-bisect-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
    (let* ((expected (vc-ops-tests--head root))
           (other (seq-find (lambda (c) (not (equal c expected))) (list (nth 1 commits) (nth 2 commits)))))
      (vc-ops-tests--git root "checkout" "-q" "--detach" other)
      (let ((banner (car (vc-bisect-tests--banners root))))
        (should (string-match-p (concat "testing " (vc-change-short other)) banner))
        (should (string-match-p (format "(git picked %s)" (vc-change-short expected)) banner)))
      (should-not (vc-ops-tests--do t #'vc-ops-bisect-good))
      (should (member other (mapcar #'car (plist-get (vc-ops-bisect-state root) :good))))
      (should-not (member expected (mapcar #'car (plist-get (vc-ops-bisect-state root) :good)))))))

(ert-deftest vc-bisect-banner-shows-with-another-operation ()
  "A cherry-pick stopped on a conflict during a bisect shows both banners."
  (vc-bisect-tests--with-repo
    (vc-ops-tests--git root "checkout" "-q" "-b" "side" (nth 0 commits))
    (vc-ops-tests--commit root "v" "side\n" "side")
    (let ((side (vc-ops-tests--head root)))
      (vc-ops-tests--git root "checkout" "-q" "main")
      (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
      (with-temp-buffer
        (let ((default-directory root))
          (should-not (zerop (call-process "git" nil t nil "cherry-pick" side)))))
      (let ((banners (vc-bisect-tests--banners root)))
        (should (= (length banners) 2))
        (should (string-match-p "Cherry-pick in progress" (nth 0 banners)))
        (should (string-match-p "Bisect in progress" (nth 1 banners)))))))

(ert-deftest vc-bisect-marks-commits-in-the-log ()
  "A log of every ref shows the bisect's chips on its commits."
  (vc-bisect-tests--with-repo
    (should-not (vc-ops-tests--do t #'vc-ops-bisect-start "HEAD" (nth 0 commits)))
    (let ((log (vc-log-graph-show root '(:all t) "all")))
      (set-window-buffer (selected-window) log)
      (vc-ops-tests--settle-log log)
      (with-current-buffer log
        (should (romacs-list-goto (nth 0 commits)))
        (should (equal (assq 'bisect-good (plist-get (aref (plist-get (romacs-list-row) :cells) 6) :refs))
                       '(bisect-good . "good")))
        (should (romacs-list-goto (nth 4 commits)))
        (should (assq 'bisect-bad (plist-get (aref (plist-get (romacs-list-row) :cells) 6) :refs)))
        (should (romacs-list-goto (vc-ops-tests--head root)))
        (should (equal (assq 'bisect-current (plist-get (aref (plist-get (romacs-list-row) :cells) 6) :refs))
                       '(bisect-current . "to test")))))))

(provide 'vc-bisect-tests)
;;; vc-bisect-tests.el ends here
