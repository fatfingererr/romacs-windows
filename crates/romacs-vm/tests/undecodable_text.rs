//! Text that is not Unicode against pinned GNU: the characters a decoder
//! makes of bytes no Unicode scalar stands for (a lone UTF-16 surrogate, a
//! code above U+10FFFF, GNU's five-byte codes) beside the raw bytes it makes
//! of the rest. A buffer holds each of them, whoever inserts it: a process's
//! default filter or its own, a file, a child's output, a string, a yank, an
//! undo. Where a child answers, it writes the rest of its output once the
//! buffer has the first part. No case prints such a character: the printer is another story.
#[path = "support/gnu_batch.rs"]
mod gnu_batch;
#[path = "support/gnu_lisp.rs"]
mod gnu_lisp;
use gnu_lisp::gnu_lisp;
use std::path::Path;

/// What both sides define: the characters of each class and their UTF-8 form
/// in GNU's internal encoding, bytes of a fixed seed, and a process whose
/// output is one write (at most PIPE_BUF bytes, so one read), its buffer's
/// text, point, mark and read-only flag, and the conditions its filter raised.
const PROLOGUE: &str = r#"(progn
  (setq default-process-coding-system '(utf-8-unix . utf-8-unix) romacs-test-errors nil)
  (setq command-error-function (lambda (e _c _f) (setq romacs-test-errors (cons (car e) romacs-test-errors))))
  (defun romacs-test-text (class)
    (concat "ab" (cdr (assq class '((surrogate . "\xd800") (big . "\x110000") (five . "\x200000") (raw . "\x3fffe9")))) "cé"))
  (defun romacs-test-bytes (seed n)
    (with-temp-buffer
      (set-buffer-multibyte nil)
      (let ((x seed))
        (dotimes (_ n)
          (setq x (logand (+ (* x 1103515245) 12345) #x7fffffff))
          (insert (logand (ash x -16) 255))))
      (buffer-string)))
  (defvar romacs-test-digest nil)
  (defun romacs-test-codes ()
    (if romacs-test-digest
        (list (buffer-size) (md5 (encode-coding-string (buffer-string) 'utf-8-emacs-unix t)))
      (append (buffer-string) nil)))
  (defun romacs-test-write (bytes)
    (let ((coding-system-for-write 'no-conversion)) (write-region bytes nil "bytes" nil 0)))
  (defun romacs-test-wait (p)
    (while (memq (process-status p) '(run open listen connect stop)) (accept-process-output p 1))
    (accept-process-output nil 0.01))
  (defun romacs-test-insert (p s)
    (with-current-buffer (process-buffer p) (goto-char (process-mark p)) (insert s) (set-marker (process-mark p) (point))))
  (defun romacs-test-output (command coding unibyte filter &optional answer)
    (with-temp-buffer
      (setq romacs-test-errors nil)
      (if unibyte (set-buffer-multibyte nil))
      (insert "pre") (goto-char 2)
      (let ((p (make-process :name "undecodable" :buffer (current-buffer) :command (list "sh" "-c" command)
                             :connection-type 'pipe :coding coding :sentinel #'ignore :filter filter)))
        (if answer (let ((tries 5)) (while (and (= (point-max) 4) (> (setq tries (1- tries)) 0)) (accept-process-output p 1)) (process-send-string p "go\n")))
        (romacs-test-wait p)
        (list (romacs-test-codes) (point) (marker-position (process-mark p)) buffer-read-only romacs-test-errors)))))"#;

/// Programs a decoder meets: those whose random bytes decode to a character
/// no Unicode scalar stands for, and Unicode ones and byte ones beside them.
const SYSTEMS: &str = "(nil utf-8 utf-8-unix utf-8-emacs utf-8-auto undecided latin-1 utf-16 utf-16le utf-16be utf-16le-with-signature utf-16be-with-signature euc-jp sjis euc-jis-2004 gbk gb2312 gb18030 big5 big5-hkscs euc-tw euc-kr emacs-mule tibetan-iso-8bit iso-2022-jp raw-text no-conversion)";

/// The symbols of a printed list of symbols.
fn symbols(list: &str) -> Vec<&str> {
    list.trim_matches(|c| c == '(' || c == ')').split_whitespace().collect()
}

/// EXPRESSIONS whose values in Romacs and in pinned GNU differ, each run in
/// a private `default-directory' under a scratch directory NAME.
fn mismatches(name: &str, expressions: &[String]) -> Vec<String> {
    let base = std::env::temp_dir().join(format!("romacs-undecodable-{name}-{}", std::process::id()));
    let source = |index: usize, expression: &str, side: &str| {
        let directory = base.join(format!("{index}-{side}"));
        std::fs::create_dir_all(&directory).unwrap();
        format!("(progn (setq default-directory \"{}/\") (prin1-to-string (condition-case e {expression} (error (list 'signal (car e))))))", directory.display())
    };
    let mut vm = gnu_lisp(&[]);
    vm.eval_source(PROLOGUE).unwrap();
    let answers = gnu_batch::outputs(&expressions.iter().enumerate()
        .map(|(index, expression)| format!("(progn {PROLOGUE} (princ {}))", source(index, expression, "gnu"))).collect::<Vec<_>>());
    let failures = expressions.iter().enumerate().zip(answers).filter_map(|((index, expression), expected)| {
        let actual = vm.eval_source(&source(index, expression, "romacs")).and_then(|v| v.display());
        let expected = format!("{expected:?}");
        let short = |s: &str| s.chars().take(160).collect::<String>();
        (actual.as_deref() != Ok(expected.as_str()))
            .then(|| format!("{expression}\n  GNU    {}\n  Romacs {}", short(&expected), short(&format!("{actual:?}"))))
    }).collect();
    drop(vm);
    remove(&base);
    failures
}

fn remove(base: &Path) {
    std::fs::remove_dir_all(base).unwrap();
}

fn hold(name: &str, expressions: &[String]) {
    let failures = mismatches(name, expressions);
    assert!(failures.is_empty(), "{} of {} differ\n{}", failures.len(), expressions.len(), failures.join("\n"));
}

/// The output of one `cat' of FILE-bytes decoded by CODING, through FILTER.
fn output(bytes: &str, coding: &str, unibyte: bool, filter: &str) -> String {
    format!("(progn (romacs-test-write {bytes}) (romacs-test-output \"cat bytes\" '{coding} {} {filter}))", if unibyte { "t" } else { "nil" })
}

const FILTERS: [&str; 2] = ["nil", "#'romacs-test-insert"];

#[test]
fn process_output_holds_what_its_decoder_makes_of_random_bytes() {
    let mut cases = vec![];
    for coding in symbols(SYSTEMS) {
        for filter in FILTERS {
            for (seed, n) in [(1, 600), (2, 4096), (3, 4096)] {
                cases.push(output(&format!("(romacs-test-bytes {seed} {n})"), coding, false, filter));
            }
        }
    }
    hold("random", &cases);
}

#[test]
fn process_output_holds_each_class_of_character() {
    // UTF-8 of U+110000, of U+1FFFFF, GNU's five bytes, a surrogate's bytes,
    // Latin-1, bytes that end inside a character.
    let mut cases = vec![];
    for bytes in [r"ab\364\220\200\200c\303\251", r"ab\367\277\277\277c", r"ab\370\210\200\200\200c", r"ab\355\240\200c", r"caf\351 na\357ve", r"ab\342\202", r"ab\364\220\200"] {
        for coding in ["nil", "utf-8", "undecided", "utf-8-emacs", "sjis"] {
            for filter in FILTERS {
                cases.push(output(&format!("\"{bytes}\""), coding, false, filter));
            }
        }
    }
    cases.push(output(r#""\0a\330\0\0b""#, "utf-16be", false, "nil"));
    hold("classes", &cases);
}

/// The lead's rehearsal: 64 KiB of seeded bytes, `cat' into a multibyte
/// buffer, by sixteen coding systems; the text compared as its size and
/// digest.
#[test]
fn process_output_holds_the_rehearsal_bytes() {
    let systems = "(utf-8 utf-8-unix utf-8-dos utf-8-emacs emacs-internal gb18030 shift_jis utf-16le latin-1 iso-8859-7 raw-text no-conversion undecided binary prefer-utf-8 us-ascii)";
    let mut cases = vec![];
    for coding in symbols(systems) {
        for filter in FILTERS {
            cases.push(format!("(let ((romacs-test-digest t)) {})", output("(romacs-test-bytes 12345 65536)", coding, false, filter)));
        }
    }
    hold("rehearsal", &cases);
}

/// A character whose bytes two reads carry: the child writes the rest once
/// the buffer has the first part.
#[test]
fn process_output_joins_a_character_split_across_reads() {
    let cases = [
        ("utf-8", r"ab\303", r"\251cd"), ("utf-8", r"ab\364\220", r"\200\200cd"), ("utf-8", r"ab\370\210\200", r"\200\200cd"),
        ("undecided", r"ab\364\220", r"\200\200cd"), ("utf-16be", r"\0a\0", r"b\0c"), ("utf-16be", r"\0a\330", r"\0\0b"),
        ("euc-jp", r"ab\244", r"\242cd"), ("sjis", r"ab\202", r"\240cd"), ("big5", r"ab\244", r"\244cd"), ("euc-kr", r"ab\260", r"\241cd"),
        ("gb18030", r"ab\260", r"\241cd"), ("gbk", r"ab\260", r"\241cd"),
    ].map(|(coding, first, rest)| {
        let command = format!("printf '{}'; read x; printf '{}'", first.replace('\\', "\\\\"), rest.replace('\\', "\\\\"));
        format!("(romacs-test-output \"{command}\" '{coding} nil nil t)")
    });
    hold("split", &cases);
}

/// GNU's setup_process_coding_systems: the default filter of a unibyte
/// buffer takes the output as bytes, whatever the coding system.
#[test]
fn a_unibyte_process_buffer_takes_the_output_as_bytes() {
    let mut cases = vec![];
    for coding in symbols(SYSTEMS) {
        cases.push(output("(romacs-test-bytes 1 600)", coding, true, "nil"));
    }
    hold("unibyte", &cases);
}

/// What a buffer does with TEXT, a string with one such character: each
/// reads or writes it as another caller does.
const CALLERS: &str = r###"
(progn (insert s) (list (romacs-test-codes) (point) (position-bytes (point-max)) (char-after 3) (char-before 4)))
(progn (insert-char (aref s 2) 3) (insert (aref s 2) ?x) (romacs-test-codes))
(progn (insert-before-markers s) (insert-and-inherit s) (romacs-test-codes))
(progn (romacs-test-write (encode-coding-string s 'utf-8-emacs-unix t)) (let ((coding-system-for-read 'utf-8-emacs-unix)) (insert-file-contents "bytes")) (romacs-test-codes))
(progn (insert s) (let ((coding-system-for-write 'utf-8-emacs-unix) (coding-system-for-read 'utf-8-emacs-unix)) (write-region nil nil "bytes" nil 0) (erase-buffer) (insert-file-contents "bytes")) (romacs-test-codes))
(progn (insert s) (let ((coding-system-for-write 'utf-8-emacs-unix)) (write-region nil nil "bytes" nil 0)) (erase-buffer) (insert-file-contents-literally "bytes") (romacs-test-codes))
(progn (romacs-test-write (encode-coding-string s 'utf-8-emacs-unix t)) (let ((coding-system-for-read 'utf-8-emacs-unix)) (call-process "cat" "bytes" t)) (romacs-test-codes))
(let ((coding-system-for-read 'utf-8-emacs-unix) (coding-system-for-write 'utf-8-emacs-unix)) (call-process-region s nil "cat" nil t) (romacs-test-codes))
(progn (insert (string-to-multibyte (encode-coding-string s 'utf-8-emacs-unix t))) (decode-coding-region (point-min) (point-max) 'utf-8-emacs-unix) (romacs-test-codes))
(progn (decode-coding-string (encode-coding-string s 'utf-8-emacs-unix t) 'utf-8-emacs-unix nil (current-buffer)) (romacs-test-codes))
(let ((b (current-buffer))) (insert s) (with-temp-buffer (insert-buffer-substring b) (romacs-test-codes)))
(progn (insert "\"" s "\"") (goto-char 1) (append (read (current-buffer)) nil))
(progn (insert "(setq romacs-test-read \"" s "\")") (eval-buffer) (append romacs-test-read nil))
(progn (princ s (current-buffer)) (romacs-test-codes))
(progn (insert s) (kill-region (point-min) (point-max)) (yank) (list (romacs-test-codes) (append (current-kill 0) nil)))
(progn (buffer-enable-undo) (insert s) (undo-boundary) (delete-region 2 5) (undo-boundary) (primitive-undo 1 buffer-undo-list) (let ((back (romacs-test-codes))) (primitive-undo 2 buffer-undo-list) (list back (romacs-test-codes))))
(progn (insert "axb") (goto-char 1) (search-forward "x") (replace-match (substring s 2 3) t t) (romacs-test-codes))
(progn (insert "axb") (let ((tb (make-char-table 'translation-table))) (aset tb ?x (aref s 2)) (translate-region 1 4 tb)) (romacs-test-codes))
(progn (insert s) (goto-char 1) (list (search-forward (substring s 2 3) nil t) (progn (goto-char 1) (re-search-forward (concat "[" (substring s 2 3) "]") nil t)) (progn (goto-char 1) (search-forward "c" nil t)) (progn (goto-char (point-max)) (re-search-backward (regexp-quote (substring s 1 3)) nil t))))
(progn (insert s) (goto-char 1) (list (skip-chars-forward (concat "ab" (substring s 2 3))) (point)))
(progn (insert s) (upcase-region 1 (point-max)) (romacs-test-codes))
(progn (insert s) (set-buffer-multibyte nil) (let ((bytes (romacs-test-codes)) (at (copy-marker 4))) (set-buffer-multibyte t) (list bytes (romacs-test-codes) (marker-position at))))
(let ((b (current-buffer))) (insert "abc") (with-temp-buffer (insert s) (let ((c (current-buffer))) (with-current-buffer b (replace-buffer-contents c)))) (romacs-test-codes))
(progn (insert s) (transpose-regions 1 2 3 5) (romacs-test-codes))
(let ((b (current-buffer))) (insert s) (with-temp-buffer (insert s) (compare-buffer-substrings b nil nil nil nil nil)))
(progn (insert s) (encode-coding-region 1 (point-max) 'utf-8-emacs-unix) (romacs-test-codes))
(progn (insert s) (list (md5 (current-buffer) nil nil 'utf-8-emacs-unix) (buffer-hash)))
(progn (insert s) (list (current-column) (position-bytes 3) (position-bytes 4) (byte-to-position 4)))
(progn (insert s) (put-text-property 3 4 'face 'bold) (insert s) (list (next-property-change 1) (next-property-change 3) (text-properties-at 2)))
"###;

#[test]
fn a_buffer_holds_each_class_of_character() {
    let mut cases = vec![];
    for class in ["surrogate", "big", "five", "raw"] {
        for caller in CALLERS.lines().filter(|line| !line.is_empty()) {
            cases.push(format!("(with-temp-buffer (let ((s (romacs-test-text '{class}))) {caller}))"));
        }
    }
    hold("callers", &cases);
}
