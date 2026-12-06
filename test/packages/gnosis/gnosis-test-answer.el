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
  "Typo tolerance forgives words, never a different number or unit."
  (dolist (case '(("10" "15" nil) ("10" "100" nil) ("100" "10" nil)
                  ("1.5" "15" nil) ("15" "1.5" nil) ("2-3" "23" nil)
                  ("0.5 mg" "0.6 mg" nil) ("2026-11-05" "2026-11-06" nil)
                  ("140 mmol/L" "141 mmol/L" nil) ("1,000" "1000" nil)
                  ;; Units following quantities must match exactly.
                  ("10 mg" "10 mgg" nil)
                  ;; Same numbers & units: typo is in prose, or only spacing.
                  ("10 mg" "10mg" t) ("give 10 mg" "giv 10 mg" t)
                  ("10 mg daily" "10 mg daly" t) ("COVID-19" "COVID19" t)
                  ("COVID-19 vaccine" "COVID-19 vacine" t)
                  ("Vitamin B12" "Vitamn B12" t)
                  ("Vitamin B12 deficiency" "Vitamin B12 deficency" t)
                  ("10" "10" t) ("1.5" "1.5" t)
                  ("Athens" "athenz" t) ("1,5 mg" "1.5 mg" t)))
    (ert-info ((format "%S vs %S" (nth 0 case) (nth 1 case)))
      (should (eq (nth 2 case)
                  (and (gnosis-answer-match-p (nth 0 case) (nth 1 case) nil 1) t)))
      (should (eq (nth 2 case) (and (gnosis-compare-strings (nth 0 case) (nth 1 case)) t))))))

(ert-deftest gnosis-test-answer-signed-decimals-units-and-roman-are-exact ()
  "Signed quantities, leading decimals, units and Roman numerals are exact."
  (dolist (case '(;; Leading decimals vs integers.
                  ("5 mg" ".5 mg" nil) (".5 mg" "5 mg" nil)
                  ("5 mg" ",5 mg" nil) ("0.5 mg" ".5 mg" nil)
                  (".5 mg" ".5 mg" t) (".5 mg daily" ".5 mg daly" t)
                  ;; Signed quantities and signs.
                  ("5 mg" "-5 mg" nil) ("-5 mg" "5 mg" nil)
                  ("+5 mEq/L" "-5 mEq/L" nil) ("+5 mEq/L" "5 mEq/L" nil)
                  ("-0.5" "0.5" nil) ("-.5" ".5" nil)
                  ("2+3" "2-3" nil) ("1e-5" "1e+5" nil) ("1e-5" "1e5" nil)
                  ("-5 mg" "-5 mg" t) ("-5 mEq/L daily" "-5 mEq/L daly" t)
                  ;; Units attached to or immediately following quantities.
                  ("5 mg" "5 g" nil) ("5 g" "5 mg" nil)
                  ("5mg" "5g" nil) ("5 mg" "5g" nil)
                  ("5 mL" "5 L" nil) ("500 mg" "500 mcg" nil)
                  ("140 mmol/L" "140 mol/L" nil) ("5 mg/dL" "5 mg/L" nil)
                  ("50%" "50" nil) ("37 °C" "37 °F" nil)
                  ("5 U" "5 IU" nil) ("5 M" "5 mM" nil)
                  ("5 mg" "5mg" t) ("50%" "50 %" t)
                  ("5 mg/5 mL" "5mg/5mL" t) ("140 mmol/L" "140 mmol/l" t)
                  ;; Standalone Roman numerals.
                  ("type II" "type III" nil) ("type III" "type II" nil)
                  ("type III" "type ii" nil) ("type III" "typeII" nil)
                  ("factor II" "factor III" nil) ("factor IX" "factor X" nil)
                  ("stage IV" "stage V" nil) ("stage IV" "stage I" nil)
                  ("cranial nerve VII" "cranial nerve VI" nil)
                  ("cranial nerve VII" "cranial nerve VIII" nil)
                  ("type III/IV" "type II/IV" nil)
                  ("Psalm L" "Psalm LI" nil)
                  ;; Matching Roman numerals still forgive prose typos.
                  ("type III" "type iii" t)
                  ("type III collagen" "type iii colagen" t)
                  ("factor V Leiden" "factor V Leidin" t)
                  ;; Ordinary prose words (including \"mix\") keep typo tolerance.
                  ("mix well" "mox well" t)
                  ("pericardiocentesis" "pericardocentesis" t)))
    (ert-info ((format "%S vs %S" (nth 0 case) (nth 1 case)))
      (should (eq (nth 2 case)
                  (and (gnosis-answer-match-p (nth 0 case) (nth 1 case) nil 1) t)))
      (should (eq (nth 2 case)
                  (and (gnosis-compare-strings (nth 0 case) (nth 1 case)) t))))))

