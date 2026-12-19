;;; romacs-plain-windows-tests.el --- What works with no Unix tool and no LANG there -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; An ordinary Windows has no ls, and sets no LANG; a machine Romacs is built
;; on has both, from Git's shell.  Each test makes the plain state itself, so
;; all but the Windows one run everywhere.  The last is of native stack, which
;; only an optimized build runs out of.
(require 'ert)
(require 'cl-lib)
(require 'dired)

(ert-deftest romacs-plain-windows-an-argument-has-a-coding-with-no-locale ()
  ;; No base in the default (Windows's, and any system's with no locale): the
  ;; preferred coding system's, as GNU's complement_process_encoding_system.
  (let ((default-process-coding-system '(undecided-dos . undecided-unix)))
    (let ((coding (romacs--complement-process-encoding-system 'undecided-unix)))
      (should (coding-system-p coding))
      (should (eq (coding-system-base coding) (coding-system-base (coding-system-priority-list t))))
      (should (eql (coding-system-eol-type coding) 0)))))

(ert-deftest romacs-plain-windows-a-program-takes-an-argument-that-is-not-ascii ()
  (let ((default-process-coding-system '(undecided-dos . undecided-unix)) (locale-coding-system nil)
        (program (expand-file-name invocation-name invocation-directory)))
    (with-temp-buffer
      (let ((coding-system-for-read 'utf-8))
        (should (eql (call-process program nil t nil "--batch" "-Q" "--eval" "(princ (format \"<%d>\" (length \"參數 é\")))") 0)))
      (should (string-search "<4>" (buffer-string))))))

(ert-deftest romacs-plain-windows-a-directory-is-listed-with-no-ls ()
  (skip-unless (eq system-type 'windows-nt))
  (let ((directory (file-name-as-directory (make-temp-file "romacs-plain-" t))) (exec-path nil)
        (process-environment (cons "PATH=" process-environment)))
    (unwind-protect
        (progn
          (write-region "x" nil (expand-file-name "新檔 名.txt" directory) nil 'silent)
          (let ((buffer (dired-noselect directory)))
            (unwind-protect
                (with-current-buffer buffer
                  (should (dired-goto-file (expand-file-name "新檔 名.txt" directory)))
                  (should (equal (dired-get-filename t) "新檔 名.txt")))
              (kill-buffer buffer))))
      (delete-directory directory t))))

(ert-deftest romacs-plain-windows-org-names-a-thing-with-no-user-number ()
  (require 'org)
  (cl-letf (((symbol-function 'user-uid) (lambda () (error "No user numbers here"))))
    (should (string-match-p "\\`[0-9a-f-]\\{36\\}\\'" (org-id-uuid)))))

(ert-deftest romacs-plain-windows-a-quoted-directory-is-absolute ()
  ;; What `executable-find' makes of the buffer's directory; expanded for ever
  ;; when a program is looked for in that directory itself.
  (skip-unless (eq system-type 'windows-nt))
  (let ((default-directory "/:c:/a/")) (should (equal (expand-file-name "x") "/:c:/a/x")))
  (dolist (directory '("c:/a/" "~/"))
    (let ((default-directory directory) (exec-path nil)) (should-not (executable-find "no-such-program")))))

(ert-deftest romacs-plain-windows-a-marked-file-is-saved-twice-unasked ()
  ;; A download carries a named stream.  Windows's replacement writes it to
  ;; the new text, which moved the file's time past the one its buffer
  ;; visits: the next save asked about a change nobody made.
  (skip-unless (eq system-type 'windows-nt))
  (let* ((directory (file-name-as-directory (make-temp-file "romacs-plain-" t)))
         (file (expand-file-name "marked.txt" directory)) (mark (concat file ":Zone.Identifier"))
         ;; A file in the temporary directory has no backup otherwise.
         (make-backup-files t) (backup-enable-predicate #'always))
    (unwind-protect
        (progn
          (write-region "one\n" nil file nil 'silent)
          (with-temp-buffer
            (should (eql 0 (call-process "cmd.exe" nil t nil "/c" (concat "echo from-elsewhere>" (subst-char-in-string ?/ ?\\ mark))))))
          (with-current-buffer (find-file-noselect file)
            (unwind-protect
                (dolist (text '("two\n" "three\n"))
                  (goto-char (point-max))
                  (insert text)
                  (save-buffer)
                  (should (verify-visited-file-modtime)))
              (set-buffer-modified-p nil)
              (kill-buffer)))
          (with-temp-buffer
            (insert-file-contents file)
            (should (equal (buffer-string) "one\ntwo\nthree\n"))
            (erase-buffer)
            (should (eql 0 (call-process "cmd.exe" nil t nil "/c" (concat "findstr from <" (subst-char-in-string ?/ ?\\ mark)))))
            (should (string-search "from-elsewhere" (buffer-string)))))
      (delete-directory directory t))))

(ert-deftest romacs-plain-windows-a-file-held-by-a-program-is-saved-in-place ()
  ;; Most programs let others write a file they hold open, but not rename it:
  ;; the old file cannot be replaced then, and is written in place, its backup
  ;; a copy, as where GNU cannot rename the backup.
  (skip-unless (and (eq system-type 'windows-nt) (executable-find "powershell")))
  (let* ((directory (file-name-as-directory (make-temp-file "romacs-plain-" t)))
         (file (expand-file-name "held.txt" directory)) (make-backup-files t) (backup-enable-predicate #'always) (holder nil))
    (unwind-protect
        (progn
          (write-region "one\n" nil file nil 'silent)
          (with-current-buffer (find-file-noselect file)
            (unwind-protect
                (progn
                  (setq holder (make-process :name "holder" :connection-type 'pipe :filter (lambda (p _) (process-put p 'holds t))
                                             :command (list "powershell" "-NoProfile" "-Command"
                                                            (format "$f=[IO.File]::Open('%s','Open','Read','ReadWrite');'held';[Console]::In.ReadLine()" file))))
                  (with-timeout (60 (ert-fail "The file was never held"))
                    (while (not (process-get holder 'holds)) (accept-process-output holder 0.1)))
                  (goto-char (point-max))
                  (insert "two\n")
                  (save-buffer)
                  (should-not (buffer-modified-p))
                  (should (verify-visited-file-modtime)))
              (set-buffer-modified-p nil)
              (kill-buffer)))
          (should (equal (directory-files directory nil "held") '("held.txt" "held.txt~")))
          (dolist (it `((,file . "one\ntwo\n") (,(concat file "~") . "one\n")))
            (should (equal (with-temp-buffer (insert-file-contents (car it)) (buffer-string)) (cdr it)))))
      (when holder (delete-process holder))
      (with-timeout (5) (while (process-live-p holder) (accept-process-output holder 0.1)))
      (sleep-for 0.2)
      (delete-directory directory t))))

;; Windows passes four arguments in registers: in an optimized build each call
;; of native code below kept a frame until the next poll, and the program died.
(ert-deftest romacs-plain-windows-native-calls-between-polls-use-no-more-stack ()
  (let ((calls '((gethash 5 table) (funcall 'car-safe pair) (apply 'car-safe (list pair)) (eval nil) (boundp 'fill-column))))
    (should (eql 600 (eval `(let ((table (make-hash-table)) (pair (list 1 2)) (i 0))
                              (while (< i 600) ,@(apply #'append (make-list 500 calls)) (setq i (1+ i)))
                              i)
                           t)))))

(provide 'romacs-plain-windows-tests)
;;; romacs-plain-windows-tests.el ends here
