;;; romacs-list-tabulated-tests.el --- Tabulated lists as Romacs lists -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later
;; Maintainer: Thanos Apollo <public@thanosapollo.org>
(require 'ert)
(require 'cl-lib)
(require 'tabulated-list)
(require 'hl-line)
(defvar hl-line-mode)
(defvar hl-line-overlay)

(define-derived-mode romacs-list-tabulated-tests-mode tabulated-list-mode "Fruit"
  "A tabulated list for the tests."
  (setq tabulated-list-format [("Name" 8 t) ("Colour" 6 t)]
        tabulated-list-padding 2
        tabulated-list-sort-key '("Name"))
  (tabulated-list-init-header))

(defmacro romacs-list-tabulated-tests--with (entries &rest body)
  "BODY in a printed test list of ENTRIES."
  (declare (indent 1))
  `(with-temp-buffer
     (romacs-list-tabulated-tests-mode)
     (setq tabulated-list-entries ,entries)
     (tabulated-list-print)
     ,@body))

(defun romacs-list-tabulated-tests--fruit ()
  (list (list 'apple (vector "apple" "red")) (list 'lime (vector "lime" "green")) (list 'fig (vector "fig" "purple"))))

(defun romacs-list-tabulated-tests--ids ()
  (mapcar (lambda (row) (plist-get row :id)) (romacs-list-shown-rows)))

(ert-deftest romacs-list-tabulated-an-entry-s-line-is-a-row ()
  (romacs-list-tabulated-tests--with (romacs-list-tabulated-tests--fruit)
    (should (derived-mode-p 'romacs-list-mode))
    (should (equal (buffer-substring-no-properties (point-min) (point-max))
                   "  apple    red\n  fig      purple\n  lime     green\n"))
    (should (equal (romacs-list-tabulated-tests--ids) '(apple fig lime)))
    (should (eq (plist-get (romacs-list-row) :id) 'apple))
    (romacs-list-next 2)
    (should (eq (tabulated-list-get-id) 'lime))
    ;; Highlighted where a print leaves point, with no command run, in
    ;; the selected window showing it.
    (should hl-line-mode)
    (save-window-excursion
      (set-window-buffer nil (current-buffer))
      (move-to-column 5)
      (tabulated-list-print t)
      (should (= (current-column) 5))
      (should (= (overlay-start hl-line-overlay) (line-beginning-position))))))

(ert-deftest romacs-list-tabulated-a-tagged-row-is-still-a-row ()
  (romacs-list-tabulated-tests--with (romacs-list-tabulated-tests--fruit)
    (tabulated-list-put-tag "D")
    (should (eq (plist-get (romacs-list-row) :id) 'apple))
    (tabulated-list-set-col 0 "APPLE")
    (should (eq (plist-get (romacs-list-row) :id) 'apple))
    (should (equal (romacs-list-tabulated-tests--ids) '(apple fig lime)))))

(ert-deftest romacs-list-tabulated-a-row-whose-only-column-was-set-is-a-row ()
  (with-temp-buffer
    (romacs-list-tabulated-tests-mode)
    (setq tabulated-list-format [("Name" 8 t)] tabulated-list-padding 0
          tabulated-list-entries (list (list 'apple (vector "apple")) (list 'fig (vector "fig"))))
    (tabulated-list-print)
    (tabulated-list-set-col 0 "APPLE")
    (should (eq (plist-get (romacs-list-row) :id) 'apple))
    (should (equal (romacs-list-tabulated-tests--ids) '(apple fig)))
    (romacs-list-goto 'apple)
    (should (= (point) (point-min)))
    (romacs-list-next 1)
    (should (eq (tabulated-list-get-id) 'fig))
    (romacs-list-previous 1)
    (should (eq (tabulated-list-get-id) 'apple))
    ;; A field on its first character: still the line's row.
    (tabulated-list-set-col 0 (propertize "APPLE" 'field 'name 'front-sticky t))
    (should (eq (plist-get (romacs-list-row) :id) 'apple))
    (should (equal (romacs-list-tabulated-tests--ids) '(apple fig)))
    (romacs-list-goto 'apple)
    (should (= (point) (point-min)))))

(ert-deftest romacs-list-tabulated-updating-prints-as-gnu-does ()
  (romacs-list-tabulated-tests--with (romacs-list-tabulated-tests--fruit)
    (forward-line 1)
    (tabulated-list-put-tag "D")
    (let ((marker (copy-marker (+ (point) 4))))
      (setq tabulated-list-entries
            (cons (list 'kiwi (vector "kiwi" "brown")) (assq-delete-all 'apple tabulated-list-entries)))
      (tabulated-list-print t t)
      ;; The unchanged entry keeps its line, its tag and a marker in it.
      (should (equal (buffer-substring-no-properties (point-min) (point-max))
                     "D fig      purple\n  kiwi     brown\n  lime     green\n"))
      (should (= marker (+ (point-min) 4)))
      (should (equal (romacs-list-tabulated-tests--ids) '(fig kiwi lime))))))

(ert-deftest romacs-list-tabulated-a-printer-of-its-own-prints-no-rows ()
  (romacs-list-tabulated-tests--with nil
    (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit)
          tabulated-list-printer (lambda (id cols) (insert (format "%s:%s\n" id (aref cols 1)))))
    (tabulated-list-print)
    (should (equal (buffer-substring-no-properties (point-min) (point-max)) "apple:red\nfig:purple\nlime:green\n"))
    (should-not (romacs-list-shown-rows))))

;;; Native printing: the same as Lisp's

(defun romacs-list-tabulated-tests--runs ()
  "The buffer's text and, character by character, its properties, sorted
by name, consecutive equal ones as one run (START END PLIST)."
  (let ((runs nil))
    (dotimes (i (- (point-max) (point-min)))
      (let* ((at (+ (point-min) i))
             (props (text-properties-at at))
             (pairs (sort (cl-loop for (k v) on props by #'cddr collect (cons k v))
                          (lambda (a b) (string< (car a) (car b))))))
        (if (and runs (equal (nth 2 (car runs)) pairs))
            (setcar (cdar runs) (1+ at))
          (push (list at (1+ at) pairs) runs))))
    (cons (buffer-string) (nreverse runs))))

(defun romacs-list-tabulated-tests--print (native format padding entries)
  "ENTRIES printed with FORMAT and PADDING, NATIVE or in Lisp: the
buffer's runs (`romacs-list-tabulated-tests--runs') and the ids of the
rows Lisp printed."
  (with-temp-buffer
    (romacs-list-tabulated-tests-mode)
    (setq tabulated-list-format format tabulated-list-padding padding
          tabulated-list-sort-key nil tabulated-list-entries entries)
    (let* ((tabulated-list--native native) (lisp nil)
           (print-row (symbol-function 'tabulated-list--print-row)))
      (cl-letf (((symbol-function 'tabulated-list--print-row)
                 (lambda (row) (push (aref row 0) lisp) (funcall print-row row))))
        (tabulated-list-print))
      (list (romacs-list-tabulated-tests--runs) (nreverse lisp)))))

(defun romacs-list-tabulated-tests--same (format padding entries &optional lisp)
  "Native and Lisp print ENTRIES with FORMAT and PADDING the same; only the
rows LISP names take Lisp."
  (let ((native (romacs-list-tabulated-tests--print t format padding entries))
        (gnu (romacs-list-tabulated-tests--print nil format padding entries)))
    (should (equal (car native) (car gnu)))
    (should (equal (cadr native) lisp))))

(defconst romacs-list-tabulated-tests--words
  (list (list 1 ["apple" "red" "fruit"]) (list 2 ["fig" "" "a very long description"])
        (list 3 ["kiwifruit-longer" "green-ish" "x"]) (list 4 ["" "x" ""])))

(ert-deftest romacs-list-tabulated-native-prints-as-lisp-does ()
  (dolist (padding '(0 1 2 7))
    (dolist (pad '(0 1 2))
      (ert-info ((format "padding %d, :pad-right %d" padding pad))
        (romacs-list-tabulated-tests--same
         (vector (list "Name" 8 t :pad-right pad) (list "Colour" 6 t :pad-right pad) (list "Kind" 4 nil))
         padding romacs-list-tabulated-tests--words)))))

(ert-deftest romacs-list-tabulated-native-right-aligned-and-last-columns ()
  (romacs-list-tabulated-tests--same
   [("Size" 5 t :right-align t) ("Name" 8 t) ("Count" 6 t :right-align t)] 2
   (list (list 1 ["12" "apple" "7"]) (list 2 ["123456" "fig" "1234567890"])))
  ;; A last column is never cut, nor padded.
  (romacs-list-tabulated-tests--same
   [("Name" 4 t) ("Note" 3 nil)] 0
   (list (list 1 ["ab" "a long last column"]) (list 2 ["abcdefgh" "x"]))))

(ert-deftest romacs-list-tabulated-native-ellipses-and-dots ()
  (dolist (ellipsis '("…" "..." ""))
    (let ((truncate-string-ellipsis ellipsis))
      (ert-info ((format "ellipsis %S" ellipsis))
        (romacs-list-tabulated-tests--same
         [("Name" 6 t) ("Note" 5 nil)] 1
         (list (list 1 ["abc.de.fghij" "x"]) (list 2 ["ab...?!cdefg" "y"])
               (list 3 ["a…b…cdefghi" "z"]) (list 4 ["abcdef" "fits"]) (list 5 ["abcdefg" "w"])))))))

(ert-deftest romacs-list-tabulated-native-wide-and-right-to-left-text ()
  ;; CJK cut mid-character; right-to-left text marked in Lisp.
  (romacs-list-tabulated-tests--same
   [("Name" 5 t) ("Note" 4 nil)] 2
   (list (list 1 ["漢字漢字漢字" "あい"]) (list 2 ["שלום עולם" "x"]) (list 3 ["ok" "y"]))
   '(2)))

(ert-deftest romacs-list-tabulated-native-column-face-under-the-cell-s ()
  (romacs-list-tabulated-tests--same
   [("Name" 8 t :face bold) ("Note" 4 nil :face italic)] 0
   (list (list 1 (vector (concat "ap" (propertize "pl" 'face 'error) "e") "x"))
         (list 2 (vector "a-long-name" (propertize "y" 'help-echo "own")))))
  (romacs-list-tabulated-tests--with nil
    (setq tabulated-list-format [("Name" 8 t :face bold) ("Note" 4 nil)]
          tabulated-list-entries (list (list 1 (vector (concat "ap" (propertize "pl" 'face 'error) "e") "x"))))
    (tabulated-list-print)
    (should (eq (get-text-property 3 'face) 'bold))
    (should (eq (get-text-property 5 'face) 'error))
    (should (equal (tabulated-list--help-echo nil (current-buffer) 3) "Name: apple"))))

(ert-deftest romacs-list-tabulated-native-buttons-images-and-borrowing ()
  (romacs-list-tabulated-tests--same
   [("Name" 6 t) ("Act" 6 nil :face bold) ("Note" 3 nil)] 0
   (list (list 1 (vector "a" '("press" action ignore) "x"))
         (list 2 (vector "b" '("styled" face italic help-echo "mine") "y"))
         (list 3 (vector "c" '(image :type xpm :data "") "z")))
   '(3))
  ;; A cell wider than its column before a right-aligned one: Lisp lends
  ;; it the next column's spare room.
  (romacs-list-tabulated-tests--same
   [("Name" 4 t) ("Size" 6 t :right-align t) ("Note" 3 nil)] 0
   (list (list 1 ["ab" "1" "x"]) (list 2 ["abcdefg" "2" "y"]) (list 3 ["cd" "3" "z"]))
   '(2)))

(ert-deftest romacs-list-tabulated-a-row-at-a-time-prints-natively ()
  (romacs-list-tabulated-tests--with (romacs-list-tabulated-tests--fruit)
    (let ((whole (romacs-list-tabulated-tests--runs)) (inhibit-read-only t))
      (erase-buffer)
      (dolist (entry (list (list 'apple ["apple" "red"]) (list 'fig ["fig" "purple"]) (list 'lime ["lime" "green"])))
        (apply #'tabulated-list-print-entry entry))
      (should (equal (romacs-list-tabulated-tests--runs) whole)))))

;;; The header

(ert-deftest romacs-list-tabulated-header-faces ()
  (romacs-list-tabulated-tests--with (romacs-list-tabulated-tests--fruit)
    (setq tabulated-list-format [("Name" 8 t) ("Colour" 6 t) ("Kind" 4 nil)])
    (tabulated-list-init-header)
    (let* ((header (nth 2 header-line-format))
           (face (lambda (text) (get-text-property (string-search text header) 'face header))))
      (should (eq (funcall face "Name") 'tabulated-list-header-sort))
      (should (eq (funcall face "▼") 'tabulated-list-sort-indicator))
      (should (equal (get-text-property (string-search "▼" header) 'tabulated-list-column-name header) "Name"))
      (should (eq (get-text-property (string-search "▼" header) 'mouse-face header) 'tabulated-list-header-hover))
      (should (eq (funcall face "Colour") 'tabulated-list-header))
      (should (eq (funcall face "Kind") 'tabulated-list-header))
      (should-not (get-text-property (string-search "Kind" header) 'mouse-face header)))))

(ert-deftest romacs-list-tabulated-a-right-aligned-sorted-header-leads-with-its-indicator ()
  ;; The label ends where its cells do; a wide indicator glyph no longer
  ;; runs into the next column's label.
  (romacs-list-tabulated-tests--with (list (list 1 ["123" "foo"]))
    (setq tabulated-list-format [("PID" 7 t :right-align t) ("Buffer" 22 t)]
          tabulated-list-sort-key '("PID"))
    (tabulated-list-init-header)
    (let* ((header (nth 2 header-line-format)) (at (string-search "▼" header)))
      (should (string-match-p "▼  PID *Buffer" (substring-no-properties header)))
      ;; A space of its own after the indicator, however wide it draws,
      ;; then one aligned where the label starts (padding 2, then 7 - 3).
      (should (eq (aref header (1+ at)) ?\s))
      (should-not (get-text-property (1+ at) 'display header))
      (should (eq (get-text-property (1+ at) 'face header) 'tabulated-list-sort-indicator))
      (should (equal (get-text-property (+ 2 at) 'display header)
                     '(space :align-to (+ header-line-indent-width 6)))))
    ;; Room for the indicator but not a space: the aligned one alone.
    (setq tabulated-list-format [("PID" 5 t :right-align t) ("Buffer" 22 t)])
    (tabulated-list-init-header)
    (let* ((header (nth 2 header-line-format)) (at (string-search "▼" header)))
      (should (equal (get-text-property (1+ at) 'display header)
                     '(space :align-to (+ header-line-indent-width 4)))))
    ;; No room for it: the label alone, sorted by its face.
    (setq tabulated-list-format [("Count" 5 t :right-align t) ("Buffer" 22 t)]
          tabulated-list-sort-key '("Count"))
    (tabulated-list-init-header)
    (let ((header (nth 2 header-line-format)))
      (should-not (string-search "▼" header))
      (should (eq (get-text-property (string-search "Count" header) 'face header) 'tabulated-list-header-sort)))))

;;; The row at point out of focus

(defun romacs-list-tabulated-tests--row-in (window)
  "The face of the row at point of WINDOW, unfocused, and where it starts;
nil when WINDOW has none."
  (when-let* ((overlay (cdr (assq window romacs-list--inactive-ovs))))
    (should (eq (overlay-get overlay 'window) window))
    (list (overlay-get overlay 'face) (overlay-start overlay))))

(ert-deftest romacs-list-tabulated-an-unfocused-row-is-calmer ()
  ;; Two lists side by side: the unselected one's row at point is calmer.
  (let ((list (generate-new-buffer "tabulated")) (other (generate-new-buffer "other")))
    (unwind-protect
        (save-window-excursion
          (delete-other-windows)
          (switch-to-buffer list)
          (romacs-list-tabulated-tests-mode)
          (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
          (tabulated-list-print)
          (should (memq #'romacs-list--focus window-selection-change-functions))
          (should (memq #'romacs-list--focus window-buffer-change-functions))
          (should (eq (overlay-get hl-line-overlay 'face) 'romacs-list-row))
          (should (eq (overlay-get hl-line-overlay 'window) (selected-window)))
          ;; A list made in the background leaves the shown one's highlight.
          (with-current-buffer other
            (romacs-list-tabulated-tests-mode)
            (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
            (tabulated-list-print))
          (should (overlay-buffer hl-line-overlay))
          (let ((window (selected-window)))
            (select-window (split-window))
            (switch-to-buffer other)
            ;; As the command loop then highlights the selected list.
            (hl-line-highlight)
            (with-current-buffer list
              (romacs-list--focus window)
              ;; Its own row, calmer, in its window alone; the focused
              ;; row's overlay shows in the selected window, not here.
              (should (equal (romacs-list-tabulated-tests--row-in window) (list 'romacs-list-row-inactive 1)))
              ;; The selected list's took the focused highlight from it.
              (should-not (and hl-line-overlay (eq (overlay-get hl-line-overlay 'window) window))))
            (select-window window)
            (with-current-buffer list
              (hl-line-highlight)
              (romacs-list--focus window)
              (should (eq (overlay-get hl-line-overlay 'window) window))
              (should-not romacs-list--inactive-ovs))))
      (kill-buffer list)
      (kill-buffer other))))

(ert-deftest romacs-list-tabulated-a-list-printed-then-shown-is-focused ()
  ;; Printed while another buffer is selected, as `list-packages' prints
  ;; before showing: calm, until shown in the selected window.
  (let ((list (generate-new-buffer "tabulated")))
    (unwind-protect
        (save-window-excursion
          (delete-other-windows)
          (with-current-buffer list
            (romacs-list-tabulated-tests-mode)
            (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
            (tabulated-list-print)
            (should-not romacs-list--inactive-ovs))
          (switch-to-buffer list)
          ;; As the window's buffer change and the next command run them.
          (romacs-list--focus (selected-window))
          (hl-line-highlight)
          (should (eq (overlay-get hl-line-overlay 'face) 'romacs-list-row))
          (should (eq (overlay-get hl-line-overlay 'window) (selected-window))))
      (kill-buffer list))))

(ert-deftest romacs-list-tabulated-two-windows-of-one-list ()
  ;; Each window showing one list has its own row at point: the selected
  ;; one's focused, the other's calmer, and selecting swaps them.
  (let ((list (generate-new-buffer "tabulated")))
    (unwind-protect
        (save-window-excursion
          (delete-other-windows)
          (switch-to-buffer list)
          (romacs-list-tabulated-tests-mode)
          (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
          (tabulated-list-print)
          (let* ((top (selected-window)) (bottom (split-window))
                 (first (point-min))
                 (third (save-excursion (goto-char (point-min)) (forward-line 2) (point))))
            (set-window-point bottom third)
            (romacs-list--focus)
            (should (eq (overlay-get hl-line-overlay 'window) top))
            (should (= (overlay-start hl-line-overlay) first))
            (should (equal (romacs-list-tabulated-tests--row-in bottom) (list 'romacs-list-row-inactive third)))
            (should-not (romacs-list-tabulated-tests--row-in top))
            (select-window bottom)
            (hl-line-highlight)
            (romacs-list--focus)
            (should (eq (overlay-get hl-line-overlay 'window) bottom))
            (should (= (overlay-start hl-line-overlay) third))
            (should (equal (romacs-list-tabulated-tests--row-in top) (list 'romacs-list-row-inactive first)))
            (should-not (romacs-list-tabulated-tests--row-in bottom))
            ;; A window that leaves the list takes its row along.
            (delete-window top)
            (romacs-list--focus)
            (should-not romacs-list--inactive-ovs)))
      (kill-buffer list))))

(ert-deftest romacs-list-tabulated-focus-back-highlights-the-row-anew ()
  ;; Selecting back a window showing the list, with no command after,
  ;; highlights its row at point there: another buffer's took it away.
  (let ((list (generate-new-buffer "tabulated")) (other (generate-new-buffer "other")))
    (unwind-protect
        (save-window-excursion
          (delete-other-windows)
          (switch-to-buffer list)
          (romacs-list-tabulated-tests-mode)
          (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
          (tabulated-list-print)
          (forward-line 1)
          (let ((window (selected-window)) (row (point)))
            (select-window (split-window))
            (switch-to-buffer other)
            (with-current-buffer list (hl-line-unhighlight))
            (select-window window)
            (with-current-buffer list
              (romacs-list--focus window)
              (should (overlay-buffer hl-line-overlay))
              (should (= (overlay-start hl-line-overlay) row))
              (should (eq (overlay-get hl-line-overlay 'window) window)))))
      (kill-buffer list)
      (kill-buffer other))))

(ert-deftest romacs-list-tabulated-scrolling-another-window-moves-its-row ()
  ;; `scroll-other-window' moves the other window's point and fires no
  ;; selection or buffer change: the scroll hook moves its calmer row.
  (let ((list (generate-new-buffer "tabulated")))
    (unwind-protect
        (save-window-excursion
          (delete-other-windows)
          (switch-to-buffer list)
          (romacs-list-tabulated-tests-mode)
          (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
          (tabulated-list-print)
          (should (memq #'romacs-list--scrolled window-scroll-functions))
          (let ((bottom (split-window))
                (third (save-excursion (goto-char (point-min)) (forward-line 2) (point))))
            (romacs-list--focus)
            (should (equal (romacs-list-tabulated-tests--row-in bottom) (list 'romacs-list-row-inactive (point-min))))
            (set-window-point bottom third)
            (run-window-scroll-functions bottom)
            (should (equal (romacs-list-tabulated-tests--row-in bottom) (list 'romacs-list-row-inactive third)))
            ;; The selected window's scrolling leaves the others' alone.
            (romacs-list--scrolled (selected-window) (point-min))
            (should (= 1 (length romacs-list--inactive-ovs)))))
      (kill-buffer list))))

(ert-deftest romacs-list-tabulated-no-unfocused-row-without-a-highlight ()
  ;; A list that turns `hl-line-mode' off draws its own row at point, as
  ;; mail's do: it gets no calmer row in its other windows.
  (let ((list (generate-new-buffer "tabulated")))
    (unwind-protect
        (save-window-excursion
          (delete-other-windows)
          (switch-to-buffer list)
          (romacs-list-tabulated-tests-mode)
          (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
          (tabulated-list-print)
          (let ((bottom (split-window)))
            (romacs-list--focus)
            (should (romacs-list-tabulated-tests--row-in bottom))
            (hl-line-mode -1)
            (should-not romacs-list-multiline)
            (romacs-list--focus)
            (should-not romacs-list--inactive-ovs)
            (select-window bottom)
            (romacs-list--focus)
            (romacs-list--scrolled (next-window) (point-min))
            (should-not romacs-list--inactive-ovs)
            (should-not (seq-some (lambda (overlay) (eq (overlay-get overlay 'face) 'romacs-list-row-inactive))
                                  (overlays-in (point-min) (point-max))))))
      (kill-buffer list))))

;;; Rows that take Lisp

(ert-deftest romacs-list-tabulated-rows-after-lisp-rows-print-natively ()
  ;; Right-to-left names take Lisp, a row each; the plain rows after them
  ;; still print natively, however many Lisp rows came one after another.
  (let ((lisp 0)
        (entries (append (cl-loop for id from 1 to 3 collect (list id (vector (format "שלום%d" id) "x")))
                         (cl-loop for id from 4 to 30 collect (list id (vector (format "n%02d" id) "y")))
                         (list (list 31 (vector "שלום" "z")) (list 32 (vector "n32" "y"))))))
    (romacs-list-tabulated-tests--with nil
      (setq tabulated-list-sort-key nil tabulated-list-entries entries)
      (let ((print (symbol-function 'tabulated-list--print-entry-lisp)))
        (cl-letf (((symbol-function 'tabulated-list--print-entry-lisp)
                   (lambda (&rest args) (setq lisp (1+ lisp)) (apply print args))))
          (tabulated-list-print)))
      (should (= lisp 4))
      (should (equal (romacs-list-tabulated-tests--ids) (number-sequence 1 32))))))

;;; Sorting, filtering, widening

(ert-deftest romacs-list-tabulated-sorting-by-text-is-stable-as-gnu-s ()
  (let ((entries (list (list 1 ["b" "1"]) (list 2 ["a" "2"]) (list 3 ["b" "3"])
                       (list 4 '[("a" action ignore) "4"]) (list 5 ["c" "5"]))))
    (dolist (flip '(nil t))
      (romacs-list-tabulated-tests--with (copy-sequence entries)
        (setq tabulated-list-sort-key (cons "Name" flip))
        (tabulated-list-print)
        (let ((ours (romacs-list-tabulated-tests--ids))
              (gnu (mapcar #'car (sort (copy-sequence entries)
                                       (let ((less (lambda (a b) (string< (let ((x (aref (cadr a) 0))) (if (stringp x) x (car x)))
                                                                          (let ((x (aref (cadr b) 0))) (if (stringp x) x (car x)))))))
                                         (if flip (lambda (a b) (funcall less b a)) less))))))
          (should (equal ours gnu)))))))

(ert-deftest romacs-list-tabulated-an-unsortable-column-has-no-sorter ()
  (with-temp-buffer
    (romacs-list-tabulated-tests-mode)
    (setq tabulated-list-format [("Name" 8 t) ("Kind" 4 nil)]
          tabulated-list-sort-key '("Kind" . t))
    (should-not (tabulated-list--get-sorter))
    (setq tabulated-list-entries (romacs-list-tabulated-tests--fruit))
    (tabulated-list-print)
    (should (equal (romacs-list-tabulated-tests--ids) '(apple lime fig)))))

(ert-deftest romacs-list-tabulated-a-filter-shows-the-entries-it-matches ()
  (romacs-list-tabulated-tests--with (romacs-list-tabulated-tests--fruit)
    (should (eq (keymap-lookup tabulated-list-mode-map "/") #'tabulated-list-filter))
    (tabulated-list--set-filter "re")
    (should (equal (romacs-list-tabulated-tests--ids) '(apple lime)))
    (should (= (length tabulated-list-entries) 3))
    ;; Shown as Romacs's lists show theirs, " /re".
    (should (eq (car mode-line-process) tabulated-list--lighter))
    (tabulated-list--set-filter "")
    (should (equal (romacs-list-tabulated-tests--ids) '(apple fig lime)))
    (should-not tabulated-list--filter)))

(ert-deftest romacs-list-tabulated-widening-the-column-at-point ()
  (romacs-list-tabulated-tests--with (list (list 1 ["averyverylongname" "red"]))
    ;; On the truncated cell's hidden tail: still its column.
    (goto-char (+ (point-min) 2 7))
    (tabulated-list-widen-current-column 3)
    (should (= (nth 1 (aref tabulated-list-format 0)) 11))
    (should (= (nth 1 (aref tabulated-list-format 1)) 6))))

;;; romacs-list-tabulated-tests.el ends here
