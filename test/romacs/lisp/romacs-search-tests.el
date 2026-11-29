;;; romacs-search-tests.el --- Isearch with its matches at hand  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-search)
(require 'romacs-search-floater)

(defmacro romacs-search-tests--with (text &rest body)
  "BODY in a shown buffer of TEXT, point at its start, the mode on."
  (declare (indent 1))
  `(let ((buffer (generate-new-buffer "search")) (was romacs-search-mode)
         (search-ring nil) (regexp-search-ring nil) (inhibit-message t) (search-slow-speed -1))
     (unwind-protect
         (save-window-excursion
           (switch-to-buffer buffer)
           (insert ,text)
           (goto-char (point-min))
           (romacs-search-mode 1)
           ,@body)
       (with-current-buffer buffer (when isearch-mode (isearch-done)))
       (unless was (romacs-search-mode -1))
       (kill-buffer buffer))))

(defun romacs-search-tests--keys (keys)
  "Type KEYS; a `quit' they end in is nil."
  (condition-case nil (execute-kbd-macro (kbd keys)) (quit 'quit)))

(defun romacs-search-tests--set (string &optional anchor)
  "Every match of STRING in the current buffer, read from ANCHOR, as a set."
  (let ((isearch-string string) (isearch-case-fold-search t))
    (let ((set (romacs-search-set-make (romacs-search-query) (or anchor (point-min)))))
      (romacs-search-set-scan set)
      set)))

(defun romacs-search-tests--list (set)
  "SET's matches in order of position."
  (cl-loop for i from (romacs-search-set-first set) to (romacs-search-set-last set)
           collect (romacs-search-set-ref set i)))

(defun romacs-search-tests--loop (string)
  "The matches of STRING a `re-search-forward' loop finds."
  (save-excursion
    (goto-char (point-min))
    (let ((case-fold-search t) (search-spaces-regexp search-whitespace-regexp) found)
      (while (re-search-forward (regexp-quote string) nil t)
        (push (cons (match-beginning 0) (match-end 0)) found))
      (nreverse found))))

(defmacro romacs-search-tests--session (string &rest body)
  "BODY with `session' a search for STRING, all its matches found."
  (declare (indent 1))
  `(progn (isearch-forward nil t)
          (isearch-yank-string ,string)
          (let ((session romacs-search--session))
            (romacs-search-set-scan (romacs-search--shown session))
            (unwind-protect (progn ,@body) (isearch-done)))))

;;; The set

(ert-deftest romacs-search-set-is-the-search-loop-s ()
  "A set read from any anchor holds what a search loop over the text finds."
  (let ((random-state (random "romacs-search")))
    (ignore random-state)
    (dotimes (_ 60)
      (with-temp-buffer
        (dotimes (_ (random 400))
          (insert (aref ["ab" "é" "xyz " "\n" "AB" "\200" "b  c" "日本" "\t"] (random 9))))
        (when (= 0 (random 3)) (narrow-to-region (1+ (random (buffer-size))) (point-max)))
        (let ((loop (romacs-search-tests--loop "ab")))
          (dolist (anchor (cons (point-min) (mapcar #'car loop)))
            (let ((set (romacs-search-tests--set "ab" anchor)))
              (should (equal (romacs-search-tests--list set) loop))
              (should (romacs-search-set-done-p set))
              (cl-loop for match in loop for place from 1
                       do (let ((index (romacs-search-set-index set (car match))))
                            (should (equal match (romacs-search-set-ref set index)))
                            (should (= place (romacs-search-set-place set index))))))))))))

(ert-deftest romacs-search-set-counts-0-1-30-10000-a-million ()
  (with-temp-buffer
    (dotimes (i 1000000)
      (insert "m" (cond ((= i 7) " one") (t "")) (if (< i 30) " thirty" "") (if (< i 10000) " tenk" "") "\n"))
    (dolist (want '(("none" . 0) ("one" . 1) ("thirty" . 30) ("tenk" . 10000)))
      (should (= (cdr want) (romacs-search-set-count (romacs-search-tests--set (car want))))))
    (let ((set (romacs-search-tests--set "m" 500001)))
      (should (= 1000000 (romacs-search-set-count set)))
      (should (= 1 (romacs-search-set-place set (romacs-search-set-first set)))))))

(ert-deftest romacs-search-set-is-found-in-slices-that-input-ends ()
  (with-temp-buffer
    (dotimes (_ 5000) (insert "ab\n"))
    (let* ((isearch-string "ab")
           (set (romacs-search-set-make (romacs-search-query) (point-min))))
      (let ((unread-command-events (list ?x)))
        (should-not (romacs-search-set-scan set 10))
        (should (= 0 (romacs-search-set-count set))))
      (should-not (romacs-search-set-scan set 10 (lambda () (>= (romacs-search-set-count set) 100))))
      (should (<= 100 (romacs-search-set-count set) 200))
      (should (romacs-search-set-scan set))
      (should (= 5000 (romacs-search-set-count set)))
      (should (equal (romacs-search-tests--list set) (romacs-search-tests--loop "ab"))))))

(ert-deftest romacs-search-set-takes-isearch-s-filter ()
  "Text hidden for good is not matched, text that opens is; `inhibit-isearch' hides."
  (with-temp-buffer
    (insert "ab\nab\nab\nab\n")
    (put-text-property 1 3 'invisible t)
    (put-text-property 4 6 'inhibit-isearch t)
    (let ((fold (make-overlay 7 9)))
      (overlay-put fold 'invisible t)
      (let ((isearch-invisible 'open))
        (should (equal '(10) (mapcar #'car (romacs-search-tests--list (romacs-search-tests--set "ab")))))
        (overlay-put fold 'isearch-open-invisible #'delete-overlay)
        (should (equal '(7 10) (mapcar #'car (romacs-search-tests--list (romacs-search-tests--set "ab"))))))
      (let ((isearch-invisible t))
        (should (equal '(1 7 10) (mapcar #'car (romacs-search-tests--list (romacs-search-tests--set "ab"))))))
      (let ((isearch-filter-predicate (lambda (start _) (> start 7))) (isearch-invisible t))
        (should (equal '(10) (mapcar #'car (romacs-search-tests--list (romacs-search-tests--set "ab")))))))))

(ert-deftest romacs-search-set-narrows-by-terms-on-the-line ()
  (with-temp-buffer
    (insert "foo one\nfoo two\nbar two\nfoo Two three\n")
    (let ((set (romacs-search-tests--set "foo")))
      (cl-flet ((lines (terms) (let ((narrowed (romacs-search-set-narrow set terms)))
                                 (romacs-search-set-scan narrowed)
                                 (mapcar (lambda (m) (line-number-at-pos (car m)))
                                         (romacs-search-tests--list narrowed)))))
        (should (equal '(2 4) (lines "two")))
        (should (equal '(4) (lines "Two")))
        (should (equal '(4) (lines "two thr")))
        (should (equal '(1) (lines "!two")))
        (should (equal '(1 2 4) (lines "")))))))

(ert-deftest romacs-search-set-knows-a-changed-text ()
  (with-temp-buffer
    (insert "ab ab")
    (let ((set (romacs-search-tests--set "ab")))
      (should (romacs-search-set-current-p set))
      (save-restriction (narrow-to-region 2 4) (should-not (romacs-search-set-current-p set)))
      (insert "ab")
      (should-not (romacs-search-set-current-p set)))))

;;; Keys

(defconst romacs-search-tests--text
  (mapconcat (lambda (i) (format "line %d foo%s\n" i (if (= 0 (% i 10)) " ten" ""))) (number-sequence 1 30) ""))

(defun romacs-search-tests--line () (line-number-at-pos))

(ert-deftest romacs-search-plain-keys-are-isearch-s ()
  "Where typing, repeating and leaving end is the same with the mode off."
  (dolist (keys '("C-s f o o RET" "C-s f o o C-s C-s RET" "C-s f o o C-s C-r RET" "C-r f o o RET"
                  "C-s f o o C-s C-a" "C-s f o o DEL DEL l RET" "C-s o o C-w RET" "C-M-s f . o C-s RET"
                  "C-s f o o RET C-s C-s RET" "C-s n o p e C-g C-g" "C-s f o o C-n" "C-s 1 TAB DEL RET"
                  "C-s f o o M-c C-s RET" "M-s w f o o RET C-s C-s C-s RET"))
    (cl-flet ((run () (list (romacs-search-tests--keys keys) (point) (mark t) search-ring regexp-search-ring
                            isearch-string isearch-success isearch-other-end isearch-forward)))
      (let ((on (romacs-search-tests--with romacs-search-tests--text (run)))
            (off (romacs-search-tests--with romacs-search-tests--text
                   (romacs-search-mode -1) (prog1 (run) (romacs-search-mode 1)))))
        (unless (string-match-p "C-g\\|TAB" keys) (should (equal (cons keys on) (cons keys off))))))))

(ert-deftest romacs-search-down-opens-then-moves ()
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o <down> RET")
    (should (= 1 (romacs-search-tests--line))))
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o <down> <down> C-n <down> C-p RET")
    (should (= 3 (romacs-search-tests--line)))
    (should (equal (mark t) (point-min))))
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o <down> <up> RET")
    (should (= 30 (romacs-search-tests--line)))))

(ert-deftest romacs-search-a-pick-is-a-step-of-isearch ()
  "After moving by match Isearch's state is as after repeating, and DEL goes back."
  (cl-flet ((state (keys) (romacs-search-tests--with romacs-search-tests--text
                            (let (seen)
                              (add-hook 'isearch-mode-end-hook
                                        (lambda () (push (list (point) isearch-other-end isearch-success isearch-forward
                                                               (seq-map #'+ (seq-filter #'number-or-marker-p isearch-match-data)))
                                                         seen))
                                        nil t)
                              (execute-kbd-macro (kbd keys))
                              (should seen)
                              seen))))
    (should (equal (state "C-s f o o C-s C-s") (state "C-s f o o <down> C-n C-n")))
    (should (equal (state "C-s f o o C-s") (state "C-s f o o <down> C-n C-n DEL")))
    (should (equal (state "C-s f o o C-s C-s C-s") (state "C-s f o o <down> C-n C-n C-s"))))
  (romacs-search-tests--with romacs-search-tests--text
    (goto-char (point-max))
    (romacs-search-tests--keys "C-r f o o <down> C-p C-r RET")
    (should (= 28 (romacs-search-tests--line)))
    (should (looking-at "foo"))))

(ert-deftest romacs-search-narrows-and-back ()
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o TAB t e n RET")
    (should (= 10 (romacs-search-tests--line))))
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o TAB t e n C-n C-s RET")
    (should (= 30 (romacs-search-tests--line))))
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o TAB t e n C-n C-n C-n RET")
    (should (= 10 (romacs-search-tests--line))))
  (romacs-search-tests--with romacs-search-tests--text
    ;; Past its first character DEL leaves the terms, and typing is the pattern's again.
    (romacs-search-tests--keys "C-s f o o TAB t DEL DEL SPC t e n RET")
    (should (equal isearch-string "foo ten"))
    (should (= 10 (romacs-search-tests--line))))
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o TAB ! t e n C-r RET")
    (should (= 29 (romacs-search-tests--line))))
  (romacs-search-tests--with "a\tb\n"
    (romacs-search-tests--keys "C-s a C-q TAB RET")
    (should (= 3 (point)))))

(ert-deftest romacs-search-quit-goes-all-the-way-back ()
  (dolist (keys '("C-s f o o C-g" "C-s f o o C-s C-s C-g" "C-s f o o <down> C-n C-n C-g" "C-s f o o n o p e C-g"
                  "C-s f o o TAB t e n C-g" "C-M-s f \\ ( C-g" "C-s 2 9 ESC ESC ESC"))
    (romacs-search-tests--with romacs-search-tests--text
      (goto-char (point-min)) (forward-line 4)
      (let ((point (point)) (start (progn (forward-line -2) (point))))
        (push-mark (point-max) t t)
        (goto-char point)
        (set-window-start nil start)
        (set-window-hscroll nil 3)
        (should (eq 'quit (romacs-search-tests--keys keys)))
        (should-not isearch-mode)
        (should (= point (point)))
        (should (= start (window-start)))
        (should (= 3 (window-hscroll)))
        (should (= (point-max) (mark t)))
        (should mark-active)
        (should-not romacs-search--session)))))

(ert-deftest romacs-search-quit-closes-what-opened ()
  (require 'outline)
  (romacs-search-tests--with "* a\nbody one\n* b\nbody two\n"
    (outline-mode)
    (outline-hide-sublevels 1)
    (goto-char (point-min))
    (romacs-search-tests--keys "C-s t w o C-g")
    (should (= 1 (point)))
    (goto-char (point-max))
    (search-backward "two")
    (should (invisible-p (point)))))

(ert-deftest romacs-search-quit-follows-the-text ()
  "A text that changed meanwhile: the place is the same text's."
  (romacs-search-tests--with "one two three"
    (goto-char 5)
    (isearch-forward nil t)
    (isearch-yank-string "th")
    (save-excursion (goto-char 1) (insert "zero "))
    (condition-case nil (romacs-search-abort) (quit nil))
    (should (= 10 (point)))))

(ert-deftest romacs-search-a-macro-replays ()
  "A macro made with the floater's keys does the same without it."
  (romacs-search-tests--with romacs-search-tests--text
    (let ((macro (kbd "C-s f o o <down> C-n TAB t e n RET C-a X")))
      (execute-kbd-macro macro 3)
      (should (equal '(10 20 30)
                     (progn (goto-char (point-min))
                            (cl-loop while (re-search-forward "^X" nil t) collect (line-number-at-pos))))))))

(ert-deftest romacs-search-edits-the-string-and-still-goes-back ()
  (romacs-search-tests--with romacs-search-tests--text
    (goto-char 9)
    (romacs-search-tests--keys "C-s f o M-e o RET C-s C-g")
    (should (= 9 (point)))))

;;; What reviews found

(ert-deftest romacs-search-quit-keeps-the-mark-a-text-change-moved ()
  (romacs-search-tests--with "one two three"
    (goto-char 5)
    (setq mark-ring nil)
    (isearch-forward nil t)
    (isearch-yank-string "th")
    (save-excursion (goto-char 1) (insert "zero "))
    (condition-case nil (romacs-search-abort) (quit nil))
    (should (= 10 (point)))
    (should-not (mark t))
    (should-not mark-ring)))

(ert-deftest romacs-search-a-search-inside-a-suspended-one-is-its-own ()
  (romacs-search-tests--with "a foo foo"
    (goto-char 2)
    (isearch-forward nil t)
    (isearch-yank-string "foo")
    (with-isearch-suspended
     (with-temp-buffer
       (insert "bar bar")
       (save-window-excursion
         (switch-to-buffer (current-buffer))
         (goto-char 1)
         (isearch-forward nil t)
         (isearch-yank-string "bar")
         (should romacs-search--session)
         (isearch-done)
         (setq isearch-new-string "foo" isearch-new-message "foo"))))
    (should isearch-mode)
    (condition-case nil (romacs-search-abort) (quit nil))
    (should (= 2 (point)))
    (should-not romacs-search--suspended)))

(ert-deftest romacs-search-ends-with-its-buffer-and-with-the-mode ()
  (romacs-search-tests--with "foo foo"
    (let ((other (generate-new-buffer "other")) (noninteractive nil) (isearch-lazy-highlight nil) timers)
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (switch-to-buffer other)
        (insert "foo foo")
        (goto-char 1)
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (setq timers (list (romacs-search-session-timer romacs-search--session)))
        (let ((session romacs-search--session))
          (kill-buffer other)
          (should-not romacs-search--session)
          (dolist (timer timers) (should-not (memq timer timer-list)))
          (romacs-search--work session)
          (romacs-search--faces session)
          (romacs-search--pause session))))
    (isearch-done)
    (switch-to-buffer buffer)
    (isearch-forward nil t)
    (romacs-search-mode -1)
    (should-not (memq #'romacs-search--changed after-change-functions))
    (should-not (memq #'romacs-search--close kill-buffer-hook))
    (isearch-done)
    (romacs-search-mode 1)))

(ert-deftest romacs-search-leaves-a-window-that-went-away-alone ()
  (romacs-search-tests--with "foo a\nfoo b\n"
    (let ((window (split-window)) (noninteractive nil) (isearch-lazy-highlight nil))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (select-window window)
        (goto-char 1)
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (let ((session romacs-search--session) (unread-command-events (list ?x)))
          (romacs-search-narrow)
          (romacs-search-narrow-char ?b)
          (delete-window window)
          (setq unread-command-events nil)
          (let ((point (point))) (romacs-search--work session) (should (= point (point)))))))))

(ert-deftest romacs-search-moves-over-empty-matches ()
  (romacs-search-tests--with "a\nb\nc"
    (romacs-search-tests--keys "C-M-s ^ <down> C-n C-n RET")
    (should (= 3 (romacs-search-tests--line))))
  (with-temp-buffer
    (insert "aaa")
    (should (equal '((1 . 3) (2 . 4)) (romacs-search-tests--list (romacs-search-tests--set "aa" 2))))))

(ert-deftest romacs-search-a-word-search-lands-on-its-rows ()
  (romacs-search-tests--with "foobar\nfoobaz\nfoo\n"
    (romacs-search-tests--keys "M-s w f o o <down> C-n RET")
    (should (= 2 (romacs-search-tests--line)))))

(ert-deftest romacs-search-moves-in-a-text-its-base-buffer-changed ()
  (romacs-search-tests--with "foo a\nfoo b\nfoo c\n"
    (let ((indirect (make-indirect-buffer buffer "indirect")))
      (unwind-protect
          (progn
            (switch-to-buffer indirect)
            (goto-char 1)
            (isearch-forward nil t)
            (isearch-yank-string "foo")
            (romacs-search-set-scan (romacs-search-session-set romacs-search--session))
            (with-current-buffer buffer (save-excursion (goto-char 1) (insert "a long prefix\n")))
            (romacs-search-open)
            (romacs-search-next)
            (should (looking-at " b"))
            (isearch-done))
        (kill-buffer indirect)))))

(ert-deftest romacs-search-always-shows-as-matches-come-but-not-in-a-macro ()
  (romacs-search-tests--with romacs-search-tests--text
    (let ((noninteractive nil) (isearch-lazy-highlight nil) (romacs-search-floater 'always))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (let ((defining-kbd-macro t))
          (isearch-forward nil t)
          (isearch-yank-string "foo")
          (romacs-search-set-scan (romacs-search-session-set romacs-search--session))
          (romacs-search--refresh romacs-search--session)
          (should-not (romacs-search-session-active romacs-search--session))
          (isearch-done))
        (goto-char (point-min))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (let ((session romacs-search--session))
          (cl-loop repeat 100 until (romacs-search-set-done-p (romacs-search-session-set session))
                   do (romacs-search--work session))
          (should (romacs-search-session-active session)))))))

;;; Found in the second review

(ert-deftest romacs-search-c-g-while-it-waits-gives-the-search-up ()
  (romacs-search-tests--with (concat "foo x\n" (mapconcat (lambda (_) "foo\n") (number-sequence 1 200) ""))
    (goto-char 3)
    (let ((noninteractive nil) (isearch-lazy-highlight nil))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (romacs-search-narrow)
        (let ((unread-command-events (list ?x))) (romacs-search-narrow-char ?z))
        (cl-letf (((symbol-function 'romacs-search-row-p) (lambda (&rest _) (signal 'quit nil))))
          (should (eq 'quit (condition-case nil (romacs-search-exit) (quit 'quit)))))
        (should-not isearch-mode)
        (should (= 3 (point)))))))

(ert-deftest romacs-search-ret-lands-in-a-text-that-changed ()
  (romacs-search-tests--with "foo a\nfoo b\nfoo c\n"
    (let ((noninteractive nil) (isearch-lazy-highlight nil))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (romacs-search-narrow)
        (let ((unread-command-events (list ?x))) (romacs-search-narrow-char ?b))
        (save-excursion (goto-char 1) (insert "a longer prefix\n"))
        (romacs-search-exit)
        (should (looking-at " b"))))))

(ert-deftest romacs-search-narrowed-movement-waits ()
  (romacs-search-tests--with (concat "foo\n" (mapconcat (lambda (_) "foo\n") (number-sequence 1 500) "")
                                     "foo b 1\nfoo b 2\n")
    (let ((noninteractive nil) (isearch-lazy-highlight nil))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (romacs-search-narrow)
        (let ((unread-command-events (list ?x)))
          (romacs-search-narrow-char ?b)
          (romacs-search-next)
          (romacs-search-exit))
        (should (looking-at " b 2"))))))

(ert-deftest romacs-search-quitting-the-edit-prompt-goes-back ()
  (romacs-search-tests--with "foo bar\nfoo\n"
    (goto-char 2)
    (push-mark 6 t)
    (condition-case nil
        (progn (isearch-forward nil t)
               (isearch-yank-string "foo")
               (with-isearch-suspended (signal 'quit nil)))
      (quit nil))
    (should-not isearch-mode)
    (should (= 2 (point)))
    (should (= 6 (mark t)))))

(ert-deftest romacs-search-a-short-window-shows-the-current-row ()
  (romacs-search-tests--with romacs-search-tests--text
    (cl-letf (((symbol-function 'window-body-height) (lambda (&rest _) 8)))
      (romacs-search-tests--session "foo"
        (dotimes (_ 12) (isearch-repeat-forward))
        (romacs-search-floater--scroll session)
        (let ((rows (romacs-search-floater-rows session 40)))
          (should (= 4 (length rows)))
          (should (cl-some #'romacs-search-floater-row-current rows)))))))

(ert-deftest romacs-search-a-hidden-row-keeps-its-match ()
  (romacs-search-tests--with "abcdefghijklmnopqrstuvwxyz z1\n"
    (let ((fold (make-overlay 1 (point-max))))
      (overlay-put fold 'invisible t)
      (overlay-put fold 'isearch-open-invisible #'delete-overlay)
      (overlay-put fold 'isearch-open-invisible-temporary #'ignore)
      (romacs-search-tests--session "z1"
        (overlay-put fold 'invisible t)
        (let ((row (car (romacs-search-floater-rows session 24))))
          (should (string-search "z1" (romacs-search-floater--line row 1 24))))))))

(ert-deftest romacs-search-leaves-translated-input-to-isearch ()
  (romacs-search-tests--with "foo"
    (with-no-warnings
      (setq-local translation-table-for-input (make-char-table 'translation-table)))
    (isearch-forward nil t)
    (should-not romacs-search--session)
    (isearch-done)))

;;; Found in the third review

(ert-deftest romacs-search-moves-though-keys-wait ()
  (romacs-search-tests--with romacs-search-tests--text
    (let ((noninteractive nil) (isearch-lazy-highlight nil) (unread-command-events (list ?x)))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (romacs-search-open)
        (romacs-search-next)
        (should (= 2 (romacs-search-tests--line)))
        (isearch-done)))))

(ert-deftest romacs-search-narrows-in-a-text-trimmed-meanwhile ()
  (romacs-search-tests--with "old one\nold two\nfoo a\nfoo green\nfoo b\n"
    (let ((noninteractive nil) (isearch-lazy-highlight nil))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (romacs-search-narrow)
        (let ((inhibit-read-only t)) (delete-region 1 17))
        (romacs-search-narrow-char ?g)
        (romacs-search-narrow-char ?r)
        (romacs-search-exit)
        (should (looking-at " green"))))))

;;; Where it stays out

(ert-deftest romacs-search-leaves-other-searches-to-isearch ()
  (cl-flet ((session-p () (prog1 (and (progn (isearch-forward nil t) romacs-search--session) t) (isearch-done))))
    (romacs-search-tests--with "foo" (should (session-p)))
    (romacs-search-tests--with "foo"
      (setq-local isearch-search-fun-function (lambda () #'search-forward))
      (should-not (session-p)))
    (romacs-search-tests--with "foo" (romacs-list-mode) (should-not (session-p)))
    (romacs-search-tests--with "foo"
      (add-hook 'isearch-mode-hook (lambda () (setq-local isearch-push-state-function #'ignore)) nil t)
      (should-not (session-p)))
    (require 'misearch)
    (romacs-search-tests--with "foo"
      (let ((multi-isearch-next-buffer-function (lambda (_ _) (current-buffer))))
        (should (memq 'multi-isearch-setup isearch-mode-hook))
        (should-not (session-p))))
    (romacs-search-tests--with "foo" (should (session-p)))))

(defvar romacs-search-tests--history nil)
(defvar romacs-search-tests--read nil)

(defun romacs-search-tests--read ()
  (interactive)
  (setq romacs-search-tests--read
        (list (read-from-minibuffer "x: " nil nil nil 'romacs-search-tests--history))))

(ert-deftest romacs-search-minibuffer-history-is-isearch-s ()
  (romacs-search-tests--with "text"
    (let* ((sessions nil) (romacs-search-tests--history (list "alpha" "beta gamma"))
           (isearch-update-post-hook (cons (lambda () (push romacs-search--session sessions)) isearch-update-post-hook)))
      (local-set-key [f9] #'romacs-search-tests--read)
      (execute-kbd-macro (kbd "<f9> C-r g a m RET RET"))
      (should (equal '("beta gamma") romacs-search-tests--read))
      (should (equal '(nil) (delete-dups sessions))))))

(ert-deftest romacs-search-mode-off-is-as-before ()
  "The mode's keys are gone when it is off, and a key bound meanwhile stays."
  (let ((was romacs-search-mode))
    (romacs-search-mode -1)
    (let ((before (copy-tree (cdr isearch-mode-map))))
      (romacs-search-mode 1)
      (romacs-search-mode -1)
      (cl-flet ((shown () (mapcar (lambda (key) (lookup-key isearch-mode-map key))
                                  (list "\C-g" "\t" "\C-n" "\C-p" [down] [up] "a" [remap isearch-abort]))))
        (let ((now (shown)))
          (setcdr isearch-mode-map before)
          (should (equal now (shown)))))
      (romacs-search-mode 1)
      (define-key isearch-mode-map "\C-n" #'ignore)
      (romacs-search-mode -1)
      (should (eq #'ignore (lookup-key isearch-mode-map "\C-n")))
      (define-key isearch-mode-map "\C-n" nil t))
    (when was (romacs-search-mode 1))))

(ert-deftest romacs-search-keys-do-as-before-without-the-floater ()
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--keys "C-s f o o C-n")
    (should-not isearch-mode)
    (should (= 2 (romacs-search-tests--line))))
  (romacs-search-tests--with romacs-search-tests--text
    (let ((isearch-allow-scroll t))
      (romacs-search-tests--keys "C-s n o p e <down>")
      (should-not isearch-mode))))

;;; Rows

(ert-deftest romacs-search-rows-show-the-current-match-among-its-neighbours ()
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--session "foo"
      (romacs-search-floater--scroll session)
      (let ((rows (romacs-search-floater-rows session 40)))
        (should (= romacs-search-rows (length rows)))
        (should (equal '(1) (cl-loop for r in rows when (romacs-search-floater-row-current r)
                                     collect (romacs-search-floater-row-number r))))
        (should (equal "line 1 foo" (romacs-search-floater-row-text (car rows))))
        (should (equal "1/30" (romacs-search-floater--count session))))
      (dotimes (_ 14) (isearch-repeat-forward))
      (romacs-search-floater--scroll session)
      (let* ((rows (romacs-search-floater-rows session 40))
             (at (cl-position-if #'romacs-search-floater-row-current rows)))
        (should (<= 2 at (- romacs-search-rows 3)))
        (should (= 15 (romacs-search-floater-row-number (nth at rows))))
        (should (equal "15/30" (romacs-search-floater--count session)))))))

(ert-deftest romacs-search-rows-cut-a-long-line-around-its-match ()
  (romacs-search-tests--with (concat (make-string 500 ?x) "needle" (make-string 500 ?y) "\n")
    (romacs-search-tests--session "needle"
      (let ((row (car (romacs-search-floater-rows session 60))))
        (should (<= (length (romacs-search-floater-row-text row)) 64))
        (should (equal "needle" (substring-no-properties (romacs-search-floater-row-text row)
                                                         (romacs-search-floater-row-from row)
                                                         (romacs-search-floater-row-to row))))
        (let ((line (romacs-search-floater--line row 1 60)))
          (should (string-search "needle" line))
          (should (<= (string-width line) 61)))))))

(ert-deftest romacs-search-rows-cut-a-wide-line-around-its-match ()
  (romacs-search-tests--with (concat (make-string 30 ?猫) "needle" (make-string 30 ?猫) "\n")
    (romacs-search-tests--session "needle"
      (let* ((row (car (romacs-search-floater-rows session 60))) (line (romacs-search-floater--line row 1 60)))
        (should (string-search "needle" line))
        (should (<= (string-width line) 61))))))

(ert-deftest romacs-search-rows-say-what-a-match-is-in ()
  (romacs-search-tests--with "(defun alpha ()\n  (foo))\n\n(cl-defun beta ()\n  (foo))\n"
    (emacs-lisp-mode)
    (romacs-search-tests--session "foo"
      (should (equal '("alpha" "beta") (mapcar #'romacs-search-floater-row-context
                                               (romacs-search-floater-rows session 80))))
      (should (equal '(nil nil) (mapcar #'romacs-search-floater-row-context
                                        (romacs-search-floater-rows session 40))))))
  (romacs-search-tests--with "foo\n"
    (romacs-search-tests--session "foo"
      (should-not (romacs-search-floater-row-context (car (romacs-search-floater-rows session 80)))))))

(ert-deftest romacs-search-head-is-as-wide-as-asked ()
  (romacs-search-tests--with romacs-search-tests--text
    (romacs-search-tests--session "foo"
      (should (equal (concat "foo" (make-string 23 ?\s) "1/30") (substring-no-properties (romacs-search-floater--head session 30))))
      (should (= 8 (string-width (romacs-search-floater--head session 8)))))))

;;; Slices

(ert-deftest romacs-search-finds-in-slices-and-says-the-count ()
  (romacs-search-tests--with romacs-search-tests--text
    (let ((noninteractive nil) (isearch-lazy-count nil) (isearch-lazy-highlight nil) (said 0))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore)
                (lazy-count-update-hook (list (lambda () (setq said (1+ said))))))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (let ((session romacs-search--session))
          (should (timerp (romacs-search-session-timer session)))
          (should (timerp (romacs-search-session-pause session)))
          (cl-loop repeat 100 until (romacs-search-set-done-p (romacs-search-session-set session))
                   do (romacs-search--work session))
          (should (= 30 isearch-lazy-count-total))
          (should (= 1 isearch-lazy-count-current))
          (should (> said 0))
          ;; The text changes under it: the set starts over.
          (should-not (romacs-search-session-timer session))
          (save-excursion (goto-char (point-max)) (insert "foo"))
          (should (timerp (romacs-search-session-timer session)))
          (romacs-search--work session)
          (cl-loop repeat 100 until (romacs-search-set-done-p (romacs-search-session-set session))
                   do (romacs-search--work session))
          (should (= 31 isearch-lazy-count-total))
          (let ((timers (list (romacs-search-session-timer session) (romacs-search-session-pause session))))
            (isearch-done)
            (dolist (timer timers)
              (should-not (or (memq timer timer-list) (memq timer timer-idle-list))))))))))

(ert-deftest romacs-search-an-unfinished-regexp-has-no-matches ()
  (romacs-search-tests--with romacs-search-tests--text
    (let ((noninteractive nil) (isearch-lazy-highlight nil))
      (isearch-forward-regexp nil t)
      (isearch-yank-string "foo")
      (should (romacs-search-session-set romacs-search--session))
      (isearch-process-search-string "\\(" "\\(")
      (should isearch-error)
      (should-not (romacs-search-session-set romacs-search--session))
      (should-not isearch-lazy-count-total)
      (isearch-process-search-string "o\\)" "o\\)"))))

(ert-deftest romacs-search-narrows-in-slices ()
  "A term's match is landed on when a slice finds it; leaving waits for it."
  (romacs-search-tests--with (concat (mapconcat (lambda (_) "foo\n") (number-sequence 1 5000) "") "foo last\n")
    (let ((noninteractive nil) (isearch-lazy-highlight nil) (romacs-search--slice 0)
          (found 0))
      (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore))
        (isearch-forward nil t)
        (isearch-yank-string "foo")
        (romacs-search-narrow)
        (let ((session romacs-search--session) (unread-command-events (list ?x)))
          (dolist (char (append "last" nil)) (romacs-search-narrow-char char))
          (should (romacs-search-session-seeking session))
          (should (= 1 (line-number-at-pos)))
          (setq found (romacs-search-set-count (romacs-search-session-narrowed session)))
          (should (= 0 found))
          (romacs-search-exit))
        (should-not isearch-mode)
        (should (= 5001 (line-number-at-pos)))))))

(ert-deftest romacs-search-pause-shows-only-what-is-out-of-sight ()
  (romacs-search-tests--with (concat "foo\nfoo\n" (make-string 200 ?\n))
    (cl-letf (((symbol-function 'romacs-search-floater-show) #'ignore)
              ((symbol-function 'window-end) (lambda (&rest _) 100)))
      (romacs-search-tests--session "foo"
        (romacs-search--pause session)
        (should-not (romacs-search-session-active session)))
      (save-excursion (goto-char (point-max)) (insert "foo"))
      (romacs-search-tests--session "foo"
        (romacs-search--pause session)
        (should (romacs-search-session-active session))))))

(provide 'romacs-search-tests)
;;; romacs-search-tests.el ends here
