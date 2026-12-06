;;; org-fill-link-tests.el --- Org fills by shown columns -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; A fontified Org link hides its target, so `current-column' and
;; `move-to-column' skip it and `org-fill-paragraph' breaks lines where
;; they show, as pinned GNU does (indent.c scan_for_column).  The expected
;; texts are pinned GNU's, `fill-column' 70.

(require 'ert)
(require 'org)

(defconst org-fill-link-tests--link
  "[[https://example.com/very/long/url/that/is/over/seventy/columns/long][this link]]")

(defun org-fill-link-tests--filled (text)
  "TEXT in a fontified Org buffer after `org-fill-paragraph' at its start."
  (with-temp-buffer
    (insert text)
    (org-mode)
    (setq fill-column 70)
    (font-lock-ensure)
    (goto-char (point-min))
    (org-fill-paragraph)
    (buffer-substring-no-properties (point-min) (point-max))))

(ert-deftest org-fill-link-tests-column-skips-the-hidden-target ()
  (with-temp-buffer
    (insert "Read " org-fill-link-tests--link " and more.\n")
    (org-mode)
    (font-lock-ensure)
    (goto-char (point-min))
    (search-forward "this link")
    (should (= (current-column) 14))
    (beginning-of-line)
    (should (= (move-to-column 14) 14))
    (should (looking-at-p " and more"))))

(ert-deftest org-fill-link-tests-short-paragraph-stays-one-line ()
  (let ((text (concat "Read " org-fill-link-tests--link
                      " and then some more words in the paragraph.\n")))
    (should (equal (org-fill-link-tests--filled text) text))))

(ert-deftest org-fill-link-tests-long-paragraph-breaks-where-shown ()
  (should (equal (org-fill-link-tests--filled
                  (concat "Read " org-fill-link-tests--link
                          " and then some more words in the paragraph that keep"
                          " going and going well past the fill column so it must"
                          " wrap somewhere.\n"))
                 (concat "Read " org-fill-link-tests--link
                         " and then some more words in the paragraph that keep\n"
                         "going and going well past the fill column so it must"
                         " wrap somewhere.\n"))))

;;; org-fill-link-tests.el ends here
