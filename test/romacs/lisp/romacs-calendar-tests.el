;;; romacs-calendar-tests.el --- Dates, diary sexps, holidays, agenda and invitations against GNU  -*- lexical-binding: t; -*-

;; Each test computes what romacs-calendar-gnu-record.el computes and
;; compares it with what the pinned GNU recorded there
;; (romacs-calendar-gnu.eld).

(require 'ert)

(let ((directory (file-name-directory (or load-file-name buffer-file-name))))
  (load (expand-file-name "romacs-calendar-gnu-record.el" directory) nil t)
  (defconst romacs-calendar-tests--gnu
    (with-temp-buffer
      (insert-file-contents (expand-file-name "romacs-calendar-gnu.eld" directory))
      (read (current-buffer)))
    "What the pinned GNU recorded, by case."))

(defun romacs-calendar-tests--gnu (key)
  "GNU's record of KEY."
  (alist-get key romacs-calendar-tests--gnu))

(defmacro romacs-calendar-tests--in-utc (&rest body)
  "Run BODY with the time zone UTC, as the recorder ran."
  (declare (indent 0))
  `(let ((zone (getenv "TZ")))
     (unwind-protect (progn (set-time-zone-rule "UTC") ,@body)
       (set-time-zone-rule zone))))

(defun romacs-calendar-tests--first-difference (ours gnus)
  "The first pair of elements of lists OURS and GNUS that differ, or nil."
  (cl-loop for a in ours for b in gnus
           unless (equal a b) return (list :ours a :gnu b)))

(ert-deftest romacs-calendar-dates-match-gnu ()
  "Gregorian and ISO conversions of the date sweep are GNU's."
  (let ((ours (romacs-calendar-record-dates))
        (gnus (romacs-calendar-tests--gnu 'dates)))
    (should (equal (length ours) (length gnus)))
    (should-not (romacs-calendar-tests--first-difference ours gnus))))

(ert-deftest romacs-calendar-strings-match-gnu ()
  "Date strings and names under each date style are GNU's."
  (let ((ours (romacs-calendar-record-strings))
        (gnus (romacs-calendar-tests--gnu 'strings)))
    (should-not (romacs-calendar-tests--first-difference ours gnus))
    (should (equal ours gnus))))

(ert-deftest romacs-calendar-named-days-match-gnu ()
  "`calendar-nth-named-day' is GNU's."
  (should-not (romacs-calendar-tests--first-difference
               (romacs-calendar-record-named-days) (romacs-calendar-tests--gnu 'named-days))))

(ert-deftest romacs-calendar-diary-sexps-match-gnu ()
  "`diary-anniversary', `diary-block', `diary-cyclic', `diary-date' and
`diary-float' apply on GNU's days, with GNU's text, in each date style."
  (let ((ours (romacs-calendar-record-sexps))
        (gnus (romacs-calendar-tests--gnu 'sexps)))
    (should (equal (length ours) (length romacs-calendar-record--sexps)))
    (should-not (romacs-calendar-tests--first-difference ours gnus))))

(ert-deftest romacs-calendar-holidays-match-gnu ()
  "`calendar-check-holidays' gives GNU's holidays for 2024 to 2030, with
and without all the Christian holidays."
  (let ((ours (romacs-calendar-record-holidays))
        (gnus (romacs-calendar-tests--gnu 'holidays)))
    (should-not (romacs-calendar-tests--first-difference (car ours) (car gnus)))
    (should-not (romacs-calendar-tests--first-difference (cadr ours) (cadr gnus)))
    (should (equal ours gnus))))

(ert-deftest romacs-calendar-agenda-matches-gnu ()
  "An agenda over diary sexps, holidays, scheduled and deadline items is
GNU's, line for line."
  (should (equal (split-string (romacs-calendar-tests--in-utc (romacs-calendar-record-agenda)) "\n")
                 (split-string (romacs-calendar-tests--gnu 'agenda) "\n"))))

(defconst romacs-calendar-tests--gnu-weekly-end
  '((iso "2027 2 1)" . "2027 1 25)")
    (american "2 1 2027)" . "1 25 2027)")
    (european "1 2 2027)" . "25 1 2027)"))
  "GNU's block for a weekly event of COUNT 4 from January 4 ends on
February 1, a fifth occurrence; the reader ends it on the fourth.  By
style: GNU's end, and the reader's.")

(defun romacs-calendar-tests--gnu-invitation (style)
  "GNU's invitation under STYLE, its weekly block ended on the last
occurrence (`romacs-calendar-tests--gnu-weekly-end')."
  (pcase-let ((`(,gnu . ,ours) (alist-get style romacs-calendar-tests--gnu-weekly-end)))
    (string-replace gnu ours (alist-get style (romacs-calendar-tests--gnu 'invitations)))))

(ert-deftest romacs-calendar-invitation-matches-gnu ()
  "An invitation imported as notmuch shows a text/calendar part reads as
GNU's in each date style, the weekly event's last day corrected."
  (romacs-calendar-tests--in-utc
    (require 'icalendar)
    (dolist (style '(iso american european))
      (should (equal (romacs-calendar-record-invitation style)
                     (romacs-calendar-tests--gnu-invitation style))))))

(ert-deftest romacs-calendar-invitation-through-notmuch ()
  "The text/calendar part handler of notmuch, as it calls the reader: CRLF
to LF, import into a new file, read the visited buffer back."
  (romacs-calendar-tests--in-utc
    (require 'icalendar)
    (let ((calendar-date-style 'iso)
          (file (make-temp-file "notmuch-ical")))
      (unwind-protect
          (let ((shown (with-temp-buffer
                         (insert-file-contents-literally
                          (expand-file-name "invite.ics" romacs-calendar-record--directory))
                         (goto-char (point-min))
                         (while (re-search-forward "\r\n" nil t) (replace-match "\n" nil nil))
                         (should (icalendar-import-buffer file t))
                         (set-buffer (find-buffer-visiting file))
                         (prog1 (buffer-substring (point-min) (point-max))
                           (set-buffer-modified-p nil)
                           (kill-buffer (current-buffer))))))
            (should (equal shown (romacs-calendar-tests--gnu-invitation 'iso))))
        (delete-file file)))))

(provide 'romacs-calendar-tests)

;;; romacs-calendar-tests.el ends here
