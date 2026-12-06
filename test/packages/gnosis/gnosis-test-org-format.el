;;; gnosis-test-org-format.el --- Org formatting and shuffling -*- lexical-binding: t; -*-

;; Copyright (C) 2026 Free Software Foundation, Inc.

;;; Commentary:
;; `gnosis-org-format-string' formats in one hidden Org buffer, set up
;; once and quietly, and skips Org for plain text; `gnosis-shuffle' is a
;; vector Fisher-Yates with the order of the list version it replaced.

;;; Code:
(require 'ert)
(require 'cl-lib)
(require 'gnosis)

(defconst gnosis-test-org-format--plain
  '("" "What is the immediate treatment?" "Beck's triad. Hypotension, JVD."
    "Ελληνικά and émigré" "line one\nline two\n\n  indented" "3 - 4, (5) 6.7 % ok?")
  "Text Org reads no markup in.")

(defconst gnosis-test-org-format--markup
  '("*bold*" "/italic/ and =code=" "H_2O" "x^2" "\\alpha" "[[https://example.org][link]]"
    "<2026-12-05 Sat>" "| a | b |" "#+title: x" ": fixed" "-----" "a: b" "$x$")
  "Text Org may read markup in.")

(defun gnosis-test-org-format--fresh ()
  "Kill the hidden Org buffer so the next format sets it up again."
  (when-let* ((buffer (get-buffer gnosis--org-format-buffer-name)))
    (kill-buffer buffer)))

(defun gnosis-test-org-format--unfontified (text)
  "TEXT without `fontified', which only jit-lock, not batch, sets."
  (let ((text (copy-sequence text)))
    (remove-text-properties 0 (length text) '(fontified nil) text)
    text))

(ert-deftest gnosis-test-org-format-plain-text-skips-org ()
  "Plain text formats as Org would format it, without Org."
  (let ((gnosis-latex-preview nil))
    (dolist (text gnosis-test-org-format--plain)
      (ert-info (text)
        (should-not (string-match-p gnosis--org-markup-regexp text))
        (should (equal-including-properties
                 (gnosis-test-org-format--unfontified (gnosis-org-format-string text))
                 (gnosis-test-org-format--unfontified
                  (gnosis-image-format-string (gnosis--org-fontify text)))))))
    (dolist (text gnosis-test-org-format--markup)
      (ert-info (text) (should (string-match-p gnosis--org-markup-regexp text))))))

(ert-deftest gnosis-test-org-format-sets-up-org-once-and-quietly ()
  (gnosis-test-org-format--fresh)
  (let ((gnosis-latex-preview nil) (setups 0) loud)
    (cl-letf (((symbol-function 'message)
               (let ((message (symbol-function 'message)))
                 (lambda (format &rest args)
                   (unless (and inhibit-message (null message-log-max))
                     (push (and format (apply #'format-message format args)) loud))
                   (apply message format args)))))
      (let ((org-mode-hook (list (lambda () (cl-incf setups)))))
        (dolist (text gnosis-test-org-format--markup)
          (gnosis-org-format-string text))))
    (should (= setups 1))
    (should-not (seq-some (lambda (text) (and text (string-match-p "Entities" text))) loud))
    (let ((water (gnosis-org-format-string "H_2O")))
      (should (text-property-not-all 0 (length water) 'display nil water)))
    (should (eq 'org-mode (buffer-local-value 'major-mode (get-buffer gnosis--org-format-buffer-name))))))

(ert-deftest gnosis-test-org-format-follows-the-caller ()
  "Each format starts clean, in the caller's directory; a nested one
formats in a buffer of its own."
  (let ((gnosis-latex-preview nil) (default-directory "/tmp/"))
    (gnosis-org-format-string "*first*")
    (with-current-buffer (gnosis--org-format-buffer)
      (should (equal default-directory "/tmp/"))
      (overlay-put (make-overlay (point-min) (point-max)) 'display "stale"))
    (should (equal "/second/" (substring-no-properties (gnosis-org-format-string "/second/"))))
    (with-current-buffer (gnosis--org-format-buffer)
      (should-not (overlays-in (point-min) (point-max)))
      (let ((text (buffer-string)))
        (should (equal "*outer*" (substring-no-properties
                                  (let ((gnosis--org-format-busy t)) (gnosis--org-fontify "*outer*")))))
        (should (equal text (buffer-string)))))))

(defun gnosis-test-org-format--list-shuffle (seq)
  "The list Fisher-Yates `gnosis-shuffle' replaced, swapping through `nth'."
  (cl-loop with len = (length seq)
           for i from len downto 2
           do (let ((j (random i)))
                (cl-rotatef (nth (1- i) seq) (nth j seq)))
           finally return seq))

(ert-deftest gnosis-test-shuffle-keeps-order-and-cells ()
  "The same seed gives the order the list version gave, in SEQ's own cells."
  (let* ((items (number-sequence 1 200))
         (expected (progn (random "gnosis-shuffle")
                          (gnosis-test-org-format--list-shuffle (copy-sequence items))))
         (seq (copy-sequence items))
         (shuffled (progn (random "gnosis-shuffle") (gnosis-shuffle seq))))
    (should (eq shuffled seq))
    (should (equal shuffled expected))
    (should (equal (sort (copy-sequence shuffled) #'<) items))
    (should-not (gnosis-shuffle nil))
    (should (equal (gnosis-shuffle (list 'only)) '(only)))))

(provide 'gnosis-test-org-format)
;;; gnosis-test-org-format.el ends here
