;;; vc-status-tests.el --- Status buffers  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'ert)
(require 'cl-lib)
(require 'vc-status)
(require 'vc-git)

(defmacro vc-status-tests--with-repo (&rest body)
  "BODY with `root', a repository of one commit (a.txt of ten lines,
b.txt), git configured only there; buffers made are killed after."
  (declare (indent 0))
  `(let* ((scratch (make-temp-file "vc-status-" t))
          (root (file-name-as-directory (expand-file-name "repo" scratch)))
          (process-environment
           (append (list (concat "HOME=" scratch)
                         (concat "GIT_CONFIG_GLOBAL=" (expand-file-name "gitconfig" scratch))
                         "GIT_CONFIG_NOSYSTEM=1")
                   process-environment))
          (delete-by-moving-to-trash nil)
          (transient-mark-mode t)
          (before (buffer-list)))
     (unwind-protect
         (save-window-excursion
           (make-directory root)
           (vc-status-tests--git root "init" "-q" "-b" "main")
           (vc-status-tests--git root "config" "user.name" "t")
           (vc-status-tests--git root "config" "user.email" "t@t")
           (vc-status-tests--git root "config" "commit.gpgsign" "false")
           (vc-status-tests--write root "a.txt" "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n")
           (vc-status-tests--write root "b.txt" "bee\n")
           (vc-status-tests--git root "add" "a.txt" "b.txt")
           (vc-status-tests--git root "commit" "-q" "-m" "one")
           ,@body)
       (dolist (buffer (buffer-list))
         (unless (or (memq buffer before) (not (buffer-live-p buffer)))
           (with-current-buffer buffer (set-buffer-modified-p nil))
           (kill-buffer buffer)))
       (delete-directory scratch t))))

(defun vc-status-tests--git (root &rest args)
  "Run git ARGS in ROOT and return its output."
  (with-temp-buffer
    (let ((default-directory root))
      (should (zerop (apply #'call-process "git" nil t nil args)))
      (buffer-string))))

(defun vc-status-tests--write (root file text)
  "Write TEXT to FILE in ROOT."
  (write-region text nil (expand-file-name file root) nil 'silent))

(defun vc-status-tests--read (root file)
  "FILE's text in ROOT."
  (with-temp-buffer (insert-file-contents (expand-file-name file root)) (buffer-string)))

(defun vc-status-tests--settle (&optional buffer)
  "Wait until the status BUFFER (default this one) has its answers."
  (let ((buffer (or buffer (current-buffer))) (deadline (+ (float-time) 20)))
    (while (and (vc-change-busy-p buffer) (< (float-time) deadline))
      (accept-process-output nil 0.05))
    (should-not (vc-change-busy-p buffer))))

(defun vc-status-tests--open (root)
  "ROOT's status buffer, its status read."
  (let ((buffer (vc-status root)))
    (vc-status-tests--settle buffer)
    (set-buffer buffer)
    buffer))

(defun vc-status-tests--do (command)
  "Run COMMAND here, saying yes, and wait for its refresh; return the
refusal's text, or nil."
  (let ((generation vc-change--generation) (buffer (current-buffer)) (refused nil))
    (cl-letf (((symbol-function 'y-or-n-p) (lambda (&rest _) t))
              ((symbol-function 'message)
               (lambda (format &rest args)
                 (let ((text (apply #'format-message format args)))
                   (when (string-prefix-p "Not " text) (setq refused text))))))
      (call-interactively command)
      (let ((deadline (+ (float-time) 20)))
        (while (and (= generation (buffer-local-value 'vc-change--generation buffer)) (not refused)
                    (< (float-time) deadline))
          (accept-process-output nil 0.05))))
    (vc-status-tests--settle buffer)
    refused))

(defun vc-status-tests--section (kind)
  "The top section KIND, or nil."
  (vc-status--find kind))

(defun vc-status-tests--file (kind name)
  "The file NAME's section under section KIND."
  (seq-find (lambda (s) (equal (plist-get (romacs-section-data s) :file) name))
            (romacs-section-children (or (vc-status-tests--section kind) (error "No section %s" kind)))))

(defun vc-status-tests--expand (kind name)
  "Unfold file NAME of section KIND, wait for its patch, and return it."
  (let ((file (vc-status-tests--file kind name)))
    (romacs-sections-expand file)
    (vc-status-tests--settle)
    file))

(defun vc-status-tests--goto-line (file text)
  "Put point on the line TEXT of FILE's patch."
  (goto-char (romacs-section-start file))
  (re-search-forward (concat "^" (regexp-quote text) "$") (romacs-section-end file))
  (forward-line 0))

(defun vc-status-tests--staged (root)
  "The staged diff of ROOT, without its header lines."
  (string-join (seq-filter (lambda (l) (string-match-p "\\`[-+ ]" l))
                           (seq-remove (lambda (l) (string-match-p "\\`\\(---\\|\\+\\+\\+\\) " l))
                                       (split-string (vc-status-tests--git root "diff" "--cached") "\n" t)))
               "\n"))

