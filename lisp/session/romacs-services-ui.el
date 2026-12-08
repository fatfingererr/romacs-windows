;;; romacs-services-ui.el --- Status list view for external Romacs services  -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Native `M-x romacs-services' dashboard built on `romacs-list-mode'.
;; Displays registered `CONTRACT.md' external services, their connection
;; phase, version/epoch, queued/pending counts, and socket or error detail,
;; with live updates from `romacs-service-change-hook'.

;;; Code:

(require 'romacs-service)
(require 'romacs-list)
(require 'romacs-key-hint)

(defconst romacs-services-buffer-name "*Romacs Services*"
  "Name of the buffer displaying registered external Romacs services.")

(defface romacs-services-name
  '((t :inherit bold))
  "Face for service names in `romacs-services-mode'."
  :group 'romacs-service)

(defface romacs-services-ready
  '((t :inherit success))
  "Face for ready services in `romacs-services-mode'."
  :group 'romacs-service)

(defface romacs-services-connecting
  '((t :inherit warning))
  "Face for starting, connecting, handshaking, or reconnecting services."
  :group 'romacs-service)

(defface romacs-services-stopped
  '((t :inherit shadow))
  "Face for stopped services in `romacs-services-mode'."
  :group 'romacs-service)

(defface romacs-services-failed
  '((t :inherit error))
  "Face for failed services in `romacs-services-mode'."
  :group 'romacs-service)

(defface romacs-services-detail
  '((t :inherit shadow))
  "Face for secondary detail columns in `romacs-services-mode'."
  :group 'romacs-service)

;;; Row rendering

(defun romacs-services--phase-face (phase)
  "Return the named face corresponding to service PHASE."
  (pcase phase
    ('ready 'romacs-services-ready)
    ((or 'starting 'connecting 'handshaking 'configuring 'reconnecting) 'romacs-services-connecting)
    ('failed 'romacs-services-failed)
    (_ 'romacs-services-stopped)))

(defun romacs-services--make-row (svc)
  "Build a `romacs-list' row plist from registered service SVC."
  (let ((st (romacs-service-status svc)))
    (list :id (plist-get st :name) :kind 'service :status st)))

(defun romacs-services--cell-name (row)
  "Format the service name column for ROW."
  (propertize (symbol-name (plist-get (plist-get row :status) :name))
              'face 'romacs-services-name))

(defun romacs-services--cell-phase (row)
  "Format the connection phase badge for ROW."
  (let ((phase (plist-get (plist-get row :status) :phase)))
    (propertize (symbol-name phase) 'face (romacs-services--phase-face phase))))

(defun romacs-services--cell-version (row)
  "Format version and epoch summary for ROW."
  (let* ((st (plist-get row :status))
         (ver (plist-get st :version))
         (epoch (plist-get st :epoch))
         (text (cond ((and ver epoch) (format "%s (%s)" ver epoch))
                     (ver ver)
                     (epoch epoch)
                     (t "-"))))
    (propertize text 'face 'romacs-services-detail)))

(defun romacs-services--cell-counts (row)
  "Format pending/queued request counts for ROW."
  (let* ((st (plist-get row :status))
         (pending (plist-get st :pending-count))
         (queued (plist-get st :queued-count)))
    (propertize (format "%d/%d" pending queued) 'face 'romacs-services-detail)))

(put 'romacs-services--cell-counts 'romacs-list-live t)

(defun romacs-services--cell-detail (row)
  "Format error message, description, or socket path for ROW."
  (let* ((st (plist-get row :status))
         (err (plist-get st :last-error))
         (msg (and err (plist-get err :message))))
    (if msg
        (propertize msg 'face 'romacs-services-failed)
      (propertize (or (plist-get st :description) (plist-get st :socket) "")
                  'face 'romacs-services-detail))))

(defun romacs-services--format-line (row width)
  "Render service ROW into a single line of WIDTH columns."
  (romacs-list-cells
   (list (cons #'romacs-services--cell-name 16)
         (cons #'romacs-services--cell-phase 12)
         (cons #'romacs-services--cell-version 14)
         (cons #'romacs-services--cell-counts 6)
         (cons #'romacs-services--cell-detail 'fill))
   row width "  "))

(defun romacs-services--live-p (rows)
  "Return non-nil if any row in ROWS is connecting or has active requests."
  (cl-some (lambda (row)
             (let ((st (plist-get row :status)))
               (or (memq (plist-get st :phase)
                         '(starting connecting handshaking configuring reconnecting))
                   (> (or (plist-get st :pending-count) 0) 0)
                   (> (or (plist-get st :queued-count) 0) 0))))
           rows))

(defun romacs-services--fresh-row (row)
  "Recompute live status ROW for `romacs-list-fresh-function'."
  (if-let* ((svc (romacs-service-get (plist-get row :id))))
      (romacs-services--make-row svc)
    row))

(defun romacs-services--empty ()
  "Return empty-state message when no external services are registered."
  (propertize "No external Romacs services registered." 'face 'romacs-services-detail))

(defun romacs-services--hints (width)
  "Build command-based key hint line fitted to WIDTH columns."
  (romacs-key-hints
   '(romacs-services-connect
     romacs-services-close
     romacs-services-restart
     revert-buffer
     quit-window)
   'romacs-services-detail
   width))

(defun romacs-services--redraw (&optional _refresh)
  "Redraw the `*Romacs Services*' buffer from the live service registry."
  (let ((rows (mapcar #'romacs-services--make-row (romacs-service-list))))
    (romacs-list-render (current-buffer) rows)))

(defun romacs-services--redraw-if-open (&rest _)
  "Redraw `*Romacs Services*' when it exists and uses `romacs-services-mode'."
  (when-let* ((buf (get-buffer romacs-services-buffer-name)))
    (when (buffer-live-p buf)
      (with-current-buffer buf
        (when (derived-mode-p 'romacs-services-mode)
          (romacs-services--redraw))))))

;;; Commands and mode

(defun romacs-services--current-name ()
  "Return the service name symbol at point, or signal a `user-error'."
  (let ((row (romacs-list-row)))
    (or (and row (plist-get row :id))
        (user-error "No service on this line"))))

(defun romacs-services-connect ()
  "Connect the external service on the current line."
  (interactive nil romacs-services-mode)
  (let ((name (romacs-services--current-name)))
    (romacs-service-connect name)
    (romacs-services--redraw)))

(defun romacs-services-close ()
  "Close the external service connection on the current line."
  (interactive nil romacs-services-mode)
  (let ((name (romacs-services--current-name)))
    (romacs-service-close name nil)
    (romacs-services--redraw)))

(defun romacs-services-restart ()
  "Restart the external service on the current line."
  (interactive nil romacs-services-mode)
  (let ((name (romacs-services--current-name)))
    (romacs-service-restart name)
    (romacs-services--redraw)))

(defvar-keymap romacs-services-mode-map
  :doc "Keymap for `romacs-services-mode'."
  :parent romacs-list-mode-map
  "c" #'romacs-services-connect
  "x" #'romacs-services-close
  "R" #'romacs-services-restart)

(define-derived-mode romacs-services-mode romacs-list-mode "Services"
  "Major mode for inspecting and controlling external Romacs services.
\\{romacs-services-mode-map}"
  :interactive nil
  (setq-local romacs-list-redraw-function #'romacs-services--redraw
              romacs-list-line-function #'romacs-services--format-line
              romacs-list-empty-function #'romacs-services--empty
              romacs-list-hint-function #'romacs-services--hints
              romacs-list-live-function #'romacs-services--live-p
              romacs-list-fresh-function #'romacs-services--fresh-row
              romacs-list-banner t))

;;;###autoload
(defun romacs-services ()
  "Display registered external Romacs services and their live status."
  (interactive)
  (let ((buf (get-buffer-create romacs-services-buffer-name)))
    (with-current-buffer buf
      (unless (derived-mode-p 'romacs-services-mode)
        (romacs-services-mode))
      (romacs-services--redraw))
    (pop-to-buffer buf)))

(add-hook 'romacs-service-change-hook #'romacs-services--redraw-if-open)
(add-hook 'romacs-service-registry-hook #'romacs-services--redraw-if-open)
(add-hook 'romacs-service-activity-hook #'romacs-services--redraw-if-open)

(provide 'romacs-services-ui)
;;; romacs-services-ui.el ends here
