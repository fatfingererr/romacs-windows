;;; romacs-org-modern.el --- org-modern in every Org buffer  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; `romacs-org-modern-mode' turns the bundled `org-modern-mode'
;; (lisp/packages/org-modern) on in each Org buffer as it opens, and styles
;; the agenda with `org-modern-agenda'.  Unlike `global-org-modern-mode',
;; which loads org-modern and with it Org, turning it on loads neither:
;; only hooks are set, and org-modern loads with the first Org buffer.
;; `romacs-defaults-mode' turns it on (`romacs-defaults-settings');
;; `(romacs-org-modern-mode -1)' in the init, or Customize, turns it off.

;;; Code:

;; The package's own autoloads come only with --loadup's bundled ones;
;; its directory is on every launch's `load-path', -Q's and batch's too.
(autoload 'org-modern-mode "org-modern" "Modern looks for Org." t)
(autoload 'org-modern-agenda "org-modern" "Finalize Org agenda highlighting.")
(defvar org-modern-mode)

(defun romacs-org-modern--org-buffers ()
  "The live buffers whose major mode derives from `org-mode'."
  (seq-filter (lambda (buffer)
                (provided-mode-derived-p (buffer-local-value 'major-mode buffer) 'org-mode))
              (buffer-list)))

(defun romacs-org-modern--sync (on)
  "Turn `org-modern-mode' on in every Org buffer when ON, else off where it is on."
  (dolist (buffer (romacs-org-modern--org-buffers))
    (with-current-buffer buffer
      (cond (on (unless (bound-and-true-p org-modern-mode) (org-modern-mode 1)))
            ((bound-and-true-p org-modern-mode) (org-modern-mode -1))))))

;;;###autoload
(define-minor-mode romacs-org-modern-mode
  "Toggle `org-modern-mode' in every Org buffer and the agenda's styling.
On, `org-modern-mode' is on `org-mode-hook' and `org-modern-agenda' on
`org-agenda-finalize-hook', and the Org buffers already open turn it on.
Off, both hooks are left and those buffers turn it off.  Neither Org nor
org-modern loads until an Org buffer opens."
  :global t
  :group 'org-modern
  (if romacs-org-modern-mode
      (progn (add-hook 'org-mode-hook #'org-modern-mode)
             (add-hook 'org-agenda-finalize-hook #'org-modern-agenda))
    (remove-hook 'org-mode-hook #'org-modern-mode)
    (remove-hook 'org-agenda-finalize-hook #'org-modern-agenda))
  (romacs-org-modern--sync romacs-org-modern-mode))

(provide 'romacs-org-modern)
;;; romacs-org-modern.el ends here
