;;; romacs-test-socket.el --- Short directories for tests' local sockets -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; A local socket's path is capped at 107 bytes (`sun_path' minus its NUL).
;; A test's temporary directory sits under TMPDIR, which a runner or a
;; check may make too long for a socket.  Tests put their sockets under
;; the runner's private root or directly under /tmp.

;;; Code:

(defconst romacs-test-socket-room 80
  "The longest socket directory a test may use: room is left for the name.")

(defun romacs-test-socket-directory (prefix)
  "A new private directory for local sockets, named PREFIX and a random suffix.
It is under ROMACS_TEST_RUNTIME_ROOT when the runner supplied one, else
under /tmp.  Signal an error if it is still too long to hold a socket."
  (let* ((runtime (or (getenv "ROMACS_TEST_RUNTIME_ROOT") "/tmp"))
         (temporary-file-directory
          (file-name-as-directory runtime))
         (directory (make-temp-file prefix t)))
    (when (> (string-bytes directory) romacs-test-socket-room)
      (delete-directory directory)
      (error "Socket directory %s is longer than %d bytes" directory romacs-test-socket-room))
    directory))

(provide 'romacs-test-socket)
;;; romacs-test-socket.el ends here
