;;; romacs-menus-tools-tests.el --- Tests for built-in tool menus  -*- lexical-binding: t -*-

;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Code:

(require 'cl-lib)
(require 'ert)
(require 'romacs-mode-menu)

(defvar use-vc-backend)

(defun romacs-menus-tools-tests--check-menu (map expected exit-key)
  "Check MAP has EXPECTED groups and entries with EXIT-KEY."
  (let* ((rows (keymap-popup--resolve-descriptions
                (keymap-popup--collect-descriptions map) map))
         (groups (apply #'append rows))
         (columns (apply #'append (keymap-popup--rows-to-columns rows))))
    (should (= (length columns) (length expected)))
    (should (equal (or (keymap-popup--meta map 'exit-key)
                       keymap-popup-default-exit-key)
                   exit-key))
    (should (equal (mapcar (lambda (group)
                            (cons (plist-get group :name)
                                  (length (plist-get group :entries))))
                          groups)
                   expected))
    (dolist (group groups)
      (dolist (entry (plist-get group :entries))
        (let ((command (plist-get entry :command))
              (key (plist-get entry :key)))
          (should (commandp command))
          (should (eq (keymap-lookup map key) command))
          (when (eq major-mode 'eshell-mode)
            (should (eq (key-binding (kbd key)) command))))))))

(defun romacs-menus-tools-tests--check-mode (mode symbol real-map groups)
  "Enter MODE and check SYMBOL opens REAL-MAP with the expected GROUPS."
  (let ((buffer (if (eq mode 'dired-mode)
                    (dired-noselect default-directory)
                  (generate-new-buffer " *tool menu test*"))))
    (unwind-protect
        (with-current-buffer buffer
          (unless (eq mode 'dired-mode)
            (let ((use-vc-backend 'Git))
              (cl-letf (((symbol-function 'vc-dir-refresh) #'ignore))
                (funcall mode))))
          (let* ((target (romacs-mode-menu--registered-major))
                 (map (romacs-mode-menu--target-keymap target))
                 (exit-key "C-g"))
            (should (eq major-mode mode))
            (should (equal target (cons 'romacs-menus-tools symbol)))
            (should (keymapp map))
            (should (eq (if (eq mode 'dired-mode) (keymap-parent map) map)
                        (symbol-value real-map)))
            (cl-letf (((symbol-function 'keymap-popup)
                       (lambda (opened) (should (eq opened map)))))
              (should (romacs-mode-menu)))
            (romacs-menus-tools-tests--check-menu map groups exit-key)))
      (kill-buffer buffer))))

(ert-deftest romacs-menus-tools-resolve-and-render-curated-groups ()
  (mapc
   (lambda (spec)
     (ert-info ((format "Mode: %S" (car spec)))
       (apply #'romacs-menus-tools-tests--check-mode spec)))
   '((dired-mode romacs-menus-dired-map dired-mode-map
      (("Navigate & Open" . 4) ("Mark & Flag" . 4) ("File Operations" . 4)
       ("View & Sort" . 3) ("Subdirs & WDired" . 3) ("Shell & Diff" . 3)))
     (ibuffer-mode romacs-menus-ibuffer-map ibuffer-mode-map
      (("Mark & Filter" . 4) ("Buffer Actions" . 3) ("Sort & Group" . 3)
       ("Navigate" . 4)))
     (diff-mode romacs-menus-diff-map diff-mode-map
      (("Hunks & Files" . 4) ("Apply & Revert" . 4) ("Edit & Refine" . 3)
       ("View" . 3)))
     (compilation-mode romacs-menus-compilation-map compilation-mode-map
      (("Errors & Jump" . 4) ("Recompile & Stop" . 2) ("Filter & View" . 4)))
     (grep-mode romacs-menus-grep-map grep-mode-map
      (("Matches & Jump" . 4) ("Search & Rerun" . 2) ("View" . 4)))
     (occur-mode romacs-menus-occur-map occur-mode-map
      (("Matches & Jump" . 4) ("Edit & Rerun" . 2)))
     (help-mode romacs-menus-help-mode-map help-mode-map
      (("Navigate & History" . 4) ("Source & Links" . 4) ("View" . 3)))
     (Info-mode romacs-menus-info-map Info-mode-map
      (("Navigate & Nodes" . 4) ("History & TOC" . 4) ("Search & Index" . 3)))
     (eshell-mode romacs-menus-eshell-map romacs-menus-eshell-map
      (("History" . 4) ("Prompts & Process" . 4) ("Output & Clear" . 3)))
     (comint-mode romacs-menus-comint-map comint-mode-map
      (("History" . 4) ("Process Signals" . 4) ("Output & Prompts" . 4)))
     (log-edit-mode romacs-menus-log-edit-map log-edit-mode-map
      (("Commit & Abort" . 2) ("Files & Diff" . 2) ("History & Help" . 4)))
     (vc-dir-mode romacs-menus-vc-dir-map vc-dir-mode-map
      (("Mark & State" . 4) ("Diff & Log" . 4) ("Commit & Sync" . 3)
       ("View" . 4))))))

(ert-deftest romacs-menus-tools-shell-inherits-comint-menu ()
  (require 'shell)
  (with-temp-buffer
    (shell-mode)
    (let* ((target (romacs-mode-menu--registered-major))
           (map (romacs-mode-menu--target-keymap target)))
      (should (equal target '(romacs-menus-tools . romacs-menus-comint-map)))
      (should (eq map (symbol-value 'comint-mode-map)))
      (should (equal (keymap-popup--meta map 'exit-key) "C-g")))))

(ert-deftest romacs-menus-tools-dired-opens-wdired ()
  (let ((buffer (dired-noselect default-directory)))
    (unwind-protect
        (with-current-buffer buffer
          (let* ((target (romacs-mode-menu--registered-major))
                 (map (romacs-mode-menu--target-keymap target))
                 (action (keymap-lookup map "C-x C-q")))
            (should (eq action (key-binding (kbd "C-x C-q"))))
            (call-interactively action)
            (should (eq major-mode 'wdired-mode))))
      (kill-buffer buffer))))

(provide 'romacs-menus-tools-tests)
;;; romacs-menus-tools-tests.el ends here
