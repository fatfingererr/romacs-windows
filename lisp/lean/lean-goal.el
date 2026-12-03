;;; lean-goal.el --- The Lean goal at point, in a window that follows it  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; `lean-goal-toggle' shows the goal at point in the *Lean Goal* window:
;; the tactic state Lean's server gives ($/lean/plainGoal), or, outside a
;; tactic block, the type expected at point ($/lean/plainTermGoal).
;; While the window shows, it follows the point of the Lean buffer that
;; last moved, once the point rests (`lean-goal-delay').  An answer to a
;; request older than the newest is dropped.

;;; Code:

(require 'cl-lib)
(require 'eglot)
(require 'jsonrpc)
(require 'seq)

(defvar lean-font-lock-keywords)

(defgroup lean-goal nil
  "The Lean goal at point."
  :group 'lean)

(defcustom lean-goal-delay 0.15
  "Seconds the point rests before the goal window follows it."
  :type 'number)

(defface lean-goal-heading '((t :inherit font-lock-comment-face))
  "Face of the goal window's headings: which goal, the expected type.")

(defconst lean-goal-buffer-name "*Lean Goal*"
  "The name of the goal window's buffer.")

(defvar lean-goal--request 0
  "The number of the newest goal request: answers to older ones are dropped.")

(defvar-local lean-goal--timer nil
  "The timer that asks for this Lean buffer's goal once its point rests.")

(define-derived-mode lean-goal-mode special-mode "Lean Goal"
  "Major mode of the goal window: the goal at a Lean buffer's point, read
only, highlighted as Lean."
  (setq-local font-lock-defaults '(lean-font-lock-keywords))
  (setq-local truncate-lines nil))

(defun lean-goal--buffer ()
  "The goal window's buffer, made in `lean-goal-mode' when there is none."
  (or (get-buffer lean-goal-buffer-name)
      (with-current-buffer (get-buffer-create lean-goal-buffer-name)
        (lean-goal-mode)
        (current-buffer))))

(defun lean-goal--text (goals term)
  "The goal window's text for GOALS, the strings of a tactic state, or,
when there are none, TERM, the expected type at point, or nil."
  (cond ((and goals (= (length goals) 1)) (car goals))
        (goals (mapconcat #'identity
                          (seq-map-indexed (lambda (goal i)
                                             (concat (propertize (format "Goal %d of %d\n" (1+ i) (length goals))
                                                                 'font-lock-face 'lean-goal-heading)
                                                     goal))
                                           goals)
                          "\n\n"))
        (term (concat (propertize "Expected type\n" 'font-lock-face 'lean-goal-heading) term))
        (t (propertize "No goals" 'font-lock-face 'lean-goal-heading))))

(defun lean-goal--show (id text)
  "Show TEXT in the goal window, unless request ID is no longer the newest."
  (when (= id lean-goal--request)
    (with-current-buffer (lean-goal--buffer)
      (let ((inhibit-read-only t))
        (erase-buffer)
        (insert text)
        (goto-char (point-min))))))

(defun lean-goal--ask-term (server id)
  "Ask SERVER for the expected type at point, request ID's second step."
  (jsonrpc-async-request
   server :$/lean/plainTermGoal (eglot--TextDocumentPositionParams)
   :success-fn (lambda (term) (lean-goal--show id (lean-goal--text nil (plist-get term :goal))))
   :error-fn (lambda (error) (lean-goal--show id (format "Lean: %s" (plist-get error :message))))
   :deferred 'lean-goal))

(defun lean-goal--ask (buffer)
  "Ask for the goal at BUFFER's point, when the goal window shows: the
tactic state first, then the expected type when there is none."
  (when (and (buffer-live-p buffer) (get-buffer-window lean-goal-buffer-name 'visible))
    (with-current-buffer buffer
      (let ((server (eglot-current-server))
            (id (cl-incf lean-goal--request)))
        (if (not server)
            (lean-goal--show id (propertize "No Lean server serves this buffer" 'font-lock-face 'lean-goal-heading))
          (jsonrpc-async-request
           server :$/lean/plainGoal (eglot--TextDocumentPositionParams)
           :success-fn (lambda (goal)
                         (if-let* ((goals (append (plist-get goal :goals) nil)))
                             (lean-goal--show id (lean-goal--text goals nil))
                           (with-current-buffer buffer (lean-goal--ask-term server id))))
           :error-fn (lambda (error) (lean-goal--show id (format "Lean: %s" (plist-get error :message))))
           :deferred 'lean-goal))))))

(defun lean-goal--follow ()
  "Ask for the goal at point once it rests, when the goal window shows:
for `post-command-hook' in a Lean buffer."
  (when (get-buffer-window lean-goal-buffer-name 'visible)
    (when (timerp lean-goal--timer) (cancel-timer lean-goal--timer))
    (setq lean-goal--timer (run-with-idle-timer lean-goal-delay nil #'lean-goal--ask (current-buffer)))))

;;;###autoload
(defun lean-goal-toggle ()
  "Show the goal at point in the *Lean Goal* window, which then follows
the point; hide that window when it shows."
  (interactive nil lean-mode)
  (if-let* ((window (get-buffer-window lean-goal-buffer-name)))
      (quit-window nil window)
    (display-buffer (lean-goal--buffer) '(nil (inhibit-same-window . t)))
    (lean-goal--ask (current-buffer))))

(provide 'lean-goal)
;;; lean-goal.el ends here
