;;; live-image.el --- the session's live image  -*- lexical-binding: t -*-

;;; Commentary:

;; Not in GNU (lane live-image).  A live image is this session's state,
;; copied at idle and written as an image (crates/romacs-vm/src/world/save.rs):
;; a worker adopts it in place of the world the session booted from, so
;; what the session loaded and set up, its children have too.
;;
;; The policy is here: a pass is asked for once the session has been idle
;; for `romacs-live-image-idle-delay' seconds and loaded a feature its
;; last image lacks (`romacs--live-image-idle').  The GUI's wait starts it at the
;; next quiet moment and steps it; input, process output or a timer due
;; abandons it, and the session asks again.  A worker starts from the image
;; unless what it requires names a feature the image lacks
;; (`romacs--live-image-for'); one that adopts it drops what the session's
;; process held (`romacs--live-image-adopted').
;;
;; A worker of the image has no compiled tree-sitter query: the copy keeps
;; a query's source and drops what it compiled to, so a tree-sitter mode's
;; first use there compiles its queries again.

;;; Code:

(defvar romacs-live-image-idle-delay 5
  "Seconds of idleness after which the session copies itself into a live
image, when it loaded a feature since its last one; nil never does.  A copy
reads the whole heap, in steps short enough that a key is read at once,
and writes it to `romacs-live-image-directory' from another thread.")

(defvar romacs-live-image-directory nil
  "Where the session's live image is written, one at a time; nil for
\"romacs/live-images\" in the user's state directory (XDG_STATE_HOME, else
~/.local/state).")

(defvar romacs--live-image-asked-features nil
  "The features when the last pass was asked for: the next image's.")

(defvar romacs--live-image-features nil
  "The last live image's generation and its features, (GENERATION . FEATURES).")

(defun romacs--live-image-directory ()
  "Where live images go: `romacs-live-image-directory', or its default."
  (or romacs-live-image-directory
      (expand-file-name "romacs/live-images"
                        (or (getenv "XDG_STATE_HOME") (expand-file-name "~/.local/state")))))

(defun romacs--live-image-last ()
  "The session's last live image, as `romacs--live-image-state' says it
under :last: its :file, :at, :generation, :key and :pass; nil before the
first.  Its features are noted in `romacs--live-image-features': those of
the pass asked for last, as no pass is asked for while one runs."
  (let ((last (plist-get (romacs--live-image-state) :last)))
    (when (and last (not (eql (car romacs--live-image-features) (plist-get last :generation))))
      (setq romacs--live-image-features (cons (plist-get last :generation) romacs--live-image-asked-features)))
    last))

(defun romacs--live-image-due-p ()
  "Whether a pass may be asked for: none asked for or under way, no input
waiting, and `features' not what the last image holds (the first is always
due).  A child is warm by what its image loaded: what was set since, it
gets as arguments."
  (let ((state (romacs--live-image-state)))
    (and (not (plist-get state :asked)) (not (plist-get state :running)) (not (input-pending-p))
         (let ((held (and (romacs--live-image-last) romacs--live-image-features)))
           (not (and held (eq (car features) (car (cdr held))) (= (length features) (length (cdr held)))))))))

(defun romacs--live-image-idle ()
  "The GUI's idle check: t once it asked for a pass of the live image, the
seconds until one may be due, or nil.  Only a session restored from a
world makes one, idle for `romacs-live-image-idle-delay' seconds, when
`romacs--live-image-due-p' says so.  Until the delay has passed it reads
nothing else: it runs after every command."
  (let ((idle (and (numberp romacs-live-image-idle-delay) (eq isolate-boot 'world) isolate-world
                   (current-idle-time))))
    (when idle
      (let ((left (- romacs-live-image-idle-delay (float-time idle))))
        (cond ((> left 0) left)
              ((romacs--live-image-due-p)
               (setq romacs--live-image-asked-features (copy-sequence features))
               (romacs--live-image-start (romacs--live-image-directory) (cdr isolate-world))
               t))))))

(defun romacs--live-image-for (require)
  "The session's last live image, as `romacs--live-image-last' gives it,
when a worker for REQUIRE's features may start from it: the session booted
from a world, the image's file is there, and the image holds every feature
REQUIRE names.  Nil otherwise: the worker starts from the world."
  (let ((image (and (eq isolate-boot 'world) isolate-world (romacs--live-image-last))))
    (and image (file-exists-p (plist-get image :file))
         (let ((held (cdr romacs--live-image-features)))
           (catch 'lacks
             (dolist (feature require image)
               (unless (memq feature held) (throw 'lacks nil))))))))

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
