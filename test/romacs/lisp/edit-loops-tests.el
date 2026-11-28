;;; edit-loops-tests.el --- Check observable search and edit behavior  -*- lexical-binding: t; -*-

(require 'ert)
(require 'subr-x)

(let ((directory (file-name-directory (or load-file-name buffer-file-name))))
  (load (expand-file-name "edit-loops-gnu-record.el" directory) nil t)
  (defconst edit-loops--gnu-record
    (with-temp-buffer
      (insert-file-contents (expand-file-name "edit-loops-gnu.eld" directory))
      (read (current-buffer)))))

(defconst edit-loops--known-failures
  '((flush-before-hook-protects-span "Undo leaves an explicit nil read-only property from the hook." shared)
    (flush-indirect-undo-from-base "Undo in the base leaves the indirect marker collapsed." shared)
    (flush-indirect-undo-from-view "Undo in the indirect view leaves the base marker collapsed." shared)
    (flush-point-motion-properties "Point motion ignores intangible text and leaves the following line.")
    (how-many-search-spaces "The regexp compiler ignores search-spaces-regexp.")
    (keep-unibyte "Match data on a unibyte buffer returns integers in place of markers.")
    (replace-markers-and-undo "Undo restores the text and leaves two markers at the old match end." shared)
    (sort-hook-quits "The quit requested during sort does not signal after the three edits."))
  "Failed cases with a reason and optional `shared' flag for a GNU failure too.")

(defconst edit-loops--transaction-cases
  '((flush-symbol-join :return 1 :text "stay\nfoo\n")
    (flush-word-join :return 1 :text "stay\nfoo\n")
    (flush-rewrite-next-match :return 2 :text "")
    (flush-hook-read-only :return 2 :text "")
    (flush-text-read-only :error text-read-only :unchanged t)
    (flush-quit-during-plan :error quit :unchanged t :needs-plan-quit t)
    (sort-hook-widens :return nil :text "prefix\na\nb\nsuffix\n"))
  "Contracts whose transaction results deliberately differ from the GNU trace.")

(defvar edit-loops--transaction-commands nil
  "Commands whose native transaction implementation is available to test.")

(defun edit-loops--project (state)
  (let* ((result (plist-get state :result))
         (error (plist-get result :error)))
    (list :result (if error (list :error (car error)) result)
          :buffer (plist-get state :buffer)
          :markers (plist-get state :markers)
          :overlays (plist-get state :overlays)
          :match (plist-get state :match)
          :match-markers (plist-get state :match-markers))))

