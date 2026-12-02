;;; edit-loops-gnu-record.el --- Record GNU search and edit loops  -*- lexical-binding: t; -*-

;; Run from the repository root with the pinned oracle:
;;   "$ROMACS_GNU_ORACLE" -Q --batch -l test/romacs/lisp/edit-loops-gnu-record.el \
;;     -f edit-loops-gnu-record > test/romacs/lisp/edit-loops-gnu.eld

(require 'cl-lib)
(require 'replace)
(require 'sort)

(defconst edit-loops--cases
  '((flush-symbol-join flush-lines "stay\nkill\nfoo\n" ("kill\\|\\_<foo")
     :props ((10 11 syntax-table (3))) :syntax-properties t)
    (flush-word-join flush-lines "stay\nkill\nfoo\n" ("kill\\|\\<foo")
     :props ((10 11 syntax-table (2))) :syntax-properties t)
    (flush-leading-boundary flush-lines "x\n!\n" ("x\\|\\b!"))
    (flush-leading-point flush-lines "x\nfoo\n" ("x\\|\\=foo"))
    (flush-leading-begv flush-lines "x\nfoo\n" ("\\`"))
    (flush-leading-word-syntax flush-lines "x\nfoo\n" ("x\\|\\<foo")
     :newline-syntax "w")
    (keep-last-match keep-lines "ab\n" ("[a-z]"))
    (keep-match-through-bol keep-lines "drop\nx\nvictim\n" ("x\n"))
    (keep-empty-match keep-lines "ab\n\ncd" ("^"))
    (flush-stop-shorter-alternative flush-lines "xxHITzz\nrest\n" ("HITzz\\|HIT" 3 6))
    (flush-stop-no-match flush-lines "xxHITzz\nrest\n" ("HITzz" 3 6))
    (flush-stop-marker flush-lines "xxHITzz\nrest\n" ("HITzz\\|HIT" 3 limit)
     :markers ((limit 6 t)))
    (flush-through-bol flush-lines "x\ny\nz" ("x\n"))
    (flush-eof-no-newline flush-lines "x" ("\\'"))
    (flush-eof-after-newline flush-lines "x\n" ("\\'"))
    (flush-midline-dollar flush-lines "abcd\nrest\n" ("b$" 1 3))
    (flush-midline-eof flush-lines "abcd\nrest\n" ("b\\'" 1 3))
    (flush-midline-word-end flush-lines "abcd\nrest\n" ("b\\>" 1 3))
    (flush-narrowed-beyond-zv flush-lines "pre\nhit\nout\n" ("hit" 5 13)
     :narrow (5 8))
    (flush-search-margin flush-lines "prefix of more than sixteen chars:?!\n" ("\\b!" 36 :end))
    (keep-partial-region keep-lines "pre\nx\ny" ("x" 2 8))
    (keep-partial-narrowing keep-lines "prefix\nkeep\nsuffix" ("keep")
     :narrow (3 16) :markers ((outside-start 1 nil) (outside-end 17 t)))
    (flush-partial-narrowing flush-lines "prefix\nkeep\nsuffix" ("fix")
     :narrow (3 16) :markers ((outside-start 1 nil) (outside-end 17 t)))
    (flush-match-in-hooks flush-lines "x\n" ("x") :hooks match)
    (flush-match-inhibited flush-lines "x\ny\nz\n" ("y")
     :seed "x" :inhibit-match t)
    (flush-failed-search-registers flush-lines "xy\n" ("miss") :seed "\\(x\\)\\(z\\)?")
    (flush-invalid-regexp flush-lines "x\n" ("[") :seed "x")
    (how-many-search-spaces how-many "a  b\na b" ("a b") :search-spaces " +")
    (how-many-eof-empty how-many "x\n" ("\\'"))
    (how-many-text-read-only how-many "x\n" ("x" nil nil t) :read-only t)
    (flush-rewrite-next-match flush-lines "zap\nzap\n" ("zap") :hooks rewrite-next)
    (flush-hook-read-only flush-lines "x\nx\n" ("x") :hooks protect-next)
    (flush-quit-during-plan flush-lines "x\nx\n" ("x") :quit-during-plan t)
    (flush-before-hook-protects-span flush-lines "x\nx\n" ("x") :hooks protect-span)
    (flush-text-read-only flush-lines "x\nx\n" ("x") :props ((3 4 read-only protected)))
    (keep-text-read-only keep-lines "a\nx\nb\nx\nc\n" ("x") :props ((9 10 read-only protected)))
    (dedup-text-read-only delete-duplicate-lines "a\na\nb\nb\n" (:beg :end)
     :props ((7 8 read-only protected)))
    (keep-quit-during-plan keep-lines "a\nx\nb\nx\n" ("x") :quit-during-plan t)
    (dedup-quit-during-plan delete-duplicate-lines "a\na\n" (:beg :end) :quit-during-plan t)
    (flush-after-clears-modified flush-lines "x\nx\nx\n" ("x") :hooks clear-modified-after)
    (flush-cover-clears-modified flush-lines "x\nx\nx\n" ("x") :hooks clear-modified)
    (flush-cover-uninhibits flush-lines "x\nx\nx\n" ("x") :hooks uninhibit
     :props ((5 6 read-only protected)) :inhibit-read-only (protected))
    (flush-after-hook-signals flush-lines "x\nx\n" ("x") :hooks signal-after)
    (flush-text-inhibited flush-lines "x\nx\n" ("x")
     :props ((3 4 read-only protected)) :inhibit-read-only (protected))
    (flush-read-only-island flush-lines "x\nkeep\nx\n" ("^x")
     :props ((3 5 read-only protected)))
    (flush-buffer-read-only flush-lines "x\n" ("x") :read-only t)
    (flush-buffer-inhibited flush-lines "x\n" ("x") :read-only t :inhibit-read-only t)
    (flush-buffer-allowed-at-start flush-lines "x\ny\n" ("x") :read-only t
     :props ((1 2 inhibit-read-only t)))
    (flush-read-only-no-match flush-lines "x\n" ("y") :read-only t)
    (keep-read-only-no-match keep-lines "unvisited" ("z") :read-only t :at :end)
    (keep-read-only-no-delete keep-lines "x\n" ("x") :read-only t)
    (flush-repeated-marker flush-lines "x\nx\nkeep\n" ("x" nil nil t)
     :markers ((right 2 t) (left-at-end 3 nil) (right-at-start 1 t)))
    (flush-undo-sign flush-lines "hold\nx\n" ("x") :at 3)
    (keep-trailing-undo-sign keep-lines "stay\ndrop\n" ("stay") :at 1)
    (flush-indirect-undo-from-view flush-lines "x\nkeep\n" ("x")
     :indirect view :markers ((base-left 3 nil base) (view-right 2 t))
     :overlays ((base-deleted 1 3 nil nil t base) (view-deleted 1 3 nil nil t)
                (unrelated-empty 6 6 nil nil t)))
    (flush-indirect-undo-from-base flush-lines "x\nkeep\n" ("x")
     :indirect base :markers ((base-right 2 t base) (view-left 3 nil))
     :overlays ((base-deleted 1 3 nil nil t base) (view-deleted 1 3 nil nil t)))
    (dedup-adjacent-keep-blanks delete-duplicate-lines "a\n\na\n" (:beg :end nil t t t))
    (dedup-space-is-not-empty delete-duplicate-lines "a\n \na\n \n" (:beg :end nil t t))
    (dedup-last-without-newline delete-duplicate-lines "a\na" (:beg :end))
    (dedup-undo-sign delete-duplicate-lines "c\nc\n" (:beg :end)
     :markers ((right 4 t)) :props ((1 2 face bold) (3 4 face italic)))
    (dedup-reverse delete-duplicate-lines "c\nd\nc\n" (:beg :end t)
     :props ((1 2 face bold) (5 6 face italic)))
    (trim-formfeed-and-trailing-lines delete-trailing-whitespace "a \t\f  \n\n\n" ()
     :seed "a" :delete-trailing-lines t)
    (trim-read-only delete-trailing-whitespace "a  \nb  \n" ()
     :props ((2 3 read-only protected)) :inhibit-read-only t)
    (trim-read-only-no-change delete-trailing-whitespace "a\n" () :read-only t)
    (trim-sparse delete-trailing-whitespace "a  \n012345678901234567890123456789\nb  \n" ()
     :props ((7 12 face bold)))
    (replace-markers-and-undo replace-string-in-region "xabcyabc\n" ("abc" "Z")
     :markers ((left 2 nil) (right 2 t) (inside 3 t) (end-left 5 nil))
     :overlays ((left 2 5 nil nil t) (right 2 5 t t nil))
     :props ((2 4 face bold) (6 9 invisible t)))
    (replace-insertion-hooks replace-string-in-region "aabc" ("abc" "WXYZ")
     :props ((1 2 insert-behind-hooks (edit-loops--insertion-hook))
             (2 3 insert-in-front-hooks (edit-loops--insertion-hook))))
    (replace-before-begv replace-string-in-region "xabc" ("abc" "Y" 1 5)
     :narrow (2 5))
    (sort-interior-marker sort-lines "b\na\n" (nil :beg :end)
     :markers ((left 2 nil) (right 2 t) (right-at-min 1 t) (left-at-max 5 nil))
     :overlays ((left 1 2 nil nil nil) (right 1 2 t t nil))
     :props ((1 2 face bold) (2 3 invisible t)))
    (sort-clean sort-lines "a\nb\n" (nil :beg :end))
    (sort-fold-stability sort-lines "b\na\nA\n" (nil :beg :end)
     :sort-fold t :props ((3 4 face bold) (5 6 face italic)))
    (sort-hook-widens sort-lines "prefix\nb\na\nsuffix\n" (nil :beg :end)
     :narrow (8 12) :hooks widen)
    (sort-hook-quits sort-lines "b\na\n" (nil :beg :end) :hooks quit)
    (reverse-newline-properties reverse-region "a\nbb" (:beg :end)
     :markers ((left-at-end 5 nil)) :props ((2 3 face bold invisible t)))
    (flush-point-motion-properties flush-lines "x\ny\nz\n" ("y")
     :motion-hooks t
     :props ((3 5 intangible t point-entered edit-loops--point-hook)
             (1 2 point-left edit-loops--point-hook)))
    (flush-multibyte-raw flush-lines ("é\n" 255 "\nβ\n") ("é")
     :props ((3 4 face bold)) :markers ((raw 3 t)))
    (keep-unibyte keep-lines (255 "\nx\n" 254 "\n") ("x")
     :unibyte t :markers ((last-byte 5 nil))))
  "Named GNU editing scenarios and their buffer setup.")

(defun edit-loops--case-fold-cases ()
  (cl-loop for fold in '(nil t) append
           (cl-loop for upper in '(nil t) append
                    (cl-loop for pattern in '("X" "x")
                             collect (list (intern (format "flush-case-%s-%s-%s" fold upper pattern))
                                           'flush-lines "x\nX\n" (list pattern)
                                           :case-fold fold :search-upper-case upper)))))

(defun edit-loops--rows ()
  (append edit-loops--cases (edit-loops--case-fold-cases)))

(defvar edit-loops--log nil)
(defvar edit-loops--changes nil)
(defvar edit-loops--base nil)
(defvar edit-loops--markers nil)
(defvar edit-loops--plan-quit-driver nil
  "Test driver that invokes a thunk and requests quit during its native plan.")

(defun edit-loops--buffer-name (buffer)
  (if (eq buffer edit-loops--base) :base :view))

(defun edit-loops--marker-state (marker)
  (list (marker-position marker) (marker-insertion-type marker)
        (when-let* ((buffer (marker-buffer marker)))
          (edit-loops--buffer-name buffer))))

(defun edit-loops--text (text)
  (let ((from 0)
        runs)
    (while (< from (length text))
      (let* ((to (next-property-change from text (length text)))
             (props (text-properties-at from text))
             (pairs (cl-loop for (key value) on props by #'cddr
                             collect (cons key (edit-loops--value value)))))
        (when pairs
          (push (list from to (sort pairs (lambda (a b) (string< (car a) (car b))))) runs))
        (setq from to)))
    (list (multibyte-string-p text) (append text nil) (nreverse runs))))

(defun edit-loops--value (value)
  (cond ((bufferp value) (edit-loops--buffer-name value))
        ((markerp value) (edit-loops--marker-state value))
        ((stringp value) (edit-loops--text value))
        ((consp value) (cons (edit-loops--value (car value))
                             (edit-loops--value (cdr value))))
        (t value)))

(defun edit-loops--undo-list ()
  (cl-loop for entry in buffer-undo-list
           for marker = (and (consp entry) (markerp (car entry)) (car entry))
           when (or (not marker) (marker-buffer marker))
           collect (cond (marker
                          (cons (or (car (rassq marker edit-loops--markers))
                                    (edit-loops--marker-state marker))
                                (cdr entry)))
                         ((eq (car-safe entry) t) '(t . :visited-time))
                         (t (edit-loops--value entry)))))

(defun edit-loops--insertion-hook (beg end)
  (push (list 'insert-property beg end) edit-loops--log))

(defun edit-loops--point-hook (old new)
  (push (list 'point old new) edit-loops--log))

(defun edit-loops--match-data (&optional markers)
  (edit-loops--value (match-data (not markers))))

(defun edit-loops--buffer-text ()
  (save-restriction (widen) (edit-loops--text (buffer-string))))

(defun edit-loops--install-hooks (kind)
  (let (protected first-after (befores 0))
    (when (memq kind '(clear-modified clear-modified-after))
      (add-hook 'first-change-hook
                (lambda () (push (list 'first-change) edit-loops--log))
                nil t))
    (add-hook 'before-change-functions
              (lambda (beg end)
                (push (list 'before beg end) edit-loops--log)
                (push (list 'before beg end (edit-loops--buffer-text)) edit-loops--changes)
                (edit-loops--before-hook kind (cl-incf befores))
                (pcase kind
                  ('match (push (list 'before-match (edit-loops--match-data)) edit-loops--log))
                  ('protect-span
                   (unless protected
                     (setq protected t)
                     (put-text-property beg (1+ beg) 'read-only t)))))
              nil t)
    (add-hook 'after-change-functions
              (lambda (beg end old)
                (push (list 'after beg end old) edit-loops--log)
                (push (list 'after beg end old (edit-loops--buffer-text)) edit-loops--changes)
                (unless first-after
                  (setq first-after t)
                  (edit-loops--after-hook kind)))
              nil t)))

(defun edit-loops--before-hook (kind calls)
  "Act for KIND on the CALLSth before-change call: the second is a
transaction's covering notice, and in GNU the second edit's own."
  (when (= calls 2)
    (pcase kind
      ('clear-modified (set-buffer-modified-p nil))
      ('uninhibit (setq inhibit-read-only nil))
      ('retouch-cover (edit-loops--retouch)))))

(defun edit-loops--retouch ()
  "Move the chars tick and leave the text as it was."
  (save-excursion
    (let ((buffer-undo-list t) (inhibit-read-only t))
      (goto-char (point-max))
      (insert "z")
      (delete-char -1))))

(defun edit-loops--after-hook (kind)
  (pcase kind
    ('match (push (list 'after-match (edit-loops--match-data)) edit-loops--log)
            (string-match "k" "ok"))
    ('rewrite-next (save-excursion
                     (goto-char (point-min))
                     (when (looking-at "zap")
                       (delete-region (point) (+ (point) 3))
                       (insert "keep"))))
    ('protect-next (unless (= (point-min) (point-max))
                     (put-text-property (point-min) (1+ (point-min)) 'read-only t)))
    ('widen (widen))
    ('clear-modified-after (set-buffer-modified-p nil))
    ('retouch-after (edit-loops--retouch))
    ('signal-after (error "Edit-loops after-change hook signals"))
    ('quit (push (list 'requested-quit inhibit-quit) edit-loops--log)
           (setq quit-flag t))))

(defun edit-loops--input (text)
  (if (stringp text)
      (insert text)
    (dolist (part text)
      (insert (if (integerp part) (unibyte-string part) part)))))

(defun edit-loops--setup (text options)
  (when (plist-get options :unibyte) (set-buffer-multibyte nil))
  (edit-loops--input text)
  (when-let* ((syntax (plist-get options :newline-syntax)))
    (set-syntax-table (copy-syntax-table))
    (modify-syntax-entry ?\n syntax))
  (dolist (prop (plist-get options :props))
    (apply #'add-text-properties (car prop) (cadr prop) (list (cddr prop))))
  (set-buffer-modified-p nil)
  (buffer-enable-undo)
  (setq buffer-undo-list nil))

(defun edit-loops--annotations (view options)
  (list
   (cl-loop for (name at bias owner) in (plist-get options :markers)
            collect (cons name (with-current-buffer (if (eq owner 'base) edit-loops--base view)
                                 (copy-marker at bias))))
   (cl-loop for (name beg end front rear evaporate owner) in (plist-get options :overlays)
            for overlay = (make-overlay beg end (if (eq owner 'base) edit-loops--base view)
                                        front rear)
            do (when evaporate (overlay-put overlay 'evaporate t))
            collect (cons name overlay))))

(defun edit-loops--argument (arg)
  (pcase arg
    (:beg (point-min))
    (:end (point-max))
    ((pred symbolp) (or (cdr (assq arg edit-loops--markers)) arg))
    (_ arg)))

(defun edit-loops--buffer-state ()
  (let ((bounds (list (point-min) (point-max))))
    (list :text (edit-loops--buffer-text)
          :point (point) :bounds bounds :modified (buffer-modified-p))))

(defun edit-loops--marker-states ()
  (mapcar (lambda (pair) (cons (car pair) (edit-loops--marker-state (cdr pair))))
          edit-loops--markers))

(defun edit-loops--overlay-states (overlays)
  (cl-loop for (name . overlay) in overlays
           collect (list name (overlay-start overlay) (overlay-end overlay))))

(defun edit-loops--undo-once ()
  (condition-case err
      (progn (undo-boundary) (undo) nil)
    (error (edit-loops--value err))))

(defun edit-loops--message-lines (start)
  (when-let* ((buffer (get-buffer "*Messages*")))
    (with-current-buffer buffer
      (split-string (buffer-substring-no-properties (min start (point-max)) (point-max))
                    "\n" t))))

(defun edit-loops--run (case &optional oracle)
  (pcase-let ((`(,_ ,command ,text ,args . ,options) case))
    (with-temp-buffer
      (let ((edit-loops--base (current-buffer)))
        (edit-loops--setup text options)
        (if-let* ((owner (plist-get options :indirect))
                  (view (make-indirect-buffer edit-loops--base
                                             (generate-new-buffer-name " edit-loops-view"))))
            (unwind-protect
                (with-current-buffer view
                  (edit-loops--exercise command args options
                                       (if (eq owner 'base) edit-loops--base view) oracle))
              (kill-buffer view))
          (edit-loops--exercise command args options edit-loops--base oracle))))))

(defun edit-loops--exercise (command args options undo-buffer oracle)
  (pcase-let* ((`(,edit-loops--markers ,overlays) (edit-loops--annotations (current-buffer) options))
               (case-fold-search (plist-get options :case-fold))
               (search-upper-case (plist-get options :search-upper-case))
               (search-spaces-regexp (plist-get options :search-spaces))
               (sort-fold-case (plist-get options :sort-fold))
               (delete-trailing-lines (plist-get options :delete-trailing-lines))
               (parse-sexp-lookup-properties (plist-get options :syntax-properties))
               (inhibit-point-motion-hooks t)
               (inhibit-changing-match-data nil)
               (edit-loops--log nil)
               (edit-loops--changes nil)
               (message-log-max t)
               (last-command nil)
               (this-command command))
    (save-match-data
      (set-match-data nil)
      (when-let* ((bounds (plist-get options :narrow))) (apply #'narrow-to-region bounds))
      (goto-char (point-min))
      (when-let* ((seed (plist-get options :seed))) (looking-at seed))
      (goto-char (edit-loops--argument (or (plist-get options :at) :beg)))
      (edit-loops--install-hooks (plist-get options :hooks))
      (setq buffer-read-only (plist-get options :read-only))
      (let ((inhibit-point-motion-hooks (not (plist-get options :motion-hooks)))
            (inhibit-changing-match-data (plist-get options :inhibit-match))
            (inhibit-read-only (plist-get options :inhibit-read-only)))
        (edit-loops--observe (or oracle command) (mapcar #'edit-loops--argument args)
                             overlays undo-buffer (plist-get options :quit-during-plan))))))

(defun edit-loops--quit-between-searches (run)
  (let* ((searches 0)
         (interrupt (lambda (search &rest args)
                      (when (= (cl-incf searches) 2) (signal 'quit nil))
                      (apply search args))))
    (advice-add 're-search-forward :around interrupt)
    (unwind-protect (funcall run)
      (advice-remove 're-search-forward interrupt))))

(defun edit-loops--call (command args quit-during-plan)
  (let ((run (lambda () (apply command args))))
    (condition-case err
        (list :return (edit-loops--value
                       (if quit-during-plan
                           (funcall (or edit-loops--plan-quit-driver
                                        #'edit-loops--quit-between-searches) run)
                         (funcall run))))
      ((error quit) (list :error (edit-loops--value err))))))

(defun edit-loops--observe (command args overlays undo-buffer quit-during-plan)
  (let* ((start (if-let* ((buf (get-buffer "*Messages*")))
                    (with-current-buffer buf (point-max))
                  1))
         (initial (list :buffer (edit-loops--buffer-state)
                        :markers (edit-loops--marker-states)
                        :overlays (edit-loops--overlay-states overlays)))
         (quit-flag nil)
         (result (edit-loops--call command args quit-during-plan))
         (quit-flag nil)
         (before-undo
          (list :initial initial :result result :buffer (edit-loops--buffer-state)
                :markers (edit-loops--marker-states)
                :overlays (edit-loops--overlay-states overlays)
                :match (edit-loops--match-data)
                :match-markers (edit-loops--match-data t)
                :undo-list (edit-loops--undo-list)
                :hooks (reverse edit-loops--log) :changes (reverse edit-loops--changes)
                :messages (edit-loops--message-lines start))))
    (append before-undo
            (with-current-buffer undo-buffer
              (let ((error (edit-loops--undo-once)))
                (list :undo-error error :after-undo (edit-loops--buffer-state)
                      :undo-markers (edit-loops--marker-states)))))))

(defun edit-loops-gnu-record ()
  "Print the pinned GNU editing corpus as an alist."
  (let ((print-length nil) (print-level nil) (print-escape-newlines t))
    (princ ";; Pinned GNU Emacs recording. See edit-loops-gnu-record.el.\n(\n")
    (dolist (case (edit-loops--rows))
      (prin1 (cons (car case) (edit-loops--run case)))
      (terpri))
    (princ ")\n")))

;;; edit-loops-gnu-record.el ends here
