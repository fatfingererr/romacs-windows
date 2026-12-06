;;; vc-rebase-tests.el --- Interactive rebase planned in a buffer  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; The plan's pure functions on rows of the tests' own, then the plan
;; buffer against real repositories made under a scratch directory,
;; HOME and the global git configuration pointing there.

(require 'ert)
(require 'cl-lib)
(require 'vc-git)
(require 'vc-ops)
(require 'vc-rebase)
(require 'vc-log-graph)

;;;; The plan

(defun vc-rebase-tests--row (id subject &optional action)
  "A row of commit ID with SUBJECT, ACTION (default pick)."
  (list :action (or action 'pick) :id id :subject subject :message (concat subject "\n\nbody of " id)))

(defun vc-rebase-tests--ids (rows)
  "ROWS' ids and actions."
  (mapcar (lambda (r) (list (plist-get r :id) (plist-get r :action))) rows))

(ert-deftest vc-rebase-arranges-fixups-under-their-commits ()
  (let ((rows (list (vc-rebase-tests--row "a1b2c3" "one")
                    (vc-rebase-tests--row "b2" "two")
                    (vc-rebase-tests--row "c3" "fixup! one")
                    (vc-rebase-tests--row "d4" "squash! two")
                    (vc-rebase-tests--row "e5" "fixup! fixup! one")
                    (vc-rebase-tests--row "f6" "fixup! a1b2")
                    (vc-rebase-tests--row "g7" "fixup! nothing here"))))
    (should (equal (vc-rebase-tests--ids (vc-rebase-arrange rows))
                   '(("a1b2c3" pick) ("c3" fixup) ("e5" fixup) ("f6" fixup) ("b2" pick) ("d4" squash) ("g7" pick))))))

(ert-deftest vc-rebase-plans-the-backend-s-todo ()
  (let* ((one (vc-rebase-tests--row "a1" "one" 'reword))
         (rows (list (plist-put one :text "One, reworded")
                     (vc-rebase-tests--row "b2" "two" 'drop)
                     (vc-rebase-tests--row "c3" "three")
                     (vc-rebase-tests--row "d4" "squash! three" 'squash)
                     (vc-rebase-tests--row "e5" "five" 'edit)
                     (vc-rebase-tests--row "f6" "six" 'fixup))))
    ;; The squash group's message is missing: it is asked first.
    (should (equal (plist-get (vc-rebase-missing-message rows) :id) "c3"))
    (should (equal (vc-rebase-draft rows (nth 2 rows)) "three\n\nbody of c3\n\nbody of d4"))
    (setf (nth 2 rows) (plist-put (copy-sequence (nth 2 rows)) :text "Three and four"))
    (should-not (vc-rebase-missing-message rows))
    (should (equal (vc-rebase-todo rows)
                   '((pick "a1") (message "One, reworded" "a1") (drop "b2") (pick "c3") (fixup "d4")
                     (message "Three and four" "c3") (edit "e5") (fixup "f6"))))
    (should-error (vc-rebase-todo (list (vc-rebase-tests--row "a1" "one" 'drop) (vc-rebase-tests--row "b2" "two" 'fixup)))
                  :type 'user-error)
    (should (equal (vc-rebase-tests--ids (vc-rebase-move rows 0 -1)) (vc-rebase-tests--ids rows)))
    (should (equal (mapcar #'car (vc-rebase-tests--ids (vc-rebase-move rows 1 2))) '("a1" "c3" "d4" "b2" "e5" "f6")))))

(ert-deftest vc-rebase-git-todo-text-and-commits ()
  (let ((vc-git-program "git"))
    (should (equal (vc-git-rebase-todo-text '((pick "a1") (message "m" "a1") (drop "b2") (fixup "c3") (edit "d4"))
                                            '(("/x/a b" . "/x/expect-1")))
                   (concat "pick a1\n"
                           "exec if [ \"$(git log -1 --date=raw --format\\=\\%an\\%n\\%ae\\%n\\%ad\\%n\\%B HEAD)\""
                           " = \"$(cat /x/expect-1)\" ]; then git commit --amend --only --allow-empty --quiet"
                           " --file=/x/a\\ b; else echo New\\ message\\ of\\ a1\\ left\\ out\\:\\ HEAD\\ is\\ not\\ its\\ commit; fi\n"
                           "drop b2\nfixup c3\nedit d4\n"))))
  (should (equal (vc-git-rebase-parse-commits "a1\0p0\0one\n\nbody\n\0b2\0p1 p2\0two\n\0")
                 '((:id "a1" :subject "one" :message "one\n\nbody" :merge nil)
                   (:id "b2" :subject "two" :message "two" :merge t))))
  (should (equal (vc-git-rebase-parse-ends "b0\nh1\nh1\nrefs/heads/feat\n")
                 '(:head "h1" :branch "feat" :base "b0" :target "h1")))
  (should-not (plist-get (vc-git-rebase-parse-ends "b0\nh1\nh1\nHEAD\n") :branch)))

(ert-deftest vc-rebase-lines-name-commands-only ()
  (with-temp-buffer
    (vc-rebase-mode)
    (cl-letf (((symbol-function 'window-width) (lambda (&rest _) 200)))
      (let ((hints (substring-no-properties (vc-rebase--hints))))
        (should (string-match-p "c pick" hints))
        (should (string-match-p "M-\\(?:p\\|<up>\\) up" hints))
        (should (string-match-p "C-c C-c rewrite" hints))))
    ;; A narrow window keeps submit and quit, and no hint cut in half.
    (cl-letf (((symbol-function 'window-width) (lambda (&rest _) 40)))
      (let ((hints (substring-no-properties (vc-rebase--hints))))
        (should (string-match-p "\\`.*rewrite · .*cancel" hints))
        (should (<= (string-width hints) 40))
        (should (string-match-p "\\(?:rewrite\\|cancel\\|pick\\|reword\\|squash\\)\\'" hints)))))
  (should (string-match-p "\\`fixup  a1 ↳ two" (vc-rebase-line (list :id "a1" :subject "two" :action 'fixup))))
  (let ((dropped (vc-rebase-line (list :id "a1" :subject "two" :action 'drop))))
    (should (equal (substring-no-properties dropped) "drop   a1 two"))
    (should (memq 'vc-rebase-drop (ensure-list (get-text-property 10 'face dropped)))))
  (should (string-match-p "New words" (vc-rebase-line (list :id "a1" :subject "two" :action 'reword) "New words\n\nbody"))))

;;;; Against a repository

(defvar vc-rebase-tests--scratch nil "The scratch directory of the test running.")

(defmacro vc-rebase-tests--with-repo (&rest body)
  "BODY in `root', a repository on main: a base commit, then c1 to c4,
each adding its own file.  `base' is the base's id."
  (declare (indent 0))
  `(let* ((scratch (file-name-as-directory (file-truename (make-temp-file "vc-rebase-" t))))
          (vc-rebase-tests--scratch scratch)
          (root (file-name-as-directory (expand-file-name "repo" scratch)))
          (process-environment
           (append (list (concat "HOME=" scratch)
                         (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" scratch))
                         "GIT_CONFIG_NOSYSTEM=1")
                   process-environment))
          (before (buffer-list)))
     (unwind-protect
         (save-window-excursion
           (make-directory root)
           (vc-rebase-tests--git root "init" "-q" "-b" "main")
           (vc-rebase-tests--git root "config" "user.name" "t")
           (vc-rebase-tests--git root "config" "user.email" "t@t")
           (vc-rebase-tests--git root "config" "commit.gpgsign" "false")
           (vc-rebase-tests--commit root "base.txt" "base\n" "base")
           (let ((base (vc-rebase-tests--git root "rev-parse" "HEAD"))
                 (default-directory root))
             (ignore base)
             (dotimes (i 4)
               (vc-rebase-tests--commit root (format "f%d.txt" (1+ i)) "x\n" (format "c%d" (1+ i))))
             ,@body))
       (clrhash vc-ops--running)
       (dolist (buffer (buffer-list))
         (unless (or (memq buffer before) (not (buffer-live-p buffer)))
           (with-current-buffer buffer (set-buffer-modified-p nil))
           (let ((kill-buffer-query-functions nil)) (kill-buffer buffer))))
       (delete-directory scratch t))))

(defun vc-rebase-tests--git (root &rest args)
  "Run git ARGS in ROOT; return its output trimmed, or fail the test."
  (with-temp-buffer
    (let ((default-directory root))
      (unless (zerop (apply #'call-process "git" nil t nil args))
        (ert-fail (format "git %S: %s" args (buffer-string))))
      (string-trim (buffer-string)))))

(defun vc-rebase-tests--commit (root file text message)
  "Write TEXT to FILE in ROOT and commit it with MESSAGE."
  (write-region text nil (expand-file-name file root) nil 'silent)
  (vc-rebase-tests--git root "add" file)
  (vc-rebase-tests--git root "commit" "-q" "-m" message))

(defun vc-rebase-tests--subjects (root base)
  "The subjects of ROOT's commits after BASE, oldest first."
  (split-string (vc-rebase-tests--git root "log" "--reverse" "--format=%s" (concat base "..HEAD")) "\n" t))

(defun vc-rebase-tests--plan (root base &optional target)
  "Open the plan of ROOT's commits after BASE, ending at TARGET; return its
buffer, or nil once the echo area says why not."
  (let ((name (format "*rebase: %s*" (abbreviate-file-name (directory-file-name root))))
        (deadline (+ (float-time) 20))
        (said nil))
    (when (get-buffer name) (kill-buffer name))
    (cl-letf (((symbol-function 'message) (lambda (format &rest _) (setq said format))))
      (vc-rebase-interactive base target)
      (while (and (not (get-buffer name)) (not said) (< (float-time) deadline)) (accept-process-output nil 0.05)))
    (get-buffer name)))

(defun vc-rebase-tests--message-text ()
  "The text of the message buffer shown."
  (let ((buffer (seq-find (lambda (b) (string-prefix-p "*rebase message: " (buffer-name b))) (buffer-list))))
    (should buffer)
    (with-current-buffer buffer (buffer-string))))

(defun vc-rebase-tests--output (root)
  "The text of the buffer showing ROOT's failed operation's output."
  (with-current-buffer (format "*vc-ops: %s*" (abbreviate-file-name (directory-file-name root))) (buffer-string)))

(defun vc-rebase-tests--goto (subject)
  "Put point on the plan's row of SUBJECT."
  (vc-rebase--goto (cl-position subject vc-rebase--rows :key (lambda (r) (plist-get r :subject)) :test #'equal)))

(defvar vc-rebase-tests--said nil "What the last `vc-rebase-tests--run' said in the echo area.")

(defun vc-rebase-tests--run (command &rest args)
  "Call COMMAND with ARGS, wait until no operation runs here; return what
the echo area said last."
  (should (string-prefix-p vc-rebase-tests--scratch (vc-ops-root)))
  (let ((root (vc-ops-root)) (deadline (+ (float-time) 30)))
    (setq vc-rebase-tests--said nil)
    (cl-letf (((symbol-function 'message)
               (lambda (format &rest args) (when format (setq vc-rebase-tests--said (apply #'format-message format args))))))
      (apply command args)
      (while (and (vc-ops-busy-p root) (< (float-time) deadline)) (accept-process-output nil 0.05)))
    (should-not (vc-ops-busy-p root))
    vc-rebase-tests--said))

(defun vc-rebase-tests--keep-message (text)
  "In the message buffer shown, write TEXT and keep it, as its command does."
  (let ((buffer (seq-find (lambda (b) (string-prefix-p "*rebase message: " (buffer-name b))) (buffer-list))))
    (should buffer)
    (with-current-buffer buffer
      (erase-buffer)
      (insert text)
      (log-edit-done))))

(ert-deftest vc-rebase-reorders-and-drops ()
  (vc-rebase-tests--with-repo
    (with-current-buffer (vc-rebase-tests--plan root base)
      (should (equal (mapcar (lambda (r) (plist-get r :subject)) vc-rebase--rows) '("c1" "c2" "c3" "c4")))
      (vc-rebase-tests--goto "c3")
      (vc-rebase-move-up)
      (vc-rebase-move-up)
      (vc-rebase-tests--goto "c2")
      (vc-rebase-drop)
      (should (equal (vc-rebase-tests--run #'vc-rebase-submit) "Rebased")))
    (should (equal (vc-rebase-tests--subjects root base) '("c3" "c1" "c4")))
    (should-not (file-exists-p (expand-file-name "f2.txt" root)))))

(ert-deftest vc-rebase-squashes-and-rewords-with-messages-written-first ()
  (vc-rebase-tests--with-repo
    (with-current-buffer (vc-rebase-tests--plan root base)
      (vc-rebase-tests--goto "c1")
      (vc-rebase-reword)
      (vc-rebase-tests--goto "c3")
      (vc-rebase-squash)
      (vc-rebase-tests--goto "c4")
      (vc-rebase-fixup)
      (let ((plan (current-buffer)))
        ;; Each message asked in turn, the plan run after the last.
        (vc-rebase-submit)
        (should (equal (vc-rebase-tests--message-text) "c1"))
        (vc-rebase-tests--keep-message "First, reworded\n\nWith a body.")
        ;; A squash's draft: its commit's message and the squashed one's.
        (should (equal (vc-rebase-tests--message-text) "c2\n\nc3"))
        (should (equal (vc-rebase-tests--run #'vc-rebase-tests--keep-message "Second and third") "Rebased"))
        (should-not (buffer-live-p plan))))
    (should (equal (vc-rebase-tests--subjects root base) '("First, reworded" "Second and third")))
    (should (equal (vc-rebase-tests--git root "log" "-1" "--format=%B" "HEAD~1") "First, reworded\n\nWith a body."))
    (should (equal (vc-rebase-tests--git root "show" "--format=" "--name-only" "HEAD") "f2.txt\nf3.txt\nf4.txt"))))

(ert-deftest vc-rebase-folds-fixups-made-for-earlier-commits ()
  (vc-rebase-tests--with-repo
    (vc-rebase-tests--commit root "f1.txt" "fixed\n" "fixup! c1")
    (with-current-buffer (vc-rebase-tests--plan root base)
      (should (equal (vc-rebase-tests--ids vc-rebase--rows)
                     (list (list (plist-get (nth 0 vc-rebase--rows) :id) 'pick)
                           (list (plist-get (nth 1 vc-rebase--rows) :id) 'fixup)
                           (list (plist-get (nth 2 vc-rebase--rows) :id) 'pick)
                           (list (plist-get (nth 3 vc-rebase--rows) :id) 'pick)
                           (list (plist-get (nth 4 vc-rebase--rows) :id) 'pick))))
      (should (equal (plist-get (nth 1 vc-rebase--rows) :subject) "fixup! c1"))
      (vc-rebase-tests--run #'vc-rebase-submit))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c2" "c3" "c4")))
    (should (equal (vc-rebase-tests--git root "show" "HEAD~3:f1.txt") "fixed"))))

(ert-deftest vc-rebase-reword-survives-a-conflict-and-continue ()
  (vc-rebase-tests--with-repo
    (vc-rebase-tests--commit root "f2.txt" "x\ny\n" "c5 edits f2")
    (with-current-buffer (vc-rebase-tests--plan root base)
      ;; Without c2, c5's edit of f2.txt conflicts.
      (vc-rebase-tests--goto "c2")
      (vc-rebase-drop)
      (vc-rebase-tests--goto "c5 edits f2")
      (vc-rebase-reword)
      (vc-rebase-submit)
      (should (string-prefix-p "Not rebased"
                               (vc-rebase-tests--run #'vc-rebase-tests--keep-message "c5, reworded"))))
    (should (eq (vc-ops-operation root) 'rebase))
    (write-region "x\ny\n" nil (expand-file-name "f2.txt" root) nil 'silent)
    (vc-rebase-tests--git root "add" "f2.txt")
    (should-not (string-prefix-p "Not " (vc-rebase-tests--run #'vc-ops-continue)))
    (should-not (vc-ops-operation root))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c3" "c4" "c5, reworded")))))

(ert-deftest vc-rebase-skip-never-moves-a-message-to-a-neighbour ()
  (vc-rebase-tests--with-repo
    (vc-rebase-tests--commit root "f2.txt" "x\ny\n" "c5 edits f2")
    (with-current-buffer (vc-rebase-tests--plan root base)
      (vc-rebase-tests--goto "c2")
      (vc-rebase-drop)
      (vc-rebase-tests--goto "c5 edits f2")
      (vc-rebase-reword)
      (vc-rebase-submit)
      (should (string-prefix-p "Not rebased" (vc-rebase-tests--run #'vc-rebase-tests--keep-message "c5, reworded"))))
    (should (eq (vc-ops-operation root) 'rebase))
    ;; Skipped: its message was c5's alone; c4 keeps its own.
    (should-not (string-prefix-p "Not " (vc-rebase-tests--run #'vc-ops-skip)))
    (should-not (vc-ops-operation root))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c3" "c4")))))

(ert-deftest vc-rebase-refuses-merges ()
  (vc-rebase-tests--with-repo
    (vc-rebase-tests--git root "checkout" "-q" "-b" "side" "HEAD~1")
    (vc-rebase-tests--commit root "side.txt" "s\n" "side")
    (vc-rebase-tests--git root "checkout" "-q" "main")
    (vc-rebase-tests--git root "merge" "-q" "--no-ff" "-m" "merge side" "side")
    (let ((said nil))
      (cl-letf (((symbol-function 'message) (lambda (format &rest args) (setq said (apply #'format-message format args)))))
        (vc-rebase-interactive base)
        (let ((deadline (+ (float-time) 20)))
          (while (and (not said) (< (float-time) deadline)) (accept-process-output nil 0.05))))
      (should (string-match-p "contain merges; not supported yet" said))
      (should-not (get-buffer (format "*rebase: %s*" (abbreviate-file-name (directory-file-name root))))))))

(ert-deftest vc-rebase-keeps-its-base-and-branch ()
  (vc-rebase-tests--with-repo
    (vc-rebase-tests--git root "branch" "from" "HEAD~2")
    (with-current-buffer (vc-rebase-tests--plan root "from")
      (should (equal (mapcar (lambda (r) (plist-get r :subject)) vc-rebase--rows) '("c3" "c4")))
      ;; The base's name moves on: the plan keeps the commit it named.
      (vc-rebase-tests--git root "branch" "-f" "from" "HEAD~3")
      (vc-rebase-tests--goto "c4")
      (vc-rebase-drop)
      (should (equal (vc-rebase-tests--run #'vc-rebase-submit) "Rebased")))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c2" "c3")))
    ;; Another branch out at the same commit: refused, nothing moves.
    (with-current-buffer (vc-rebase-tests--plan root base)
      (vc-rebase-tests--git root "checkout" "-q" "-b" "other")
      (vc-rebase-tests--goto "c1")
      (vc-rebase-drop)
      (should (string-prefix-p "Not rebased" (vc-rebase-tests--run #'vc-rebase-submit)))
      (should (string-match-p "HEAD moved since: .* on other" (vc-rebase-tests--output root))))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c2" "c3")))
    (should (equal (vc-rebase-tests--git root "rev-parse" "main") (vc-rebase-tests--git root "rev-parse" "other")))))

(ert-deftest vc-rebase-stops-at-an-edit ()
  (vc-rebase-tests--with-repo
    (with-current-buffer (vc-rebase-tests--plan root base)
      (vc-rebase-tests--goto "c2")
      (vc-rebase-edit)
      (should (string-match-p "\\`Rebased up to the commit to edit" (vc-rebase-tests--run #'vc-rebase-submit))))
    (should (eq (vc-ops-operation root) 'rebase))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c2")))
    (should-not (string-prefix-p "Not " (vc-rebase-tests--run #'vc-ops-continue)))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c2" "c3" "c4")))))

(ert-deftest vc-rebase-picks-moves-shows-messages-and-quits ()
  (vc-rebase-tests--with-repo
    (with-current-buffer (vc-rebase-tests--plan root base)
      ;; Dropped, then picked again; c1 moved down past c2.
      (vc-rebase-tests--goto "c1")
      (vc-rebase-drop)
      (vc-rebase-tests--goto "c1")
      (vc-rebase-pick)
      (should (eq (plist-get (nth 0 vc-rebase--rows) :action) 'pick))
      (vc-rebase-tests--goto "c1")
      (vc-rebase-move-down)
      (should (equal (plist-get (vc-rebase--row) :subject) "c1"))
      ;; RET: the commit's change.
      (let ((view (save-window-excursion (vc-rebase-show))))
        (should (string-match-p "\\`\\*change: [0-9a-f]\\{7\\} c1 " (buffer-name view)))
        (with-current-buffer view
          (let ((deadline (+ (float-time) 20)))
            (while (and (vc-change-busy-p) (< (float-time) deadline)) (accept-process-output nil 0.05)))
          (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :file)) (romacs-sections-roots))
                         '("f1.txt")))))
      ;; A message on a kept commit rewords it; the plan shows and runs it.
      (vc-rebase-tests--goto "c4")
      (let ((plan (current-buffer)))
        (vc-rebase-message)
        (vc-rebase-tests--keep-message "c4, said better")
        (with-current-buffer plan
          (should (eq (plist-get (car (last vc-rebase--rows)) :action) 'reword))
          (should (string-match-p "c4, said better" (buffer-string)))
          (should (equal (vc-rebase-tests--run #'vc-rebase-submit) "Rebased")))))
    (should (equal (vc-rebase-tests--subjects root base) '("c2" "c1" "c3" "c4, said better")))
    ;; Quit: nothing rewritten.
    (let ((head (vc-rebase-tests--git root "rev-parse" "HEAD"))
          (plan (vc-rebase-tests--plan root base)))
      (with-current-buffer plan
        (vc-rebase-tests--goto "c3")
        (vc-rebase-drop)
        (set-window-buffer (selected-window) plan)
        (vc-rebase-quit))
      (should-not (buffer-live-p plan))
      (should (equal (vc-rebase-tests--git root "rev-parse" "HEAD") head)))))

(ert-deftest vc-rebase-shows-a-message-only-where-it-is-taken ()
  (let* ((rows (list (list :id "a1" :subject "one" :action 'reword :text "One, new")
                     (list :id "b2" :subject "two" :action 'pick))))
    (should (equal (vc-rebase--taken-text rows (car rows)) "One, new"))
    ;; Back to pick: its message is dropped from the plan and the line.
    (setf (car rows) (plist-put (car rows) :action 'pick))
    (should-not (vc-rebase--taken-text rows (car rows)))
    (should (equal (vc-rebase-todo rows) '((pick "a1") (pick "b2"))))))

(ert-deftest vc-rebase-refuses-once-head-moved ()
  (vc-rebase-tests--with-repo
    (with-current-buffer (vc-rebase-tests--plan root base)
      (vc-rebase-tests--commit root "late.txt" "late\n" "late")
      (vc-rebase-tests--goto "c1")
      (vc-rebase-drop)
      (should (string-prefix-p "Not rebased" (vc-rebase-tests--run #'vc-rebase-submit)))
      (should (string-match-p "HEAD moved" (vc-rebase-tests--output root)))
      (should (buffer-live-p (current-buffer))))
    (should (equal (vc-rebase-tests--subjects root base) '("c1" "c2" "c3" "c4" "late")))))

(ert-deftest vc-rebase-opens-from-the-log-at-the-commit-or-marked-range ()
  (vc-rebase-tests--with-repo
    (let ((c2 (vc-rebase-tests--git root "rev-parse" "HEAD~2"))
          (log (vc-log-graph-show root nil "head")))
      (set-window-buffer (selected-window) log)
      (let ((deadline (+ (float-time) 20)))
        (with-current-buffer log
          (while (and (< (float-time) deadline)
                      (or (not (vc-log-graph--feed-done vc-log-graph--feed)) (not (romacs-list-goto c2))))
            (accept-process-output nil 0.05)
            (romacs-list-rows-grow))))
      (with-current-buffer log
        (should (romacs-list-goto c2))
        ;; The commit at point is the base: the commits after it.
        (with-current-buffer (vc-rebase-tests--plan root c2)
          (should (equal (mapcar (lambda (r) (plist-get r :subject)) vc-rebase--rows) '("c3" "c4"))))
        (should (equal (vc-rebase--read) (list c2 nil)))
        ;; A marked range ends at HEAD, or is refused.
        (vc-log-graph-mark)
        (should (romacs-list-goto (vc-rebase-tests--git root "rev-parse" "HEAD")))
        (should (equal (vc-rebase--read) (list c2 (vc-rebase-tests--git root "rev-parse" "HEAD"))))
        (should-not (vc-rebase-tests--plan root base c2))
        (should (where-is-internal #'vc-rebase-interactive (list vc-ops-rebase-map) t))))
    ;; A base outside HEAD's history: refused.
    (vc-rebase-tests--git root "checkout" "-q" "-b" "side" "HEAD~2")
    (vc-rebase-tests--commit root "side.txt" "s\n" "side")
    (should-not (vc-rebase-tests--plan root (vc-rebase-tests--git root "rev-parse" "main")))))

(provide 'vc-rebase-tests)
;;; vc-rebase-tests.el ends here
