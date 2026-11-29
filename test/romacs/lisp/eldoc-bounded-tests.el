;;; eldoc-bounded-tests.el --- An idle Eldoc query at top level walks nothing and gives way to input  -*- lexical-binding: t -*-

;; Eldoc's idle timer asks `elisp-eldoc-funcall' for the call around point.
;; `elisp--beginning-of-sexp' walks back one sexp at a time: in a list to
;; its start, at top level to `point-min', where only a symbol is a call.
;; So at top level a buffer that does not begin with a symbol needs no
;; walk, whatever its size; the answers are pinned GNU's.  The idle query
;; gives way to arriving input and to C-g
;; (ledger/divergences/LISP-ELDOC-BOUNDED.md).

(require 'ert)
(require 'cl-lib)
(require 'eldoc)
(require 'elisp-mode)

(defun eldoc-bounded-tests--g (x &optional y)
  "Return X and Y."
  (list x y))

(defun eldoc-bounded-tests--f (alpha beta)
  "Call `eldoc-bounded-tests--g' with ALPHA and BETA."
  (eldoc-bounded-tests--g alpha beta))

(defconst eldoc-bounded-tests--small
  ";;; small.el --- a fixture  -*- lexical-binding: t -*-

(defun eldoc-bounded-tests--h (alpha beta)
  \"Doc.\"
  (eldoc-bounded-tests--g alpha (eldoc-bounded-tests--f beta 1)))

;; a comment line at top level
(defvar eldoc-bounded-tests--v 1 \"A variable.\")
"
  "A small Elisp buffer's text.")

(defun eldoc-bounded-tests--answer ()
  "The call at point, its argument's index and its Eldoc string, or nil.
The string is without properties, and its highlighted argument's start
follows it."
  (let ((call (elisp--fnsym-in-current-sexp)) got)
    (elisp-eldoc-funcall (lambda (string &rest _) (setq got string)))
    (and (car call)
         (list (car call) (cadr call) (substring-no-properties got)
               (text-property-any 0 (length got) 'face
                                  'eldoc-highlight-function-argument got)))))

(defun eldoc-bounded-tests--at-bar (text)
  "The answer in an Elisp buffer of TEXT, point at its bar."
  (with-temp-buffer
    (insert text)
    (emacs-lisp-mode)
    (goto-char (point-min))
    (search-forward "|")
    (delete-char -1)
    (eldoc-bounded-tests--answer)))

(defconst eldoc-bounded-tests--cases
  '(;; Inside lists.
    ("(eldoc-bounded-tests--g |" eldoc-bounded-tests--g 1 "(X &optional Y)" 1)
    ("(eldoc-bounded-tests--g alpha |" eldoc-bounded-tests--g 2 "(X &optional Y)" 13)
    ("(eldoc-bounded-tests--f (eldoc-bounded-tests--g 1) |" eldoc-bounded-tests--f 2 "(ALPHA BETA)" 7)
    ("(let ((x (eldoc-bounded-tests--f beta |" eldoc-bounded-tests--f 2 "(ALPHA BETA)" 7)
    ("(eldoc-bounded-tests--g alpha (|eldoc-bounded-tests--f 1))" eldoc-bounded-tests--f 0 "(ALPHA BETA)" nil)
    ("(defvar v 1 |" defvar 3 "(SYMBOL &optional INITVALUE DOCSTRING)" 28)
    ("'(1 2 |")
    ;; Top level, the buffer beginning with no symbol.
    (";; c\n(eldoc-bounded-tests--g 1)\n|")
    ("(eldoc-bounded-tests--g 1)|\n")
    ("|(eldoc-bounded-tests--g 1)")
    (";; c\neldoc-bounded-tests--g 1 |")
    ("  eldoc-bounded-tests--g 1 |")
    ("'eldoc-bounded-tests--g 1 |")
    ("Eval: eldoc-bounded-tests--g |")
    ("|")
    ;; Top level, the buffer beginning with one.
    ("eldoc-bounded-tests--g|" eldoc-bounded-tests--g 0 "(X &optional Y)" nil)
    ("eldoc-bounded-tests|--g 1" eldoc-bounded-tests--g 0 "(X &optional Y)" nil)
    ("eldoc-bounded-tests--g 1 |" eldoc-bounded-tests--g 2 "(X &optional Y)" 13)
    ("eldoc-bounded-tests--g\n(a)\n;; c\n|" eldoc-bounded-tests--g 2 "(X &optional Y)" 13)
    ("eldoc-bounded-tests--no-such 1 |")
    ;; After a stray close paren, where the walk stops at it.
    (";;\n)\neldoc-bounded-tests--g (c) |" eldoc-bounded-tests--g 2 "(X &optional Y)" 13)
    (")eldoc-bounded-tests--g (c) |" eldoc-bounded-tests--g 2 "(X &optional Y)" 13)
    ("eldoc-bounded-tests--g\n)\n(b) (c) |")
    (")\n(eldoc-bounded-tests--g 1 |" eldoc-bounded-tests--g 2 "(X &optional Y)" 13)
    ;; In a list an earlier unclosed paren makes.
    ("(eldoc-bounded-tests--g\n(a)\n(b)\n|" eldoc-bounded-tests--g 3 "(X &optional Y)" nil)
    ;; In a string and in a comment.
    ("(eldoc-bounded-tests--g \"a | b\")")
    ("(eldoc-bounded-tests--g 1) ; c |"))
  "(TEXT-WITH-BAR . ANSWER), as pinned GNU 32.0.50 answers.")

(ert-deftest eldoc-bounded-answers-as-gnu ()
  (dolist (case eldoc-bounded-tests--cases)
    (should (equal (cons (car case) (eldoc-bounded-tests--at-bar (car case))) case))))

(defconst eldoc-bounded-tests--unit
  (concat "(defun eldoc-bounded-tests--k (alpha beta)\n  \"Doc.\"\n"
          "  (eldoc-bounded-tests--g alpha (eldoc-bounded-tests--f beta 1)))\n\n"
          (apply #'concat (make-list 8 ";; 2026-11-28T15:03:24 INFO job=forge stage=syntax result=passed\n"))
          "\n")
  "One unit of a large Elisp buffer: a form and log comment lines.")

(defun eldoc-bounded-tests--calls (characters)
  "Calls to `forward-sexp' a query makes in Elisp of some CHARACTERS.
A pair: at top level near the end, and inside the call before it."
  (with-temp-buffer
    (insert ";;; large.el\n")
    (dotimes (_ (/ characters (length eldoc-bounded-tests--unit)))
      (insert eldoc-bounded-tests--unit))
    (emacs-lisp-mode)
    (let* ((calls 0) (count (lambda (&rest _) (cl-incf calls)))
           (query (lambda ()
                    (setq calls 0)
                    (eldoc-bounded-tests--answer)
                    calls)))
      (advice-add 'forward-sexp :before count)
      (unwind-protect
          (cons (progn (goto-char (point-max)) (funcall query))
                (progn (search-backward " beta 1)") (funcall query)))
        (advice-remove 'forward-sexp count)))))

(ert-deftest eldoc-bounded-top-level-walks-nothing ()
  "At top level no size walks: 10 KB, 90 KB, 1 MB and 50 MB."
  (dolist (characters '(10000 90000 1000000 50000000))
    (let ((calls (eldoc-bounded-tests--calls characters)))
      (should (equal (list characters (car calls)) (list characters 0)))
      (should (<= 1 (cdr calls) 20)))))

(ert-deftest eldoc-bounded-a-far-list-still-answers ()
  "A list that starts far back is a call like any other, as in GNU."
  (should (equal (eldoc-bounded-tests--at-bar
                  (concat "(eldoc-bounded-tests--g " (make-string 150000 ?\s) "|"))
                 '(eldoc-bounded-tests--g 1 "(X &optional Y)" 1))))

(defvar eldoc-bounded-tests--reached nil
  "How far the test's documentation function got: `start' or `end'.")

(defun eldoc-bounded-tests--run (interrupt)
  "Run Eldoc's idle query, its documentation function calling INTERRUPT.
INTERRUPT runs once the function has started, then the function goes on
working, long enough to reach the evaluator's periodic quit poll.
The value is what `eldoc--update' returned or signalled."
  (with-temp-buffer
    (emacs-lisp-mode)
    (insert "(eldoc-bounded-tests--f 1 2)")
    (goto-char 26)
    (eldoc-mode 1)
    (setq-local eldoc-documentation-strategy #'eldoc-documentation-default)
    (setq-local eldoc-documentation-functions
                (list (lambda (_callback &rest _)
                        (setq eldoc-bounded-tests--reached 'start)
                        (funcall interrupt)
                        (dotimes (i 1000000) (eldoc-bounded-tests--g i))
                        (setq eldoc-bounded-tests--reached 'end)
                        nil)))
    (setq eldoc-bounded-tests--reached nil)
    (let ((eldoc--last-request-state nil))
      (list (condition-case nil (progn (eldoc--update) 'returned) (quit 'quit))
            eldoc-bounded-tests--reached
            ;; An unfinished query asks again on the next idle.
            eldoc--last-request-state
            quit-flag))))

(ert-deftest eldoc-bounded-query-gives-way-to-input ()
  ;; Input arriving under `while-no-input' sets `quit-flag' to
  ;; `throw-on-input' (keyboard.c kbd_buffer_store_event): the query ends
  ;; at the next safepoint.
  (should (equal (eldoc-bounded-tests--run (lambda () (setq quit-flag throw-on-input)))
                 '(returned start nil nil)))
  ;; Input already pending: the query does not start.
  (let ((unread-command-events (list ?a)))
    (should (equal (eldoc-bounded-tests--run #'ignore) '(returned nil nil nil)))))

(ert-deftest eldoc-bounded-query-quits ()
  ;; C-g sets `quit-flag': the query ends and the quit goes on to the
  ;; command loop, as GNU's would.
  (should (equal (eldoc-bounded-tests--run (lambda () (setq quit-flag t)))
                 '(quit start nil nil))))

(ert-deftest eldoc-bounded-query-finishes-without-input ()
  (let ((answer (eldoc-bounded-tests--run #'ignore)))
    (should (equal (butlast answer 2) '(returned end)))
    (should (nth 2 answer))))

;;; eldoc-bounded-tests.el ends here
