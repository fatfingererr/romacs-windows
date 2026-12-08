;;; romacs-remote-term.el --- GPU Alacritty terminals on remote hosts -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; Launches native GPU-rendered `romacs-term' buffers directly inside a remote
;; host's directory, reusing the shared SSH ControlMaster socket (1 RTT PTY
;; attach) or `docker'/`podman' exec, with live OSC 7 remote directory tracking.

;;; Code:

(require 'romacs-term)
(require 'romacs-term-compat)
(require 'romacs-remote)

(declare-function romacs-term-run-command "romacs-term-compat" (name program &rest args))
(declare-function romacs-select-buffer "romacs-buffer-switch" (buffer &optional norecord))

(defun romacs-remote--ssh-control-path ()
  "Return the shared ControlPath used by `romacs-remote' SSH transports."
  (let ((dir (expand-file-name "romacs" (or (getenv "XDG_RUNTIME_DIR") "/tmp"))))
    (make-directory dir t)
    (format "ControlPath=%s/ssh-%%C" dir)))

(defun romacs-remote--term-command (shell directory)
  "Build (PROGRAM . ARGS) launching remote interactive SHELL in DIRECTORY."
  (let* ((parts (romacs-remote-parse directory))
         (method (nth 0 parts))
         (user (nth 1 parts))
         (host (nth 2 parts))
         (port (nth 3 parts))
         (local (let ((l (nth 4 parts))) (if (string-empty-p l) "~" l)))
         (sh-cmd (format "cd %s 2>/dev/null; exec %s -l"
                         (shell-quote-argument local)
                         (if (and (stringp shell) (not (string-empty-p shell)))
                             (shell-quote-argument shell)
                           "${SHELL:-/bin/sh}"))))
    (pcase method
      ((or "docker" "podman")
       (list method "exec" "-it" host "sh" "-c" sh-cmd))
      (_
       (let ((dest (if user (format "%s@%s" user host) host))
             (args (list "-t" "-o" "ControlMaster=auto" "-o" "ControlPersist=600"
                         "-o" (romacs-remote--ssh-control-path))))
         (when port (setq args (append args (list "-p" (number-to-string port)))))
         (cons "ssh" (append args (list dest sh-cmd))))))))

;;;###autoload
(defun romacs-remote-open-term (&optional shell directory arg)
  "Open a native GPU `romacs-term' session on the remote host of DIRECTORY.
Reuses an existing running terminal for that host unless ARG is non-nil."
  (interactive (list nil default-directory current-prefix-arg))
  (let* ((dir (expand-file-name (or directory default-directory)))
         (parts (romacs-remote-parse dir))
         (host (or (nth 2 parts) "remote"))
         (base (format "*romacs-term* [%s]" host))
         (name (cond ((numberp arg) (format "%s<%d>" base arg))
                     (arg (generate-new-buffer-name base))
                     (t base))))
    (let ((existing (get-buffer name)))
      (if (and existing (with-current-buffer existing (romacs-term-running-p)))
          (progn (romacs-select-buffer existing) existing)
        (when existing (kill-buffer existing))
        (let* ((cmd (romacs-remote--term-command shell dir))
               (default-directory (expand-file-name "~"))
               (buf (apply #'romacs-term-run-command name (car cmd) (cdr cmd))))
          (with-current-buffer buf
            (setq default-directory (file-name-as-directory dir)))
          buf)))))

(setq romacs-term-remote-handler #'romacs-remote-open-term)

(provide 'romacs-remote-term)
;;; romacs-remote-term.el ends here
