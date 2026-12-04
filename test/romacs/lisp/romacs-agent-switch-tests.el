;;; romacs-agent-switch-tests.el --- Switching between agent chats -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

;; Loading romacs-agent installs romacs-agent-tools: the endpoint's
;; registrations are left as they were.
(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent-switch)
  (require 'romacs-agent-board))

(defmacro romacs-agent-switch-tests--with (&rest body)
  "BODY with `chat' making a chat buffer (NAME SESSION) and `session'
making a session (ID STATE &rest FIELDS) in a registry of its own; the
buffers are killed after."
  (declare (indent 0))
  `(let ((romacs-agent-glyphs nil) (made nil) (romacs-agent--sessions (make-hash-table :test #'equal)))
     (cl-flet ((chat (name session)
                 (let ((buffer (generate-new-buffer name)))
                   (push buffer made)
                   (with-current-buffer buffer
                     (romacs-agent-log-mode)
                     (setq romacs-agent-log--session session
                           romacs-agent-log--session-id (and session (romacs-agent-id session))))
                   buffer))
               (session (id state &rest fields)
                 (puthash id (apply #'romacs-agent--make
                                    (append fields (list :id id :harness 'claude :provider "claude" :state state
                                                         :cwd "/p/romacs/")))
                          romacs-agent--sessions)))
       (ignore #'chat #'session)
       (unwind-protect (progn ,@body)
         (mapc #'kill-buffer made)))))

(defun romacs-agent-switch-tests--read (command &optional buffers)
  "What COMMAND, run among BUFFERS (`buffer-list') when non-nil, offers:
\(NAMES METADATA), METADATA an alist of its category and annotation
function as the completion UI reads them.  It chooses the first name
and switches nowhere."
  (let (offered)
    (cl-letf (((symbol-function 'completing-read)
               (lambda (_prompt names &rest _)
                 (let ((metadata (completion-metadata "" names nil)))
                   (setq offered (list names (mapcar (lambda (key) (cons key (completion-metadata-get metadata key)))
                                                     '(category annotation-function)))))
                 (car names)))
              ((symbol-function 'switch-to-buffer) #'ignore))
      (if buffers
          (cl-letf (((symbol-function 'buffer-list) (lambda (&rest _) buffers)))
            (funcall command))
        (funcall command)))
    offered))

(ert-deftest romacs-agent-switch-chats-in-order-current-last ()
  (romacs-agent-switch-tests--with
    (let* ((a (chat "*agent: a*" nil)) (b (chat "*agent: b*" nil))
           (other (generate-new-buffer "*not a chat*")))
      (unwind-protect
          (progn
            (with-current-buffer other
              (should (equal (car (romacs-agent-switch-tests--read #'romacs-agent-switch (list b other a)))
                             '("*agent: b*" "*agent: a*"))))
            (with-current-buffer b
              (should (equal (car (romacs-agent-switch-tests--read #'romacs-agent-switch (list b other a)))
                             '("*agent: a*" "*agent: b*")))))
        (kill-buffer other)))))

(ert-deftest romacs-agent-switch-annotation-says-state-instance-project ()
  (romacs-agent-switch-tests--with
    (let ((text (romacs-agent-switch--annotation
                 (romacs-agent-summary (romacs-agent-id (session "s1" 'running :model "claude-opus-5-5"))))))
      (should (equal (substring-no-properties text) "Working claude · opus-5-5 romacs"))
      (should (eq (get-text-property 0 'face text) 'romacs-agent-running))
      (should (eq (get-text-property (string-search "claude" text) 'face text) 'romacs-agent-model))
      (should (eq (get-text-property (string-search "romacs" text) 'face text) 'romacs-agent-dim)))
    (should (equal (substring-no-properties
                    (romacs-agent-switch--annotation (romacs-agent-summary (romacs-agent-id (session "s2" 'idle)))))
                   "Idle claude romacs"))
    (should-not (romacs-agent-switch--annotation nil))))

(ert-deftest romacs-agent-switch-reads-buffers-with-their-state ()
  ;; Category `buffer': the completion UI draws each chat's icon beside
  ;; its session's state.
  (romacs-agent-switch-tests--with
    (let* ((chats (list (chat "*agent: z*" (session "z" 'running)) (chat "*agent: a*" (session "a" 'idle))))
           (metadata (cadr (romacs-agent-switch-tests--read #'romacs-agent-switch chats)))
           (annotate (alist-get 'annotation-function metadata)))
      (should (eq (alist-get 'category metadata) 'buffer))
      (should (equal (substring-no-properties (funcall annotate "*agent: z*")) "  Working claude romacs"))
      (should (equal (substring-no-properties (funcall annotate "*agent: a*")) "  Idle claude romacs")))))

(ert-deftest romacs-agent-switch-says-what-the-chats-header-says ()
  (romacs-agent-switch-tests--with
    (let ((session (session "w" 'waiting-approval)))
      (should (string-prefix-p (nth 2 (romacs-agent-ui--state-of (romacs-agent-ui--state-key session)))
                               (substring-no-properties
                                (romacs-agent-switch--annotation (romacs-agent-summary (romacs-agent-id session)))))))))

(ert-deftest romacs-agent-switch-switches-to-the-chosen-chat ()
  (romacs-agent-switch-tests--with
    (let ((a (chat "*agent: a*" (session "a" 'idle))) (shown nil))
      (cl-letf (((symbol-function 'completing-read) (lambda (&rest _) "*agent: a*"))
                ((symbol-function 'switch-to-buffer)
                 (lambda (buffer _norecord same-window) (setq shown (list buffer same-window)))))
        (romacs-agent-switch))
      (should (equal shown (list a t))))))

(ert-deftest romacs-agent-switch-refuses-a-chat-gone-while-asked ()
  (romacs-agent-switch-tests--with
    (let ((a (chat "*agent: a*" (session "a" 'idle))) (before (length (buffer-list))))
      (cl-letf (((symbol-function 'completing-read) (lambda (&rest _) (kill-buffer a) "*agent: a*")))
        (should-error (romacs-agent-switch) :type 'user-error))
      (should-not (get-buffer "*agent: a*"))
      (should (= (length (buffer-list)) (1- before))))))

(ert-deftest romacs-agent-switch-no-chats-offers-the-board ()
  (let ((asked nil) (board nil))
    (cl-letf (((symbol-function 'buffer-list) (lambda (&rest _) nil))
              ((symbol-function 'y-or-n-p) (lambda (prompt) (setq asked prompt) t))
              ((symbol-function 'romacs-agents) (lambda () (setq board t))))
      (romacs-agent-switch))
    (should (string-match-p "No agent chats are open" asked))
    (should board)))

(ert-deftest romacs-agent-switch-offers-subagents-only-when-asked ()
  (romacs-agent-switch-tests--with
    (let* ((lead (chat "*agent: lead*" (session "lead" 'idle)))
           (worker (chat "*subagent: worker*" (session "worker" 'idle :options '(:parent "lead")))))
      (should (equal (car (romacs-agent-switch-tests--read #'romacs-agent-switch (list worker lead)))
                     '("*agent: lead*")))
      (should (equal (car (romacs-agent-switch-tests--read #'romacs-agent-switch-all (list worker lead)))
                     '("*subagent: worker*" "*agent: lead*")))
      ;; Subagents' chats alone: the switch says where they are.
      (cl-letf (((symbol-function 'buffer-list) (lambda (&rest _) (list worker))))
        (should (string-match-p "Only subagents"
                                (cadr (should-error (romacs-agent-switch) :type 'user-error))))))))

(ert-deftest romacs-agent-switch-a-subagents-chat-is-named-apart ()
  (romacs-agent-switch-tests--with
    (should (equal (romacs-agent-log--buffer-name (session "l" 'idle :title "lead")) "*agent: lead*"))
    (should (equal (romacs-agent-log--buffer-name (session "w" 'idle :title "worker" :options '(:parent "l")))
                   "*subagent: worker*"))))

(ert-deftest romacs-agent-switch-is-its-own-command-on-the-key ()
  (should (eq (symbol-function 'romacs-agent-switch) (indirect-function 'romacs-agent-switch)))
  (should-not (eq (indirect-function 'romacs-agent-switch) (indirect-function 'romacs-agents)))
  (should-not (fboundp 'romacs-agent-switch-chat))
  (should (eq (lookup-key romacs-agents-map "b") #'romacs-agent-switch))
  (should (eq (lookup-key romacs-agents-map "B") #'romacs-agent-switch-all))
  (should-not (lookup-key romacs-agents-map "s"))
  (should-not (lookup-key romacs-agents-map "S"))
  (should (eq (lookup-key romacs-agents-map "a") #'romacs-agents)))

;;; romacs-agent-switch-tests.el ends here
