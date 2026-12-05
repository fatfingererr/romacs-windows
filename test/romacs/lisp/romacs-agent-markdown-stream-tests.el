;;; romacs-agent-markdown-stream-tests.el --- Faces of streaming replies  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'cl-lib)
(require 'ert)
(require 'romacs-agent-log-faces)
(require 'romacs-agent-log-tables)
(require 'romacs-treesit-code)

(defun romacs-agent-markdown-stream-tests--whole (text)
  "Return TEXT faced from scratch, with its own hidden code buffers.
A table that has ended is drawn as a grid, as a streaming reply draws it,
unless TEXT defines a link reference: such a reply is read as Markdown
only until it ends.  Its text is sealed, as the transcript holds it."
  (with-current-buffer (generate-new-buffer " *markdown scratch*")
    (unwind-protect
        (let ((inhibit-read-only t))
          (insert (romacs-agent-log--sealed text))
          (romacs-markdown-fontify-region (point-min) (point-max))
          (romacs-markdown-hide-markup (point-min) (point-max))
          (unless (romacs-agent-log-faces--defines-p (point-min) (point-max))
            (romacs-agent-log-tables-draw (point-min) (point-max) t))
          (buffer-string))
      (kill-buffer (current-buffer)))))

(defun romacs-agent-markdown-stream-tests--properties (position text)
  "Return TEXT's properties at POSITION, sorted by name.
A singleton face list compares equal to its sole face."
  (let ((properties (text-properties-at position text)))
    (sort (cl-loop for (key value) on properties by #'cddr
                   collect (cons key (if (and (eq key 'face) (consp value) (null (cdr value)))
                                         (car value)
                                       value)))
          (lambda (a b) (string< (car a) (car b))))))

(defun romacs-agent-markdown-stream-tests--difference (streamed whole)
  "Return the first text or property difference between STREAMED and WHOLE."
  (if (not (string= streamed whole))
      (list :text streamed whole)
    (let ((at 0) (end (length whole)))
      (catch 'difference
        (while (< at end)
          (let ((actual (romacs-agent-markdown-stream-tests--properties at streamed))
                (expected (romacs-agent-markdown-stream-tests--properties at whole)))
            (unless (equal actual expected)
              (throw 'difference (list :position (1+ at) :actual actual :expected expected))))
          (setq at (min (next-property-change at streamed end)
                        (next-property-change at whole end))))
        nil))))

(defun romacs-agent-markdown-stream-tests--check (chunks)
  "Compare each prefix of CHUNKS with scratch, returning the first mismatch."
  (with-current-buffer (generate-new-buffer " *markdown stream*")
    (unwind-protect
        (catch 'difference
          (let ((prefix ""))
            (dolist (chunk chunks)
              (goto-char (point-max))
              (let ((inhibit-read-only t)) (insert (romacs-agent-log--sealed chunk)))
              (setq prefix (concat prefix chunk))
              (romacs-agent-log-faces--reface (point-min) (point-max))
              (let ((difference
                     (or romacs-agent-log-faces--failed
                         (romacs-agent-markdown-stream-tests--difference
                          (buffer-string) (romacs-agent-markdown-stream-tests--whole prefix)))))
                (when difference
                  (throw 'difference (list :bytes (string-bytes prefix) :difference difference))))))
          nil)
      (kill-buffer (current-buffer)))))

(defun romacs-agent-markdown-stream-tests--ascii-chunks (text size)
  "Split ASCII TEXT into chunks of SIZE bytes."
  (should (= (string-bytes text) (length text)))
  (cl-loop for start from 0 below (length text) by size
           collect (substring text start (min (+ start size) (length text)))))

(defun romacs-agent-markdown-stream-tests--check-cases (cases)
  "Check (NAME . CHUNKS) CASES, reporting the first difference in each."
  (let ((differences
         (cl-loop for (name . chunks) in cases
                  for difference = (romacs-agent-markdown-stream-tests--check chunks)
                  when difference collect (cons name difference))))
    (should (null differences))))

(ert-deftest romacs-agent-markdown-stream-fences-match-scratch ()
  "The current renderer matches scratch after every fence chunk."
  (should (romacs-treesit-code-language-p 'rust))
  (should (romacs-treesit-code-language-p 'python))
  (should-not (romacs-treesit-code-language-p 'emacs-lisp))
  (romacs-agent-markdown-stream-tests--check-cases
   (append
    (cl-loop for (name . text) in
             '((rust . "```rust\nfn f() {\n let n = 1;")
               (python . "```python\ndef f():\n return 1")
               (elisp . "```elisp\n(defun f ()\n  \"hi\")")
               (closing-line . "```\nx\n```\n")
               (tilde . "~~~\nx\n~~~")
               (inline-openers . "**b** `c` [d](url)\n\n```\nx"))
             collect (cons name (romacs-agent-markdown-stream-tests--ascii-chunks text 1)))
    '((no-language "```\nx\n" "y\n")
      (list "- item\n  ```elisp\n  (+ 1\n" "   2)\n  ```\n")
      (quote "> ```elisp\n> (+ 1\n" "> 2)\n> ```\n")
      (shell "```sh\nprintf '%s\\n' " "\"$HOME\"\n" "```\n")
      (closes-with-tail "```\nx\n" "```\n\n**tail**\n")
      (later-fence "```rust\nfn f() {}\n" "``" "`\n\n``" "`python\nx = 1\n")
      (open-info-string "```ru" "st" "\nfn f() {}\n")
      (text-in-container "> **before**\n> ```\n> x\n" "> y\n" "> ```\n")
      (literal-fence-marks "````\n\tα `x`\n" "~~~\n```\n" "````\n")
      (multiline-rust-comment "```rust\nfn f() {\n /* old\n" " still old" " */ let x = 1;\n}")
      (multiline-elisp-string "```elisp\n(message \"old\n" "more\n" "end\")\n")
      (closes-at-eof "```\nx\n" "``" "`")
      (whitespace "```elisp\n(+ 1 2)\n" " " "\t" "\n" "\n")))))

;; Lexed again from a line start kept of the block: what reaches over a
;; line (a string, a comment, a definition's name and arguments) with it.
(ert-deftest romacs-agent-markdown-stream-lexical-fences-match-scratch ()
  "A fence coloured lexically matches scratch after every chunk."
  (let ((codes
         '(("elisp" . "(defun f ()\n  \"A (doc\nstring.\"\n  ;; note \"x\n  (message \"a\\\"b\" ?\\n 12))\n\n(defun\n    g (a b)\n  (when a (list b :k 'c)))\n(defvar\n\n  v 3)\n(h)\n(let\n ((x 1)) x)\n")
           ("nix" . "{ pkgs, ... }:\n# it's a note\n{ a = \"x\n y\"; b = 'q';\n  c = 12; }\n")
           ("proto" . "fun f() { /* a\n b */ val s = \"x\" // c\n  return 1 / 2 }\n/\n/ x\n")
           ("diff" . "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n same\n\n+more\n"))))
    (pcase-dolist (`(,language . ,code) codes)
      (should-not (romacs-treesit-code-language-p (romacs-markdown--language language)))
      (dolist (size '(1 4 15 100))
        (let ((difference
               (romacs-agent-markdown-stream-tests--check
                (cons (concat "```" language "\n")
                      (romacs-agent-markdown-stream-tests--ascii-chunks (concat code code "```\n\ntail\n") size)))))
          (should-not (and difference (list language size difference))))))))

(ert-deftest romacs-agent-markdown-stream-earlier-string-faces-change ()
  "The current renderer recolours earlier text when the Python string closes."
  (should (romacs-treesit-code-language-p 'python))
  (let* ((open "```python\ns = \"\"\"old\n")
         (middle "more\n")
         (close "end\"\"\"\nx = 1\n")
         (at (string-search "old" open))
         (before (romacs-agent-markdown-stream-tests--whole open))
         (after (romacs-agent-markdown-stream-tests--whole (concat open middle close))))
    (should-not (equal (get-text-property at 'face before) (get-text-property at 'face after)))
    (should (memq 'font-lock-string-face (ensure-list (get-text-property at 'face after))))
    (romacs-agent-markdown-stream-tests--check-cases
     (list (list 'multiline-python-string open middle close)))))

(ert-deftest romacs-agent-markdown-stream-blocks-match-scratch ()
  "The current renderer matches scratch after every surrounding block chunk."
  (romacs-agent-markdown-stream-tests--check-cases
   '((around-fence "# Heading\n\nA [link][ref].\n\n- item\n\n"
      "```elisp\n(setq n 1)\n" "```\n\n"
      "| h |\n|---|\n" "| cell |\n\n"
      "[ref]:" " /example\n")
     (joins-paragraph "Text with **half\n" "and the rest** and `code" "`.\n")
     (heading-becomes-paragraph "#" "word\n" "continues\n\n```\nx\n")
     (joins-list "Paragraph\n" "1" ". first\n" "   continuation\n\n"
      "```\nx\n" "```\n" "2. next\n"))))

(ert-deftest romacs-agent-markdown-stream-tables-in-a-whole-reply-match-scratch ()
  "A reply with a link definition reads its tables as Markdown, not grids."
  (romacs-agent-markdown-stream-tests--check-cases
   '((rule-after-table "[r]: /u\n\n| h |\n|---|\n| c |\n" "---\n" "\npara\n")
     (row-after-partial-line "[r]: /u\n\n| a | b |\n|---|---|\n| c | d |\n" "#"
      "hashtag | second |\n" "\nText\n"))))

(defconst romacs-agent-markdown-stream-tests--rows
  "Rows:\n\n| a | b |\n|---|---|\n| c | d |\n"
  "A table whose next row has yet to come.")

(ert-deftest romacs-agent-markdown-stream-a-table-split-at-a-row-is-one-grid ()
  "A table streamed up to its next row's start is drawn once, whole."
  (let ((rest " e | f |\n\nAfter\n"))
    (romacs-agent-markdown-stream-tests--check-cases
     (cl-loop for (name . split) in '((pipe . "|") (pipe-space . "| ") (indented . "  |") (unpiped . "e"))
              collect (list name romacs-agent-markdown-stream-tests--rows split
                            (if (eq name 'pipe-space) (string-trim-left rest) rest))))
    (let ((whole (romacs-agent-markdown-stream-tests--whole
                  (concat romacs-agent-markdown-stream-tests--rows "| e | f |\n\nAfter\n"))))
      (should (= 1 (cl-loop for at = 0 then next
                            for next = (next-single-property-change at 'romacs-agent-log-table whole)
                            while next count (get-text-property next 'romacs-agent-log-table whole))))
      ;; Every line a pipe starts is the grid's.
      (should-not (cl-loop for at = (string-match "^ *|" whole) then (string-match "^ *|" whole (1+ at))
                           while at thereis (not (get-text-property at 'romacs-agent-log-table whole))))
      (should (string-match-p "| e +| f +|" whole)))))

(ert-deftest romacs-agent-markdown-stream-a-table-ends-at-a-whole-line ()
  "While a reply streams its table is drawn once a whole line ends it and
text follows: the line it ends at can still grow into a row."
  (pcase-dolist (`(,tail . ,drawn) '(("" . nil) ("|" . nil) ("| " . nil) ("- x" . nil)
                                     ("\n" . nil) ("\n\n" . nil) ("|\n" . t) ("- x\n" . t)
                                     ("\nAfter" . t) ("\n|" . t) ("  \n|" . t)))
    (should (equal (cons tail drawn)
                   (cons tail (and (string-match-p "^\\+-" (romacs-agent-markdown-stream-tests--whole
                                                             (concat romacs-agent-markdown-stream-tests--rows tail)))
                                    t))))))

(ert-deftest romacs-agent-markdown-stream-byte-sizes-match-scratch ()
  "The current renderer matches scratch for both bytewise and larger chunks."
  (let ((text (concat "# Heading\n\n```elisp\n" (make-string 215 ?x)
                      "\n(+ 1 2)\n```\n\n**tail**\n")))
    (romacs-agent-markdown-stream-tests--check-cases
     (cons (cons 1 (romacs-agent-markdown-stream-tests--ascii-chunks
                    "# Head\n\n```\nx\n```\n**tail**\n" 1))
           (cl-loop for size in '(15 100)
                    collect (cons size (romacs-agent-markdown-stream-tests--ascii-chunks text size)))))))

(ert-deftest romacs-agent-markdown-stream-colours-follow-the-construct ()
  "Text that comes can recolour an earlier line, or end what was the body."
  (romacs-agent-markdown-stream-tests--check-cases
   '((js-function-value "```js\nconst fn =\n  (x)" " => x;\n")
     (js-template-and-closer "```js\nconst s = `hello\n`" "``" "\n\nText\n")
     (closer-in-pieces "```rust\nlet a = 1;\n" "`" "`" "`" "\n\nText\n")
     (closed-before-open "```rust\nfn a() {}\n```\n" "```rust\nfn b" "() {}\n" "fn c() {\n" "}\n"))))

(defconst romacs-agent-markdown-stream-tests--code
  '((rust . "use std::fmt;\n\n/// A point.\n#[derive(Debug)]\npub struct Point { x: i32 }\n\nimpl Point {\n    pub fn new(x: i32) -> Self {\n        let s = \"a \\\" b\";\n        /* a\n           comment */\n        match x { 0 => Self { x }, _ => Self { x: s.len() as i32 } }\n    }\n}\n")
    (python . "import os\n\nclass A(Base):\n    \"\"\"Doc\n    string.\"\"\"\n    @property\n    def f(self, x: int = 3) -> str:\n        return f\"{x} of {self.y!r}\"\n\nfor i in range(3):\n    print(i, end='')\n")
    (js . "import { a } from './b.js';\n\nexport const go = async ({ id, ...rest }) => {\n  const text = `one ${id}\n  two`;\n  /* why */\n  return rest.map((x) => x?.y ?? text.match(/a[b/]c/g));\n};\nclass K extends go { #p = 1; get q() { return this.#p; } }\n")
    (bash . "#!/usr/bin/env bash\nset -euo pipefail\nfor f in *.txt; do\n  n=$(wc -l < \"$f\")\n  cat <<'EOF' >> out\nline $f\nEOF\n  if [[ $n -gt 3 ]]; then echo \"${f%.txt}: $n\"; fi\ndone\n"))
  "Code as a reply holds it, by language.")

(ert-deftest romacs-agent-markdown-stream-code-matches-scratch ()
  "Code streamed in small pieces is coloured as if it had come whole."
  (romacs-agent-markdown-stream-tests--check-cases
   (cl-loop for (language . code) in romacs-agent-markdown-stream-tests--code
            append (cl-loop for size in '(4 15 100)
                            collect (cons (cons language size)
                                          (romacs-agent-markdown-stream-tests--ascii-chunks
                                           (format "Text:\n\n```%s\n%s```\n\nAfter.\n" language code) size))))))

;; A reply that defines a link is faced whole at each chunk, its marks
;; hidden from what changed all the same.
(ert-deftest romacs-agent-markdown-stream-hides-a-whole-reply-from-the-first-change ()
  (with-temp-buffer
    (insert "[r]: https://example.org\n\n" (make-string 2000 ?x) "\n\nSome **bold")
    (romacs-agent-log-faces--reface (point-min) (point-max))
    (should romacs-agent-log-faces--whole)
    (let* ((from (point-max)) (began nil)
           (note (lambda (beg &rest _) (push beg began))))
      (goto-char from)
      (insert "** words")
      (advice-add 'romacs-markdown-hide-markup :before note)
      (unwind-protect (romacs-agent-log-faces--reface (point-min) (point-max))
        (advice-remove 'romacs-markdown-hide-markup note))
      (should-not romacs-agent-log-faces--failed)
      ;; From the delimiter that now opens, not the reply's start.
      (should (= (car began) (save-excursion (goto-char from) (search-backward "**") (point))))
      (let ((streamed (buffer-string)))
        (romacs-markdown-fontify-region (point-min) (point-max) nil t)
        (should (equal-including-properties streamed (buffer-string)))))))

(provide 'romacs-agent-markdown-stream-tests)
;;; romacs-agent-markdown-stream-tests.el ends here
