;;; vc-blame-tests.el --- Blame shown in a file's own buffer  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; The parser reads real `git blame --incremental' output; the commands
;; run real git in a scratch repository (vc-ops-tests.el's).

(require 'ert)
(require 'cl-lib)
(require 'vc-git)
(require 'vc-blame)

;; The scratch repository, without selecting the other file's tests.
(let ((load-path (cons (file-name-directory (or load-file-name buffer-file-name)) load-path)))
  (cl-letf (((symbol-function 'ert-set-test) #'ignore))
    (require 'vc-ops-tests)))

(defconst vc-blame-tests--output
  "0000000000000000000000000000000000000000 6 6 1
author External file (--contents)
author-mail <external.file>
author-time 1796501347
author-tz +0200
committer External file (--contents)
committer-mail <external.file>
committer-time 1796501347
committer-tz +0200
summary Version of g h from standard input
previous d8638177bf109887037d21d9f80cb04a83479eb1 g h
filename g h
e32921e08358488b1115a2b959a3e6378140332b 1 1 1
author Ada L
author-mail <a@x>
author-time 1700100000
author-tz +0000
committer Ada L
committer-mail <a@x>
committer-time 1700000000
committer-tz +0000
summary second
previous 9e96fd33eecb2359d1eca7fc16c00f22de5ae0e2 f
filename f
e32921e08358488b1115a2b959a3e6378140332b 4 4 1
previous 9e96fd33eecb2359d1eca7fc16c00f22de5ae0e2 f
filename f
9e96fd33eecb2359d1eca7fc16c00f22de5ae0e2 1 2 2
author Ada L
author-mail <a@x>
author-time 1700000000
author-tz +0000
committer Ada L
committer-mail <a@x>
committer-time 1700000000
committer-tz +0000
summary first
boundary
filename f
9e96fd33eecb2359d1eca7fc16c00f22de5ae0e2 3 5 1
filename f
"
  "Real `git blame --incremental --contents -' output of a file renamed
from f to \"g h\", its last line not committed.")

(ert-deftest vc-blame-parse-reads-every-entry ()
  "Each entry is a chunk; a commit's later entries get its author from
its first; a line not committed has no id; the root commit has no
commit before it."
  (pcase-let ((`(,chunks . ,rest) (vc-git-blame-parse vc-blame-tests--output (make-hash-table :test #'equal))))
    (should (equal rest ""))
    (should (equal (mapcar (lambda (c) (list (plist-get c :line) (plist-get c :count))) chunks)
                   '((6 1) (1 1) (4 1) (2 2) (5 1))))
    (should-not (plist-get (nth 0 chunks) :id))
    (should-not (plist-get (nth 0 chunks) :author))
    (should (equal (plist-get (nth 0 chunks) :file) "g h"))
    (let ((later (nth 2 chunks)))
      (should (equal (plist-get later :author) "Ada L"))
      (should (equal (plist-get later :summary) "second"))
      (should (= (plist-get later :time) 1700100000))
      (should (equal (plist-get later :previous) "9e96fd33eecb2359d1eca7fc16c00f22de5ae0e2"))
      (should (equal (plist-get later :previous-file) "f")))
    (should (equal (plist-get (nth 4 chunks) :summary) "first"))
    (should-not (plist-get (nth 4 chunks) :previous))
    (should (= (plist-get (nth 4 chunks) :orig-line) 3))))

(ert-deftest vc-blame-parse-keeps-an-entry-still-coming ()
  "Output cut inside an entry gives the whole ones before it and keeps
the rest, which reads whole with what comes after."
  (let* ((commits (make-hash-table :test #'equal))
         (cut (string-search "summary second" vc-blame-tests--output))
         (first (vc-git-blame-parse (substring vc-blame-tests--output 0 cut) commits))
         (second (vc-git-blame-parse (concat (cdr first) (substring vc-blame-tests--output cut)) commits)))
    (should (= (length (car first)) 1))
    (should (= (length (car second)) 4))
    (should (equal (plist-get (nth 1 (car second)) :summary) "second"))))

(ert-deftest vc-blame-heat-is-hotter-the-newer ()
  "A week's commit is hot, a year's cool, older ones cold."
  (let ((now 1800000000))
    (should (eq (vc-blame-heat (- now 3600) now) 'vc-blame-hot))
    (should (eq (vc-blame-heat (- now (* 30 86400)) now) 'vc-blame-warm))
    (should (eq (vc-blame-heat (- now (* 200 86400)) now) 'vc-blame-cool))
    (should (eq (vc-blame-heat (- now (* 900 86400)) now) 'vc-blame-cold))))

;;;; In a repository

(defun vc-blame-tests--wait ()
  "Wait until the current buffer's blame ended."
  (let ((deadline (+ (float-time) 20)))
    (while (and (null vc-blame--state) (< (float-time) deadline))
      (accept-process-output nil 0.05))
    (should (eq vc-blame--state 'done))))

(defun vc-blame-tests--headings ()
  "The blame headings in the whole buffer, in its order, as plain text."
  (save-restriction
    (widen)
    (mapcar (lambda (o) (string-trim (substring-no-properties (overlay-get o 'before-string))))
            (sort (seq-filter (lambda (o) (overlay-get o 'vc-blame)) (overlays-in (point-min) (point-max)))
                  (lambda (a b) (< (overlay-start a) (overlay-start b)))))))

(defun vc-blame-tests--idle (seconds)
  "Let processes run for SECONDS."
  (let ((deadline (+ (float-time) seconds)))
    (while (< (float-time) deadline) (accept-process-output nil 0.05))))

(defmacro vc-blame-tests--with-file (&rest body)
  "BODY in a buffer visiting f.txt of a scratch repository: lines a b c
from commit one, then d e from commit two, then f g from one again
\(written whole as one, then two inserted)."
  (declare (indent 0))
  `(vc-ops-tests--with-repo
     (vc-ops-tests--commit root "f.txt" "a\nb\nc\nf\ng\n" "one")
     (vc-ops-tests--commit root "f.txt" "a\nb\nc\nd\ne\nf\ng\n" "two")
     (with-current-buffer (find-file-noselect (expand-file-name "f.txt" root))
       ,@body)))

(ert-deftest vc-blame-shows-a-heading-per-stretch ()
  "One heading per stretch from one commit, read-only while it shows,
the buffer as it was once quit."
  (vc-blame-tests--with-file
    (should-not buffer-read-only)
    (vc-blame)
    (should vc-blame-mode)
    (should buffer-read-only)
    (vc-blame-tests--wait)
    (let ((headings (vc-blame-tests--headings)))
      (should (= (length headings) 3))
      (should (string-match-p "one\\'" (nth 0 headings)))
      (should (string-match-p "two\\'" (nth 1 headings)))
      (should (string-match-p "  t  " (nth 0 headings))))
    (vc-blame-quit)
    (should-not vc-blame-mode)
    (should-not buffer-read-only)
    (should-not (vc-blame-tests--headings))))

(ert-deftest vc-blame-moves-between-stretches ()
  "Next and previous go to the stretches' first lines."
  (vc-blame-tests--with-file
    (vc-blame)
    (vc-blame-tests--wait)
    (goto-char (point-min))
    (vc-blame-next)
    (should (= (line-number-at-pos) 4))
    (vc-blame-next)
    (should (= (line-number-at-pos) 6))
    (should-error (vc-blame-next) :type 'user-error)
    (forward-line 1)
    (vc-blame-previous)
    (should (= (line-number-at-pos) 4))
    (vc-blame-previous)
    (should (= (line-number-at-pos) 1))))

(ert-deftest vc-blame-copies-the-id ()
  "The id of point's commit goes to the kill ring."
  (vc-blame-tests--with-file
    (vc-blame)
    (vc-blame-tests--wait)
    (goto-char (point-min))
    (forward-line 3)
    (vc-blame-copy-id)
    (should (equal (current-kill 0) (vc-ops-tests--head root)))))

(ert-deftest vc-blame-shows-the-commit ()
  "The commit at point shows as its change from its parent, in a change
view called by its short id and summary."
  (vc-blame-tests--with-file
    (vc-blame)
    (vc-blame-tests--wait)
    (goto-char (point-min))
    (forward-line 3)
    (let ((head (vc-ops-tests--head root)) (view nil))
      (save-window-excursion
        (vc-blame-show-commit)
        (let ((deadline (+ (float-time) 10)))
          (while (and (null view) (< (float-time) deadline))
            (accept-process-output nil 0.05)
            (setq view (seq-find (lambda (b) (eq (buffer-local-value 'major-mode b) 'vc-change-mode)) (buffer-list))))))
      (should view)
      (with-current-buffer view
        (should (equal (vc-change-target vc-change--change) head))
        (should (equal (vc-change-base vc-change--change) (vc-ops-tests--head root "HEAD^")))
        (should (equal (vc-change-title vc-change--change) (concat (vc-change-short head) " two")))))))

(defun vc-blame-tests--came-in (order)
  "The stretches a buffer of lines a to f shows, as (START END CHUNKS),
once chunks of one commit, lines 1-2, 3-4 and 5-6, came in ORDER, a
list of their indices."
  (with-temp-buffer
    (insert "a\nb\nc\nd\ne\nf\n")
    (setq vc-blame--starts (vc-blame--line-starts) vc-blame--times (list 0 nil nil)
          vc-blame--headings (make-hash-table :test #'equal))
    (let ((chunks (vector (list :id "c1" :line 1 :count 2 :summary "s")
                          (list :id "c1" :line 3 :count 2 :summary "s")
                          (list :id "c1" :line 5 :count 2 :summary "s"))))
      (dolist (i order) (vc-blame--came (list (aref chunks i)))))
    (mapcar (lambda (o) (list (overlay-start o) (overlay-end o) (length (overlay-get o 'vc-blame))))
            (seq-filter (lambda (o) (overlay-get o 'vc-blame)) (overlays-in (point-min) (point-max))))))

(ert-deftest vc-blame-joins-adjacent-stretches-of-one-commit ()
  "Stretches of one commit next to each other share one heading, in
whatever order they came."
  (dolist (order '((0 1 2) (2 1 0) (0 2 1) (1 0 2) (1 2 0)))
    (should (equal (vc-blame-tests--came-in order) '((1 13 3))))))

(ert-deftest vc-blame-blames-before-the-commit ()
  "Blaming before commit two shows the file at one, blamed, in a buffer
of its own that quitting kills."
  (vc-blame-tests--with-file
    (vc-blame)
    (vc-blame-tests--wait)
    (goto-char (point-min))
    (forward-line 3)
    (vc-blame-before)
    (let ((deadline (+ (float-time) 10)))
      (while (and (not (get-buffer (format "f.txt @ %s" (vc-change-short (vc-ops-tests--head root "HEAD^")))))
                  (< (float-time) deadline))
        (accept-process-output nil 0.05)))
    (with-current-buffer (format "f.txt @ %s" (vc-change-short (vc-ops-tests--head root "HEAD^")))
      (should (equal (buffer-string) "a\nb\nc\nf\ng\n"))
      (should vc-blame-mode)
      (vc-blame-tests--wait)
      (should (= (length (vc-blame-tests--headings)) 1))
      (should-error (vc-blame-before) :type 'user-error)
      (let ((buffer (current-buffer)))
        (vc-blame-quit)
        (should-not (buffer-live-p buffer))))))

(ert-deftest vc-blame-blames-a-modified-buffer-as-it-is ()
  "Lines added in the buffer, not saved, are not committed yet."
  (vc-blame-tests--with-file
    (goto-char (point-max))
    (insert "new\n")
    (vc-blame)
    (vc-blame-tests--wait)
    (let ((headings (vc-blame-tests--headings)))
      (should (= (length headings) 4))
      (should (string-match-p "not committed yet" (car (last headings)))))
    (goto-char (point-max))
    (forward-line -1)
    (should-error (vc-blame-copy-id) :type 'user-error)
    (vc-blame-quit)
    (should (buffer-modified-p))))

(ert-deftest vc-blame-annotates-where-nothing-blames ()
  "A file of a backend without blame is annotated instead."
  (vc-blame-tests--with-file
    (let ((annotated nil))
      (cl-letf (((symbol-function 'vc-find-backend-function) (lambda (_backend _fn) nil))
                ((symbol-function 'vc-annotate)
                 (lambda (_file _rev &optional _display-mode _buf _move-point-to _backend)
                   (interactive (list nil nil))
                   (setq annotated t))))
        (vc-blame))
      (should annotated)
      (should-not vc-blame-mode))))

(ert-deftest vc-blame-failing-to-start-leaves-the-buffer-as-it-was ()
  "A blame that cannot start leaves the buffer writable, without its
header, overlays, processes or their buffers."
  (vc-blame-tests--with-file
    (let ((buffers (buffer-list)) (processes (process-list)) (header header-line-format))
      (let ((vc-git-program (expand-file-name "no-such-git" vc-ops-tests--scratch)))
        (should-error (vc-blame)))
      (should-not vc-blame-mode)
      (should-not buffer-read-only)
      (should (equal header-line-format header))
      (should-not (vc-blame-tests--headings))
      (should (equal (process-list) processes))
      (should (equal (buffer-list) buffers)))))

(ert-deftest vc-blame-quit-while-starting-leaves-the-buffer-as-it-was ()
  "A quit while the buffer's text goes to git leaves the buffer writable,
without its header, overlays, processes or their buffers."
  (vc-blame-tests--with-file
    (goto-char (point-max))
    (insert "new\n")
    (let ((buffers (buffer-list)) (processes (process-list)) (header header-line-format))
      (cl-letf (((symbol-function 'process-send-region) (lambda (_process _start _end) (signal 'quit nil))))
        (should (eq (car (condition-case quit (progn (vc-blame) nil) (quit quit))) 'quit)))
      (should-not vc-blame-mode)
      (should-not buffer-read-only)
      (should (equal header-line-format header))
      (should-not (vc-blame-tests--headings))
      (should (equal (process-list) processes))
      (should (equal (buffer-list) buffers)))))

(ert-deftest vc-blame-blames-the-buffer-when-its-file-changed-on-disk ()
  "A file changed on disk under an unmodified buffer is blamed as the
buffer shows it: its lines keep their commits."
  (vc-blame-tests--with-file
    (vc-ops-tests--write root "f.txt" "agent\na\nb\nc\nd\ne\nf\ng\n")
    (set-file-times (expand-file-name "f.txt" root) (time-add nil 10))
    (should-not (verify-visited-file-modtime))
    (vc-blame)
    (vc-blame-tests--wait)
    (let ((headings (vc-blame-tests--headings)))
      (should (= (length headings) 3))
      (should-not (seq-some (lambda (h) (string-match-p "not committed" h)) headings)))))

(ert-deftest vc-blame-blames-a-narrowed-buffer-whole ()
  "A modified buffer narrowed to some lines is blamed whole."
  (vc-blame-tests--with-file
    (goto-char (point-max))
    (insert "new\n")
    (goto-char (point-min))
    (narrow-to-region (point) (pos-eol 2))
    (vc-blame)
    (vc-blame-tests--wait)
    (let ((headings (vc-blame-tests--headings)))
      (should (= (length headings) 4))
      (should (string-match-p "not committed yet" (car (last headings)))))))

(ert-deftest vc-blame-ends-when-the-buffer-is-made-writable ()
  "Making the buffer writable ends the blame, results still coming
dropped, the buffer left writable."
  (vc-blame-tests--with-file
    (vc-blame)
    (read-only-mode -1)
    (should-not vc-blame-mode)
    (should-not buffer-read-only)
    (vc-blame-tests--idle 1)
    (should-not (vc-blame-tests--headings))))

(ert-deftest vc-blame-ends-when-the-text-changes ()
  "A change to the text, read-only or not, ends the blame."
  (vc-blame-tests--with-file
    (vc-blame)
    (vc-blame-tests--wait)
    (let ((inhibit-read-only t)) (goto-char (point-min)) (insert "x\n"))
    (should-not vc-blame-mode)
    (should-not buffer-read-only)
    (should-not (vc-blame-tests--headings))))

(ert-deftest vc-blame-quit-drops-a-blame-before-still-read ()
  "Quitting while the file before a commit is still read opens nothing."
  (vc-blame-tests--with-file
    (vc-blame)
    (vc-blame-tests--wait)
    (goto-char (point-min))
    (forward-line 3)
    (let ((buffers (buffer-list)))
      (vc-blame-before)
      (should vc-blame--reading)
      (vc-blame-quit)
      (should-not vc-blame--reading)
      (vc-blame-tests--idle 1)
      (should (seq-set-equal-p (buffer-list) buffers)))))

(provide 'vc-blame-tests)
;;; vc-blame-tests.el ends here
