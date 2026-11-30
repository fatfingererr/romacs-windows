//! `romacs-insert-rows' against `insert' of the same text with the same
//! properties: every state a change leaves, seen by the same Lisp.
use romacs_vm::Vm;

/// `rt-reference' prints rows as `romacs-insert-rows' documents: one string,
/// whose properties are added to it where they go, as an insertion of it keeps them.
const LISP: &str = r##"
(defalias 'rt-cut (lambda (text width ellipsis)
  (if (or (null width) (<= (string-width text) width)) text
    (let* ((e (if (> width (string-width ellipsis)) ellipsis ""))
           (end (- width (if (> (string-width text) (string-width e)) (string-width e) 0))) (i 0) (w 0))
      (while (and (< i (length text)) (<= (+ w (char-width (aref text i))) end))
        (setq w (+ w (char-width (aref text i))) i (1+ i)))
      (concat (substring text 0 i) e)))))
(defalias 'rt-text (lambda (value) (cond ((null value) "") ((integerp value) (number-to-string value)) (t value))))
(defalias 'rt-pad (lambda (text width) (make-string (max 0 (- (or width 0) (string-width text))) ?\s)))
(defalias 'rt-own (lambda (text at length into)
  (let ((from 0))
    (while (< from length)
      (let ((to (min length (or (next-property-change from text) length))) (plist (text-properties-at from text)) pairs)
        (while plist (setq pairs (cons (list (car plist) (car (cdr plist))) pairs) plist (cdr (cdr plist))))
        (mapc (lambda (pair) (add-text-properties (+ at from) (+ at to) pair into)) pairs)
        (setq from to))))))
(defalias 'rt-reference (lambda (rows columns &optional properties start count ellipsis)
  (let* ((rows (append rows nil)) (rows (nthcdr (or start 0) rows)) (rows (if count (take count rows) rows)) (ellipsis (or ellipsis ""))
         (text "") marks)
    (mapc (lambda (row)
      (let ((line (length text)) (sep ""))
        (mapc (lambda (column)
          (let* ((value (rt-text (elt row (aref column 0)))) (cut (substring-no-properties (rt-cut value (aref column 1) ellipsis)))
                 (pad (rt-pad cut (aref column 1))) (right (eq (aref column 2) 'right))
                 (own (- (length cut) (if (equal cut (substring-no-properties value)) 0 (if (> (aref column 1) (string-width ellipsis)) (length ellipsis) 0))))
                 (at (+ (length text) (length sep) (if right (length pad) 0))))
            (setq text (concat text sep (if right pad "") cut (if right "" pad)) sep " "
                  marks (cons (list 'cell value at own (length cut) (aref column 3)) marks))))
          columns)
        (setq text (concat text "\n") marks (cons (list 'row row line (length text)) marks))))
      rows)
    (mapc (lambda (mark)
      (if (eq (car mark) 'cell)
          (let ((at (nth 2 mark)))
            (rt-own (nth 1 mark) at (nth 3 mark) text)
            (add-text-properties at (+ at (nth 4 mark)) (nth 5 mark) text))
        (mapc (lambda (p) (add-text-properties (nth 2 mark) (nth 3 mark) (list (car p) (cond ((integerp (cdr p)) (elt (nth 1 mark) (cdr p))) ((eq (cdr p) t) (nth 1 mark)) (t (car (cdr p))))) text)) properties)))
      (nreverse marks))
    (insert text)
    (length rows))))
(defvar rt-log nil)
(defvar rt-columns (vector (vector 0 6 'right nil) (vector 1 12 nil '(face bold mouse-face highlight)) (vector 2 nil nil '(help-echo ignore face italic))))
(defvar rt-props '((rt-id . 0) (rt-row . t) (rt-kind . (entry))))
(defvar rt-rows (vector (vector 1 "alpha" "one") (vector 20 "a very long title indeed" nil) (vector 300 "λόγος и слово далеко" "x y")
                        (vector 4 (propertize "own face here" 'face 'underline 'rt-own '(a b)) (concat "p" (propertize "q" 'face 'shadow 'rt-own 2) "r"))
                        (vector 5 "漢字漢字漢字漢字" "漢") (vector "six" "" "")))
(defalias 'rt-plists (lambda () (let ((at (point-min)) out) (while (< at (point-max)) (push (list at (text-properties-at at)) out) (setq at (next-property-change at nil (point-max)))) (nreverse out))))
(defalias 'rt-state (lambda (result)
  (list result (buffer-string) (rt-plists) (point) (point-min) (point-max) (buffer-modified-p) deactivate-mark (nreverse rt-log)
        (if (eq buffer-undo-list t) t (mapcar (lambda (e) (cond ((markerp (car-safe e)) (cons 'marker (cdr e))) ((eq (car-safe e) t) 'first) (t e))) buffer-undo-list))
        (mapcar (lambda (p) (list p (next-single-property-change (point-min) p) (previous-single-property-change (point-max) p))) '(face rt-id rt-own rt-kind help-echo)))))
"##;

/// Each setup of a buffer, with point where the rows go; `(rt-go)' inserts
/// them and gives what the rest observes.
const SETUPS: &[&str] = &[
    "(rt-go)",
    "(progn (insert \"before\\nafter\\n\") (goto-char 8) (rt-go))",
    "(progn (insert \"before\\n\") (put-text-property 1 5 'face 'bold) (put-text-property 3 8 'rt-id 9) (list (rt-go) (progn (goto-char 1) (rt-go))))",
    "(progn (insert (propertize \"abc\" 'face 'bold 'rt-id 1)) (goto-char 2) (rt-go))",
    "(progn (buffer-enable-undo) (insert \"x\") (undo-boundary) (let ((a (rt-go))) (undo-boundary) (list a buffer-undo-list)))",
    "(progn (buffer-enable-undo) (setq buffer-undo-list nil) (set-buffer-modified-p nil) (rt-go))",
    "(progn (insert \"abcd\") (goto-char 3) (let* ((m (copy-marker 3)) (n (copy-marker 3 t)) (k (copy-marker 4)) (o (make-overlay 1 3)) (p (make-overlay 1 3 nil nil t)) (q (make-overlay 3 5 nil t)) (r (make-overlay 3 5)) (e (make-overlay 3 3)) (s (rt-go))) (list s (mapcar 'marker-position (list m n k)) (mapcar (lambda (v) (list (overlay-start v) (overlay-end v))) (list o p q r e)))))",
    "(progn (insert \"abcdefgh\") (narrow-to-region 3 6) (goto-char (point-min)) (list (rt-go) (progn (goto-char (point-max)) (rt-go)) (progn (widen) (buffer-string))))",
    "(progn (rt-hooks) (insert \"ab\") (goto-char 2) (setq rt-log nil) (rt-go))",
    "(progn (rt-hooks) (let ((inhibit-modification-hooks t)) (rt-go)))",
    "(progn (set (make-local-variable 'first-change-hook) (list (lambda () (push 'first rt-log)))) (set-buffer-modified-p nil) (rt-go))",
    "(progn (set (make-local-variable 'after-change-functions) (list (lambda (b e l) (push (list b e l (point)) rt-log)))) (rt-go))",
    "(progn (set (make-local-variable 'before-change-functions) (list (lambda (b e) (error \"boom\")))) (list (condition-case err (rt-go) (error err)) (buffer-string) before-change-functions))",
    "(progn (setq buffer-read-only t) (list (condition-case err (rt-go) (error (car err))) (buffer-string)))",
    "(progn (setq buffer-read-only t) (let ((inhibit-read-only t)) (rt-go)))",
    "(progn (insert (propertize \"ro\" 'read-only t)) (list (condition-case err (rt-go) (error (car err))) (progn (goto-char 2) (condition-case err (rt-go) (error (car err)))) (progn (goto-char 1) (rt-go))))",
    "(progn (insert (propertize \"st\" 'face 'bold 'front-sticky t 'rear-nonsticky nil)) (goto-char 2) (rt-go))",
    "(let ((a (buffer-modified-tick)) (b (buffer-chars-modified-tick))) (insert \"z\") (let ((c (buffer-modified-tick)) (d (buffer-chars-modified-tick))) (setq a (rt-go)) (list a (- (buffer-modified-tick) c) (- (buffer-chars-modified-tick) d))))",
    "(progn (insert \"(a\\n\") (list (rt-go) (parse-partial-sexp (point-min) (point))))",
    "(progn (set (make-local-variable 'before-change-functions) (list (lambda (b e) (garbage-collect)))) (set (make-local-variable 'after-change-functions) (list (lambda (b e l) (garbage-collect)))) (rt-go))",
];

const HELPERS: &str = r##"
(defalias 'rt-display-table (lambda () (put 'display-table 'char-table-extra-slots 18) (make-char-table 'display-table nil)))
(defalias 'rt-hooks (lambda ()
  (set (make-local-variable 'before-change-functions) (list (lambda (b e) (push (list 'before b e (point) (buffer-size) inhibit-modification-hooks) rt-log))))
  (set (make-local-variable 'after-change-functions) (list (lambda (b e l) (push (list 'after b e l (point) (buffer-substring b e)) rt-log))))))
"##;

/// A VM with the reference and the rows, inserted by FUNCTION.
fn session(function: &str) -> Vm {
    let mut vm = Vm::new();
    vm.install_lisp_prelude().unwrap();
    vm.eval_source(LISP).unwrap();
    vm.eval_source(HELPERS).unwrap();
    vm.eval_source(&format!("(defalias 'rt-go (lambda () (rt-state ({function} rt-rows rt-columns rt-props nil nil \"…\"))))")).unwrap();
    vm
}

/// EXPRESSION's value, printed, where FUNCTION inserts the rows.
fn printed(function: &str, expression: &str) -> String {
    session(function).eval_source(&expression).and_then(|v| v.display()).unwrap_or_else(|e| panic!("{expression}: {e}"))
}

#[test]
fn rows_inserted_at_once_leave_what_inserting_their_text_does() {
    let mut failures = vec![];
    for setup in SETUPS {
        let expression = format!("(with-temp-buffer (setq rt-log nil deactivate-mark nil) {setup})");
        let (native, lisp) = (printed("romacs-insert-rows", &expression), printed("rt-reference", &expression));
        if native != lisp { failures.push(format!("{setup}\n  native {native}\n  Lisp   {lisp}")); }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn some_rows_are_inserted_from_a_place() {
    for (start, count) in [("nil", "2"), ("2", "nil"), ("1", "3"), ("5", "9"), ("6", "nil"), ("nil", "0")] {
        let expression = |f: &str| format!("(with-temp-buffer (list ({f} rt-rows rt-columns rt-props {start} {count} \"…\") (buffer-string)))");
        assert_eq!(printed("ignore", &expression("romacs-insert-rows")), printed("ignore", &expression("rt-reference")), "{start} {count}");
    }
}

#[test]
fn rows_go_before_markers_where_asked() {
    let expression = |insert: &str| format!("(with-temp-buffer (insert \"abcd\") (goto-char 3) (let* ((m (copy-marker 3)) (n (copy-marker 3 t)) (k (copy-marker 2)) (o (make-overlay 1 3)) (p (make-overlay 3 5)) (e (make-overlay 3 3))) {insert} (list (buffer-string) (point) (mapcar 'marker-position (list m n k)) (mapcar (lambda (v) (list (overlay-start v) (overlay-end v))) (list o p e)))))");
    assert_eq!(printed("ignore", &expression("(romacs-insert-rows (vector (vector 1 \"x\")) (vector (vector 0 2) (vector 1)) nil nil nil nil t)")),
               printed("ignore", &expression("(insert-before-markers \"1  x\n\")")));
}

#[test]
fn rows_may_be_lists() {
    let expression = |rows: &str| format!("(with-temp-buffer (list (romacs-insert-rows {rows} rt-columns rt-props 1 4) (buffer-string)))");
    assert_eq!(printed("ignore", &expression("(append rt-rows nil)")), printed("ignore", &expression("rt-rows")));
    assert_eq!(printed("ignore", "(with-temp-buffer (list (romacs-insert-rows (list (list 1 \"a\" nil)) rt-columns) (buffer-substring-no-properties 1 (point-max))))"),
               "(1 \"     1 a            \\n\")");
}

#[test]
fn rows_that_take_lisp_end_the_print() {
    for cell in ["'(button)", "\"a\\nb\"", "\"a\\tb\"", "(propertize \"x\" 'display \"y\")", "(propertize \"x\" 'invisible t)",
                 "(string-to-unibyte \"\\300\")", "(propertize \"x\" 'rt-id 3)", "1.5", "[1]"] {
        let expression = format!("(with-temp-buffer (list (romacs-insert-rows (vector (vector 1 \"a\" \"b\") (vector 2 {cell} \"c\") (vector 3 \"d\" \"e\")) rt-columns rt-props) (buffer-size) (point)))");
        assert_eq!(printed("ignore", &expression), "(1 22 23)", "{cell}");
    }
}

#[test]
fn a_change_that_must_be_seen_in_pieces_is_refused() {
    for setup in [
        "(set-buffer-multibyte nil)",
        "(make-indirect-buffer (current-buffer) \"rt-indirect\")",
        "(progn (insert (propertize \"a\" 'insert-behind-hooks (list 'ignore))))",
        "(progn (insert (propertize \"a\" 'insert-in-front-hooks (list 'ignore))) (goto-char 1))",
        "(progn (insert \"ab\") (goto-char 2) (overlay-put (make-overlay 1 2) 'insert-behind-hooks (list 'ignore)))",
        "(setq buffer-display-table (rt-display-table))",
    ] {
        let expression = format!("(with-temp-buffer {setup} (let ((size (buffer-size)) (tick (buffer-modified-tick))) (list (romacs-insert-rows rt-rows rt-columns rt-props) (- (buffer-size) size) (- (buffer-modified-tick) tick))))");
        assert_eq!(printed("ignore", &expression), "(0 0 0)", "{setup}");
    }
}

#[test]
fn bad_arguments_are_refused() {
    for (call, error) in [
        ("(romacs-insert-rows 1 rt-columns)", "wrong-type-argument"),
        ("(romacs-insert-rows (vector 1) rt-columns)", "wrong-type-argument"),
        ("(romacs-insert-rows rt-rows 1)", "wrong-type-argument"),
        ("(romacs-insert-rows rt-rows (vector (vector -1)))", "wrong-type-argument"),
        ("(romacs-insert-rows rt-rows rt-columns '((a . b)))", "wrong-type-argument"),
        ("(romacs-insert-rows rt-rows rt-columns '((rt-id . 0) (rt-id . 1)))", "error"),
        ("(romacs-insert-rows rt-rows rt-columns '((face . 0)))", "error"),
        ("(let ((rows (list (vector 1 \"a\" nil)))) (setcdr rows rows) (romacs-insert-rows rows rt-columns))", "circular-list"),
        ("(let ((row (list 1 \"a\" nil))) (setcdr row row) (romacs-insert-rows (list row) rt-columns))", "circular-list"),
        ("(let ((plist (list 'face 'bold))) (setcdr (cdr plist) plist) (romacs-insert-rows rt-rows (vector (vector 0 nil nil plist))))", "circular-list"),
        ("(let ((props (list '(rt-id . 0)))) (setcdr props props) (romacs-insert-rows rt-rows rt-columns props))", "circular-list"),
        ("(romacs-insert-rows '(1 . 2) rt-columns)", "wrong-type-argument"),
    ] {
        let expression = format!("(with-temp-buffer (list (condition-case err {call} (error (car err))) (buffer-size)))");
        assert_eq!(printed("ignore", &expression), format!("({error} 0)"), "{call}");
    }
}
