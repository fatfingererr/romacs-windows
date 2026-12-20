;;; romacs-remote-term-tests.el --- Tests for persistent remote terminals -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; Command choice (persistent `pty-bridge' or the plain `ssh -t'/container
;; session), terminal naming, and the terminal list's rows.  No network: the
;; terminal and process launchers are stubbed.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-remote-term)

(ert-deftest romacs-remote-term-test-plain-session-without-bridge ()
  "Without a local bridge the command is the plain `ssh -t' session."
  (let ((cmd (romacs-remote-term--command nil "/ssh:alice@box#2200:/srv/" '("--name" "main") nil)))
    (should (equal (car cmd) "ssh"))
    (should (member "-t" cmd))
    (should (member "alice@box" cmd))
    (should (member "2200" cmd))
    (should (string-match-p "cd /srv/" (car (last cmd))))))

(ert-deftest romacs-remote-term-test-remote-words-are-quoted-for-the-shell-there ()
  "A remote directory or shell of any name is one word to the shell there.
That is a POSIX one, whatever this system's quotes for its own."
  (dolist (name '("/srv/$(touch x)" "/srv/`touch x`" "/srv/a;touch x" "/srv/it's" "/srv/a\"b" "/srv/a\\b" "/srv/two words" "/srv/a&b|c>d"))
    (let* ((shell-file-name (if (eq system-type 'windows-nt) (getenv "ComSpec") shell-file-name))
           (sent (car (last (romacs-remote-term--command name (concat "/ssh:box:" name "/") nil nil)))))
      (should (equal sent (format "cd %s/ 2>/dev/null; exec %s -l"
                                  (shell-quote-argument name t) (shell-quote-argument name t))))
      (should-not (string-search "\"/srv" sent)))))

(ert-deftest romacs-remote-term-test-a-home-is-the-shell-s-there ()
  "A folder in a home is read by the shell there, and the rest of its name is not."
  (pcase-dolist (`(,local . ,word) '(("~" . "~") ("~/" . "~/") ("~/src/" . "~/src/") ("~bob/a b/" . "~bob/a\\ b/")
                                     ("~/$(touch x)/" . "~/\\$\\(touch\\ x\\)/") ("" . "~")
                                     ("~$(touch x)/" . "\\~\\$\\(touch\\ x\\)/") ("/a/~/" . "/a/\\~/")))
    (should (string-prefix-p (format "cd %s 2>/dev/null; " word)
                             (car (last (romacs-remote-term--command nil (concat "/ssh:box:" local) nil nil)))))))

(ert-deftest romacs-remote-term-test-plain-session-takes-the-same-way ()
  "The plain session goes by the hosts its name goes by, and by no other."
  (let ((cmd (romacs-remote-term--command nil "/ssh:me@gate#22|ssh:[fe80::1]|ssh:box#2200:/srv/" nil nil)))
    (should (equal (cadr (member "-J" cmd)) "me@gate:22,[fe80::1]"))
    (should (equal (cadr (member "-p" cmd)) "2200"))
    (should (equal (car (last cmd 2)) "box")))
  (should-not (member "-J" (romacs-remote-term--command nil "/ssh:box:/srv/" nil nil)))
  ;; A host that ssh would take for an option is none, at any place.
  (dolist (name '("/ssh:-oProxyCommand=x:/srv/" "/ssh:-oProxyCommand=x|ssh:box:/srv/" "/ssh:box|ssh:-v:/srv/" "/docker:--privileged:/srv/" "/srv/"))
    (should-error (romacs-remote-term--command nil name nil nil) :type 'user-error)))

(ert-deftest romacs-remote-term-test-bridge-falls-back-to-plain-session ()
  "With a bridge the command runs `pty-bridge', the plain session after --."
  (let* ((dir "/ssh:box:/srv/")
         (plain (romacs-remote--term-command "zsh" dir))
         (cmd (romacs-remote-term--command "zsh" dir '("--name" "2") "/opt/romacs/romacs-remote")))
    (should (equal (cl-subseq cmd 0 5)
                   '("/opt/romacs/romacs-remote" "pty-bridge" "/ssh:box:/srv/" "--name" "2")))
    (should (equal (cl-subseq cmd 5 7) '("--shell" "zsh")))
    (should (equal (cdr (member "--" cmd)) plain))))

(ert-deftest romacs-remote-term-test-bridge-container-fallback ()
  "A container terminal falls back to an interactive container exec."
  (let ((cmd (romacs-remote-term--command nil "/docker:web:/app/" '("--name" "main") "/b/romacs-remote")))
    (should-not (member "--shell" cmd))
    (should (equal (cl-subseq (cdr (member "--" cmd)) 0 4) '("docker" "exec" "-it" "web")))))

(ert-deftest romacs-remote-term-test-pty-names-round-trip ()
  "Buffer names map to PTY names and back."
  (let ((base (romacs-remote-term--base-name "/ssh:box:/srv/")))
    (should (equal base "*romacs-term* [box]"))
    (should (equal (romacs-remote-term--pty-name base base) "main"))
    (should (equal (romacs-remote-term--pty-name (concat base "<3>") base) "3"))
    (dolist (pty '("main" "3" "build"))
      (should (equal (romacs-remote-term--pty-name
                      (romacs-remote-term--buffer-name base pty) base)
                     pty)))))

(ert-deftest romacs-remote-term-test-open-term-uses-bridge-or-plain ()
  "`romacs-remote-open-term' launches the bridge when it has one, else plain."
  (dolist (bridge '("/b/romacs-remote" nil))
    (let (launched)
      (cl-letf (((symbol-function 'romacs-remote-term--bridge) (lambda () bridge))
                ((symbol-function 'romacs-term-run-command)
                 (lambda (name program &rest args)
                   (setq launched (cons name (cons program args)))
                   (get-buffer-create " *romacs-remote-term-test*"))))
        (unwind-protect
            (let ((buf (romacs-remote-open-term nil "/ssh:box:/srv/" 4)))
              (should (equal (car launched) "*romacs-term* [box]<4>"))
              (should (equal (cadr launched) (or bridge "ssh")))
              (with-current-buffer buf
                (should (equal default-directory "/ssh:box:/srv/"))
                (should (equal romacs-remote-term--session
                               (and bridge '("/ssh:box:/srv/" . "4"))))))
          (kill-buffer " *romacs-remote-term-test*"))))))

(ert-deftest romacs-remote-term-test-persistent-off-uses-plain ()
  "With `romacs-remote-term-persistent' nil the bridge is never used."
  (let ((romacs-remote-term-persistent nil) launched)
    (cl-letf (((symbol-function 'romacs-remote-term--bridge) (lambda () "/b/romacs-remote"))
              ((symbol-function 'romacs-term-run-command)
               (lambda (_name program &rest _args)
                 (setq launched program)
                 (get-buffer-create " *romacs-remote-term-test*"))))
      (unwind-protect
          (progn (romacs-remote-open-term nil "/ssh:box:/" t)
                 (should (equal launched "ssh")))
        (kill-buffer " *romacs-remote-term-test*")))))

(ert-deftest romacs-remote-term-test-list-rows-and-faces ()
  "`pty-list' JSON becomes rows whose state is in its face."
  (let* ((json "[{\"proc_id\":1099511627776,\"name\":\"main\",\"pid\":42,\"cwd\":\"/srv\",\
\"cols\":80,\"rows\":24,\"attached\":false,\"running\":true,\"exit_code\":null,\
\"signal\":null,\"title\":\"vim\"},{\"proc_id\":1099511627777,\"name\":\"2\",\"pid\":43,\
\"cwd\":\"/\",\"cols\":100,\"rows\":30,\"attached\":false,\"running\":false,\
\"exit_code\":7,\"signal\":null,\"title\":null}]")
         (ptys (romacs-remote-term--parse-list json))
         (rows (mapcar #'romacs-remote-term--entry ptys)))
    (should (equal (mapcar (lambda (row) (plist-get (car row) :name)) rows) '("main" "2")))
    (should (equal (plist-get (car (car rows)) :proc_id) 1099511627776))
    (let ((main (cadr (car rows))))
      (should (equal (aref main 1) "detached"))
      (should (eq (get-text-property 0 'face (aref main 1)) 'romacs-remote-term-detached))
      (should (equal (aref main 2) "80x24"))
      (should (equal (aref main 4) "vim")))
    (let ((done (cadr (cadr rows))))
      (should (equal (aref done 1) "exited 7"))
      (should (eq (get-text-property 0 'face (aref done 1)) 'romacs-remote-term-exited)))
    (should (eq (get-text-property 0 'face (romacs-remote-term--state
                                            '(:running t :attached t)))
                'romacs-remote-term-attached))))

(ert-deftest romacs-remote-term-test-kill-runs-pty-close ()
  "`romacs-remote-term-kill' asks the bridge to close the named PTY."
  (let (ran)
    (cl-letf (((symbol-function 'romacs-remote-term--run)
               (lambda (directory args callback)
                 (setq ran (cons directory args))
                 (funcall callback 0 ""))))
      (romacs-remote-term-kill "/ssh:box:/" "main")
      (should (equal ran '("/ssh:box:/" "pty-close" "main"))))))

(ert-deftest romacs-remote-term-test-list-needs-remote-directory ()
  "Listing terminals of a local directory is a user error."
  (should-error (romacs-remote-term-list "/tmp/") :type 'user-error))

(defmacro romacs-remote-term-tests--with-list (dir &rest body)
  "Run BODY in a terminal list buffer of DIR whose fetches are captured.
Each fetch's (ARGS . CALLBACK) is pushed onto `fetches'."
  (declare (indent 1))
  `(let (fetches)
     (cl-letf (((symbol-function 'romacs-remote-term--run)
                (lambda (_directory args callback) (push (cons args callback) fetches)))
               ((symbol-function 'pop-to-buffer) #'ignore))
       (let ((buffer (romacs-remote-term-list ,dir)))
         (unwind-protect (with-current-buffer buffer ,@body)
           (kill-buffer buffer))))))

(defconst romacs-remote-term-tests--one
  "[{\"proc_id\":1099511627776,\"name\":\"main\",\"pid\":42,\"cwd\":\"/\",\"cols\":80,\
\"rows\":24,\"attached\":false,\"running\":true,\"exit_code\":null,\"signal\":null,\
\"title\":null}]"
  "A `pty-list' answer with one terminal.")

(ert-deftest romacs-remote-term-test-list-buffer-per-connection ()
  "Each remote connection, user and port included, gets its own list."
  (romacs-remote-term-tests--with-list "/ssh:alice@box#2200:/srv/"
    (should (equal (buffer-name) "*Remote Terminals* [/ssh:alice@box#2200:]"))
    (should-not (get-buffer "*Remote Terminals* [/ssh:bob@box:]"))
    (should (equal romacs-remote-term--directory "/ssh:alice@box#2200:/srv/"))))

(ert-deftest romacs-remote-term-test-terminal-buffers-per-connection ()
  "Terminal buffer names tell users, ports and methods of one host apart."
  (should (equal (romacs-remote-term--base-name "/ssh:box:/") "*romacs-term* [box]"))
  (should (equal (romacs-remote-term--base-name "/ssh:alice@box#2200:/")
                 "*romacs-term* [alice@box#2200]"))
  (should-not (equal (romacs-remote-term--base-name "/ssh:alice@box:/")
                     (romacs-remote-term--base-name "/ssh:bob@box:/")))
  (should (equal (romacs-remote-term--base-name "/docker:box:/") "*romacs-term* [docker:box]")))

(ert-deftest romacs-remote-term-test-reopened-list-keeps-its-generation ()
  "Listing the same connection again keeps the fetch count, so the
reopened list still drops a fetch older than its latest."
  (romacs-remote-term-tests--with-list "/ssh:box:/"
    (let ((stale (cdr (car fetches))))
      (should (eq (romacs-remote-term-list "/ssh:box:/") (current-buffer)))
      (should (= romacs-remote-term--generation 2))
      (funcall (cdr (car fetches)) 0 romacs-remote-term-tests--one)
      (funcall stale 0 "[]")
      (should (= (length tabulated-list-entries) 1)))))

(ert-deftest romacs-remote-term-test-stale-fetch-is-dropped ()
  "An older fetch answering after a newer one never overwrites its rows."
  (romacs-remote-term-tests--with-list "/ssh:box:/"
    (revert-buffer)
    (should (= (length fetches) 2))
    (let ((newest (cdr (nth 0 fetches))) (stale (cdr (nth 1 fetches))))
      (funcall newest 0 romacs-remote-term-tests--one)
      (should (= (length tabulated-list-entries) 1))
      (funcall stale 0 "[]")
      (should (= (length tabulated-list-entries) 1)))))

(ert-deftest romacs-remote-term-test-list-rows-act-by-id ()
  "Opening and killing a listed row address its PTY by id."
  (romacs-remote-term-tests--with-list "/ssh:box:/"
    (funcall (cdr (car fetches)) 0 romacs-remote-term-tests--one)
    (goto-char (point-min))
    (let (launched)
      (cl-letf (((symbol-function 'romacs-remote-term--bridge) (lambda () "/b/romacs-remote"))
                ((symbol-function 'romacs-term-run-command)
                 (lambda (name program &rest args)
                   (setq launched (cons name (cons program args)))
                   (get-buffer-create " *romacs-remote-term-test*"))))
        (unwind-protect (romacs-remote-term-list-open)
          (kill-buffer " *romacs-remote-term-test*")))
      (should (equal (car launched) "*romacs-term* [box]"))
      (should (equal (cl-subseq (cdr launched) 0 5)
                     '("/b/romacs-remote" "pty-bridge" "/ssh:box:/" "--id" "1099511627776"))))
    (should (equal (romacs-remote-term--kill-target) '("/ssh:box:/" . "1099511627776")))))

(provide 'romacs-remote-term-tests)
;;; romacs-remote-term-tests.el ends here
