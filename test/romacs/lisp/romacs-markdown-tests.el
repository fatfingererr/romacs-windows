;;; romacs-markdown-tests.el --- Markdown parsed in Rust -*- lexical-binding: t; -*-
(require 'ert)
(require 'cl-lib)
(require 'romacs-markdown)

(defun romacs-markdown-tests--face-at (needle &optional offset)
  "The `face' at the first NEEDLE in the current buffer, OFFSET chars in."
  (save-excursion
    (goto-char (point-min))
    (search-forward needle)
    (get-text-property (+ (match-beginning 0) (or offset 0)) 'face)))

(defmacro romacs-markdown-tests--with (text &rest body)
  "BODY in a buffer holding TEXT, fontified."
  (declare (indent 1))
  `(with-temp-buffer
     (insert ,text)
     (romacs-markdown-fontify-region (point-min) (point-max))
     ,@body))

(ert-deftest romacs-markdown-faces-elements-innermost-first ()
  (romacs-markdown-tests--with "# Head **bold**\n\nText `code` and [a link](http://x).\n"
    (should (equal (romacs-markdown-tests--face-at "# ") '(romacs-markdown-markup romacs-markdown-heading-1)))
    (should (equal (romacs-markdown-tests--face-at "bold") '(romacs-markdown-strong romacs-markdown-heading-1)))
    (should (equal (romacs-markdown-tests--face-at "**bold")
                   '(romacs-markdown-markup romacs-markdown-strong romacs-markdown-heading-1)))
    (should (eq (romacs-markdown-tests--face-at "code" ) 'romacs-markdown-code))
    (should (eq (romacs-markdown-tests--face-at "a link") 'romacs-markdown-link))
    (should (equal (romacs-markdown-tests--face-at "(http") '(romacs-markdown-url romacs-markdown-link)))
    (should-not (romacs-markdown-tests--face-at "Text"))))

(ert-deftest romacs-markdown-faces-are-silent ()
  (with-temp-buffer
    (insert "*a*\n")
    (set-buffer-modified-p nil)
    (setq buffer-undo-list nil)
    (let ((changes 0))
      (add-hook 'after-change-functions (lambda (&rest _) (setq changes (1+ changes))) nil t)
      (romacs-markdown-fontify-region (point-min) (point-max))
      (should (equal (get-text-property 2 'face) 'romacs-markdown-emphasis))
      (should-not (buffer-modified-p))
      (should-not buffer-undo-list)
      (should (= changes 0)))))

(ert-deftest romacs-markdown-primitive-refuses-noisy-writes ()
  (with-temp-buffer
    (insert "*a*\n")
    (should-error (romacs-markdown--fontify (point-min) (point-max) romacs-markdown-faces))))

(ert-deftest romacs-markdown-faces-only-the-region ()
  (with-temp-buffer
    (insert (propertize "before *x*\n" 'face 'bold) "*in*\n" (propertize "after\n" 'face 'italic))
    (romacs-markdown-fontify-region 12 (- (point-max) 6))
    (should (eq (get-text-property 1 'face) 'bold))
    (should (eq (get-text-property 9 'face) 'bold))
    (should (eq (get-text-property 13 'face) 'romacs-markdown-emphasis))
    (should (eq (get-text-property (- (point-max) 2) 'face) 'italic))))

(ert-deftest romacs-markdown-kinds-follow-the-option ()
  (let ((romacs-markdown-faces '((emphasis . underline) (markup . nil))))
    (romacs-markdown-tests--with "*a* **b**\n"
      (should (eq (romacs-markdown-tests--face-at "a") 'underline))
      ;; Unfaced markup takes its element's face.
      (should (eq (romacs-markdown-tests--face-at "*a") 'underline))
      (should-not (romacs-markdown-tests--face-at "b")))))

(ert-deftest romacs-markdown-refaces-a-stream-from-its-last-blocks ()
  "Text arriving chunk by chunk, faced after each from where it changed,
ends faced as the whole would be, and earlier blocks are not rewritten."
  (let* ((text "# Plan\n\nIntro *x*.\n\n1. one\n2. two `c`\n\n```rust\nfn f() {}\n```\n\n| a | b |\n|---|---|\n| c | d |\n")
         (whole (romacs-markdown-string text)))
    (with-temp-buffer
      (let ((at 0) (starts nil))
        (while (< at (length text))
          (let ((chunk (substring text at (min (length text) (+ at 7)))))
            (goto-char (point-max))
            (let ((from (point)))
              (insert chunk)
              (push (romacs-markdown-fontify-region (point-min) (point-max) from) starts))
            (setq at (+ at (length chunk)))))
        (should (equal-including-properties (buffer-string) whole))
        ;; The heading's block was left alone once later blocks arrived.
        (should (> (car starts) 1))))))

(ert-deftest romacs-markdown-from-may-be-a-marker ()
  ;; FROM as a marker refaces from its block, as its position does.
  (with-temp-buffer
    (insert "# One\n\nTwo.\n\nThree.\n")
    (romacs-markdown-fontify-region (point-min) (point-max))
    (let ((from (copy-marker (point-max))))
      (goto-char (point-max))
      (insert "\nFour *x*.\n")
      (should (> (romacs-markdown-fontify-region (point-min) (point-max) from) 1)))))

(ert-deftest romacs-markdown-code-without-a-grammar-is-lexed ()
  ;; Lisp and a diff have no grammar here: coloured by their lexical
  ;; classes, no major mode run for them.
  (let ((after-change-major-mode-hook (list (lambda () (error "A major mode ran")))))
    (romacs-markdown-tests--with "```elisp\n(message \"hi\") ; c\n```\n\n```diff\n-old\n+new\n```\n"
      (should (memq 'font-lock-string-face (ensure-list (romacs-markdown-tests--face-at "\"hi"))))
      (should (memq 'font-lock-comment-face (ensure-list (romacs-markdown-tests--face-at "; c"))))
      (should (memq 'romacs-lexical-head (ensure-list (romacs-markdown-tests--face-at "message"))))
      (should (memq 'romacs-lexical-added-sign (ensure-list (romacs-markdown-tests--face-at "+new"))))
      (should (memq 'romacs-lexical-added (ensure-list (romacs-markdown-tests--face-at "new\n```"))))
      (should (memq 'romacs-lexical-removed (ensure-list (romacs-markdown-tests--face-at "old")))))))

(ert-deftest romacs-markdown-front-matter-in-a-document-region ()
  (with-temp-buffer
    (insert "Earlier reply.\n")
    (let ((beg (point)))
      (insert "---\nname: example\n---\n# Title\n")
      (romacs-markdown-fontify-region beg (point-max))
      (should-not (memq 'romacs-markdown-heading-2
                        (ensure-list (get-text-property (+ beg 4) 'face))))
      (should (equal (mapcar #'car (romacs-markdown-blocks beg (point-max))) '(heading))))))

(ert-deftest romacs-markdown-blocks-describe-structure ()
  (with-temp-buffer
    (insert "# T\n\n```py\nx = 1\n```\n\n- a\n  1. b\n\n| h |\n|---|\n")
    (let ((blocks (romacs-markdown-blocks (point-min) (point-max))))
      (should (equal (mapcar #'car blocks) '(heading code item item table)))
      (let ((heading (nth 0 blocks)) (code (nth 1 blocks)) (inner (nth 3 blocks)))
        (should (equal (plist-get (nthcdr 3 heading) :level) 1))
        (should (equal (plist-get (nthcdr 3 code) :language) "py"))
        (let ((body (plist-get (nthcdr 3 code) :body)))
          (should (equal (buffer-substring (car body) (cdr body)) "x = 1\n")))
        (should (equal (plist-get (nthcdr 3 inner) :depth) 1))
        (should (eq (plist-get (nthcdr 3 inner) :ordered) t))))))

(ert-deftest romacs-markdown-positions-count-characters ()
  "Positions are characters, whatever the text's bytes."
  (romacs-markdown-tests--with "é ü *ö* `ß`\n"
    (should (eq (get-text-property 6 'face) 'romacs-markdown-emphasis))
    (should (eq (get-text-property 10 'face) 'romacs-markdown-code))))

(ert-deftest romacs-markdown-string-copies ()
  (let* ((text "**s**")
         (out (romacs-markdown-string text)))
    (should (equal out text))
    (should-not (text-properties-at 0 text))
    (should (equal (get-text-property 2 'face out) 'romacs-markdown-strong))))

(defun romacs-markdown-tests--properties (beg end &optional object)
  "Return the full text property alist at each character in BEG..END of OBJECT."
  (cl-loop for pos from beg below end
           collect (sort (cl-loop for (key value) on (text-properties-at pos object) by #'cddr
                                  collect (cons key value))
                         (lambda (a b) (string< (symbol-name (car a)) (symbol-name (car b)))))))

(defun romacs-markdown-tests--assert-hide (changes &optional beg end)
  "Check that hiding in BEG..END changes only the listed invisibility ranges.
Each entry in CHANGES is (START END VALUE), with nil to remove invisibility."
  (let* ((start (point-min)) (limit (point-max))
         (expected (buffer-substring start limit)))
    (pcase-dolist (`(,from ,to ,value) changes)
      (if value
          (put-text-property (- from start) (- to start) 'invisible value expected)
        (remove-text-properties (- from start) (- to start) '(invisible nil) expected)))
    (romacs-markdown-hide-markup (or beg start) (or end limit))
    (should (equal (buffer-substring-no-properties (point-min) (point-max)) expected))
    (should (equal (romacs-markdown-tests--properties (point-min) (point-max))
                   (romacs-markdown-tests--properties 0 (length expected) expected)))))

(ert-deftest romacs-markdown-hide-markup-repeating-is-idempotent ()
  (romacs-markdown-tests--with "**bold**"
    (add-text-properties 1 9 '(help-echo "bold text" mouse-face highlight))
    (romacs-markdown-tests--assert-hide
     '((1 3 romacs-markdown-markup) (7 9 romacs-markdown-markup)))
    (romacs-markdown-tests--assert-hide nil)
    (put-text-property 1 2 'test-tag 'added-after-hide)
    (romacs-markdown-tests--assert-hide nil)))

(ert-deftest romacs-markdown-hide-markup-shows-a-delimiter-after-edit ()
  (romacs-markdown-tests--with "**bold**"
    (romacs-markdown-tests--assert-hide
     '((1 3 romacs-markdown-markup) (7 9 romacs-markdown-markup)))
    (delete-region 1 3)
    (romacs-markdown-fontify-region (point-min) (point-max))
    (should (eq (get-text-property 5 'invisible) 'romacs-markdown-markup))
    (romacs-markdown-tests--assert-hide '((5 7 nil)))))

(ert-deftest romacs-markdown-hide-markup-hides-beside-an-existing-mark ()
  (with-temp-buffer
    (insert (propertize "***" 'face '(romacs-markdown-markup romacs-markdown-strong)))
    (put-text-property 1 3 'invisible 'romacs-markdown-markup)
    (romacs-markdown-tests--assert-hide '((3 4 romacs-markdown-markup)))))

(ert-deftest romacs-markdown-hide-markup-keeps-part-of-a-hidden-run ()
  (with-temp-buffer
    (insert (propertize "**x__\n" 'face '(romacs-markdown-markup romacs-markdown-strong)
                       'invisible 'romacs-markdown-markup))
    (romacs-markdown-tests--assert-hide '((3 4 nil) (6 7 nil)))))

(ert-deftest romacs-markdown-hide-markup-hides-nested-delimiters ()
  (romacs-markdown-tests--with "# Head *soft*\n\n**bold `code`**"
    (romacs-markdown-tests--assert-hide
     '((1 3 romacs-markdown-markup) (8 9 romacs-markdown-markup) (13 14 romacs-markdown-markup)
       (16 18 romacs-markdown-markup) (23 24 romacs-markdown-markup) (28 31 romacs-markdown-markup)))))

(ert-deftest romacs-markdown-hide-markup-preserves-foreign-invisibility ()
  (romacs-markdown-tests--with "**bold**"
    (put-text-property 1 2 'invisible 'fold)
    (put-text-property 3 7 'invisible '(fold romacs-markdown-markup))
    (romacs-markdown-tests--assert-hide
     '((2 3 romacs-markdown-markup) (7 9 romacs-markdown-markup)))))

(ert-deftest romacs-markdown-hide-markup-clears-invisibility-without-a-markup-face ()
  (with-temp-buffer
    (insert (propertize "**" 'invisible 'romacs-markdown-markup 'help-echo "old markup")
            (propertize "__" 'invisible 'romacs-markdown-markup 'face 'bold))
    (romacs-markdown-tests--assert-hide '((1 5 nil)))))

(ert-deftest romacs-markdown-hide-markup-clips-to-bounds-inside-a-hidden-run ()
  (with-temp-buffer
    (insert (propertize "****" 'invisible 'romacs-markdown-markup 'face 'bold))
    (romacs-markdown-tests--assert-hide '((2 4 nil)) 2 4)))

(ert-deftest romacs-markdown-hide-markup-includes-whitespace-within-a-mark ()
  (with-temp-buffer
    (insert (propertize "x* \t_ -~= #`y\nz" 'face '(romacs-markdown-markup romacs-markdown-strong)))
    (romacs-markdown-tests--assert-hide '((2 13 romacs-markdown-markup)))))

(ert-deftest romacs-markdown-hide-markup-works-on-sealed-text ()
  (romacs-markdown-tests--with "*x*"
    (add-text-properties 1 4 '(read-only t front-sticky (read-only) rear-nonsticky t))
    (let ((inhibit-read-only nil))
      (romacs-markdown-tests--assert-hide
       '((1 2 romacs-markdown-markup) (3 4 romacs-markdown-markup))))))

(ert-deftest romacs-markdown-hide-markup-preserves-buffer-edit-state ()
  (dolist (modified '(nil t))
    (with-temp-buffer
      (buffer-enable-undo)
      (insert "*x*")
      (romacs-markdown-fontify-region (point-min) (point-max))
      (set-buffer-modified-p modified)
      (let ((undo (copy-tree buffer-undo-list)) (tick (buffer-chars-modified-tick)))
        (should (consp undo))
        (romacs-markdown-tests--assert-hide
         '((1 2 romacs-markdown-markup) (3 4 romacs-markdown-markup)))
        (should (equal buffer-undo-list undo))
        (should (eq (buffer-modified-p) modified))
        (should (= (buffer-chars-modified-tick) tick))))))

(ert-deftest romacs-markdown-hide-markup-refaces-a-stream ()
  (let* ((text (concat "## Plan *today*\n\n**" (make-string 80 ?x) "**.\n\n"
                       "Then run `make` and **check `results`**.\n\n"
                       "```\n*literal*\n```\n\n"
                       "Next, keep the actual [link](https://example.org) and **bold**.\n\n"
                       "## Review _again_\n\nFinish with ~~less~~."))
         (whole (with-temp-buffer
                  (insert text)
                  (romacs-markdown-fontify-region (point-min) (point-max))
                  (romacs-markdown-hide-markup (point-min) (point-max))
                  (romacs-markdown-tests--properties (point-min) (point-max)))))
    (should (= (length text) (string-bytes text)))
    (with-temp-buffer
      (let ((start (point-min)))
        (cl-loop for offset from 0 below (length text) by 100
                 do (let ((from (point-max)))
                      (goto-char from)
                      (insert (substring text offset (min (+ offset 100) (length text))))
                      (setq start (romacs-markdown-fontify-region start (point-max) (and (> offset 0) from)))
                      (romacs-markdown-hide-markup start (point-max))))
        (should (> start (point-min))))
      (should (equal (buffer-substring-no-properties (point-min) (point-max)) text))
      (should (equal (romacs-markdown-tests--properties (point-min) (point-max)) whole)))))

;; A fence's colours are many runs, none with a mark: the pass over them
;; is most of what a chunk of a streamed fence costs.
(ert-deftest romacs-markdown-hide-markup-passes-over-runs-without-marks ()
  "Only runs with a mark to hide or to show are gone into."
  (with-temp-buffer
    (insert "```\nlet a = f(1);\nlet b = g(2);\n```\n\nSome **bold** words.\n")
    (romacs-markdown-fontify-region (point-min) (point-max))
    (let* ((calls 0)
           (count (lambda (&rest _) (setq calls (1+ calls)))))
      (advice-add 'romacs-markdown--hide-run :before count)
      (unwind-protect (romacs-markdown-hide-markup (point-min) (point-max))
        (advice-remove 'romacs-markdown--hide-run count))
      (should (= calls 2)))))

;; What a chunk of a stream costs is what it changed, not its block.
(defun romacs-markdown-tests--hidden-from (seed chunk)
  "Stream SEED, then CHUNK, as a reply's chunks are faced: where in the
text the pass that hides marks began for CHUNK."
  (with-temp-buffer
    (insert seed)
    (romacs-markdown-fontify-region (point-min) (point-max) nil t)
    (let* ((from (point-max)) (began nil)
           (note (lambda (beg &rest _) (setq began beg))))
      (goto-char from)
      (insert chunk)
      (advice-add 'romacs-markdown-hide-markup :before note)
      (unwind-protect (romacs-markdown-fontify-region (point-min) (point-max) from t)
        (advice-remove 'romacs-markdown-hide-markup note))
      (let ((streamed (buffer-string)))
        (romacs-markdown-fontify-region (point-min) (point-max) nil t)
        (should (equal-including-properties streamed (buffer-string))))
      began)))

(ert-deftest romacs-markdown-hides-from-the-first-change ()
  (dolist (size '(200 20000))
    (let ((words (concat "Some **bold** " (make-string size ?x))))
      ;; Plain growth: nothing before the chunk.
      (should (= (romacs-markdown-tests--hidden-from words " and more") (1+ (length words))))
      ;; A fence's growth likewise.
      (let ((fence (concat "```text\n" (make-string size ?x) "\n")))
        (should (= (romacs-markdown-tests--hidden-from fence "y\n") (1+ (length fence)))))))
  ;; A delimiter that closes: back to the one that opened.
  (should (= (romacs-markdown-tests--hidden-from "Some **bold" "** word") 6))
  ;; A line that makes the one before it a heading.
  (should (= (romacs-markdown-tests--hidden-from "Some *em*\n" "===\n") 1)))

(ert-deftest romacs-markdown-fontify-writes-only-what-differs ()
  (with-temp-buffer
    (insert "# Head *em*\n\nSome **bold** `c` words.\n\n> ```\n> let a;\n> ```\n")
    (with-silent-modifications
      (should (= (cadr (romacs-markdown--fontify (point-min) (point-max) romacs-markdown-faces)) 1))
      (let ((tick (buffer-modified-tick)))
        (should-not (cadr (romacs-markdown--fontify (point-min) (point-max) romacs-markdown-faces)))
        (should (= tick (buffer-modified-tick))))
      ;; One character's face undone: that is the first difference.
      (goto-char (point-min))
      (search-forward "bold")
      (remove-text-properties (1- (point)) (point) '(face nil))
      (should (= (cadr (romacs-markdown--fontify (point-min) (point-max) romacs-markdown-faces))
                 (1- (point)))))))

;; A body its language's colours are in front of is given its own face in
;; one write, however many the colours: a fence coloured whole (a reply
;; read whole for a link definition, Emacs Lisp) pays that at every chunk.
(ert-deftest romacs-markdown-fontify-writes-a-coloured-body-once ()
  (let ((ticks (mapcar
                (lambda (lines)
                  (with-temp-buffer
                    (insert "```elisp\n")
                    (dotimes (_ lines) (insert "(message \"hi\") ; note\n"))
                    (insert "```\n")
                    (with-silent-modifications
                      (romacs-markdown-fontify-region (point-min) (point-max))
                      (let ((tick (buffer-modified-tick)))
                        (romacs-markdown--fontify (point-min) (point-max) romacs-markdown-faces)
                        (- (buffer-modified-tick) tick)))))
                '(4 64))))
    (should (> (car ticks) 0))
    (should (= (car ticks) (cadr ticks)))))

(ert-deftest romacs-markdown-fontify-keeps-a-grown-run-one ()
  "Text in the same faces as the text before it is in the same run."
  (with-temp-buffer
    (insert "> ```\n> let a")
    (romacs-markdown-fontify-region (point-min) (point-max))
    (let ((from (point-max)))
      (goto-char from)
      (insert "bc")
      (romacs-markdown-fontify-region (point-min) (point-max) from)
      (should (consp (get-text-property from 'face)))
      (should (eq (get-text-property (1- from) 'face) (get-text-property from 'face))))))

(defun romacs-markdown-tests--property-writes (body)
  "Count (CHANGED REDUNDANT) property calls BODY makes on the current buffer.
A call is redundant if it changes nothing immediately or if its whole
range ends up with the properties it had before BODY."
  (let* ((buffer (current-buffer)) (start (point-min)) (end (point-max))
         (before (romacs-markdown-tests--properties start end))
         writes)
    (cl-flet ((wrap (write object-index)
                (lambda (beg end &rest args)
                  (if (and (eq (current-buffer) buffer)
                           (memq (nth object-index args) (list nil buffer)))
                      (let ((old (romacs-markdown-tests--properties beg end)))
                        (prog1 (apply write beg end args)
                          (push (list (- beg start) (- end start)
                                      (not (equal old (romacs-markdown-tests--properties beg end))))
                                writes)))
                    (apply write beg end args)))))
      (cl-letf (((symbol-function 'put-text-property) (wrap (symbol-function 'put-text-property) 2))
                ((symbol-function 'remove-text-properties) (wrap (symbol-function 'remove-text-properties) 1))
                ((symbol-function 'add-text-properties) (wrap (symbol-function 'add-text-properties) 1))
                ((symbol-function 'set-text-properties) (wrap (symbol-function 'set-text-properties) 1)))
        (funcall body)))
    (let* ((after (romacs-markdown-tests--properties start end))
           (changed (cl-loop for (from to differs) in writes
                             count (and differs (not (equal (cl-subseq before from to)
                                                            (cl-subseq after from to)))))))
      (list changed (- (length writes) changed)))))

(ert-deftest romacs-markdown-hide-markup-write-counter-control ()
  (with-temp-buffer
    (insert "abcde")
    (put-text-property 2 3 'invisible 'fold)
    (should (equal (romacs-markdown-tests--property-writes
                    (lambda ()
                      (put-text-property 1 2 'invisible 'fold)
                      (remove-text-properties 2 3 '(invisible nil))
                      (add-text-properties 3 4 '(invisible fold))
                      (set-text-properties 4 5 '(invisible fold))
                      (put-text-property 1 2 'invisible 'fold)
                      (put-text-property 5 6 'invisible 'fold)
                      (remove-text-properties 5 6 '(invisible nil))))
                   '(4 3)))))

(defun romacs-markdown-tests--hide-write-cost (old new)
  "Count hide's property calls with OLD hidden and NEW visible delimiters."
  (with-temp-buffer
    (insert "Paragraph: " (apply #'concat (make-list (/ old 2) "**old** ")))
    (romacs-markdown-fontify-region (point-min) (point-max))
    (romacs-markdown-hide-markup (point-min) (point-max))
    (goto-char (point-max))
    (insert (apply #'concat (make-list (/ new 2) "*new* ")))
    (romacs-markdown-fontify-region (point-min) (point-max))
    (romacs-markdown-tests--property-writes
     (lambda () (romacs-markdown-hide-markup (point-min) (point-max))))))

(ert-deftest romacs-markdown-hide-markup-writes-only-for-new-marks ()
  (let ((counts (cl-loop for old in '(0 4 32)
                         append (cl-loop for new in '(0 2 4)
                                         collect (cons (list old new)
                                                       (romacs-markdown-tests--hide-write-cost old new))))))
    (ert-info ((format "((OLD NEW) CHANGED REDUNDANT) = %S" counts))
      (pcase-dolist (`((,old ,new) ,changed ,redundant) counts)
        (ert-info ((format "%d old and %d new marks" old new))
          (should (= redundant 0))
          (should (<= (min new 1) changed new)))))))

(ert-deftest romacs-markdown-hide-markup-ticks-when-a-value-changes ()
  "A call that changes a property counts as a modification, one that
changes none need not; the text's own tick never moves."
  (with-temp-buffer
    (insert "Some **bold** and words")
    (romacs-markdown-fontify-region (point-min) (point-max))
    (let ((chars (buffer-chars-modified-tick)) (tick (buffer-modified-tick)))
      (romacs-markdown-hide-markup (point-min) (point-max))
      (should (> (buffer-modified-tick) tick))
      (with-silent-modifications (put-text-property 6 8 'face nil))
      (setq tick (buffer-modified-tick))
      (romacs-markdown-hide-markup (point-min) (point-max))
      (should-not (get-text-property 6 'invisible))
      (should (> (buffer-modified-tick) tick))
      (setq tick (buffer-modified-tick))
      (romacs-markdown-hide-markup (point-min) (point-max))
      (should (<= tick (buffer-modified-tick)))
      (should (= (buffer-chars-modified-tick) chars)))))

(provide 'romacs-markdown-tests)
;;; romacs-markdown-tests.el ends here
