;;; romacs-mcp-endpoint.el --- What a local endpoint's file is -*- lexical-binding: t; -*-

;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:
;; The editor, its agents' supervisors and their relays meet at endpoints in
;; a private directory, each named by a file there.  It is a Unix socket; on
;; Windows, where a socket's whole path must fit 107 bytes, it is a small
;; file, its name ending in .pipe, through which a named pipe is found
;; (`make-network-process''s `:family pipe', crates/romacs-record/src/pipe.rs).
;; Everything else is one for both: who owns it, whether its process left it
;; behind, when it may be removed.

;;; Code:

(defconst romacs-mcp-endpoint-suffix (if (featurep 'make-network-process '(:family pipe)) ".pipe" ".sock")
  "How the name of an endpoint's file ends on this system.")

(defun romacs-mcp-endpoint-family (file)
  "The `make-network-process' family of the endpoint whose file is FILE:
`pipe' when this system has pipes and its name ends in .pipe, else
`local', a socket, whatever its name."
  (if (and (string-suffix-p ".pipe" file) (featurep 'make-network-process '(:family pipe))) 'pipe 'local))

(defun romacs-mcp-endpoint-node-p (attributes file)
  "Whether ATTRIBUTES, FILE's own, are of what an endpoint's file is: a
socket, or where a pipe is found through one, a plain file that holds a
pipe's name or nothing yet (crates/romacs-record/src/pipe.rs's
`is_endpoint').  Any other file is somebody's, and is left alone."
  (if (not (eq (romacs-mcp-endpoint-family file) 'pipe))
      (eq (aref (file-attribute-modes attributes) 0) ?s)
    (and (eq (aref (file-attribute-modes attributes) 0) ?-) (<= (file-attribute-size attributes) 64)
         (with-temp-buffer
           (set-buffer-multibyte nil)
           (and (ignore-errors (insert-file-contents-literally file nil 0 65) t)
                (let ((case-fold-search nil)) (string-match-p "\\`\\(?:romacs-agent-[0-9a-f]\\{32\\}\n\\)?\\'" (buffer-string))))))))

(defun romacs-mcp-endpoint-answer (file)
  "What connecting to the endpoint whose file is FILE says.
t: it answers.  nil: nothing does (no such file, its process gone, a name
no endpoint can have).  A pipe says two things more: `busy', its process
is there and has no room now, and `denied', it is another user's, or its
process has other rights than this one."
  (condition-case err
      (progn (delete-process (make-network-process :name "romacs-agent-probe" :noquery t
                                                   :family (romacs-mcp-endpoint-family file) :service file))
             t)
    (error (when (eq (romacs-mcp-endpoint-family file) 'pipe)
             (cond ((eq (car err) 'permission-denied) 'denied)
                   ;; As `romacs-mcp--stale-socket-id', the reason alone is read.
                   ((and (stringp (nth 2 err)) (string-match-p "temporarily unavailable" (nth 2 err))) 'busy))))))

(provide 'romacs-mcp-endpoint)
;;; romacs-mcp-endpoint.el ends here
