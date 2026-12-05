;;; gnosis-test-answer.el --- Explicit answer tests -*- lexical-binding: t; -*-
;; Copyright (C) 2026 Free Software Foundation, Inc.
;;; Commentary:
;; Matching compatibility and lossless independent alias lists.
;;; Code:
(require 'ert)
(require 'gnosis-answer)
(require 'gnosis)

(ert-deftest gnosis-test-answer-existing-verdicts ()
  ;; Fixed verdicts from the pre-alias implementation (f173038f), not a
  ;; second entry point into the new matcher.  Include its short-input rule.
  (dolist (case '(("A" "a" 0 t) ("A" "B" 4 nil)
                  ("ab" "ac" 0 nil) ("ab" "ac" 1 t) ("ab" "ac" 2 nil)
                  ("Athens" "athenz" 1 t) ("α β" "αβ" 0 t)
                  ("\"quoted\"" "quoted" 0 t)
                  ("- literal" "literal" 0 nil) ("- literal" "literal" 1 t)
                  ("" "" 4 t) ("" "a" 4 nil)
                  ("A" "AB" 1 t) ("AB" "A" 1 t)))
    (should (eq (nth 3 case)
                (gnosis-answer-match-p (nth 0 case) (nth 1 case) nil (nth 2 case))))))

(ert-deftest gnosis-test-answer-explicit-aliases ()
  (let* ((aliases '("Humerus" "--flag" "α β"))
         (before (copy-tree aliases)))
    (should (gnosis-answer-match-p "Upper arm bone" "humerus" aliases 0))
    (should (gnosis-answer-match-p "Upper arm bone" "humers" aliases 1))
    (should (gnosis-answer-match-p "Upper arm bone" "αβ" aliases 0))
    (should-not (gnosis-answer-match-p "Upper arm bone" "humerus" nil 0))
    (should-not (gnosis-answer-match-p "A" "b" '("C") 2))
    (should (equal before aliases))))

(ert-deftest gnosis-test-answer-alias-validation ()
  (dolist (bad '("string" ("ok" . "bad") (1) ("") (" \t") ("a\nb") ("a\rb")))
    (should-error (gnosis-answer-validate-aliases bad)))
  (let ((aliases '(" α β " "--flag" "- literal" "-" "[x] literal")))
    (should (eq aliases (gnosis-answer-validate-aliases aliases)))
    (should (equal aliases (gnosis-answer-aliases-from-section
                            (gnosis-answer-aliases-to-section aliases)))))
  (should-not (gnosis-answer-aliases-from-section "\n\n"))
  (should-error (gnosis-answer-aliases-from-section "- one\n  continuation")))

(ert-deftest gnosis-test-answer-numbers-are-exact ()
  "Typo tolerance forgives words, never a different number."
  (dolist (case '(("10" "15" nil) ("10" "100" nil) ("100" "10" nil)
                  ("1.5" "15" nil) ("15" "1.5" nil) ("2-3" "23" nil)
                  ("0.5 mg" "0.6 mg" nil) ("2026-11-05" "2026-11-06" nil)
                  ("140 mmol/L" "141 mmol/L" nil) ("1,000" "1000" nil)
                  ;; Same numbers: the typo is in a word, or only spacing.
                  ("10 mg" "10 mgg" t) ("10 mg" "10mg" t) ("COVID-19" "COVID19" t)
                  ("Vitamin B12" "Vitamn B12" t) ("10" "10" t) ("1.5" "1.5" t)
                  ("Athens" "athenz" t) ("1,5 mg" "1.5 mg" t)))
    (ert-info ((format "%S vs %S" (nth 0 case) (nth 1 case)))
      (should (eq (nth 2 case)
                  (and (gnosis-answer-match-p (nth 0 case) (nth 1 case) nil 1) t)))
      (should (eq (nth 2 case) (and (gnosis-compare-strings (nth 0 case) (nth 1 case)) t))))))

(ert-deftest gnosis-test-answer-numbers-exact-through-aliases ()
  "An alias is held to the same numbers as its canonical answer."
  (should-not (gnosis-answer-match-p "ten" "15" '("10") 1))
  (should (gnosis-answer-match-p "ten" "10" '("10") 1))
  (should (gnosis-answer-match-p "ten" "tem" '("10") 1))
  (should-not (gnosis-answer-match-p "5 mg" "6 mg" '("five mg") 1))
  (should (gnosis-answer-match-p "5 mg" "fiv mg" '("five mg") 1)))

(ert-deftest gnosis-test-answer-numbers-in-order ()
  (should (equal (gnosis-answer--numbers "1.5 mg, 2,000 IU and 3") '("1.5" "2.000" "3")))
  (should-not (gnosis-answer--numbers "no digits")))

(provide 'gnosis-test-answer)
;;; gnosis-test-answer.el ends here
