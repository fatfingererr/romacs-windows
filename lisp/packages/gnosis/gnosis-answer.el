;;; gnosis-answer.el --- Explicit typed answers -*- lexical-binding: t; -*-
;; Maintainer: Thanos Apollo <public@thanosapollo.org>

;; Copyright (C) 2026  Free Software Foundation, Inc.
;; Author: Thanos Apollo <public@thanosapollo.org>
;; Keywords: extensions
;; URL: https://thanosapollo.org/projects/gnosis

;; This program is free software; you can redistribute it and/or modify
;; it under the terms of the GNU General Public License as published by
;; the Free Software Foundation, either version 3 of the License, or
;; (at your option) any later version.

;; This program is distributed in the hope that it will be useful,
;; but WITHOUT ANY WARRANTY; without even the implied warranty of
;; MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
;; GNU General Public License for more details.

;; You should have received a copy of the GNU General Public License
;; along with this program.  If not, see <https://www.gnu.org/licenses/>.

;;; Commentary:
;; Pure typed-answer matching and native accepted-alias list sections.
;; Aliases are authored spellings, never inferred synonyms.  Section encoding
;; adds one "- " marker per item; decoding removes exactly that marker.

;;; Code:
(require 'cl-lib)
(require 'subr-x)
(require 'seq)
(require 'gnosis-utils)

(defun gnosis-answer-aliases-eligible-p (type answer)
  "Return non-nil if TYPE and canonical ANSWER support accepted aliases.
TYPE is case-insensitive.  ANSWER must be a proper list containing one
nonblank string.  This does not validate aliases or portable media."
  (and (member (downcase type) '("basic" "image-occlusion" "model-name"))
       (proper-list-p answer) (= (length answer) 1)
       (stringp (car answer))
       (not (string-empty-p (string-trim (car answer))))))

(defun gnosis-answer-validate-aliases (aliases)
  "Validate ALIASES and return the original value without modifying it.
Require a proper list of nonempty, single-line, non-whitespace strings."
  (unless (and (proper-list-p aliases)
               (seq-every-p (lambda (alias)
                              (and (stringp alias)
                                   (not (string-empty-p (string-trim alias)))
                                   (not (string-match-p "[\n\r]" alias))))
                            aliases))
    (user-error "Accepted aliases must be nonempty single-line strings"))
  aliases)

(defconst gnosis-answer--number-regexp "[0-9]+\\(?:[.,][0-9]+\\)*"
  "A number in an answer: digits, with their decimal or group separators.")

(defun gnosis-answer--numbers (text)
  "Return the numbers in TEXT, in order, as strings.
A comma reads as a decimal point, so \"1,5\" is \"1.5\"."
  (let ((start 0) numbers)
    (while (string-match gnosis-answer--number-regexp text start)
      (push (string-replace "," "." (match-string 0 text)) numbers)
      (setq start (match-end 0)))
    (nreverse numbers)))

(defun gnosis-answer--close-p (expected typed tolerance)
  "Return non-nil if normalized TYPED matches EXPECTED within TOLERANCE.
Strings no longer than TOLERANCE must be equal.  A typo is forgiven in
words only: both must hold the same numbers (doses, dates, lab values),
so \"15\" never passes for \"10\", nor \"1.5\" for \"15\", nor \"1000\"
for \"1,000\" (a comma reads as a decimal point)."
  (or (string= expected typed)
      (and (> (max (length expected) (length typed)) tolerance)
           (<= (string-distance expected typed) tolerance)
           (equal (gnosis-answer--numbers expected) (gnosis-answer--numbers typed)))))

(defun gnosis-answer-match-p (canonical input aliases tolerance)
  "Match CANONICAL or explicit ALIASES against INPUT using TOLERANCE.
Apply the existing quote, whitespace, case and short-string rules to each
candidate independently, forgiving no difference in a number
\(`gnosis-answer--close-p').  Never change canonical reveal text or inputs."
  (gnosis-answer-validate-aliases aliases)
  (let ((normalize (lambda (text)
                     (downcase (replace-regexp-in-string
                                "\\s-" "" (gnosis-utils-trim-quotes text))))))
    (let ((typed (funcall normalize input)))
      (seq-some
       (lambda (candidate)
         (gnosis-answer--close-p (funcall normalize candidate) typed tolerance))
       (cons canonical aliases)))))

(defun gnosis-answer-aliases-to-section (aliases)
  "Encode validated ALIASES as a native Org list section.
Add exactly one list marker per item, preserving spelling and order."
  (mapconcat (lambda (alias) (concat "- " alias))
             (gnosis-answer-validate-aliases aliases) "\n"))

(defun gnosis-answer-aliases-from-section (text)
  "Decode accepted-alias section TEXT, removing one list marker per line.
Blank sections mean nil.  Reject non-list and multiline list items."
  (gnosis-answer-validate-aliases
   (mapcar (lambda (line)
             (unless (string-prefix-p "- " line)
               (user-error "Accepted aliases require one list item per line"))
             (substring line 2))
           (unless (string-empty-p (string-trim text))
             (split-string (string-trim text "[\n\r]+" "[\n\r]+") "\n" t)))))

(provide 'gnosis-answer)
;;; gnosis-answer.el ends here
