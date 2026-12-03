;;; romacs-agent-board-tests.el --- The agent board -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

;; Loading romacs-agent installs romacs-agent-tools: the endpoint's
;; registrations are left as they were.
(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-board)
  (require 'romacs-agent-menu)
  (require 'romacs-agent-watch))

(defvar romacs-agent-history-per-project)

(defun romacs-agent-board-tests--rows (&rest view)
  "Return the board rows for VIEW using fresh summaries of the test sessions."
  (romacs-agent-board-rows
   (let ((romacs-agent--summaries (make-hash-table :test #'equal)))
     (mapcar (lambda (session) (romacs-agent-summary (romacs-agent-id session)))
             (hash-table-values romacs-agent--sessions)))
   (plist-get view :history)
   (append view (list :folds (or (plist-get view :folds) (make-hash-table :test #'equal))))))

(defmacro romacs-agent-board-tests--with (&rest body)
  "BODY with a registry of its own, `mk' making a session in it (ID TITLE
STATE AGE &rest FIELDS), and `rows' the board's rows for a VIEW plist."
  (declare (indent 0))
  `(let ((romacs-agent--sessions (make-hash-table :test #'equal))
         (romacs-agent--children (make-hash-table :test #'equal))
         (romacs-agent-glyphs nil)
         (romacs-agent-event-functions nil)
         (romacs-agent-history-per-project 2)
         (now (float-time)))
     (cl-flet ((mk (id title state age &rest fields)
                 (let ((session (apply #'romacs-agent--make
                                       (append fields (list :id id :harness 'claude :provider "claude" :title title
                                                            :state state :cwd "/p/one/" :last-time (- now age))))))
                   (puthash id session romacs-agent--sessions)
                   (romacs-agent--index session)
                   session))
               (rows #'romacs-agent-board-tests--rows))
       ,@body)))

(defun romacs-agent-board-tests--ids (rows)
  (mapcar (lambda (row) (plist-get row :id)) rows))

(ert-deftest romacs-agent-board-ranks-then-newest ()
  (romacs-agent-board-tests--with
    (mk "old" "old" 'idle 900)
    (mk "new" "new" 'idle 10)
    (mk "busy" "busy" 'running 500)
    (mk "asks" "asks" 'waiting-approval 800 :driver-state '(:asks ("r")))
    (mk "done" "done" 'idle 700 :done-seq 3)
    (mk "far" "far" 'idle 5 :cwd "/p/two/")
    (should (equal (romacs-agent-board-tests--ids (rows)) '("/p/one" "/p/two")))
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one"))
                   '("/p/one" "asks" "busy" "done" "new" "old")))
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/two")) '("/p/two" "far")))
    (should (equal (plist-get (car (rows :project "/p/one")) :keys)
                   '(approval working completed idle idle)))))

(ert-deftest romacs-agent-board-settled-has-its-own-section ()
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10 :done-seq 3 :settled-seq 3)
    (mk "b" "b" 'idle 20 :done-seq 3)
    (mk "child" "child" 'idle 30 :cwd "/p/worktree/" :options '(:parent "a")
        :settled-seq romacs-agent--inactive-settlement)
    (let* ((active (rows :project "/p/one")) (project (car active)))
      (should (equal (romacs-agent-board-tests--ids active) '("/p/one" "b")))
      (should (equal (plist-get project :settled-count) 2))
      (should (string-match-p "✓ 2" (romacs-agent-board--line project 80))))
    (should (equal (plist-get (car (rows :words '("b"))) :settled-count) 2))
    (let ((folds (make-hash-table :test #'equal)))
      (puthash "a" 'open folds)
      (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one" :settled t :folds folds)) '("/p/one" "a" "child"))))))

(ert-deftest romacs-agent-board-hides-an-inactive-parent-without-losing-its-child ()
  (romacs-agent-board-tests--with
    (mk "lead" "lead" 'running 10 :settled-seq romacs-agent--inactive-settlement)
    (mk "worker" "worker" 'running 5 :options '(:parent "lead"))
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one")) '("/p/one" "worker")))
    (should (equal (plist-get (car (rows :project "/p/one")) :keys) '(working)))
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one" :settled t)) '("/p/one" "lead")))))

(ert-deftest romacs-agent-board-children-fold-under-their-parent ()
  (romacs-agent-board-tests--with
    (mk "lead" "lead" 'idle 10)
    (mk "w1" "w1" 'idle 30 :done-seq 2 :options '(:parent "lead"))
    (mk "w2" "w2" 'idle 20 :done-seq 2 :options '(:parent "lead"))
    ;; Nothing goes on under it: folded, a rollup of what is done.
    (let ((lead (cadr (rows :project "/p/one"))))
      (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one")) '("/p/one" "lead")))
      (should (equal (plist-get lead :children) '(completed completed)))
      (should (equal (substring-no-properties (romacs-agent-ui--rollup (plist-get lead :children))) "2 completed")))
    ;; One works: unfolded, nested a level, what works first.
    (setf (romacs-agent-state (romacs-agent-get "w1")) 'running)
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one")) '("/p/one" "lead" "w1" "w2")))
    (should (equal (mapcar (lambda (row) (plist-get row :depth)) (cdr (rows :project "/p/one"))) '(0 1 1)))
    ;; The user's fold wins.
    (let ((folds (make-hash-table :test #'equal)))
      (puthash "lead" 'closed folds)
      (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one" :folds folds)) '("/p/one" "lead"))))))

(ert-deftest romacs-agent-board-filters-by-words ()
  (romacs-agent-board-tests--with
    (mk "a" "Fix the parser" 'idle 10)
    (mk "b" "Theme work" 'idle 20 :model "claude-opus-5-5")
    (mk "lead" "lead" 'idle 30)
    (mk "w" "write the docs" 'idle 40 :options '(:parent "lead"))
    (should (equal (romacs-agent-board-tests--ids (rows :words '("parser"))) '("/p/one" "a")))
    (should (equal (romacs-agent-board-tests--ids (rows :words '("opus" "theme"))) '("/p/one" "b")))
    ;; A delegated thread that matches brings its parent, unfolded.
    (should (equal (romacs-agent-board-tests--ids (rows :words '("docs"))) '("/p/one" "lead" "w")))
    (should-not (rows :words '("nothing")))))

(ert-deftest romacs-agent-board-lists-transcripts-per-project ()
  ;; Transcripts count as settled: the Settled section lists them, the
  ;; board counts them on its project's line.
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10)
    (mk "s" "s" 'idle 20 :done-seq 3 :settled-seq 3)
    (let ((history (cons (list :path "/h/x" :title "x" :cwd "/p/three" :mtime now)
                         (cl-loop for i below 3
                                  collect (list :path (format "/h/%d" i) :title (format "t%d" i)
                                                :cwd "/p/one" :mtime (- now i))))))
      (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one" :history history :settled t))
                     '("/p/one" "s" "/h/0" "/h/1" (more . "/p/one"))))
      (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one" :history history :settled t :all-history t))
                     '("/p/one" "s" "/h/0" "/h/1" "/h/2")))
      (should (equal (romacs-agent-board-tests--ids (rows :project "/p/three" :history history :settled t))
                     '("/p/three" "/h/x")))
      (let ((active (rows :project "/p/one" :history history)))
        (should (equal (romacs-agent-board-tests--ids active) '("/p/one" "a")))
        (should (equal (plist-get (car active) :settled-count) 4)))
      (should-not (rows :project "/p/three" :history history)))))

(ert-deftest romacs-agent-board-says-the-transcripts-are-being-read ()
  ;; Their first scan under way, none listed: one line in the Settled
  ;; section says so, never an empty section; once listed, or off it, none.
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10)
    (let ((last (car (last (rows :reading t :settled t)))))
      (should (eq (plist-get last :kind) 'reading))
      (should (string-match-p "Reading harness transcripts" (substring-no-properties (romacs-agent-board--line last 80)))))
    (should-not (cl-find 'reading (rows :reading t :settled t
                                        :history (list (list :path "/h/x" :title "x" :cwd "/p/one" :mtime now)))
                         :key (lambda (row) (plist-get row :kind))))
    (should-not (cl-find 'reading (rows :reading t) :key (lambda (row) (plist-get row :kind))))
    (should-not (cl-find 'reading (rows :settled t) :key (lambda (row) (plist-get row :kind))))))

(ert-deftest romacs-agent-board-a-line-says-provider-and-model ()
  (romacs-agent-board-tests--with
    (mk "a" "Port the theme" 'running 30 :model "claude-opus-5-5")
    (let ((line (substring-no-properties (romacs-agent-board--line (cadr (rows :project "/p/one")) 100))))
      (should (= (string-width line) 100))
      (should (string-match-p "\\`  Working +Port the theme +claude · opus-5-5 +now *\\'" line)))))

(ert-deftest romacs-agent-board-a-deep-chain-keeps-its-titles-in-view ()
  (romacs-agent-board-tests--with
    (dotimes (i 40)
      (mk (format "c%02d" i) (format "link %d" i) 'idle (- 100 i)
          :options (and (> i 0) (list :parent (format "c%02d" (1- i))))))
    ;; Filtered to the last: every thread above it shows, each a level
    ;; deeper, and each row indents no further than the last level.
    (let* ((rows (rows :words '("39")))
           (deep (car (last rows)))
           (line (substring-no-properties (romacs-agent-board--line deep 80))))
      (should (= (plist-get deep :depth) 39))
      (should (= (string-width line) 80))
      (should (string-match-p (format "\\`%s +link 39 " (make-string (* 2 (1+ romacs-agent-board--max-indent-depth)) ?\s))
                              line)))))

(ert-deftest romacs-agent-board-a-thread-shows-in-its-own-section ()
  (romacs-agent-board-tests--with
    (mk "lead" "lead" 'idle 10)
    (mk "w" "w" 'idle 20 :done-seq 2 :settled-seq 2 :options '(:parent "lead"))
    ;; A settled child leaves the board; the Settled section has it, under
    ;; its parent shown dim for context.
    (should-not (plist-get (cadr (rows :project "/p/one")) :children))
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one" :settled t)) '("/p/one" "lead" "w")))
    (should (equal (mapcar (lambda (row) (plist-get row :context)) (cdr (rows :project "/p/one" :settled t))) '(t nil)))
    ;; A settled parent with a child at work: the child stays on the board.
    (setf (romacs-agent-settled-seq (romacs-agent-get "lead")) 0
          (romacs-agent-settled-seq (romacs-agent-get "w")) nil
          (romacs-agent-state (romacs-agent-get "w")) 'running)
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one")) '("/p/one" "lead" "w")))
    (should (plist-get (cadr (rows :project "/p/one")) :context))
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one" :settled t)) '("/p/one" "lead")))))

(ert-deftest romacs-agent-board-a-filter-leaves-no-empty-project ()
  (romacs-agent-board-tests--with
    (mk "a" "parser" 'idle 10)
    (let ((history (list (list :path "/h/x" :title "theme notes" :cwd "/p/three" :mtime now))))
      (should (equal (romacs-agent-board-tests--ids (rows :history history :words '("theme") :settled t))
                     '("/p/three" "/h/x")))
      (should-not (rows :history history :words '("theme")))
      (should-not (rows :history history :words '("nothing") :settled t)))))

(ert-deftest romacs-agent-board-a-narrow-board-names-provider-and-model ()
  (romacs-agent-board-tests--with
    (mk "a" "Port the theme" 'running 30 :model "claude-opus-5-5")
    (let ((line (substring-no-properties (romacs-agent-board--line (cadr (rows :project "/p/one")) 60))))
      (should (= (string-width line) 60))
      (should (string-search "claude · opus" line)))))

;;; Keys, on the board's buffer

(defmacro romacs-agent-board-tests--board (project &rest body)
  "Run BODY on the 100-column board in PROJECT, nil for the project list.
Record each chat shown in `shown' as (SESSION ACTION)."
  (declare (indent 1))
  `(let ((shown nil))
     (with-temp-buffer
       (romacs-agent-board-mode)
       (setq romacs-agent-board--project ,project)
       (cl-letf (((symbol-function 'romacs-agent-show) (lambda (session &optional action _source) (push (list session action) shown)))
                 ((symbol-function 'romacs-list-columns) (lambda (_) 100)))
         (romacs-agent-board--redraw)
         ,@body))))

(defun romacs-agent-board-tests--at ()
  (plist-get (romacs-list-row) :id))

(ert-deftest romacs-agent-board-keys-move-and-settle ()
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10 :done-seq 3)
    (mk "b" "b" 'idle 20 :done-seq 4)
    (let ((dir (make-temp-file "romacs-board-" t)))
      (unwind-protect
          (progn
            (dolist (session (hash-table-values romacs-agent--sessions))
              (setf (romacs-agent-dir session) dir))
            (romacs-agent-board-tests--board "/p/one"
              ;; Shown anew, on the first thread; n and p skip the lines
              ;; that are no row.
              (should (equal (romacs-agent-board-tests--at) "a"))
              (romacs-list-previous 3)
              (should (equal (romacs-agent-board-tests--at) "/p/one"))
              (romacs-list-next 1)
              (romacs-list-next 5)
              (should (equal (romacs-agent-board-tests--at) "b"))
              (romacs-list-previous 1)
              ;; s settles: it leaves the board.
              (romacs-agent-board-settle)
              (should (romacs-agent-settled-p (romacs-agent-get "a")))
              (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows)) '("/p/one" "b")))
              ;; M-RET: the Settled section, where s brings it back.
              (romacs-agent-board-toggle-settled)
              (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows)) '("/p/one" "a")))
              (should (equal (romacs-agent-board-tests--at) "a"))
              (romacs-agent-board-settle)
              (should-not (romacs-agent-settled-p (romacs-agent-get "a")))
              (romacs-agent-board-toggle-settled)
              ;; S: every finished thread at once.
              (cl-letf (((symbol-function 'y-or-n-p) (lambda (_) t)))
                (romacs-agent-board-settle-finished))
              (should (romacs-agent-settled-p (romacs-agent-get "a")))
              (should (romacs-agent-settled-p (romacs-agent-get "b")))))
        (delete-directory dir t)))))

;; This editor's own sessions are one source whatever object holds it: a
;; reload of romacs-agent-log.el once made a second, and the board, still
;; on the first, never followed a change again.
(ert-deftest romacs-agent-board-follows-any-local-source ()
  (let ((romacs-agent-board-source (romacs-agent-log--local-source)) (refreshed 0))
    (cl-letf (((symbol-function 'romacs-agent-board--refresh) (lambda () (cl-incf refreshed))))
      (romacs-agent-board--local-refresh)
      (should (= refreshed 1)))
    (let ((before romacs-agent-log-local))
      (eval '(defvar romacs-agent-log-local (romacs-agent-log--local-source)) t)
      (should (eq romacs-agent-log-local before)))))

(ert-deftest romacs-agent-board-settle-holds-delegated-results ()
  (romacs-agent-board-tests--with
    (let* ((dir (make-temp-file "romacs-board-wake-" t))
           (lead (mk "lead" "Lead" 'idle 10 :dir dir))
           (worker (mk "worker" "Worker" 'running 5 :dir dir :options '(:parent "lead")))
           (romacs-agent-event-functions '(romacs-agent-tools--on-event))
           (romacs-agent-tools--pending (make-hash-table :test #'equal))
           (romacs-agent-tools--waking (make-hash-table :test #'equal))
           (schedule (symbol-function 'run-at-time))
           (timer nil) (delivered nil) (notices nil))
      (unwind-protect
          (progn
            (romacs-agent-ui--summarize-children lead)
            (romacs-agent-board-tests--board "/p/one"
              (cl-letf (((symbol-function 'run-at-time)
                         (lambda (delay repeat then &rest args)
                           (if (and (equal delay 0.5) (null repeat))
                               (setq timer then)
                             (apply schedule delay repeat then args))))
                        ((symbol-function 'message)
                         (lambda (template &rest args) (when template (push (apply #'format template args) notices))))
                        ((symbol-function 'romacs-agent-tools--deliver)
                         (lambda (_session text done &rest _) (push text delivered) (funcall done))))
                (should (equal (romacs-agent-board-tests--at) "lead"))
                (romacs-agent-tools--wake-soon lead)
                (romacs-agent-board-settle)
                (setf (romacs-agent-state worker) 'idle (romacs-agent-done-seq worker) 1
                      (romacs-agent-ends worker) '((1 "Work is ready." nil)))
                (romacs-agent-tools--wake worker)
                (should timer)
                (funcall (prog1 timer (setq timer nil)))
                (should-not delivered)
                (should (gethash "lead" romacs-agent-tools--pending))
                (should (cl-some (lambda (notice) (string-search "still at work" notice)) notices))
                (romacs-agent-board-toggle-settled)
                (should (equal (romacs-agent-board-tests--at) "lead"))
                (romacs-agent-board-settle)
                (should timer)
                (funcall timer)
                (should (string-search "Work is ready." (car delivered)))
                (should-not (gethash "lead" romacs-agent-tools--pending)))))
        (delete-directory dir t)))))

(ert-deftest romacs-agent-board-keys-fold-and-open ()
  (romacs-agent-board-tests--with
    (let ((lead (mk "lead" "lead" 'idle 10)))
      (mk "w" "w" 'idle 20 :done-seq 2 :options '(:parent "lead"))
      (romacs-agent-board-tests--board "/p/one"
        (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows)) '("/p/one" "lead")))
        (romacs-agent-board-fold)
        (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows)) '("/p/one" "lead" "w")))
        (should (equal (romacs-agent-board-tests--at) "lead"))
        ;; b on a delegated thread folds its parent's.
        (romacs-list-next 1)
        (romacs-agent-board-close-fold)
        (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows)) '("/p/one" "lead")))
        (should (equal (romacs-agent-board-tests--at) "lead"))
        ;; RET opens its chat in the board's window.
        (romacs-agent-board-open)
        (should (equal shown (list (list lead '(display-buffer-same-window)))))))))

(ert-deftest romacs-agent-board-keys-open-what-is-there ()
  (romacs-agent-board-tests--with
    (let ((a (mk "a" "a" 'idle 10)))
      (romacs-agent-board-tests--board "/p/one"
        ;; A project opens its first thread.
        (goto-char (point-min))
        (romacs-list-next 1)
        (romacs-agent-board-open)
        (should (= (length shown) 1))
        ;; A thread no longer known: the board is drawn again.
        (remhash "a" romacs-agent--sessions)
        (romacs-list-next 1)
        (should (equal (plist-get (romacs-list-row) :id) (romacs-agent-id a)))
        (should-error (romacs-agent-board-open) :type 'user-error)
        (should-not (romacs-list-shown-rows))
        (should (= (length shown) 1))))))

(ert-deftest romacs-agent-board-keys-approve ()
  (romacs-agent-board-tests--with
    (mk "tool" "tool" 'waiting-approval 10 :driver-state '(:asks ("r1")))
    (mk "ask" "ask" 'waiting-approval 20 :driver-state '(:asks ("q1") :questions ("q1")))
    (romacs-agent-board-tests--board "/p/one"
      (let ((answered nil))
        (cl-letf (((symbol-function 'romacs-agent-respond)
                   (lambda (session id allow &rest _) (push (list (romacs-agent-id session) id allow) answered))))
          (should (equal (romacs-agent-board-tests--at) "tool"))
          (romacs-agent-board-approve)
          (should (equal answered '(("tool" "r1" t))))
          ;; A question is answered in its chat.
          (romacs-list-next 1)
          (romacs-agent-board-approve)
          (should (= (length answered) 1))
          (should (= (length shown) 1)))))))

(ert-deftest romacs-agent-board-filter-matches-across-projects ()
  (romacs-agent-board-tests--with
    (mk "a" "Fix the parser" 'idle 10)
    (mk "b" "Theme work" 'idle 20)
    (mk "c" "Theme notes" 'idle 30 :cwd "/p/two/")
    (mk "d" "Parser notes" 'idle 40 :cwd "/p/three/")
    (romacs-agent-board-tests--board "/p/one"
      (cl-letf (((symbol-function 'read-from-minibuffer) (lambda (&rest _) "theme")))
        (romacs-agent-board-filter))
      (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows))
                     '("/p/one" "b" "/p/two" "c")))
      ;; C-g puts the filter back as it was.
      (cl-letf (((symbol-function 'read-from-minibuffer) (lambda (&rest _) (signal 'quit nil))))
        (romacs-agent-board-filter))
      (should (equal romacs-agent-board--words '("theme"))))))

(ert-deftest romacs-agent-board-follows-sessions-only-while-shown ()
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10)
    (let ((drawn 0))
      (cl-letf (((symbol-function 'romacs-agent-board--render) (lambda (&rest _) (cl-incf drawn))))
        (cl-letf (((symbol-function 'romacs-agent-board--shown) #'ignore))
          (run-hooks 'romacs-agent-ui-changed-hook))
        (should (= drawn 0))
        (cl-letf (((symbol-function 'romacs-agent-board--shown) (lambda () (current-buffer))))
          (run-hooks 'romacs-agent-ui-changed-hook))
        (should (= drawn 1))))))

;;; Columns

(ert-deftest romacs-agent-board-columns-are-a-list-of-functions ()
  (romacs-agent-board-tests--with
    (mk "a" "Port the theme" 'idle 120)
    (let ((romacs-agent-board-columns
           (list (cons (lambda (row) (upcase (romacs-agent-summary-title (plist-get row :summary)))) 'fill)
                 (cons #'romacs-agent-board-time 4))))
      (should (equal (substring-no-properties (romacs-agent-board--line (cadr (rows :project "/p/one")) 30))
                     "  PORT THE THEME          2m  ")))))

(ert-deftest romacs-agent-board-a-lambda-column-on-a-working-row ()
  (romacs-agent-board-tests--with
    (mk "a" "a" 'running 5)
    (let ((romacs-agent-board-columns (list (cons (lambda (_) "x") 'fill))))
      (should (string-prefix-p "  x" (substring-no-properties (romacs-agent-board--line (cadr (rows :project "/p/one")) 20)))))))

(ert-deftest romacs-agent-board-a-cut-row-keeps-still ()
  ;; Too narrow for every column: no cell of it is asked again, so none
  ;; can grow the row past the board.
  (romacs-agent-board-tests--with
    (mk "a" "a" 'running 5 :activity "Read" :turn-start (- now 5))
    (let ((line (romacs-agent-board--line (cadr (rows :project "/p/one")) 40)))
      (should (= (string-width line) 40))
      (should-not (text-property-not-all 0 (length line) 'romacs-list-live nil line)))
    (let ((line (romacs-agent-board--line (cadr (rows :project "/p/one")) 120)))
      (should (text-property-not-all 0 (length line) 'romacs-list-live nil line)))))

(ert-deftest romacs-agent-board-doing-and-time ()
  (romacs-agent-board-tests--with
    (mk "lead" "lead" 'running 5 :activity "mcp__romacs__romacs_eval" :turn-start (- now 75))
    (mk "w" "w" 'idle 20 :done-seq 2 :options '(:parent "lead"))
    (let ((folds (make-hash-table :test #'equal)))
      ;; Unfolded: the tool its turn runs, and how long the turn has.
      (puthash "lead" 'open folds)
      (let ((lead (cadr (rows :project "/p/one" :folds folds))))
        (should (equal (substring-no-properties (romacs-agent-board-doing lead)) "romacs_eval"))
        (should (equal (substring-no-properties (romacs-agent-board-time lead)) "1m")))
      ;; Folded: what its threads are doing.
      (puthash "lead" 'closed folds)
      (should (equal (substring-no-properties (romacs-agent-board-doing (cadr (rows :project "/p/one" :folds folds)))) "1 completed")))))

(ert-deftest romacs-agent-board-activity-is-the-turn-s-last-tool ()
  (let ((session (romacs-agent--make :id "s" :harness 'claude :state 'idle))
        (romacs-agent-event-functions nil))
    (romacs-agent--raise session '(:type input :seq 1))
    (romacs-agent--raise session '(:type tool :state started :id "t1" :name "Read"))
    ;; A subagent's own tool is not the turn's.
    (romacs-agent--raise session '(:type tool :state started :id "t2" :name "Bash" :parent "t1"))
    (should (equal (romacs-agent-activity session) "Read"))
    (romacs-agent--raise session '(:type done :seq 2))
    (should-not (romacs-agent-activity session))))

(ert-deftest romacs-agent-board-cells-at-work-follow-the-clock ()
  (romacs-agent-board-tests--with
    (let ((session (mk "a" "a" 'running 5 :activity "Read" :turn-start (- now 5))))
      (mk "b" "b" 'idle 50)
      (romacs-agent-board-tests--board "/p/one"
        (let ((before (buffer-string)))
          (setq romacs-list--ticker (run-at-time 3600 nil #'ignore))
          (romacs-agent--raise session '(:type tool :state started :name "Bash"))
          (cl-letf (((symbol-function 'romacs-list-windows) (lambda (_) (list (selected-window)))))
            (romacs-list--tick (current-buffer)))
          (should (string-search "Bash" (buffer-string)))
          (should-not (string-search "Read" (buffer-string)))
          ;; Only the cells at work changed, each its own width.
          (should (= (length before) (length (buffer-string))))
          (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows)) '("/p/one" "a" "b")))
          ;; Nothing at work: the clock stops.
          (setf (romacs-agent-state session) 'idle)
          (romacs-agent--changed session)
          (romacs-agent-board--redraw t)
          (cl-letf (((symbol-function 'romacs-list-windows) (lambda (_) (list (selected-window)))))
            (romacs-list--tick (current-buffer)))
          (should-not romacs-list--ticker))))))

(ert-deftest romacs-agent-board-highlights-its-row-in-its-own-face ()
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10)
    (romacs-agent-board-tests--board "/p/one"
      (hl-line-highlight)
      (should (eq (overlay-get hl-line-overlay 'face) 'romacs-agent-board-row)))))

(ert-deftest romacs-agent-board-starts-with-a-banner ()
  (romacs-agent-board-tests--with
    (let ((session (mk "a" "a" 'idle 10)))
      (romacs-agent-board-tests--board nil
        (dolist (state '(idle running))
          (setf (romacs-agent-state session) state)
          (romacs-agent--changed session)
          (romacs-agent-board--redraw t)
          (goto-char (point-min))
          (should-not (romacs-list-row))
          (should (equal-including-properties
                   (buffer-substring (point) (line-end-position))
                   (romacs-working-still 100 state))))
        (goto-char (point-max))
        (should (string-search "? keys" (buffer-substring-no-properties (line-beginning-position) (point-max))))))))

;;; In a window

(ert-deftest romacs-agent-board-shows-in-the-selected-window ()
  ;; A buffer of its own in the selected window, as wide as it; drawn again,
  ;; each window keeps the row at its point and at its start.
  (romacs-agent-board-tests--with
    (dotimes (i 40) (mk (format "s%02d" i) (format "thread %d" i) 'idle (* 10 (1+ i))))
    (cl-letf (((symbol-function 'romacs-agent-know-sessions) #'ignore)
              ((symbol-function 'romacs-agent-history-list) #'ignore)
              ((symbol-function 'romacs-agent-history-items) #'ignore))
      (save-window-excursion
        (delete-other-windows)
        (unwind-protect
            (progn
              (romacs-agents)
              (should (eq (window-buffer) (get-buffer "*romacs-agents*")))
              (should (derived-mode-p 'romacs-agent-board-mode))
              (should (= romacs-list--width (- (window-body-width) 3)))
              (romacs-agent-board-open)
              (romacs-list-next 30)
              (set-window-start nil (save-excursion (forward-line -10) (point)))
              (let ((at (plist-get (romacs-list-row) :id))
                    (start (save-excursion (goto-char (window-start)) (plist-get (romacs-list-row) :id))))
                ;; A newer thread lands above both.
                (mk "new" "new" 'idle 1)
                (romacs-agent-board--refresh)
                (should (romacs-list--find "new"))
                (should (equal (plist-get (romacs-list-row) :id) at))
                (should (equal (save-excursion (goto-char (window-start)) (plist-get (romacs-list-row) :id))
                               start))))
          (kill-buffer "*romacs-agents*"))))))

(ert-deftest romacs-agent-board-window-hooks-leave-another-buffer-alone ()
  ;; A window that showed the board and now shows another buffer runs the
  ;; board's window hooks: that buffer is never drawn into.
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10)
    (save-window-excursion
      (with-temp-buffer
        (insert "the user's text")
        (let ((other (current-buffer)))
          (set-window-buffer (selected-window) other)
          (romacs-list--shown-in (selected-window))
          (romacs-list--resized (selected-window))
          (should (equal (with-current-buffer other (buffer-string)) "the user's text")))))))

(ert-deftest romacs-agent-board-filter-reuses-the-project-listing ()
  (romacs-agent-board-tests--with
    (mk "one" "alpha" 'idle 1)
    (mk "two" "beta" 'idle 2)
    (let ((summary (symbol-function 'romacs-agent-summary))
          (thread (symbol-function 'romacs-agent-board--thread))
          (listings 0) (archives 0) (threads 0))
      (cl-letf (((symbol-function 'romacs-agent-summary)
                 (lambda (id &rest args)
                   (unless id (cl-incf listings))
                   (apply summary id args)))
                ((symbol-function 'romacs-agent-board-source-history)
                 (lambda (_) (cl-incf archives) nil))
                ((symbol-function 'romacs-agent-board--thread)
                 (lambda (&rest args) (cl-incf threads) (apply thread args))))
        (with-temp-buffer
          (romacs-agent-board-mode)
          (romacs-agent-board--redraw)
          (should (= threads 0))
          (dolist (word '("a" "al" "alpha"))
            (setq romacs-agent-board--words (list word))
            (romacs-agent-board--redraw))
          (should (romacs-list--find "one"))
          (should-not (romacs-list--find "two"))
          (should (= listings archives 1)))))))

(ert-deftest romacs-agent-board-lists-projects-with-threads-or-transcripts ()
  (romacs-agent-board-tests--with
    (mk "lead" "lead" 'idle 10)
    (mk "worker" "worker" 'running 20 :options '(:parent "lead"))
    (mk "other" "other" 'idle 30 :cwd "/p/two/")
    (let* ((romacs-icons-source 'romacs)
           (romacs-icons-ascii nil)
           (romacs-icons--font t)
           (folder (romacs-icon 'dired 'romacs-agent-section))
           (history (list (list :path "/h/x" :title "x" :cwd "/p/three" :mtime now)))
           (projects (rows :history history))
           (settled (rows :history history :settled t))
           (line (romacs-agent-board--line (car projects) 100)))
      (should (equal (mapcar (lambda (row)
                               (list (plist-get row :kind) (plist-get row :id)
                                     (plist-get row :keys) (plist-get row :folded)))
                             projects)
                     '((project "/p/one" (idle working) 2)
                       (project "/p/two" (idle) 1))))
      ;; A project with transcripts alone shows in the Settled section.
      (should (equal (romacs-agent-board-tests--ids settled) '("/p/three")))
      (should (string-search "◇ 1 transcript" (romacs-agent-board--line (car settled) 100)))
      (should folder)
      (should (string-prefix-p (concat "▌ " folder " one") line))
      (should (eq (get-text-property 0 'face line) 'romacs-agent-running))
      (should (string-search "▸ 2 threads" line))
      (should (string-search (romacs-agent-ui--rollup '(working)) line)))))

(ert-deftest romacs-agent-board-a-narrow-project-line-keeps-state-and-count ()
  (romacs-agent-board-tests--with
    (mk "a" "alpha" 'running 10 :cwd "/home/someone/Worktrees/romacs/a-long-project-name/")
    (let* ((row (car (rows)))
           (line (romacs-agent-board--line row 40))
           (words (romacs-agent-ui--rollup '(approval question working)))
           (crowded (romacs-agent-board--line
                     (list :kind 'project :cwd "/p/a-long-project-name" :folded 3
                           :keys '(approval question working))
                     40)))
      (should (<= (string-width line) 40))
      (should (string-search (romacs-agent-ui--rollup '(working)) line))
      (should (string-search "▸ 1 thread" (romacs-agent-board--line row 60)))
      (should (> (string-width words) 30))
      (should (string-prefix-p "▌ a-long-project-name" crowded))
      (should (<= (string-width crowded) 40))
      (should (eq (get-text-property 0 'face crowded) 'romacs-agent-approval))
      (should (string-search (substring-no-properties words 0 10) crowded))
      (should (string-suffix-p (truncate-string-ellipsis) crowded)))))

(ert-deftest romacs-agent-board-keys-enter-and-leave-a-project ()
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10)
    (mk "b" "b" 'idle 20 :cwd "/p/two/")
    (romacs-agent-board-tests--board nil
      (romacs-list-next 1)
      (should (equal (romacs-agent-board-tests--at) "/p/two"))
      (dolist (keys '(("RET" "^") ("TAB" "TAB") ("RET" "DEL")
                      ("RET" "<backtab>") ("RET" "S-<tab>")))
        (call-interactively (key-binding (kbd (car keys))))
        (should (equal romacs-agent-board--project "/p/two"))
        (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows))
                       '("/p/two" "b")))
        (should (equal (romacs-agent-board-tests--at) "/p/two"))
        (should-not shown)
        (unless (equal (cadr keys) "TAB")
          (romacs-list-next 1)
          (should (equal (romacs-agent-board-tests--at) "b")))
        (call-interactively (key-binding (kbd (cadr keys))))
        (should-not romacs-agent-board--project)
        (should (equal (romacs-agent-board-tests--ids (romacs-list-shown-rows))
                       '("/p/one" "/p/two")))
        (should (equal (romacs-agent-board-tests--at) "/p/two"))))))

(ert-deftest romacs-agent-board-line-motion-skips-project-rules ()
  (romacs-agent-board-tests--with
    (mk "a" "a" 'idle 10)
    (mk "b" "b" 'idle 20 :cwd "/p/two/")
    (romacs-agent-board-tests--board nil
      (should (equal (romacs-agent-board-tests--at) "/p/one"))
      (save-excursion
        (forward-line 1)
        (should-not (romacs-list-row))
        (should (equal-including-properties
                 (buffer-substring (point) (line-end-position))
                 (propertize (make-string 100 ?─) 'face 'romacs-agent-rule)))
        (forward-line 1)
        (should (equal (romacs-agent-board-tests--at) "/p/two")))
      (call-interactively (key-binding (kbd "C-n")))
      (should (equal (romacs-agent-board-tests--at) "/p/two"))
      (call-interactively (key-binding (kbd "C-p")))
      (should (equal (romacs-agent-board-tests--at) "/p/one")))))

;;; A job watched by a delegated session

(defun romacs-agent-board-tests--flush-worker-rows ()
  "Run the pending UI batches, including propagation to ancestors."
  (while romacs-agent-ui--children-timer
    (cancel-timer romacs-agent-ui--children-timer)
    (romacs-agent-ui--children-flush)))

(defun romacs-agent-board-tests--activity (session)
  (romacs-agent-log-activity-lines (romacs-agent-children-rows session) 120))

(defun romacs-agent-board-tests--activity-rows (text)
  "Return the rendered thread IDs and their lines in TEXT."
  (cl-loop for line in (split-string text "\n" t)
           for at = (text-property-not-all 0 (length line) 'romacs-agent-log-delegated-thread nil line)
           when at collect (cons (get-text-property at 'romacs-agent-log-delegated-thread line) line)))

(defun romacs-agent-board-tests--thread-rows (session)
  "Return the all-threads menu rows for SESSION's chat."
  (with-temp-buffer
    (setq-local romacs-agent-log--session-id (romacs-agent-id session))
    (romacs-agent-menu--thread-rows)))

(defun romacs-agent-board-tests--thread-states (rows)
  "Return the thread IDs and states in menu ROWS."
  (mapcar (lambda (row) (list (plist-get row :id) (plist-get row :key))) rows))

(defmacro romacs-agent-board-tests--watch-tree (&rest body)
  "Run BODY with lead, lane and writer sessions and a private watch store."
  (declare (indent 0))
  `(romacs-agent-board-tests--with
     (let* ((root (make-temp-file "romacs-board-watch-" t))
            (lead (mk "lead" "Lead" 'idle 3))
            (lane (mk "lane" "Lane" 'idle 2 :options '(:parent "lead")))
            (writer (mk "writer" "Writer" 'idle 1 :dir root :options '(:parent "lane")))
            (romacs-agent-watch--watches (make-hash-table :test #'equal))
            (romacs-agent-watch--timer nil)
            (romacs-agent-ui--announced (make-hash-table :test #'eq))
            (romacs-agent-ui--children-changed (make-hash-table :test #'eq))
            (romacs-agent-ui--children-timer nil)
            (romacs-agent-event-functions '(romacs-agent-ui--on-event)))
       (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root))
                 ((symbol-function 'romacs-agent-tools--caller) (lambda () "writer"))
                 ((symbol-function 'romacs-agent-watch--output)
                  (lambda (_program _args then)
                    (funcall then "Id=build-check.service\nActiveState=active\nInvocationID=invocation\n" 0))))
         (unwind-protect
             (progn
               (mapc #'romacs-agent-ui--children-changed (list writer lane lead))
               (romacs-agent-board-tests--flush-worker-rows)
               (let* ((deferred (romacs-agent-watch--watch (romacs-mcp--object "unit" "build-check.service")))
                      (reply (car (funcall (nth 1 deferred)))))
                 (should (equal (gethash "watching" reply) ["build-check.service"])))
               (romacs-agent-board-tests--flush-worker-rows)
               ,@body)
           (when romacs-agent-ui--children-timer (cancel-timer romacs-agent-ui--children-timer))
           (when romacs-agent-watch--timer (cancel-timer romacs-agent-watch--timer))
           (delete-directory root t))))))

(ert-deftest romacs-agent-board-watch-keeps-a-lane-visible-in-activity ()
  (romacs-agent-board-tests--watch-tree
    (should (string-match-p "Lane[^\n]*Workers"
                            (romacs-agent-board-tests--activity lead)))
    (let ((line (cdr (assoc "writer" (romacs-agent-board-tests--activity-rows
                                     (romacs-agent-board-tests--activity lane))))))
      (should (string-match-p "Writer.*waiting: a job" line))
      (should-not (string-search "build-check.service" line))
      (should (string-search "build-check.service" (get-text-property 0 'help-echo line))))
    (should (equal (romacs-agent-board-tests--ids (rows :project "/p/one"))
                   '("/p/one" "lead" "lane" "writer")))))

(ert-deftest romacs-agent-board-watch-end-moves-idle-threads-out-of-activity ()
  (romacs-agent-board-tests--watch-tree
    (let ((before (mapcar #'romacs-agent-ui--state-key (list lead lane)))
          (watch (car (gethash "writer" romacs-agent-watch--watches))))
      (cl-letf (((symbol-function 'romacs-agent-watch--output)
                 (lambda (_program _args then)
                   (funcall then "Id=build-check.service\nActiveState=inactive\nInvocationID=invocation\n" 0)))
                ((symbol-function 'romacs-agent-tools--tell) #'ignore))
        (should watch)
        (romacs-agent-watch--tick))
      (romacs-agent-board-tests--flush-worker-rows)
      (should-not (gethash "writer" romacs-agent-watch--watches))
      (should (equal (list before (mapcar #'romacs-agent-ui--state-key (list lead lane writer)))
                     '((waiting waiting) (idle idle idle))))
      (dolist (parent (list (list lead "lane" "Lane") (list lane "writer" "Writer")))
        (pcase-let* ((`(,session ,id ,title) parent)
                     (menu (romacs-agent-board-tests--thread-rows session)))
          (should (equal (romacs-agent-board-tests--thread-states menu) (list (list id 'idle))))
          (should (string-search (concat title "  Idle") (romacs-agent-menu--thread-line (car menu))))
          (should (equal (romacs-agent-board-tests--activity session) "")))))))

(ert-deftest romacs-agent-board-watch-and-live-child-both-show ()
  (romacs-agent-board-tests--watch-tree
    (let ((worker (mk "worker" "Worker" 'starting 0 :options '(:parent "writer"))))
      (setf (romacs-agent-state worker) 'running)
      (romacs-agent-ui--on-event worker '(:type run))
      (romacs-agent-board-tests--flush-worker-rows)
      (should (string-match-p "Worker[^\n]*Working"
                              (romacs-agent-board-tests--activity writer)))
      (should (string-match-p "Writer[^\n]*waiting: a job"
                              (romacs-agent-board-tests--activity lane))))))

;;; Delegated threads in chat

(ert-deftest romacs-agent-board-activity-hides-a-thread-when-settled ()
  (romacs-agent-board-tests--with
    (let ((lead (mk "lead" "Lead" 'idle 0))
          (done (mk "done" "Review" 'running 1 :options '(:parent "lead"))))
      (mk "idle" "Standby" 'idle 2 :options '(:parent "lead"))
      (romacs-agent-ui--summarize-children lead)
      (should (equal (mapcar #'car (romacs-agent-board-tests--activity-rows
                                   (romacs-agent-board-tests--activity lead)))
                     '("done")))
      (setf (romacs-agent-state done) 'idle
            (romacs-agent-done-seq done) 2
            (romacs-agent-settled-seq done) 2)
      (romacs-agent-ui--summarize-children lead)
      (should (equal (romacs-agent-board-tests--activity lead) ""))
      (let ((menu (romacs-agent-board-tests--thread-rows lead)))
        (should (equal (romacs-agent-board-tests--thread-states menu)
                       '(("idle" idle) ("done" completed))))))))

(ert-deftest romacs-agent-board-activity-lists-live-work-and-menu-keeps-inactive-outcomes ()
  (romacs-agent-board-tests--with
    (let ((lead (mk "lead" "Lead" 'idle 0)))
      (mk "idle" "Standby" 'idle 1 :options '(:parent "lead"))
      (mk "done" "Review" 'idle 2 :done-seq 2 :settled-seq 2 :options '(:parent "lead"))
      (mk "failure" "Build" 'idle 3 :done-seq 2 :failed t :options '(:parent "lead"))
      (mk "busy" "Check" 'running 10 :options '(:parent "lead"))
      (romacs-agent-ui--summarize-children lead)
      (let* ((rows (romacs-agent-board-tests--activity-rows (romacs-agent-board-tests--activity lead)))
             (busy (cdar rows))
             (menu (romacs-agent-board-tests--thread-rows lead))
             (done (seq-find (lambda (row) (equal (plist-get row :id) "done")) menu))
             (failure (seq-find (lambda (row) (equal (plist-get row :id) "failure")) menu)))
        (should (equal (mapcar #'car rows) '("busy")))
        (should (string-match-p "\\_<Working\\_>" busy))
        (should (text-property-not-all 0 (length busy) 'romacs-agent-worker nil busy))
        (should (equal (romacs-agent-board-tests--thread-states menu)
                       '(("failure" failed) ("busy" working) ("idle" idle) ("done" completed))))
        (should (equal (romacs-agent-menu--thread-line done)
                       (concat (romacs-agent-glyph 'completed) " Review  Done  done")))
        (should (equal (romacs-agent-menu--thread-line failure)
                       (concat (romacs-agent-glyph 'failure) " Build  Failed  failure")))))))

(ert-deftest romacs-agent-board-activity-shows-live-threads-without-overflow ()
  (romacs-agent-board-tests--with
    (let ((lead (mk "lead" "Lead" 'idle 0)))
      (dotimes (i 4)
        (mk (format "idle-%d" i) (format "Standby %d" i) 'idle i :options '(:parent "lead")))
      (mk "done" "Review" 'idle 5 :done-seq 2 :settled-seq 2 :options '(:parent "lead"))
      (mk "failure" "Build" 'idle 6 :done-seq 2 :failed t :options '(:parent "lead"))
      (mk "busy" "Check" 'running 10 :options '(:parent "lead"))
      (romacs-agent-ui--summarize-children lead)
      (let ((text (romacs-agent-board-tests--activity lead)))
        (should (equal (car (split-string text "\n" t)) "Threads (1)"))
        (should (equal (mapcar #'car (romacs-agent-board-tests--activity-rows text)) '("busy")))
        (should (= (length (split-string text "\n" t)) 2))
        (should-not (string-match-p "\\+[0-9]+ more\\_>" text))))))

(ert-deftest romacs-agent-board-activity-leaves-header-worker-counts-alone ()
  (romacs-agent-board-tests--with
    (let ((lead (mk "lead" "Lead" 'idle 0)))
      (mk "busy" "Check" 'running 10 :options '(:parent "lead"))
      (mk "idle" "Standby" 'idle 1 :options '(:parent "lead"))
      (mk "done" "Review" 'idle 2 :done-seq 2 :options '(:parent "lead"))
      (mk "failure" "Build" 'idle 3 :done-seq 2 :failed t :options '(:parent "lead"))
      (romacs-agent-ui--summarize-children lead)
      (let* ((rows (romacs-agent-children-rows lead))
             (summary (romacs-agent-ui--workers-summary rows)))
        (should (equal (substring-no-properties summary) "1 failed · 1 threads live"))
        (should (equal (mapcar #'car (romacs-agent-board-tests--activity-rows
                                     (romacs-agent-board-tests--activity lead)))
                       '("busy")))
        (should (equal (romacs-agent-board-tests--thread-states (romacs-agent-board-tests--thread-rows lead))
                       '(("failure" failed) ("busy" working) ("idle" idle) ("done" idle))))))))

(ert-deftest romacs-agent-board-activity-and-menu-show-the-same-threads-in-order ()
  (romacs-agent-board-tests--with
    (let ((lead (mk "lead" "Lead" 'idle 0))
          (lane (mk "lane" "Lane" 'idle 2 :options '(:parent "lead"))))
      (mk "idle" "Standby" 'idle 1 :options '(:parent "lead"))
      (mk "busy" "Check" 'running 3 :options '(:parent "lead"))
      (mk "nested" "Builder" 'running 4 :options '(:parent "lane"))
      (romacs-agent-ui--summarize-children lane)
      (romacs-agent-ui--summarize-children lead)
      (with-temp-buffer
        (setq-local romacs-agent-log--session lead)
        (setq-local romacs-agent-log--session-id (romacs-agent-id lead))
        (let ((panel (mapcar #'car (romacs-agent-board-tests--activity-rows
                                   (romacs-agent-board-tests--activity lead))))
              (menu (cl-loop for i below 9
                             while (romacs-agent-menu--worker-label i)
                             collect (aref (romacs-agent-menu--slots) i))))
          (should (equal menu panel))
          (should (equal panel '("busy" "lane")))
          (should (equal (romacs-agent-board-tests--thread-states (romacs-agent-menu--thread-rows))
                         '(("busy" working) ("lane" waiting) ("idle" idle)))))))))

(defmacro romacs-agent-board-tests--with-store (&rest body)
  "Run BODY with a private SQLite store and worker refresh batch."
  (declare (indent 0))
  `(romacs-agent-board-tests--with
     (let* ((root (make-temp-file "romacs-thread-store-" t))
            (romacs-agent-store--db nil)
            (romacs-agent-ui--unloaded-waiting (make-hash-table :test #'equal))
            (romacs-agent-ui--announced (make-hash-table :test #'eq))
            (romacs-agent-ui--children-changed (make-hash-table :test #'eq))
            (romacs-agent-ui--children-timer nil)
            (romacs-agent-event-functions '(romacs-agent-ui--on-event)))
       (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root)))
         (unwind-protect (progn ,@body)
           (when romacs-agent-ui--children-timer (cancel-timer romacs-agent-ui--children-timer))
           (when (cdr romacs-agent-store--db) (sqlite-close (cdr romacs-agent-store--db)))
           (delete-directory root t))))))

(ert-deftest romacs-agent-board-round-two-reopened-chat-includes-stored-children ()
  (romacs-agent-board-tests--with-store
    (let ((lead (mk "lead" "Lead" 'idle 0 :dir root)))
      (dotimes (i 4)
        (let* ((id (format "stored-%d" i))
               (child (mk id id 'idle i :dir root :done-seq 2 :options '(:parent "lead"))))
          (should (romacs-agent-store--put child nil))
          (remhash id romacs-agent--sessions)))
      (let* ((romacs-agent-log--chats (make-hash-table :test #'equal))
             (chat (romacs-agent-log-chat lead)))
        (unwind-protect
            (with-current-buffer chat
              (should (equal (romacs-agent-board-tests--thread-states (romacs-agent-menu--thread-rows))
                             '(("stored-0" idle) ("stored-1" idle) ("stored-2" idle) ("stored-3" idle))))
              (should-not (romacs-agent-menu--workers))
              (should (equal (romacs-agent-board-tests--activity lead) "")))
          (kill-buffer chat))))))

(ert-deftest romacs-agent-board-round-two-watch-crosses-unloaded-ancestors ()
  (romacs-agent-board-tests--with-store
    (let* ((lead (mk "lead" "Lead" 'detached 0 :dir (expand-file-name "lead" root)))
           (middle (mk "middle" "Middle" 'detached 1 :dir (expand-file-name "middle" root) :options '(:parent "lead")))
           (lane (mk "lane" "Lane" 'detached 2 :dir (expand-file-name "lane" root) :options '(:parent "middle")))
           (writer (mk "writer" "Writer" 'idle 3 :dir (expand-file-name "writer" root) :options '(:parent "lane")))
           (romacs-agent-watch--watches (make-hash-table :test #'equal))
           (romacs-agent-watch--timer nil))
      (make-directory (romacs-agent-dir writer))
      (dolist (parent (list middle lane))
        (should (romacs-agent-store--put parent nil))
        (remhash (romacs-agent-id parent) romacs-agent--sessions))
      (romacs-agent--write-json (romacs-agent-watch--file writer)
                               (vector (romacs-mcp--object "unit" "check.service")))
      (unwind-protect
          (progn
            (romacs-agent-watch--restore)
            (romacs-agent-board-tests--flush-worker-rows)
            (should (eq (romacs-agent-ui--state-key lead) 'waiting))
            (should (equal (romacs-agent-board-tests--ids
                            (romacs-agent-board-rows (romacs-agent-summary nil) nil
                                                     (list :project "/p/one" :folds (make-hash-table :test #'equal))))
                           '("/p/one" "lead" "middle" "lane" "writer")))
            (romacs-agent-watch--forget "writer" (gethash "writer" romacs-agent-watch--watches))
            (romacs-agent-board-tests--flush-worker-rows)
            (should (eq (romacs-agent-ui--state-key lead) 'detached)))
        (when romacs-agent-watch--timer (cancel-timer romacs-agent-watch--timer))))))

(ert-deftest romacs-agent-board-round-two-stop-retires-watches ()
  (romacs-agent-board-tests--watch-tree
    (let ((watch (car (gethash "writer" romacs-agent-watch--watches))) told)
      (romacs-agent-stop writer t)
      (should (equal (romacs-agent-watch-unit writer) "build-check.service"))
      (romacs-agent-stop writer)
      (romacs-agent-board-tests--flush-worker-rows)
      (cl-letf (((symbol-function 'romacs-agent-tools--tell) (lambda (&rest _) (setq told t))))
        (romacs-agent-watch--report "writer" watch))
      (should-not told)
      (should-not (gethash "writer" romacs-agent-watch--watches))
      (should-not (file-exists-p (romacs-agent-watch--file writer)))
      (should (equal (mapcar #'romacs-agent-ui--state-key (list lead lane writer)) '(idle idle ended))))))

(ert-deftest romacs-agent-board-failed-retirement-keeps-the-active-watch ()
  (romacs-agent-board-tests--watch-tree
    (let ((file (romacs-agent-watch--file writer))
          (delete (symbol-function 'delete-file)))
      (cl-letf (((symbol-function 'delete-file)
                 (lambda (name &rest args)
                   (if (equal name file) (signal 'file-error (list "Read-only" name))
                     (apply delete name args)))))
        (should-error (romacs-agent-watch--watch
                       (romacs-mcp--object "unit" "build-check.service" "stop" t))
                      :type 'file-error))
      (romacs-agent-board-tests--flush-worker-rows)
      (should (equal (mapcar #'romacs-agent-ui--state-key (list lead lane writer))
                     '(waiting waiting watching)))
      (should romacs-agent-watch--timer)
      (clrhash romacs-agent-watch--watches)
      (romacs-agent-watch--restore)
      (should (equal (romacs-agent-watch-unit writer) "build-check.service"))
      (romacs-agent-watch--watch (romacs-mcp--object "unit" "build-check.service" "stop" t))
      (should-not (file-exists-p file)))))

(ert-deftest romacs-agent-board-relaunch-without-unit-keeps-the-watch ()
  (romacs-agent-board-tests--watch-tree
    (let (continued)
      (should-not (romacs-agent-unit writer))
      (romacs-agent--stop-then writer (lambda () (setq continued t)))
      (should continued)
      (should (equal (romacs-agent-watch-unit writer) "build-check.service"))
      (should (file-exists-p (romacs-agent-watch--file writer))))))

(ert-deftest romacs-agent-board-settling-a-stored-child-refreshes-chat-rows ()
  (romacs-agent-board-tests--with-store
    (let* ((lead (mk "lead" "Lead" 'idle 0 :dir root))
           (dir (expand-file-name "stored" root))
           (child (mk "stored" "Stored" 'idle 1 :dir dir :done-seq 2 :options '(:parent "lead"))))
      (make-directory dir)
      (romacs-agent--write-json (expand-file-name "manifest.json" dir) (romacs-mcp--object "id" "stored"))
      (should (romacs-agent-store--put child nil))
      (remhash "stored" romacs-agent--sessions)
      (romacs-agent-ui--summarize-children lead)
      (should (equal (romacs-agent-board-tests--thread-states (romacs-agent-board-tests--thread-rows lead))
                     '(("stored" idle))))
      (should (equal (romacs-agent-board-tests--activity lead) ""))
      (should (romacs-agent-settle-recorded "stored"))
      (romacs-agent-board-tests--flush-worker-rows)
      (should (romacs-agent-settled-p (romacs-agent-store-row-session "stored")))
      (should (equal (romacs-agent-board-tests--thread-states (romacs-agent-board-tests--thread-rows lead))
                     '(("stored" completed))))
      (should (equal (romacs-agent-board-tests--activity lead) ""))
      (should-not (romacs-agent-loaded "stored")))))

(ert-deftest romacs-agent-board-chat-settle-settles-and-closes ()
  ;; C-c C-o s: the chat's thread settles, its chat goes, and a delegated
  ;; task still at work is said.
  (romacs-agent-board-tests--with-store
    (let* ((lead (mk "lead" "Lead" 'idle 0 :dir root))
           (romacs-agent-log--chats (make-hash-table :test #'equal))
           (said nil))
      (mk "busy" "Check" 'running 3 :options '(:parent "lead"))
      (romacs-agent-ui--summarize-children lead)
      (let ((chat (romacs-agent-log-chat lead)))
        (cl-letf (((symbol-function 'message) (lambda (&rest args) (setq said (apply #'format-message args)))))
          (with-current-buffer chat (romacs-agent-chat-settle)))
        (should-not (buffer-live-p chat))
        (should (romacs-agent-settled-p lead))
        (should (string-match-p "still at work" said))))))

(ert-deftest romacs-agent-board-stored-failure-keeps-its-outcome-in-chat ()
  (romacs-agent-board-tests--with-store
    (let ((lead (mk "lead" "Lead" 'idle 0 :dir root))
          (child (mk "failed" "Build" 'idle 1 :dir root :done-seq 2 :failed t :options '(:parent "lead"))))
      (should (romacs-agent-store--put child nil))
      (remhash "failed" romacs-agent--sessions)
      (romacs-agent-ui--summarize-children lead)
      (should (equal (romacs-agent-board-tests--activity lead) ""))
      (let* ((menu (romacs-agent-board-tests--thread-rows lead))
             (line (romacs-agent-menu--thread-line (car menu))))
        (should (equal (romacs-agent-board-tests--thread-states menu) '(("failed" failed))))
        (should (equal line "✗ Build  Failed  failed"))))))

(provide 'romacs-agent-board-tests)
;;; romacs-agent-board-tests.el ends here
