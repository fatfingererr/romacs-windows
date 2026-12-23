;;; romacs-windows-shells-tests.el --- M-x eshell and M-x shell, on Windows and elsewhere -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;; Windows gives a user no number (`user-uid' signals there by decision;
;; `romacs-user-id' names the user), and its `null-device' is "//./NUL",
;; a name in the device namespace, which the file primitives refuse.  Both
;; stopped a shell from starting: `file-user-uid' (lisp/simple.el) now
;; answers -1, GNU's "cannot tell", for a local directory on Windows, and
;; `file-truename' (lisp/files.el) answers the null device with itself and
;; no other device.  `shell' (lisp/shell.el) no longer leaves the process
;; it started running when its start fails.  The M-x shell tests run on
;; Windows; the eshell, identity and handler tests everywhere.  Records:
;; ledger/divergences/W32-FILE-USER-UID.md, W32-NULL-DEVICE-TRUENAME.md,
;; LISP-SHELL-START-CLEANUP.md and W32-SHELL-MSYS-DIRTRACK.md.

(require 'ert)
(require 'cl-lib)
(require 'eshell)
(require 'esh-mode)
;; Their variables are special only once loaded: `rws--with-eshell' binds them.
(require 'em-hist)
(require 'em-dirs)
(require 'shell)

(defconst rws--windows (eq system-type 'windows-nt) "Whether the host is Windows.")

(defun rws--wait (predicate &optional seconds process)
  "Wait up to SECONDS (default 30) for PREDICATE, reading PROCESS's output.
Return PREDICATE's last value."
  (let ((deadline (+ (float-time) (or seconds 30))) value)
    (while (and (not (setq value (funcall predicate))) (< (float-time) deadline))
      (accept-process-output process 0.1))
    value))

(defmacro rws--in-folder (var &rest body)
  "Run BODY with VAR a fresh folder whose name has spaces and CJK text.
The folder is deleted afterwards."
  (declare (indent 1))
  `(let ((,var (file-name-as-directory
                (expand-file-name "shell test 中文 dir" (make-temp-file "rws-" t)))))
     (make-directory ,var t)
     (unwind-protect (let ((default-directory ,var)) ,@body)
       ;; Told, not signalled: an error here would hide the body's own.
       (condition-case err
           (delete-directory (file-name-directory (directory-file-name ,var)) t)
         (file-error (message "rws: could not delete %s: %S" ,var err))))))

(defun rws--kill (buffer)
  "Kill BUFFER without asking, wait up to 10 seconds for its process to end,
and return that process, if it had one."
  (when (buffer-live-p buffer)
    (let ((process (get-buffer-process buffer)) (kill-buffer-query-functions nil))
      (when process (set-process-query-on-exit-flag process nil))
      (kill-buffer buffer)
      (when process (rws--wait (lambda () (not (process-live-p process))) 10))
      process)))

;;;; The identity a shell asks for

(defun rws--handler (operation &rest args)
  "A file name handler that answers OPERATION for a pretend host."
  (pcase operation
    ('file-user-uid 4242)
    ('file-group-gid 4343)
    ('file-truename (concat "handled:" (car args)))
    (_ (let ((inhibit-file-name-handlers (cons #'rws--handler inhibit-file-name-handlers))
             (inhibit-file-name-operation operation))
         (apply operation args)))))
(put 'rws--handler 'operations '(file-user-uid file-group-gid file-truename))

(ert-deftest romacs-windows-shells-tests-local-identity-is-unknown-on-windows ()
  (skip-unless rws--windows)
  (rws--in-folder dir
    (should (equal (file-user-uid) -1))
    (should (equal (file-group-gid) -1))
    ;; The decision stays: no number is made up for the user.
    (should-error (user-uid))
    (should (stringp (romacs-user-id)))))

(ert-deftest romacs-windows-shells-tests-local-identity-elsewhere-is-the-users ()
  (skip-when rws--windows)
  (let ((default-directory temporary-file-directory))
    (should (equal (file-user-uid) (user-uid)))
    (should (equal (file-group-gid) (group-gid)))))

(ert-deftest romacs-windows-shells-tests-a-handler-still-answers-first ()
  (let ((file-name-handler-alist (cons '("\\`/rws-remote:" . rws--handler) file-name-handler-alist))
        (default-directory "/rws-remote:host:/home/"))
    (should (equal (file-user-uid) 4242))
    (should (equal (file-group-gid) 4343))))

;;;; M-x eshell

(defun rws--eshell-run (command)
  "Send COMMAND to the current eshell buffer; return what it printed."
  (goto-char (point-max))
  (let ((start (point-max)))
    (insert command)
    (eshell-send-input)
    (rws--wait (lambda () (not eshell-foreground-command)) 30)
    (rws--wait (lambda () (string-match-p "[$#] \\'" (buffer-substring start (point-max)))) 10)
    (buffer-substring-no-properties start (point-max))))

(defmacro rws--with-eshell (&rest body)
  "Run BODY in a fresh eshell buffer, killed afterwards with its processes."
  (declare (indent 0))
  `(let* ((eshell-directory-name (make-temp-file "rws-eshell-" t))
          (eshell-history-file-name nil) (eshell-last-dir-ring-file-name nil)
          (buffer nil))
     (unwind-protect (with-current-buffer (setq buffer (eshell t)) ,@body)
       (rws--kill buffer)
       (condition-case err (delete-directory eshell-directory-name t)
         (file-error (message "rws: could not delete %s: %S" eshell-directory-name err))))))

(ert-deftest romacs-windows-shells-tests-eshell-starts-with-a-prompt ()
  (rws--with-eshell
    (should (eq major-mode 'eshell-mode))
    ;; On Windows the uid is unknown, never 0's root prompt.
    (should (string-match-p (if (eql (file-user-uid) 0) "# \\'" "\\$ \\'") (buffer-string)))
    (when rws--windows (should (string-match-p "\\$ \\'" (buffer-string))))))

(ert-deftest romacs-windows-shells-tests-eshell-runs-built-ins-and-programs ()
  (rws--with-eshell
    (should (string-match-p "^hello-eshell$" (rws--eshell-run "echo hello-eshell")))
    (should (string-match-p (regexp-quote (directory-file-name (expand-file-name default-directory)))
                            (rws--eshell-run "pwd")))
    (should (string-match-p "external-ok"
                            (rws--eshell-run (if rws--windows "cmd /c echo external-ok"
                                               "sh -c \"echo external-ok\""))))))

(ert-deftest romacs-windows-shells-tests-eshell-changes-to-a-folder-with-spaces-and-cjk ()
  (rws--in-folder dir
    (let ((start default-directory))
      (rws--with-eshell
        (cd temporary-file-directory)
        (rws--eshell-run (format "cd \"%s\"" (directory-file-name start)))
        (should (equal (file-name-as-directory (expand-file-name default-directory)) (expand-file-name start)))
        (should (string-match-p "中文" (rws--eshell-run "pwd")))))))

(ert-deftest romacs-windows-shells-tests-eshell-variables-redirection-and-errors ()
  (rws--in-folder dir
    (rws--with-eshell
      (rws--eshell-run "export RWS_VAR=xyz-value")
      (should (string-match-p "^xyz-value$" (rws--eshell-run "echo $RWS_VAR")))
      (when rws--windows (should (string-match-p "^-1$" (rws--eshell-run "echo $UID"))))
      (rws--eshell-run "echo redirected > out.txt")
      (should (equal (with-temp-buffer (insert-file-contents (expand-file-name "out.txt" dir)) (buffer-string))
                     "redirected\n"))
      ;; A long listing reads each file's owner against the unknown uid.
      (should (string-match-p "out\\.txt" (rws--eshell-run "ls -l")))
      (should (string-match-p "rws-no-such-command" (rws--eshell-run "rws-no-such-command-xyz")))
      ;; The session goes on after the error.
      (should (string-match-p "^still-here$" (rws--eshell-run "echo still-here"))))))

(ert-deftest romacs-windows-shells-tests-eshell-starts-again-and-leaves-no-process ()
  (let ((before (process-list)))
    (dotimes (_ 3)
      (rws--with-eshell
        (should (eq major-mode 'eshell-mode))
        (rws--eshell-run (if rws--windows "cmd /c echo again" "sh -c \"echo again\""))))
    (should-not (cl-remove-if-not #'process-live-p (cl-set-difference (process-list) before)))))

;;;; M-x shell

(defun rws--shell-prompt-p ()
  "Whether the current shell buffer ends with cmd.exe's prompt."
  (string-match-p ">\\'" (string-trim-right (buffer-substring-no-properties (max 1 (- (point-max) 400)) (point-max)))))

(defun rws--shell-run (process command until)
  "Send COMMAND to PROCESS's buffer and wait until its output matches UNTIL.
Return the output after COMMAND was sent."
  (goto-char (point-max))
  (let ((start (point-max)))
    (insert command)
    (comint-send-input)
    (rws--wait (lambda () (string-match-p until (buffer-substring-no-properties start (point-max)))) 20 process)
    (buffer-substring-no-properties start (point-max))))

(defmacro rws--with-shell (name &rest body)
  "Run BODY in a fresh M-x shell buffer NAME on ComSpec's shell.
`process' names its process in BODY.  The buffer is killed afterwards."
  (declare (indent 1))
  `(let ((explicit-shell-file-name (getenv "ComSpec")))
     (unwind-protect
         (let* ((buffer (shell ,name)) (process (get-buffer-process buffer)))
           (with-current-buffer buffer
             (rws--wait #'rws--shell-prompt-p 30 process)
             ,@body))
       (rws--kill (get-buffer ,name)))))

(ert-deftest romacs-windows-shells-tests-shell-starts-comspec-and-talks ()
  (skip-unless rws--windows)
  (rws--with-shell "*rws-shell*"
    (should (eq major-mode 'shell-mode))
    (should (process-live-p process))
    (should (equal (car (process-command process)) (getenv "ComSpec")))
    (should (rws--shell-prompt-p))
    (should (string-match-p "^hello-shell" (rws--shell-run process "echo hello-shell" "^hello-shell")))
    (rws--shell-run process "cmd /c exit 3" ">\\s-*\\'")
    (should (string-match-p "code=3" (rws--shell-run process "echo code=%ERRORLEVEL%" "code=[0-9]")))))

(ert-deftest romacs-windows-shells-tests-shell-folders-the-null-device-and-exit ()
  (skip-unless rws--windows)
  (rws--in-folder dir
    (rws--with-shell "*rws-shell-dir*"
      (rws--shell-run process (format "cd /d \"%s\"" (directory-file-name (convert-standard-filename dir))) ">\\s-*\\'")
      (rws--shell-run process "echo rws-dir-ok > here.txt" ">\\s-*\\'")
      (should (rws--wait (lambda () (file-exists-p (expand-file-name "here.txt" dir))) 10 process))
      (let ((out (rws--shell-run process "echo to-nowhere > NUL & echo done-nul" "done-nul")))
        (should (string-match-p "done-nul" out))
        (should-not (string-match-p "denied\\|cannot find" out)))
      (should-not (file-exists-p (expand-file-name "NUL" dir)))
      (rws--shell-run process "exit" "")
      (should (rws--wait (lambda () (not (process-live-p process))) 20 process)))))

(ert-deftest romacs-windows-shells-tests-shell-starts-again-after-exit ()
  (skip-unless rws--windows)
  (rws--with-shell "*rws-shell-again*"
    (rws--shell-run process "exit" "")
    (should (rws--wait (lambda () (not (process-live-p process))) 20 process))
    (let* ((explicit-shell-file-name (getenv "ComSpec"))
           (again (get-buffer-process (shell "*rws-shell-again*"))))
      (should (process-live-p again))
      (should-not (eq again process)))))

(ert-deftest romacs-windows-shells-tests-shell-cycles-leave-no-process ()
  (skip-unless rws--windows)
  (let ((started nil))
    (dotimes (i 3)
      (rws--with-shell (format "*rws-shell-cycle-%d*" i)
        (push process started)))
    (should (rws--wait (lambda () (cl-notany #'process-live-p started)) 20))))

(defun rws--failed-start (name hook form)
  "Start M-x shell NAME on ComSpec's shell with HOOK's value a function
that runs FORM, and return what the start signalled, `quit' or
`thrown'; the buffer NAME is killed afterwards.  The start must leave no
live process."
  (let* ((explicit-shell-file-name (getenv "ComSpec")) (result nil))
    (unwind-protect
        (progn
          (cl-progv (list hook) (list (list (lambda () (eval form t))))
            (setq result (catch 'rws-thrown
                           (condition-case err (progn (shell name) 'started)
                             (error err)
                             (quit 'quit)))))
          (let ((process (get-buffer-process name)))
            (should (or (null process) (not (process-live-p process)))))
          (or result 'thrown))
      (rws--kill (get-buffer name)))))

(ert-deftest romacs-windows-shells-tests-a-failed-shell-mode-leaves-no-new-process ()
  (skip-unless rws--windows)
  (should (equal (rws--failed-start "*rws-shell-fail*" 'shell-mode-hook '(error "rws-injected"))
                 '(error "rws-injected"))))

(ert-deftest romacs-windows-shells-tests-a-thrown-shell-start-leaves-no-new-process ()
  (skip-unless rws--windows)
  (should (eq (rws--failed-start "*rws-shell-throw*" 'shell-mode-hook '(throw 'rws-thrown nil))
              'thrown)))

(ert-deftest romacs-windows-shells-tests-a-quit-shell-start-leaves-no-new-process ()
  (skip-unless rws--windows)
  (should (eq (rws--failed-start "*rws-shell-quit*" 'shell-mode-hook '(signal 'quit nil))
              'quit)))

(ert-deftest romacs-windows-shells-tests-a-failed-exec-hook-leaves-no-new-process ()
  "`comint-exec-hook' runs once the process has started, before the mode."
  (skip-unless rws--windows)
  (should (equal (rws--failed-start "*rws-shell-exec-hook*" 'comint-exec-hook '(error "rws-injected"))
                 '(error "rws-injected"))))

(ert-deftest romacs-windows-shells-tests-a-failed-start-keeps-the-buffers-own-process ()
  "A process `comint-check-proc' calls not alive (a listening socket) is
the buffer's own: a start that fails before comint replaces it leaves it."
  (skip-unless rws--windows)
  (let* ((name "*rws-shell-listen*")
         (buffer (get-buffer-create name))
         (socket (expand-file-name (format "rws-sock-%d" (emacs-pid)) temporary-file-directory))
         (listener (make-network-process :name "rws-listen" :buffer buffer :server t
                                         :family 'local :service socket))
         (explicit-shell-file-name (getenv "ComSpec"))
         (comint-mode-hook (list (lambda () (error "rws-injected")))))
    (unwind-protect
        (progn
          (should (equal (cadr (should-error (shell name))) "rws-injected"))
          (should (process-live-p listener)))
      (delete-process listener)
      (rws--kill buffer)
      (ignore-errors (delete-file socket)))))

(ert-deftest romacs-windows-shells-tests-a-running-shell-is-never-ended ()
  "A safety check, not a check of the fix: the cleanup never ends a shell
the buffer already had, as a second M-x shell starts none."
  (skip-unless rws--windows)
  (rws--with-shell "*rws-shell-live*"
    ;; A second M-x shell on it finds its process alive, and starts none,
    ;; so a failing mode hook is never run on it.
    (let ((shell-mode-hook (list (lambda () (error "rws-injected")))))
      (shell "*rws-shell-live*"))
    (should (process-live-p process))
    (should (string-match-p "^still-alive" (rws--shell-run process "echo still-alive" "^still-alive")))))

(ert-deftest romacs-windows-shells-tests-shell-mode-takes-a-bash-exe-without-its-type ()
  "`shell-mode' asks an MSYS bash's type by a function Romacs lacks."
  (skip-unless rws--windows)
  (with-temp-buffer
    (setq-local shell--start-prog "bash.exe")
    (let ((comint-input-ring-file-name nil)) (shell-mode))
    (should (eq major-mode 'shell-mode))
    (should (equal shell-dirstack-query "dirs"))))

(defun rws--msys-bash ()
  "A bash.exe on PATH that is an MSYS program (msys-2.0.dll beside it), or nil.
Windows's own bash.exe, WSL's, is not one."
  (cl-loop for dir in exec-path
           for bash = (and (stringp dir) (expand-file-name "bash.exe" dir))
           when (and bash (file-executable-p bash)
                     (file-exists-p (expand-file-name "msys-2.0.dll" dir)))
           return bash))

(ert-deftest romacs-windows-shells-tests-shell-starts-on-an-msys-bash ()
  (skip-unless (and rws--windows (rws--msys-bash)))
  (let ((explicit-shell-file-name (rws--msys-bash)))
    (unwind-protect
        (let* ((buffer (shell "*rws-shell-bash*")) (process (get-buffer-process buffer)))
          (with-current-buffer buffer
            (should (eq major-mode 'shell-mode))
            (should (process-live-p process))
            ;; Its output follows its prompt: no `echo' before it, as the input has.
            (should (string-match-p "\\(^\\|\\$ \\)bash-ok"
                                    (rws--shell-run process "echo bash-ok" "\\(^\\|\\$ \\)bash-ok")))))
      (rws--kill (get-buffer "*rws-shell-bash*")))))

;;;; The other callers of `user-uid'

(ert-deftest romacs-windows-shells-tests-gnosis-makes-its-keys ()
  (skip-unless (and (require 'gnosis-db nil t) (require 'gnosis-scheduler nil t)))
  (should (string-match-p "\\`family:[0-9a-f]\\{64\\}\\'" (gnosis-db-new-family-key)))
  (should (string-match-p "\\`[0-9a-f]\\{64\\}\\'" (gnosis-scheduler-event-id)))
  (should-not (equal (gnosis-scheduler-event-id) (gnosis-scheduler-event-id))))

;;;; The null device and the rest of the device namespace

(ert-deftest romacs-windows-shells-tests-the-null-device-is-its-own-true-name ()
  (skip-unless rws--windows)
  (should (equal (file-truename null-device) null-device))
  (should (equal (file-truename "//./nul") null-device))
  (should (equal (file-truename "\\\\.\\NUL") null-device))
  ;; A fresh string: changing it leaves `null-device' alone.
  (should-not (eq (file-truename null-device) null-device))
  ;; A relative NUL is a name in a folder, as before.
  (let ((default-directory (file-name-as-directory temporary-file-directory)))
    (should (equal (file-truename "NUL") (expand-file-name "NUL")))))

(ert-deftest romacs-windows-shells-tests-other-devices-are-still-refused ()
  (skip-unless rws--windows)
  (dolist (name '("//./CON" "//./PRN" "//./pipe/rws-none" "//./NUL/x" "//./NULX"))
    (should-error (file-truename name) :type 'file-error))
  ;; Extended and ordinary names keep their answers.
  (should (equal (file-truename "//?/c:/Windows") "//?/c:/Windows"))
  (should (equal (file-truename "c:/rws-no-such-folder/NUL") "c:/rws-no-such-folder/NUL")))

(ert-deftest romacs-windows-shells-tests-a-handler-for-the-null-device-answers-first ()
  (skip-unless rws--windows)
  (let ((file-name-handler-alist (cons '("\\`//\\./NUL\\'" . rws--handler) file-name-handler-alist)))
    (should (equal (file-truename "//./NUL") "handled://./NUL"))
    ;; Asked of the name as expanded too: a backslash spelling matches only then.
    (should-not (file-truename--null-device "\\\\.\\NUL"))))

(ert-deftest romacs-windows-shells-tests-no-null-device-case-elsewhere ()
  (skip-when rws--windows)
  (should-not (file-truename--null-device "//./NUL"))
  (should (equal (file-truename null-device) (file-truename "/dev/null"))))

(provide 'romacs-windows-shells-tests)
;;; romacs-windows-shells-tests.el ends here
