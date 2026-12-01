;;; change-native-tests.el --- The native change bracket keeps GNU's answers -*- lexical-binding: t; -*-

;; Insertions and deletions run their before- and after-change hooks from
;; native code, and `syntax-ppss-flush-cache' as a before-change member runs
;; as its native twin while syntax.el's definitions are the world's own.
;; These cases hold the pinned GNU oracle's results, on the twin and with
;; the Lisp definition advised.

(require 'ert)
(require 'syntax)

(defun change-native-tests--ppss-run ()
  "Edits around a populated `syntax-ppss' cache; the cache after each."
  (with-temp-buffer
    (emacs-lisp-mode)
    (insert "(a (b) \"s\" c)\n(d (e\n  f))\n;; x\n(g \"h\")\n(i)\n")
    (let ((states nil) (syntax-ppss-max-span 6))
      (dolist (edit '((insert 30) (insert 3) (delete 2 4) (insert 1) (delete 20 22) (insert 36)))
        (syntax-ppss 34)
        (syntax-ppss 25)
        (syntax-ppss 12)
        (push (list 'before (copy-tree syntax-ppss-wide) syntax-propertize--done) states)
        (if (eq (car edit) 'insert)
            (progn (goto-char (cadr edit)) (insert "x"))
          (delete-region (cadr edit) (nth 2 edit)))
        (push (list (car edit) (copy-tree syntax-ppss-wide) syntax-propertize--done
                    (local-variable-p 'syntax-propertize--done))
              states))
      (nreverse states))))

(defconst change-native-tests--ppss-gnu
  '((before ((12 1 1 8 nil nil nil 0 nil nil (1) nil) (34 1 32 33 nil nil nil 0 nil nil (32) nil) (25 1 15 18 nil nil nil 1 nil nil (15) nil) (12 1 1 8 nil nil nil 0 nil nil (1) nil)) 44) (insert ((12 1 1 8 nil nil nil 0 nil nil (1) nil) (25 1 15 18 nil nil nil 1 nil nil (15) nil) (12 1 1 8 nil nil nil 0 nil nil (1) nil)) 30 t) (before ((12 1 1 8 nil nil nil 0 nil nil (1) nil) (25 1 15 18 nil nil nil 1 nil nil (15) nil) (12 1 1 8 nil nil nil 0 nil nil (1) nil)) 45) (insert ((nil 1 1 8 nil nil nil 0 nil nil (1) nil)) 3 t) (before ((12 1 1 9 nil nil nil 0 nil nil (1) nil) (34 0 nil 16 nil nil nil 0 nil nil nil nil) (25 2 19 24 nil nil nil 1 nil nil (16 19) nil) (12 1 1 9 nil nil nil 0 nil nil (1) nil)) 46) (delete ((nil 1 1 9 nil nil nil 0 nil nil (1) nil)) 2 t) (before ((12 1 1 11 nil nil nil 0 nil nil (1) nil) (34 1 32 33 nil nil nil 0 nil nil (32) nil) (25 0 nil 14 nil nil nil 0 nil nil nil nil) (12 1 1 11 nil nil nil 0 nil nil (1) nil)) 44) (insert (nil) 1 t) (before ((12 1 2 8 nil nil nil 0 nil nil (2) nil) (34 1 33 nil nil nil nil 0 nil nil (33) nil) (25 1 15 18 nil nil nil 1 nil nil (15) nil) (12 1 2 8 nil nil nil 0 nil nil (2) nil)) 45) (delete ((12 1 2 8 nil nil nil 0 nil nil (2) nil) (12 1 2 8 nil nil nil 0 nil nil (2) nil)) 20 t) (before ((12 1 2 8 nil nil nil 0 nil nil (2) nil) (12 1 2 8 nil nil nil 0 nil nil (2) nil)) 43) (insert ((12 1 2 8 nil nil nil 0 nil nil (2) nil) (12 1 2 8 nil nil nil 0 nil nil (2) nil)) 36 t))
  "GNU's `syntax-ppss' cache around each edit.")

(ert-deftest change-native-ppss-flush-as-gnu ()
  (should (equal (change-native-tests--ppss-run) change-native-tests--ppss-gnu)))

(ert-deftest change-native-ppss-flush-advised-as-gnu ()
  (let ((calls 0))
    (let ((count (lambda (&rest _) (setq calls (1+ calls)))))
      (advice-add 'syntax-ppss-flush-cache :before count)
      (unwind-protect
          (should (equal (change-native-tests--ppss-run) change-native-tests--ppss-gnu))
        (advice-remove 'syntax-ppss-flush-cache count)))
    (should (= calls 12))))

(ert-deftest change-native-ppss-flush-inside-propertize ()
  "Inside `syntax-propertize' the flush leaves `syntax-propertize--done'."
  (with-temp-buffer
    (insert "abc")
    (setq syntax-propertize--done most-positive-fixnum)
    (add-hook 'before-change-functions #'syntax-ppss-flush-cache nil t)
    (goto-char 2)
    (insert "x")
    (should (eq syntax-propertize--done most-positive-fixnum))))

(ert-deftest change-native-hooks-run-with-undo ()
  "A hooked insertion with undo on records what GNU records."
  (with-temp-buffer
    (buffer-enable-undo)
    (insert "abcdef")
    (setq buffer-undo-list nil)
    (let ((log nil))
      (add-hook 'before-change-functions (lambda (b e) (push (list 'before b e) log)) nil t)
      (add-hook 'after-change-functions (lambda (b e l) (push (list 'after b e l) log)) nil t)
      (goto-char 3)
      (insert "x")
      (insert "y")
      (delete-char -1)
      (should (equal (nreverse log)
                     '((before 3 3) (after 3 4 0) (before 4 4) (after 4 5 0)
                       (before 4 5) (after 4 4 1))))
      (should (equal buffer-undo-list '(("y" . -4) (3 . 5)))))))

;; A watcher of `inhibit-modification-hooks' hears its binding around
;; every hook that runs, and an escape from a hook unbinds it.  GNU also
;; binds it in a protocol phase that runs no Lisp, which only a watcher
;; can hear; Romacs binds only around the Lisp it calls.
(ert-deftest change-native-watched-inhibition-binds-around-each-hook ()
  (with-temp-buffer
    (insert "abc")
    (let* ((log nil)
           (watch (lambda (_symbol value operation _where)
                    (push (list operation value) log))))
      (add-hook 'after-change-functions
                (lambda (b e l)
                  (push (list 'after b e l inhibit-modification-hooks) log)
                  (when (= l 1) (throw 'change-native-out 'out)))
                nil t)
      (add-variable-watcher 'inhibit-modification-hooks watch)
      (unwind-protect
          (progn
            (goto-char 2)
            (insert "x")
            (should (eq (catch 'change-native-out (delete-region 1 2)) 'out))
            (should (null inhibit-modification-hooks))
            ;; Each hook call comes between the binding's `let' and its
            ;; end (GNU reports a forwarded variable's unbinding as `set').
            (let ((log (nreverse log)) (calls 0))
              (while log
                (when (eq (car (car log)) 'after)
                  (setq calls (1+ calls))
                  (should (equal (car (cdr log)) '(set nil))))
                (when (eq (car (car (cdr log))) 'after)
                  (should (equal (car log) '(let t))))
                (setq log (cdr log)))
              (should (= calls 2))))
        (remove-variable-watcher 'inhibit-modification-hooks watch)))))

;;; change-native-tests.el ends here
