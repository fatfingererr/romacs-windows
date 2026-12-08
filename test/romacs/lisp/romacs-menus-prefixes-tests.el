;;; romacs-menus-prefixes-tests.el --- Tests for curated prefix menus  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'romacs-mode-menu)

(defconst romacs-menus-prefixes-tests--cases
  '(("C-x" "Workspace"
     ("Files" "Find file") ("Buffers" "Switch buffer")
     ("Windows" "Split below") ("Code & Frames" "Project ›")
     ("Layout & Scope" "Window layout ›")
     ("Edit & Macros" "Start macro"))
    ("C-h" "Help"
     ("Describe" "Describe key") ("Docs & Info" "Emacs manual")
     ("Search & Apropos" "Search commands") ("View & Inspect" "Recent messages"))
    ("C-x p" "Project"
     ("Files & Find" "Find file") ("Buffers & Shells" "Switch buffer")
     ("Search & Replace" "Search project") ("Run & VC" "Compile project"))
    ("C-x v" "Version control"
     ("Status & Diff" "Show diff") ("History & Annotate" "Blame lines")
     ("Commit & Sync" "Next VC action") ("Branches & Tags" "Create tag"))
    ("C-x r" "Registers and bookmarks"
     ("Registers" "Jump to register") ("Bookmarks" "Set bookmark")
     ("Rectangles" "Kill rectangle") ("Numbers" "Store number"))
    ("C-x W" "Window layout"
     ("Layout & Switch" "Split root below") ("Resize & Balance" "Fit to buffer")
     ("Dedicated & Tear-off" "Toggle dedication"))
    ("C-x t" "Tabs"
     ("Switch & Open" "Next tab") ("Manage" "Close tab")
     ("Detach & Groups" "Group tab"))
    ("C-x 4" "Other window"
     ("Files & Buffers" "Find file") ("Navigate & Lookup" "Find definition"))
    ("C-x 5" "Frames"
     ("Frames" "New frame") ("Files & Buffers" "Find file"))
    ("C-x n" "Narrowing" ("Narrow" "Narrow to region") ("Widen" "Widen buffer"))
    ("C-x x" "Buffer actions"
     ("Buffer state" "Revert buffer") ("Rename & Clone" "Clone buffer"))
    ("M-s" "Search"
     ("Search" "Search for word") ("Highlight" "Highlight regexp")
     ("Occur & Isearch" "List matching lines"))
    ("M-g" "Go to"
     ("Navigate" "Go to line") ("Errors & Symbols" "Next error")))
  "Expected titles, group names and representative labels for each prefix.")

(ert-deftest romacs-menus-prefixes-render-every-registered-menu ()
  (with-temp-buffer
    (pcase-dolist (`(,prefix ,title . ,expected) romacs-menus-prefixes-tests--cases)
      (ert-info ((format "Prefix %s" prefix))
        (let* ((result (romacs-mode-menu--prefix-pages prefix 24 120))
               (first-page (string-join (cadr result) "\n"))
               (target (gethash (cons (key-parse prefix) nil)
                                romacs-mode-menu--prefixes))
               (map (car (romacs-mode-menu--prefix-keymap prefix)))
               (raw (and map (keymap-popup--collect-descriptions map)))
               (groups (apply #'append
                              (keymap-popup--resolve-descriptions raw map))))
          (should (equal (car result) title))
          (should (eq (car-safe target) 'romacs-menus-prefixes))
          (should (keymapp (romacs-mode-menu--target-keymap target)))
          (should (equal (mapcar (lambda (group) (plist-get group :name)) groups)
                         (mapcar #'car expected)))
          (dolist (labels expected)
            (dolist (label labels)
              (should (string-search label first-page))))
          (dolist (group (apply #'append raw))
            (should (plist-get group :entries))
            (dolist (entry (plist-get group :entries))
              (ert-info ((format "%S" entry))
                (let* ((resolved (keymap-popup--resolve-key entry map))
                       (key (plist-get resolved :key))
                       (command (plist-get entry :command)))
                  (should key)
                  (if command
                      (progn
                        (should (commandp command))
                        (should (eq (keymap-lookup map key) command)))
                    (should (keymapp (keymap-lookup map key)))
                    (let ((label (concat (plist-get entry :description) " ›")))
                      (should (string-search label first-page)))))))))))))

(ert-deftest romacs-menus-prefixes-follow-live-command-rebindings ()
  (with-temp-buffer
    (should (romacs-mode-menu--prefix-pages "C-x n" 24 120))
    (let ((map (copy-keymap (car (romacs-mode-menu--prefix-keymap "C-x n"))))
          (local (make-sparse-keymap)))
      (keymap-unset map "w" t)
      (keymap-set map "W" #'widen)
      (keymap-set local "C-x n" map)
      (use-local-map local)
      (let ((text (string-join (cadr (romacs-mode-menu--prefix-pages "C-x n" 24 120))
                               "\n")))
        (let ((case-fold-search nil))
          (should (string-match-p "W +Widen buffer" text))
          (should-not (string-match-p "w +Widen buffer" text)))))))

;;; romacs-menus-prefixes-tests.el ends here
