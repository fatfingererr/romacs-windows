;;; gnosis-test-bottom-prompt.el --- Encounter prompts at the bottom -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;;; Commentary:
;; Every answer, reveal and grade prompt of an encounter reads with the
;; minibuffer's panel at the bottom, under the question; the caller's
;; placement returns afterwards.  The readers are stubbed at the leaves
;; (`read-string', `completing-read', `read-char-choice'), so the whole
;; path from the review function down is the code under test.

;;; Code:
(require 'gnosis-review-test-support)

(defvar romacs-complete-position)

(defun gnosis-test-bottom--prompts (kind &optional basic-input)
  "Review thema KIND, answering \"old\"; return (PROMPT . POSITION) per read.
BASIC-INPUT is `gnosis-review-basic-input', default `typed'."
  (let (seen)
    (gnosis-test-with-db
      (gnosis-test-content--add kind)
      (with-temp-buffer
        (gnosis-test-content--state 'due)
        (let ((gnosis-review-buffer-name (buffer-name))
              (gnosis-review-basic-input (or basic-input 'typed))
              (romacs-complete-position 'top)
              (record (lambda (prompt) (push (cons prompt romacs-complete-position) seen))))
          (cl-letf (((symbol-function 'read-string)
                     (lambda (prompt &rest _) (funcall record prompt) "old"))
                    ((symbol-function 'completing-read)
                     (lambda (prompt &rest _) (funcall record prompt) "old"))
                    ((symbol-function 'read-char-choice)
                     (lambda (prompt chars &rest _) (funcall record prompt) (car chars))))
            (funcall (intern (concat "gnosis-review-" kind)) 222))
          (should (eq romacs-complete-position 'top)))))
    (nreverse seen)))

(ert-deftest gnosis-test-bottom-prompt-every-answer-kind ()
  "Typed, cloze, choice and self-graded encounters all read at the bottom."
  (dolist (case '(("basic" nil ("Answer: "))
                  ("basic" self-grade ("Recall first; press SPC to reveal: "
                                       "Recalled the checklist?  y yes, n no: "))
                  ("cloze" nil ("Answer: "))
                  ("mcq" nil ("Answer: "))
                  ("mc-cloze" nil ("Select answer: "))))
    (ert-info ((format "%s %s" (nth 0 case) (nth 1 case)))
      (let ((prompts (gnosis-test-bottom--prompts (nth 0 case) (nth 1 case))))
        (should (equal (mapcar #'car prompts) (nth 2 case)))
        (should (seq-every-p (lambda (prompt) (eq (cdr prompt) 'bottom)) prompts))))))

(ert-deftest gnosis-test-bottom-prompt-typed-reader ()
  "The typed reader, used by model names and image occlusion too, reads at
the bottom."
  (let ((romacs-complete-position 'center) seen)
    (cl-letf (((symbol-function 'read-string)
               (lambda (&rest _) (push romacs-complete-position seen) "x")))
      (gnosis--read-string-with-input-method "Name: " "femur"))
    (should (equal seen '(bottom)))
    (should (eq romacs-complete-position 'center))))

(ert-deftest gnosis-test-bottom-prompt-restores-on-quit-and-error ()
  "A quit or an error in the prompt gives the caller its placement back."
  (let ((romacs-complete-position 'center))
    (should (eq 'quit (condition-case nil
                          (gnosis--with-bottom-prompt
                            (should (eq romacs-complete-position 'bottom))
                            (signal 'quit nil))
                        (quit 'quit))))
    (should (eq romacs-complete-position 'center))
    (cl-letf (((symbol-function 'read-string) (lambda (&rest _) (error "Reader failed"))))
      (should-error (gnosis--read-string-with-input-method "Answer: " "x")))
    (should (eq romacs-complete-position 'center))))

(ert-deftest gnosis-test-bottom-prompt-pickers-keep-their-place ()
  "Selectors outside an encounter keep the caller's placement."
  (let ((romacs-complete-position 'top) seen)
    (cl-letf (((symbol-function 'completing-read)
               (lambda (&rest _) (push romacs-complete-position seen) "Topic")))
      (gnosis-completing-read "Select topic: " '("Topic") t)
      (gnosis-completing-read "Select themata: " '("Topic")))
    (should (equal seen '(top top)))))

(provide 'gnosis-test-bottom-prompt)
;;; gnosis-test-bottom-prompt.el ends here
