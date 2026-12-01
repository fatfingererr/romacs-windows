;;; live-image.el --- the session's live image  -*- lexical-binding: t -*-

;;; Commentary:

;; Not in GNU (lane live-image).  A live image is this session's state,
;; copied at idle and written as an image (crates/romacs-vm/src/world/save.rs):
;; a worker adopts it in place of the world the session booted from, so
;; what the session loaded and set up, its children have too.
;;
;; The policy is here: a pass is asked for once the session has been idle
;; for `romacs-live-image-idle-delay' seconds and wrote something since its
;; last image, but the variables every process has its own of
;; (`romacs-live-image-process-local').  The GUI's idle pass asks
;; (`romacs--live-image-idle'), and its wait steps the pass: input ends
;; it, and the next quiet moment asks again; process output and timers
;; wait for it, for at most two seconds (crates/romacs-vm-gui/src/live_image.rs).
;; A worker that adopts an image drops what the session's process held
;; (`romacs--live-image-adopted').
;;
;; A worker of the image has no compiled tree-sitter query: the copy keeps
;; a query's source and drops what it compiled to, so a tree-sitter mode's
;; first use there compiles its queries again.

;;; Code:

(defvar romacs-live-image-idle-delay 5
  "Seconds of idleness after which the session copies itself into a live
image, when it wrote something since its last one; nil never does.  A copy
reads the whole heap, in steps short enough that a key is read at once,
and writes it to `romacs-live-image-directory' from another thread.")

(defvar romacs-live-image-directory nil
  "Where the session's live image is written, one at a time; nil for
\"romacs/live-images\" in the user's state directory (XDG_STATE_HOME, else
~/.local/state).")

(defvar romacs-live-image-process-local
  '(timer-list timer-idle-list timer-event-last timer-event-last-1 timer-event-last-2
    this-command last-command real-this-command real-last-command this-original-command
    last-command-event last-input-event last-nonmenu-event last-event-frame last-repeatable-command
    current-prefix-arg prefix-arg last-prefix-arg deactivate-mark
    romacs--old-selected-frame romacs--old-selected-window romacs--window-change-record
    romacs--isolates romacs--isolate-generation romacs--isolate-waiting romacs--isolate-inbox
    romacs--live-image-asked)
  "Variables each process has its own of: the timers', the command
loop's, the window change functions' and the workers'.  Written since the
session's live image, they ask for no new one, and a worker of the image
keeps its own.")

(defvar romacs--live-image-asked nil
  "The last pass asked for: (TIME ABANDONED STREAK), when it was asked,
how many passes had been abandoned then, and how many in a row were
abandoned before it (`romacs--live-image-streak').")

(defun romacs--live-image-streak (state)
  "How many passes in a row were abandoned with no key typed since each
was asked for, the live images being STATE: for holding process output
and timers too long, a VM not at rest, or input that does not end
idleness (the pointer's).  A key ends the streak: the idle delay after it
already spaces the passes keys abandon."
  (let ((asked romacs--live-image-asked)
        (idle (current-idle-time)))
    (if (and asked idle (> (plist-get state :abandoned) (nth 1 asked))
             (>= (float-time idle) (- (float-time) (car asked))))
        (1+ (nth 2 asked))
      0)))

(defun romacs--live-image-backoff (state)
  "Seconds until a pass may be asked for, the live images being STATE, 0
when it may now: after a streak of abandoned passes
\(`romacs--live-image-streak'), the next waits twice as long as the one
before it, from `romacs-live-image-idle-delay' up to five minutes, so a
session never quiet long enough for a pass does not copy itself over and
over."
  (let ((streak (romacs--live-image-streak state)))
    (if (zerop streak) 0
      (max 0 (- (min 300 (* romacs-live-image-idle-delay (expt 2 streak)))
                (- (float-time) (car romacs--live-image-asked)))))))

(defun romacs--live-image-ask (state)
  "Ask for a pass of the live image, the live images being STATE."
  (let ((streak (romacs--live-image-streak state)))
    (setq romacs--live-image-asked (list (float-time) (plist-get state :abandoned) streak))
    (romacs--live-image-start (romacs--live-image-directory) (cdr isolate-world))))

(defun romacs--live-image-directory ()
  "Where live images go: `romacs-live-image-directory', or its default."
  (or romacs-live-image-directory
      (expand-file-name "romacs/live-images"
                        (or (getenv "XDG_STATE_HOME") (expand-file-name "~/.local/state")))))

(defun romacs--live-image-last ()
  "The session's last live image, as `romacs--live-image-state' says it
under :last: its :file, :generation, :key and :pass; nil before the first."
  (plist-get (romacs--live-image-state) :last))

(defun romacs--live-image-changed-p ()
  "Whether the session wrote anything since its last live image, but the
variables `romacs-live-image-process-local' names: always before the first."
  (let ((last (romacs--live-image-last)))
    (or (null last)
        (and (romacs--live-image-written (plist-get last :generation) romacs-live-image-process-local) t))))

(defun romacs--live-image-idle ()
  "The GUI's idle check: t once it asked for a pass of the live image, the
seconds until one may be due, or nil.  Only a session restored from a
world makes one, idle for `romacs-live-image-idle-delay' seconds, with no
pass under way, something written since the last image, and the last pass
not abandoned too lately (`romacs--live-image-backoff').  Until the delay
has passed it reads nothing else: it runs after every command."
  (let ((idle (and (numberp romacs-live-image-idle-delay) (eq isolate-boot 'world) isolate-world
                   (current-idle-time))))
    (when idle
      (let ((left (- romacs-live-image-idle-delay (float-time idle))))
        (if (> left 0)
            left
          (let ((state (romacs--live-image-state)))
            (unless (or (plist-get state :running) (input-pending-p))
              (setq left (romacs--live-image-backoff state))
              (cond ((> left 0) left)
                    ((romacs--live-image-changed-p)
                     (romacs--live-image-ask state)
                     t)))))))))

(defun romacs--live-image-plan ()
  "What a spawn now may start from: (IMAGE . DELTA), IMAGE the session's
last live image as `romacs--live-image-last' gives it, DELTA a list of
\(SYMBOL VALUE PLIST), each variable written since the image but
`romacs-live-image-process-local', which the child sets; nil when the
spawn starts from the world.  It does when there is no image, a function
was defined or redefined since, a variable's buffer-localness or special
declaration changed, one written was made void, or a value or plist
cannot be sent (`freeze').  A list, table or keymap a global holds and
that was changed in place is not seen: the child holds it as the image
did."
  (let ((image (romacs--live-image-last)))
    (when (and image (eq isolate-boot 'world) isolate-world (file-exists-p (plist-get image :file)))
      (let ((written (romacs--live-image-delta romacs-live-image-process-local))
            (delta nil))
        (when (and (eq (car written) 'written)
                   (catch 'void
                     (dolist (symbol (cdr written) t)
                       (unless (default-boundp symbol) (throw 'void nil))
                       (push (list symbol (default-value symbol) (symbol-plist symbol)) delta)))
                   (condition-case nil (progn (freeze delta) t) (error nil)))
          (cons image (nreverse delta)))))))

(defun romacs--live-image-adopted ()
  "In a worker restored from a live image: drop what the session's
process held and this one does not, once.  Its timers, which would run
here again; its processes, which are the session's children (the copy
holds them ended); its workers and owners; its file watches; and its
agent service, whose sockets are the session's."
  (setq timer-list nil timer-idle-list nil)
  (dolist (process (process-list))
    (ignore-errors (delete-process process)))
  (setq romacs--isolates nil romacs--isolate-inbox nil romacs--isolate-waiting nil
        romacs--isolate-deferred nil romacs--isolate-forks nil)
  (clrhash romacs--isolate-world-zygotes)
  (clrhash romacs--isolate-live-zygotes)
  (clrhash romacs--isolate-zygote-images)
  (setq romacs--inotify-watch-list nil)
  (dolist (variable '(romacs-agent-service--listeners romacs-agent-service--peers))
    (when (boundp variable) (set variable nil))))

(provide 'live-image)

;;; live-image.el ends here
