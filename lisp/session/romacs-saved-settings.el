;;; romacs-saved-settings.el --- A settings file, read at startup  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; Nothing in Romacs writes settings to a file: the live image keeps a
;; session's settings, and the init its owner writes reproduces them.
;; A `custom-file' the user keeps is still read: a session's
;; `custom-file' is `romacs-saved-settings-default-file' unless the user
;; names another, and `romacs-saved-settings-start' loads it after
;; Romacs's defaults and before the init, so the init has the last word.
;; ledger/divergences VM2-CUSTOM-LOAD and VM2-NO-CUSTOMIZE.
;;
;; This file only defines.  The loadup chain holds it, and user_init.rs
;; calls `romacs-saved-settings-start' in a session that loads an init.

;;; Code:

(defun romacs-saved-settings-default-file ()
  "The settings file a session reads unless `custom-file' names another."
  (expand-file-name "custom.el" user-emacs-directory))

(defun romacs-saved-settings--init-p (file)
  "Whether FILE is the user's init, by name with links followed or by identity."
  (let ((file (expand-file-name file)) (init (expand-file-name user-init-file)))
    (or (equal (file-truename file) (file-truename init))
        (file-equal-p file init))))

(defun romacs-saved-settings-start ()
  "Give this session its `custom-file', and load it if it exists.
A file that fails to load is reported and does not stop the init; one
that is the init, through a link, is the init's to run."
  (unless custom-file (setq custom-file (romacs-saved-settings-default-file)))
  (unless (romacs-saved-settings--init-p custom-file)
    (condition-case err
        (load custom-file t t t)
      (error (display-warning 'initialization
                              (format-message "Error loading `%s': %s" custom-file
                                              (error-message-string err))
                              :error)))))

(provide 'romacs-saved-settings)
;;; romacs-saved-settings.el ends here
