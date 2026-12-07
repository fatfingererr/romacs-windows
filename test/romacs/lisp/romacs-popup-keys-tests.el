;;; romacs-popup-keys-tests.el --- Menus that take keys -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-popup)

(defvar romacs-popup-keys-tests--ran nil)

(defun romacs-popup-keys-tests--down ()
  (interactive)
  (forward-line 1)
  (push (list (current-buffer) (selected-window) (point)) romacs-popup-keys-tests--ran))

(defvar-keymap romacs-popup-keys-tests-map
  :suppress t
  "n" #'romacs-popup-keys-tests--down)

(defun romacs-popup-keys-tests--unrecorded (keys)
  "KEYS as `romacs-popup--menu-key' requeues them: each event unrecorded."
  (mapcar (lambda (ev) (cons 'no-record ev)) (listify-key-sequence keys)))

(defmacro romacs-popup-keys-tests--with (&rest body)
  "BODY with `menu', a buffer of lines shown in `window' (a menu's stand-in),
taking keys, and `home', the window the user was in."
  (declare (indent 0))
  `(let ((menu (generate-new-buffer " *menu*"))
         (home (selected-window))
         (romacs-popup-keys-tests--ran nil)
         (romacs-popup--keys-buffer nil)
         (romacs-popup--keys-exit nil)
         (overriding-terminal-local-map overriding-terminal-local-map)
         (hidden nil))
     (with-current-buffer menu
       (insert "one\ntwo\nthree\n")
       (goto-char (point-min))
       (use-local-map romacs-popup-keys-tests-map))
     (let ((window (split-window home)))
       (set-window-buffer window menu)
       (unwind-protect
           (cl-letf (((symbol-function 'romacs-popup-hide) (lambda (buffer) (push buffer hidden))))
             (romacs-popup-take-keys menu)
             ,@body)
         (when romacs-popup--keys-exit (funcall romacs-popup--keys-exit))
         (delete-window window)
         (kill-buffer menu)))))

(ert-deftest romacs-popup-keys-run-in-the-menu ()
  (romacs-popup-keys-tests--with
    (should (memq romacs-popup--keys-map (cdr overriding-terminal-local-map)))
    (romacs-popup--menu-key (kbd "n"))
    ;; The menu's own command, in its buffer and window: point moves there.
    (should (equal (car romacs-popup-keys-tests--ran) (list menu window 5)))
    (should (= (window-point window) 5))
    (should (eq (selected-window) home))
    (should (eq romacs-popup--keys-buffer menu))))

(ert-deftest romacs-popup-keys-another-key-hides-and-runs ()
  (romacs-popup-keys-tests--with
    (let ((unread-command-events nil))
      (romacs-popup--menu-key (kbd "C-x"))
      ;; A keyboard macro recorded it as typed: replayed, it is not again.
      (should (equal unread-command-events (romacs-popup-keys-tests--unrecorded (kbd "C-x"))))
      (should (equal hidden (list menu)))
      (should-not romacs-popup--keys-buffer)
      (should-not (memq romacs-popup--keys-map (cdr overriding-terminal-local-map))))))

(ert-deftest romacs-popup-keys-a-remapped-key-is-the-menu-s ()
  ;; The menu's map remaps `self-insert-command': a letter stays in it.
  (romacs-popup-keys-tests--with
    (let ((unread-command-events nil))
      (should (eq (romacs-popup--menu-command (kbd "z") romacs-popup-keys-tests-map) 'undefined))
      (should (null unread-command-events)))))

(ert-deftest romacs-popup-keys-a-remap-whatever-the-user-s-buffer-binds ()
  ;; Typed from a buffer whose own map binds the letter (a chat's
  ;; transcript): the menu remaps the global command, so it stays the menu's.
  (with-temp-buffer
    (use-local-map (let ((map (make-sparse-keymap))) (define-key map "z" #'forward-char) map))
    (should (eq (romacs-popup--menu-command (kbd "z") romacs-popup-keys-tests-map) 'undefined))))

(ert-deftest romacs-popup-keys-a-function-key-reads-as-its-key ()
  ;; The menu reads raw events: M-<return> is bound as M-RET, <tab> as TAB.
  (let ((map (make-sparse-keymap)))
    (define-key map (kbd "M-RET") #'ignore)
    (define-key map (kbd "TAB") #'forward-char)
    (should (eq (romacs-popup--menu-command [M-return] map) #'ignore))
    (should (eq (romacs-popup--menu-command [tab] map) #'forward-char))
    (should-not (romacs-popup--menu-command [f5] map))))

(ert-deftest romacs-popup-keys-a-shown-buffer-goes-where-the-user-was ()
  ;; A command of the menu shows another buffer: in the user's window, the
  ;; menu hidden; its own buffer stays in the menu.
  (romacs-popup-keys-tests--with
    (let ((other (generate-new-buffer " *other*")) (where nil))
      (unwind-protect
          (progn
            (cl-letf (((symbol-function 'romacs-popup-keys-tests--down)
                       (lambda () (interactive) (setq where (display-buffer menu)))))
              (romacs-popup--menu-key (kbd "n")))
            (should (eq where window))
            (should-not hidden)
            (cl-letf (((symbol-function 'romacs-popup-keys-tests--down)
                       (lambda () (interactive) (pop-to-buffer other) (setq where (selected-window)))))
              (romacs-popup--menu-key (kbd "n")))
            (should (eq where home))
            (should (eq (window-buffer home) other))
            (should (equal hidden (list menu)))
            (should-not romacs-popup--keys-buffer)
            ;; Its map is gone, not back once the command's bindings end.
            (should-not (memq romacs-popup--keys-map (cdr overriding-terminal-local-map))))
        (kill-buffer other)))))

(ert-deftest romacs-popup-keys-quit-window-hides ()
  (romacs-popup-keys-tests--with
    (with-current-buffer menu
      (use-local-map (let ((map (make-sparse-keymap))) (define-key map "q" #'quit-window) map)))
    (romacs-popup--menu-key (kbd "q"))
    (should (equal hidden (list menu)))
    (should (eq (window-buffer window) menu))
    (should-not romacs-popup--keys-buffer)))

(ert-deftest romacs-popup-keys-its-post-command-hook-follows-each-key ()
  (romacs-popup-keys-tests--with
    (let ((seen nil))
      (with-current-buffer menu
        (add-hook 'post-command-hook (lambda () (push (point) seen)) nil t))
      (romacs-popup--menu-key (kbd "n"))
      (romacs-popup--menu-key (kbd "n"))
      (should (equal seen '(9 5))))))

(ert-deftest romacs-popup-keys-show-no-hints ()
  ;; The menu shows its keys itself: its map is no transient map's hints.
  (let ((romacs-popup--hint-maps (make-hash-table :test 'eq)))
    (advice-add 'set-transient-map :around #'romacs-popup--set-transient-map)
    (unwind-protect
        (romacs-popup-keys-tests--with
          (should-not (gethash romacs-popup--keys-map romacs-popup--hint-maps)))
      (advice-remove 'set-transient-map #'romacs-popup--set-transient-map))))

(ert-deftest romacs-popup-keys-one-map-however-often-asked ()
  (romacs-popup-keys-tests--with
    (romacs-popup-take-keys menu)
    (should (= (cl-count romacs-popup--keys-map (cdr overriding-terminal-local-map)) 1))))

(ert-deftest romacs-popup-keys-outside-pointer-and-wheel-dismiss ()
  (romacs-popup-keys-tests--with
    (let* ((other (selected-window))
           (click (vector (list 'mouse-1 (list other 1 '(0 . 0) 0))))
           (wheel (vector (list 'wheel-down (list other 1 '(0 . 0) 0))))
           (inside (vector (list 'mouse-1 (list window 1 '(0 . 0) 0)))))
      (should (romacs-popup--outside-mouse-p click window))
      (should (romacs-popup--outside-mouse-p wheel window))
      (should-not (romacs-popup--outside-mouse-p inside window))
      (let ((unread-command-events nil))
        (romacs-popup--menu-key click)
        (should (equal hidden (list menu)))
        (should-not romacs-popup--keys-buffer)
        (should (equal unread-command-events (romacs-popup-keys-tests--unrecorded click)))))))

(ert-deftest romacs-popup-keys-dismiss-ends-keys-and-hides ()
  (romacs-popup-keys-tests--with
    (romacs-popup-dismiss menu)
    (should (equal hidden (list menu)))
    (should-not romacs-popup--keys-buffer)))

(ert-deftest romacs-popup-keys-command-dismiss-clears-transient-map ()
  (romacs-popup-keys-tests--with
    (cl-letf (((symbol-function 'romacs-popup-keys-tests--down)
               (lambda () (interactive) (romacs-popup-dismiss menu))))
      (romacs-popup--menu-key (kbd "n")))
    (should (equal hidden (list menu)))
    (should-not romacs-popup--keys-buffer)
    (should-not romacs-popup--keys-exit)
    (should-not (memq romacs-popup--keys-map (cdr overriding-terminal-local-map)))))

(ert-deftest romacs-popup-keys-command-dismiss-before-error-clears-map ()
  (romacs-popup-keys-tests--with
    (cl-letf (((symbol-function 'romacs-popup-keys-tests--down)
               (lambda () (interactive) (romacs-popup-dismiss menu) (user-error "abort"))))
      (should-error (romacs-popup--menu-key (kbd "n")) :type 'user-error))
    (should-not romacs-popup--keys-buffer)
    (should-not (memq romacs-popup--keys-map (cdr overriding-terminal-local-map)))))

(ert-deftest romacs-popup-keys-orphaned-map-is-popped-before-unread ()
  (romacs-popup-keys-tests--with
    (setq romacs-popup--keys-buffer nil romacs-popup--keys-exit nil)
    (should (memq romacs-popup--keys-map (cdr overriding-terminal-local-map)))
    (let ((unread-command-events nil))
      (romacs-popup--menu-key (kbd "x"))
      (should (equal unread-command-events (romacs-popup-keys-tests--unrecorded (kbd "x"))))
      (should-not (memq romacs-popup--keys-map (cdr overriding-terminal-local-map))))))

(ert-deftest romacs-popup-keys-a-command-s-transient-map-stays-on-top ()
  ;; A menu command activates a map of its own (C-u's, a repeat map): it
  ;; takes keys first, the menu's beneath it, and the menu's is on top again
  ;; once it ends.
  (romacs-popup-keys-tests--with
    (let* ((inner (make-sparse-keymap)) (exit nil))
      (cl-letf (((symbol-function 'romacs-popup-keys-tests--down)
                 (lambda () (interactive) (setq exit (set-transient-map inner t)))))
        (romacs-popup--menu-key (kbd "n")))
      (should (eq (cadr overriding-terminal-local-map) inner))
      (should (memq romacs-popup--keys-map (cddr overriding-terminal-local-map)))
      (should (eq romacs-popup--keys-buffer menu))
      (funcall exit)
      (should (eq (cadr overriding-terminal-local-map) romacs-popup--keys-map)))))

(ert-deftest romacs-popup-keys-a-one-shot-map-s-key-keeps-the-menu ()
  ;; C-u's map, armed for one key: that key's command keeps the menu, whose
  ;; map is on top again after it.
  (romacs-popup-keys-tests--with
    (let ((inner (make-sparse-keymap)) (pre-command-hook pre-command-hook))
      (define-key inner "2" #'ignore)
      (cl-letf (((symbol-function 'romacs-popup-keys-tests--down)
                 (lambda () (interactive) (set-transient-map inner))))
        (romacs-popup--menu-key (kbd "n")))
      (let ((this-command #'ignore)) (run-hooks 'pre-command-hook))
      (should (eq romacs-popup--keys-buffer menu))
      (should (eq (cadr overriding-terminal-local-map) romacs-popup--keys-map)))))

(ert-deftest romacs-popup-keys-restore-keeps-the-maps-below-the-menu ()
  ;; A map active before the menu stays beneath it.
  (let ((overriding-terminal-local-map nil) (outer (make-sparse-keymap)) (inner (make-sparse-keymap)))
    (internal-push-keymap outer 'overriding-terminal-local-map)
    (internal-push-keymap inner 'overriding-terminal-local-map)
    (romacs-popup--keys-restore outer)
    (should (equal (cdr overriding-terminal-local-map)
                   (list inner romacs-popup--keys-map outer 'add-keymap-witness)))
    ;; Never twice.
    (romacs-popup--keys-restore outer)
    (should (= (cl-count romacs-popup--keys-map overriding-terminal-local-map) 1))))

(ert-deftest romacs-popup-keys-a-successor-on-exit-opens-keeps-its-map ()
  (romacs-popup-keys-tests--with
    (let ((next (generate-new-buffer " *next*")))
      (unwind-protect
          (progn
            (romacs-popup--keys-done)
            (cl-letf (((symbol-function 'romacs-popup--keys-window) (lambda () window)))
              (romacs-popup-take-keys menu (lambda () (romacs-popup-take-keys next))))
            (romacs-popup-dismiss)
            (should (eq romacs-popup--keys-buffer next))
            (should (memq romacs-popup--keys-map (cdr overriding-terminal-local-map))))
        (kill-buffer next)))))

(ert-deftest romacs-popup-keys-a-minibuffer-opened-over-the-menu-ends-it ()
  ;; A timer's prompt over the idle menu: the key typed there ends the
  ;; menu, so the minibuffer reads it.  One a menu command reads, its map
  ;; set aside, keeps it.
  (romacs-popup-keys-tests--with
    (cl-letf (((symbol-function 'minibuffer-depth) (lambda () 1)))
      (internal-pop-keymap romacs-popup--keys-map 'overriding-terminal-local-map)
      (let ((this-command #'self-insert-command)) (run-hooks 'pre-command-hook))
      (should (eq romacs-popup--keys-buffer menu))
      (internal-push-keymap romacs-popup--keys-map 'overriding-terminal-local-map)
      (let ((this-command #'romacs-popup-menu-key)) (run-hooks 'pre-command-hook))
      (should-not romacs-popup--keys-buffer)
      (should (equal hidden (list menu)))
      (should-not (memq romacs-popup--keys-map (cdr overriding-terminal-local-map))))))

(ert-deftest romacs-popup-keys-help-prefix-describes-menu-bindings ()
  (romacs-popup-keys-tests--with
    (should (eq (romacs-popup--menu-command (kbd "C-h") romacs-popup-keys-tests-map) 'help-command))
    (should (eq (romacs-popup--menu-command (kbd "C-h k") romacs-popup-keys-tests-map) #'describe-key))
    (should (eq (romacs-popup--menu-command [f1 ?m] romacs-popup-keys-tests-map) #'describe-mode))
    (let ((seen-buf nil) (seen-binding nil) (help-buf (generate-new-buffer " *help-test*")))
      (unwind-protect
          (progn
            ;; C-h c keeps the menu open and reads the menu buffer's own binding.
            (cl-letf (((symbol-function 'read-event) (lambda (&rest _) ?c))
                      ((symbol-function 'describe-key-briefly)
                       (lambda () (interactive)
                         (setq seen-buf (current-buffer)
                               seen-binding (key-binding (kbd "n"))))))
              (romacs-popup--menu-key (kbd "C-h")))
            (should (eq seen-buf menu))
            (should (eq seen-binding #'romacs-popup-keys-tests--down))
            (should-not hidden)
            (should (eq romacs-popup--keys-buffer menu))
            ;; C-h k displaying a help buffer puts it in the user's window and dismisses the menu.
            (setq seen-buf nil seen-binding nil)
            (cl-letf (((symbol-function 'read-event) (lambda (&rest _) ?k))
                      ((symbol-function 'describe-key)
                       (lambda () (interactive)
                         (setq seen-buf (current-buffer)
                               seen-binding (key-binding (kbd "n")))
                         (display-buffer help-buf))))
              (romacs-popup--menu-key (kbd "C-h")))
            (should (eq seen-buf menu))
            (should (eq seen-binding #'romacs-popup-keys-tests--down))
            (should (eq (window-buffer home) help-buf))
            (should (equal hidden (list menu)))
            (should-not romacs-popup--keys-buffer))
        (kill-buffer help-buf)))))

(provide 'romacs-popup-keys-tests)
;;; romacs-popup-keys-tests.el ends here
