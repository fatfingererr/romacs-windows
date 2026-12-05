;;; gnosis-test-dashboard-home.el --- Dashboard home and weak notes -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;;; Commentary:

;; The home sections, their keys and the weak notes view.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'gnosis-test-helpers)
(require 'gnosis-dashboard)
(require 'gnosis-weak)

(defun gnosis-test-dashboard-home--weak-node ()
  "Index node \"valves\" with one thema that failed three times."
  (gnosis--insert-into 'nodes '(["valves" "notes.org" "Valves" "1" nil nil nil]))
  (let ((id (gnosis-test--add-basic-thema "Which valve fails?" "mitral"))
        (clock 1700000000000000))
    (pcase-dolist (`(,outcome . ,ago) '((failure . 40) (failure . 30) (failure . 20)
                                        (success . 19)))
      (setq clock (+ clock 1000000))
      (gnosis-scheduler-accept-review (gnosis-scheduler-event-id) id outcome clock
                                      (gnosis--date-to-int (gnosis-date (- ago)))))
    (gnosis--insert-into 'thema-links `([,id "valves"]))
    id))

(defun gnosis-test-dashboard-home--sections ()
  "Insert the dashboard's sections into the current buffer."
  (funcall gnosis-dashboard-module-header)
  (cl-letf (((symbol-function 'gnosis-inbox-count) (lambda () 2)))
    (gnosis-dashboard--insert-modules (cdr gnosis-dashboard-modules))))

(defun gnosis-test-dashboard-home--rule-line-p ()
  "Whether the current line is a separator rule."
  (eq 'gnosis-face-separator (get-text-property (line-beginning-position) 'face)))

(ert-deftest gnosis-test-dashboard-home-sections-own-lines ()
  "Dashboard has one rule under the title and blank lines between groups."
  (gnosis-test-with-db
    (gnosis-test-dashboard-home--weak-node)
    (with-temp-buffer
      (gnosis-test-dashboard-home--sections)
      (dolist (label '("Studied today: 0 attempts" "Due themata:"
                       "Reviews per active day:" "Review streak: 0 days"
                       "Inbox drafts: 2 · Weak notes: 1"
                       "r review   s study   p practice"))
        (goto-char (point-min))
        (should (search-forward label nil t))
        (should-not (gnosis-test-dashboard-home--rule-line-p)))
      (should-not (string-search "Inbox drafts: 2 i" (buffer-string)))
      (should-not (string-search "Weak notes: 1 W" (buffer-string)))
      (goto-char (point-min))
      (let ((rules 0))
        (while (not (eobp))
          (when (gnosis-test-dashboard-home--rule-line-p)
            (cl-incf rules)
            (should (string-empty-p (string-trim (buffer-substring
                                                  (1+ (line-beginning-position))
                                                  (line-end-position)))))
            (forward-line -1)
            (should-not (string-empty-p (string-trim (thing-at-point 'line t))))
            (forward-line 1))
          (forward-line 1))
        (should (= rules 1))))))

(ert-deftest gnosis-test-dashboard-home-semantic-faces ()
  "Counts use non-error accents for inbox/due, reserving error for overdue/severe."
  (should-not (memq (face-attribute 'gnosis-dashboard-due :inherit) '(error warning)))
  (gnosis-test-with-db
    (with-temp-buffer
      (gnosis-test-dashboard-home--sections)
      (dolist (case '(("Inbox drafts: " . gnosis-dashboard-value)
                      ("Weak notes: " . gnosis-dashboard-dim)
                      ("Due themata: " . gnosis-dashboard-dim)))
        (goto-char (point-min))
        (search-forward (car case))
        (should (eq (cdr case) (get-text-property (point) 'face))))
      ;; Key-hint action labels render in normal foreground (no shadow/dim face).
      (goto-char (point-min))
      (search-forward "r review")
      (should (eq 'gnosis-dashboard-key (get-text-property (match-beginning 0) 'face)))
      (should-not (get-text-property (+ (match-beginning 0) 2) 'face)))))

(ert-deftest gnosis-test-dashboard-home-keys-and-menu ()
  "The home binds inbox, weak notes and the menu; it opens no menu by itself."
  (should (eq 'gnosis-inbox (keymap-lookup gnosis-dashboard-mode-map "i")))
  (should (eq 'gnosis-dashboard-output-weak (keymap-lookup gnosis-dashboard-mode-map "W")))
  (should (eq 'gnosis-dashboard-menu (keymap-lookup gnosis-dashboard-mode-map "?")))
  (gnosis-test-with-db
    (let ((gnosis-dashboard-buffer-name " *gnosis-home-menu*")
          (gnosis-dashboard-timer-delay 60)
          popups)
      (unwind-protect
          (save-window-excursion
            (cl-letf (((symbol-function 'keymap-popup) (lambda (map) (push map popups))))
              (call-interactively #'gnosis-dashboard)
              (should-not popups)
              (let ((gnosis-dashboard-show-menu t))
                (call-interactively #'gnosis-dashboard))
              (should (equal (list gnosis-dashboard-mode-map) popups))
              (with-current-buffer gnosis-dashboard-buffer-name
                (call-interactively #'gnosis-dashboard-menu))
              (should (= 2 (length popups)))))
        (when-let* ((buffer (get-buffer gnosis-dashboard-buffer-name)))
          (with-current-buffer buffer (gnosis-dashboard--cancel-load))
          (kill-buffer buffer))))))

(ert-deftest gnosis-test-dashboard-home-hints-read-live-keys ()
  "The key hints follow the dashboard's map, submenus included."
  (with-temp-buffer
    (funcall gnosis-dashboard-module-keys)
    (dolist (hint '("r review" "t themata" "n nodes" "i inbox" "W weak" "? menu"))
      (should (string-search hint (buffer-string)))))
  (let ((gnosis-dashboard-mode-map (copy-keymap gnosis-dashboard-mode-map)))
    (keymap-unset gnosis-dashboard-mode-map "W" t)
    (keymap-set gnosis-dashboard-mode-map "j" #'gnosis-dashboard-output-weak)
    (with-temp-buffer
      (funcall gnosis-dashboard-module-keys)
      (should (string-search "j weak" (buffer-string)))
      (should-not (string-search "W weak" (buffer-string))))))

(ert-deftest gnosis-test-dashboard-home-weak-view ()
  "The weak view lists weak notes, refreshes in place and returns home."
  (gnosis-test-with-db
    (gnosis-test-dashboard-home--weak-node)
    (gnosis--insert-into 'nodes '(["calm" "calm.org" "Calm" "1" nil nil nil]))
    (let ((gnosis-dashboard-buffer-name " *gnosis-home-weak*")
          (gnosis-dashboard--history nil))
      (unwind-protect
          (save-window-excursion
            (gnosis-dashboard-output-weak)
            (should (eq major-mode 'gnosis-dashboard-weak-mode))
            (should (equal '("valves") gnosis-dashboard-weak-current-ids))
            (goto-char (point-min))
            (let ((entry (tabulated-list-get-entry)))
              (should (equal "Valves" (aref entry 0)))
              (should (equal "1" (aref entry 1)))
              (should (equal "Which valve fails?" (aref entry 4))))
            (revert-buffer nil t)
            (should (equal '("valves") gnosis-dashboard-weak-current-ids))
            (should (eq 'gnosis-dashboard-weak-practice (key-binding "p")))
            (cl-letf (((symbol-function 'keymap-popup) #'ignore))
              (call-interactively (key-binding "q")))
            (should (eq major-mode 'gnosis-dashboard-mode)))
        (when-let* ((buffer (get-buffer gnosis-dashboard-buffer-name)))
          (with-current-buffer buffer (gnosis-dashboard--cancel-load))
          (kill-buffer buffer))))))

(ert-deftest gnosis-test-dashboard-home-weak-view-launches-batches ()
  "Practise and review start the weak themata of the note at point."
  (gnosis-test-with-db
    (let ((id (gnosis-test-dashboard-home--weak-node))
          (gnosis-dashboard-buffer-name " *gnosis-home-weak-batch*")
          (gnosis-dashboard--history nil)
          launched)
      (gnosis-update 'scheduler-state `(= due-day ,(gnosis--date-to-int (gnosis-date 1)))
                     `(= thema-id ,id))
      (unwind-protect
          (save-window-excursion
            (gnosis-dashboard-output-weak)
            (goto-char (point-min))
            (cl-letf (((symbol-function 'gnosis-review-loop)
                       (lambda (ids mode &rest _) (push (list ids mode) launched)))
                      ((symbol-function 'y-or-n-p) (lambda (_) t)))
              (call-interactively (key-binding "p"))
              (should (equal (list (list id) 'practice) (car launched)))
              ;; Not due until tomorrow: review has nothing to start.
              (call-interactively (key-binding "r"))
              (should (= 1 (length launched)))
              (gnosis-update 'scheduler-state `(= due-day ,(gnosis--today-int))
                             `(= thema-id ,id))
              (call-interactively (key-binding "r"))
              (should (equal (list (list id) 'due) (car launched)))))
        (when-let* ((buffer (get-buffer gnosis-dashboard-buffer-name)))
          (kill-buffer buffer))))))

(ert-deftest gnosis-test-dashboard-home-filter-keeps-order ()
  "Keeping IDS found in a query keeps their order and drops the rest."
  (should (equal '(5 3 1) (gnosis-dashboard--keep '(5 4 3 2 1) '(1 3 5 7))))
  (should-not (gnosis-dashboard--keep '(1 2) nil)))

(provide 'gnosis-test-dashboard-home)
;;; gnosis-test-dashboard-home.el ends here
