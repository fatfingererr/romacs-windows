;;; romacs-markdown-code-tests.el --- A Markdown code block as code -*- lexical-binding: t; -*-
(require 'ert)
(require 'cl-lib)
(require 'romacs-markdown-mode)

(defmacro romacs-markdown-code-tests--with (text &rest body)
  "BODY in a `romacs-markdown-mode' buffer holding TEXT, undo on, point
after the first `|' in TEXT, which is taken out."
  (declare (indent 1))
  `(let ((buffer (generate-new-buffer "romacs-markdown-code-test.md")))
     (unwind-protect
         (with-current-buffer buffer
           (buffer-enable-undo)
           (insert ,text)
           (romacs-markdown-mode)
           (goto-char (point-min))
           (when (search-forward "|" nil t) (delete-char -1))
           ,@body)
       (kill-buffer buffer))))

(defun romacs-markdown-code-tests--code ()
  "The code of the block at point, or nil."
  (when-let* ((code (romacs-markdown-code-at (point))))
    (list (plist-get code :language) (romacs-markdown-code-text code))))

;;; The block at point

(ert-deftest romacs-markdown-code-at-backtick-and-tilde ()
  (romacs-markdown-code-tests--with "Text\n\n```python\nx = |1\n```\n\nafter\n"
    (should (equal (romacs-markdown-code-tests--code) '("python" "x = 1\n"))))
  (romacs-markdown-code-tests--with "~~~elisp\n(f|oo)\n~~~\n"
    (should (equal (romacs-markdown-code-tests--code) '("elisp" "(foo)\n")))))

(ert-deftest romacs-markdown-code-at-holds-its-fences-only ()
  ;; On a fence line it is the block; on the text around it, none.
  (romacs-markdown-code-tests--with "Te|xt\n\n```sh\nmake\n```\n\nafter\n"
    (should-not (romacs-markdown-code-at (point)))
    (search-forward "```s")
    (should (equal (romacs-markdown-code-tests--code) '("sh" "make\n")))
    (search-forward "after")
    (should-not (romacs-markdown-code-at (point))))
  ;; An indented block has no fence, no language: not one.
  (romacs-markdown-code-tests--with "Text\n\n    ind|ented\n"
    (should-not (romacs-markdown-code-at (point)))))

(ert-deftest romacs-markdown-code-at-nested-fences ()
  ;; A longer fence holds a shorter one as its code.
  (romacs-markdown-code-tests--with "````md\n```py\nin|ner\n```\n````\n"
    (should (equal (romacs-markdown-code-tests--code) '("md" "```py\ninner\n```\n")))))

(ert-deftest romacs-markdown-code-at-unclosed-fence ()
  ;; An open fence runs to the end, as it is coloured.
  (romacs-markdown-code-tests--with "Text\n\n```rust\nfn main() {|\n    x\n"
    (should (equal (romacs-markdown-code-tests--code) '("rust" "fn main() {\n    x\n")))))

(ert-deftest romacs-markdown-code-at-in-quote-and-item ()
  ;; The code is read without the quote's or the item's prefix.
  (romacs-markdown-code-tests--with "> ```c\n> int |x;\n> int y;\n>\n> z;\n> ```\n"
    (should (equal (romacs-markdown-code-tests--code) '("c" "int x;\nint y;\n\nz;\n"))))
  (romacs-markdown-code-tests--with "- item\n\n  ```js\n  let |a;\n\n  let b;\n  ```\n"
    (should (equal (romacs-markdown-code-tests--code) '("js" "let a;\n\nlet b;\n")))))

(ert-deftest romacs-markdown-code-at-prefix-from-the-fence ()
  ;; The prefix is the opening fence's, a list marker as spaces: so a
  ;; blank first line or an empty block still has it.
  (romacs-markdown-code-tests--with "> ```py\n>\n> x = |1\n> ```\n"
    (should (equal (romacs-markdown-code-tests--code) '("py" "\nx = 1\n"))))
  (romacs-markdown-code-tests--with "- ```py\n  x = |1\n  ```\n"
    (should (equal (plist-get (romacs-markdown-code-at (point)) :prefix) "  "))
    (should (equal (romacs-markdown-code-tests--code) '("py" "x = 1\n"))))
  (romacs-markdown-code-tests--with "> ```p|y\n> ```\n"
    (should (equal (plist-get (romacs-markdown-code-at (point)) :prefix) "> "))
    (should (equal (romacs-markdown-code-tests--code) '("py" "")))))

(ert-deftest romacs-markdown-code-mode-is-never-a-minor-mode ()
  (should (eq (romacs-markdown-code-mode "read-only") 'fundamental-mode))
  (should (eq (romacs-markdown-code-mode "auto-fill") 'fundamental-mode)))

(defmacro romacs-markdown-code-tests--editing (&rest body)
  "BODY in the edit buffer `romacs-markdown-edit-code' opens; the buffer
killed after, should BODY not close it."
  (declare (indent 0))
  `(let ((edit (save-window-excursion (romacs-markdown-edit-code) (current-buffer))))
     (unwind-protect
         (with-current-buffer edit
           (save-window-excursion ,@body))
       (when (buffer-live-p edit) (kill-buffer edit)))))

(ert-deftest romacs-markdown-code-prefix-round-trips ()
  (dolist (text '("> ```c\n> int x;\n> int y;\n>\n> z;\n> ```\n"
                  "> ```elisp\n > (foo)\n>\n>(bar)\n> ```\n"
                  "- item\n\n  ```py\n  a = 1\n\n  b = 2\n  ```\n"
                  "```py\na = 1\nb = 2\n```\n"))
    (romacs-markdown-code-tests--with text
      (search-forward "```")
      (romacs-markdown-code-tests--editing
        (romacs-markdown-code-finish))
      (should (equal (buffer-string) text)))))

;;; The language's mode

(ert-deftest romacs-markdown-code-mode-by-language ()
  (cl-flet ((ts (language ts plain) (if (treesit-language-available-p language) ts plain)))
    (should (eq (romacs-markdown-code-mode "elisp") 'emacs-lisp-mode))
    (should (eq (romacs-markdown-code-mode "emacs-lisp") 'emacs-lisp-mode))
    (should (eq (romacs-markdown-code-mode "py") (ts 'python 'python-ts-mode 'python-mode)))
    (should (eq (romacs-markdown-code-mode "Python") (ts 'python 'python-ts-mode 'python-mode)))
    (should (eq (romacs-markdown-code-mode "rs") (ts 'rust 'rust-ts-mode 'fundamental-mode)))
    (should (eq (romacs-markdown-code-mode "sh") (ts 'bash 'bash-ts-mode 'sh-mode)))
    (should (eq (romacs-markdown-code-mode "bash") (ts 'bash 'bash-ts-mode 'sh-mode)))
    (should (eq (romacs-markdown-code-mode "js") (ts 'javascript 'js-ts-mode 'js-mode)))
    (should (eq (romacs-markdown-code-mode "ts") (ts 'typescript 'typescript-ts-mode 'fundamental-mode)))
    (should (eq (romacs-markdown-code-mode "no-such-language") 'fundamental-mode))
    (should (eq (romacs-markdown-code-mode nil) 'fundamental-mode))))

(ert-deftest romacs-markdown-code-mode-fallbacks-aliases-and-autoloads ()
  ;; Without the bash grammar, sh and bash fall back to sh-mode, and
  ;; aliases and unloaded autoloaded major modes are accepted while minor
  ;; modes stay fundamental-mode.
  (cl-letf (((symbol-function 'treesit-language-available-p) (lambda (_) nil)))
    (should (eq (romacs-markdown-code-mode "sh") 'sh-mode))
    (should (eq (romacs-markdown-code-mode "bash") 'sh-mode))
    (should (eq (romacs-markdown-code-mode "shell-script") 'shell-script-mode))
    (should (eq (romacs-markdown-code-mode "ruby") 'ruby-mode))
    (should (eq (romacs-markdown-code-mode "read-only") 'fundamental-mode))
    (should (eq (romacs-markdown-code-mode "auto-fill") 'fundamental-mode))
    (should (eq (romacs-markdown-code-mode "whitespace") 'fundamental-mode))))

;;; Editing

(ert-deftest romacs-markdown-code-edit-writes-back ()
  (romacs-markdown-code-tests--with "Text\n\n```elisp\n(foo|)\n```\n"
    (let ((source (current-buffer)))
      (romacs-markdown-code-tests--editing
        (should (eq major-mode 'emacs-lisp-mode))
        (should romacs-markdown-code-edit-mode)
        (should (equal (buffer-string) "(foo)\n"))
        ;; Point where it was in the block.
        (should (looking-at ")"))
        (insert " bar")
        (goto-char (point-max))
        (insert "(baz)")
        (with-current-buffer source (undo-boundary))
        (romacs-markdown-code-finish)
        (should-not (buffer-live-p edit)))
      (should (equal (buffer-string) "Text\n\n```elisp\n(foo bar)\n(baz)\n```\n"))
      ;; One undo in the source takes the edit back.
      (undo-boundary)
      (undo)
      (should (equal (buffer-string) "Text\n\n```elisp\n(foo)\n```\n")))))

(ert-deftest romacs-markdown-code-edit-in-a-quote-keeps-its-prefix ()
  (romacs-markdown-code-tests--with "> ```py\n> a = |1\n>\n> b = 2\n> ```\n"
    (romacs-markdown-code-tests--editing
      (should (equal (buffer-string) "a = 1\n\nb = 2\n"))
      (goto-char (point-max))
      (insert "c = 3\n")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "> ```py\n> a = 1\n>\n> b = 2\n> c = 3\n> ```\n"))))

(ert-deftest romacs-markdown-code-edit-in-a-quote-edge-cases ()
  ;; Emptied, the closing fence stays the quote's.
  (romacs-markdown-code-tests--with "> ```py\n> a = |1\n> ```\n\nafter\n"
    (romacs-markdown-code-tests--editing
      (erase-buffer)
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "> ```py\n> ```\n\nafter\n")))
  ;; Filled from empty, in the quote and in a list item.
  (romacs-markdown-code-tests--with "> ```p|y\n> ```\n"
    (romacs-markdown-code-tests--editing
      (insert "x = 1\n\ny = 2")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "> ```py\n> x = 1\n>\n> y = 2\n> ```\n")))
  (romacs-markdown-code-tests--with "- item\n\n  ```p|y\n  ```\n"
    (romacs-markdown-code-tests--editing
      (insert "x = 1")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "- item\n\n  ```py\n  x = 1\n  ```\n")))
  ;; Point back on its line of code, after the prefix.
  (romacs-markdown-code-tests--with "> ```py\n> a = 1\n> |b = 2\n> ```\n"
    (romacs-markdown-code-tests--editing
      (should (looking-at "b = 2"))
      (romacs-markdown-code-finish))
    (should (looking-at "b = 2"))))

(ert-deftest romacs-markdown-code-edit-narrowed-writes-all ()
  (romacs-markdown-code-tests--with "```sh\none\ntw|o\nthree\n```\n"
    (romacs-markdown-code-tests--editing
      (narrow-to-region (line-beginning-position) (line-end-position))
      (insert "2")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "```sh\none\ntw2o\nthree\n```\n"))))

(ert-deftest romacs-markdown-code-edit-survives-a-major-mode-change ()
  (romacs-markdown-code-tests--with "```\nx = |1\n```\n"
    (romacs-markdown-code-tests--editing
      (should (eq major-mode 'fundamental-mode))
      (python-mode)
      (should romacs-markdown-code-edit-mode)
      (insert "0")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "```\nx = 01\n```\n"))))

(ert-deftest romacs-markdown-code-edit-empty-and-unclosed ()
  ;; An empty block takes code; its closing fence stays on its own line.
  (romacs-markdown-code-tests--with "```sh|\n```\n"
    (romacs-markdown-code-tests--editing
      (should (equal (buffer-string) ""))
      (insert "make")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "```sh\nmake\n```\n")))
  (romacs-markdown-code-tests--with "```p|y"
    (romacs-markdown-code-tests--editing
      (insert "x = 1")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "```py\nx = 1\n")))
  (romacs-markdown-code-tests--with "Text\n\n```py\nx = |1"
    (romacs-markdown-code-tests--editing
      (should (equal (buffer-string) "x = 1"))
      (goto-char (point-max))
      (insert "\ny = 2")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "Text\n\n```py\nx = 1\ny = 2\n"))))

(ert-deftest romacs-markdown-code-edit-abort-and-again ()
  (romacs-markdown-code-tests--with "```sh\nma|ke\n```\n"
    (romacs-markdown-code-tests--editing
      ;; The same block again: the same buffer.
      (should (eq (with-current-buffer (romacs-markdown-code--source-buffer)
                    (save-window-excursion (romacs-markdown-edit-code) (current-buffer)))
                  edit))
      (insert "dropped ")
      (romacs-markdown-code-abort)
      (should-not (buffer-live-p edit)))
    (should (equal (buffer-string) "```sh\nmake\n```\n"))
    (should (equal (key-binding (kbd "C-c '")) #'romacs-markdown-edit-code))))

(ert-deftest romacs-markdown-code-edit-read-only-opens-a-copy ()
  (romacs-markdown-code-tests--with "```sh\nma|ke\n```\n"
    (romacs-markdown-view-mode)
    (romacs-markdown-code-tests--editing
      (should (equal (buffer-string) "make\n"))
      (should-not romacs-markdown-code-edit-mode)
      (should-not romacs-markdown-code--source))))

(ert-deftest romacs-markdown-code-edit-needs-a-block ()
  (romacs-markdown-code-tests--with "Just te|xt\n"
    (should-error (romacs-markdown-edit-code) :type 'user-error)))

(ert-deftest romacs-markdown-code-edit-refuses-deleted-or-changed-block ()
  ;; Deleting the block while its edit buffer is open refuses write-back and
  ;; keeps the edit buffer open without corrupting surrounding Markdown.
  (romacs-markdown-code-tests--with "Before\n\n```elisp\n(fo|o)\n```\n\nAfter\n"
    (let ((source (current-buffer)))
      (romacs-markdown-code-tests--editing
        (insert " bar")
        (with-current-buffer source
          (goto-char (point-min))
          (search-forward "```elisp")
          (delete-region (line-beginning-position) (progn (search-forward "```\n") (point))))
        (should-error (romacs-markdown-code-finish) :type 'user-error)
        (should (buffer-live-p edit))
        (should (equal (with-current-buffer source (buffer-string)) "Before\n\n\nAfter\n")))))
  ;; Modifying the block's body in the source buffer also refuses write-back.
  (romacs-markdown-code-tests--with "```elisp\n(fo|o)\n```\n"
    (let ((source (current-buffer)))
      (romacs-markdown-code-tests--editing
        (insert " bar")
        (with-current-buffer source
          (goto-char (point-min))
          (search-forward "foo")
          (replace-match "baz"))
        (should-error (romacs-markdown-code-finish) :type 'user-error)
        (should (buffer-live-p edit))
        (should (equal (with-current-buffer source (buffer-string)) "```elisp\n(baz)\n```\n")))))
  ;; Removing only the closing fence of the final block also refuses write-back.
  (romacs-markdown-code-tests--with "```elisp\n(fo|o)\n```\n"
    (let ((source (current-buffer)))
      (romacs-markdown-code-tests--editing
        (insert " bar")
        (with-current-buffer source
          (goto-char (point-min))
          (search-forward "\n```\n")
          (delete-region (1+ (match-beginning 0)) (match-end 0)))
        (should-error (romacs-markdown-code-finish) :type 'user-error)
        (should (buffer-live-p edit))
        (should (equal (with-current-buffer source (buffer-string)) "```elisp\n(foo)\n")))))
  ;; Edits outside the block still write back cleanly.
  (romacs-markdown-code-tests--with "Before\n\n```elisp\n(fo|o)\n```\n"
    (let ((source (current-buffer)))
      (romacs-markdown-code-tests--editing
        (insert " bar")
        (with-current-buffer source
          (goto-char (point-min))
          (insert "Header\n\n"))
        (romacs-markdown-code-finish))
      (should (equal (buffer-string) "Header\n\nBefore\n\n```elisp\n(fo baro)\n```\n")))))

(ert-deftest romacs-markdown-code-irregular-quote-prefix ()
  ;; Leading space before `>` is stripped on extraction, preserved on
  ;; write-back and TAB indentation, and maps point accurately.
  (romacs-markdown-code-tests--with "> ```elisp\n > (f|oo)\n> ```\n"
    (should (equal (romacs-markdown-code-tests--code) '("elisp" "(foo)\n")))
    (romacs-markdown-code-tests--editing
      (should (equal (buffer-string) "(foo)\n"))
      (should (looking-at "oo)"))
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "> ```elisp\n > (foo)\n> ```\n"))
    (should (looking-at "oo)"))
    (romacs-markdown-code-tests--editing
      (goto-char (point-min))
      (search-forward "foo")
      (replace-match "bar")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "> ```elisp\n > (bar)\n> ```\n")))
  (romacs-markdown-code-tests--with "> ```elisp\n> (defun f ()\n > |(foo))\n> ```\n"
    (romacs-markdown-indent)
    (should (equal (buffer-string) "> ```elisp\n> (defun f ()\n >   (foo))\n> ```\n"))
    (should (looking-at "(foo))")))
  ;; A quoted fence with extra indentation preserves full language indentation.
  (romacs-markdown-code-tests--with ">  ```python\n>  if True:\n> |pass\n>  ```\n"
    (romacs-markdown-indent)
    (should (equal (buffer-string) ">  ```python\n>  if True:\n>      pass\n>  ```\n"))
    (should (equal (romacs-markdown-code-tests--code) '("python" "if True:\n    pass\n")))))

(ert-deftest romacs-markdown-code-edit-lengthens-fence-on-backticks ()
  ;; Inserting a bare closing fence lengthens both fences on write-back as
  ;; one undoable edit so the block stays intact.
  (romacs-markdown-code-tests--with "```md\nhe|llo\n```\n\nafter\n"
    (let ((source (current-buffer)))
      (romacs-markdown-code-tests--editing
        (goto-char (point-max))
        (insert "```\nmore\n")
        (with-current-buffer source (undo-boundary))
        (romacs-markdown-code-finish))
      (should (equal (buffer-string) "````md\nhello\n```\nmore\n````\n\nafter\n"))
      (goto-char (point-min))
      (search-forward "more")
      (should (equal (romacs-markdown-code-tests--code) '("md" "hello\n```\nmore\n")))
      (undo-boundary)
      (undo)
      (should (equal (buffer-string) "```md\nhello\n```\n\nafter\n"))))
  ;; Same for tilde fences and quoted blocks.
  (romacs-markdown-code-tests--with "> ~~~md\n> a|\n> ~~~\n"
    (romacs-markdown-code-tests--editing
      (goto-char (point-max))
      (insert "~~~\nb\n")
      (romacs-markdown-code-finish))
    (should (equal (buffer-string) "> ~~~~md\n> a\n> ~~~\n> b\n> ~~~~\n"))))

;;; Indenting

(ert-deftest romacs-markdown-code-tab-indents-as-its-language ()
  (romacs-markdown-code-tests--with "```elisp\n(defun f ()\nx|)\n```\n"
    (should (eq (key-binding (kbd "TAB")) #'romacs-markdown-indent))
    (romacs-markdown-indent)
    (should (equal (buffer-string) "```elisp\n(defun f ()\n  x)\n```\n"))
    ;; Point keeps its place in the line's text.
    (should (looking-at ")")))
  ;; In a quote, after its prefix.
  (romacs-markdown-code-tests--with "> ```elisp\n> (let ((a 1))\n> |a)\n> ```\n"
    (romacs-markdown-indent)
    (should (equal (buffer-string) "> ```elisp\n> (let ((a 1))\n>   a)\n> ```\n"))))

(ert-deftest romacs-markdown-code-tab-edge-lines ()
  ;; A blank line in a quoted block gets the quote's prefix and the code's
  ;; indentation, once.
  (romacs-markdown-code-tests--with "> ```elisp\n> (defun f ()\n>|\n>   1)\n> ```\n"
    (romacs-markdown-indent)
    (should (equal (buffer-string) "> ```elisp\n> (defun f ()\n>   \n>   1)\n> ```\n"))
    (romacs-markdown-indent)
    (should (equal (buffer-string) "> ```elisp\n> (defun f ()\n>   \n>   1)\n> ```\n")))
  ;; The new last line of an unclosed block is the block's.
  (romacs-markdown-code-tests--with "```elisp\n(defun f ()\n|"
    (romacs-markdown-indent)
    (should (equal (buffer-string) "```elisp\n(defun f ()\n  ")))
  ;; A block of no language's mode: TAB as anywhere, never shifted twice.
  (let ((text "```\n  foo\nbar\n```\n"))
    (romacs-markdown-code-tests--with text
      (forward-line 2)
      (romacs-markdown-indent)
      (should (equal (buffer-string)
                     (with-temp-buffer (insert text) (text-mode) (goto-char (point-min)) (forward-line 2)
                                       (indent-for-tab-command) (buffer-string)))))))

(ert-deftest romacs-markdown-code-tab-outside-is-unchanged ()
  ;; On a fence line and in text, TAB is `indent-for-tab-command'.
  (let ((text "  Text\n|b\n\n```elisp\n(f)\n```\n"))
    (let ((plain (with-temp-buffer
                   (insert text) (text-mode) (goto-char (point-min))
                   (search-forward "|") (delete-char -1)
                   (indent-for-tab-command)
                   (buffer-string))))
      (romacs-markdown-code-tests--with text
        (romacs-markdown-indent)
        (should (equal (buffer-string) plain))))
    (romacs-markdown-code-tests--with "```elisp\n(f)\n|```\n"
      (romacs-markdown-indent)
      (should (equal (buffer-string) (with-temp-buffer
                                       (insert "```elisp\n(f)\n```\n") (text-mode)
                                       (goto-char (point-min)) (forward-line 2)
                                       (indent-for-tab-command) (buffer-string)))))))

(ert-deftest romacs-markdown-code-tab-in-narrowed-buffer ()
  ;; Narrowed inside a paragraph, TAB falls back without args-out-of-range.
  (romacs-markdown-code-tests--with "First line\nsecond |line\nthird line\n"
    (let ((beg (line-beginning-position)) (end (line-end-position)))
      (narrow-to-region beg end)
      (romacs-markdown-indent)
      (should (= (point-min) beg))
      (should (= (point-max) end))))
  ;; Narrowed to code lines inside a block, TAB still indents as the language.
  (romacs-markdown-code-tests--with "```elisp\n(defun f ()\nx|)\n```\n"
    (let ((beg (save-excursion (goto-char (point-min)) (forward-line 1) (point)))
          (end (save-excursion (end-of-line) (1+ (point)))))
      (narrow-to-region beg end)
      (romacs-markdown-indent)
      (should (equal (buffer-string) "(defun f ()\n  x)\n")))))

(ert-deftest romacs-markdown-code-tab-after-unclosed-quoted-block ()
  ;; A blank line after a quote ends is outside the unclosed block, so TAB
  ;; falls back to ordinary text indentation and never inserts a quote prefix.
  (let* ((text "> ```elisp\n> (defun f ()\n\noutside\n")
         (plain (with-temp-buffer
                  (insert text) (text-mode)
                  (goto-char (point-min)) (forward-line 2)
                  (indent-for-tab-command) (buffer-string))))
    (romacs-markdown-code-tests--with "> ```elisp\n> (defun f ()\n|\noutside\n"
      (romacs-markdown-indent)
      (should (equal (buffer-string) plain))
      (should-not (string-search "\n>\n" (buffer-string)))
      (should-not (string-search "\n>  " (buffer-string))))))

;;; Executing blocks

(defvar org-confirm-babel-evaluate)
(defvar org-babel-default-header-args)

(ert-deftest romacs-markdown-code-execute-elisp-and-rerun ()
  (let ((org-confirm-babel-evaluate nil))
    (romacs-markdown-code-tests--with "```elisp\n(+ 1| 2)\n```\n"
      (should (eq (key-binding (kbd "C-c C-c")) #'romacs-markdown-ctrl-c-ctrl-c))
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (equal (buffer-string) "```elisp\n(+ 1 2)\n```\n\n```results\n3\n```\n"))
      ;; Point stayed in the source block.
      (should (looking-at " 2)"))
      ;; Edit and rerun replaces the next `results' fence.
      (search-backward "1")
      (replace-match "40")
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (equal (buffer-string) "```elisp\n(+ 40 2)\n```\n\n```results\n42\n```\n")))
    ;; A later `results' fence separated by prose is not replaced.
    (romacs-markdown-code-tests--with "```elisp\n(+ |1 1)\n```\n\nProse.\n\n```results\nkeep\n```\n"
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (equal (buffer-string)
                     "```elisp\n(+ 1 1)\n```\n\n```results\n2\n```\n\nProse.\n\n```results\nkeep\n```\n")))
    ;; An indented top-level `results' fence is replaced, not duplicated.
    (romacs-markdown-code-tests--with "```elisp\n(+ |2 3)\n```\n\n  ```results\n  old\n  ```\n"
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (equal (buffer-string) "```elisp\n(+ 2 3)\n```\n\n```results\n5\n```\n")))
    ;; Rerunning before an unclosed quoted `results' fence preserves prose after the quote.
    (romacs-markdown-code-tests--with "> ```elisp\n> (+ |2 3)\n> ```\n>\n> ```results\n> old\nProse after.\n"
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (equal (buffer-string)
                     "> ```elisp\n> (+ 2 3)\n> ```\n>\n> ```results\n> 5\n> ```\nProse after.\n")))
    ;; Output containing a bare closing fence lengthens the `results' fence.
    (romacs-markdown-code-tests--with "```elisp\n(format \"a\\n```\\nb\")|\n```\n"
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (string-search "````results\n" (buffer-string))))))

(ert-deftest romacs-markdown-code-execute-shell-and-rerun ()
  (let ((org-confirm-babel-evaluate nil))
    (romacs-markdown-code-tests--with "```sh\necho |hello\n```\n"
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (equal (buffer-string) "```sh\necho hello\n```\n\n```results\nhello\n```\n"))
      (goto-char (point-min))
      (search-forward "echo hello")
      (replace-match "printf 'one\\ntwo\\n'" t t)
      (romacs-markdown-ctrl-c-ctrl-c)
      (should (equal (buffer-string) "```sh\nprintf 'one\\ntwo\\n'\n```\n\n```results\none\ntwo\n```\n")))))

(ert-deftest romacs-markdown-code-execute-respects-babel-policy ()
  ;; Babel's :eval "never" and `org-confirm-babel-evaluate' are enforced.
  (romacs-markdown-code-tests--with "```elisp\n(error \"should| not run\")\n```\n"
    (let ((org-confirm-babel-evaluate nil)
          (org-babel-default-header-args '((:eval . "never"))))
      (romacs-markdown-ctrl-c-ctrl-c)
      (should-not (string-search "```results" (buffer-string))))
    (cl-letf (((symbol-function 'yes-or-no-p) (lambda (_) nil)))
      (let ((org-confirm-babel-evaluate t))
        (romacs-markdown-ctrl-c-ctrl-c)
        (should-not (string-search "```results" (buffer-string)))))))

(ert-deftest romacs-markdown-code-execute-no-executor-and-dispatch ()
  ;; Unknown language and untagged block give clear user-errors.
  (romacs-markdown-code-tests--with "```no-such-lang\nfoo|\n```\n"
    (let ((err (should-error (romacs-markdown-ctrl-c-ctrl-c) :type 'user-error)))
      (should (string-search "no-such-lang" (error-message-string err)))))
  (romacs-markdown-code-tests--with "```\nfoo|\n```\n"
    (should-error (romacs-markdown-ctrl-c-ctrl-c) :type 'user-error))
  ;; C-c C-c on a table still aligns it.
  (with-temp-buffer
    (insert "| a|bb|\n|-|-|\n|ccc|d|\n")
    (romacs-markdown-mode)
    (goto-char (point-min))
    (romacs-markdown-ctrl-c-ctrl-c)
    (should (equal (buffer-string) "| a   | bb  |\n| --- | --- |\n| ccc | d   |\n")))
  ;; Outside code block and table signals user-error.
  (romacs-markdown-code-tests--with "Plain |text\n"
    (should-error (romacs-markdown-ctrl-c-ctrl-c) :type 'user-error)))

;;; The band

(ert-deftest romacs-markdown-code-block-is-a-band ()
  (should (face-attribute 'romacs-markdown-code-block :extend nil t))
  (should (stringp (face-attribute 'romacs-markdown-code-block :background nil t))))
