;;; romacs-agent-relay.el --- Relay routes, sockets, host control and journal readers -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Lower-layer host I/O primitives for `romacs-agent':
;; - Relay socket routing, editor endpoints, liveness probing, and stale
;;   socket sweeping.
;; - Host process stopping (`romacs-agent--stop-harness',
;;   `romacs-agent--stop-then'), and its start on Windows
;;   (`romacs-agent--run-apart').
;; - Legacy/explicit harness segments and journal reading across SQLite
;;   seams and `journal.jsonl'.
;; - Pure missing-directory (`cwd') helpers and `cwd' event folding.

;;; Code:
(require 'cl-lib)
(require 'json)
(require 'romacs-mcp)
(require 'romacs-agent-core)
(require 'romacs-agent-journal)

(declare-function warm-restart-pending-file "warm-restart" (server))
(declare-function romacs--agent-host-gone-p "crates/romacs-vm/src/prims/agent_log.rs" (dir &optional left))
(declare-function romacs-agent--journal-notes "romacs-agent-kept" (session type &optional end))
(declare-function romacs-agent-events-end "romacs-agent-events" (session))
(declare-function romacs-agent-events-last "romacs-agent-events" (session needles predicate &optional end))
(declare-function romacs-agent-events-p "romacs-agent-events" (session))
(declare-function romacs-agent-events-read "romacs-agent-events" (session function &optional from end skip))
(declare-function romacs-agent-events-seam "romacs-agent-events" (session))

;;; Relay routes and endpoints

;; The endpoint harness relays reach.  A named server serves its own
;; name's socket (romacs-server.el); any other editor serves its own,
;; agents/editor/PID.sock (PID.pipe on Windows, the file a named pipe is
;; found through).  Neither outlives its process, so a session's
;; relay names neither: it names the session's own route,
;; agents/route/KEY.sock, a link to the endpoint of the process attached to
;; that session.  On Windows the route is a file beside it,
;; agents/route/KEY.route, its one line the name of the endpoint's file in
;; agents/editor/, which the relay reads at each connect.  Attachment is
;; exclusive at the session's supervisor, so
;; exactly one live process leads each route, and the process attaching
;; after a restart (it restores at startup) leads it to itself.  Two
;; editors attached to different sessions each get their own sessions'
;; tools.  A relay an earlier build started names that editor's
;; romacs/session-PID/server.sock; the process attaching its session leads
;; that path to itself the same way.

(defun romacs-agent--own-socket ()
  "This editor's own endpoint, when it is no named server."
  (expand-file-name (format "editor/%d%s" (emacs-pid) romacs-mcp-endpoint-suffix) (romacs-agent--runtime-root)))

(defun romacs-agent--relay-args (session)
  "The arguments of SESSION's relay (romacs-mcp, its harness's Romacs MCP
server): its route, its session, how long a call may take, and, for a
named server, where a restart of it says it is under way, so a call made
meanwhile waits for the successor rather than be refused."
  (append (list "--socket" (romacs-agent--route session) "--reconnect"
                "--session" (romacs-agent-id session)
                "--reply-timeout" (number-to-string romacs-agent-reply-timeout))
          (when-let* ((server (bound-and-true-p romacs-server-name))
                      ((require 'warm-restart nil t)))
            (list "--restart-pending" (warm-restart-pending-file server)))))

(defun romacs-agent--route (session)
  "The path SESSION's relays name: a link to its attached process's endpoint,
named by the session's id (its record's directory name)."
  (expand-file-name (format "route/%s.sock" (romacs-agent-id session)) (romacs-agent--runtime-root)))

(defun romacs-agent--sessions-base ()
  "Where earlier builds kept per-process endpoints: romacs/session-PID/."
  (expand-file-name "romacs/" (or (romacs-agent--xdg-runtime-dir) temporary-file-directory)))

(defun romacs-agent--endpoint ()
  "This process's endpoint, started when first needed: a named server's,
else this editor's own."
  (unless romacs-mcp--socket
    (let ((own (romacs-agent--own-socket)))
      (romacs-agent--private-directory (file-name-directory own))
      (romacs-mcp-start own)))
  romacs-mcp--socket)

(defun romacs-agent--listening-p (socket)
  "Whether something answers at SOCKET, a link followed, and this editor
can reach it: not one of another user's, or of other rights."
  (and (memq (romacs-mcp-endpoint-answer socket) '(t busy)) t))

(defun romacs-agent--route-file (path)
  "Where route PATH (route/KEY.sock) is a file: route/KEY.route on Windows,
whose relays follow no file link; nil where PATH itself is a link."
  (and (eq system-type 'windows-nt) (concat (file-name-sans-extension path) ".route")))

(defun romacs-agent--route-target (path)
  "The endpoint route PATH leads to: its link's target, or the editor's
that its route file's line names; nil when it leads nowhere."
  (let ((file (romacs-agent--route-file path)))
    (if (not file)
        (file-symlink-p path)
      (and (file-regular-p file) (not (file-symlink-p file))
           (with-temp-buffer
             (let ((coding-system-for-read 'utf-8-unix)) (insert-file-contents file nil 0 64))
             (and (string-match "\\`\\([0-9]+\\.pipe\\)\n\\'" (buffer-string))
                  (expand-file-name (concat "../editor/" (match-string 1 (buffer-string))) (file-name-directory file))))))))

(defun romacs-agent--lead (path)
  "Make PATH lead to this process's endpoint: a link, or the route file
`romacs-agent--route-file' names, replacing one there atomically
\(rename(2)), so a relay reads the old endpoint or the new.  Another node
there (a socket, a directory) is left alone."
  (let ((temporary (format "%s.%d" path (emacs-pid))) (delete-by-moving-to-trash nil)
        (file (romacs-agent--route-file path)))
    (cond ((and file (not (file-equal-p (file-name-directory (romacs-agent--endpoint))
                                        (expand-file-name "editor/" (romacs-agent--runtime-root)))))
           ;; A relay on Windows reads a route to an editor's own endpoint alone (romacs-mcp's `local.rs'); one
           ;; this route led to before is no longer this session's.
           (when (and (file-regular-p file) (not (file-symlink-p file))) (delete-file file))
           (message "Agent relays reach an editor's endpoint in %seditor/ alone, not %s"
                    (romacs-agent--runtime-root) (romacs-agent--endpoint)))
          ((and file (or (file-regular-p file) (not (file-exists-p file))) (not (file-symlink-p file)))
           (let ((endpoint (romacs-agent--endpoint)) (coding-system-for-write 'utf-8-unix))
             (romacs-mcp-write-private file (lambda () (insert (file-name-nondirectory endpoint) "\n")))))
          (file nil)
          ((or (file-symlink-p path) (not (file-exists-p path)))
           (when (file-symlink-p temporary) (delete-file temporary))
           (make-symbolic-link (romacs-agent--endpoint) temporary)
           (rename-file temporary path t)))))

(defun romacs-agent--legacy-relays (session)
  "The romacs/session-PID/ endpoints SESSION's relays name, from an
earlier build."
  (let ((sockets nil))
    (dolist (file '("mcp.json" "manifest.json"))
      (let ((path (expand-file-name file (romacs-agent-dir session))))
        (when (file-readable-p path)
          (with-temp-buffer
            (let ((coding-system-for-read 'utf-8)) (insert-file-contents path))
            (while (re-search-forward "[^\"\\]*/session-[0-9]+/server\\.sock" nil t)
              (push (match-string 0) sockets))))))
    (delete-dups sockets)))

(defun romacs-agent--socket-pid (socket)
  "The process number an editor's own SOCKET path carries."
  (and (string-match "/\\(?:session-\\([0-9]+\\)/server\\|editor/\\([0-9]+\\)\\)\\.\\(?:sock\\|pipe\\)\\'" socket)
       (string-to-number (or (match-string 1 socket) (match-string 2 socket)))))

(defun romacs-agent--pid-lives-p (pid)
  "Whether a process numbered PID runs; on Windows, which lists none yet,
the number alone is asked of (signal 0), and one used again counts."
  (if (eq system-type 'windows-nt) (and (> pid 0) (eql (signal-process pid 0) 0))
    (process-attributes pid)))

(defun romacs-agent--stale-p (path)
  "Whether PATH is an endpoint of ours its process left (that process gone,
nobody there) or a link of ours to nothing that answers."
  (let ((attributes (file-attributes path 'integer)))
    (and attributes (equal (file-attribute-user-id attributes) (romacs-user-id))
         (or (stringp (file-attribute-type attributes))
             (romacs-mcp-endpoint-node-p attributes path))
         (not (romacs-agent--pid-lives-p (or (romacs-agent--socket-pid path) 0)))
         (not (romacs-mcp-endpoint-answer path)))))

(defun romacs-agent--stale-route-p (file)
  "Whether route FILE (Windows) is this user's and its endpoint answers
nowhere: its line read as `romacs-agent--route-target' reads it."
  (let ((attributes (file-attributes file 'integer)))
    (and attributes (null (file-attribute-type attributes))
         (equal (file-attribute-user-id attributes) (romacs-user-id))
         (let ((endpoint (romacs-agent--route-target (concat (file-name-sans-extension file) ".sock"))))
           (not (and endpoint (romacs-mcp-endpoint-answer endpoint)))))))

(defun romacs-agent--route-here (session)
  "Lead SESSION's relay routes to this editor.
Keep live listeners on legacy paths and replace their stale sockets.
Without local sockets no relay runs, and there is no route to lead."
  (when (romacs-agent--local-sockets-p)
    (romacs-agent--route-here-now session)))

(defun romacs-agent--route-here-now (session)
  "`romacs-agent--route-here' SESSION, local sockets being made."
  (romacs-agent--private-directory (file-name-directory (romacs-agent--route session)))
  (romacs-agent--lead (romacs-agent--route session))
  (dolist (socket (romacs-agent--legacy-relays session))
    (when (and (romacs-agent--own-directory-p (file-name-directory socket))
               (not (equal (file-symlink-p socket) romacs-mcp--socket)))
      (let ((delete-by-moving-to-trash nil))
        (when (and (file-exists-p socket) (not (file-symlink-p socket)) (romacs-agent--stale-p socket))
          (delete-file socket))
        (when (or (not (file-exists-p socket)) (romacs-agent--stale-p socket))
          (romacs-agent--lead socket))))))

(defun romacs-agent--drop-relays (id)
  "Session ID is no longer attached here: its relays' connections to this
endpoint close, so they reconnect through its route to the process that
attaches it next."
  (dolist (peer (copy-sequence romacs-mcp--peers))
    (when (equal (process-get peer 'romacs-agent-session) id)
      (romacs-mcp--close peer))))

(defun romacs-agent-relay-claimed (id)
  "Lead loaded session ID's relays to this editor's endpoint."
  (when-let* ((session (romacs-agent-loaded id)))
    (romacs-agent--route-here session)))

(defun romacs-agent-relay-attached (id)
  "Lead session ID's relays here when its supervisor keeps the attachment.
Ignore an unloaded ID."
  (when-let* ((session (romacs-agent-loaded id)))
    (romacs-agent--route-here session)))

(defun romacs-agent-relay-detached (id)
  "Close session ID's relay connections so they reconnect through its route."
  (romacs-agent--drop-relays id))

(defun romacs-agent--kept (session process)
  "PROCESS's first line from SESSION's supervisor that is no refusal: the
attachment is kept (a refusal is the only line a refused attach gets, and
a kept one always gets one: the replay starts at the last record seen, or
the acknowledgement {\"attached\": ID} a supervisor sends).  SESSION's
relays lead here from now."
  (unless (process-get process 'romacs-agent-kept)
    (process-put process 'romacs-agent-kept t)
    (romacs-agent--summary-stale (romacs-agent-id session))
    (when (and (eq (romacs-agent-connection session) process) (process-live-p process))
      (romacs-agent-relay-attached (romacs-agent-id session)))))

(defun romacs-agent--attached-p (id)
  "Whether loaded session ID has a live, acknowledged supervisor connection.
When its chat moves to its own owner, read the session summary's
`:attached' here."
  (when-let* ((session (romacs-agent-loaded id)))
    (let ((connection (romacs-agent-connection session)))
      (and (process-live-p connection) (process-get connection 'romacs-agent-kept)))))

(defun romacs-agent--route-attached ()
  "Redirect attached sessions' relays to the new endpoint
\(a named server took over)."
  (maphash (lambda (id _) (when (romacs-agent--attached-p id) (romacs-agent-relay-claimed id)))
           romacs-agent--sessions))

(defun romacs-agent--sweep ()
  "Remove what ended processes left: routes of sessions gone, other
editors' own sockets, and earlier builds' romacs/session-PID/ directories
no session's relay names.  Only nodes of this user whose process is gone
and that nothing answers at."
  (let ((runtime (romacs-agent--runtime-root))
        (legacy (make-hash-table :test #'equal)) (delete-by-moving-to-trash nil))
    (maphash (lambda (_ session)
               (dolist (socket (romacs-agent--legacy-relays session)) (puthash socket t legacy)))
             romacs-agent--sessions)
    ;; A route whose session's record is gone: its record is made before
    ;; its route (romacs-agent--create, then the launch), so a session
    ;; another process is creating keeps its route.  One that still answers
    ;; stays too: a process with another state root sees no records at all.
    (let ((routes (expand-file-name "route/" runtime)))
      (when (romacs-agent--own-directory-p routes)
        (dolist (route (directory-files routes t (if (romacs-agent--route-file "") "\\.route\\'" "\\.sock\\'")))
          (unless (file-directory-p (expand-file-name (file-name-base route) (romacs-agent--state-root)))
            ;; Another HOME's process sees no record of a live session here.
            (when (if (romacs-agent--route-file "") (romacs-agent--stale-route-p route)
                    (and (file-symlink-p route) (romacs-agent--stale-p route)))
              (delete-file route))))))
    (let ((editor (expand-file-name "editor/" runtime)))
      (when (romacs-agent--own-directory-p editor)
        (dolist (socket (directory-files editor t "\\`[0-9]+\\.\\(?:sock\\|pipe\\)\\'"))
          (when (and (not (equal socket romacs-mcp--socket)) (romacs-agent--stale-p socket))
            (delete-file socket)))))
    (let ((base (romacs-agent--sessions-base)))
      (dolist (directory (and (file-directory-p base) (directory-files base t "\\`session-[0-9]+\\'")))
        (let ((socket (expand-file-name "server.sock" directory)))
          (when (and (romacs-agent--own-directory-p directory) (not (gethash socket legacy))
                     (not (romacs-agent--pid-lives-p (romacs-agent--socket-pid socket))))
            (when (romacs-agent--stale-p socket) (delete-file socket))
            ;; Only an emptied directory: anything else in it is not ours.
            (unless (or (file-exists-p socket) (file-symlink-p socket))
              (ignore-errors (delete-directory directory)))))))))

;;; Host liveness and process control

(defun romacs-agent--supervisor-listens-p (session)
  "Whether SESSION's supervisor answers at its socket, as a server's load
of its record asks.  A socket of this user's nothing answers at is one an
ended supervisor left (a unit stop ends it before it removes its socket):
it is dead, and removed, so SESSION and every later start load from what
it kept, as with no socket, instead of replaying its whole journal each
time.  One a supervisor starting now has bound there since it was looked
at is another file, and stays.  On Windows a refusal alone is no word of
its end: it is dead when the lock it holds for its life is free, and its
endpoint's file is removed under that lock (`romacs--agent-host-gone-p'),
so never one a supervisor starting now is making; and what listens in a
directory that is not this user's alone is not asked.
A session whose attachment just ended looks again
by the socket's presence (`romacs-agent--reattach-later'): its supervisor
may be starting again."
  (let* ((socket (romacs-agent-host-socket session))
         (seen (file-attributes socket 'integer)))
    (cond ((null seen) nil)
          ((and (eq system-type 'windows-nt) (not (romacs-agent--own-directory-p (file-name-directory socket)))) nil)
          ((romacs-agent--listening-p socket) t)
          ((eq system-type 'windows-nt)
           (when (and (equal (file-attribute-user-id seen) (romacs-user-id)) (romacs-mcp-endpoint-node-p seen socket))
             (ignore-errors (romacs--agent-host-gone-p (romacs-agent-dir session) socket)))
           nil)
          (t (let ((now (file-attributes socket 'integer)) (delete-by-moving-to-trash nil))
               (when (and now (eql (file-attribute-inode-number now) (file-attribute-inode-number seen))
                          (equal (file-attribute-user-id now) (romacs-user-id))
                          (string-prefix-p "s" (file-attribute-modes now)))
                 (ignore-errors (delete-file socket))))
             nil))))

(defvar romacs-agent--note-hosts (make-hash-table :test #'equal)
  "Each session id to the connection to the notes-only host started for
it, or t while that host starts.  Its own, never the session's
connection: the session has no supervisor attached, whatever it says.")

(defun romacs-agent--out-of-reach (session)
  "Why SESSION's supervisor, which runs, cannot be reached from this
Romacs: a sentence, or nil when none runs or nothing says so.  On Windows
alone: one an earlier Romacs started, on a socket or in another runtime
directory, or one with other rights.  Another host of the session would
only wait for the lock it holds.  That lock alone is no word of it: a run
just stopped holds it a moment longer, and the next is right to wait."
  (when (and (eq system-type 'windows-nt) (romacs-agent--detached-p session)
             (not (process-live-p (romacs-agent-connection session)))
             (not (gethash (romacs-agent-id session) romacs-agent--note-hosts)))
    (let* ((host (romacs-agent--read-json (expand-file-name "host.json" (romacs-agent-dir session))))
           (at (and (hash-table-p host) (gethash "socket" host)))
           (file (romacs-agent-host-socket session))
           (why (cond ((not (stringp at)) nil)
                      ((not (equal (downcase (expand-file-name at)) (downcase (expand-file-name file))))
                       (format "it listens at %s" at))
                      ((eq (romacs-mcp-endpoint-answer file) 'denied) "it has other rights than this one"))))
      (when (and why (not (ignore-errors (romacs--agent-host-gone-p (romacs-agent-dir session)))))
        (format "This session's supervisor runs and cannot be reached from this Romacs: %s.  Stop it where it was started, or sign out of Windows"
                why)))))

(defun romacs-agent--say-out-of-reach (session)
  "Say why SESSION's supervisor is out of reach, when it is; return that."
  (when-let* ((why (romacs-agent--out-of-reach session))) (message "%s" why) why))

(defun romacs-agent-host-count ()
  "How many loaded sessions have a live connection to their host now.
Counts this process's connections only and probes no socket, so it is
cheap enough for a redraw (`M-x romacs-services')."
  (let ((count 0))
    (maphash (lambda (_id session)
               (when (process-live-p (romacs-agent-connection session)) (cl-incf count)))
             romacs-agent--sessions)
    count))

(defun romacs-agent--live-host-p (session)
  "Whether SESSION has a live supervisor connection or listening host socket."
  (or (process-live-p (romacs-agent-connection session))
      (and (romacs-agent-host-socket session)
           (romacs-agent--supervisor-listens-p session))))

(defvar romacs-agent--relaunching (make-hash-table :test #'eq :weakness 'key)
  "The sessions a relaunch stopped and resumes once their run is gone
\(`romacs-agent--resume-when-gone'): the first resume takes one from here
\(`romacs-agent--resume-now'), and its old run's end resumes none
\(`romacs-agent--sentinel').")

(defvar romacs-agent--stops (make-hash-table :test #'eq :weakness 'key)
  "Each session whose stop its supervisor has not taken yet to a cons of
the timer that asks again and whether that supervisor was starting: one
at a time, and none past a new run's beginning (`romacs-agent--drop-stop').")

(defun romacs-agent--drop-stop (session)
  "Forget a stop of SESSION's still to be taken: a new run begins, or it is
asked anew.  It was for the run before, never for the next.  Return
whether it waited for a supervisor still starting."
  (let ((stop (gethash session romacs-agent--stops)))
    (when (timerp (car stop)) (cancel-timer (car stop)))
    (remhash session romacs-agent--stops)
    (cdr stop)))

(defun romacs-agent--when-attached (session function &optional tries)
  "Call FUNCTION, SESSION's stop, once SESSION is attached, if it is within
a launch's window (`romacs-agent--launch-tries'), as long as attaching is
tried."
  (romacs-agent--drop-stop session)
  (if (process-live-p (romacs-agent-connection session))
      (funcall function)
    (let ((tries (or tries romacs-agent--launch-tries)))
      (when (> tries 0)
        (puthash session (list (run-at-time 0.1 nil #'romacs-agent--when-attached session function (1- tries)))
                 romacs-agent--stops)))))

(defun romacs-agent--run-apart (session command)
  "Run COMMAND, a host of SESSION's, detached on Windows, which has no
user manager and no `setsid': a program not waited for (destination 0),
which outlives this editor, in a console of its own.  Its socket's
directory is made this user's alone first, as that is what guards it."
  (romacs-agent--private-directory (file-name-directory (romacs-agent-host-socket session)))
  ;; Its arguments (paths, a directory) go out as UTF-8, whatever the locale.
  (let ((coding-system-for-write 'utf-8-unix))
    (apply #'call-process (car command) nil 0 nil (cdr command))))

(defun romacs-agent--ask-stop (session)
  "Ask SESSION's supervisor to end its harness: what ends it on Windows,
where a pid is no authority over a process and a supervisor outlives the
editor that started it.  It journals the exit, then ends with all its
harness started.  A detached one is asked over a connection of its own,
which it closes: this editor need not be attached, and a line the harness
does not read, holding up the attachment, holds up no stop.  Signals
`file-error' when none listens."
  (process-send-string (if (romacs-agent--detached-p session)
                           (romacs-agent--reach session :name "romacs-agent-stop" :coding 'utf-8-unix :noquery t)
                         (romacs-agent-connection session))
                       (concat (json-serialize (romacs-mcp--object "stop" t)) "\n")))

(defun romacs-agent--takes-stop-p (session)
  "Whether SESSION's supervisor answers and took a stop asked of it now.
Not a notes-only host, which has no harness and goes by itself, nor one
gone between the two looks."
  (let ((host (romacs-agent--read-json (expand-file-name "host.json" (romacs-agent-dir session)))))
    (and (not (and (hash-table-p host) (eq (gethash "notesOnly" host) t)))
         (romacs-agent--supervisor-listens-p session)
         (condition-case nil (progn (romacs-agent--ask-stop session) t) (file-error nil)))))

(defvar romacs-agent--runs-on-function #'ignore
  "Called with a session whose supervisor runs and took no stop.")

(defun romacs-agent--stop-apart (session &optional launching tries)
  "Stop SESSION's detached supervisor on Windows, attached here or not.
It is asked until it takes the stop, for a launch's window
\(`romacs-agent--launch-tries'), TRIES more times.  One whose lock is free
has ended already, or, LAUNCHING, is not up yet, as it was for a stop this
one takes the place of.  One that runs and took none by then runs on
\(`romacs-agent--runs-on-function'), never taken for stopped."
  (let ((launching (or (romacs-agent--drop-stop session) launching)) (tries (or tries romacs-agent--launch-tries)))
    (unless (romacs-agent--takes-stop-p session)
      (let ((gone (ignore-errors (romacs--agent-host-gone-p (romacs-agent-dir session)))))
        (cond ((and gone (or (not launching) (<= tries 0))))
              ((> tries 0)
               (puthash session (cons (run-at-time 0.1 nil #'romacs-agent--stop-apart session launching (1- tries)) launching)
                        romacs-agent--stops))
              (t (funcall romacs-agent--runs-on-function session)))))))

(defun romacs-agent--term-detached (pid)
  "Send TERM to PID, a supervisor run detached, and to what it started:
its process group when it leads one, as `setsid' starts it
\(`romacs-agent--launch'), so its harness's own children (MCP servers)
end with it and none is left behind; else PID alone.  Return what
`signal-process' returned."
  (signal-process (if (eql (alist-get 'pgrp (process-attributes pid)) pid) (- pid) pid) 'TERM))

(defun romacs-agent--stop-harness (session)
  "Stop SESSION's current harness without changing its stop or watch
records: its unit (its cgroup, everything in it), or, run detached, its
supervisor and what it started (`romacs-agent--term-detached')."
  (cond ((romacs-agent-unit session)
         (call-process "systemctl" nil 0 nil "--user" "stop" (romacs-agent-unit session)))
        ((and (eq system-type 'windows-nt) (romacs-agent--detached-p session))
         ;; Attached, while it starts, may be to a notes-only host it waits for.
         (romacs-agent--stop-apart session (eq (romacs-agent-state session) 'starting)))
        ;; Detached, only while attached: the pids are then the live
        ;; supervisor's, not ones an ended one left for others to reuse.
        ((process-live-p (romacs-agent-connection session))
         (when-let* ((pid (romacs-agent--host-pid session))) (romacs-agent--term-detached pid))
         (when-let* ((pid (romacs-agent-harness-pid session))) (signal-process pid 'TERM)))
        ;; Just launched: stopped once attached.
        ((eq (romacs-agent-state session) 'starting)
         (romacs-agent--when-attached session (lambda () (romacs-agent--stop-harness session))))))

(defun romacs-agent--stop-then (session then)
  "Stop SESSION's harness, then call THEN: once its unit is gone, as the
next run takes the unit's name; at once when it ran detached."
  (if-let* ((unit (romacs-agent-unit session)))
      (make-process :name "romacs-agent-restart" :noquery t :connection-type 'pipe
                    :command (list "systemctl" "--user" "stop" unit)
                    :sentinel (lambda (process _event) (unless (process-live-p process) (funcall then))))
    (romacs-agent--stop-harness session)
    (funcall then)))

;;; Segments and journal reading

(defun romacs-agent--derive-legacy-segments (session)
  "Derive exact segments for legacy SESSION from `manifest.json' and `renew' notes.
Returns nil when SESSION switched harnesses (`startHarness' or `run' note),
lost its conversation on rehome, or has a `renew' note with a null id."
  (or (romacs-agent-segments session)
      (let* ((manifest (romacs-agent--manifest-of session))
             (start (or (and manifest (romacs-agent--value (gethash "startHarness" manifest)))
                        (romacs-agent--switched-from session)))
             (harness-name (and manifest (romacs-agent--value (gethash "harness" manifest))))
             (harness (if (and (stringp harness-name) (not (string-empty-p harness-name)))
                          (intern harness-name)
                        (romacs-agent-harness session)))
             (config-dir (or (and manifest (romacs-agent--value (gethash "configDir" manifest)))
                             (romacs-agent-config-dir session)))
             (current-id (or (and manifest (romacs-agent--value (gethash "harnessSession" manifest)))
                             (romacs-agent-harness-session session))))
        (when (and (not start) harness (stringp current-id) (not (string-empty-p current-id)))
          (require 'romacs-agent-kept)
          (unless (or (cl-some (lambda (n) (eq (gethash "lost" n) t))
                               (romacs-agent--journal-notes session "cwd"))
                      (cl-some (lambda (n)
                                 (let ((h (romacs-agent--value (gethash "harness" n))))
                                   (and (stringp h) (not (eq (intern h) harness)))))
                               (romacs-agent--journal-notes session "run")))
            (romacs-agent--legacy-chain
             (romacs-agent--journal-notes session "renew") harness config-dir current-id))))))

(defun romacs-agent--seed-segments (session)
  "Seed SESSION's segments from on-disk `manifest.json' or exact `renew' notes."
  (unless (romacs-agent-segments session)
    (when-let* ((manifest (romacs-agent--manifest-of session)))
      (if-let* ((existing (romacs-agent--segments-of (gethash "segments" manifest))))
          (romacs-agent--set-segments session existing)
        (when-let* ((derived (romacs-agent--derive-legacy-segments session)))
          (romacs-agent--set-segments session derived))))))

(defun romacs-agent--note-segment (session native)
  "Record NATIVE, SESSION's harness conversation now, in its segments in
memory, under its harness now, seeding its exact legacy segments first."
  (romacs-agent--seed-segments session)
  (when (and native (not (romacs-agent--legacy-incomplete-p session)))
    (romacs-agent--record-segment session (romacs-agent-harness session)
                                  (romacs-agent-config-dir session) native)))

(defun romacs-agent--put-harness-session (session native &rest extra)
  "Write NATIVE as SESSION's `harnessSession' (and any EXTRA manifest fields),
seeding exact legacy segments and recording NATIVE in `segments'."
  (romacs-agent--note-segment session native)
  (apply #'romacs-agent--manifest-put session
         "harnessSession" (or native :null)
         (append (when (romacs-agent-segments session)
                   (list "segments" (romacs-agent--segments-object (romacs-agent-segments session))))
                 extra)))

(defun romacs-agent--session-segments (session)
  "SESSION's exact harness segments, oldest first: each (:harness :config-dir :id).
Returns explicit `segments' from the manifest when present; otherwise
derives them from `renew' notes (`romacs-agent--derive-legacy-segments')."
  (romacs-agent--derive-legacy-segments session))

(defun romacs-agent--seq-floor (session)
  "`--seq-floor' and SESSION's last seq, for a host to number on from, or
nil at none: its records in SQLite (`romacs-agent-events-p') included,
which no host reads, so its journal or ring goes on from them."
  (let ((seq (max (romacs-agent-seq session)
                  (if (romacs-agent-events-p session) (1- (romacs-agent-events-end session)) 0))))
    (and (> seq 0) (list "--seq-floor" (number-to-string seq)))))

;; The journal reader below (`romacs-agent--read-journal-file' and the
;; `romacs-agent--journal-file-*' functions) reads a session's
;; journal.jsonl, as its host writes it.

(defun romacs-agent--journal-records (session)
  "SESSION's journal records, oldest first."
  (let ((records nil))
    (romacs-agent--read-journal session (lambda (record) (push record records)))
    (nreverse records)))

(defun romacs-agent--journal-last (session needles predicate)
  "The last record of SESSION's records that PREDICATE holds for, or nil.
Only a record holding one of NEEDLES, strings, is parsed: from SQLite
\(`romacs-agent-events-last') or a journal (`romacs-agent--journal-file-last')."
  (if-let* ((seam (romacs-agent-events-seam session)))
      (or (and (cdr seam) (romacs-agent--journal-file-last session needles predicate (cdr seam)))
          (romacs-agent-events-last session needles predicate (car seam)))
    (romacs-agent--journal-file-last session needles predicate)))

(defun romacs-agent--read-journal (session function &optional from end skip)
  "Call FUNCTION with each of SESSION's records, in order, from place FROM
\(a record's) when given, to place END (after a record) when given:
places as its records' readers give them (bytes of a journal, seqs of
SQLite, `romacs-agent-events-p'), passed on without looking inside.
SKIP, called in a buffer of the records read, one a line, returns a
function of a line's start and end, or nil: the lines it says yes to are
passed over, unparsed."
  (if-let* ((seam (romacs-agent-events-seam session)))
      ;; SQLite's records before its seam, then its journal's, places seqs still.
      (let ((floor (max (or from 0) (car seam))))
        (romacs-agent-events-read session function from (if end (min end (car seam)) (car seam)) skip)
        (when (and (cdr seam) (or (null end) (< floor end)))
          (romacs-agent--read-journal-file
           session (lambda (record)
                     (let ((seq (gethash "seq" record)))
                       (when (and (integerp seq) (>= seq floor) (or (null end) (< seq end))) (funcall function record))))
           (cdr seam) nil skip)))
    (romacs-agent--read-journal-file session function from end skip)))

(defun romacs-agent--harness-at (session seq)
  "The harness SESSION's record SEQ ran under: the one its last run note
up to SEQ names, else the one its records began in; for a session that
never switched harness (`romacs-agent-switch-harness'), its own."
  (if-let* ((start (romacs-agent--switched-from session)))
      (or (when-let* ((record (romacs-agent--journal-last
                               session '("\"type\":\"run\"")
                               (lambda (record)
                                 (and (<= (gethash "seq" record 0) seq) (romacs-agent--note-p record "run")
                                      (stringp (gethash "harness" (gethash "note" record))))))))
            (intern (gethash "harness" (gethash "note" record))))
          (intern start))
    (romacs-agent-harness session)))

;;; Missing-directory helpers

;; A task's directory can go while the task lives on: a worktree removed
;; once its branch merged.  Its harness then runs again from the nearest
;; of that directory's parents that exists: always there, closest to the
;; work it did, and no other writer's checkout it was not already in.

(defun romacs-agent--nearest-directory (directory exists)
  "DIRECTORY, or the nearest of its parents EXISTS (a predicate of a
directory) says is there, as an absolute name without its slash: the
root, when none is."
  (let ((dir (directory-file-name (expand-file-name directory))))
    (while (not (or (funcall exists dir)
                    (equal dir (directory-file-name (file-name-directory dir)))))
      (setq dir (directory-file-name (file-name-directory dir))))
    dir))

(defun romacs-agent--cwd-note (from to lost)
  "What a task's next message is told first once its directory FROM is
gone and it runs from TO.  LOST: its conversation could not be put where
its harness looks for it from TO."
  (concat (format "Romacs: this task's directory %s no longer exists, so it now runs from %s instead."
                  from to)
          (if lost " Its conversation could not follow it there: you may start fresh, without the turns before this one." "")
          "\n\n"))

(defun romacs-agent--with-note (brief note)
  "BRIEF with NOTE after it, once: a BRIEF holding NOTE already is BRIEF."
  (if (and brief (string-search note brief)) brief (concat brief note)))

(defun romacs-agent--cwd-gone-p (session)
  "Whether SESSION's directory, when it has one, no longer exists."
  (when-let* ((cwd (romacs-agent-cwd session))) (not (file-directory-p cwd))))

(defun romacs-agent--copy-once (copies)
  "Make each of COPIES, (SOURCE . TARGET), absolute, a file or a whole
directory, unless TARGET exists: copied under a temporary name beside
TARGET and renamed to it, so a TARGET there is a whole copy, kept as it
is.  A copy that fails leaves nothing.  SOURCE is never changed."
  (pcase-dolist (`(,source . ,target) copies)
    (unless (file-exists-p target)
      (make-directory (file-name-directory (directory-file-name target)) t)
      (let ((temporary (make-temp-name (concat (directory-file-name target) ".romacs-"))))
        (condition-case err
            (progn (if (file-directory-p source)
                       (copy-directory source temporary t nil t)
                     (copy-file source temporary nil t))
                   (rename-file temporary target))
          (error (if (file-directory-p temporary) (delete-directory temporary t)
                   (ignore-errors (delete-file temporary)))
                 ;; Made meanwhile, whole: kept.
                 (unless (eq (car err) 'file-already-exists) (signal (car err) (cdr err)))))))))

(defun romacs-agent--apply-cwd-event (session event)
  "Fold a `cwd' EVENT, SESSION's move from a directory gone: a conversation
begun anew is its conversation from here, in its manifest too, whatever
an earlier run named; replayed, not live, its note waits again for the
next message, unless an input since took it (`romacs-agent--rehome' gave
it live).  Its status line."
  (when-let* ((anew (plist-get event :anew))
              ((not (equal anew (romacs-agent-harness-session session)))))
    (setf (romacs-agent-harness-session session) anew)
    (romacs-agent--put-harness-session session anew))
  (unless (romacs-agent-caught-up session)
    (setf (romacs-agent-brief session)
          (romacs-agent--with-note (romacs-agent-brief session)
                                   (romacs-agent--cwd-note (plist-get event :from) (plist-get event :to)
                                                           (plist-get event :lost)))))
  (list :type 'status :text (format "runs from %s: %s is gone" (plist-get event :to) (plist-get event :from))))

(provide 'romacs-agent-relay)
;;; romacs-agent-relay.el ends here
