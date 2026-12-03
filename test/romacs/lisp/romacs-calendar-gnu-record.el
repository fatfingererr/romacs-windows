;;; romacs-calendar-gnu-record.el --- Record GNU's dates, diary sexps, holidays, agenda and invitations  -*- lexical-binding: t; -*-

;; The cases and the functions that compute their answers, shared by the
;; recorder and `romacs-calendar-tests'.  Run from the repository root
;; with the pinned oracle:
;;   TZ=UTC "$ROMACS_GNU_ORACLE" -Q --batch \
;;     -l test/romacs/lisp/romacs-calendar-gnu-record.el \
;;     -f romacs-calendar-gnu-record > test/romacs/lisp/romacs-calendar-gnu.eld

(require 'cl-lib)
(require 'calendar)
(require 'cal-iso)
(require 'diary-lib)
(require 'holidays)

(defconst romacs-calendar-record--directory
  (expand-file-name "romacs-calendar-resources"
                    (file-name-directory (or load-file-name buffer-file-name)))
  "Where the agenda and invitation fixtures are.")

(defun romacs-calendar-record--sweep-days ()
  "Absolute days to convert: a stride over years 1 to 2400 and the days
round the turns of years and of February in leap and century years."
  (let ((days (number-sequence 1 (calendar-absolute-from-gregorian '(12 31 2400)) 2003)))
    (dolist (year '(1 4 100 1600 1899 1900 1901 1999 2000 2001 2023 2024 2025 2026 2099 2100 2101))
      (dolist (base (list (list 1 1 year) (list 3 1 year)))
        (let ((abs (calendar-absolute-from-gregorian base)))
          (dolist (offset (number-sequence -6 6))
            (when (> (+ abs offset) 0) (push (+ abs offset) days))))))
    (sort (delete-dups days) #'<)))

(defun romacs-calendar-record-dates ()
  "Each sweep day as (ABS GREGORIAN ISO DAY-OF-WEEK DAY-NUMBER BACK ISO-BACK)."
  (mapcar (lambda (abs)
            (let* ((date (calendar-gregorian-from-absolute abs))
                   (iso (calendar-iso-from-absolute abs)))
              (list abs date iso (calendar-day-of-week date) (calendar-day-number date)
                    (calendar-absolute-from-gregorian date) (calendar-iso-to-absolute iso))))
          (romacs-calendar-record--sweep-days)))

(defconst romacs-calendar-record--string-dates
  '((1 1 1) (2 29 2000) (3 1 1900) (12 31 1999) (1 1 2000) (7 4 2026)
    (12 3 2026) (12 25 2026) (2 28 2100) (9 11 2401))
  "Dates whose strings are recorded under each date style.")

(defun romacs-calendar-record-strings ()
  "Date strings under each style: full, abbreviated, without day name,
the day of the year, the ISO date, and the month and day names."
  (cl-loop for style in '(american european iso)
           collect
           (let ((calendar-date-style style)
                 (calendar-date-display-form
                  (symbol-value (intern (format "calendar-%s-date-display-form" style)))))
             (cons style
                   (mapcar (lambda (date)
                             (list date (calendar-date-string date) (calendar-date-string date t)
                                   (calendar-date-string date nil t) (calendar-day-of-year-string date)
                                   (calendar-iso-date-string date) (calendar-day-name date)
                                   (calendar-day-name date t) (calendar-day-name date 'header)
                                   (calendar-month-name (car date)) (calendar-month-name (car date) t)
                                   (calendar-date-is-valid-p date)))
                           romacs-calendar-record--string-dates)))))

(defun romacs-calendar-record-named-days ()
  "`calendar-nth-named-day' over months, weekdays and counts, with and
without a base day."
  (cl-loop for year in '(2024 2026 2100) nconc
           (cl-loop for month from 1 to 12 nconc
                    (cl-loop for n in '(1 2 -1 5 -5) nconc
                             (cl-loop for dayname in '(0 3 6)
                                      collect (list n dayname month year
                                                    (calendar-nth-named-day n dayname month year)
                                                    (calendar-nth-named-day n dayname month year 15)))))))

(defconst romacs-calendar-record--sexps
  '((iso "(diary-anniversary 1990 12 3)" "Alice turns %d")
    (iso "(diary-anniversary 2000 2 29)" "Leap %d%s")
    (iso "(diary-anniversary 12 25)" "No year")
    (american "(diary-anniversary 12 3 1990)" "Alice turns %d")
    (european "(diary-anniversary 3 12 1990)" "Alice turns %d")
    (iso "(diary-block 2026 12 14 2026 12 16)" "Conference")
    (american "(diary-block 12 30 2026 1 2 2027)" "New year block")
    (iso "(diary-cyclic 10 2026 11 28)" "Every ten days, %d%s time")
    (european "(diary-cyclic 3 1 1 2027)" "Every third day %d")
    (iso "(diary-date t t 15)" "Mid-month")
    (iso "(diary-date 2027 '(1 2) t)" "January and February 2027")
    (american "(diary-date 12 '(24 25 26) t)" "Christmas days")
    (iso "(diary-float 12 4 1)" "First Thursday of December")
    (iso "(diary-float t 1 -1)" "Last Monday of the month")
    (iso "(diary-float '(1 2) 0 2)" "Second Sunday, January or February")
    (iso "(diary-float 12 1 1 30)" "First Monday on or after December 30")
    (iso "(diary-float 1 5 -1 3)" "Last Friday on or before January 3")
    (iso "(diary-float 11 4 4)" "Thanksgiving"))
  "Diary sexps: the date style their arguments are in, the sexp, and the entry.")

