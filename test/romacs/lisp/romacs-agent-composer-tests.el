;;; romacs-agent-composer-tests.el --- Floating glass composer for agent chats -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'romacs-mcp)

(let ((romacs-mcp-call-function romacs-mcp-call-function)
      (romacs-mcp-tools (copy-alist romacs-mcp-tools)))
  (require 'romacs-agent)
  (require 'romacs-agent-agy)
  (require 'romacs-agent-log)
  (require 'romacs-agent-log-queue)
  (require 'romacs-agent-composer))

(ert-deftest romacs-agent-composer-pure-geometry-and-header ()
  ;; Geometry uses 16px symmetric margins (32px total) and clamps to [min, max] + 1 header row.
  (should (equal (romacs-agent-composer--geometry 800 10 10 "" 1 10) '(74 . 2)))
  (should (equal (romacs-agent-composer--geometry 800 10 10 "a\nb\nc\nd" 1 10) '(74 . 5)))
  (should (equal (romacs-agent-composer--geometry 800 10 10 (make-string 300 ?x) 1 10) '(74 . 6)))
  (should (equal (romacs-agent-composer--geometry 800 10 10 (mapconcat #'number-to-string (number-sequence 1 20) "\n") 1 10)
                 '(74 . 11)))
  ;; Draft pill is nil when blank, descriptive with Romacs mark when non-blank.
  (should-not (romacs-agent-composer--draft-pill ""))
  (should-not (romacs-agent-composer--draft-pill "   \n  "))
  (let ((pill (romacs-agent-composer--draft-pill "hello world")))
    (should (string-match-p "draft (11 chars)" pill))
    (should (string-match-p (regexp-quote (romacs-agent-composer--mark-glyph 'romacs-agent-composer-mark)) pill)))
  ;; Romacs emblem keeps fixed width and advances crescent arc across orbit steps.
  (let ((e0 (romacs-agent-composer--emblem 0.0 0.0 nil 0))
        (e1 (romacs-agent-composer--emblem 1.0 1.0 t 1)))
    (should (= (string-width e0) (string-width e1)))
    (should-not (equal (substring-no-properties e0) (substring-no-properties e1))))
  ;; Header shows Romacs emblem, clean HUD mode/status, ESC hide, and state-reactive rim.
  (let ((s-plan (romacs-agent--make :id "c1" :harness 'agy :state 'idle :options '(:mode "plan")))
        (s-ask (romacs-agent--make :id "c2" :harness 'agy :state 'idle :options '(:mode "default")))
        (s-run (romacs-agent--make :id "c3" :harness 'agy :state 'running :options '(:mode "default"))))
    (should (eq (romacs-agent-composer--rim-face s-plan nil nil) 'romacs-agent-mode-plan))
    (should (eq (romacs-agent-composer--rim-face s-ask nil nil) 'romacs-layer-glow))
    (should (eq (romacs-agent-composer--rim-face s-run t nil) 'romacs-working-running))
    (should (eq (romacs-agent-composer--rim-face s-plan nil t) 'romacs-agent-glyph-mutate))
    (let ((h-plan (romacs-agent-composer--header s-plan 90 nil nil nil))
          (h-ask (romacs-agent-composer--header s-ask 90 nil nil nil))
          (h-steer (romacs-agent-composer--header s-run 90 t nil nil))
          (h-edit (romacs-agent-composer--header s-plan 90 nil t nil))
          (h-send (romacs-agent-composer--header s-plan 90 nil nil t)))
      (should (<= (string-width h-plan) 89))
      (should-not (string-match-p "✦" h-plan))
      (should (string-match-p "plan" h-plan))
      (should-not (string-match-p "compose" h-plan))
      (should (string-match-p "ESC hide" h-plan))
      (should (string-match-p "compose" h-ask))
      (should (string-match-p "steer" h-steer))
      (should-not (string-match-p "ask" h-steer))
      (should (string-match-p "editing queued" h-edit))
      (should (string-match-p "sending" h-send)))))

(ert-deftest romacs-agent-composer-inline-mode-keeps-self-insert ()
  (let ((chat (generate-new-buffer " *test-inline-chat*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () nil)))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (should-not romacs-agent-log--floating)
            ;; At the inline composer, typing resolves straight to `self-insert-command'.
            (should (eq (key-binding "a") 'self-insert-command))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-undo-restores-text-and-draft-id ()
  (let* ((session (romacs-agent--make :id "fc-undo" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-undo*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (let ((comp (romacs-agent-composer-buffer chat)))
              (with-current-buffer comp
                (should (listp buffer-undo-list))
                (undo-boundary)
                (insert "retry me")
                (undo-boundary))
              (setq romacs-agent-log--draft-id "draft-42")
              (with-current-buffer comp
                (delete-region (point-min) (point-max))
                (undo-boundary))
              (should-not romacs-agent-log--draft-id)
              (should (equal (romacs-agent-log--draft) ""))
              ;; Undoing in the composer restores both the text and the chat's draft id.
              (with-current-buffer comp
                (let ((last-command nil))
                  (undo)))
              (should (equal (romacs-agent-log--draft) "retry me"))
              (should (equal romacs-agent-log--draft-id "draft-42")))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-attach-reads-chat-owner-state ()
  (let* ((session (romacs-agent--make :id "fc-att" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-att*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore)
                  ((symbol-function 'romacs-attach-clipboard-image-type) (lambda () "image/png")))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (let ((comp (romacs-agent-composer-buffer chat))
                  (pasted nil))
              ;; Remote chat: commands-p is nil, so C-y in composer must yank text, not paste local image.
              (cl-letf (((symbol-function 'romacs-agent-log--commands-p) (lambda () nil))
                        ((symbol-function 'romacs-agent-log-attach-paste) (lambda (&rest _) (setq pasted t))))
                (with-current-buffer comp
                  (let ((kill-ring '("plain yank")))
                    (romacs-agent-log-attach-yank))
                  (should-not pasted)
                  (should (equal (buffer-string) "plain yank"))))
              ;; Sending chat: async clipboard paste callback must not insert into locked draft.
              (setq romacs-agent-log--sending "draft-9")
              (with-current-buffer comp
                (let ((marker (copy-marker (point-max))))
                  (setq romacs-agent-log-attach--paste marker)
                  (romacs-agent-log-attach--pasted comp marker "/tmp/shot.png" t)
                  (should (equal (buffer-string) "plain yank")))))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-lifecycle-history-queue-and-desktop ()
  (let* ((session (romacs-agent--make :id "fc-1" :harness 'agy :provider "agy" :state 'idle
                                      :caught-up t :options '(:mode "auto")))
         (shown nil)
         (pill-shown nil)
         (hidden 0)
         (submitted nil)
         (romacs-agent-composer--open nil)
         (chat (generate-new-buffer " *test-fc-chat*")))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-visible-p)
                   (lambda (c) (and shown (eq (buffer-local-value 'romacs-agent-log--composer c) shown))))
                  ((symbol-function 'romacs-agent-composer-open)
                   (lambda (c &optional _w ch)
                     (let ((comp (romacs-agent-composer-buffer c)))
                       (setq shown comp pill-shown nil)
                       (cl-pushnew comp romacs-agent-composer--open)
                       (when ch
                         (with-current-buffer comp
                           (goto-char (point-max))
                           (insert (if (characterp ch) (char-to-string ch) ch))))
                       comp)))
                  ((symbol-function 'romacs-agent-composer-hide)
                   (lambda (c &optional _rf)
                     (let ((comp (buffer-local-value 'romacs-agent-log--composer c)))
                       (setq shown nil
                             romacs-agent-composer--open (delq comp romacs-agent-composer--open))
                       (cl-incf hidden)
                       (romacs-agent-composer-sync-pill c))))
                  ((symbol-function 'romacs-agent-composer-sync-pill)
                   (lambda (c &optional _w)
                     (let* ((comp (buffer-local-value 'romacs-agent-log--composer c))
                            (txt (and (buffer-live-p comp)
                                      (with-current-buffer comp (buffer-string)))))
                       (setq pill-shown (and (not shown) (romacs-agent-composer--draft-pill txt))))))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore)
                  ((symbol-function 'romacs-agent-log--act)
                   (lambda (fn &rest args)
                     (when (eq fn #'romacs-agent-log-source-submit)
                       (let ((intent (car args)) (cb (cadr args)))
                         (push intent submitted)
                         (funcall cb (list :status 'accepted :draft-id (plist-get intent :draft-id))))))))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker)
                  romacs-agent-log--prompts '("older prompt"))
            (set-marker-insertion-type romacs-agent-log--end t)
            (romacs-agent-log--separator t)
            ;; No inline composer prompt glyph in floating mode.
            (should-not (string-match-p "❯ " (buffer-substring-no-properties (point-min) (point-max))))
            ;; Typing opens the floating composer and inserts there; placeholder hides.
            (let ((last-command-event ?h))
              (romacs-agent-log-type 1))
            (should (buffer-live-p romacs-agent-log--composer))
            (with-current-buffer romacs-agent-log--composer
              (should-not (overlay-get romacs-agent-composer--placeholder 'after-string))
              (insert "ello"))
            (should (equal (romacs-agent-log--draft) "hello"))
            ;; Dismissing hides the floater and surfaces the bottom floating draft pill.
            (with-current-buffer romacs-agent-log--composer
              (romacs-agent-composer-dismiss))
            (should (= hidden 1))
            (should (and pill-shown (string-match-p "draft (5 chars)" pill-shown)))
            ;; Desktop save captures the floating composer's draft.
            (should (equal (plist-get (romacs-agent-log--desktop-save nil) :draft) "hello"))
            ;; Sending from the composer submits, clears draft, hides floater & pill, restores placeholder.
            (romacs-agent-composer-open chat)
            (with-current-buffer romacs-agent-log--composer
              (romacs-agent-composer-send)
              (should (overlay-get romacs-agent-composer--placeholder 'after-string)))
            (should (= (length submitted) 1))
            (should (equal (plist-get (car submitted) :text) "hello"))
            (should (equal (romacs-agent-log--draft) ""))
            (should-not pill-shown)
            ;; M-p history recall opens the floater with the recalled prompt.
            (romacs-agent-log-history-previous)
            (should shown)
            (should (equal (romacs-agent-log--draft) "older prompt"))
            ;; Yanking on the transcript opens the floater and appends there.
            (with-current-buffer romacs-agent-log--composer (erase-buffer))
            (let ((kill-ring '("pasted text")))
              (romacs-agent-log-yank-to-composer))
            (should (equal (romacs-agent-log--draft) "pasted text"))
            ;; Killing chat cleans up its companion composer buffer.
            (let ((comp romacs-agent-log--composer))
              (kill-buffer chat)
              (should-not (buffer-live-p comp)))))
      (when (buffer-live-p chat) (kill-buffer chat)))))

(ert-deftest romacs-agent-composer-read-only-focus-and-follow-lifecycle ()
  ;; Pure focus-return policy: async hides never steal focus unless composer was selected.
  (should-not (romacs-agent-composer--should-return-focus-p nil 'other-frame 'comp-frame))
  (should (romacs-agent-composer--should-return-focus-p nil 'comp-frame 'comp-frame))
  (should (romacs-agent-composer--should-return-focus-p t 'other-frame 'comp-frame))
  ;; Floating chat buffer is read-only so stray C-j / S-RET never insert into chat.
  (let* ((session (romacs-agent--make :id "fc-ro" :harness 'agy :provider "agy" :state 'idle :caught-up t))
         (chat (generate-new-buffer " *test-fc-ro*"))
         (romacs-agent-composer--open nil)
         (romacs-agent-composer--pills nil)
         (romacs-agent-composer--drafts nil))
    (unwind-protect
        (cl-letf (((symbol-function 'romacs-agent-composer-active-p) (lambda () t))
                  ((symbol-function 'romacs-agent-composer-fit) #'ignore))
          (with-current-buffer chat
            (romacs-agent-log-mode)
            (setq romacs-agent-log--session session
                  romacs-agent-log--end (point-min-marker)
                  romacs-agent-log--input (point-min-marker))
            (should buffer-read-only)
            (should-error (newline) :type 'buffer-read-only)
            ;; Buffer line counter counts exact visual lines and caps cleanly at max-lines.
            (let ((comp (romacs-agent-composer-buffer chat)))
              (with-current-buffer comp
                (insert "line 1\nline 2"))
              (should (= (romacs-agent-composer--buffer-lines comp 80 10) 2))
              (with-current-buffer comp
                (dotimes (_ 30) (insert "\nline")))
              (should (= (romacs-agent-composer--buffer-lines comp 40 10) 10))
              ;; Follow re-syncs saved drafts when chat returns to a window and cleans hooks when gone.
              (let ((synced 0))
                (push chat romacs-agent-composer--drafts)
                (romacs-agent-composer--hooks t)
                (should (memq #'romacs-agent-composer--follow window-configuration-change-hook))
                (cl-letf (((symbol-function 'get-buffer-window) (lambda (b &optional _) (and (eq b chat) 'fake-win)))
                          ((symbol-function 'romacs-agent-composer-sync-pill)
                           (lambda (c &optional _w) (when (eq c chat) (cl-incf synced)))))
                  (romacs-agent-composer--follow)
                  (should (= synced 1)))
                (kill-buffer chat)
                (should-not (memq chat romacs-agent-composer--drafts))
                (should-not (memq #'romacs-agent-composer--follow window-configuration-change-hook))))))
      (when (buffer-live-p chat) (kill-buffer chat))
      (romacs-agent-composer--hooks nil))))

(provide 'romacs-agent-composer-tests)
;;; romacs-agent-composer-tests.el ends here
