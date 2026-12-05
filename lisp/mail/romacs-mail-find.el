;;; romacs-mail-find.el --- Finding mail: the query reader and hit lines -*- lexical-binding: t -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:
;; What every mail view uses to find mail (doc/mail-protocol.org):
;;
;; - `romacs-mail-find-read-query' reads a query, completing its last
;;   term: `from:'/`to:' over the people of the index by name or address
;;   (the daemon's `addresses', fetched as one types), `tag:', `folder:',
;;   `date:' presets, and the prefixes themselves.  The daemon matched the
;;   people already, so the table filters its own candidates and a style
;;   of its own shows them as they are (`romacs-mail-find--style').  An
;;   ON-CHANGE function hears the query once typing rests: a search shown
;;   as it is typed.
;; - `romacs-mail-find-hit-text' draws a hit line (`hits', `filter') with
;;   its words in `romacs-mail-match'.

;;; Code:

(require 'cl-lib)
(require 'subr-x)
(require 'romacs-mail)

(declare-function romacs-complete-refresh "romacs-complete" (minibuffer))
(declare-function romacs-mail-known-tags "romacs-mail-commands" ())
(defvar romacs-mail--folders)
(defvar romacs-complete-preselect)
(defvar romacs-mail-query-history)

(defconst romacs-mail-find-live-delay 0.12
  "Idle seconds after a key before the query typed so far is acted on.")

(defconst romacs-mail-find--keywords
  '("from:" "to:" "tag:" "subject:" "date:" "folder:" "thread:" "id:")
  "Query prefixes offered for a term being typed.")

(defconst romacs-mail-find--dates
  '("today" "yesterday" "7d.." "30d.." "1y.." "2y..1y")
  "`date:' values offered.")

;;; Daemon capabilities

