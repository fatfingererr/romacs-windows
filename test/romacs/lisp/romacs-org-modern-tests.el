;;; romacs-org-modern-tests.el --- org-modern in every Org buffer  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; `romacs-org-modern-mode' turns the bundled `org-modern-mode' on in Org
;; buffers and styles agendas, and off again only where it turned it on.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-org-modern)
;; Org's hooks and agenda options are special variables the tests bind.
(require 'org)
(require 'org-agenda)
(require 'org-colview)
(require 'org-modern)

(defmacro romacs-org-modern-tests--with-mode (on &rest body)
  "Run BODY with `romacs-org-modern-mode' ON, restoring its state after."
  (declare (indent 1))
  `(let ((was romacs-org-modern-mode))
     (unwind-protect
         (progn (romacs-org-modern-mode (if ,on 1 -1)) ,@body)
       (romacs-org-modern-mode (if was 1 -1)))))

(defmacro romacs-org-modern-tests--in-org (&rest body)
  "Run BODY in a temporary Org buffer holding a small showcase."
  (declare (indent 0))
  `(with-temp-buffer
     (insert "#+title: Showcase\n* TODO [#A] Heading [1/2] :tag:\n"
             "- [X] done\n- [-] partial\n- [ ] open\n"
             "| a | b |\n|---+---|\n| 1 | 2 |\n"
             "#+begin_src emacs-lisp\n(+ 1 2)\n#+end_src\n"
             "<2026-12-08 Tue 09:30> [[https://orgmode.org][link]]\n")
     (org-mode)
     ,@body))

(defun romacs-org-modern-tests--styled-todo-p (text)
  "Whether the TODO keyword starting TEXT shows through org-modern's display."
  (save-excursion
    (goto-char (point-min))
    (and (search-forward text nil t)
         (get-text-property (match-beginning 0) 'display)
         t)))

(ert-deftest romacs-org-modern-mode-sets-its-own-hooks ()
  "The mode puts its own functions on Org's hooks, and takes them off again."
  (romacs-org-modern-tests--with-mode t
    (should (memq #'romacs-org-modern--maybe-enable (default-value 'org-mode-hook)))
    (should (memq #'romacs-org-modern--maybe-enable-agenda (default-value 'org-agenda-finalize-hook))))
  (romacs-org-modern-tests--with-mode nil
    (should-not (memq #'romacs-org-modern--maybe-enable (default-value 'org-mode-hook)))
    (should-not (memq #'romacs-org-modern--maybe-enable-agenda (default-value 'org-agenda-finalize-hook)))))

(ert-deftest romacs-org-modern-mode-styles-an-org-buffer ()
  "An Org buffer opened while the mode is on has `org-modern-mode', and
its fontification puts org-modern's display properties on the text."
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (should (bound-and-true-p org-modern-mode))
      (should romacs-org-modern--owned)
      (font-lock-ensure)
      (goto-char (point-min))
      (search-forward "[-]")
      (should (get-text-property (match-beginning 0) 'display))
      (goto-char (point-min))
      (search-forward "#+title")
      (should (eq (get-text-property (match-beginning 0) 'invisible) 'org-modern)))))

(ert-deftest romacs-org-modern-draws-the-kits-chips-boxes-and-rules ()
  "Tags are the kit's chips, a checkbox stands in for its bullet, and a
rule is the kit's hairline."
  (should (eq (face-attribute 'org-modern-tag :inherit) 'romacs-ui-chip))
  (should (eq (face-attribute 'org-modern-horizontal-rule :inherit) 'romacs-ui-rule))
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (goto-char (point-max))
      (insert "- plain\n-----\n* [ ] headline box\n")
      (font-lock-ensure)
      (goto-char (point-min))
      (search-forward "- [ ] open")
      (should (equal (get-text-property (match-beginning 0) 'display) ""))
      (should (eq (get-text-property (match-beginning 0) 'display)
                  (get-text-property (1+ (match-beginning 0)) 'display)))
      (should (equal (get-text-property (+ (match-beginning 0) 2) 'display) "□"))
      (search-forward "- plain")
      (should (equal (get-text-property (match-beginning 0) 'display) "–"))
      (search-forward "-----")
      (should (equal (get-text-property (match-beginning 0) 'display) '(space :width text :rule hairline)))
      (search-forward "* [ ] headline")
      (should-not (equal (get-text-property (match-beginning 0) 'display) "")))))

(ert-deftest romacs-org-modern-colours-boxes-folds-alike-and-hides-the-title-keyword ()
  "A checked box is in the kit's success colour, an open one in the
text's own; one filled triangle folds every level; `#+title:' hides; and
each goes when the mode lets the buffer go."
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (font-lock-ensure)
      (let ((face-at (lambda (text)
                       (goto-char (point-min))
                       (search-forward text)
                       (ensure-list (get-text-property 0 'face (get-text-property (match-beginning 0) 'display))))))
        (should (memq 'romacs-org-modern-checkbox-done (funcall face-at "[X]")))
        (should (memq 'romacs-org-modern-checkbox (funcall face-at "[ ]"))))
      (should (equal org-modern-fold-stars '(("▶" . "▼"))))
      (should (equal org-hidden-keywords '(title)))
      (goto-char (point-min))
      (search-forward "title:")
      (should (get-text-property (match-beginning 0) 'invisible))
      (should (get-text-property (1- (point)) 'invisible))
      (romacs-org-modern-mode -1)
      (should-not (local-variable-p 'org-modern-fold-stars))
      (should-not (local-variable-p 'org-hidden-keywords)))))

(ert-deftest romacs-org-modern-leaves-a-box-it-does-not-style-and-its-bullet ()
  "Styling only checked boxes, an open box keeps its bullet (S8)."
  (romacs-org-modern-tests--with-mode t
    (let ((org-modern-checkbox '((?X . "☑"))))
      (romacs-org-modern-tests--in-org
        (font-lock-ensure)
        (goto-char (point-min))
        (search-forward "- [X] done")
        (should (equal (get-text-property (match-beginning 0) 'display) ""))
        (search-forward "- [ ] open")
        (should (equal (get-text-property (match-beginning 0) 'display) "–"))
        (should-not (get-text-property (+ 2 (match-beginning 0)) 'display))))))

(ert-deftest romacs-org-modern-keeps-a-users-own-option ()
  (romacs-org-modern-tests--with-mode t
    (let ((org-modern-fold-stars '(("+" . "-"))))
      (romacs-org-modern-tests--in-org
        (should-not (local-variable-p 'org-modern-fold-stars))))))

(ert-deftest romacs-org-modern-title-is-sized-above-level-one ()
  ;; The typography draws the title (heading 0) at 1.15 and level 1 at
  ;; 1.35; a styled buffer lifts its title past that, and lets it go.
  (should (> (* 1.15 romacs-org-modern-title-height) 1.35))
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (should (member (list :height romacs-org-modern-title-height)
                      (cdr (assq 'org-document-title face-remapping-alist))))
      (romacs-org-modern-mode -1)
      (should-not (cdr (assq 'org-document-title face-remapping-alist))))))

(ert-deftest romacs-org-modern-level-one-leads-level-two ()
  ;; A theme drawing level 1 in the text's colour and level 2 in amber
  ;; (Catppuccin Latte) gives a styled buffer's level 1 the accent.
  (let ((spec (get 'romacs-org-modern-level-1 'face-defface-spec)))
    (unwind-protect
        (progn
          (cl-letf (((symbol-function 'face-foreground)
                     (lambda (face &rest _) (if (eq face 'org-level-2) "#996125" "#4c4f69"))))
            (romacs-org-modern--lead))
          (should (equal (get 'romacs-org-modern-level-1 'face-defface-spec)
                         '((t :inherit romacs-ui-accent :weight bold))))
          (romacs-org-modern-tests--with-mode t
            (romacs-org-modern-tests--in-org
              (should (memq 'romacs-org-modern-level-1 (assq 'org-level-1 face-remapping-alist)))
              (romacs-org-modern-mode -1)
              (should-not (cdr (assq 'org-level-1 face-remapping-alist))))))
      (face-spec-set 'romacs-org-modern-level-1 spec 'face-defface-spec))))

(ert-deftest romacs-org-modern-mode-off-leaves-org-plain ()
  "Off, a new Org buffer has no `org-modern-mode', and an open one it styled loses it."
  (romacs-org-modern-tests--with-mode nil
    (romacs-org-modern-tests--in-org
      (should-not (bound-and-true-p org-modern-mode))
      (romacs-org-modern-mode 1)
      (should (bound-and-true-p org-modern-mode))
      (romacs-org-modern-mode -1)
      (should-not (bound-and-true-p org-modern-mode)))))

(ert-deftest romacs-org-modern-mode-keeps-the-users-own-styling ()
  "A user's `org-mode-hook' entry and a buffer's own `org-modern-mode'
survive the mode turning on and off; only the buffer it styled is unstyled."
  (romacs-org-modern-tests--with-mode nil
    (let ((org-mode-hook nil)
          (manual (generate-new-buffer "romacs-org-modern-manual"))
          (owned (generate-new-buffer "romacs-org-modern-owned")))
      (unwind-protect
          (progn
            (with-current-buffer manual (org-mode) (org-modern-mode 1))
            (with-current-buffer owned (org-mode))
            (add-hook 'org-mode-hook #'org-modern-mode)
            (romacs-org-modern-mode 1)
            (should (buffer-local-value 'org-modern-mode owned))
            (should-not (buffer-local-value 'romacs-org-modern--owned manual))
            (romacs-org-modern-mode -1)
            (should (memq #'org-modern-mode org-mode-hook))
            (should (buffer-local-value 'org-modern-mode manual))
            (should-not (buffer-local-value 'org-modern-mode owned))
            (with-temp-buffer
              (org-mode)
              (should (bound-and-true-p org-modern-mode))
              (should-not romacs-org-modern--owned)))
        (kill-buffer manual)
        (kill-buffer owned)))))

(ert-deftest romacs-org-modern-mode-disowns-a-buffer-toggled-by-hand ()
  "A buffer the mode styled, then toggled off and on by hand, is the
user's: turning the mode off leaves its `org-modern-mode' on."
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (should romacs-org-modern--owned)
      (org-modern-mode -1)
      (should-not romacs-org-modern--owned)
      (org-modern-mode 1)
      (romacs-org-modern-mode -1)
      (should (bound-and-true-p org-modern-mode)))))

(ert-deftest romacs-org-modern-styles-an-oversized-progress-cookie ()
  "A progress cookie wider than `org-modern-progress' fontifies, as a bar
as wide as the cookie, instead of signalling from `make-string'."
  (romacs-org-modern-tests--with-mode t
    (with-temp-buffer
      (insert "* TODO Tasks [12345/123456789012]\n")
      (org-mode)
      (font-lock-ensure)
      (goto-char (point-min))
      (search-forward "[12345/")
      (should (get-text-property (1+ (match-beginning 0)) 'display))
      (should (romacs-org-modern-tests--styled-todo-p "TODO Tasks")))))

;;;; Agendas

(defmacro romacs-org-modern-tests--with-agenda (&rest body)
  "Run BODY with a one-file TODO agenda's options bound, then clean up.
`romacs-org-modern-tests--file' names the file; `org-todo-list' builds
the agenda, in `org-agenda-buffer-name'."
  (declare (indent 0))
  `(let* ((romacs-org-modern-tests--file
           (make-temp-file "romacs-org-modern" nil ".org"
                           "* TODO [#A] Agenda task :tag:\n* TODO Other task\n"))
          (org-agenda-files (list romacs-org-modern-tests--file))
          (org-agenda-buffer-name "*romacs-org-modern-agenda*")
          (org-agenda-sticky nil)
          (org-agenda-finalize-hook nil)
          (org-log-done nil)
          (org-todo-log-states nil))
     (unwind-protect (progn ,@body)
       (when (get-buffer org-agenda-buffer-name) (kill-buffer org-agenda-buffer-name))
       (when-let* ((visiting (find-buffer-visiting romacs-org-modern-tests--file)))
         (with-current-buffer visiting (set-buffer-modified-p nil))
         (kill-buffer visiting))
       (delete-file romacs-org-modern-tests--file))))

(defvar romacs-org-modern-tests--file)

(defun romacs-org-modern-tests--text ()
  "This agenda's text with its properties, its markers as positions:
Org frees an agenda's markers when it rebuilds it."
  (let ((text (buffer-string)) (i 0))
    (while (< i (length text))
      (let ((next (next-property-change i text (length text)))
            (properties nil))
        (cl-loop for (property value) on (text-properties-at i text) by #'cddr
                 do (setq properties (append properties (list property (if (markerp value)
                                                                           (marker-position value)
                                                                         value)))))
        (set-text-properties i next properties text)
        (setq i next)))
    text))

(defun romacs-org-modern-tests--agenda-state ()
  "This agenda's text with its properties, its overlays' faces, and the
buffer state org-modern changes: what unstyling must give back."
  (list (romacs-org-modern-tests--text)
        (mapcar (lambda (ov) (list (overlay-start ov) (overlay-get ov 'face)))
                (overlays-in (point-min) (point-max)))
        face-remapping-alist
        buffer-invisibility-spec
        (memq #'org-modern--pre-redisplay pre-redisplay-functions)))

(defun romacs-org-modern-tests--same-state-p (a b)
  "Whether agenda states A and B match, text properties included."
  (and (equal-including-properties (car a) (car b))
       (equal (cdr a) (cdr b))))

(defun romacs-org-modern-tests--styles-and-restores (&optional between)
  "Style this agenda with the mode, run BETWEEN, turn the mode off, and
check the agenda is back as Org's own rebuild makes it."
  (org-agenda-redo t)
  (let ((plain (romacs-org-modern-tests--agenda-state)))
    (romacs-org-modern-mode 1)
    (should romacs-org-modern--owned)
    (should (memq #'org-modern--pre-redisplay pre-redisplay-functions))
    (should (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))
    (when between (funcall between))
    (romacs-org-modern-mode -1)
    (should-not romacs-org-modern--owned)
    (should (romacs-org-modern-tests--same-state-p
             plain (romacs-org-modern-tests--agenda-state)))))

(ert-deftest romacs-org-modern-mode-styles-and-unstyles-an-agenda ()
  "An agenda styled by the mode is owned; turning the mode off rebuilds
it plain, and turning it on styles it again."
  (romacs-org-modern-tests--with-agenda
    (romacs-org-modern-tests--with-mode nil
      (org-todo-list)
      (with-current-buffer org-agenda-buffer-name
        (romacs-org-modern-tests--styles-and-restores)
        (romacs-org-modern-mode 1)
        (should (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))))))

(ert-deftest romacs-org-modern-mode-restores-an-agenda-without-colors ()
  "Without `org-agenda-with-colors' a keyword has no face or display of
its own; turning the mode off still takes org-modern's off it."
  (romacs-org-modern-tests--with-agenda
    (let ((org-agenda-with-colors nil))
      (romacs-org-modern-tests--with-mode nil
        (org-todo-list)
        (with-current-buffer org-agenda-buffer-name
          (romacs-org-modern-tests--styles-and-restores))))))

(ert-deftest romacs-org-modern-mode-restores-an-agenda-styled-twice ()
  "An owned agenda styled again, with other faces, by a finalize that
does not rebuild it (which realigns its tags) still comes back plain."
  (romacs-org-modern-tests--with-agenda
    (let ((org-modern-todo-faces nil))
      (romacs-org-modern-tests--with-mode nil
        (org-todo-list)
        (with-current-buffer org-agenda-buffer-name
          (romacs-org-modern-tests--styles-and-restores
           (lambda ()
             (setq org-modern-todo-faces '(("TODO" . error)))
             (org-agenda-filter-remove-all)
             (goto-char (point-min))
             (search-forward "TODO [#A]")
             (should (equal (get-text-property (match-beginning 0) 'face)
                            '(error org-modern-label))))))))))

(ert-deftest romacs-org-modern-mode-keeps-an-owned-agenda-styled-on-refresh ()
  "An agenda built and refreshed while the mode is on stays styled and owned."
  (romacs-org-modern-tests--with-agenda
    (romacs-org-modern-tests--with-mode t
      (org-todo-list)
      (with-current-buffer org-agenda-buffer-name
        (should romacs-org-modern--owned)
        (org-agenda-redo t)
        (should romacs-org-modern--owned)
        (should (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))))))

(ert-deftest romacs-org-modern-mode-leaves-a-hand-styled-agenda ()
  "An agenda the user styled with `org-modern-agenda' is not the mode's:
turning the mode on and off leaves it styled."
  (romacs-org-modern-tests--with-agenda
    (romacs-org-modern-tests--with-mode nil
      (org-todo-list)
      (with-current-buffer org-agenda-buffer-name
        (let ((inhibit-read-only t)) (org-modern-agenda))
        (let ((styled (romacs-org-modern-tests--agenda-state)))
          (romacs-org-modern-mode 1)
          (should-not romacs-org-modern--owned)
          (romacs-org-modern-mode -1)
          (should (romacs-org-modern-tests--same-state-p
                   styled (romacs-org-modern-tests--agenda-state))))))))

(ert-deftest romacs-org-modern-mode-off-keeps-agenda-undo ()
  "Turning the mode off leaves an owned agenda with remote undo pending
styled: `org-agenda-undo' still takes back a TODO change made there, and
the agenda's next rebuild is plain."
  (romacs-org-modern-tests--with-agenda
    (let ((org-agenda-allow-remote-undo t))
      (romacs-org-modern-tests--with-mode t
        (org-todo-list)
        (let ((source (find-buffer-visiting romacs-org-modern-tests--file)))
          (with-current-buffer org-agenda-buffer-name
            (should romacs-org-modern--owned)
            (undo-boundary)
            (with-current-buffer source (undo-boundary))
            (goto-char (point-min))
            (search-forward "Other task")
            (org-agenda-todo "DONE")
            (should (with-current-buffer source
                      (save-excursion (goto-char (point-min))
                                      (search-forward "* DONE Other task" nil t))))
            ;; Off, the agenda keeps its styling and its remote undo.
            (romacs-org-modern-mode -1)
            (should-not romacs-org-modern--owned)
            (should (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))
            (let ((this-command 'org-agenda-undo) (last-command nil))
              (org-agenda-undo))
            (should (with-current-buffer source
                      (save-excursion (goto-char (point-min))
                                      (search-forward "* TODO Other task" nil t))))
            ;; Its next rebuild comes up plain.
            (org-agenda-redo t)
            (should-not (memq #'org-modern--pre-redisplay pre-redisplay-functions))
            (should-not (romacs-org-modern-tests--styled-todo-p "TODO [#A] Agenda"))))))))

(ert-deftest romacs-org-modern-mode-off-keeps-agenda-columns ()
  "Turning the mode off leaves an owned agenda showing its Columns view
as it is: a rebuild would close the columns."
  (romacs-org-modern-tests--with-agenda
    (romacs-org-modern-tests--with-mode t
      (org-todo-list)
      (with-current-buffer org-agenda-buffer-name
        (should romacs-org-modern--owned)
        (org-agenda-columns)
        (should org-agenda-columns-active)
        (should org-columns-overlays)
        (romacs-org-modern-mode -1)
        (should-not romacs-org-modern--owned)
        (should org-agenda-columns-active)
        (should org-columns-overlays)
        (org-columns-quit)))))

(ert-deftest romacs-org-modern-loads-without-warnings ()
  "Loading org-modern and styling a buffer logs no warning and signals nothing."
  (let ((warnings (get-buffer "*Warnings*")))
    (when warnings (kill-buffer warnings)))
  (romacs-org-modern-tests--with-mode t
    (romacs-org-modern-tests--in-org
      (font-lock-ensure)
      (should (featurep 'org-modern))))
  (should-not (get-buffer "*Warnings*")))

(provide 'romacs-org-modern-tests)
;;; romacs-org-modern-tests.el ends here