(defun edit-loops--text-part (text beg end)
  (pcase-let ((`(,multibyte ,chars ,runs) text))
    (list multibyte (cl-subseq chars beg end)
          (cl-loop for (from to props) in runs
                   when (and (< from end) (> to beg) (< beg end))
                   collect (list (- (max from beg) beg) (- (min to end) beg) props)))))

(defun edit-loops--length (text)
  (length (nth 1 text)))

(defun edit-loops--check-change (before after)
  (pcase-let ((`(before ,beg ,old-end ,old-text) before)
               (`(after ,new-beg ,new-end ,old-length ,new-text) after))
    (should (= beg new-beg))
    (should (= old-length (- old-end beg)))
    (should (<= 1 beg old-end (1+ (edit-loops--length old-text))))
    (should (<= beg new-end (1+ (edit-loops--length new-text))))
    (should (equal (edit-loops--text-part old-text 0 (1- beg))
                   (edit-loops--text-part new-text 0 (1- beg))))
    (should (equal (edit-loops--text-part old-text (1- old-end)
                                         (edit-loops--length old-text))
                   (edit-loops--text-part new-text (1- new-end)
                                         (edit-loops--length new-text))))))

(defun edit-loops--state-text (state)
  (plist-get (plist-get state :buffer) :text))

(defun edit-loops--check-coverage (state)
  (let ((text (edit-loops--state-text (plist-get state :initial)))
        before)
    (dolist (change (plist-get state :changes))
      (ert-info ((format "Change notification: %S" change))
        (pcase (car change)
          ('before
           (should (null before))
           (should (equal (nth 3 change) text))
           (setq before change))
          ('after
           (should before)
           (edit-loops--check-change before change)
           (setq before nil text (nth 4 change))))))
    (should (equal text (edit-loops--state-text state)))
    (when before (should (plist-get (plist-get state :result) :error)))))

(defun edit-loops--check-undo (state)
  (let ((initial (plist-get state :initial)))
    (should (equal (plist-get (plist-get state :after-undo) :text)
                   (edit-loops--state-text initial)))
    (should (equal (plist-get state :undo-markers) (plist-get initial :markers)))
    (when (assq 'after (plist-get state :changes))
      (should (null (plist-get state :undo-error))))))

(defun edit-loops--check-gnu (case recorded)
  (let ((state (edit-loops--run case)))
    (should (equal (edit-loops--project state) (edit-loops--project recorded)))
    (edit-loops--check-coverage state)
    (edit-loops--check-undo state)))

(defun edit-loops--check-transaction (case contract)
  (unless (memq (nth 1 case) edit-loops--transaction-commands)
    (ert-skip "Native transaction command is pending"))
  (when (and (plist-get contract :needs-plan-quit) (not edit-loops--plan-quit-driver))
    (ert-skip "Native plan cancellation driver is pending"))
  (let ((state (edit-loops--run case))
        (error (plist-get contract :error)))
    (if error
        (should (eq (car (plist-get (plist-get state :result) :error)) error))
      (should (equal (plist-get state :result) (list :return (plist-get contract :return))))
      (should (equal (nth 1 (edit-loops--state-text state))
                     (append (plist-get contract :text) nil))))
    (when (plist-get contract :unchanged)
      (dolist (key '(:buffer :markers :overlays))
        (should (equal (plist-get state key)
                       (plist-get (plist-get state :initial) key))))
      (should-not (assq 'after (plist-get state :changes))))
    (edit-loops--check-coverage state)
    (edit-loops--check-undo state)))

(defmacro edit-loops--gnu-case (case)
  (let* ((name (car case))
         (failure (assq name edit-loops--known-failures))
         (reason (when (or (nth 2 failure) (fboundp 'romacs-instructions))
                   (nth 1 failure)))
         (transaction (cdr (assq name edit-loops--transaction-cases))))
    (if transaction
        `(ert-deftest ,(intern (format "edit-loops-transaction-%s" name)) ()
           :tags '(:edit-loops-transaction)
           (edit-loops--check-transaction ',case ',transaction))
      `(ert-deftest ,(intern (format "edit-loops-gnu-%s" name)) ()
         ,@(when reason (list reason :expected-result :failed))
         (edit-loops--check-gnu ',case (cdr (assq ',name edit-loops--gnu-record)))))))

(ert-deftest edit-loops-gnu-record-covers-all-cases ()
  (should (equal (mapcar #'car (edit-loops--rows))
                 (mapcar #'car edit-loops--gnu-record)))
  (dolist (case edit-loops--transaction-cases)
    (should (assq (car case) edit-loops--gnu-record))))

(dolist (case (edit-loops--rows))
  (eval (list 'edit-loops--gnu-case case) t))

;; Pinned GNU 45b0f7699df3. The copied Lisp implementations keep their
;; command bodies, including the sort assembly and application paths.
(defun edit-loops--gnu-keep-lines
    (regexp &optional rstart rend interactive)
  "Run pinned GNU's Lisp implementation of `keep-lines'."
  (if rstart
      (progn
	(goto-char (min rstart rend))
	(setq rend
	      (progn
		(save-excursion
		  (goto-char (max rstart rend))
		  (unless (or (bolp) (eobp)) (forward-line 0))
		  (point-marker)))))
    (if (and interactive (use-region-p))
	(setq rstart (region-beginning) rend
	      (progn
		(goto-char (region-end))
		(unless (or (bolp) (eobp)) (forward-line 0))
		(point-marker)))
      (setq rstart (point) rend (point-max-marker)))
    (goto-char rstart))
  (save-excursion
    (or (bolp) (forward-line 1))
    (let
	((start (point))
	 (case-fold-search
	  (if (and case-fold-search search-upper-case)
	      (isearch-no-upper-case-p regexp t)
	    case-fold-search)))
      (while (< (point) rend)
	(if (not (re-search-forward regexp rend 'move))
	    (delete-region start rend)
	  (let
	      ((end
		(save-excursion
		  (goto-char (match-beginning 0)) (forward-line 0)
		  (point))))
	    (if (< start end) (delete-region start end))))
	(setq start (save-excursion (forward-line 1) (point)))
	(and (< (point) rend) (= (match-beginning 0) (match-end 0))
	     (forward-char 1)))))
  (set-marker rend nil) nil)

(defun edit-loops--gnu-flush-lines
    (regexp &optional rstart rend interactive)
  "Run pinned GNU's Lisp implementation of `flush-lines'."
  (if rstart
      (progn
	(goto-char (min rstart rend))
	(setq rend (copy-marker (max rstart rend))))
    (if (and interactive (use-region-p))
	(setq rstart (region-beginning) rend
	      (copy-marker (region-end)))
      (setq rstart (point) rend (point-max-marker)))
    (goto-char rstart))
  (let
      ((count 0)
       (case-fold-search
	(if (and case-fold-search search-upper-case)
	    (isearch-no-upper-case-p regexp t)
	  case-fold-search)))
    (save-excursion
      (while (and (< (point) rend) (re-search-forward regexp rend t))
	(delete-region
	 (save-excursion
	   (goto-char (match-beginning 0)) (forward-line 0) (point))
	 (progn (forward-line 1) (point)))
	(setq count (1+ count))))
    (set-marker rend nil)
    (when interactive
      (message
       (ngettext "Deleted %d matching line"
		 "Deleted %d matching lines" count)
       count))
    count))

(defun edit-loops--gnu-how-many
    (regexp &optional rstart rend interactive)
  "Run pinned GNU's Lisp implementation of `how-many'."
  (save-excursion
    (if rstart
	(if rend
	    (progn
	      (goto-char (min rstart rend))
	      (setq rend (max rstart rend)))
	  (goto-char rstart) (setq rend (point-max)))
      (if (and interactive (use-region-p))
	  (setq rstart (region-beginning) rend (region-end))
	(setq rstart (point) rend (point-max)))
      (goto-char rstart))
    (let
	((count 0)
	 (case-fold-search
	  (if (and case-fold-search search-upper-case)
	      (isearch-no-upper-case-p regexp t)
	    case-fold-search)))
      (while (and (< (point) rend) (re-search-forward regexp rend t))
	(when (and (= (match-beginning 0) (match-end 0)) (not (eobp)))
	  (forward-char 1))
	(setq count (1+ count)))
      (when interactive
	(message (ngettext "%d occurrence" "%d occurrences" count)
		 count))
      count)))

(defun edit-loops--gnu-region-modifiable-p (start end)
  "Run pinned GNU's Lisp implementation of `region-modifiable-p'."
  (and (not (get-text-property start 'read-only))
       (eq end (next-single-property-change start 'read-only nil end))))

(defun edit-loops--gnu-delete-trailing-whitespace
    (&optional start end)
  "Run pinned GNU's Lisp implementation of `delete-trailing-whitespace'."
  (save-match-data
    (save-excursion
      (let ((end-marker (and end (copy-marker end))))
	(goto-char (or start (point-min)))
	(with-syntax-table (make-syntax-table (syntax-table))
	  (modify-syntax-entry 12 "_")
	  (while (re-search-forward "\\s-$" end-marker t)
	    (skip-syntax-backward "-" (line-beginning-position))
	    (let ((b (point)) (e (match-end 0)))
	      (if (edit-loops--gnu-region-modifiable-p b e)
		  (delete-region b e)
		(goto-char e)))))
	(if end (set-marker end-marker nil)
	  (and delete-trailing-lines
	       (= (goto-char (point-max)) (1+ (buffer-size)))
	       (<= (skip-chars-backward "\n") -2)
	       (edit-loops--gnu-region-modifiable-p (1+ (point))
						    (point-max))
	       (delete-region (1+ (point)) (point-max)))))))
  nil)

(defun edit-loops--gnu-delete-duplicate-lines
    (beg end &optional reverse adjacent keep-blanks interactive)
  "Run pinned GNU's Lisp implementation of `delete-duplicate-lines'."
  (let
      ((lines (unless adjacent (make-hash-table :test 'equal))) line
       prev-line first-line (count 0) (beg (copy-marker beg))
       (end (copy-marker end)))
    (save-excursion
      (goto-char (if reverse end beg))
      (if (and reverse (bolp)) (forward-char -1))
      (while
	  (if reverse (not first-line)
	    (and (< (point) end) (not (eobp))))
	(setq first-line (and reverse (or (<= (point) beg) (bobp))))
	(setq line
	      (buffer-substring-no-properties
	       (line-beginning-position) (line-end-position)))
	(if (and keep-blanks (string= "" line)) (forward-line 1)
	  (if
	      (if adjacent (equal line prev-line)
		(gethash line lines))
	      (progn
		(delete-region (progn (forward-line 0) (point))
			       (progn (forward-line 1) (point)))
		(if reverse (forward-line -1)) (setq count (1+ count)))
	    (if adjacent (setq prev-line line) (puthash line t lines))
	    (forward-line (if reverse -1 1))))))
    (set-marker beg nil) (set-marker end nil)
    (when interactive
      (message "Deleted %d %sduplicate line%s%s" count
	       (if adjacent "adjacent " "") (if (= count 1) "" "s")
	       (if reverse " backward" "")))
    count))

(defun edit-loops--gnu-sort-lines (reverse beg end)
  "Run pinned GNU's Lisp implementation of `sort-lines'."
  (save-excursion
    (save-restriction
      (narrow-to-region beg end) (goto-char (point-min))
      (let ((inhibit-field-text-motion t))
	(edit-loops--gnu-sort-subr reverse 'forward-line 'end-of-line)))))

(defun edit-loops--gnu-sort-subr
    (reverse nextrecfun endrecfun &optional startkeyfun endkeyfun
	     predicate)
  "Run pinned GNU's Lisp implementation of `sort-subr'."
  (let ((messages (> (- (point-max) (point-min)) 50000)))
    (save-excursion
      (if messages (message "Finding sort keys..."))
      (let*
	  ((sort-lists
	    (edit-loops--gnu-sort-build-lists nextrecfun endrecfun
					      startkeyfun endkeyfun))
	   (old (reverse sort-lists))
	   (case-fold-search sort-fold-case))
	(if (null sort-lists) nil
	  (or reverse (setq sort-lists (nreverse sort-lists)))
	  (if messages (message "Sorting records..."))
	  (setq sort-lists
		(sort sort-lists
		      (cond
		       (predicate
			`(lambda (a b) (,predicate (car a) (car b))))
		       ((numberp (car (car sort-lists)))
			'car-less-than-car)
		       ((consp (car (car sort-lists)))
			(lambda (a b)
			  (> 0
			     (compare-buffer-substrings nil
							(car (car a))
							(cdr (car a))
							nil
							(car (car b))
							(cdr (car b))))))
		       (t (lambda (a b) (string< (car a) (car b)))))))
	  (if reverse (setq sort-lists (nreverse sort-lists)))
	  (if messages (message "Reordering buffer..."))
	  (with-buffer-unmodified-if-unchanged
	   (edit-loops--gnu-sort-reorder-buffer sort-lists old))))
      (if messages (message "Reordering buffer... Done"))))
  nil)

(defun edit-loops--gnu-sort-build-lists
    (nextrecfun endrecfun startkeyfun endkeyfun)
  "Run pinned GNU's Lisp implementation of `sort-build-lists'."
  (let ((sort-lists nil) (start-rec nil) done key)
    (while (not (eobp))
      (setq start-rec (point)) (setq done nil)
      (setq key
	    (catch 'key
	      (or (and startkeyfun (funcall startkeyfun))
		  (let ((start (point)))
		    (funcall
		     (or endkeyfun (prog1 endrecfun (setq done t))))
		    (cons start (point))))))
      (cond ((prog1 done (setq done nil)))
	    (endrecfun (funcall endrecfun))
	    (nextrecfun (funcall nextrecfun) (setq done t)))
      (if key
	  (push
	   (if
	       (and (consp key) (equal (car key) start-rec)
		    (equal (cdr key) (point)))
	       (cons key key)
	     (cons key (cons start-rec (point))))
	   sort-lists))
      (and (not done) nextrecfun (funcall nextrecfun)))
    sort-lists))

(defun edit-loops--gnu-sort-reorder-buffer (sort-lists old)
  "Run pinned GNU's Lisp implementation of `sort-reorder-buffer'."
  (let
      ((last (point-min)) (min (point-min)) (max (point-max))
       (old-buffer (current-buffer)) (mb enable-multibyte-characters)
       temp-buffer)
    (with-temp-buffer
      (set-buffer-multibyte mb) (setq temp-buffer (current-buffer))
      (while sort-lists
	(goto-char (point-max))
	(insert-buffer-substring old-buffer last (nth 1 (car old)))
	(goto-char (point-max))
	(insert-buffer-substring old-buffer (nth 1 (car sort-lists))
				 (cdr (cdr (car sort-lists))))
	(setq last (cdr (cdr (car old))) sort-lists (cdr sort-lists)
	      old (cdr old)))
      (goto-char (point-max))
      (insert-buffer-substring old-buffer last max)
      (set-buffer old-buffer)
      (let ((inhibit-quit t))
	(delete-region min (1- max)) (goto-char (point-min))
	(insert-buffer-substring temp-buffer)
	(delete-region max (1+ max))))))

(defun edit-loops--gnu-replace-string-in-region
    (string replacement &optional start end)
  "Run pinned GNU's Lisp implementation of `replace-string-in-region'."
  (if start
      (when (< start (point-min))
	(error "Start before start of buffer"))
    (setq start (point)))
  (if end (when (> end (point-max)) (error "End after end of buffer"))
    (setq end (point-max)))
  (save-excursion
    (goto-char start)
    (save-restriction
      (narrow-to-region start end)
      (let ((matches 0) (case-fold-search nil))
	(while (search-forward string nil t)
	  (replace-region-contents (match-beginning 0) (match-end 0)
				   replacement 0)
	  (setq matches (1+ matches)))
	(and (not (zerop matches)) matches)))))

(defun edit-loops--random-texts ()
  (let ((seed 271828)
        (chunks ["a" "B" "aB" "\n" "\n" "é" "x\n" " \t" "ab\n" "!"]))
    (cl-loop for length from 0 to 16
             collect (mapconcat
                      (lambda (_)
                        (setq seed (% (+ (* seed 48271) 1) 2147483647))
                        (aref chunks (% seed (length chunks))))
                      (make-list (* 2 length) nil)))))

(defun edit-loops--check-oracle (command text args)
  (let* ((case (list 'random command text args :case-fold t))
         (oracle (intern (format "edit-loops--gnu-%s" command))))
    (ert-info ((format "%s on %S with %S" command text args))
      (let ((expected (edit-loops--run case oracle))
            (actual (edit-loops--run case)))
        (should (equal (edit-loops--project actual) (edit-loops--project expected)))
        (edit-loops--check-coverage actual)
        (edit-loops--check-undo actual)))))

(ert-deftest edit-loops-randomized-regexp-loops ()
  (dolist (text (edit-loops--random-texts))
    (dolist (pattern '("a" "B" "^" "$" "a\\|B" "x\n" "[^x]*" "\\`" "\\'"))
      (dolist (command '(keep-lines flush-lines how-many))
        (edit-loops--check-oracle command text (list pattern))))))

(ert-deftest edit-loops-randomized-other-loops ()
  (dolist (text (edit-loops--random-texts))
    (dolist (options '((nil nil nil) (t nil nil) (nil t t)))
      (edit-loops--check-oracle 'delete-duplicate-lines text (append '(:beg :end) options)))
    (edit-loops--check-oracle 'delete-trailing-whitespace text nil)
    (dolist (needle '("a" "aB" "é" "x\n" "missing"))
      (edit-loops--check-oracle 'replace-string-in-region text (list needle "YZ")))
    (dolist (reverse '(nil t))
      (edit-loops--check-oracle 'sort-lines text (list reverse :beg :end)))))

;;; edit-loops-tests.el ends here
