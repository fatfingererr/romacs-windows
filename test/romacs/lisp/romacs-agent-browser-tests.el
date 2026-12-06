;;; romacs-agent-browser-tests.el --- The browser tools for agents  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; The tools' checks, shapes, waits and question answers as plain data,
;; and journeys through them on the system's CEF (skipped without it):
;; a page read as its elements, text, outline and found words (no
;; password's value, no footnote marks, no repeated links); fields
;; filled in one act and read back; a hidden page's alert and confirm
;; answered without the user; a popup it opens told and kept hidden; RET
;; pressed on a hidden page; a submit button, a link, back; a shown page
;; keeping its refs.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent-browser)
(require 'romacs-browser-read)

(declare-function romacs-browser--hidden "prims/browser.rs" (id flag))
(defvar romacs-browser-dialogs--queue)

;;;; Checks and shapes

(ert-deftest romacs-agent-browser-check-act-refuses-what-cannot-be-done ()
  (should-error (romacs-agent-browser--check-act "hover" 1 nil nil nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-act "click" nil nil nil nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-act "type" 1 nil nil nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-act nil nil nil nil nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-act "click" 1 nil nil "maybe") :type 'user-error)
  (should-error (romacs-agent-browser--check-act nil nil nil (romacs-mcp--object "name" "x") nil) :type 'user-error)
  (should-not (romacs-agent-browser--check-act nil nil nil (romacs-mcp--object "3" "x") nil))
  (should-not (romacs-agent-browser--check-act "click" 0 nil nil "accept"))
  (should-not (romacs-agent-browser--check-act "press" nil "RET" nil nil)))

(ert-deftest romacs-agent-browser-check-move-needs-one-way-it-can-go ()
  (should-error (romacs-agent-browser--check-move nil nil nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-move "a" "back" nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-move nil "sideways" nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-move nil "back" '(:can-go-back nil)) :type 'user-error)
  (should-not (romacs-agent-browser--check-move nil "back" '(:can-go-back t)))
  (should-not (romacs-agent-browser--check-move "https://example.org" nil nil)))

(ert-deftest romacs-agent-browser-fill-values-are-what-a-page-takes ()
  (should (equal (romacs-agent-browser--fill-value "x") "x"))
  (should (equal (romacs-agent-browser--fill-value 7) "7"))
  (should (eq (romacs-agent-browser--fill-value :false) :false))
  (should-error (romacs-agent-browser--fill-value :null) :type 'user-error))

(ert-deftest romacs-agent-browser-a-read-is-its-object ()
  (let ((read (romacs-agent-browser--read-object
               3 '(:loading t) '(:url "u" :title "T" :mutations 4 :quiet 9 :elements "0 link a" :next_from nil))))
    (should (equal (gethash "title" read) "T"))
    (should (eq (gethash "loading" read) t))
    (should (equal (gethash "elements" read) "0 link a"))
    (should (eq (gethash "next_from" read) :null))
    (should-not (gethash "quiet" read))))

(ert-deftest romacs-agent-browser-an-answer-says-what-changed ()
  (let ((before '(:url "u" :title "T" :mutations 4)))
    (should (equal (gethash "changed" (romacs-agent-browser--answer-object 3 nil '(:url "v" :mutations 9) nil nil before nil))
                   "url"))
    (should (equal (gethash "changed" (romacs-agent-browser--answer-object 3 nil '(:url "u" :mutations 9) nil nil before nil))
                   "content"))
    (should (equal (gethash "changed" (romacs-agent-browser--answer-object 3 nil '(:url "u" :mutations 4) nil nil before nil))
                   "nothing")))
  (let ((answer (romacs-agent-browser--answer-object 3 '(:url "s" :title "S") nil "n"
                                                     '(:questions ("alert: hi (accepted)") :opened (7))
                                                     nil '("1 text q = x"))))
    (should (equal (gethash "title" answer) "S"))
    (should (equal (gethash "note" answer) "n"))
    (should (equal (gethash "dialogs" answer) "alert: hi (accepted)"))
    (should (equal (gethash "opened" answer) [7]))
    (should (equal (gethash "fields" answer) "1 text q = x"))
    (should-not (gethash "changed" answer)))
  (should (string-prefix-p "The page is dead"
                           (gethash "note" (romacs-agent-browser--answer-object 3 '(:dead t) nil nil nil nil nil)))))

(ert-deftest romacs-agent-browser-a-hidden-page-answers-its-questions ()
  (should (romacs-agent-browser--question-answer '(:type alert) nil))
  (should (romacs-agent-browser--question-answer '(:type before-unload) nil))
  (should-not (romacs-agent-browser--question-answer '(:type confirm) nil))
  (should (romacs-agent-browser--question-answer '(:type confirm) "accept"))
  (should-not (romacs-agent-browser--question-answer '(:type prompt) "dismiss"))
  (should-not (romacs-agent-browser--question-answer '(:type permission) "accept"))
  (should (equal (romacs-agent-browser--question-line '(:type confirm :message "Sure?") nil) "confirm: Sure? (dismissed)")))

(ert-deftest romacs-agent-browser-a-watch-hears-its-page ()
  (let ((heard (lambda (watch &rest events)
                 (dolist (event events watch)
                   (setq watch (romacs-agent-browser--heard watch (car event) (cdr event)))))))
    (should-not (funcall heard nil '(state :loading nil)))
    (should (plist-get (funcall heard nil '(state :loading t)) :seen-loading))
    (should (plist-get (funcall heard nil '(state :loading t) '(state :loading nil)) :loaded))
    (should-not (plist-get (funcall heard nil '(load-finished) '(state :loading t)) :loaded))
    (should (plist-get (funcall heard nil '(load-failed)) :loaded))
    (should (plist-get (funcall heard '(:before (:url "a")) '(state :url "b")) :moved))
    (should-not (plist-get (funcall heard '(:before (:url "a")) '(state :url "a")) :moved))
    (should (plist-get (funcall heard nil '(popup :popup-page 9)) :opened))
    (should (eq (plist-get (funcall heard nil '(crashed)) :gone) 'crashed))
    (should (equal (plist-get (funcall heard nil '(prompt :message "Sure?")) :asked) "Sure?"))
    (should (equal (plist-get (funcall heard nil '(prompt :message "" :type alert)) :asked) "alert"))))

(ert-deftest romacs-agent-browser-a-wait-ends-on-its-load-or-its-deadline ()
  (let ((session '(:kind session :until 30 :until-start 30))
        (act '(:kind act :until 30 :until-start 2)))
    (should (eq (romacs-agent-browser--verdict session 1 nil) 'wait))
    (should (eq (romacs-agent-browser--verdict (append '(:loaded t) session) 1 nil) 'wait))
    (should (eq (romacs-agent-browser--verdict (append '(:loaded t) session) 1 t) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:loaded t :seen-loading t) session) 1 nil) 'done))
    (should (eq (romacs-agent-browser--verdict session 30 nil) 'late))
    (should (eq (romacs-agent-browser--verdict act 1 nil) 'wait))
    (should (eq (romacs-agent-browser--verdict act 2 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:opened t) act) 1 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:moved t) act) 1 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:started t) act) 3 nil) 'extend))
    (should (eq (romacs-agent-browser--verdict (append '(:started t) act) 30 nil) 'late))
    (should (eq (romacs-agent-browser--verdict (append '(:started t :loaded t) act) 3 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:gone closed) session) 1 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:asked "?") act) 1 nil) 'done))
    (should (equal (romacs-agent-browser--note '(:gone closed) 'done) "The page closed"))
    (should (string-prefix-p "Still loading" (romacs-agent-browser--note nil 'late)))
    (should-not (romacs-agent-browser--note nil 'done))))

(ert-deftest romacs-agent-browser-an-answer-waits-for-its-page-to-settle ()
  (let ((watch '(:settle-by 10.0 :before (:title "Old"))))
    (should (eq (romacs-agent-browser--settle watch '(:quiet 500) 1.0) t))
    (should (= (romacs-agent-browser--settle watch '(:quiet 50) 1.0) 1.1))
    (should (eq (romacs-agent-browser--settle watch '(:quiet 0) 10.0) t))
    (should (= (romacs-agent-browser--settle (append '(:moved t) watch) '(:quiet 500 :title "Old") 1.0) 10.0))
    (should (eq (romacs-agent-browser--settle (append '(:moved t) watch) '(:quiet 500 :title "New") 1.0) t))))

(ert-deftest romacs-agent-browser-only-what-may-load-waits-for-a-load ()
  (should (= (romacs-agent-browser--act-start "click" '(:loads t) nil) romacs-agent-browser--click-start))
  (should (= (romacs-agent-browser--act-start "click" '(:routes t) nil) romacs-agent-browser--click-start))
  (should (= (romacs-agent-browser--act-start "click" nil nil) 0))
  (should (= (romacs-agent-browser--act-start nil nil nil) 0))
  (should (= (romacs-agent-browser--act-start "click" nil t) romacs-agent-browser--question-start))
  (should (= (romacs-agent-browser--act-start "press" nil nil) romacs-agent-browser--press-start)))

(ert-deftest romacs-agent-browser-idle-pages-are-the-unused ()
  (should (equal (romacs-agent-browser--idle '((1 . 0.0) (2 . 90.0)) 100.0 50) '(1))))

;;;; Journeys on the system's CEF

(defun romacs-agent-browser-tests--answer (result)
  "RESULT, a tool's value or deferred answer, once it is in."
  (if (not (eq (car-safe result) 'romacs-mcp--deferred))
      result
    (let ((until (+ (float-time) 40)) answer)
      (unwind-protect
          (while (not (setq answer (funcall (nth 1 result))))
            (when (> (float-time) until) (error "No answer"))
            (romacs--browser-dispatch)
            (sleep-for 0.02))
        (when (nth 3 result) (funcall (nth 3 result))))
      (car answer))))

(defun romacs-agent-browser-tests--call (function &rest pairs)
  "FUNCTION's answer to the arguments PAIRS make."
  (romacs-agent-browser-tests--answer (funcall function (apply #'romacs-mcp--object pairs))))

(defun romacs-agent-browser-tests--ref (lines regexp)
  "The ref of the first of LINES, elements lines, REGEXP matches."
  (let ((line (seq-find (lambda (line) (string-match-p regexp line)) (split-string (or lines "") "\n" t))))
    (and line (string-to-number line))))

(defun romacs-agent-browser-tests--value (page expression)
  "The value of EXPRESSION on PAGE."
  (gethash "value" (romacs-agent-browser-tests--call #'romacs-agent-browser--eval "page" page "expression" expression)))

(defmacro romacs-agent-browser-tests--on-cef (files &rest body)
  "Run BODY with `url', a function of a file's name, over FILES, an
alist (NAME . HTML), on the system's CEF; skip without it."
  (declare (indent 1))
  `(progn
     (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
     (unless (file-executable-p (expand-file-name "romacs-browser" invocation-directory)) (ert-skip "no browser helper"))
     (let* ((dir (make-temp-file "romacs-agent-browser" t))
            (url (lambda (name) (concat "file://" (expand-file-name name dir))))
            (romacs-browser-cef-path '("/usr/lib/cef")))
       (pcase-dolist (`(,name . ,html) ,files) (write-region html nil (expand-file-name name dir)))
       (unwind-protect (progn ,@body)
         (dolist (page (romacs-browser-pages))
           (when-let* ((buffer (romacs-agent-browser--buffer page))) (kill-buffer buffer)))
         (romacs-browser-shutdown)
         (romacs--browser-dispatch)
         (delete-directory dir t)))))

(defconst romacs-agent-browser-tests--one
  (concat "<!doctype html><title>One</title><main><h1>One</h1><p>first page, long enough to be the main part of "
          "this document, as a reader takes the part a page marks main for its text.</p>"
          "<div><h2>Section</h2><a href=\"#section\">edit</a></div><p>second words<a href=\"#n1\">[1]</a></p>"
          "<form action=\"two.html\"><input name=q aria-label=Query><input type=password name=pw value=secret123>"
          "<input type=time name=at aria-label=When><label><input type=checkbox name=c> Box</label>"
          "<select id=s aria-label=Fruit><option value=a>Apple</option><option value=b>Banana</option></select>"
          "<button>Send</button></form>"
          "<a href=\"two.html\">go two</a> <a href=\"two.html\">two again</a> "
          "<a href=\"two.html\" target=\"_blank\">pop</a>"
          "<button type=button onclick=\"alert('hi')\">warn</button>"
          "<button type=button onclick=\"document.title = confirm('Sure?') ? 'yes' : 'no'\">ask</button>"
          "<div tabindex=0>1\n2\n3</div></main>"))

(ert-deftest romacs-agent-browser-journey-on-cef ()
  (romacs-agent-browser-tests--on-cef
      `(("two.html" . "<!doctype html><title>Two</title><p>second page</p><a href=\"one.html\">home</a>")
        ("one.html" . ,romacs-agent-browser-tests--one))
    (let* ((opened (romacs-agent-browser-tests--call #'romacs-agent-browser--open "url" (funcall url "one.html")))
           (page (gethash "page" opened))
           (act (lambda (&rest pairs) (apply #'romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page pairs))))
      (should (equal (gethash "title" opened) "One"))
      (let ((listed (seq-find (lambda (p) (eql (gethash "page" p) page))
                              (gethash "pages" (romacs-agent-browser--pages nil)))))
        (should (eq (gethash "mine" listed) t))
        (should (eq (gethash "hidden" listed) t)))
      (let* ((read (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page))
             (lines (gethash "elements" read))
             (field (romacs-agent-browser-tests--ref lines "text Query")))
        (should (string-match-p "^## Section$" (gethash "text" read)))
        (should-not (string-match-p "Section edit\\|Sectionedit" (gethash "text" read)))
        (should-not (string-match-p "secret123\\|\\[1\\]\\|tabindex\\|clickable" lines))
        (should (string-match-p "link go two -> " lines))
        (should-not (string-match-p "two again" lines))
        (should (string-match-p "link pop -> " lines))
        (should (string-match-p "^@[0-9]+ ## Section$"
                                (gethash "outline" (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot
                                                                                     "page" page "include" "outline"))))
        (let ((found (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page "find" "second")))
          (should (= (gethash "matchCount" found) 1))
          (should (string-match-p "second words" (gethash "matches" found))))
        (let ((filled (funcall act "fill" (romacs-mcp--object (number-to-string field) "hello"
                                                              (number-to-string (romacs-agent-browser-tests--ref lines "time When")) "19:30"
                                                              (number-to-string (romacs-agent-browser-tests--ref lines "checkbox Box")) t
                                                              (number-to-string (romacs-agent-browser-tests--ref lines "select Fruit")) "Banana"))))
          (should (equal (split-string (gethash "fields" filled) "\n")
                         (list (format "%d text Query = hello" field)
                               (format "%d time When = 19:30" (romacs-agent-browser-tests--ref lines "time When"))
                               (format "%d checkbox Box [x]" (romacs-agent-browser-tests--ref lines "checkbox Box"))
                               (format "%d select Fruit = Banana {Apple|Banana}" (romacs-agent-browser-tests--ref lines "select Fruit")))))
          (should (equal (romacs-agent-browser-tests--value page "document.querySelector('#s').value") "b")))
        (funcall act "action" "type" "ref" field "text" "")
        (should (equal (romacs-agent-browser-tests--value page "document.forms[0].q.value") ""))
        (funcall act "action" "type" "ref" field "text" "hello")
        (let ((warned (funcall act "action" "click" "ref" (romacs-agent-browser-tests--ref lines "button warn"))))
          (should (equal (gethash "dialogs" warned) "alert: hi (accepted)"))
          (should-not romacs-browser-dialogs--queue))
        (let ((asked (funcall act "action" "click" "ref" (romacs-agent-browser-tests--ref lines "button ask") "dialog" "accept")))
          (should (equal (gethash "dialogs" asked) "confirm: Sure? (accepted)"))
          (should (equal (gethash "title" asked) "yes")))
        (let* ((popped (funcall act "action" "click" "ref" (romacs-agent-browser-tests--ref lines "link pop")))
               (popup (aref (gethash "opened" popped) 0)))
          (should (equal (gethash "title" popped) "yes"))
          (should (gethash popup romacs-agent-browser--opened)))
        ;; A page the session hides holds the browser's own keys: a press is no such key.
        (romacs-browser--hidden page t)
        (let ((pressed (funcall act "action" "press" "ref" field "text" "RET")))
          (should (equal (gethash "title" pressed) "Two"))
          (should (equal (gethash "changed" pressed) "url"))
          (should (string-match-p "two.html\\?q=hello" (gethash "url" pressed)))))
      ;; Back restores the document as it was, or loads it again.
      (should (member (gethash "title" (romacs-agent-browser-tests--call #'romacs-agent-browser--navigate "page" page "go" "back"))
                      '("yes" "One")))
      (let ((lines (gethash "elements" (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot
                                                                         "page" page "include" "elements"))))
        (should (equal (gethash "title" (funcall act "action" "click" "ref" (romacs-agent-browser-tests--ref lines "button Send")))
                       "Two")))
      (let ((lines (gethash "elements" (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page "find" "home"))))
        (should (equal (gethash "title" (funcall act "action" "click" "ref" (romacs-agent-browser-tests--ref lines "link home")))
                       "One")))
      (let ((shot (gethash "path" (romacs-agent-browser-tests--call #'romacs-agent-browser--screenshot "page" page))))
        (should (file-exists-p shot))
        (delete-file shot))
      (romacs-agent-browser-tests--call #'romacs-agent-browser--close "page" page)
      (should-not (romacs-agent-browser--buffer page))
      (should-not (gethash page romacs-agent-browser--opened)))))

(ert-deftest romacs-agent-browser-show-keeps-the-refs-on-cef ()
  (romacs-agent-browser-tests--on-cef '(("one.html" . "<!doctype html><title>One</title><input aria-label=Q>"))
    (let* ((page (gethash "page" (romacs-agent-browser-tests--call #'romacs-agent-browser--open "url" (funcall url "one.html"))))
           (lines (gethash "elements" (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page))))
      (romacs-agent-browser-tests--call #'romacs-agent-browser--show-tool "page" page)
      (should (eq (buffer-local-value 'major-mode (romacs-agent-browser--buffer page)) 'romacs-browser-mode))
      (should-not (string-prefix-p " " (buffer-name (romacs-agent-browser--buffer page))))
      (should-not (gethash page romacs-agent-browser--opened))
      (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "type"
                                        "ref" (romacs-agent-browser-tests--ref lines "text Q") "text" "kept")
      (should (equal (romacs-agent-browser-tests--value page "document.querySelector('input').value") "kept")))))

(provide 'romacs-agent-browser-tests)
;;; romacs-agent-browser-tests.el ends here
