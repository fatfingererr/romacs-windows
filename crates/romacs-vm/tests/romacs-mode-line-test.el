;;; romacs-mode-line-test.el --- Romacs's Rust status bar: config and wiring -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

(require 'romacs-mode-line)

(defmacro romacs-mode-line-test--with-mode (&rest body)
  "Run BODY with `romacs-mode-line-mode' on, then turn it off."
  (declare (indent 0))
  `(unwind-protect (progn (romacs-mode-line-mode 1) ,@body)
     (romacs-mode-line-mode -1)))

(romacs-deftest romacs-mode-line-installs-over-gnu-and-restores-it ()
  (let ((gnu (default-value 'mode-line-format)))
    (romacs-should (eq gnu romacs-mode-line--gnu-default))
    (romacs-mode-line-test--with-mode
      (romacs-should (eq (default-value 'mode-line-format) romacs-mode-line-format)))
    (romacs-should (eq (default-value 'mode-line-format) gnu))))

(romacs-deftest romacs-mode-line-keeps-a-format-it-did-not-install ()
  (let ((gnu (default-value 'mode-line-format))
        (package (list "package" "%b")))
    (unwind-protect
        (romacs-mode-line-test--with-mode
          (setq-default mode-line-format package)
          (romacs-mode-line-mode -1)
          (romacs-should (eq (default-value 'mode-line-format) package))
          (romacs-mode-line-mode 1)
          (romacs-should (eq (default-value 'mode-line-format) package)))
      (setq-default mode-line-format gnu))))

(romacs-deftest romacs-mode-line-stays-under-classic-chrome ()
  (let ((gnu (default-value 'mode-line-format)))
    (unwind-protect
        (progn
          (romacs-mode-line-mode 1)
          (romacs-classic-chrome 1)
          (romacs-should romacs-mode-line-mode)
          (romacs-should (eq (default-value 'mode-line-format) romacs-mode-line-format))
          (romacs-classic-chrome -1)
          (romacs-should (eq (default-value 'mode-line-format) romacs-mode-line-format)))
      (romacs-classic-chrome -1)
      (romacs-mode-line-mode -1)
      (setq-default mode-line-format gnu))))

(romacs-deftest romacs-mode-line-leaves-a-buffers-own-format ()
  (with-temp-buffer
    (setq-local mode-line-format '("own"))
    (romacs-mode-line-test--with-mode
      (romacs-should (equal mode-line-format '("own"))))
    (romacs-should (equal mode-line-format '("own")))))

(romacs-deftest romacs-mode-line-counts-search-matches-when-isearch-publishes ()
  (romacs-mode-line-test--with-mode
    (with-temp-buffer
      (let ((isearch-mode t) (isearch-lazy-count-current nil) (isearch-lazy-count-total nil))
        (run-hooks 'lazy-count-update-hook)
        (romacs-should-not romacs-status-bar--seg-search)
        (setq isearch-lazy-count-current 0 isearch-lazy-count-total 0)
        (run-hooks 'lazy-count-update-hook)
        (romacs-should-not romacs-status-bar--seg-search)
        (setq isearch-lazy-count-current 3 isearch-lazy-count-total 12)
        (run-hooks 'lazy-count-update-hook)
        (romacs-should (string-suffix-p " 3/12" (substring-no-properties romacs-status-bar--seg-search))))
      (let ((isearch-mode nil))
        (run-hooks 'isearch-mode-end-hook)
        (romacs-should-not romacs-status-bar--seg-search)))))

(defvar romacs-mode-line-test--computed 0)
(defvar romacs-mode-line-test-hook nil)
(defvar romacs-mode-line-test-var "a")

(romacs-deftest romacs-mode-line-wires-function-on-hooks-and-vars ()
  (let ((saved romacs-status-bar-segments))
    (unwind-protect
        (romacs-mode-line-test--with-mode
          (with-temp-buffer
            (setq romacs-mode-line-test--computed 0 romacs-mode-line-test-var "a")
            (setopt romacs-status-bar-segments
                    (append saved `((probe :function ,(lambda ()
                                                        (setq romacs-mode-line-test--computed (1+ romacs-mode-line-test--computed))
                                                        (format "p:%s" romacs-mode-line-test-var))
                                           :on (romacs-mode-line-test-hook romacs-mode-line-test-var)))))
            (romacs-should (equal romacs-status-bar--seg-probe "p:a"))
            (let ((before romacs-mode-line-test--computed))
              (run-hooks 'romacs-mode-line-test-hook)
              (romacs-should (= romacs-mode-line-test--computed (1+ before))))
            (setq romacs-mode-line-test-var "b")
            (romacs-should (equal romacs-status-bar--seg-probe "p:b"))))
      (setopt romacs-status-bar-segments saved))))

(romacs-deftest romacs-mode-line-computes-global-function-segment-once ()
  (let ((saved romacs-status-bar-segments)
        (buffers (list (generate-new-buffer "a") (generate-new-buffer "b"))))
    (unwind-protect
        (romacs-mode-line-test--with-mode
          (setq romacs-mode-line-test--computed 0)
          (setopt romacs-status-bar-segments
                  (append saved `((gprobe :function ,(lambda ()
                                                       (setq romacs-mode-line-test--computed (1+ romacs-mode-line-test--computed))
                                                       "G")
                                          :local nil))))
          (romacs-should (= romacs-mode-line-test--computed 1))
          (romacs-should (equal romacs-status-bar--seg-gprobe "G")))
      (setopt romacs-status-bar-segments saved)
      (mapc #'kill-buffer buffers))))

(romacs-deftest romacs-icons-fall-back-without-their-font ()
  (let ((romacs-icons--font nil))
    (romacs-should (equal (romacs-icon 'modified) "●"))
    (romacs-should-not (romacs-icon 'lisp))
    (let ((romacs-icons-ascii t))
      (romacs-should (equal (romacs-icon 'modified) "*"))))
  (let ((romacs-icons--font t))
    (romacs-should (equal (romacs-icon 'modified) (string (romacs-icons-glyph "nf-md-content_save_edit"))))
    (romacs-should (equal (get-text-property 0 'face (romacs-icon 'error 'error)) '(error romacs-icon)))
    (with-temp-buffer
      (emacs-lisp-mode)
      (romacs-status-bar--refresh-mode-icon)
      (romacs-should (string-prefix-p (string (romacs-icons-glyph "nf-custom-emacs") ?\s) romacs-status-bar--mode-icon)))
    ;; A mode no icon names (fundamental, special) shows Romacs's R.
    (dolist (mode '(fundamental-mode special-mode))
      (with-temp-buffer
        (funcall mode)
        (romacs-status-bar--refresh-mode-icon)
        (romacs-should (string-prefix-p (string #xFE038 ?\s) romacs-status-bar--mode-icon))))))

(provide 'romacs-mode-line-test)
;;; romacs-mode-line-test.el ends here