(defun romacs-calendar-record-sexps ()
  "For each sexp, the days from December 2026 through February 2028 it
applies on, as (ABS . RESULT)."
  (let ((first (calendar-absolute-from-gregorian '(12 1 2026)))
        (last (calendar-absolute-from-gregorian '(2 29 2028))))
    (mapcar (pcase-lambda (`(,style ,sexp ,entry))
              (let ((calendar-date-style style))
                (list style sexp
                      (cl-loop for abs from first to last
                               for result = (diary-sexp-entry
                                             sexp entry (calendar-gregorian-from-absolute abs))
                               when result collect (cons abs result)))))
            romacs-calendar-record--sexps)))

(defun romacs-calendar-record--holiday-days (all)
  "The holidays of 2024 through 2030, each day's as (ABS HOLIDAYS),
with `calendar-christian-all-holidays-flag' ALL."
  (let* ((calendar-christian-all-holidays-flag all)
         (calendar-holidays (append holiday-general-holidays holiday-local-holidays
                                    holiday-other-holidays holiday-christian-holidays)))
    (cl-loop for abs from (calendar-absolute-from-gregorian '(1 1 2024))
             to (calendar-absolute-from-gregorian '(12 31 2030))
             for holidays = (calendar-check-holidays (calendar-gregorian-from-absolute abs))
             when holidays collect (list abs holidays))))

(defun romacs-calendar-record-holidays ()
  "The holidays of 2024 through 2030, without and with the Christian
holidays all shown."
  (list (romacs-calendar-record--holiday-days nil)
        (romacs-calendar-record--holiday-days t)))

(defvar org-agenda-files)
(defvar org-agenda-span)
(defvar org-agenda-start-on-weekday)
(defvar org-agenda-use-time-grid)
(defvar org-agenda-include-diary)
(defvar org-agenda-window-setup)
(defvar org-agenda-sticky)
(defvar org-agenda-buffer-name)
(declare-function org-agenda-list "org-agenda" (&optional arg start-day span with-hour))

(defun romacs-calendar-record-agenda ()
  "The text of the agenda over the fixture's four weeks from 2026-11-30,
on a 2026-12-03 frozen for Org."
  (require 'org-agenda)
  (let* ((file (expand-file-name "agenda.org" romacs-calendar-record--directory))
         (today (calendar-absolute-from-gregorian '(12 3 2026)))
         (org-agenda-files (list file))
         (org-agenda-span 28)
         (org-agenda-start-on-weekday 1)
         (org-agenda-use-time-grid nil)
         (org-agenda-include-diary nil)
         (org-agenda-window-setup 'current-window)
         (org-agenda-sticky nil)
         (calendar-date-style 'iso)
         (calendar-debug-sexp t)
         (calendar-christian-all-holidays-flag nil)
         (calendar-holidays (append holiday-general-holidays holiday-local-holidays
                                    holiday-other-holidays holiday-christian-holidays)))
    (cl-letf (((symbol-function 'org-today) (lambda () today)))
      (save-window-excursion
        (org-agenda-list nil today 28)
        (prog1 (buffer-substring-no-properties (point-min) (point-max))
          (kill-buffer))))))

(defun romacs-calendar-record-invitation (style)
  "The fixture invitation as notmuch shows a text/calendar part: imported
with `icalendar-import-buffer' into a new file, under date STYLE."
  (let ((calendar-date-style style)
        (file (make-temp-file "romacs-calendar-ical")))
    (unwind-protect
        (with-temp-buffer
          (insert-file-contents (expand-file-name "invite.ics" romacs-calendar-record--directory))
          (goto-char (point-min))
          (while (re-search-forward "\r\n" nil t) (replace-match "\n" nil nil))
          (with-suppressed-warnings ((obsolete icalendar-import-buffer))
            (unless (icalendar-import-buffer file t)
              (error "Import failed")))
          (with-current-buffer (find-buffer-visiting file)
            (prog1 (buffer-substring-no-properties (point-min) (point-max))
              (set-buffer-modified-p nil)
              (kill-buffer))))
      (delete-file file))))

(defun romacs-calendar-record-invitations ()
  "The invitation under each date style."
  (require 'icalendar)
  (mapcar (lambda (style) (cons style (romacs-calendar-record-invitation style)))
          '(iso american european)))

(defun romacs-calendar-gnu-record ()
  "Print every record, as an alist, to standard output."
  (set-time-zone-rule "UTC")
  (let ((print-length nil) (print-level nil) (print-escape-newlines t))
    (prin1 `((dates . ,(romacs-calendar-record-dates))
             (strings . ,(romacs-calendar-record-strings))
             (named-days . ,(romacs-calendar-record-named-days))
             (sexps . ,(romacs-calendar-record-sexps))
             (holidays . ,(romacs-calendar-record-holidays))
             (agenda . ,(romacs-calendar-record-agenda))
             (invitations . ,(romacs-calendar-record-invitations))))
    (terpri)))

(provide 'romacs-calendar-gnu-record)

;;; romacs-calendar-gnu-record.el ends here
