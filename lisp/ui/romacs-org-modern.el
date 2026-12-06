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
;; left alone when the mode turns off, and a buffer whose `org-modern-mode'
;; the user turns off is no longer the mode's.
;;
;; `org-modern-agenda' overwrites the faces Org gave an agenda's TODO
;; keywords, tags and priorities.  Styling an agenda therefore records what
;; it overwrote, on the text itself, and turning the mode off puts that
;; back in place.  The agenda is not rebuilt, so its remote undo
;; (`org-agenda-undo') survives.
;;
;; `romacs-defaults-mode' turns it on (`romacs-defaults-settings');
;; `(romacs-org-modern-mode -1)' in the init, or Customize, turns it off.

;;; Code:

;; The package's own autoloads come only with --loadup's bundled ones;
;; its directory is on every launch's `load-path', -Q's and batch's too.
(autoload 'org-modern-mode "org-modern" "Modern looks for Org." t)
(autoload 'org-modern-agenda "org-modern" "Finalize Org agenda highlighting.")
(declare-function org-modern--pre-redisplay "org-modern" (_))
(defvar org-modern-mode)
(defvar org-modern-mode-hook)
(defvar org-agenda-finalize-hook)

(defvar-local romacs-org-modern--owned nil
  "Non-nil when `romacs-org-modern-mode' started this buffer's org-modern styling.")

;;;; Org buffers

(defun romacs-org-modern--maybe-enable ()
  "Turn `org-modern-mode' on in this Org buffer, as owned, unless it is on."
  (unless (bound-and-true-p org-modern-mode)
    (org-modern-mode 1)
    (setq romacs-org-modern--owned t)))

(defun romacs-org-modern--disown ()
  "Give up this buffer once `org-modern-mode' is off in it.
Turned on again, by hand, it is the user's."
  (unless org-modern-mode
    (setq romacs-org-modern--owned nil)))

;;;; Agendas

(defvar-local romacs-org-modern--agenda-state nil
  "The buffer state `org-modern-agenda' changed in this owned agenda.
A list of (VARIABLE LOCALP VALUE), as it was before the first styling.")

(defconst romacs-org-modern--agenda-variables
  '(face-remapping-alist buffer-invisibility-spec)
  "The buffer variables `org-modern-agenda' sets.")

(defun romacs-org-modern--styled-properties (plist)
  "The `face' and `display' entries of PLIST, those it has, as a plist."
  (mapcan (lambda (property)
            (when-let* ((entry (plist-member plist property)))
              (list property (cadr entry))))
          '(face display)))

(defun romacs-org-modern--record-text (before)
  "Record, on the text, the `face' and `display' that styling overwrote.
BEFORE is the accessible text as it was, with its properties.  Each run
of changed text gets `romacs-org-modern--before', a plist of the `face'
and `display' it had (only those it had: Org sets an explicit nil face);
text styled again keeps its first record, unchanged by restyling."
  (let ((start (point-min))
        (end (point-max))
        (pos (point-min)))
    (while (< pos end)
      (let* ((i (- pos start))
             (next (min (next-single-property-change pos 'face nil end)
                        (next-single-property-change pos 'display nil end)
                        (+ start (next-single-property-change i 'face before (- end start)))
                        (+ start (next-single-property-change i 'display before (- end start)))))
             (had (romacs-org-modern--styled-properties (text-properties-at i before))))
        (unless (equal had (romacs-org-modern--styled-properties (text-properties-at pos)))
          (put-text-property pos next 'romacs-org-modern--before had))
        (setq pos next)))))

(defun romacs-org-modern--style-agenda ()
  "Style this agenda with `org-modern-agenda', as owned.
Record what it overwrites: the priority overlays' faces on each overlay,
the text's on the text, the buffer variables in
`romacs-org-modern--agenda-state'.  Nothing
reaches the agenda's undo list."
  (unless romacs-org-modern--owned
    (setq romacs-org-modern--agenda-state
          (mapcar (lambda (variable)
                    (list variable (local-variable-p variable) (symbol-value variable)))
                  romacs-org-modern--agenda-variables)))
  (dolist (overlay (overlays-in (point-min) (point-max)))
    (when (and (eq (overlay-get overlay 'org-type) 'org-priority)
               (not (overlay-get overlay 'romacs-org-modern--face)))
      (overlay-put overlay 'romacs-org-modern--face (list (overlay-get overlay 'face)))))
  (let ((before (buffer-substring (point-min) (point-max))))
    (with-silent-modifications
      (org-modern-agenda)
      (romacs-org-modern--record-text before)))
  (setq romacs-org-modern--owned t))

(defun romacs-org-modern--restore-text (start end &optional object)
  "Put back the recorded `face' and `display' from START to END of OBJECT.
OBJECT is a string, or nil for the current buffer.  The records go too."
  (let ((pos start))
    (while (setq pos (text-property-not-all pos end 'romacs-org-modern--before nil object))
      (let ((next (next-single-property-change pos 'romacs-org-modern--before object end))
            (record (get-text-property pos 'romacs-org-modern--before object)))
        (remove-list-of-text-properties pos next '(face display) object)
        (add-text-properties pos next record object)
        (setq pos next))))
  (remove-list-of-text-properties start end '(romacs-org-modern--before) object))

(defun romacs-org-modern--unstyle-agenda ()
  "Give this owned agenda back as Org built it, in place, from the records.
The text its undo history would reinsert is given back too, so
`org-agenda-undo' brings back plain lines."
  (dolist (entry (and (listp buffer-undo-list) buffer-undo-list))
    (when (and (consp entry) (stringp (car entry)))
      (romacs-org-modern--restore-text 0 (length (car entry)) (car entry))))
  (save-restriction
    (widen)
    (with-silent-modifications
      (romacs-org-modern--restore-text (point-min) (point-max)))
    (dolist (overlay (overlays-in (point-min) (point-max)))
      (when-let* ((face (overlay-get overlay 'romacs-org-modern--face)))
        (overlay-put overlay 'face (car face))
        (overlay-put overlay 'romacs-org-modern--face nil))))
  (remove-hook 'pre-redisplay-functions #'org-modern--pre-redisplay t)
  (pcase-dolist (`(,variable ,localp ,value) romacs-org-modern--agenda-state)
    (if localp (set (make-local-variable variable) value) (kill-local-variable variable)))
  (setq romacs-org-modern--agenda-state nil
        romacs-org-modern--owned nil))

(defun romacs-org-modern--maybe-enable-agenda ()
  "Style this agenda, as owned, unless someone else's org-modern styling is on.
An owned agenda is styled again: `org-agenda-finalize' runs this for a
line Org rebuilt as well as for the whole agenda."
  (when (or romacs-org-modern--owned
            (not (memq #'org-modern--pre-redisplay pre-redisplay-functions)))
    (romacs-org-modern--style-agenda)))

;;;; The mode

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
            ((and (not on) romacs-org-modern--owned) (romacs-org-modern--unstyle-agenda))))))

;;;###autoload
(define-minor-mode romacs-org-modern-mode
  "Toggle `org-modern-mode' in every Org buffer and the agenda's styling.
On, `romacs-org-modern--maybe-enable' is on `org-mode-hook' and
`romacs-org-modern--maybe-enable-agenda' on `org-agenda-finalize-hook',
both after the user's own entries, and the Org buffers and agendas already
open are styled.  Off, both leave their hooks, and the buffers this mode
styled are unstyled in place; a user's own org-modern styling stays.
Neither Org nor org-modern loads until an Org buffer opens."
  :global t
  :group 'org-modern
  (if romacs-org-modern-mode
      (progn (add-hook 'org-mode-hook #'romacs-org-modern--maybe-enable 90)
             (add-hook 'org-modern-mode-hook #'romacs-org-modern--disown)
             (add-hook 'org-agenda-finalize-hook #'romacs-org-modern--maybe-enable-agenda 90))
    (remove-hook 'org-mode-hook #'romacs-org-modern--maybe-enable)
    (remove-hook 'org-modern-mode-hook #'romacs-org-modern--disown)
    (remove-hook 'org-agenda-finalize-hook #'romacs-org-modern--maybe-enable-agenda))
  (romacs-org-modern--sync romacs-org-modern-mode))

(provide 'romacs-org-modern)
;;; romacs-org-modern.el ends here
