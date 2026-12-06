;;; romacs-org-modern.el --- org-modern in every Org buffer  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; `romacs-org-modern-mode' turns the bundled `org-modern-mode'
;; (lisp/packages/org-modern) on in each Org buffer as it opens, and styles
;; each agenda with `org-modern-agenda'.  Unlike `global-org-modern-mode',
;; which loads org-modern and with it Org, turning it on loads neither:
;; only hooks are set, and org-modern loads with the first Org buffer.
;;
;; The mode owns only what it turned on: its own hook functions, and the
;; buffers whose styling it started (`romacs-org-modern--owned').  A user's
;; own `org-modern-mode' or `org-modern-agenda', on a hook or by hand, is
;; left alone when the mode turns off.
;;
;; `romacs-defaults-mode' turns it on (`romacs-defaults-settings');
;; `(romacs-org-modern-mode -1)' in the init, or Customize, turns it off.

;;; Code:

;; The package's own autoloads come only with --loadup's bundled ones;
;; its directory is on every launch's `load-path', -Q's and batch's too.
(autoload 'org-modern-mode "org-modern" "Modern looks for Org." t)
(autoload 'org-modern-agenda "org-modern" "Finalize Org agenda highlighting.")
(declare-function org-modern--pre-redisplay "org-modern" (_))
(declare-function org-agenda-redo "org-agenda" (&optional all))
(defvar org-modern-mode)
(defvar org-agenda-finalize-hook)

(defvar-local romacs-org-modern--owned nil
  "Non-nil when `romacs-org-modern-mode' started this buffer's org-modern styling.")

(defun romacs-org-modern--maybe-enable ()
  "Turn `org-modern-mode' on in this Org buffer, as owned, unless it is on."
  (unless (bound-and-true-p org-modern-mode)
    (org-modern-mode 1)
    (setq romacs-org-modern--owned t)))

(defun romacs-org-modern--user-agenda-p ()
  "Whether the user's own `org-agenda-finalize-hook' styles the agenda."
  (and (boundp 'org-agenda-finalize-hook)
       (or (memq #'org-modern-agenda org-agenda-finalize-hook)
           (memq #'org-modern-agenda (default-value 'org-agenda-finalize-hook)))))

(defun romacs-org-modern--maybe-enable-agenda ()
  "Style this agenda with `org-modern-agenda', as owned.
Not when the user's own hook styles it.  An agenda is read-only:
`org-agenda-finalize' lets its hook write, and an agenda already open
is written likewise."
  (unless (romacs-org-modern--user-agenda-p)
    (let ((inhibit-read-only t)) (org-modern-agenda))
    (setq romacs-org-modern--owned t)))

(defun romacs-org-modern--disable-agenda ()
  "Unstyle this owned agenda: leave its redisplay hook and rebuild it.
An agenda that cannot be rebuilt (its files gone, say) only warns, so
the other agendas are still unstyled."
  (remove-hook 'pre-redisplay-functions #'org-modern--pre-redisplay t)
  (setq romacs-org-modern--owned nil)
  (with-demoted-errors "romacs-org-modern: agenda not rebuilt: %S"
    (org-agenda-redo t)))

(defun romacs-org-modern--buffers (mode)
  "The live buffers whose major mode derives from MODE."
  (seq-filter (lambda (buffer)
                (provided-mode-derived-p (buffer-local-value 'major-mode buffer) mode))
              (buffer-list)))

(defun romacs-org-modern--sync (on)
  "Style the open Org buffers and agendas when ON; else unstyle the owned ones."
  (dolist (buffer (romacs-org-modern--buffers 'org-mode))
    (with-current-buffer buffer
      (cond (on (romacs-org-modern--maybe-enable))
            (romacs-org-modern--owned
             (setq romacs-org-modern--owned nil)
             (org-modern-mode -1)))))
  (dolist (buffer (romacs-org-modern--buffers 'org-agenda-mode))
    (with-current-buffer buffer
      (cond ((and on (not romacs-org-modern--owned)) (romacs-org-modern--maybe-enable-agenda))
            ((and (not on) romacs-org-modern--owned) (romacs-org-modern--disable-agenda))))))

;;;###autoload
(define-minor-mode romacs-org-modern-mode
  "Toggle `org-modern-mode' in every Org buffer and the agenda's styling.
On, `romacs-org-modern--maybe-enable' is on `org-mode-hook' and
`romacs-org-modern--maybe-enable-agenda' on `org-agenda-finalize-hook',
both after the user's own entries, and the Org buffers and agendas already
open are styled.  Off, both leave their hooks, and the buffers this mode
styled are unstyled; a user's own org-modern styling stays.  Neither Org
nor org-modern loads until an Org buffer opens."
  :global t
  :group 'org-modern
  (if romacs-org-modern-mode
      (progn (add-hook 'org-mode-hook #'romacs-org-modern--maybe-enable 90)
             (add-hook 'org-agenda-finalize-hook #'romacs-org-modern--maybe-enable-agenda 90))
    (remove-hook 'org-mode-hook #'romacs-org-modern--maybe-enable)
    (remove-hook 'org-agenda-finalize-hook #'romacs-org-modern--maybe-enable-agenda))
  (romacs-org-modern--sync romacs-org-modern-mode))

(provide 'romacs-org-modern)
;;; romacs-org-modern.el ends here
