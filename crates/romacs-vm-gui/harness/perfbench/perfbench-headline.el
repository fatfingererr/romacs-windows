;;; perfbench-headline.el --- headline workloads for both engines  -*- lexical-binding: t -*-

(require 'replace)

(defun perfbench-headline--buffer (file)
  "Read FILE into a fresh buffer, starting at its beginning."
  (with-current-buffer (generate-new-buffer " *perfbench-headline*")
    (insert-file-contents file)
    (buffer-enable-undo)
    (goto-char (point-min))
    (current-buffer)))

(defun perfbench-headline--occur-count (source)
  "Count the distinct source markers kept alive by the Occur buffer."
  (with-current-buffer "*Occur*"
    (let ((seen (make-hash-table :test 'eq))
          (pos (point-min)))
      (while (< pos (point-max))
        (dolist (target (get-text-property pos 'occur-target))
          (dolist (marker (list (car target) (cdr target)))
            (when (eq (marker-buffer marker) source)
              (puthash marker t seen))))
        (setq pos (next-single-property-change pos 'occur-target nil (point-max))))
      (hash-table-count seen))))

(defun perfbench-headline--occur (markers)
  "Leave MARKERS live in the targets of an actual Occur."
  (let* ((source (current-buffer))
         (regexp "^[^\n]")
         (end (save-excursion
                (re-search-forward regexp nil nil (/ markers 2))
                (line-end-position))))
    (save-restriction
      (narrow-to-region (point-min) end)
      (occur regexp 0))
    (let ((count (perfbench-headline--occur-count source)))
      (unless (= count markers)
        (error "Occur retained %d markers, expected %d" count markers)))))

(defun perfbench-headline--edit (command)
  "Run the corpus filter COMMAND and return the new buffer size."
  (goto-char (point-min))
  (pcase command
    ("keep-lines" (keep-lines "[a-z]"))
    ("flush-lines" (flush-lines "^[ \t]*$"))
    (_ (error "Unknown headline filter %S" command)))
  (buffer-size))

(defun perfbench-headline--bulk (file operation markers)
  "Prepare FILE for OPERATION, optionally with MARKERS left by Occur."
  (let* ((buffer (perfbench-headline--buffer file))
         (undo (string-prefix-p "undo " operation))
         (command (if undo (substring operation 5) operation)))
    (with-current-buffer buffer
      (when (> markers 0) (perfbench-headline--occur markers))
      (setq-local buffer-undo-list nil)
      (setq-local undo-limit most-positive-fixnum)
      (setq-local undo-strong-limit most-positive-fixnum)
      (setq-local undo-outer-limit nil)
      (if (not undo)
          (lambda () (with-current-buffer buffer (perfbench-headline--edit command)))
        (let ((original (buffer-size)))
          (perfbench-headline--edit command)
          (undo-boundary)
          (lambda ()
            (with-current-buffer buffer
              (let ((last-command nil)) (undo-only 1))
              (unless (= (buffer-size) original)
                (error "One undo did not restore the original size"))
              (buffer-size))))))))

(defun perfbench-headline--syntax (file operation)
  "Prepare FILE with fresh syntax state for OPERATION at its tail."
  (let ((buffer (perfbench-headline--buffer file)))
    (with-current-buffer buffer
      (emacs-lisp-mode)
      (electric-pair-mode 1)
      (show-paren-mode 1)
      (syntax-ppss-flush-cache (point-min))
      (when (equal operation "key") (goto-char (point-max))))
    (lambda ()
      (with-current-buffer buffer
        (if (equal operation "key")
            (perfbench--key)
          (end-of-buffer)
          (font-lock-ensure (line-beginning-position) (point)))
        (point)))))

(defun perfbench-headline--save (file)
  "Visit FILE normally, replace its first character, save, and return its size."
  (let ((large-file-warning-threshold nil)
        (make-backup-files nil)
        (auto-save-default nil)
        (create-lockfiles nil)
        (enable-local-variables nil))
    (with-current-buffer (find-file-noselect file)
      ;; Visiting a .txt file can set a buffer-local newline policy.
      (let ((require-final-newline nil))
        (goto-char (point-min))
        (delete-char 1)
        (insert "x")
        (save-buffer)
        (buffer-size)))))

(defun perfbench-headline-setup ()
  "Prepare the headline file and return the body selected by the harness."
  (let ((file (getenv "PERFBENCH_FILE"))
        (op (getenv "PERFBENCH_OP")))
    (pcase op
      ((or "key" "end-of-buffer") (perfbench-headline--syntax file op))
      ("save" (lambda () (perfbench-headline--save file)))
      (_ (perfbench-headline--bulk file op (string-to-number (getenv "PERFBENCH_MARKERS")))))))

;;; perfbench-headline.el ends here