(defun romacs-mail-find-capable-p (method)
  "Non-nil when the connected daemon serves request METHOD."
  (let* ((conn romacs-mail--conn)
         (hello (and conn (romacs-mail--conn-hello conn)))
         (caps (and (hash-table-p hello) (gethash "capabilities" hello))))
    (and (vectorp caps) (seq-contains-p caps method #'equal))))

;;; Terms (pure)

(defun romacs-mail-find--field-start (string)
  "Index in STRING where its last term starts: after the last blank
outside double quotes."
  (let ((start 0) (quoted nil))
    (dotimes (i (length string))
      (pcase (aref string i)
        (?\" (setq quoted (not quoted)))
        ((or ?\s ?\t) (unless quoted (setq start (1+ i))))))
    start))

(defun romacs-mail-find--matching (text candidates)
  "CANDIDATES holding TEXT anywhere, case folded, in their order."
  (let ((case-fold-search t) (re (regexp-quote text)))
    (seq-filter (lambda (c) (string-match-p re c)) candidates)))

(defun romacs-mail-find--candidates (field people)
  "Completions of query term FIELD, PEOPLE the daemon's for its text.
A `from:'/`to:' term completes to an address of PEOPLE (hash tables
with \"name\" and \"address\"); `tag:', `folder:' and `date:' to their
values; anything else to the prefixes it is part of."
  (cond
   ((string-match "\\`\\(-?\\(?:from\\|to\\):\\)" field)
    (let ((key (match-string 1 field)))
      (mapcar (lambda (p) (concat key (gethash "address" p))) people)))
   ((string-match "\\`\\(-?\\(?:tag\\|is\\):\\)\\(.*\\)" field)
    (let ((key (match-string 1 field)))
      (mapcar (lambda (tag) (concat key tag))
              (romacs-mail-find--matching (match-string 2 field) (romacs-mail-known-tags)))))
   ((string-match "\\`\\(-?folder:\\)\\(.*\\)" field)
    (let ((key (match-string 1 field)))
      (mapcar (lambda (f) (concat key (if (string-match-p "[[:space:]\"]" f) (format "%S" f) f)))
              (romacs-mail-find--matching (match-string 2 field) romacs-mail--folders))))
   ((string-match "\\`\\(-?date:\\)\\(.*\\)" field)
    (let ((key (match-string 1 field)))
      (mapcar (lambda (d) (concat key d))
              (seq-filter (lambda (d) (string-prefix-p (match-string 2 field) d)) romacs-mail-find--dates))))
   ((string-match-p ":" field) nil)
   (t (seq-filter (lambda (k) (and (not (equal k field)) (string-prefix-p field k)))
                  romacs-mail-find--keywords))))

(defun romacs-mail-find--people-text (field)
  "The text a `from:'/`to:' FIELD asks people for, or nil."
  (and (string-match "\\`-?\\(?:from\\|to\\):\\(.+\\)" field)
       (match-string 1 field)))

;;; People, fetched as they are typed

(defvar-local romacs-mail-find--people nil
  "In a query minibuffer: hash table from typed text to the people found
for it, or `wait' while asked.")

(defun romacs-mail-find--people (text minibuffer)
  "The people for TEXT, as hash tables, or nil until the daemon answers;
then MINIBUFFER's completions are shown again."
  (let* ((table (with-current-buffer minibuffer
                  (or romacs-mail-find--people
                      (setq romacs-mail-find--people (make-hash-table :test #'equal)))))
         (found (gethash text table)))
    (cond
     ((eq found 'wait) nil)
     (found (append found nil))
     ((not (romacs-mail-find-capable-p "addresses")) nil)
     (t
      (puthash text 'wait table)
      (romacs-mail-request
       "addresses" (romacs-agent-rpc-object "text" text "limit" 30)
       (lambda (result err)
         (puthash text (or (and (not err) (hash-table-p result) (gethash "addresses" result)) []) table)
         (when (and (fboundp 'romacs-complete-refresh) (buffer-live-p minibuffer))
           (romacs-complete-refresh minibuffer))))
      nil))))

;;; The completion table

(defun romacs-mail-find--table ()
  "A completion table over the last term of a query, in the minibuffer
that asks it."
  (let ((names (make-hash-table :test #'equal)))
    (lambda (string pred action)
      (let* ((minibuffer (current-buffer))
             (start (romacs-mail-find--field-start string))
             (field (substring string start)))
        (pcase action
          ('metadata
           `(metadata (category . romacs-mail-query)
                      (display-sort-function . identity)
                      (annotation-function . ,(lambda (c) (gethash c names)))))
          (`(boundaries . ,suffix)
           `(boundaries ,start . ,(length (car (split-string suffix "[ \t]")))))
          (_
           (let* ((text (romacs-mail-find--people-text field))
                  (people (and text (romacs-mail-find--people text minibuffer)))
                  (all (romacs-mail-find--candidates field people)))
             (dolist (p people)
               (let ((name (gethash "name" p)))
                 (unless (string-empty-p name)
                   (puthash (concat (substring field 0 (1+ (string-search ":" field))) (gethash "address" p))
                            (propertize (concat "  " name) 'face 'completions-annotations)
                            names))))
             (pcase action
               ('nil (if (member field all) t field))
               ('t (if pred (seq-filter pred all) all))
               ('lambda (and (member field all) t))))))))))

;; The table matched its candidates itself (the daemon, people by name):
;; this style shows them unfiltered, wherever the user's styles would
;; not find "Stefan" in "from:monnier@...".
(defun romacs-mail-find--style-try (string _table _pred point)
  "Leave STRING as typed, point at POINT."
  (cons string point))

(defun romacs-mail-find--style-all (string table pred point)
  "Every completion TABLE gives for STRING's last term before POINT."
  (let* ((before (substring string 0 point))
         (bounds (completion-boundaries before table pred ""))
         (all (all-completions before table pred)))
    (when all (nconc all (car bounds)))))

(add-to-list 'completion-styles-alist
             '(romacs-mail-find--style romacs-mail-find--style-try romacs-mail-find--style-all
                                       "Mail query terms as their table found them."))
(add-to-list 'completion-category-defaults '(romacs-mail-query (styles romacs-mail-find--style)))

(defun romacs-mail-find-read-query (prompt &optional initial on-change)
  "Read a mail query with PROMPT, completing its last term; INITIAL is its
start.  ON-CHANGE, when given, is called with the query typed so far
each time typing rests (`romacs-mail-find-live-delay').  RET takes the
query as typed; a completion is taken with the completion UI's insert."
  (let ((timer nil) (sent nil))
    (unwind-protect
        (minibuffer-with-setup-hook
            (lambda ()
              (setq-local romacs-complete-preselect 'prompt)
              (when on-change
                (let ((minibuffer (current-buffer)))
                  (add-hook 'post-command-hook
                            (lambda ()
                              (when timer (cancel-timer timer))
                              (setq timer
                                    (run-with-idle-timer
                                     romacs-mail-find-live-delay nil
                                     (lambda ()
                                       (when (buffer-live-p minibuffer)
                                         (let ((query (string-trim (with-current-buffer minibuffer
                                                                     (minibuffer-contents-no-properties)))))
                                           (unless (or (string-empty-p query) (equal query sent))
                                             (setq sent query)
                                             (funcall on-change query))))))))
                            nil t))))
          (string-trim (completing-read prompt (romacs-mail-find--table)
                                        nil nil initial 'romacs-mail-query-history)))
      (when timer (cancel-timer timer)))))

;;; Hit lines

(defun romacs-mail-find-hit-text (hit face)
  "HIT's snippet in FACE, its spans in `romacs-mail-match'; nil without one.
HIT is a hash table with \"snippet\" and \"spans\" (character offsets)."
  (when-let* ((snippet (and (hash-table-p hit) (gethash "snippet" hit))))
    (let ((text (propertize snippet 'face face)))
      (seq-doseq (span (or (gethash "spans" hit) []))
        (let ((start (aref span 0)) (end (aref span 1)))
          (when (<= 0 start end (length text))
            (add-face-text-property start end 'romacs-mail-match nil text))))
      text)))

(provide 'romacs-mail-find)
;;; romacs-mail-find.el ends here
