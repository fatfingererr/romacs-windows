;;; lean-input.el --- The Lean input method  -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;;; Commentary:

;; The Quail input method "Lean": a backslash and one of Lean's
;; abbreviations gives its symbol, \to →, \N ℕ, \and ∧, \<  ⟨, as Lean's
;; own editors type them.  The abbreviations are those Lean's VS Code
;; extension ships (etc/lean/README.md), read as this file loads.  Lean's
;; editors also complete an abbreviation around the point ($CURSOR, as
;; \<> for ⟨⟩); Quail has no point inside a translation, so those are left
;; out.  `lean-mode' turns the method on (`lean-input-method').

;;; Code:

(require 'quail)
(require 'seq)

;;;###autoload (register-input-method "Lean" "UTF-8" #'quail-use-package "λ" "Lean's abbreviations: \\to →, \\N ℕ" "lean-input")

(defun lean-input--abbreviations ()
  "Lean's abbreviations, an alist of (ABBREVIATION . SYMBOL), read from
etc/lean/abbreviations.json, those that place the point left out."
  (with-temp-buffer
    (insert-file-contents (expand-file-name "lean/abbreviations.json" data-directory))
    (seq-remove (lambda (pair) (string-search "$CURSOR" (cdr pair)))
                (json-parse-buffer :object-type 'alist))))

(quail-define-package
 "Lean" "UTF-8" "λ" t
 "Lean's abbreviations: a backslash, then an abbreviation, gives its symbol.
Examples:  \\to →  \\N ℕ  \\and ∧  \\forall ∀  \\=\\< ⟨  \\alpha α  \\l ←
TAB lists the abbreviations that complete what is typed."
 '(("\t" . quail-completion))
 t t nil nil nil nil nil nil nil t)

(pcase-dolist (`(,abbreviation . ,symbol) (lean-input--abbreviations))
  (quail-defrule (concat "\\" (symbol-name abbreviation)) symbol))

(provide 'lean-input)
;;; lean-input.el ends here