(ert-deftest vc-status-shows-the-sections ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "a.txt" "1\n2\nthree\n4\n5\n6\n7\n8\n9\n10\n")
    (vc-status-tests--git root "add" "a.txt")
    (vc-status-tests--write root "b.txt" "bee\nhive\n")
    (vc-status-tests--write root "c.txt" "sea\n")
    (vc-status-tests--open root)
    (should (derived-mode-p 'vc-status-mode))
    (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :kind)) (romacs-sections-roots))
                   '(untracked unstaged staged)))
    (let ((text (buffer-substring-no-properties (point-min) (point-max))))
      (should (string-match-p "main  [[:xdigit:]]\\{7\\} one" text))
      (should (string-match-p "^Untracked 1$" text))
      (should (string-match-p "c\\.txt" text)))
    (should (equal (plist-get (romacs-section-data (vc-status-tests--file 'staged "a.txt")) :status) 'modified))
    ;; A staged file's patch is HEAD's to the index's.
    (vc-status-tests--expand 'staged "a.txt")
    (should (string-match-p "^\\+three$" (buffer-substring-no-properties (point-min) (point-max))))))

(ert-deftest vc-status-stages-and-unstages-files ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "b.txt" "bee\nhive\n")
    (vc-status-tests--write root "c.txt" "sea\n")
    (vc-status-tests--open root)
    (goto-char (romacs-section-start (vc-status-tests--file 'unstaged "b.txt")))
    (should-not (vc-status-tests--do #'vc-status-stage))
    (should (equal (vc-status-tests--git root "diff" "--cached" "--name-only") "b.txt\n"))
    (should (vc-status-tests--file 'staged "b.txt"))
    (should-not (vc-status-tests--section 'unstaged))
    ;; Untracked: staged as a new file.
    (goto-char (romacs-section-start (vc-status-tests--file 'untracked "c.txt")))
    (should-not (vc-status-tests--do #'vc-status-stage))
    (should (equal (vc-status-tests--git root "diff" "--cached" "--name-only") "b.txt\nc.txt\n"))
    (goto-char (romacs-section-start (vc-status-tests--file 'staged "c.txt")))
    (should-not (vc-status-tests--do #'vc-status-unstage))
    (should (vc-status-tests--file 'untracked "c.txt"))
    (should-not (vc-status-tests--do #'vc-status-unstage-all))
    (should (equal (vc-status-tests--git root "diff" "--cached" "--name-only") ""))
    (should-not (vc-status-tests--do #'vc-status-stage-all))
    (should (equal (vc-status-tests--git root "diff" "--cached" "--name-only") "b.txt\n"))
    ;; With the prefix argument, the untracked files too.
    (let ((current-prefix-arg '(4)))
      (should-not (vc-status-tests--do #'vc-status-stage-all)))
    (should (equal (vc-status-tests--git root "diff" "--cached" "--name-only") "b.txt\nc.txt\n"))))

(ert-deftest vc-status-stages-hunks-and-lines ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "a.txt" "ONE\n2\n3\n4\n5\n6\n7\n8\n9\nTEN\nELEVEN\n")
    (vc-status-tests--open root)
    (let ((file (vc-status-tests--expand 'unstaged "a.txt")))
      (should (= (length (romacs-section-children file))  2))
      ;; The second hunk alone.
      (vc-status-tests--goto-line file "+TEN")
      (should-not (vc-status-tests--do #'vc-status-stage)))
    (should (equal (vc-status-tests--staged root) " 7\n 8\n 9\n-10\n+TEN\n+ELEVEN"))
    ;; Unstage only the line ELEVEN of it, by the region.
    (let ((file (vc-status-tests--expand 'staged "a.txt")))
      (vc-status-tests--goto-line file "+ELEVEN")
      (set-mark (point))
      (forward-line 1)
      (activate-mark)
      (should-not (vc-status-tests--do #'vc-status-unstage)))
    (should (equal (vc-status-tests--staged root) " 7\n 8\n 9\n-10\n+TEN"))
    ;; Stage the region's line of the first hunk: its removed line only.
    (let ((file (vc-status-tests--expand 'unstaged "a.txt")))
      (vc-status-tests--goto-line file "-1")
      (set-mark (point))
      (end-of-line)
      (activate-mark)
      (should-not (vc-status-tests--do #'vc-status-stage)))
    (should (string-prefix-p "-1\n 2\n" (vc-status-tests--staged root)))
    (should (equal (vc-status-tests--read root "a.txt") "ONE\n2\n3\n4\n5\n6\n7\n8\n9\nTEN\nELEVEN\n"))))

(ert-deftest vc-status-discards ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "a.txt" "ONE\n2\n3\n4\n5\n6\n7\n8\n9\nTEN\n")
    (vc-status-tests--write root "b.txt" "bee\nhive\n")
    (vc-status-tests--write root "c.txt" "sea\n")
    (vc-status-tests--open root)
    ;; A hunk.
    (let ((file (vc-status-tests--expand 'unstaged "a.txt")))
      (vc-status-tests--goto-line file "+TEN")
      (should-not (vc-status-tests--do #'vc-status-discard)))
    (should (equal (vc-status-tests--read root "a.txt") "ONE\n2\n3\n4\n5\n6\n7\n8\n9\n10\n"))
    ;; A file.
    (goto-char (romacs-section-start (vc-status-tests--file 'unstaged "b.txt")))
    (should-not (vc-status-tests--do #'vc-status-discard))
    (should (equal (vc-status-tests--read root "b.txt") "bee\n"))
    ;; An untracked file is deleted.
    (goto-char (romacs-section-start (vc-status-tests--file 'untracked "c.txt")))
    (should-not (vc-status-tests--do #'vc-status-discard))
    (should-not (file-exists-p (expand-file-name "c.txt" root)))
    ;; A staged hunk leaves the index and the file both.
    (vc-status-tests--git root "add" "a.txt")
    (vc-status-tests--do #'vc-status-refresh)
    (let ((file (vc-status-tests--expand 'staged "a.txt")))
      (vc-status-tests--goto-line file "+ONE")
      (should-not (vc-status-tests--do #'vc-status-discard)))
    (should (equal (vc-status-tests--read root "a.txt") "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n"))
    (should (equal (vc-status-tests--git root "status" "--porcelain") ""))))

(ert-deftest vc-status-discard-refused-when-the-file-moved-on ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "b.txt" "bee\nhive\n")
    (vc-status-tests--open root)
    (vc-status-tests--write root "b.txt" "something else entirely\n")
    (goto-char (romacs-section-start (vc-status-tests--file 'unstaged "b.txt")))
    (should-error (vc-status-tests--do #'vc-status-discard) :type 'user-error)
    (should (equal (vc-status-tests--read root "b.txt") "something else entirely\n"))))

(ert-deftest vc-status-shows-conflicts ()
  (vc-status-tests--with-repo
    (vc-status-tests--git root "checkout" "-q" "-b" "other")
    (vc-status-tests--write root "b.txt" "other\n")
    (vc-status-tests--git root "commit" "-q" "-am" "other")
    (vc-status-tests--git root "checkout" "-q" "main")
    (vc-status-tests--write root "b.txt" "main\n")
    (vc-status-tests--git root "commit" "-q" "-am" "main")
    (with-temp-buffer (let ((default-directory root)) (call-process "git" nil t nil "merge" "-q" "other")))
    (vc-status-tests--open root)
    (should (vc-status-tests--file 'conflict "b.txt"))
    (should (string-match-p "Merge in progress" (buffer-substring-no-properties (point-min) (point-max))))
    ;; Its patch shows the markers, against HEAD.
    (vc-status-tests--expand 'conflict "b.txt")
    (should (string-match-p "^\\+<<<<<<< " (buffer-substring-no-properties (point-min) (point-max))))
    ;; Staging it marks it resolved.
    (goto-char (romacs-section-start (vc-status-tests--file 'conflict "b.txt")))
    (should-not (vc-status-tests--do #'vc-status-stage))
    (should-not (vc-status-tests--section 'conflict))))

(defun vc-status-tests--commit-done (status)
  "Wait for the commit STATUS started, ended by its refresh."
  (with-current-buffer status
    (let ((generation vc-change--generation) (deadline (+ (float-time) 20)))
      (while (and (= generation vc-change--generation) (< (float-time) deadline))
        (accept-process-output nil 0.05))
      (vc-status-tests--settle))))

(ert-deftest vc-status-commits-and-amends ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "b.txt" "bee\nhive\n")
    (vc-status-tests--git root "add" "b.txt")
    (let ((status (vc-status-tests--open root)))
      (vc-status-commit)
      (let ((message-buffer (current-buffer)))
        (should (derived-mode-p 'log-edit-mode))
        ;; The message and the staged change both show.
        (should (get-buffer-window message-buffer))
        (should (get-buffer-window vc-status--commit-view))
        ;; Few staged files: the change beside the message shows them unfolded.
        (vc-status-tests--settle vc-status--commit-view)
        (with-current-buffer vc-status--commit-view
          (should-not (romacs-section-hidden (car (romacs-sections-roots))))
          (should (string-match-p "^\\+hive$" (buffer-substring-no-properties (point-min) (point-max)))))
        (should (string-match-p "C-c C-c commit" (substring-no-properties (vc-status--message-hints))))
        (should (get-buffer (format "*change: staged %s*" (abbreviate-file-name (directory-file-name root)))))
        (insert "two\n\nThe body.")
        (log-edit-done)
        (vc-status-tests--commit-done status)
        (should-not (buffer-live-p message-buffer)))
      (set-buffer status)
      (should (equal (vc-status-tests--git root "log" "-1" "--format=%B") "two\n\nThe body.\n\n"))
      (should-not (vc-status-tests--section 'staged))
      (should (string-match-p "two" (buffer-substring-no-properties (point-min) (point-max))))
      ;; Amend: the message comes prefilled.
      (vc-status-amend)
      (set-buffer (window-buffer (selected-window)))
      (should (derived-mode-p 'log-edit-mode))
      (let ((deadline (+ (float-time) 20)))
        (while (and (= (buffer-size) 0) (< (float-time) deadline)) (accept-process-output nil 0.05)))
      (should (equal (buffer-string) "two\n\nThe body."))
      (goto-char (point-min))
      (insert "Two, amended")
      (delete-region (point) (line-end-position))
      (log-edit-done)
      (vc-status-tests--commit-done status)
      (set-buffer status)
      (should (equal (vc-status-tests--git root "log" "--format=%s") "Two, amended\none\n"))
      ;; Nothing staged: no commit.
      (should-error (vc-status-commit) :type 'user-error))))

(ert-deftest vc-status-refresh-keeps-folds-and-point ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "a.txt" "ONE\n2\n3\n4\n5\n6\n7\n8\n9\n10\n")
    (vc-status-tests--write root "b.txt" "bee\nhive\n")
    (vc-status-tests--write root "c.txt" "sea\n")
    (vc-status-tests--open root)
    (vc-status-tests--expand 'unstaged "b.txt")
    (romacs-sections-collapse (vc-status-tests--section 'untracked))
    (goto-char (romacs-section-start (vc-status-tests--file 'unstaged "a.txt")))
    ;; Staged away, point goes to the file now in its place, still unfolded.
    (should-not (vc-status-tests--do #'vc-status-stage))
    (should (equal (plist-get (romacs-section-data (vc-change-file-section)) :file) "b.txt"))
    (should-not (romacs-section-hidden (vc-status-tests--file 'unstaged "b.txt")))
    (should (string-match-p "^\\+hive$" (buffer-substring-no-properties (point-min) (point-max))))
    (should (romacs-section-hidden (vc-status-tests--section 'untracked)))))

(ert-deftest vc-status-refreshes-when-shown-after-a-save ()
  (vc-status-tests--with-repo
    (let ((status (vc-status-tests--open root))
          (file (find-file-noselect (expand-file-name "b.txt" root))))
      (switch-to-buffer file)
      (should-not (get-buffer-window status))
      (with-current-buffer file (goto-char (point-max)) (insert "hive\n") (save-buffer))
      (should (buffer-local-value 'vc-status--stale status))
      (should-not (vc-change-busy-p status))
      (switch-to-buffer status)
      ;; What redisplay runs as the buffer shows, from wherever it is.
      (with-current-buffer file
        (with-current-buffer status
          (let ((hook (buffer-local-value 'window-buffer-change-functions status)))
            (with-current-buffer file (mapc (lambda (f) (when (functionp f) (funcall f (get-buffer-window status)))) hook)))))
      (vc-status-tests--settle status)
      (should-not (buffer-local-value 'vc-status--stale status))
      (with-current-buffer status (should (vc-status-tests--file 'unstaged "b.txt"))))))

(ert-deftest vc-status-or-dir-picks-status ()
  (vc-status-tests--with-repo
    (let ((default-directory root))
      (call-interactively #'vc-status-or-dir))
    (let ((buffer (get-buffer (format "*status: %s*" (abbreviate-file-name (directory-file-name root))))))
      (should (eq (window-buffer (selected-window)) buffer))
      (vc-status-tests--settle buffer))))

(ert-deftest vc-status-stages-hunk-after-hunk ()
  (vc-status-tests--with-repo
    (let ((lines (mapcar #'number-to-string (number-sequence 1 30))))
      (vc-status-tests--write root "a.txt" (mapconcat (lambda (l) (concat l "\n")) lines ""))
      (vc-status-tests--git root "commit" "-q" "-am" "thirty")
      (vc-status-tests--write root "a.txt"
                              (mapconcat (lambda (l) (concat (if (member l '("1" "15" "30")) (concat "X" l) l) "\n"))
                                         lines "")))
    (vc-status-tests--open root)
    (let ((file (vc-status-tests--expand 'unstaged "a.txt")))
      (should (= (length (romacs-section-children file)) 3))
      (goto-char (romacs-section-start (car (romacs-section-children file)))))
    ;; Point lands on the hunk now in the staged one's place: the next.
    (should-not (vc-status-tests--do #'vc-status-stage))
    (should (vc-change-hunk-p (romacs-sections-at)))
    (should-not (vc-status-tests--do #'vc-status-stage))
    (should (equal (vc-status-tests--git root "diff" "--cached" "--numstat") "2\t2\ta.txt\n"))
    (should (equal (vc-status-tests--git root "diff" "--numstat") "1\t1\ta.txt\n"))))

(ert-deftest vc-status-discards-the-region-lines ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "b.txt" "bee\nhive\nhoney\n")
    (vc-status-tests--open root)
    (let ((file (vc-status-tests--expand 'unstaged "b.txt")))
      (vc-status-tests--goto-line file "+honey")
      (set-mark (point))
      (end-of-line)
      (activate-mark)
      (should-not (vc-status-tests--do #'vc-status-discard)))
    (should (equal (vc-status-tests--read root "b.txt") "bee\nhive\n"))))

(ert-deftest vc-status-commits-rows-open-their-change ()
  (vc-status-tests--with-repo
    (let ((clone (expand-file-name "clone" scratch)))
      (vc-status-tests--git scratch "clone" "-q" root clone)
      (setq root (file-name-as-directory clone))
      (vc-status-tests--git root "config" "user.name" "t")
      (vc-status-tests--git root "config" "user.email" "t@t")
      (vc-status-tests--git root "config" "commit.gpgsign" "false")
      (vc-status-tests--write root "b.txt" "local\n")
      (vc-status-tests--git root "commit" "-q" "-am" "local work")
      (vc-status-tests--write root "a.txt" "stashed\n")
      (vc-status-tests--git root "stash" "-q"))
    (vc-status-tests--open root)
    (let ((text (buffer-substring-no-properties (point-min) (point-max))))
      (should (string-match-p "main → origin/main ↑1" text))
      (should (string-match-p "stash@{0}" text)))
    (goto-char (romacs-section-start (car (romacs-section-children (vc-status-tests--section 'unpushed)))))
    (vc-status-visit)
    (let ((deadline (+ (float-time) 20)))
      (while (and (not (derived-mode-p 'vc-change-mode)) (< (float-time) deadline))
        (accept-process-output nil 0.05)
        (set-buffer (window-buffer (selected-window)))))
    (should (derived-mode-p 'vc-change-mode))
    (vc-status-tests--settle-here)
    (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :file)) (romacs-sections-roots)) '("b.txt")))
    (set-buffer (vc-status root))
    (vc-status-tests--settle)
    (goto-char (romacs-section-start (car (romacs-section-children (vc-status-tests--section 'stashes)))))
    (vc-status-visit)
    (let ((deadline (+ (float-time) 20)))
      (while (and (not (string-match-p "stash\\|[[:xdigit:]]\\{7\\}" (buffer-name))) (< (float-time) deadline))
        (accept-process-output nil 0.05)
        (set-buffer (window-buffer (selected-window)))))
    (should (derived-mode-p 'vc-change-mode))
    (vc-status-tests--settle-here)
    (should (equal (mapcar (lambda (s) (plist-get (romacs-section-data s) :file)) (romacs-sections-roots)) '("a.txt")))))

(ert-deftest vc-status-extends-rewords-and-fixes-up ()
  (vc-status-tests--with-repo
    (vc-status-tests--write root "b.txt" "bee\nhive\n")
    (vc-status-tests--git root "add" "b.txt")
    (let ((status (vc-status-tests--open root)))
      (vc-status-extend)
      (vc-status-tests--commit-done status)
      (should (equal (vc-status-tests--git root "log" "--format=%s" "--name-only")
                     "one\n\na.txt\nb.txt\n"))
      (set-buffer status)
      (vc-status-reword)
      (set-buffer (window-buffer (selected-window)))
      (let ((deadline (+ (float-time) 20)))
        (while (and (= (buffer-size) 0) (< (float-time) deadline)) (accept-process-output nil 0.05)))
      (erase-buffer)
      (insert "one, reworded")
      (log-edit-done)
      (vc-status-tests--commit-done status)
      (should (equal (vc-status-tests--git root "log" "--format=%s") "one, reworded\n"))
      (vc-status-tests--write root "b.txt" "bee\n")
      (vc-status-tests--git root "add" "b.txt")
      (set-buffer status)
      (vc-status-tests--do #'vc-status-refresh)
      (vc-status-fixup "HEAD")
      (vc-status-tests--commit-done status)
      (should (equal (vc-status-tests--git root "log" "--format=%s") "fixup! one, reworded\none, reworded\n")))))

(defun vc-status-tests--settle-here ()
  "Wait until the view here has its answers."
  (vc-status-tests--settle (current-buffer)))

(provide 'vc-status-tests)
;;; vc-status-tests.el ends here
