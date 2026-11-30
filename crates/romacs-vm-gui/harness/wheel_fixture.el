;;; wheel_fixture.el --- Pointer parity fixture -*- lexical-binding: t; -*-

(require 'mwheel)
(require 'mouse)

(defvar wheel-fixture-origin nil)
(defvar wheel-fixture-target nil)
(defvar wheel-fixture-events nil)
(defvar wheel-fixture-commands nil)

(defun wheel-fixture-buffer (name)
  (with-current-buffer (get-buffer-create name)
    (fundamental-mode)
    (erase-buffer)
    (setq-local truncate-lines nil)
    (setq-local word-wrap nil)
    (setq-local tab-width 8)
    (setq-local buffer-invisibility-spec '(wheel-hidden))
    (insert "abcdef\na\tZ\n中Z\na")
    (insert (propertize "HIDE" 'invisible 'wheel-hidden))
    (insert "Z\n" (make-string 400 ?w) "\n")
    (dotimes (i 200) (insert (format "row %03d abcdef\n" i)))
    (goto-char (point-min))
    (current-buffer)))

(defun wheel-fixture-setup (layout)
  (setq truncate-partial-width-windows nil)
  (delete-other-windows)
  (switch-to-buffer (wheel-fixture-buffer "wheel-origin"))
  (setq wheel-fixture-origin (selected-window)
        wheel-fixture-target
        (pcase layout
          ('below (split-window-below))
          ('right (split-window-right))
          (_ wheel-fixture-origin)))
  (unless (eq wheel-fixture-origin wheel-fixture-target)
    (set-window-buffer wheel-fixture-target (wheel-fixture-buffer "wheel-target")))
  (set-window-start wheel-fixture-origin 1)
  (set-window-start wheel-fixture-target 1)
  (set-window-point wheel-fixture-origin 1)
  (set-window-point wheel-fixture-target 1)
  (setq wheel-fixture-events nil
        wheel-fixture-commands nil
        mouse-wheel-follow-mouse t
        mouse-wheel-progressive-speed nil)
  (mouse-wheel-mode 1)
  (redisplay t))

(defun wheel-fixture-window-name (window)
  (cond ((eq window wheel-fixture-origin) 'origin)
        ((eq window wheel-fixture-target) 'target)))

(defun wheel-fixture-point (site)
  (with-selected-window wheel-fixture-target
    (save-excursion
      (goto-char (point-min))
      (pcase site
        ('plain (forward-char 3))
        ('past-eol (end-of-line))
        ('tab (forward-line 1) (forward-char 1))
        ('wide (forward-line 2))
        ('invisible (forward-line 3) (forward-char 5))
        ('wrapped (forward-line 4) (vertical-motion 1) (forward-char 2)))
      (point))))

(defun wheel-fixture-coordinates (site)
  (let* ((w wheel-fixture-target)
         (inner (window-inside-pixel-edges w))
         (outer (window-pixel-edges w)))
    (pcase site
      ('fringe (list (- (nth 0 inner) 3) (+ (nth 1 inner) 2)))
      ((or 'mode-line 'mode-click)
       (list (+ (nth 0 outer) 2 (if (eq site 'mode-click) (frame-char-width) 0))
             (- (nth 3 outer) (window-bottom-divider-width w) 4)))
      ('scroll-bar (list (+ (nth 2 inner) (cadr (window-fringes w)) 3)
                         (+ (nth 1 inner) 12)))
      (_ (let ((xy (posn-x-y (posn-at-point (wheel-fixture-point site) w))))
           (list (+ (nth 0 inner) (car xy) (if (eq site 'past-eol) (* 4 (frame-char-width)) 1))
                 (+ (nth 1 inner) (cdr xy) 2)))))))

(defun wheel-fixture-position (posn)
  (and posn
       (list (wheel-fixture-window-name (posn-window posn))
             (posn-area posn) (posn-point posn))))

(defun wheel-fixture-hit (site &optional coordinates)
  (pcase-let* ((w wheel-fixture-target)
               (`(,x ,y) (wheel-fixture-coordinates site))
               (outer (window-pixel-edges w))
               (inner (window-inside-pixel-edges w))
               (position
                (pcase coordinates
                  ('text (posn-at-x-y (- x (nth 0 inner)) (- y (nth 1 outer)) w))
                  ('whole (posn-at-x-y (- x (nth 0 outer)) (- y (nth 1 outer)) w t))
                  (_ (posn-at-x-y x y (selected-frame)))))
               (hit (wheel-fixture-position position)))
    (if (and hit (eq site 'wrapped))
        (append (butlast hit) (list (- (nth 2 hit) (wheel-fixture-point site))))
      hit)))

(defun wheel-fixture-event (event)
  (list (car event)
        (wheel-fixture-position (event-start event))
        (wheel-fixture-position (event-end event))
        (event-click-count event)
        (event-line-count event)))

(defun wheel-fixture-state ()
  (list (wheel-fixture-window-name (selected-window))
        (window-point wheel-fixture-target)
        (window-start wheel-fixture-target)
        (window-start wheel-fixture-origin)))

(defun wheel-fixture-note-command ()
  (when (memq this-command '(mouse-drag-region mouse-set-point mwheel-scroll))
    (push this-command wheel-fixture-commands)))

(add-hook 'post-command-hook #'wheel-fixture-note-command)

(defun wheel-fixture-result ()
  (list (wheel-fixture-state) (reverse wheel-fixture-events)
        (reverse wheel-fixture-commands)))

(defun wheel-fixture-log ()
  (interactive)
  (push (wheel-fixture-event last-command-event) wheel-fixture-events))

(defun wheel-fixture-bind-log ()
  (dolist (event '(wheel-up wheel-down C-M-S-wheel-down
                   down-mouse-1 mouse-1 double-down-mouse-1 double-mouse-1
                   triple-down-mouse-1 triple-mouse-1 C-M-S-down-mouse-1 C-M-S-mouse-1
                   S-down-mouse-1 S-mouse-1 C-down-mouse-1 C-mouse-1 M-down-mouse-1 M-mouse-1))
    (global-set-key (vector event) #'wheel-fixture-log)
    (dolist (area '(left-fringe mode-line vertical-scroll-bar))
      (global-set-key (vector area event) #'wheel-fixture-log))))

(defun wheel-fixture-note-input ()
  (when (memq this-command '(mwheel-scroll wheel-fixture-log))
    (push (list (wheel-fixture-event last-input-event)
                (wheel-fixture-event (aref (this-command-keys-vector) 0)))
          wheel-fixture-events)))

(defun wheel-fixture-mode-click ()
  (interactive)
  (let ((slot (posn-string (event-start last-command-event))))
    (push (and slot (cons (substring-no-properties (car slot)) (cdr slot)))
          wheel-fixture-events)))

(defun wheel-fixture-bind-mode-click ()
  (let ((map (make-sparse-keymap)))
    (define-key map [mode-line mouse-1] #'wheel-fixture-mode-click)
    (with-current-buffer (window-buffer wheel-fixture-target)
      (setq mode-line-format (list (propertize "click here" 'local-map map))))
    (force-mode-line-update t)
    (redisplay t)))

(defun wheel-fixture-chat-setup ()
  "Show an agent chat in the only window: what one wheel notch scrolls to."
  (require 'romacs-agent-log)
  (wheel-fixture-setup 'single)
  (with-current-buffer (get-buffer-create "wheel-chat")
    (romacs-agent-log-mode)
    (let ((inhibit-read-only t)
          (mark (lambda (s) (propertize s 'invisible 'romacs-markdown-markup))))
      (erase-buffer)
      (dotimes (i 60)
        (insert (funcall mark "**") (format "Turn %d" i) (funcall mark "**") "\n"
                "A reply paragraph long enough to wrap in the window, with "
                (funcall mark "`") "code" (funcall mark "`")
                " and more words after it so that it takes two screen lines.\n\n")))
    (goto-char (point-min)))
  (set-window-buffer wheel-fixture-origin "wheel-chat")
  (setq wheel-fixture-target wheel-fixture-origin)
  (set-window-start wheel-fixture-origin 1)
  (set-window-point wheel-fixture-origin 1)
  (redisplay t)
  (list 'origin
        (with-selected-window wheel-fixture-origin
          (save-excursion (goto-char (window-start)) (vertical-motion 1) (point)))
        '(mwheel-scroll)))

(defun wheel-fixture-chat-result ()
  (list (wheel-fixture-window-name (selected-window))
        (window-start wheel-fixture-origin)
        (reverse wheel-fixture-commands)))