(ert-deftest gnosis-test-answer-fractions-scripts-and-si-prefix-case ()
  "Unicode fractions, superscripts/subscripts and SI unit prefix case are exact."
  (dolist (case '(;; Unicode fractions (must reject different fractions).
                  ("½ tablet" "¼ tablet" nil)
                  ("¼ tablet" "½ tablet" nil)
                  ("½ tablet" "¾ tablet" nil)
                  ("⅓ cup" "⅔ cup" nil)
                  ("⅕ dose" "⅖ dose" nil)
                  ("⅝ inch" "⅞ inch" nil)
                  ("1½ tablets" "1¼ tablets" nil)
                  ("1½" "1" nil)
                  ("½ tablet" "½ tablet" t)
                  ("take ½ tablet daily" "take ½ tablet daly" t)
                  ;; Case-sensitive SI unit prefixes (must fail even at tolerance 0 and 1).
                  ("5 MW" "5 mW" nil)
                  ("5 mW" "5 MW" nil)
                  ("5 mg" "5 Mg" nil)
                  ("5 Mg" "5 mg" nil)
                  ("1 kB" "1 KB" nil)
                  ("1 KB" "1 kB" nil)
                  ("10 Mb" "10 MB" nil)
                  ("5 mL" "5 ML" nil)
                  ("5 mM" "5 MM" nil)
                  ("5 M" "5 m" nil)
                  ;; Liter L/l remains interchangeable while its SI prefix stays exact.
                  ("5 mL" "5 ml" t)
                  ("5 mg/dL" "5 mg/dl" t)
                  ("140 mmol/L" "140 mmol/l" t)
                  ;; Superscript and subscript digits are exact.
                  ("x²" "x³" nil)
                  ("x³" "x²" nil)
                  ("x⁻²" "x²" nil)
                  ("x⁺²" "x⁻²" nil)
                  ("10²" "10³" nil)
                  ("10 m²" "10 m³" nil)
                  ("10 m/s²" "10 m/s³" nil)
                  ("H₂O" "H₃O" nil)
                  ("CO₂" "CO₃" nil)
                  ("x²" "x²" t)
                  ("X²" "x²" t)
                  ("H₂O" "H₂O" t)
                  ;; Ordinary prose keeps case-insensitivity and typo tolerance.
                  ("Pericardiocentesis" "pericardiocentesis" t)
                  ("Pericardiocentesis" "pericardocentesis" t)
                  ("Athens" "athenz" t)))
    (ert-info ((format "%S vs %S" (nth 0 case) (nth 1 case)))
      (should (eq (nth 2 case)
                  (and (gnosis-answer-match-p (nth 0 case) (nth 1 case) nil 1) t)))
      (should (eq (nth 2 case)
                  (and (gnosis-compare-strings (nth 0 case) (nth 1 case)) t)))
      (unless (nth 2 case)
        (should-not (gnosis-answer-match-p (nth 0 case) (nth 1 case) nil 0))))))

(ert-deftest gnosis-test-answer-numbers-exact-through-aliases ()
  "An alias is held to the same exact tokens as its canonical answer."
  (should-not (gnosis-answer-match-p "ten" "15" '("10") 1))
  (should (gnosis-answer-match-p "ten" "10" '("10") 1))
  (should (gnosis-answer-match-p "ten" "tem" '("10") 1))
  (should-not (gnosis-answer-match-p "5 mg" "6 mg" '("five mg") 1))
  (should-not (gnosis-answer-match-p "5 mg" "5 g" '("five mg") 1))
  (should-not (gnosis-answer-match-p "type II" "type III" '("type 2") 1))
  (should (gnosis-answer-match-p "5 mg" "fiv mg" '("five mg") 1)))

(ert-deftest gnosis-test-answer-numbers-in-order ()
  (should (equal (gnosis-answer--numbers "1.5 mg, 2,000 IU and 3") '("1.5" "2.000" "3")))
  (should (equal (gnosis-answer--numbers ".5 mg and ,25 mL") '(".5" ".25")))
  (should-not (gnosis-answer--numbers "no digits")))

(ert-deftest gnosis-answer-spaced-si-units-prose-and-codes ()
  "Spaced compound SI units stay case-sensitive; prose words and codes stay case-insensitive."
  (should-not (gnosis-answer-match-p "10 kJ / mmol" "10 kJ / Mmol" nil 0))
  (should (gnosis-answer-match-p "10 kJ / mmol" "10 kJ/mmol" nil 0))
  (should-not (gnosis-answer-match-p "1 mcd" "1 Mcd" nil 0))
  (should-not (gnosis-answer-match-p "1 mU" "1 MU" nil 0))
  (should-not (gnosis-answer-match-p "1 mrad" "1 Mrad" nil 0))
  (should-not (gnosis-answer-match-p "1 mX" "1 MX" nil 0))
  (should-not (gnosis-answer-match-p "1 m°C" "1 M°C" nil 0))
  (should (gnosis-answer-match-p "3 cranial nerves" "3 Cranial Nerves" nil 0))
  (should (gnosis-answer-match-p "C6" "c6" nil 1))
  (should (gnosis-answer-match-p "C5" "c5" nil 1)))

(provide 'gnosis-test-answer)
;;; gnosis-test-answer.el ends here
