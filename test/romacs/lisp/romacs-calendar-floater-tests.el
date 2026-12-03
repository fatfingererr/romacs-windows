;;; romacs-calendar-floater-tests.el --- The calendar floater, and Org's use of it  -*- lexical-binding: t; -*-

;; The calendar buffer the floater shows, driven as the floater's keys,
;; Org's date prompt and Lisp drive it.  In batch nothing shows; the
;; buffer and its state are the same.

(require 'ert)
(require 'calendar-floater)
(require 'org)
(require 'org-agenda)
(require 'ox-icalendar)

(defconst romacs-calendar-floater-tests--agenda
  (expand-file-name "romacs-calendar-resources/agenda.org"
                    (file-name-directory (or load-file-name buffer-file-name)))
  "The Org file of diary sexps, holidays and dated items.")

(defmacro romacs-calendar-floater-tests--on (today &rest body)
  "Run BODY on TODAY, (MONTH DAY YEAR), with a new calendar buffer, killed after."
  (declare (indent 1))
  `(cl-letf (((symbol-function 'calendar-current-date) (lambda (&optional _) ',today)))
     (when (get-buffer calendar-buffer) (kill-buffer calendar-buffer))
     (unwind-protect (progn ,@body)
       (calendar-exit t))))

(defun romacs-calendar-floater-tests--cell (date)
  "The calendar buffer's cell of DATE: its text, column, and the faces of
its last digit."
  (with-current-buffer calendar-buffer
    (save-excursion
      (goto-char (point-min))
      (let ((match (text-property-search-forward 'calendar-date date #'equal)))
        (goto-char (prop-match-beginning match))
        (list (buffer-substring-no-properties (point) (prop-match-end match))
              (current-column)
              (ensure-list (get-text-property (+ 2 (point)) 'face)))))))

(defun romacs-calendar-floater-tests--fields (ics name)
  "The values of the NAME lines of the iCalendar text ICS, in order."
  (let (values (start 0))
    (while (string-match (concat "^" (regexp-quote name) ":\\(.*\\)$") ics start)
      (push (match-string 1 ics) values)
      (setq start (match-end 0)))
    (nreverse values)))

(ert-deftest romacs-calendar-floater-opens-on-today ()
  "`calendar' leaves the calendar buffer current, today selected."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (with-temp-buffer
      (calendar)
      (should (equal (buffer-name) calendar-buffer))
      (should (derived-mode-p 'calendar-mode))
      (should (equal (calendar-cursor-to-date) '(12 3 2026))))))

(ert-deftest romacs-calendar-floater-moves ()
  "Motions cross months and years and keep the day, or the month's last,
whatever buffer is current."
  (romacs-calendar-floater-tests--on (1 31 2024)
    (calendar)
    (with-temp-buffer
      (calendar-forward-day 1)
      (should (equal (calendar-cursor-to-date) '(2 1 2024)))
      (calendar-goto-today)
      (calendar-forward-month 1)
      (should (equal (calendar-cursor-to-date) '(2 29 2024)))
      (calendar-forward-year 1)
      (should (equal (calendar-cursor-to-date) '(2 28 2025)))
      (calendar-backward-week 1)
      (should (equal (calendar-cursor-to-date) '(2 21 2025)))
      (calendar-scroll-right 2)
      (should (equal (calendar-cursor-to-date) '(12 21 2024)))
      (calendar-scroll-calendar-left)
      (should (equal (calendar-cursor-to-date) '(3 21 2025)))
      (calendar-backward-day 21)
      (should (equal (calendar-cursor-to-date) '(2 28 2025))))))

(ert-deftest romacs-calendar-floater-runs-the-move-hook ()
  "`calendar-move-hook' runs once a move, the new day selected."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (calendar)
    (let* ((seen nil)
           (calendar-move-hook (list (lambda () (push (calendar-cursor-to-date) seen)))))
      (calendar-forward-week 1)
      (should (equal seen '((12 10 2026)))))))

(ert-deftest romacs-calendar-floater-draws-the-month ()
  "Days sit under their weekday from `calendar-week-start-day'; today, the
selected day and holidays are marked; the footer names the selected day
and its holidays."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (let ((calendar-holidays '((holiday-fixed 12 25 "Christmas"))))
      (dolist (case '((0 9 21) (1 5 17)))
        (pcase-let ((`(,start ,first ,christmas) case))
          (let ((calendar-week-start-day start))
            (when (get-buffer calendar-buffer) (kill-buffer calendar-buffer))
            (calendar)
            (calendar-goto-date '(12 25 2026))
            (should (string-match-p "December 2026" (buffer-string)))
            (should (equal (nth 1 (romacs-calendar-floater-tests--cell '(12 1 2026))) first))
            (pcase-let ((`(,text ,column ,faces) (romacs-calendar-floater-tests--cell '(12 25 2026))))
              (should (equal text (concat " 25" (alist-get 'holiday calendar-floater-glyphs))))
              (should (equal column christmas))
              (should (memq 'calendar-selected faces)))
            (should (memq 'calendar-today (nth 2 (romacs-calendar-floater-tests--cell '(12 3 2026)))))
            (should (string-search "Friday, December 25, 2026" (buffer-string)))
            (should (string-search "Christmas" (buffer-string)))))))))

(ert-deftest romacs-calendar-floater-picks-the-day ()
  "RET closes the floater and gives the selected day to `calendar-pick-function'."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (let* ((picked nil)
           (calendar-pick-function (lambda (date) (setq picked date))))
      (calendar)
      (calendar-forward-day 2)
      (calendar-floater-pick)
      (should (equal picked '(12 5 2026))))))

(ert-deftest romacs-calendar-floater-picks-the-agenda-by-default ()
  "The default pick shows the Org agenda of the day, its diary sexps in."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (let ((org-agenda-files (list romacs-calendar-floater-tests--agenda))
          (org-agenda-window-setup 'current-window)
          (org-agenda-sticky nil)
          (calendar-date-style 'iso))
      (save-window-excursion
        (calendar)
        (calendar-goto-date '(12 15 2026))
        (calendar-floater-pick)
        (should (derived-mode-p 'org-agenda-mode))
        (should (string-search "Conference" (buffer-string)))
        (should (string-search "Mid-month review" (buffer-string)))
        (kill-buffer)))))

(ert-deftest romacs-calendar-org-read-date-moves-the-floater ()
  "Org's date prompt shows the month of its default; its calendar keys
move it, and the answer is the day they reach."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (let ((org-read-date-popup-calendar t)
          (seen nil))
      (cl-letf (((symbol-function 'read-string)
                 (lambda (&rest _)
                   (push (calendar-cursor-to-date) seen)
                   (org-calendar-forward-day)
                   (org-calendar-forward-week)
                   (org-calendar-forward-month)
                   (push (calendar-cursor-to-date) seen)
                   "")))
        (should (equal (org-read-date nil nil nil nil (encode-time 0 0 12 10 12 2026))
                       "2027-01-18"))
        (should (equal (nreverse seen) '((12 10 2026) (1 18 2027))))))))

(ert-deftest romacs-calendar-org-read-date-takes-the-picked-day ()
  "A day picked in the floater is Org's answer."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (let ((org-read-date-popup-calendar t))
      (cl-letf (((symbol-function 'read-string)
                 (lambda (&rest _)
                   (with-current-buffer calendar-buffer
                     (calendar-goto-date '(2 14 2027))
                     (org-calendar-select))
                   "")))
        (should (equal (org-read-date) "2027-02-14"))))))

(ert-deftest romacs-calendar-org-read-date-follows-typed-dates ()
  "The floater shows the date typed text gives, without taking it as the
calendar's answer."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (calendar)
    (let ((org-ans2 nil))
      (org-read-date--follow (decode-time (encode-time 0 0 12 24 12 2026)))
      (should (equal (calendar-cursor-to-date) '(12 24 2026)))
      (should-not org-ans2))))

(ert-deftest romacs-calendar-org-agenda-lists-holidays ()
  "The agenda's holiday command lists the holidays of the month at point
and the months either side."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (let ((org-agenda-files (list romacs-calendar-floater-tests--agenda))
          (org-agenda-window-setup 'current-window)
          (org-agenda-sticky nil)
          (calendar-date-style 'iso)
          (calendar-holidays '((holiday-fixed 12 25 "Christmas") (holiday-fixed 1 1 "New Year's Day")
                               (holiday-fixed 3 1 "Spring"))))
      (save-window-excursion
        (org-agenda-list nil (calendar-absolute-from-gregorian '(12 3 2026)) 1)
        (goto-char (next-single-property-change (point-min) 'day))
        (org-agenda-holidays)
        (with-current-buffer "*Holidays*"
          (should (string-search "December 25" (buffer-string)))
          (should (string-search "New Year's Day" (buffer-string)))
          (should-not (string-search "Spring" (buffer-string)))
          (kill-buffer))
        (kill-buffer)))))

(ert-deftest romacs-calendar-org-icalendar-exports-sexps-by-day ()
  "A sexp entry exports as an all-day event on each day it applies."
  (romacs-calendar-floater-tests--on (12 3 2026)
    (let* ((org-icalendar-sexp-days 60)
           (calendar-date-style 'iso)
           (line (org-icalendar-transcode-diary-sexp "%%(diary-float t 1 -1) Last Monday" "UID" "unused"))
           (stamp (org-icalendar-transcode-diary-sexp "<%%(diary-anniversary 1990 12 3)>" "UID" "Alice turns %d")))
      (should (equal (romacs-calendar-floater-tests--fields line "DTSTART;VALUE=DATE") '("20261228" "20270125")))
      (should (equal (romacs-calendar-floater-tests--fields line "UID") '("UID-20261228" "UID-20270125")))
      (should (equal (romacs-calendar-floater-tests--fields line "SUMMARY") '("Last Monday" "Last Monday")))
      (should (equal (romacs-calendar-floater-tests--fields stamp "SUMMARY") '("Alice turns 36")))
      (should (equal (romacs-calendar-floater-tests--fields stamp "DTEND;VALUE=DATE") '("20261204"))))))

(provide 'romacs-calendar-floater-tests)

;;; romacs-calendar-floater-tests.el ends here
