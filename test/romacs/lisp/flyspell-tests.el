;;; flyspell-tests.el --- Spell checking in process -*- lexical-binding: t; -*-

;;; Commentary:
;; Flyspell and ispell over Romacs's spell thread, against a small
;; hunspell dictionary each test writes: finding dictionaries, what
;; shows a misspelling by face (Org, programming modes), correcting,
;; saving to the personal dictionary, and the global mode.

;;; Code:

(require 'ert)
(require 'flyspell)
(require 'checkdoc)

(defvar romacs-spell-include-faces)

(defconst flyspell-tests--words
  '("a" "and" "code" "hello" "is" "paragraph" "some" "the" "this" "verbatim"
    "with" "word" "world" "words")
  "The words of the test dictionary.")

(defmacro flyspell-tests--with-dictionary (&rest body)
  "Run BODY with a dictionary \"tt\" of `flyspell-tests--words' the default.
The personal dictionary is a file of the test's own, `personal'."
  (declare (indent 0) (debug t))
  `(let* ((dir (make-temp-file "flyspell-tests" t))
          (aff (expand-file-name "tt.aff" dir))
          (personal (expand-file-name "personal" dir))
          (ispell-hunspell-dict-paths-alist (list (list "tt" aff)))
          (ispell-dictionary "tt")
          (ispell-personal-dictionary personal))
     (with-temp-file aff (insert "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\n"))
     (with-temp-file (expand-file-name "tt.dic" dir)
       (insert (format "%d\n" (length flyspell-tests--words))
               (mapconcat #'identity flyspell-tests--words "\n") "\n"))
     (unwind-protect (progn ,@body)
       (delete-directory dir t))))

(defun flyspell-tests--words-of (ranges)
  "The buffer's text over RANGES, each (START . END)."
  (mapcar (lambda (r) (buffer-substring-no-properties (car r) (cdr r))) ranges))

(defun flyspell-tests--shown ()
  "The misspelled words of the buffer that show, checked now."
  (romacs-spell-check-region (point-min) (point-max))
  (flyspell-tests--words-of (flyspell--errors (point-min) (point-max))))

(ert-deftest flyspell-tests-dictionaries-are-found ()
  (flyspell-tests--with-dictionary
    (should (equal (mapcar #'car (ispell--languages)) '("tt")))
    (should (equal (nth 3 (car (ispell--languages))) personal))
    ;; Several, by commas; a name not found is an error.
    (should (equal (mapcar #'car (ispell--languages "tt,tt")) '("tt" "tt")))
    (should-error (ispell--languages "zz_ZZ") :type 'user-error)
    ;; DICPATH directories are searched too.
    (let ((ispell-hunspell-dict-paths-alist nil)
          (process-environment (cons (concat "DICPATH=" dir) process-environment)))
      (should (equal (nth 1 (car (ispell--languages "tt"))) aff))
      (should (member "tt" (ispell-valid-dictionary-list))))))

(ert-deftest flyspell-tests-text-is-checked ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (insert "hello wrld, this is a paragraph with some wrods")
      (flyspell-mode 1)
      (should (equal (romacs-spell-languages) '("tt")))
      (should (equal (flyspell-tests--shown) '("wrld" "wrods")))
      (goto-char (point-min))
      (flyspell-goto-next-error)
      (should (looking-at "wrld"))
      (flyspell-goto-next-error)
      (should (looking-at "wrods"))
      (flyspell-mode -1)
      (should-not (romacs-spell-languages)))))

(ert-deftest flyspell-tests-org-skips-links-code-and-blocks ()
  "What `org-mode-flyspell-verify' skipped shows no misspelling."
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (org-mode)
      (insert "#+title: hello wrld\n"
              "A paragraph with a missspelled word.\n"
              "[[https://example.com/qqzz][xxlink]]\n"
              "#+begin_src emacs-lisp\n(setq qqyy 1)\n#+end_src\n"
              "#+begin_example\nqqex\n#+end_example\n"
              "Some ~vvxx~ code and =wwvv= verbatim.\n")
      (font-lock-ensure)
      (flyspell-mode 1)
      (should (equal (flyspell-tests--shown) '("wrld" "missspelled"))))))

(ert-deftest flyspell-tests-prog-mode-checks-comments-and-strings ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (emacs-lisp-mode)
      (insert ";; a commment\n(defun qqzz () \"Some strng.\" nil)\n")
      (font-lock-ensure)
      (flyspell-prog-mode)
      (should (equal (flyspell-tests--shown) '("commment" "strng")))
      ;; Plain `flyspell-mode' checks everything again.
      (flyspell-mode -1)
      (flyspell-mode 1)
      (should (member "qqzz" (flyspell-tests--shown))))))

(ert-deftest flyspell-tests-a-correction-replaces-saves-or-accepts ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (insert "hello wrld")
      (let (offered)
        (cl-letf (((symbol-function 'completing-read)
                   (lambda (_prompt table &rest _)
                     (setq offered (all-completions "" table))
                     "world")))
          (flyspell-correct-word-before-point))
        (should (equal (buffer-string) "hello world"))
        (should (equal (car offered) "world"))
        (should (seq-some (lambda (c) (string-prefix-p "Save" c)) offered)))
      ;; Saving writes the personal dictionary and accepts at once.
      (insert " qqzzy")
      (cl-letf (((symbol-function 'completing-read)
                 (lambda (_prompt table &rest _)
                   (seq-find (lambda (c) (string-prefix-p "Save" c)) (all-completions "" table)))))
        (flyspell-correct-word-before-point))
      (should (equal (buffer-string) "hello world qqzzy"))
      (should (equal (with-temp-buffer (insert-file-contents personal) (buffer-string)) "qqzzy\n"))
      (should (eq (romacs-spell-suggest "qqzzy" (ispell--languages)) t)))))

(ert-deftest flyspell-tests-auto-correct-cycles ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (insert "wrds")
      (let ((suggestions (romacs-spell-suggest "wrds" (ispell--languages))))
        (should (consp suggestions))
        (let ((this-command 'flyspell-auto-correct-word) (last-command nil))
          (flyspell-auto-correct-word))
        (should (equal (buffer-string) (car suggestions)))
        (when (cdr suggestions)
          (let ((this-command 'flyspell-auto-correct-word) (last-command 'flyspell-auto-correct-word))
            (flyspell-auto-correct-word))
          (should (equal (buffer-string) (cadr suggestions))))))))

(ert-deftest flyspell-tests-auto-correct-cycles-past-several-words ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (insert "see alot")
      (cl-letf (((symbol-function 'romacs-spell-suggest) (lambda (&rest _) '("a lot" "alto"))))
        (let ((this-command 'flyspell-auto-correct-word) (last-command nil))
          (flyspell-auto-correct-word))
        (should (equal (buffer-string) "see a lot"))
        (dolist (want '("see alto" "see alot" "see a lot"))
          (let ((this-command 'flyspell-auto-correct-word) (last-command 'flyspell-auto-correct-word))
            (flyspell-auto-correct-word))
          (should (equal (buffer-string) want)))
        ;; A word with no suggestion ends the cycle: C-. again leaves it be.
        (insert " word"))
      (cl-letf (((symbol-function 'romacs-spell-suggest) (lambda (&rest _) t)))
        (dolist (last '(forward-word flyspell-auto-correct-word))
          (let ((this-command 'flyspell-auto-correct-word) (last-command last))
            (flyspell-auto-correct-word))))
      (should (equal (buffer-string) "see a lot word")))))

(ert-deftest flyspell-tests-region-is-corrected-word-by-word ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (insert "wrld and wrds")
      (let ((asked nil))
        (cl-letf (((symbol-function 'completing-read)
                   (lambda (prompt &rest _) (push prompt asked) "")))
          (should (= (ispell-buffer) 2)))
        (should (= (length asked) 2))))))

(ert-deftest flyspell-tests-changing-the-dictionary-follows ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (flyspell-mode 1)
      (should (equal (romacs-spell-languages) '("tt")))
      (ispell-change-dictionary "tt,tt")
      (should (equal ispell-local-dictionary "tt,tt"))
      (should (equal (romacs-spell-languages) '("tt" "tt")))
      (should-error (ispell-change-dictionary "zz_ZZ") :type 'user-error)
      (should (equal ispell-local-dictionary "tt,tt")))))

(ert-deftest flyspell-tests-a-new-major-mode-starts-unchecked ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (flyspell-mode 1)
      (fundamental-mode)
      (should-not flyspell-mode)
      (should-not (romacs-spell-languages)))))

(ert-deftest flyspell-tests-keys-and-prompt ()
  (should (eq (keymap-lookup global-map "M-$") #'ispell-word))
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (cl-letf (((symbol-function 'completing-read) (lambda (&rest _) "tt,tt")))
        (call-interactively #'ispell-change-dictionary))
      (should (equal ispell-local-dictionary "tt,tt"))
      (should-error (ispell-change-dictionary ",") :type 'user-error))))

(ert-deftest flyspell-tests-an-indirect-buffer-shares-checking ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (text-mode)
      (flyspell-mode 1)
      (let ((clone (clone-indirect-buffer nil nil)))
        (unwind-protect
            (progn
              (with-current-buffer clone (fundamental-mode))
              (should (equal (romacs-spell-languages) '("tt"))))
          (kill-buffer clone)))
      ;; The last buffer checking the text takes checking with it.
      (let ((clone (clone-indirect-buffer nil nil)))
        (flyspell-mode -1)
        (should (equal (romacs-spell-languages) '("tt")))
        (kill-buffer clone)
        (should-not (romacs-spell-languages))))))

(ert-deftest flyspell-tests-global-mode-picks-the-variant ()
  (flyspell-tests--with-dictionary
    (let ((buffers nil))
      (cl-flet ((in (mode &optional name)
                  (let ((b (generate-new-buffer (or name "flyspell-tests"))))
                    (push b buffers)
                    (with-current-buffer b (funcall mode) (current-buffer)))))
        (unwind-protect
            (progn
              (global-flyspell-mode 1)
              (with-current-buffer (in #'text-mode)
                (should flyspell-mode)
                (should-not romacs-spell-include-faces))
              (with-current-buffer (in #'emacs-lisp-mode)
                (should flyspell-mode)
                (should (equal romacs-spell-include-faces flyspell-prog-text-faces)))
              (with-current-buffer (in #'special-mode) (should-not flyspell-mode))
              ;; Hidden buffers, as Org's fontification uses, are left alone.
              (with-current-buffer (in #'text-mode " flyspell-tests") (should-not flyspell-mode)))
          (global-flyspell-mode -1)
          (mapc #'kill-buffer buffers))))))

(ert-deftest flyspell-tests-checkdoc-finds-misspelled-doc-words ()
  (flyspell-tests--with-dictionary
    (with-temp-buffer
      (emacs-lisp-mode)
      (insert "\"This is some wrld with words and regexp, hello-wrds.\"")
      (goto-char 2)
      (let ((words (checkdoc--docstring-words (1- (point-max)))))
        (should (equal (mapcar (lambda (w) (apply #'buffer-substring (cdr w)))
                               (checkdoc--misspelled words))
                       '("wrld" "wrds")))))))

(ert-deftest flyspell-tests-auto-correct-previous-word-leaves-ctrl-semicolon-free ()
  (should-not (keymap-lookup flyspell-mode-map "C-;"))
  (should (eq (keymap-lookup flyspell-mode-map "C-c C-;")
              #'flyspell-auto-correct-previous-word)))

(provide 'flyspell-tests)

;;; flyspell-tests.el ends here
