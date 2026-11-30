;;; romacs-agent-host-splice-tests.el --- Host records at their Lisp readers -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent)
(require 'romacs-agent-claude)
(require 'romacs-agent-codex)

(defun romacs-agent-host-splice-tests--journal (rows)
  ;; The host built with this editor: one found on PATH may be older.
  (let ((host (expand-file-name "romacs-agent-host" invocation-directory))
        (dir (make-temp-file "rjh" t)))
    (unwind-protect
        (progn
          (unless (file-executable-p host) (ert-skip "No romacs-agent-host beside the editor"))
          (with-temp-file (expand-file-name "feed" dir)
            (dolist (row rows) (insert row "\n")))
          (with-temp-buffer
            (should (eql 0 (call-process host nil t nil "--dir" dir
                                         "--socket" (expand-file-name "k" dir)
                                         "--" "cat" (expand-file-name "feed" dir)))))
          (with-temp-buffer
            (insert-file-contents (expand-file-name "journal.jsonl" dir))
            (split-string (buffer-string) "\n" t)))
      (delete-directory dir t))))

(defun romacs-agent-host-splice-tests--skip (harness lines)
  (with-temp-buffer
    (insert (string-join lines "\n"))
    (let ((skip (if (eq harness 'claude) (romacs-agent--claude-streamed-skip)
                  (romacs-agent--codex-index-skip))))
      (goto-char (point-min))
      (and skip (funcall skip (point) (line-end-position)) t))))

(ert-deftest romacs-agent-host-splice-keeps-canonical-skips ()
  (let* ((delta "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"text\":\"hello\",\"type\":\"text_delta\"}},\"api_message_id\":\"m\"}")
         (whole "{\"type\":\"assistant\",\"message\":{\"id\":\"m\",\"content\":[{\"type\":\"text\",\"text\":\"hello\"}]}}")
         (codex "{\"params\":{\"itemId\":\"i\",\"delta\":\"hello\"},\"method\":\"item/commandExecution/outputDelta\"}")
         (start (romacs-agent-host-splice-tests--journal (list delta whole)))
         (expected (list "{\"out\":{\"api_message_id\":\"m\",\"event\":{\"delta\":{\"text\":\"hello\",\"type\":\"text_delta\"},\"index\":0,\"type\":\"content_block_delta\"},\"type\":\"stream_event\"},\"seq\":1,\"t\":1.25}"
                         "{\"out\":{\"message\":{\"content\":[{\"text\":\"hello\",\"type\":\"text\"}],\"id\":\"m\"},\"type\":\"assistant\"},\"seq\":2,\"t\":1.25}"))
         (old-codex (list "{\"out\":{\"method\":\"item/commandExecution/outputDelta\",\"params\":{\"delta\":\"hello\",\"itemId\":\"i\"}},\"seq\":1,\"t\":1.25}")))
    (should (romacs-agent-host-splice-tests--skip 'claude expected))
    (should (eq (romacs-agent-host-splice-tests--skip 'claude expected)
                (romacs-agent-host-splice-tests--skip 'claude (cl-subseq start 0 2))))
    (should-not (romacs-agent-host-splice-tests--skip 'claude (list (car start))))
    (should (romacs-agent-host-splice-tests--skip 'codex old-codex))
    (should (eq (romacs-agent-host-splice-tests--skip 'codex old-codex)
                (romacs-agent-host-splice-tests--skip 'codex
                 (romacs-agent-host-splice-tests--journal (list codex)))))
    (should-not (romacs-agent-host-splice-tests--skip 'codex
                 (romacs-agent-host-splice-tests--journal
                  '("{\"method\":\"item/agentMessage/delta\",\"params\":{\"delta\":\"hello\",\"itemId\":\"i\"}}"))))
    (dolist (case `((claude ,(replace-regexp-in-string "\"type\":\"stream_event\"" "\"ty\\u0070e\":\"stream_event\"" delta t t) ,whole)
                    (claude ,(replace-regexp-in-string "\"m\"" "\"\\u006d\"" delta t t) ,whole)
                    (codex ,(replace-regexp-in-string "/" "\\/" codex t t))))
      (let* ((lines (romacs-agent-host-splice-tests--journal (cdr case)))
             (old (if (eq (car case) 'claude) expected old-codex)))
        (should (equal (mapcar (lambda (l) (alist-get 'out (json-parse-string l :object-type 'alist)))
                               (cl-subseq lines 0 (length old)))
                       (mapcar (lambda (l) (alist-get 'out (json-parse-string l :object-type 'alist))) old)))
        (should (romacs-agent-host-splice-tests--skip (car case) old))
        (should-not (romacs-agent-host-splice-tests--skip (car case) lines))))))

(ert-deftest romacs-agent-host-splice-draws-a-cut-emoji-as-text ()
  (let* ((session (romacs-agent--make :id "cut" :harness 'claude :state 'running :title "cut"))
         (scratch (romacs-agent--scratch session))
         raised
         (romacs-agent-event-functions (list (lambda (_ event) (push event raised))))
         (records (romacs-agent-host-splice-tests--journal
                   '("{\"type\":\"stream_event\",\"api_message_id\":\"m\",\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"cut \\ud83d\"}}}"))))
    (romacs-agent--record scratch (json-parse-string (car records) :false-object :false :null-object :null))
    (should (cl-some (lambda (event) (and (eq (plist-get event :type) 'delta)
                                         (equal (plist-get event :text) "cut �"))) raised))))

(provide 'romacs-agent-host-splice-tests)
