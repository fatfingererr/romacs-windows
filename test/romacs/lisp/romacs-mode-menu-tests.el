;;; romacs-mode-menu-tests.el --- Tests for universal mode menu and grouped prefix menus  -*- lexical-binding: t -*-

(require 'ert)
(require 'keymap-popup)
(require 'romacs-mode-menu)

(ert-deftest romacs-mode-menu-humanise-strips-mode-prefix ()
  (should (equal (romacs-mode-menu--humanise-name "dired-mark-files-regexp" 'dired-mode)
                 "Mark files regexp"))
  (should (equal (romacs-mode-menu--humanise-name "vc-prefix-map" 'vc-dir-mode)
                 "Vc"))
  (should (equal (romacs-mode-menu--humanise-name "find-file-other-window" 'fundamental-mode)
                 "Find file other window")))

(ert-deftest romacs-mode-menu-register-and-inheritance ()
  (let ((romacs-mode-menu--modes (make-hash-table :test 'eq))
        (parent-sym (make-symbol "test-parent-mode"))
        (child-sym (make-symbol "test-child-mode")))
    (put child-sym 'derived-mode-parent parent-sym)
    (romacs-mode-menu-register parent-sym 'parent-menu-target)
    (with-temp-buffer
      (setq major-mode child-sym)
      (should (eq (romacs-mode-menu--registered-major) 'parent-menu-target)))
    (romacs-mode-menu-register child-sym 'child-menu-target)
    (with-temp-buffer
      (setq major-mode child-sym)
      (should (eq (romacs-mode-menu--registered-major) 'child-menu-target)))))

(ert-deftest romacs-mode-menu-fallback-groups-local-bindings ()
  (with-temp-buffer
    (let ((map (make-sparse-keymap)))
      (keymap-set map "n" #'next-line)
      (keymap-set map "C-c C-t" #'forward-word)
      (keymap-set map "M-a" #'backward-sentence)
      (keymap-set map "a" #'self-insert-command)
      (use-local-map map)
      (let* ((fallback (romacs-mode-menu--fallback-keymap))
             (rows (keymap-popup--collect-descriptions fallback))
             (groups (mapcar (lambda (g) (plist-get g :name)) (apply #'append rows))))
        (should (keymapp fallback))
        (should (member "Actions" groups))
        (should (member "Mode (C-c)" groups))
        (should (member "Keys" groups))
        ;; self-insert-command must not pollute the menu.
        (should-not (keymap-popup-command-description fallback #'self-insert-command))
        (should (equal (keymap-popup-command-description fallback #'next-line) "Next line"))))))

(ert-deftest romacs-mode-menu-fallback-preserves-q-binding ()
  (let ((m1 (make-sparse-keymap))
        (m2 (make-sparse-keymap)))
    (keymap-set m1 "q" #'fill-paragraph)
    (keymap-set m2 "q" #'quit-window)
    (should (equal (romacs-mode-menu--fallback-exit-key m1) "C-g"))
    (should (equal (romacs-mode-menu--fallback-exit-key m2) "C-g"))))

(ert-deftest romacs-mode-menu-curated-prefix-renders-grouped-pages ()
  (let ((romacs-mode-menu--prefixes (make-hash-table :test 'equal))
        (prefix-map (make-sparse-keymap)))
    (keymap-set prefix-map "f" #'find-file)
    (keymap-set prefix-map "b" #'switch-to-buffer)
    (keymap-popup-attach prefix-map
                         '(:group "Files"
                           "f" ("Find file" find-file)
                           :group "Buffers"
                           "b" ("Switch buffer" switch-to-buffer))
                         :description "Workspace")
    (romacs-mode-menu-register-prefix "<f9>" prefix-map)
    (with-temp-buffer
      (let ((local (make-sparse-keymap)))
        (define-key local [f9] prefix-map)
        (use-local-map local)
        (let* ((res (romacs-mode-menu--prefix-pages [f9] 20 80))
               (title (car res))
               (pages (cdr res))
               (text (string-join (car pages) "\n")))
          (should (equal title "Workspace"))
          (should (= (length pages) 1))
          (should (string-search "Files" text))
          (should (string-search "Buffers" text))
          (should (string-search "Find file" text))
          (should (string-search "Switch buffer" text)))))))

(ert-deftest romacs-mode-menu-strips-prefix-from-mode-map ()
  (let ((romacs-mode-menu--modes (make-hash-table :test 'eq))
        (romacs-mode-menu--prefixes (make-hash-table :test 'equal))
        (mode-map (make-sparse-keymap))
        (test-mode (make-symbol "test-strip-mode")))
    (keymap-set mode-map "C-c C-t" #'forward-word)
    (keymap-set mode-map "TAB" #'indent-for-tab-command)
    (keymap-popup-attach mode-map
                         '(:group "Structure"
                           "C-c C-t" ("Toggle state" forward-word)
                           "TAB" ("Cycle" indent-for-tab-command))
                         :description "Demo Mode")
    (romacs-mode-menu-register test-mode mode-map)
    (with-temp-buffer
      (setq major-mode test-mode)
      (use-local-map mode-map)
      (let* ((res (romacs-mode-menu--prefix-pages (kbd "C-c") 20 80))
             (text (string-join (cadr res) "\n")))
        (should (equal (car res) "Demo Mode"))
        (should (string-search "C-t" text))
        (should (string-search "Toggle state" text))
        (should-not (string-search "Cycle" text))))))

(ert-deftest romacs-mode-menu-mode-binds-custom-key ()
  (let ((orig romacs-mode-menu-key)
        (was-on romacs-mode-menu-mode))
    (unwind-protect
        (progn
          (romacs-mode-menu-mode 1)
          (should (eq (keymap-lookup global-map "C-;") #'romacs-mode-menu))
          (should (eq (keymap-lookup global-map "C-c ?") #'romacs-mode-menu))
          (setopt romacs-mode-menu-key "C-c C-m")
          (should-not (eq (keymap-lookup global-map "C-;") #'romacs-mode-menu))
          (should-not (eq (keymap-lookup global-map "C-c ?") #'romacs-mode-menu))
          (should (eq (keymap-lookup global-map "C-c C-m") #'romacs-mode-menu)))
      (setopt romacs-mode-menu-key orig)
      (romacs-mode-menu-mode (if was-on 1 -1)))))

(ert-deftest romacs-mode-menu-not-shadowed-by-flyspell ()
  (require 'flyspell)
  (let ((was-on romacs-mode-menu-mode))
    (unwind-protect
        (progn
          (romacs-mode-menu-mode 1)
          (with-temp-buffer
            (let ((flyspell-mode t))
              (should (eq (key-binding (kbd "C-;")) #'romacs-mode-menu))
              (should (eq (key-binding (kbd "C-c ?")) #'romacs-mode-menu))
              (should (eq (key-binding (kbd "C-c C-;"))
                          #'flyspell-auto-correct-previous-word)))))
      (romacs-mode-menu-mode (if was-on 1 -1)))))

(ert-deftest romacs-mode-menu-preserves-occupied-prefix-and-local-binding ()
  (let ((was-on romacs-mode-menu-mode))
    (unwind-protect
        (progn
          (romacs-mode-menu-mode 1)
          (with-temp-buffer
            (let ((map (make-sparse-keymap)))
              (define-key map [?\C-c] #'forward-char)
              (use-local-map map)
              (should (eq (key-binding [?\C-c]) #'forward-char))))
          (with-temp-buffer
            (let ((map (make-sparse-keymap)))
              (keymap-set map "C-c ?" #'describe-mode)
              (use-local-map map)
              (should (eq (key-binding (kbd "C-c ?")) #'describe-mode)))))
      (romacs-mode-menu-mode (if was-on 1 -1)))))

(ert-deftest romacs-mode-menu-curated-prefix-drops-shadowed-entry ()
  (with-temp-buffer
    (let ((local (make-sparse-keymap)))
      (keymap-set local "C-x k" #'bury-buffer)
      (use-local-map local)
      (let* ((res (romacs-mode-menu--prefix-pages (kbd "C-x") 24 100))
             (page1 (string-join (cadr res) "\n")))
        (should (string-search "Bury buffer" page1))
        (should-not (string-search "Kill buffer" page1))))))

(ert-deftest romacs-mode-menu-help-prefix-omits-broken-paging-footer ()
  (let* ((res (romacs-mode-menu--prefix-pages (kbd "C-h") 24 100))
         (pages (cdr res))
         (text (romacs-mode-menu--format-prefix-page (kbd "C-h") (car res) pages 0)))
    (should (= (length pages) 1))
    (should-not (string-search "C-h more" text))
    (should-not (string-search "C-h next" text))
    (should (string-search "Dismiss" text))))

(ert-deftest romacs-mode-menu-restores-raw-global-menu-item-filter ()
  (let ((was-on romacs-mode-menu-mode)
        (orig-key romacs-mode-menu-key)
        (raw-item '(menu-item "" forward-char
                              :filter (lambda (cmd)
                                        (if (derived-mode-p 'text-mode)
                                            #'backward-char cmd)))))
    (unwind-protect
        (progn
          (romacs-mode-menu-mode -1)
          (define-key global-map (kbd "C-c ?") raw-item)
          (romacs-mode-menu-mode 1)
          (should (eq (keymap-lookup global-map "C-c ?") #'romacs-mode-menu))
          (romacs-mode-menu-mode -1)
          (with-temp-buffer
            (should (eq (key-binding (kbd "C-c ?")) #'forward-char)))
          (with-temp-buffer
            (text-mode)
            (should (eq (key-binding (kbd "C-c ?")) #'backward-char))))
      (define-key global-map (kbd "C-c ?") nil)
      (setopt romacs-mode-menu-key orig-key)
      (romacs-mode-menu-mode (if was-on 1 -1)))))

(ert-deftest romacs-mode-menu-multi-key-and-stripped-overrides-show-under-mode ()
  (with-temp-buffer
    (let ((local (make-sparse-keymap)))
      (keymap-set local "M-s h r" #'bury-buffer)
      (use-local-map local)
      (let* ((res (romacs-mode-menu--prefix-pages (kbd "M-s") 24 100))
             (page1 (string-join (cadr res) "\n")))
        (should (string-search "Mode" page1))
        (should (string-search "Bury buffer" page1))
        (should-not (string-search "Highlight regexp" page1)))))
  (require 'org)
  (with-temp-buffer
    (org-mode)
    (let ((local (copy-keymap org-mode-map)))
      (keymap-set local "C-c C-s" #'bury-buffer)
      (use-local-map local)
      (let* ((res (romacs-mode-menu--prefix-pages (kbd "C-c") 24 100))
             (page1 (string-join (cadr res) "\n")))
        (should (string-search "Mode" page1))
        (should (string-search "Bury buffer" page1))
        (should-not (string-search "Schedule task" page1))))))

(ert-deftest romacs-mode-menu-omits-keymap-popup-metadata-row ()
  (let* ((res (romacs-mode-menu--prefix-pages (kbd "C-x") 24 100))
         (all (mapconcat (lambda (p) (string-join p "\n")) (cdr res) "\n")))
    (should res)
    (should-not (string-search "<keymap-popup>" all))))

(ert-deftest romacs-mode-menu-omits-shadowed-menu-key-from-prefix ()
  (let ((romacs-mode-menu--modes (make-hash-table :test 'eq))
        (romacs-mode-menu--prefixes (make-hash-table :test 'equal))
        (mode-map (make-sparse-keymap))
        (test-mode (make-symbol "test-shadow-mode"))
        (was-on romacs-mode-menu-mode))
    (keymap-set mode-map "C-c ?" #'describe-mode)
    (keymap-set mode-map "C-c C-t" #'forward-word)
    (keymap-popup-attach mode-map
                         '(:group "Actions"
                           "C-c ?" ("Old help" describe-mode)
                           "C-c C-t" ("Toggle state" forward-word))
                         :description "Shadow Mode")
    (romacs-mode-menu-register test-mode mode-map)
    (unwind-protect
        (progn
          (romacs-mode-menu-mode 1)
          (with-temp-buffer
            (setq major-mode test-mode)
            (use-local-map mode-map)
            (let* ((res (romacs-mode-menu--prefix-pages (kbd "C-c") 20 80))
                   (text (string-join (cadr res) "\n")))
              (should (string-search "Toggle state" text))
              (should-not (string-search "Old help" text)))))
      (romacs-mode-menu-mode (if was-on 1 -1)))))

(provide 'romacs-mode-menu-tests)
;;; romacs-mode-menu-tests.el ends here
