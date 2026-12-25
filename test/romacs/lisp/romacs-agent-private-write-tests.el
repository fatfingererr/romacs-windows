;;; romacs-agent-private-write-tests.el --- A state file's update survives another turn's -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; The agents' state files are read, changed and written back
;; (`romacs-mcp-write-private').  A turn parks where the machine waits for
;; file work (`make-temp-file' does: crates/romacs-vm/src/prims/temp_file.rs,
;; `make_temp'), and another turn may run there.  When such a wait lies
;; between the read and the write, what that turn wrote is replaced.  These
;; tests run the other turn's whole write at that point, as the machine may,
;; and read the file back as the next editor would.  A batch editor parks no
;; turn, so the other turn is run from the waiting call itself.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-store)
(require 'romacs-mcp)

(defmacro romacs-agent-private-write-tests--with (&rest body)
  "Run BODY with a fresh state root and runtime root."
  (declare (indent 0))
  `(let* ((root (file-name-as-directory (make-temp-file "romacs-private-write-" t)))
          (run (file-name-as-directory (make-temp-file "romacs-private-write-run-" t)))
          (romacs-agent--sessions (make-hash-table :test #'equal))
          (romacs-agent-store--db nil))
     (cl-letf (((symbol-function 'romacs-agent--state-root) (lambda () root))
               ((symbol-function 'romacs-agent--runtime-root) (lambda () run)))
       (unwind-protect (progn ,@body)
         ;; The store's owner lock is held for the editor's life: let it go first.
         (ignore-errors (romacs-agent-store--release-owner))
         (delete-directory root t)
         (delete-directory run t)))))

(defun romacs-agent-private-write-tests--meanwhile (other &optional waits)
  "Arrange for OTHER, a function, to run once, inside the next call to one of
WAITS (default: `make-temp-file', the wait R5's writer makes between a
caller's read and its write; a park before the read loses nothing): another
turn's whole write where the machine may run one.  Return a function that
removes the arrangement and says whether OTHER ran."
  (let ((ran nil) (names nil))
    (dolist (fn (or waits '(make-temp-file)))
      (let ((name (intern (format "romacs-agent-private-write-tests--%s" fn))))
        (push (cons fn name) names)
        (advice-add fn :before (lambda (&rest _) (unless ran (setq ran t) (funcall other))) `((name . ,name)))))
    (lambda () (pcase-dolist (`(,fn . ,name) names) (advice-remove fn name)) ran)))

(ert-deftest romacs-agent-private-write-keeps-a-queued-message-another-turn-wrote ()
  ;; Its user's message is kept in the queue's file while a turn writes it:
  ;; the queue read again (as the next editor does) still holds both.
  (romacs-agent-private-write-tests--with
    (let* ((id "aaaaaaaa-0000-4000-8000-0000000c3021")
           (dir (expand-file-name id (romacs-agent--state-root))))
      (make-directory dir t)
      (romacs-agent-store-queued-put id (romacs-agent-item "first" :kind 'next :user t :id "q-first" :position 1))
      (let ((done (romacs-agent-private-write-tests--meanwhile
                   (lambda () (romacs-agent-store-queued-put
                               id (romacs-agent-item "theirs" :kind 'next :user t :id "q-theirs" :position 3))))))
        (unwind-protect
            (romacs-agent-store-queued-put id (romacs-agent-item "mine" :kind 'next :user t :id "q-mine" :position 2))
          (unless (funcall done)
            ;; Nothing in the write waited: the other turn writes after it.
            (romacs-agent-store-queued-put id (romacs-agent-item "theirs" :kind 'next :user t :id "q-theirs" :position 3)))))
      (let ((kept (mapcar #'romacs-agent-item-text (romacs-agent-store-queued id))))
        (message "queue kept: %S" kept)
        (should (equal kept '("first" "mine" "theirs")))))))

(ert-deftest romacs-agent-private-write-keeps-a-harness-session-another-turn-wrote ()
  ;; The manifest's record of the harness's own session (what a resume takes
  ;; up) is kept while another turn writes another field of it.
  (romacs-agent-private-write-tests--with
    (let* ((id "aaaaaaaa-0000-4000-8000-0000000c3022")
           (dir (expand-file-name id (romacs-agent--state-root)))
           (session (romacs-agent--make :id id :harness 'claude :dir dir :title "t")))
      (make-directory dir t)
      (romacs-agent--write-json (expand-file-name "manifest.json" dir) (romacs-mcp--object "id" id "title" "t"))
      (let ((done (romacs-agent-private-write-tests--meanwhile
                   (lambda () (romacs-agent--manifest-put session "harnessSession" "native-1")))))
        (unwind-protect (romacs-agent--manifest-put session "title" "renamed")
          (unless (funcall done) (romacs-agent--manifest-put session "harnessSession" "native-1"))))
      (let ((manifest (romacs-agent--read-json (expand-file-name "manifest.json" dir))))
        (should (equal (gethash "title" manifest) "renamed"))
        (should (equal (gethash "harnessSession" manifest) "native-1"))))))

;; Upstream's check (b5f85d3, `romacs-mcp-write-private-calls-nothing-that-waits'):
;; callers read state and then write it here, so a wait in between loses
;; another turn's change.  These are the file calls a turn may wait in.
(ert-deftest romacs-agent-private-write-calls-nothing-that-waits ()
  (let* ((directory (make-temp-file "mcp-write-" t)) (file (expand-file-name "state" directory))
         (waits (lambda (&rest _) (error "Another turn could run here"))))
    (unwind-protect
        (progn
          (with-temp-file file (insert "old"))
          (cl-letf (((symbol-function 'make-temp-file) waits)
                    ((symbol-function 'file-attributes) waits)
                    ((symbol-function 'directory-files) waits))
            (romacs-mcp-write-private file (lambda () (insert "new"))))
          (should (equal (with-temp-buffer (insert-file-contents file) (buffer-string)) "new"))
          (should (equal (directory-files directory nil directory-files-no-dot-files-regexp) '("state"))))
      (delete-directory directory t))))

(provide 'romacs-agent-private-write-tests)
;;; romacs-agent-private-write-tests.el ends here
