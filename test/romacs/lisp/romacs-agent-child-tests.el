;;; romacs-agent-child-tests.el --- A session's supervisor as the editor's child, without local sockets -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Where no local socket is made, and where `romacs-agent-host-supervision'
;; is `child' (Windows's default), a session's supervisor is the editor's
;; child over stdio (romacs-agent-detached-tests.el: the other way).  Each test says
;; which world it is in (`romacs-agent-child-tests--sockets'), so both run
;; on every system.
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-claude)
  (require 'romacs-agent-codex)
  (require 'romacs-agent-agy))

(defmacro romacs-agent-child-tests--sockets (made &rest body)
  "BODY where local sockets are MADE (non-nil) or not."
  (declare (indent 1))
  `(cl-letf (((symbol-function 'romacs-agent--local-sockets-p) (lambda () ,made)))
     ,@body))

(defun romacs-agent-child-tests--session (&rest fields)
  "A session for the tests, its directory a fresh temporary one, with FIELDS."
  (apply #'romacs-agent--make :id "c1c1c1c1-0000-4000-8000-000000000000" :harness 'claude :provider "claude"
         :dir (make-temp-file "romacs-child-" t) :cwd temporary-file-directory
         :host-socket "/run/never/host.sock" fields))

(ert-deftest romacs-agent-child-env-words-become-entries ()
  (should (equal (romacs-agent--env-split '("env" "A=1" "-u" "B" "C=x=y" "prog" "D=not-env"))
                 '(("A=1" "B" "C=x=y") "prog" "D=not-env")))
  (should (equal (romacs-agent--env-split '("prog" "A=1")) '(nil "prog" "A=1")))
  (should (equal (romacs-agent--env-split '("env" "prog")) '(nil "prog"))))

(ert-deftest romacs-agent-child-host-command-names-its-transport ()
  ;; How the supervisor runs, not whether sockets exist, names its attachment.
  (let ((session (romacs-agent-child-tests--session)))
    (let ((romacs-agent-host-supervision 'detached))
      (let ((command (romacs-agent--host-command session '("claude" "-p") nil nil)))
        (should (equal (cadr (member "--socket" command)) "/run/never/host.sock"))
        (should-not (member "--stdio" command))))
    (let ((romacs-agent-host-supervision 'child))
      (let ((command (romacs-agent--host-command session '("claude" "-p") nil nil)))
        (should (member "--stdio" command))
        (should-not (member "--socket" command))
        (should (equal (cdr (member "--" command)) '("claude" "-p")))))))

(ert-deftest romacs-agent-child-hold-gives-the-environment-env-would ()
  (let* ((session (romacs-agent-child-tests--session))
         (romacs-agent--child-starts (make-hash-table :test #'equal))
         (process-environment '("PATH=/bin" "CLAUDE_CONFIG_DIR=/elsewhere"))
         (default-directory temporary-file-directory)
         (kill-emacs-query-functions nil))
    (romacs-agent--hold-child session '("host" "--dir" "D" "--stdio" "--" "env" "CLAUDE_CONFIG_DIR=/mine" "-u" "GONE"
                                        "claude" "-p"))
    (pcase-let ((`(,command ,environment ,directory) (gethash (romacs-agent-id session) romacs-agent--child-starts)))
      (should (equal command '("host" "--dir" "D" "--stdio" "--" "claude" "-p")))
      ;; The words' entries come first: the first of a name wins, and a lone one unsets it.
      (should (equal (seq-take environment 2) '("CLAUDE_CONFIG_DIR=/mine" "GONE")))
      (should (equal directory temporary-file-directory)))
    (should (memq #'romacs-agent--children-at-exit kill-emacs-query-functions))))

(ert-deftest romacs-agent-child-mcp-leaves-out-only-romacs ()
  (let ((session (romacs-agent-child-tests--session))
        (romacs-agent-extra-mcp-servers '(("other" "other-server" ("--x") nil))))
    (cl-letf (((symbol-function 'romacs-agent--extra-mcp-servers) (lambda (_) romacs-agent-extra-mcp-servers)))
      (romacs-agent-child-tests--sockets nil
        (let ((claude (romacs-agent--claude-mcp-servers session)))
          (should-not (gethash "romacs" claude))
          (should (gethash "other" claude)))
        (let ((codex (romacs-agent--codex-mcp-words session)))
          (should-not (cl-some (lambda (word) (string-match-p "mcp_servers\\.romacs\\." word)) codex))
          (should (cl-some (lambda (word) (string-match-p "mcp_servers\\.other\\." word)) codex)))
        (should (equal (mapcar (lambda (server) (gethash "name" server)) (romacs-agent--agy-mcp-servers session))
                       '("other"))))
      ;; A world with local sockets has its runtime directory (no user number asked of Windows).
      (let ((process-environment (cons (concat "XDG_RUNTIME_DIR=" temporary-file-directory) process-environment)))
        (romacs-agent-child-tests--sockets t
          (should (gethash "romacs" (romacs-agent--claude-mcp-servers session))))))))

(ert-deftest romacs-agent-child-harness-is-told-the-tools-are-not-there ()
  (let ((session (romacs-agent-child-tests--session)))
    (romacs-agent-child-tests--sockets nil
      (should (string-search romacs-agent--no-tools-note (romacs-agent--instructions session))))
    (romacs-agent-child-tests--sockets t
      (should-not (string-search romacs-agent--no-tools-note (romacs-agent--instructions session))))))

(ert-deftest romacs-agent-child-runtime-root-asks-no-user-number ()
  (let ((process-environment (append '("XDG_RUNTIME_DIR" "LOCALAPPDATA") process-environment)))
    (cl-letf (((symbol-function 'user-uid) (lambda () (error "No user numbers here"))))
      (romacs-agent-child-tests--sockets nil
        (let ((root (romacs-agent--runtime-root)))
          (should root)
          ;; Beside the state, never in it, where each directory is a session's.
          (should-not (string-prefix-p (romacs-agent--state-root) root))))
      ;; Windows's own place for what is this user's and this machine's, HOME's length no matter.
      (let ((system-type 'windows-nt)
            (process-environment (cons "LOCALAPPDATA=/local" process-environment)))
        (should (equal (romacs-agent--runtime-root) (expand-file-name "/local/romacs/agents/")))
        (let ((process-environment (cons "XDG_RUNTIME_DIR=/run/mine" process-environment)))
          (should (equal (romacs-agent--runtime-root) (expand-file-name "/run/mine/romacs/agents/"))))
        ;; An empty one is none, as the XDG rules read it: never the current directory.
        (let ((process-environment (cons "XDG_RUNTIME_DIR=" process-environment)))
          (should (equal (romacs-agent--runtime-root) (expand-file-name "/local/romacs/agents/")))
          (should (file-name-absolute-p (romacs-agent--sessions-base)))
          (should-not (string-prefix-p (expand-file-name default-directory) (romacs-agent--sessions-base))))))))

(ert-deftest romacs-agent-child-said-is-the-last-line-but-the-end ()
  (with-temp-buffer
    (insert "romacs-agent-host: c:/no/harness.exe: not found\n\nProcess romacs-agent-x stderr finished\n")
    (should (equal (romacs-agent--said (current-buffer)) "romacs-agent-host: c:/no/harness.exe: not found")))
  (with-temp-buffer
    (should (equal (romacs-agent--said (current-buffer)) "it said nothing"))))

(ert-deftest romacs-agent-child-exit-asks-while-a-child-works ()
  (let* ((romacs-agent--sessions (make-hash-table :test #'equal))
         (process (make-pipe-process :name "romacs-agent-child-tests" :noquery t))
         (session (romacs-agent-child-tests--session :connection process :state 'running :title "at work"))
         (asked nil))
    (unwind-protect
        (progn
          (puthash (romacs-agent-id session) session romacs-agent--sessions)
          (cl-letf (((symbol-function 'yes-or-no-p) (lambda (prompt) (setq asked prompt) nil)))
            ;; A detached supervisor's attachment is a network process: it outlives the editor.
            (cl-letf (((symbol-function 'process-type) (lambda (_) 'network)))
              (should (romacs-agent--children-at-exit))
              (should-not asked))
            (progn
              (should-not (romacs-agent--children-at-exit))
              (should (string-search "at work" asked))
              (setf (romacs-agent-state session) 'idle)
              (setq asked nil)
              (should (romacs-agent--children-at-exit))
              (should-not asked))))
      (delete-process process))))

(provide 'romacs-agent-child-tests)
;;; romacs-agent-child-tests.el ends here
