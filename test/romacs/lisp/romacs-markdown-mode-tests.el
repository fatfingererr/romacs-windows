;;; romacs-markdown-mode-tests.el --- Editing Markdown -*- lexical-binding: t; -*-
(require 'ert)
(require 'romacs-markdown-mode)

(defmacro romacs-markdown-mode-tests--with (text &rest body)
  "BODY in a `romacs-markdown-mode' buffer holding TEXT, point at its start."
  (declare (indent 1))
  `(let ((buffer (generate-new-buffer "romacs-markdown-mode-test.md")))
     (unwind-protect
         (with-current-buffer buffer
           (insert ,text)
           (romacs-markdown-mode)
           (goto-char (point-min))
           ,@body)
       (kill-buffer buffer))))

(defun romacs-markdown-mode-tests--faces-at (needle)
  "The faces at the first NEEDLE, as a list."
  (save-excursion
    (goto-char (point-min))
    (search-forward needle)
    (ensure-list (get-text-property (match-beginning 0) 'face))))

(ert-deftest romacs-markdown-mode-faces-the-buffer ()
  (romacs-markdown-mode-tests--with "# Title\n\nSome **bold** and `code`.\n\n- item\n"
    (font-lock-ensure)
    (should (memq 'romacs-markdown-heading-1 (romacs-markdown-mode-tests--faces-at "Title")))
    (should (memq 'romacs-markdown-strong (romacs-markdown-mode-tests--faces-at "bold")))
    (should (memq 'romacs-markdown-code (romacs-markdown-mode-tests--faces-at "code`")))
    (should (memq 'romacs-markdown-list-marker (romacs-markdown-mode-tests--faces-at "- item")))))

(ert-deftest romacs-markdown-mode-yaml-front-matter ()
  (romacs-markdown-mode-tests--with
      "---\nname: public-release\ndescription: **release**\n# note\n---\n\n# Public release\n\nSection\n---\n"
    (font-lock-ensure)
    (should-not (memq 'romacs-markdown-heading-2 (romacs-markdown-mode-tests--faces-at "description:")))
    (should-not (memq 'romacs-markdown-strong (romacs-markdown-mode-tests--faces-at "release**")))
    (should (equal (mapcar #'car (romacs-markdown--imenu)) '("Public release" "Section")))
    (outline-next-heading)
    (should (looking-at "# Public release"))))

(ert-deftest romacs-markdown-mode-closer-invalidates-before-outline-reads ()
  (romacs-markdown-mode-tests--with "---\nname: skill\n\n# Note\n\nMore.\n\nStill more.\n\nLast.\n"
    (font-lock-ensure)
    (let ((note (progn (search-forward "# Note") (1- (point)))))
      (put-text-property (point-min) (point-max) 'fontified t)
      (goto-char (point-max))
      (insert "---\n\n# Real\n")
      (set-buffer-modified-p nil)
      (let ((tick (buffer-modified-tick))
            (chars (buffer-chars-modified-tick))
            (undo buffer-undo-list))
        (should (= (car (romacs-markdown--block-at note)) (point-min)))
        (should (> (buffer-modified-tick) tick))
        (should (= (buffer-chars-modified-tick) chars))
        (should (eq buffer-undo-list undo)))
      (should-not (get-text-property note 'fontified))
      (should-not (buffer-modified-p))
      (font-lock-ensure note (1+ note))
      (should-not (memq 'romacs-markdown-heading-1 (romacs-markdown-mode-tests--faces-at "Note"))))))

(ert-deftest romacs-markdown-mode-faces-only-the-blocks-asked-for ()
  (romacs-markdown-mode-tests--with (concat (mapconcat (lambda (i) (format "Para *%d*." i)) (number-sequence 1 200) "\n\n") "\n")
    (let* ((beg (progn (goto-char (point-min)) (search-forward "Para *100*") (match-beginning 0)))
           (bounds (romacs-markdown--font-lock-region beg (1+ beg))))
      (should (eq (car bounds) 'jit-lock-bounds))
      ;; The one block holding the region, not the buffer.
      (should (= (cadr bounds) beg))
      (should (< (- (cddr bounds) (cadr bounds)) 20))
      (should (memq 'romacs-markdown-emphasis (romacs-markdown-mode-tests--faces-at "100*")))
      (should-not (romacs-markdown-mode-tests--faces-at "1*.")))))

(ert-deftest romacs-markdown-mode-heading-edit-keeps-preceding-block-fontified ()
  (romacs-markdown-mode-tests--with "Plain *word*.\n\n## Heading\n\nLast.\n"
    (font-lock-ensure)
    (put-text-property (point-min) (point-max) 'fontified t)
    (search-forward "Heading")
    (insert "s")
    (romacs-markdown--font-lock-region (1- (point)) (point))
    (should (get-text-property (point-min) 'fontified))
    (should (memq 'romacs-markdown-emphasis (romacs-markdown-mode-tests--faces-at "word")))
    (should (memq 'romacs-markdown-heading-2 (romacs-markdown-mode-tests--faces-at "Headings")))))

(ert-deftest romacs-markdown-mode-heading-demotion-keeps-preceding-block-fontified ()
  (romacs-markdown-mode-tests--with "Plain *word*.\n\n## Heading\n\nLast.\n"
    (font-lock-ensure)
    (put-text-property (point-min) (point-max) 'fontified t)
    (search-forward "##")
    (beginning-of-line)
    (insert "x")
    (romacs-markdown--font-lock-region (1- (point)) (point))
    (should-not (romacs-markdown-mode-tests--faces-at "Heading"))
    (should (get-text-property (point-min) 'fontified))
    (should (memq 'romacs-markdown-emphasis (romacs-markdown-mode-tests--faces-at "word")))))

(ert-deftest romacs-markdown-mode-refaces-what-an-edit-reshapes ()
  "An edit that reshapes blocks outside the region asked for leaves them
unfontified, so redisplay asks for them again."
  (romacs-markdown-mode-tests--with "Para one.\n\nPara two.\n\nPara three.\n\nLast *x*.\n"
    (font-lock-ensure)
    (put-text-property (point-min) (point-max) 'fontified t)
    ;; A setext underline: the paragraph above becomes a heading.
    (search-forward "Para two.")
    (insert "\n===")
    (let ((last (save-excursion (search-forward "Last") (match-beginning 0))))
      (romacs-markdown--font-lock-region last (1+ last)))
    (should-not (get-text-property (save-excursion (goto-char (point-min)) (search-forward "two") (point)) 'fontified))
    (font-lock-ensure)
    (should (memq 'romacs-markdown-heading-1 (romacs-markdown-mode-tests--faces-at "Para two")))))

(ert-deftest romacs-markdown-mode-rechecks-the-previous-block-when-a-list-joins ()
  (romacs-markdown-mode-tests--with "1. one\n\n2\n\nLast.\n"
    (font-lock-ensure)
    (put-text-property (point-min) (point-max) 'fontified t)
    (search-forward "2")
    (insert ". two")
    (let ((last (save-excursion (search-forward "Last") (match-beginning 0))))
      (romacs-markdown--font-lock-region last (1+ last)))
    (should-not (get-text-property (point-min) 'fontified))
    (font-lock-ensure)
    (should (memq 'romacs-markdown-list-marker (romacs-markdown-mode-tests--faces-at "2. two")))))

(ert-deftest romacs-markdown-mode-opened-fence-makes-code ()
  (romacs-markdown-mode-tests--with "Intro.\n\n# Below\n\nMore *text*.\n"
    (font-lock-ensure)
    (should (memq 'romacs-markdown-heading-1 (romacs-markdown-mode-tests--faces-at "Below")))
    (insert "```\n")
    (font-lock-ensure)
    (should (equal (romacs-markdown-mode-tests--faces-at "Below") '(romacs-markdown-code-block)))
    (should-not (memq 'romacs-markdown-emphasis (romacs-markdown-mode-tests--faces-at "text*")))))

(ert-deftest romacs-markdown-mode-outline-skips-code ()
  (romacs-markdown-mode-tests--with "# One\n\n```sh\n# not a heading\n```\n\n## Two\n"
    (outline-next-heading)
    (should (looking-at "## Two"))
    (should (= (funcall outline-level) 2))
    (should (equal (mapcar #'car (romacs-markdown--imenu)) '("One" "Two")))))

(ert-deftest romacs-markdown-mode-continues-list-items ()
  (dolist (case '(("- a" . "- a\n- ") ("9. x" . "9. x\n10. ") ("  * [x] done" . "  * [x] done\n  * [ ] ")
                  ("plain" . "plain\n")))
    (romacs-markdown-mode-tests--with (car case)
      (goto-char (point-max))
      (romacs-markdown-insert-item)
      (should (equal (buffer-string) (cdr case))))))

(ert-deftest romacs-markdown-mode-aligns-tables ()
  (romacs-markdown-mode-tests--with "Text\n\n| a | longer |\n|:-|-:|\n| wide cell | b |\n\nAfter\n"
    (search-forward "wide")
    (romacs-markdown-align-table)
    (should (string-match-p (regexp-quote "| a         | longer |\n| :-------- | -----: |\n| wide cell |      b |\n")
                            (buffer-string)))
    (should (string-prefix-p "Text\n\n" (buffer-string)))
    (should (string-suffix-p "\n\nAfter\n" (buffer-string)))
    ;; Point stays in its cell.
    (should (looking-at "wide cell"))))

(ert-deftest romacs-markdown-mode-follows-links ()
  (romacs-markdown-mode-tests--with "See [docs](notes/a.md#top) and [site][s].\n\n[s]: https://example.org\n"
    (let (opened browsed)
      (cl-letf (((symbol-function 'find-file) (lambda (file) (setq opened file)))
                ((symbol-function 'browse-url) (lambda (url) (setq browsed url))))
        (search-forward "docs")
        (romacs-markdown-follow-link)
        (should (equal opened (expand-file-name "notes/a.md" default-directory)))
        (search-forward "site")
        (romacs-markdown-follow-link)
        (should (equal browsed "https://example.org"))))))

(ert-deftest romacs-markdown-mode-follows-references-defined-elsewhere ()
  (romacs-markdown-mode-tests--with "[go][r]\n\nOther.\n\n[r]: https://example.org/r\n"
    (let (browsed)
      (cl-letf (((symbol-function 'browse-url) (lambda (url) (setq browsed url))))
        (search-forward "go")
        (romacs-markdown-follow-link)
        (should (equal browsed "https://example.org/r"))))))

(ert-deftest romacs-markdown-mode-colours-each-block-afresh ()
  "A block with no grammar is lexed from its own start: a string the
block before left open does not run into it."
  (romacs-markdown-mode-tests--with
      "```scheme\n(display \"left open\n```\n\n```scheme\n; a comment\n(define x 1)\n```\n"
    (font-lock-ensure)
    (should (memq 'font-lock-comment-face (romacs-markdown-mode-tests--faces-at "a comment")))
    (should-not (memq 'font-lock-string-face (romacs-markdown-mode-tests--faces-at "define")))))

(ert-deftest romacs-markdown-mode-runs-markdown-mode-hook ()
  (require 'markdown-mode)
  (let* ((ran nil) (hook (lambda () (setq ran t))))
    (add-hook 'markdown-mode-hook hook)
    (unwind-protect
        (romacs-markdown-mode-tests--with "# x\n" (should ran))
      (remove-hook 'markdown-mode-hook hook))
    (should (eq (indirect-function 'markdown-mode) (indirect-function 'romacs-markdown-mode)))))

(ert-deftest romacs-markdown-mode-colours-code-by-language ()
  (romacs-markdown-mode-tests--with "```elisp\n(defun f () nil)\n```\n"
    (font-lock-ensure)
    (let ((faces (romacs-markdown-mode-tests--faces-at "defun")))
      ;; The language's face in front, the block's behind.
      (should (memq 'romacs-markdown-code-block faces))
      (should (memq 'font-lock-keyword-face faces))
      (should (eq (car faces) 'font-lock-keyword-face)))))

(ert-deftest romacs-markdown-mode-colours-code-by-tree-sitter ()
  (skip-unless (romacs-treesit-code-language-p 'rust))
  (romacs-markdown-mode-tests--with "```rust\nfn main() { let x = 1; }\n```\n"
    (font-lock-ensure)
    (let ((faces (romacs-markdown-mode-tests--faces-at "fn main")))
      (should (memq 'romacs-markdown-code-block faces))
      (should (> (length faces) 1))))
  ;; Text in no buffer of its own (a reply rendered as a string) too.
  (let* ((out (romacs-markdown-string "```rs\nfn main() {}\n```\n"))
         (faces (ensure-list (get-text-property (string-match "fn" out) 'face out))))
    (should (memq 'romacs-markdown-code-block faces))
    (should (> (length faces) 1))))

(ert-deftest romacs-markdown-view-mode-is-read-only ()
  (romacs-markdown-mode-tests--with "# Shown\n"
    (romacs-markdown-view-mode)
    (should buffer-read-only)
    (font-lock-ensure)
    (should (memq 'romacs-markdown-heading-1 (romacs-markdown-mode-tests--faces-at "Shown")))))

;;; A key through JIT Lock, as redisplay drives it

(defconst romacs-markdown-mode-tests--document
  "# Title\n\nFirst line of a paragraph\nsecond line with *em*\nthird line.\n\nNext *block* here.\n\n- item one\n- item two\n\nSee [ref].\n\nLast paragraph.\n"
  "Blocks around a paragraph of several lines.")

(defun romacs-markdown-mode-tests--redisplay ()
  "Face the unfontified text as redisplay does, `jit-lock-function' at the
start of each unfontified run, in cycles until none is left.  Return the
calls of the region function."
  (let* ((calls 0)
         (count (lambda (&rest _) (setq calls (1+ calls)))))
    (advice-add 'romacs-markdown--font-lock-region :before count)
    (unwind-protect
        (let (pos (cycles 0))
          ;; A later cycle faces what an earlier one left unfontified
          ;; behind it.
          (while (and (< cycles 10) (text-property-any (point-min) (point-max) 'fontified nil))
            (setq pos (point-min) cycles (1+ cycles))
            (while (setq pos (text-property-any pos (point-max) 'fontified nil))
              (jit-lock-function pos)
              (setq pos (or (next-single-property-change pos 'fontified) (point-max))))))
      (advice-remove 'romacs-markdown--font-lock-region count))
    calls))

(defun romacs-markdown-mode-tests--faces ()
  "The buffer's face runs: (BEG END FACE) for each."
  (let ((pos (point-min)) runs)
    (while (< pos (point-max))
      (let ((next (next-single-property-change pos 'face nil (point-max))))
        (push (list pos next (get-text-property pos 'face)) runs)
        (setq pos next)))
    (nreverse runs)))

(defmacro romacs-markdown-mode-tests--with-jit (text &rest body)
  "BODY in a `romacs-markdown-mode' buffer holding TEXT, faced through JIT
Lock as a session faces it."
  (declare (indent 1))
  `(romacs-markdown-mode-tests--with ,text
     (let ((noninteractive nil)) (font-lock-mode 1))
     (setq-local jit-lock-defer-time nil jit-lock-stealth-time nil jit-lock-context-time 1000)
     (romacs-markdown-mode-tests--redisplay)
     ,@body))

(defun romacs-markdown-mode-tests--fresh-faces (text)
  "TEXT's face runs, faced whole in a buffer of its own."
  (romacs-markdown-mode-tests--with-jit text
    (romacs-markdown-mode-tests--faces)))

(defun romacs-markdown-mode-tests--forced ()
  "The timers set to force another redisplay."
  (seq-filter (lambda (timer) (eq (timer--function timer) #'jit-lock-force-redisplay)) timer-list))

(defun romacs-markdown-mode-tests--edit (needle edit)
  "After NEEDLE in the document, EDIT (a function of no arguments); then
face the text as redisplay does.  Return (CALLS FACES FRESH-FACES FORCED):
FORCED counts the further redisplays it asked for."
  (romacs-markdown-mode-tests--with-jit romacs-markdown-mode-tests--document
    (mapc #'cancel-timer (romacs-markdown-mode-tests--forced))
    (search-forward needle)
    (funcall edit)
    (let ((calls (romacs-markdown-mode-tests--redisplay))
          (forced (length (romacs-markdown-mode-tests--forced))))
      (mapc #'cancel-timer (romacs-markdown-mode-tests--forced))
      (list calls (romacs-markdown-mode-tests--faces)
            (romacs-markdown-mode-tests--fresh-faces (buffer-string)) forced))))

(ert-deftest romacs-markdown-mode-a-letter-faces-its-block-once ()
  "A letter typed in a block faces that block in one region call, asks for
no further redisplay, and leaves the faces a fresh fontify gives."
  (dolist (needle '("second" "third" "First" "Title" "Last" "item one" "Next"))
    (pcase-let ((`(,calls ,faces ,fresh ,forced)
                 (romacs-markdown-mode-tests--edit needle (lambda () (insert "a")))))
      (should (equal (list needle calls forced) (list needle 1 0)))
      (should (equal faces fresh)))))

(ert-deftest romacs-markdown-mode-refacing-earlier-lines-forces-redisplay ()
  "An edit that changes the faces of its block's lines above the text asked
for has redisplay draw them again."
  (pcase-let ((`(,_ ,faces ,fresh ,forced)
               (romacs-markdown-mode-tests--edit "third line." (lambda () (insert "\n===")))))
    (should (> forced 0))
    (should (equal faces fresh))))

(ert-deftest romacs-markdown-mode-reshaping-edits-face-as-fresh ()
  "Edits that reshape blocks around them leave a fresh fontify's faces."
  (dolist (case `(("paragraph" . ,(lambda () (delete-char -1) (insert "x")))
                  ("third line." . ,(lambda () (delete-char 1)))
                  ("third line." . ,(lambda () (insert "\n===")))
                  ("here." . ,(lambda () (insert "\n```")))
                  ("item two" . ,(lambda () (insert "\n- item three")))
                  ("paragraph." . ,(lambda () (insert "\n\n[ref]: https://example.org")))
                  ("Title" . ,(lambda () (delete-region (line-beginning-position) (point))))))
    (pcase-let ((`(,_ ,faces ,fresh . ,_) (romacs-markdown-mode-tests--edit (car case) (cdr case))))
      (should (equal (list (car case) faces) (list (car case) fresh))))))

(defun romacs-markdown-mode-tests--shown ()
  "Current buffer's text with invisible ranges omitted."
  (let ((at (point-min)) (end (point-max)) (out ""))
    (while (< at end)
      (let ((next (next-single-property-change at 'invisible nil end)))
        (unless (invisible-p at)
          (setq out (concat out (buffer-substring-no-properties at next))))
        (setq at next)))
    out))

(ert-deftest romacs-markdown-mode-hides-link-destinations-by-default ()
  (romacs-markdown-mode-tests--with "See **bold** [docs](notes/a.md) and <https://example.org>.\n"
    (font-lock-ensure)
    (should romacs-markdown-link-descriptive)
    (should (equal (romacs-markdown-mode-tests--shown) "See **bold** docs and <https://example.org>.\n"))
    ;; Toggling reveals the literal link immediately without refontifying.
    (romacs-markdown-toggle-link-display)
    (should (equal (romacs-markdown-mode-tests--shown) "See **bold** [docs](notes/a.md) and <https://example.org>.\n"))
    (romacs-markdown-toggle-link-display)
    (should (equal (romacs-markdown-mode-tests--shown) "See **bold** docs and <https://example.org>.\n"))
    ;; Following a descriptive link still resolves its destination.
    (let (opened)
      (cl-letf (((symbol-function 'find-file) (lambda (file) (setq opened file))))
        (goto-char (point-min))
        (search-forward "docs")
        (backward-char 1)
        (romacs-markdown-follow-link)
        (should (equal opened (expand-file-name "notes/a.md" default-directory)))))
    ;; Breaking the link reveals its syntax again.
    (goto-char (point-min))
    (search-forward "a.md)")
    (delete-char -1)
    (font-lock-ensure)
    (should (equal (romacs-markdown-mode-tests--shown) "See **bold** [docs](notes/a.md and <https://example.org>.\n"))))

(ert-deftest romacs-markdown-view-mode-hides-link-destinations-by-default ()
  (romacs-markdown-mode-tests--with "Read [guide](https://example.org).\n"
    (romacs-markdown-view-mode)
    (font-lock-ensure)
    (should (equal (romacs-markdown-mode-tests--shown) "Read guide.\n"))))

(ert-deftest romacs-markdown-mode-link-display-option-updates-open-buffers ()
  (let ((saved (default-value 'romacs-markdown-link-descriptive))
        (b1 (generate-new-buffer "romacs-md-opt-1.md"))
        (b2 (generate-new-buffer "romacs-md-opt-2.md")))
    (unwind-protect
        (progn
          (dolist (b (list b1 b2))
            (with-current-buffer b
              (insert "See [a](https://example.org).\n")
              (romacs-markdown-mode)
              (font-lock-ensure)))
          ;; Toggle b2 locally so it opts out of global changes.
          (with-current-buffer b2 (romacs-markdown-toggle-link-display))
          (setopt romacs-markdown-link-descriptive nil)
          (with-current-buffer b1 (should (equal (romacs-markdown-mode-tests--shown) "See [a](https://example.org).\n")))
          (with-current-buffer b2 (should (equal (romacs-markdown-mode-tests--shown) "See [a](https://example.org).\n")))
          (setopt romacs-markdown-link-descriptive t)
          (with-current-buffer b1 (should (equal (romacs-markdown-mode-tests--shown) "See a.\n")))
          (with-current-buffer b2 (should (equal (romacs-markdown-mode-tests--shown) "See [a](https://example.org).\n"))))
      (setopt romacs-markdown-link-descriptive saved)
      (kill-buffer b1)
      (kill-buffer b2))))

(ert-deftest romacs-markdown-mode-local-option-and-file-local-display ()
  ;; S3: file-local setting applies after mode init, and `setopt-local'
  ;; updates this buffer without warning or touching the default.
  (romacs-markdown-mode-tests--with "<!-- -*- romacs-markdown-link-descriptive: nil; -*- -->\nSee [a](https://example.org).\n"
    (let ((enable-local-variables :safe))
      (hack-local-variables))
    (font-lock-ensure)
    (should-not romacs-markdown-link-descriptive)
    (should (string-search "See [a](https://example.org)." (romacs-markdown-mode-tests--shown)))
    (let (warnings)
      (cl-letf (((symbol-function 'warn) (lambda (fmt &rest args) (push (apply #'format fmt args) warnings))))
        (setopt-local romacs-markdown-link-descriptive t))
      (should-not warnings)
      (should romacs-markdown-link-descriptive)
      (should (default-value 'romacs-markdown-link-descriptive))
      (should (string-search "See a." (romacs-markdown-mode-tests--shown))))))

(ert-deftest romacs-markdown-mode-unfontify-clears-link-invisibility ()
  ;; S4: disabling Font Lock clears `romacs-markdown-link' (so later edits
  ;; cannot leave broken links hidden) while preserving foreign invisibility.
  (romacs-markdown-mode-tests--with-jit "Keep [a](x).\n"
    (add-to-invisibility-spec 'fold)
    (put-text-property 1 5 'invisible 'fold)
    (should (equal (romacs-markdown-mode-tests--shown) " a.\n"))
    (let ((noninteractive nil)) (font-lock-mode -1))
    (should (eq (get-text-property 1 'invisible) 'fold))
    (search-forward "x)")
    (delete-char -1)
    (should (equal (romacs-markdown-mode-tests--shown) " [a](x.\n"))))

(ert-deftest romacs-markdown-mode-narrowed-fontify-hides-clipped-destination ()
  ;; S4: a cold narrowed JIT pass with `font-lock-dont-widen' hides the
  ;; accessible slice of a link destination even when `[` lies before point-min.
  (romacs-markdown-mode-tests--with "See [a](https://example.org).\n"
    (let ((font-lock-dont-widen t)
          (cut (progn (search-forward "(https") (match-beginning 0))))
      (narrow-to-region cut (point-max))
      (font-lock-ensure)
      (should (equal (romacs-markdown-mode-tests--shown) ".\n")))))

(provide 'romacs-markdown-mode-tests)
;;; romacs-markdown-mode-tests.el ends here
