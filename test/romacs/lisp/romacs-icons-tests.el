;;; romacs-icons-tests.el --- Icons for files, buffers and modes  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'cl-lib)
(require 'dired)
(require 'ibuffer)
(require 'romacs-icons)
(require 'romacs-icons-surfaces)
(require 'romacs-complete)
(require 'nerd-icons)

(defmacro romacs-icons-tests--shown (&rest body)
  "BODY where Romacs Icons draws every icon, in every place."
  `(let ((romacs-icons-mode t) (romacs-icons--font t) (romacs-icons-source 'romacs) (romacs-icons-ascii nil)
         (romacs-icons-surfaces '(dired ibuffer completion)))
     ,@body))

(defun romacs-icons-tests--is (icon name)
  "Whether ICON is the glyph NAME, alone."
  (equal (substring-no-properties icon) (string (romacs-icons-glyph name))))

(ert-deftest romacs-icons-every-glyph-a-table-names-is-in-the-font ()
  (let (missing)
    (dolist (rows (cons romacs-icons-roles (romacs-icons--tables)))
      (dolist (row rows)
        (unless (romacs-icons--codepoint (nth 1 row))
          (push (nth 1 row) missing))))
    (should-not missing)))

(ert-deftest romacs-icons-a-file-is-picked-by-name-then-affix-then-extension ()
  (romacs-icons-tests--shown
   ;; A whole name first: Cargo.toml is Rust's, not TOML's.
   (should (romacs-icons-tests--is (romacs-icons-for-file "/x/Cargo.toml") "nf-dev-rust"))
   ;; A prefix before the extension, as nerd-icons' patterns come first.
   (should (romacs-icons-tests--is (romacs-icons-for-file "README.md") "nf-oct-book"))
   (should (romacs-icons-tests--is (romacs-icons-for-file "Readme.org") "nf-oct-book"))
   (should (romacs-icons-tests--is (romacs-icons-for-file "notes.txt~") "nf-md-history"))
   ;; The extension whatever its case.
   (should (romacs-icons-tests--is (romacs-icons-for-file "init-x.EL") "nf-custom-emacs"))
   ;; Special dotfiles by exact name, and unknown dotfiles as `dotfile'.
   (should (romacs-icons-tests--is (romacs-icons-for-file ".bashrc") "nf-md-bash"))
   (should (romacs-icons-tests--is (romacs-icons-for-file ".DS_Store") "nf-fa-cogs"))
   (should (romacs-icons-tests--is (romacs-icons-for-file ".somethingrc") "nf-oct-gear"))
   (should (romacs-icons-tests--is (romacs-icons-for-file "plain") "nf-md-file_outline"))
   ;; Its face is a hue over `romacs-icon'.
   (should (equal (get-text-property 0 'face (romacs-icons-for-file "a.rs")) '(romacs-icons-red romacs-icon)))))

(ert-deftest romacs-icons-a-directory-is-picked-by-name ()
  (romacs-icons-tests--shown
   (should (romacs-icons-tests--is (romacs-icons-for-directory "/p/src/") "nf-oct-code"))
   (should (romacs-icons-tests--is (romacs-icons-for-directory "~/Downloads") "nf-md-folder_download"))
   (should (romacs-icons-tests--is (romacs-icons-for-directory "/p/other/") "nf-custom-folder_oct"))))

(define-derived-mode romacs-icons-tests-mode emacs-lisp-mode "Icons test")

(ert-deftest romacs-icons-a-mode-shows-its-nearest-parents ()
  (romacs-icons-tests--shown
   (should (romacs-icons-tests--is (romacs-icons-for-mode 'emacs-lisp-mode) "nf-custom-emacs"))
   (should (romacs-icons-tests--is (romacs-icons-for-mode 'romacs-icons-tests-mode) "nf-custom-emacs"))
   (should-not (romacs-icons-for-mode 'fundamental-mode))))

(ert-deftest romacs-icons-a-buffer-shows-its-files-then-its-modes ()
  (romacs-icons-tests--shown
   (with-temp-buffer
     (setq buffer-file-name "/tmp/romacs-icons-tests/main.rs")
     (should (romacs-icons-tests--is (romacs-icons-for-buffer) "nf-dev-rust"))
     ;; A file no table names shows its mode's.
     (setq buffer-file-name "/tmp/romacs-icons-tests/plain")
     (emacs-lisp-mode)
     (setq buffer-file-name "/tmp/romacs-icons-tests/plain")
     (should (romacs-icons-tests--is (romacs-icons-for-buffer (current-buffer)) "nf-custom-emacs"))
     (setq buffer-file-name nil))
   (with-temp-buffer
     (should (romacs-icons-tests--is (romacs-icons-for-buffer) "nf-md-file_outline")))))

(ert-deftest romacs-icons-a-table-changed-is-read-again ()
  (romacs-icons-tests--shown
   (let ((romacs-icons-file-extensions (cons '("rs" "nf-md-language_rust" romacs-icons-red) romacs-icons-file-extensions))
         (romacs-icons-file-names (cons '("CustomFile" "nf-oct-star" romacs-icons-yellow) romacs-icons-file-names))
         (romacs-icons-file-prefixes (cons '("" "nf-oct-star" romacs-icons-yellow)
                                           (cons '("MyPre" "nf-oct-flame" romacs-icons-orange) romacs-icons-file-prefixes))))
     (should (romacs-icons-tests--is (romacs-icons-for-file "a.rs") "nf-md-language_rust"))
     (should (romacs-icons-tests--is (romacs-icons-for-file "customfile") "nf-oct-star"))
     (should (romacs-icons-tests--is (romacs-icons-for-file "MYPRE-foo.txt") "nf-oct-flame")))
   (should (romacs-icons-tests--is (romacs-icons-for-file "a.rs") "nf-dev-rust"))))

(ert-deftest romacs-icons-fallback-without-font-or-in-text-mode ()
  (let ((romacs-icons-mode t) (romacs-icons--font nil) (romacs-icons-source 'romacs) (romacs-icons-ascii nil))
    (should-not (romacs-icons-p))
    (should-not (romacs-icons-p 'dired))
    (should-not (romacs-icons-for-file "a.el"))
    (should (equal (nerd-icons-icon-for-file "a.el") ""))
    (should (equal (nerd-icons-mdicon "nf-md-folder") ""))
    (should (equal (romacs-icon 'modified) "●"))
    (let ((romacs-icons-ascii t))
      (should (equal (romacs-icon 'modified) "*"))))
  (let ((romacs-icons-mode t) (romacs-icons--font t) (romacs-icons-source 'text) (romacs-icons-ascii nil))
    (should-not (romacs-icons-p))
    (should-not (romacs-icons-for-file "a.el"))
    (should (equal (nerd-icons-icon-for-file "a.el") ""))
    (should (equal (romacs-icon 'modified) "●"))))

(ert-deftest romacs-icons-off-shows-none ()
  (let ((romacs-icons-mode nil) (romacs-icons--font t))
    (should-not (romacs-icons-for-file "a.el"))
    (should-not (romacs-icons-for-directory "src/"))
    (should-not (romacs-icons-for-buffer))
    (should-not (romacs-icons-for-completion 'command "emacs-lisp-mode"))
    (should-not (romacs-icons-p 'dired))
    ;; A role falls back to its symbol, as without the font.
    (should (equal (romacs-icon 'modified) "●"))
    (should (equal (nerd-icons-icon-for-file "a.el") ""))
    (should (equal (nerd-icons-mdicon "nf-md-folder") ""))))

(ert-deftest romacs-icons-completion-shows-files-buffers-and-modes ()
  (romacs-icons-tests--shown
   (let ((icon (lambda (name) (concat (string (romacs-icons-glyph name)) " "))))
     (should (equal (substring-no-properties (romacs-icons-for-completion 'file "a.el")) (funcall icon "nf-custom-emacs")))
     (should (equal (substring-no-properties (romacs-icons-for-completion 'file "src/")) (funcall icon "nf-oct-code")))
     (should (equal (substring-no-properties (romacs-icons-for-completion 'recentf "~/x/Cargo.toml")) (funcall icon "nf-dev-rust")))
     ;; A mode command shows its mode's icon; other commands keep the column.
     (should (equal (substring-no-properties (romacs-icons-for-completion 'command "emacs-lisp-mode")) (funcall icon "nf-custom-emacs")))
     (should (equal (romacs-icons-for-completion 'command "find-file") "  "))
     (should (equal (romacs-icons-for-completion 'buffer "no such buffer") "  "))
     (should (equal (substring-no-properties
                     (romacs-icons-for-completion 'multi-category (propertize "x" 'multi-category '(file . "b.rs"))))
                    (funcall icon "nf-dev-rust")))
     ;; A category without icons shows nothing.
     (should-not (romacs-icons-for-completion 'symbol "car"))
     (should-not (romacs-icons-for-completion nil "anything")))))

(ert-deftest romacs-icons-completion-rows-take-the-icon-before-their-prefix ()
  (romacs-icons-tests--shown
   (with-temp-buffer
     (setq-local romacs-complete--metadata '(metadata (category . file)))
     (let* ((rows (list (list "a.el" "> " "") (list "b" "" " note")))
           (shown (romacs-complete--icons rows)))
       (should (equal (mapcar (lambda (row) (substring-no-properties (nth 1 row))) shown)
                      (list (concat (string (romacs-icons-glyph "nf-custom-emacs")) " > ")
                            (concat (string (romacs-icons-glyph "nf-md-file_outline")) " "))))
       ;; The table's own rows are left as they were.
       (should (equal rows '(("a.el" "> " "") ("b" "" " note"))))
       (let ((romacs-icons-surfaces '(dired)))
         (should (eq (romacs-complete--icons rows) rows)))
       (dlet ((nerd-icons-completion-mode t))
         (should (eq (romacs-complete--icons rows) rows)))))))

(ert-deftest romacs-icons-dired-shows-an-icon-before-each-name ()
  (romacs-icons-tests--shown
   (let* ((dir (make-temp-file "romacs-icons-tests" t))
          (buffer nil))
     (unwind-protect
         (progn
           (make-directory (expand-file-name "src" dir))
           (write-region "" nil (expand-file-name "a.el" dir))
           (setq buffer (dired-noselect dir))
           (with-current-buffer buffer
             (should (memq #'romacs-icons-dired--fontify jit-lock-functions))
             ;; As redisplay asks for it.
             (jit-lock-fontify-now)
             (let ((icon-of (lambda (name)
                              (goto-char (point-min))
                              (search-forward (concat " " name "\n"))
                              (let ((at (- (point) (length name) 2)))
                                (substring-no-properties (get-text-property at 'display))))))
               (should (equal (funcall icon-of "a.el") (concat " " (string (romacs-icons-glyph "nf-custom-emacs")) " ")))
               (should (equal (funcall icon-of "src") (concat " " (string (romacs-icons-glyph "nf-oct-code")) " "))))
             ;; External nerd-icons-dired-mode steps aside and clears existing icons.
             (dlet ((nerd-icons-dired-mode t))
               (run-hooks 'nerd-icons-dired-mode-hook)
               (should-not (text-property-any (point-min) (point-max) 'romacs-icons t)))
             (run-hooks 'nerd-icons-dired-mode-hook)
             (jit-lock-fontify-now)
             (should (text-property-any (point-min) (point-max) 'romacs-icons t))
             ;; Narrowed clear still removes icons outside the restriction.
             (save-restriction
               (narrow-to-region (point-min) (min (point-max) (+ (point-min) 20)))
               (romacs-icons-dired--clear))
             (should-not (text-property-any (point-min) (point-max) 'romacs-icons t))
             (jit-lock-refontify)
             (jit-lock-fontify-now)
             ;; Off: taken away.
             (let ((romacs-icons-surfaces nil))
               (romacs-icons-dired--refresh))
             (should-not (text-property-any (point-min) (point-max) 'romacs-icons t))))
       (when (buffer-live-p buffer) (kill-buffer buffer))
       (delete-directory dir t)))))

(ert-deftest romacs-icons-dired-handles-relative-paths ()
  (romacs-icons-tests--shown
   (with-temp-buffer
     (insert "  /tmp/find:\n"
             "  -rw-r--r-- 1 u g 10 Jan  1 00:00 ./Makefile\n"
             "  -rw-r--r-- 1 u g 10 Jan  1 00:00 ./crates/a/Cargo.toml\n"
             "  drwxr-xr-x 2 u g 40 Jan  1 00:00 ./src\n")
     (dired-mode)
     (let ((inhibit-read-only t))
       (romacs-icons-dired--fontify (point-min) (point-max)))
     (let ((icon-of (lambda (name)
                      (goto-char (point-min))
                      (search-forward (concat " " name "\n"))
                      (let ((at (- (point) (length name) 2)))
                        (substring-no-properties (get-text-property at 'display))))))
       (should (equal (funcall icon-of "./Makefile") (concat " " (string (romacs-icons-glyph "nf-seti-makefile")) " ")))
       (should (equal (funcall icon-of "./crates/a/Cargo.toml") (concat " " (string (romacs-icons-glyph "nf-dev-rust")) " ")))
       (should (equal (funcall icon-of "./src") (concat " " (string (romacs-icons-glyph "nf-oct-code")) " ")))))))

(ert-deftest romacs-icons-ibuffer-has-an-icon-column ()
  (romacs-icons-tests--shown
   (with-temp-buffer
     (emacs-lisp-mode)
     (should (romacs-icons-tests--is (ibuffer-make-column-icon (current-buffer) nil) "nf-custom-emacs"))
     (let ((romacs-icons-surfaces '(dired)))
       (should (equal (ibuffer-make-column-icon (current-buffer) nil) " ")))
     (dlet ((nerd-icons-ibuffer-mode t))
       (should (equal (ibuffer-make-column-icon (current-buffer) nil) " "))))))

(ert-deftest romacs-icons-nerd-icons-user-alists-override ()
  (romacs-icons-tests--shown
   (let ((nerd-icons-extension-icon-alist '(("yyy" nerd-icons-octicon "nf-oct-star" :face nerd-icons-yellow)))
         (nerd-icons-regexp-icon-alist '(("^special\\.yyy$" nerd-icons-mdicon "nf-md-flask" :face nerd-icons-green)))
         (nerd-icons-dir-icon-alist '(("^vault$" nerd-icons-mdicon "nf-md-lock" :face nerd-icons-red)))
         (nerd-icons-mode-icon-alist '((romacs-icons-tests-mode nerd-icons-faicon "nf-fa-bolt" :face nerd-icons-orange)))
         (nerd-icons-url-alist '(("github\\.com" nerd-icons-octicon "nf-oct-mark_github" :face nerd-icons-blue))))
     (should (romacs-icons-tests--is (nerd-icons-icon-for-extension "yyy") "nf-oct-star"))
     (should (romacs-icons-tests--is (nerd-icons-icon-for-file "foo.yyy") "nf-oct-star"))
     (should (equal (get-text-property 0 'face (nerd-icons-icon-for-file "foo.yyy" :face 'error)) '(:inherit error)))
     (should (romacs-icons-tests--is (nerd-icons-icon-for-file "special.yyy") "nf-md-flask"))
     (should (romacs-icons-tests--is (nerd-icons-icon-for-dir "/tmp/vault/") "nf-md-lock"))
     (should (romacs-icons-tests--is (nerd-icons-icon-for-mode 'romacs-icons-tests-mode) "nf-fa-bolt"))
     (should (romacs-icons-tests--is (nerd-icons-icon-for-url "https://github.com/x") "nf-oct-mark_github"))
     (with-temp-buffer
       (setq buffer-file-name "/tmp/foo.yyy")
       (should (romacs-icons-tests--is (nerd-icons-icon-for-buffer) "nf-oct-star"))
       (setq buffer-file-name nil)
       (romacs-icons-tests-mode)
       (should (romacs-icons-tests--is (nerd-icons-icon-for-buffer) "nf-fa-bolt"))))))

(ert-deftest romacs-icons-nerd-icons-api-gives-romacs-icons ()
  (romacs-icons-tests--shown
   (let ((rust (nerd-icons-icon-for-file "main.rs")))
     (should (romacs-icons-tests--is rust "nf-dev-rust"))
     (should (equal (get-text-property 0 'face rust) '(:inherit romacs-icons-red))))
   (should (equal (get-text-property 0 'face (nerd-icons-icon-for-file "main.rs" :face 'error)) '(:inherit error)))
   (should (romacs-icons-tests--is (nerd-icons-mdicon "nf-md-folder") "nf-md-folder"))
   (should (romacs-icons-tests--is (nerd-icons-octicon "nf-oct-repo" :face 'nerd-icons-blue) "nf-oct-repo"))
   (should (romacs-icons-tests--is (nerd-icons-icon-for-mode 'emacs-lisp-mode) "nf-custom-emacs"))
   (should (romacs-icons-tests--is (nerd-icons-icon-for-dir "/p/src") "nf-oct-code"))
   (should (eq (nerd-icons--function-name 'mdicon) 'nerd-icons-mdicon))
   (should-error (nerd-icons-mdicon "nf-md-no_such_glyph"))
   ;; package.el installs no copy of it.
   (should (assq 'nerd-icons package--builtin-versions))))

(ert-deftest romacs-icons-native-romacs-modes-have-icons ()
  "Romacs's own major modes resolve to distinct Nerd Font glyphs."
  (romacs-icons-tests--shown
   (dolist (pair '((romacs-browser-mode . "nf-md-web")
                   (romacs-agent-log-mode . "nf-md-robot")
                   (romacs-agent-board-mode . "nf-md-view_dashboard_outline")
                   (romacs-agent-composer-mode . "nf-md-pencil_outline")
                   (romacs-agent-history-mode . "nf-md-history")
                   (romacs-agent-limits-mode . "nf-md-gauge")
                   (romacs-agent-ask-mode . "nf-md-help_circle_outline")
                   (romacs-term-mode . "nf-md-console")
                   (documents-mode . "nf-md-book_open_page_variant")
                   (romacs-pass-menu-mode . "nf-md-shield_key_outline")
                   (romacs-model-view-mode . "nf-md-cube_outline")
                   (romacs-shader-playground-mode . "nf-fa-paint_brush")
                   (romacs-live-ledger-mode . "nf-fa-bolt")
                   (gnosis-dashboard-mode . "nf-md-brain")
                   (gnosis-study-mode . "nf-md-cards_outline")))
     (should (romacs-icons-tests--is (romacs-icons-for-mode (car pair)) (cdr pair))))
   (should-not (assq 'eww-mode romacs-icons-modes))))

;; One face sizes every icon, coloured or not: a mode line or pane header
;; that reads only an icon's first face takes it from either, so no
;; buffer's band stands taller than another's.  The font makes icons
;; large, so the face leaves their height to the text.  A theme's spec
;; replaces the defface's, so the bundled themes' say it too.
(ert-deftest romacs-icons-hue-faces-inherit-the-icon-face ()
  (require 'romacs-theme)
  (should (equal (get 'romacs-icon 'face-defface-spec) '((t))))
  (dolist (hue '(red orange yellow green cyan blue magenta dim))
    (let* ((face (intern (format "romacs-icons-%s" hue)))
           (spec (get face 'face-defface-spec)))
      (should (= (length spec) 2))
      (dolist (clause spec)
        (should (eq (plist-get (cdr clause) :inherit) 'romacs-icon)))
      (should (eq (plist-get (cdr (assq face romacs-theme-face-table)) :inherit) 'romacs-icon)))))

;;; romacs-icons-tests.el ends here
