;;; romacs-mcp-endpoint-tests.el --- Local endpoints: sockets, and named pipes found through files -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; What an endpoint's file is on each system, what connecting to one says,
;; and on Windows the pipe behind it: `make-network-process''s `:family pipe',
;; a route's line, what is cleared away, and a supervisor out of reach.
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent))

(defmacro romacs-mcp-endpoint-tests--in (directory &rest body)
  "BODY with DIRECTORY a fresh private directory, removed after."
  (declare (indent 1))
  `(let ((,directory (file-name-as-directory (make-temp-file "romacs-endpoint-" t))))
     (set-file-modes ,directory #o700)
     (unwind-protect (progn ,@body) (delete-directory ,directory t))))

(defun romacs-mcp-endpoint-tests--serve (file &rest arguments)
  "A server at the endpoint FILE, made with ARGUMENTS."
  (apply #'make-network-process :name "endpoint" :family (romacs-mcp-endpoint-family file) :service file :server t :noquery t arguments))

(defun romacs-mcp-endpoint-tests--until (predicate)
  "Wait, at most 10 s, for PREDICATE; its value."
  (let ((end (+ (float-time) 10)) value)
    (while (and (not (setq value (funcall predicate))) (< (float-time) end)) (accept-process-output nil 0.05))
    value))

(ert-deftest romacs-mcp-endpoint-a-name-says-its-family ()
  (should (eq (romacs-mcp-endpoint-family "/r/editor/12.pipe") (if (eq system-type 'windows-nt) 'pipe 'local)))
  (should (eq (romacs-mcp-endpoint-family "/r/KEY/host.sock") 'local))
  (should (eq (romacs-mcp-endpoint-family "/r/a.pipe/server") 'local))
  (should (equal romacs-mcp-endpoint-suffix (if (eq system-type 'windows-nt) ".pipe" ".sock")))
  (dolist (name (list (romacs-agent--host-socket "00000000-0000-4000-8000-000000000000") (romacs-agent--own-socket)))
    (should (string-suffix-p romacs-mcp-endpoint-suffix name)))
  (should (equal (romacs-agent--socket-pid "/r/editor/12.pipe") 12))
  (should (equal (romacs-agent--socket-pid "/r/editor/12.sock") 12)))

(ert-deftest romacs-mcp-endpoint-elsewhere-a-pipe-is-no-family ()
  (if (eq system-type 'windows-nt) (should (featurep 'make-network-process '(:family pipe)))
    (should-not (featurep 'make-network-process '(:family pipe)))
    (should (equal (cadr (should-error (make-network-process :name "x" :family 'pipe :service "/tmp/x.pipe"))) "Unknown address family"))))

(ert-deftest romacs-mcp-endpoint-answers-is-left-and-is-known-as-left ()
  (romacs-mcp-endpoint-tests--in directory
    (let* ((file (expand-file-name (concat "e" romacs-mcp-endpoint-suffix) directory)) (server nil))
      (should-not (romacs-mcp-endpoint-answer file))
      (setq server (romacs-mcp-endpoint-tests--serve file))
      (should (eq (romacs-mcp-endpoint-answer file) t))
      (should (romacs-mcp--owned-socket-snapshot file))
      (should-not (romacs-mcp--stale-socket-id file))
      (should-error (romacs-mcp-endpoint-tests--serve file))
      (delete-process server)
      ;; Its file stays, and is known as left.
      (should (file-exists-p file))
      (should-not (romacs-mcp-endpoint-answer file))
      (should (romacs-mcp--stale-socket-id file))
      ;; A file of something else is never taken for one.
      (let ((other (expand-file-name (concat "o" romacs-mcp-endpoint-suffix) directory)))
        (write-region "someone's" nil other nil 'silent)
        (should-not (romacs-mcp-endpoint-answer other))
        (should-not (romacs-mcp--stale-socket-id other))
        (should-not (romacs-mcp-endpoint-node-p (file-attributes other 'integer) other))))))

(ert-deftest romacs-mcp-endpoint-a-file-not-an-endpoint-s-is-never-swept ()
  (skip-unless (eq system-type 'windows-nt))
  (romacs-mcp-endpoint-tests--in root
    (let ((editors (expand-file-name "editor/" root)) (romacs-mcp--socket nil))
      (make-directory editors)
      (set-file-modes editors #o700)
      ;; Number 0 is no process's, so each would be an ended editor's, if it were one.
      (pcase-dolist (`(,name ,text ,swept)
                     `(("0.pipe" "" t) ("1.pipe" "not a socket" nil) ("2.pipe" ,(concat "romacs-agent-" (make-string 32 ?a) "\n") t)
                       ("3.pipe" ,(concat "romacs-agent-" (make-string 32 ?A) "\n") nil) ("4.pipe" ,(make-string 100 ?a) nil)))
        (write-region text nil (expand-file-name name editors) nil 'silent))
      (cl-letf (((symbol-function 'romacs-agent--runtime-root) (lambda () root))
                ((symbol-function 'romacs-agent--pid-lives-p) #'ignore)
                ((symbol-function 'romacs-agent--state-root) (lambda () (expand-file-name "state/" root)))
                ((symbol-function 'romacs-agent--sessions-base) (lambda () (expand-file-name "none/" root))))
        (romacs-agent--sweep))
      (should (equal (directory-files editors nil "\\.pipe\\'") '("1.pipe" "3.pipe" "4.pipe"))))))

(ert-deftest romacs-mcp-endpoint-a-pipe-carries-lines-both-ways ()
  (skip-unless (eq system-type 'windows-nt))
  (romacs-mcp-endpoint-tests--in directory
    ;; Long, and not ASCII: a socket's whole name has 107 bytes.
    (let* ((deep (expand-file-name (mapconcat (lambda (_) (make-string 60 ?專)) (make-list 6 nil) "/") directory))
           (file (expand-file-name "host.pipe" deep)) (heard "") (said "") (ended nil) server client)
      (make-directory deep t)
      (should (> (string-bytes (encode-coding-string file 'utf-8)) 1000))
      (setq server (romacs-mcp-endpoint-tests--serve
                    file :coding 'utf-8-unix
                    :filter (lambda (peer text) (setq heard (concat heard text)) (ignore-errors (process-send-string peer (upcase text))))
                    :sentinel (lambda (_ event) (unless (string-prefix-p "open" event) (setq ended t)))))
      (with-temp-buffer
        (insert-file-contents file)
        (should (string-match-p "\\`romacs-agent-[0-9a-f]\\{32\\}\n\\'" (buffer-string))))
      (setq client (make-network-process :name "client" :family 'pipe :service file :noquery t :coding 'utf-8-unix
                                         :filter (lambda (_ text) (setq said (concat said text)))))
      (should (eq (process-status client) 'open))
      (process-send-string client "{\"line\": \"專\"}\n")
      (should (romacs-mcp-endpoint-tests--until (lambda () (equal said "{\"LINE\": \"專\"}\n"))))
      (should (equal heard "{\"line\": \"專\"}\n"))
      ;; No half-close: said, not passed over.
      (should (string-search "ends both ways" (cadr (should-error (process-send-eof client)))))
      (should (process-live-p client))
      ;; A line from one that goes at once is heard all the same.
      (setq heard "" ended nil)
      (let ((brief (make-network-process :name "brief" :family 'pipe :service file :noquery t)))
        (process-send-string brief "{\"stop\":true}\n")
        (delete-process brief))
      (should (romacs-mcp-endpoint-tests--until (lambda () (and ended (equal heard "{\"stop\":true}\n")))))
      (setq ended nil)
      (delete-process client)
      (should (romacs-mcp-endpoint-tests--until (lambda () ended)))
      (delete-process server)
      (let ((refused (should-error (make-network-process :name "late" :family 'pipe :service file) :type 'file-error)))
        (should (equal (nth 2 refused) "Connection refused")))
      (should-error (make-network-process :name "none" :family 'pipe :service (expand-file-name "none.pipe" directory)) :type 'file-missing))))

(ert-deftest romacs-mcp-endpoint-a-route-is-the-editor-s-own-name ()
  (skip-unless (eq system-type 'windows-nt))
  (romacs-mcp-endpoint-tests--in root
    (cl-letf (((symbol-function 'romacs-agent--runtime-root) (lambda () root)))
      (let* ((route (expand-file-name "route/K.sock" root)) (file (romacs-agent--route-file route)) (own (romacs-agent--own-socket))
             (romacs-mcp--socket own))
        (dolist (part '("route" "editor")) (make-directory (expand-file-name part root)) (set-file-modes (expand-file-name part root) #o700))
        (romacs-agent--lead route)
        (with-temp-buffer (insert-file-contents file) (should (equal (buffer-string) (format "%d.pipe\n" (emacs-pid)))))
        (should (equal (romacs-agent--route-target route) own))
        ;; What an earlier build wrote, or anyone else, leads nowhere.
        (dolist (line (list (concat own "\n") "12.sock\n" "../12.pipe\n" "12.pipe" "\\\\.\\pipe\\x\n" ""))
          (write-region line nil file nil 'silent)
          (should-not (romacs-agent--route-target route)))))))

(ert-deftest romacs-mcp-endpoint-busy-and-denied-are-somebody ()
  (skip-unless (eq system-type 'windows-nt))
  (romacs-mcp-endpoint-tests--in root
    ;; Number 0 is no process's, as a dead editor's is.
    (let ((file (expand-file-name "editor/0.pipe" root)) (error-said nil))
      (make-directory (file-name-directory file))
      (delete-process (romacs-mcp-endpoint-tests--serve file))
      (should (romacs-agent--stale-p file))
      (pcase-dolist (`(,said ,answer ,reached)
                     '(((file-error "make client process failed" "Resource temporarily unavailable") busy t)
                       ((permission-denied "make client process failed" "Permission denied") denied nil)
                       ((file-error "make client process failed" "Connection refused") nil nil)
                       ((file-missing "make client process failed" "No such file or directory") nil nil)))
        (setq error-said said)
        (cl-letf (((symbol-function 'make-network-process) (lambda (&rest _) (signal (car error-said) (cdr error-said)))))
          (should (eq (romacs-mcp-endpoint-answer file) answer))
          ;; Reached decides what is asked of it; somebody there, what is removed.
          (should (eq (romacs-agent--listening-p file) reached))
          (should (eq (null (romacs-agent--stale-p file)) (and answer t))))))))

(ert-deftest romacs-mcp-endpoint-a-supervisor-out-of-reach-is-said-not-doubled ()
  (skip-unless (eq system-type 'windows-nt))
  (romacs-mcp-endpoint-tests--in directory
    (let* ((file (expand-file-name "run/host.pipe" directory)) (held t) (answer nil)
           (session (romacs-agent--make :id "e1e1e1e1-0000-4000-8000-000000000000" :harness 'claude :provider "claude" :dir directory
                                        :cwd temporary-file-directory :host-socket file :options '(:supervision detached)))
           (record (lambda (socket) (romacs-agent--write-json (expand-file-name "host.json" directory) (romacs-mcp--object "pid" 4 "socket" socket)))))
      (cl-letf (((symbol-function 'romacs--agent-host-gone-p) (lambda (&rest _) (not held)))
                ((symbol-function 'romacs-mcp-endpoint-answer) (lambda (_) answer)))
        ;; No record of one, then one of this build's: a run just stopped holds the lock a moment, and is waited for.
        (should-not (romacs-agent--out-of-reach session))
        (funcall record file)
        (should-not (romacs-agent--out-of-reach session))
        (funcall record (upcase file))
        (should-not (romacs-agent--out-of-reach session))
        ;; An earlier build's, on a socket.
        (funcall record (expand-file-name "run/host.sock" directory))
        (should (string-search "host.sock" (romacs-agent--out-of-reach session)))
        (should-error (romacs-agent--check-resume session) :type 'user-error)
        (setq held nil)
        (should-not (romacs-agent--out-of-reach session))
        ;; This build's, of other rights.
        (setq held t answer 'denied)
        (funcall record file)
        (should (string-search "other rights" (romacs-agent--out-of-reach session)))
        ;; Its notes start no host of their own, and stay held.
        (let ((started nil) (romacs-agent--held-notes (make-hash-table :test #'equal)))
          (puthash (romacs-agent-id session) '(("note")) romacs-agent--held-notes)
          (let ((romacs-agent--notes-host (lambda (_) (setq started t))))
            (cl-letf (((symbol-function 'romacs-agent--supervisor-may-run-p) #'ignore)) (romacs-agent--ensure-host session))
            (should-not started)
            (should (gethash (romacs-agent-id session) romacs-agent--held-notes))))
        ;; While a notes host of this editor's is on its way, and for a child, it is not asked.
        (let ((romacs-agent--note-hosts (make-hash-table :test #'equal)))
          (puthash (romacs-agent-id session) t romacs-agent--note-hosts)
          (should-not (romacs-agent--out-of-reach session)))
        (setf (romacs-agent-options session) '(:supervision child))
        (should-not (romacs-agent--out-of-reach session))))))

(provide 'romacs-mcp-endpoint-tests)
;;; romacs-mcp-endpoint-tests.el ends here
