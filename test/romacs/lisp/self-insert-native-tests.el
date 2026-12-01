;;; self-insert-native-tests.el --- Self-insertion's native path keeps GNU's answers -*- lexical-binding: t; -*-

;; self-insert-command amalgamates undo, inserts and runs
;; `post-self-insert-hook' natively when the Lisp it stands for would do
;; nothing more.  These cases hold GNU's results (the pinned oracle's),
;; on that path and on each way off it.

(require 'ert)
(require 'elec-pair)
(require 'electric)

(defun self-insert-native-tests--typed (keys)
  "Type KEYS into a fresh buffer with undo; its text and undo list."
  (let ((buffer (get-buffer-create " *self-insert-native*")))
    (unwind-protect
        (save-window-excursion
          (switch-to-buffer buffer)
          (erase-buffer)
          (buffer-enable-undo)
          (setq buffer-undo-list nil)
          (execute-kbd-macro (make-string 45 ?x))
          (execute-kbd-macro (kbd keys))
          (execute-kbd-macro "yz")
          (list (buffer-string) buffer-undo-list))
      (kill-buffer buffer))))

(defconst self-insert-native-tests--gnu
  '("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxyz"
    ((43 . 45) nil ("x" . -43) ("x" . -44) ("x" . -45) 46 nil (43 . 46) nil (22 . 43) nil (1 . 22) (t . 0)))
  "GNU's text and undo list for 45 typed x, three DEL and yz.")

(ert-deftest self-insert-native-amalgamates-undo-as-gnu ()
  (should (equal (self-insert-native-tests--typed "DEL DEL DEL")
                 self-insert-native-tests--gnu)))

(ert-deftest self-insert-native-advised-amalgamation-runs-the-lisp ()
  (let ((calls 0))
    (let ((count (lambda (&rest _) (setq calls (1+ calls)))))
      (advice-add 'undo-auto-amalgamate :before count)
      (unwind-protect
          (should (equal (self-insert-native-tests--typed "DEL DEL DEL")
                         self-insert-native-tests--gnu))
        (advice-remove 'undo-auto-amalgamate count)))
    ;; 45 + 3 + 2 amalgamating commands.
    (should (= calls 50))))

(ert-deftest self-insert-native-electric-indent-char-indents ()
  (with-temp-buffer
    (let ((indented 0))
      (setq-local indent-line-function (lambda () (setq indented (1+ indented))))
      (setq-local electric-indent-chars '(?x))
      (let ((electric-indent-mode t)
            (post-self-insert-hook (list #'electric-indent-post-self-insert-function)))
        (self-insert-command 1 ?a)
        (self-insert-command 1 ?x))
      (should (equal (buffer-string) "ax"))
      (should (= indented 1)))))

(ert-deftest self-insert-native-electric-pair-pairs-and-stays-quiet ()
  (with-temp-buffer
    (emacs-lisp-mode)
    (let ((electric-pair-mode t)
          (post-self-insert-hook (list #'electric-pair-post-self-insert-function
                                       #'electric-pair-open-newline-between-pairs-psif)))
      (self-insert-command 1 ?a)
      (self-insert-command 1 ?\()
      (self-insert-command 1 ?b))
    (should (equal (buffer-string) "a(b)"))
    (should (= (point) 4))))

(ert-deftest self-insert-native-blink-paren-reaches-the-function ()
  (with-temp-buffer
    (emacs-lisp-mode)
    (insert "(a")
    (let* ((blinked 0)
           (blink-paren-function (lambda () (setq blinked (1+ blinked))))
           (noninteractive nil)
           (executing-kbd-macro nil)
           (post-self-insert-hook (list #'blink-paren-post-self-insert-function)))
      (self-insert-command 1 ?b)
      (self-insert-command 1 ?\))
      (should (= blinked 1)))))

(ert-deftest self-insert-native-watched-amalgamation-is-heard-in-order ()
  "Watchers of the amalgamation flag and the undo list hear GNU's writes,
each once and in order: the native path leaves watched variables to Lisp."
  (let ((log nil) (buffer (get-buffer-create " *self-insert-native-watch*")))
    (unwind-protect
        (save-window-excursion
          (switch-to-buffer buffer)
          (buffer-enable-undo)
          (setq buffer-undo-list nil)
          (let ((w (lambda (sym val op _where)
                     (push (list sym val op (length buffer-undo-list)) log))))
            (add-variable-watcher 'undo-auto--this-command-amalgamating w)
            (add-variable-watcher 'buffer-undo-list w)
            (unwind-protect (execute-kbd-macro "abc")
              (remove-variable-watcher 'undo-auto--this-command-amalgamating w)
              (remove-variable-watcher 'buffer-undo-list w)))
          (should (equal (list (buffer-string) (nreverse log))
                         '("abc" ((undo-auto--this-command-amalgamating nil set 0)
                                  (undo-auto--this-command-amalgamating t set 0)
                                  (undo-auto--this-command-amalgamating nil set 2)
                                  (undo-auto--this-command-amalgamating t set 3)
                                  (buffer-undo-list ((1 . 4) (t . 0)) set 3)
                                  (undo-auto--this-command-amalgamating nil set 2)
                                  (undo-auto--this-command-amalgamating t set 3)
                                  (buffer-undo-list ((1 . 4) (t . 0)) set 3))))))
      (kill-buffer buffer))))

(provide 'self-insert-native-tests)
;;; self-insert-native-tests.el ends here
