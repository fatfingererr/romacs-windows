;;; romacs-agent-browser-tests.el --- The browser tools for agents  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; The tools' checks, shapes and waits as plain data, and one journey
;; through them on the system's CEF (skipped without it): open, snapshot
;; (no password's value), type and clear a field, choose an option, click
;; what asks the user, open a popup that stays hidden, press RET to submit
;; on a hidden page, click a submit button and a link, go back, close.

;;; Code:

(require 'ert)
(require 'cl-lib)
(require 'romacs-agent-browser)
(require 'romacs-browser-hint)

(declare-function romacs-browser--hidden "prims/browser.rs" (id flag))

;;;; Checks and shapes

(ert-deftest romacs-agent-browser-check-act-refuses-what-cannot-be-done ()
  (should-error (romacs-agent-browser--check-act "hover" 1 nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-act "click" nil nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-act "type" 1 nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-act "select" 1 nil) :type 'user-error)
  (should-not (romacs-agent-browser--check-act "click" 0 nil))
  (should-not (romacs-agent-browser--check-act "press" nil "RET")))

(ert-deftest romacs-agent-browser-check-move-needs-one-way-it-can-go ()
  (should-error (romacs-agent-browser--check-move nil nil nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-move "a" "back" nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-move nil "sideways" nil) :type 'user-error)
  (should-error (romacs-agent-browser--check-move nil "back" '(:can-go-back nil)) :type 'user-error)
  (should-not (romacs-agent-browser--check-move nil "back" '(:can-go-back t)))
  (should-not (romacs-agent-browser--check-move nil "reload" nil))
  (should-not (romacs-agent-browser--check-move "https://example.org" nil nil)))

(ert-deftest romacs-agent-browser-keys-are-emacs-keys ()
  (should (equal (romacs-agent-browser--keys "RET") '(13)))
  (should (equal (romacs-agent-browser--keys "a <down>") '(97 down)))
  (should-error (romacs-agent-browser--keys "") :type 'user-error))

(ert-deftest romacs-agent-browser-key-presses-are-the-pages ()
  (cl-flet ((press (keys) (romacs-agent-browser--key-press (aref (key-parse keys) 0))))
    (should (equal (press "RET") '("Enter" 13 "\r" 0)))
    (should (equal (press "<down>") '("ArrowDown" 40 nil 0)))
    (should (equal (press "A") '("A" 65 "A" 8)))
    (should (equal (press "C-a") '("a" 65 nil 2)))
    (should (equal (press "C-RET") '("Enter" 13 nil 2)))
    (should (equal (press "M-RET") '("Enter" 13 nil 1)))
    (should (equal (press "C-TAB") '("Tab" 9 nil 2)))
    (should (equal (press "<C-return>") '("Enter" 13 nil 2)))
    (should (equal (press "<backtab>") '("Tab" 9 "\t" 8)))
    (should (equal (press "<f5>") '("F5" 116 nil 0)))
    (should (equal (press "SPC") '(" " 32 " " 0)))
    (should (equal (press "!") '("!" 49 "!" 8)))
    (should (equal (press "?") '("?" #xBF "?" 8)))
    (should (equal (press "é") '("é" 0 "é" 0)))
    (should-error (press "s-a") :type 'user-error)
    (should-error (press "<mouse-1>") :type 'user-error)))

(ert-deftest romacs-agent-browser-element-keeps-what-it-has ()
  (let ((link (romacs-agent-browser--element '(:ref 0 :role "a" :name "Home" :href "https://x/")))
        (box (romacs-agent-browser--element '(:ref 1 :role "input" :name "" :checked nil)))
        (list (romacs-agent-browser--element '(:ref 2 :role "select" :name "" :value "b" :options ["a" "b"]))))
    (should (equal (gethash "href" link) "https://x/"))
    (should (eq (gethash "checked" box) :false))
    (should-not (gethash "href" box))
    (should-not (gethash "value" box))
    (should (equal (gethash "options" list) ["a" "b"]))))

(ert-deftest romacs-agent-browser-snapshot-pages-its-text-and-elements ()
  (let ((shaped (romacs-agent-browser--snapshot-object
                 3 '(:loading nil) '(:url "u" :title "T" :elements [(:ref 0 :role "a" :name "x")] :next 1
                                     :text "abc" :textLength 10)
                 4)))
    (should (equal (gethash "text" shaped) "abc"))
    (should (= (gethash "offset" shaped) 4))
    (should (= (gethash "next" shaped) 7))
    (should (= (gethash "next_from" shaped) 1))
    (should (= (length (gethash "elements" shaped)) 1))
    (should (eq (gethash "loading" shaped) :false)))
  (let ((last (romacs-agent-browser--snapshot-object 3 '(:loading t) '(:text "abc" :textLength 7 :elements []) 4)))
    (should (eq (gethash "next" last) :null))
    (should (eq (gethash "next_from" last) :null))
    (should (eq (gethash "loading" last) t))))

(ert-deftest romacs-agent-browser-head-prefers-the-document ()
  (let ((head (romacs-agent-browser--head-object 3 '(:url "u" :title "" :loading nil) ["u2" "T"] nil)))
    (should (equal (gethash "title" head) "T"))
    (should (eq (gethash "loading" head) :false)))
  (let ((head (romacs-agent-browser--head-object 3 '(:url "u" :title "S" :loading t) nil "asks")))
    (should (equal (gethash "title" head) "S"))
    (should (equal (gethash "note" head) "asks")))
  (should (string-prefix-p "The page is dead" (gethash "note" (romacs-agent-browser--head-object 3 '(:url "u" :dead t) nil "x")))))

(ert-deftest romacs-agent-browser-a-watch-hears-its-page ()
  (let ((heard (lambda (watch &rest events)
                 (dolist (event events watch)
                   (setq watch (romacs-agent-browser--heard watch (car event) (cdr event)))))))
    (should (equal (funcall heard nil '(state :loading nil)) nil))
    (should (equal (funcall heard nil '(state :loading t)) '(:started t)))
    (should (plist-get (funcall heard nil '(state :loading t) '(state :loading nil)) :loaded))
    (should (plist-get (funcall heard nil '(load-failed)) :loaded))
    (should (eq (plist-get (funcall heard nil '(crashed)) :gone) 'crashed))
    (should (equal (plist-get (funcall heard nil '(prompt :message "Sure?")) :asked) "Sure?"))))

(ert-deftest romacs-agent-browser-a-wait-ends-on-its-load-or-its-deadline ()
  (let ((session '(:kind session :until 30 :until-start 30))
        (act '(:kind act :until 30 :until-start 2)))
    (should (eq (romacs-agent-browser--verdict session 1 nil) 'wait))
    (should (eq (romacs-agent-browser--verdict (append '(:loaded t) session) 1 nil) 'wait))
    (should (eq (romacs-agent-browser--verdict (append '(:loaded t) session) 1 t) 'done))
    (should (eq (romacs-agent-browser--verdict session 30 nil) 'late))
    (should (eq (romacs-agent-browser--verdict act 1 nil) 'wait))
    (should (eq (romacs-agent-browser--verdict act 2 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:started t) act) 3 nil) 'extend))
    (should (eq (romacs-agent-browser--verdict (append '(:started t) act) 30 nil) 'late))
    (should (eq (romacs-agent-browser--verdict (append '(:started t :loaded t) act) 3 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:gone closed) session) 1 nil) 'done))
    (should (eq (romacs-agent-browser--verdict (append '(:asked "?") act) 1 nil) 'done))
    (should (equal (romacs-agent-browser--note '(:gone closed) 'done) "The page closed"))
    (should (string-prefix-p "Still loading" (romacs-agent-browser--note nil 'late)))
    (should-not (romacs-agent-browser--note nil 'done))))

(ert-deftest romacs-agent-browser-only-loading-acts-wait ()
  (should (= (romacs-agent-browser--act-start "click" 'loads) romacs-agent-browser--click-start))
  (should-not (romacs-agent-browser--act-start "click" t))
  (should-not (romacs-agent-browser--act-start "type" t))
  (should-not (romacs-agent-browser--act-start "select" t))
  (should (= (romacs-agent-browser--act-start "press" nil) romacs-agent-browser--press-start)))

(ert-deftest romacs-agent-browser-idle-pages-are-the-unused ()
  (should (equal (romacs-agent-browser--idle '((1 . 0.0) (2 . 90.0)) 100.0 50) '(1))))

;;;; A journey on the system's CEF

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

(defun romacs-agent-browser-tests--ref (snapshot role &optional name)
  "The ref of SNAPSHOT's first element of ROLE, named NAME when given."
  (gethash "ref" (seq-find (lambda (element) (and (equal (gethash "role" element) role)
                                                  (or (not name) (equal (gethash "name" element) name))))
                           (gethash "elements" snapshot))))

(defun romacs-agent-browser-tests--value (page expression)
  "The value of EXPRESSION on PAGE."
  (gethash "value" (romacs-agent-browser-tests--call #'romacs-agent-browser--eval "page" page "expression" expression)))

(defun romacs-agent-browser-tests--dispatch (seconds)
  "Deliver the pages' events for SECONDS."
  (let ((until (+ (float-time) seconds)))
    (while (< (float-time) until) (romacs--browser-dispatch) (sleep-for 0.02))))

(ert-deftest romacs-agent-browser-journey-on-cef ()
  (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
  (unless (file-executable-p (expand-file-name "romacs-browser" invocation-directory)) (ert-skip "no browser helper"))
  (let* ((dir (make-temp-file "romacs-agent-browser" t))
         (url (lambda (name) (concat "file://" (expand-file-name name dir))))
         (romacs-browser-cef-path '("/usr/lib/cef"))
         (pages nil))
    (write-region "<!doctype html><title>Two</title><p>second page</p><a href=\"one.html\">home</a>" nil
                  (expand-file-name "two.html" dir))
    (write-region (concat "<!doctype html><title>One</title><p>first page</p>"
                          "<form action=\"two.html\"><input name=q><input type=password name=pw value=secret123>"
                          "<button>Send</button></form><a href=\"two.html\">go two</a>"
                          "<a href=\"two.html\" target=\"_blank\">pop</a>"
                          "<button type=button onclick=\"alert('hi')\">warn</button>"
                          "<select id=s><option value=a>Apple</option><option value=b>Banana</option></select>")
                  nil (expand-file-name "one.html" dir))
    (unwind-protect
        (let* ((opened (romacs-agent-browser-tests--call #'romacs-agent-browser--open "url" (funcall url "one.html")))
               (page (gethash "page" opened)))
          (push page pages)
          (should (equal (gethash "title" opened) "One"))
          (should (gethash page romacs-agent-browser--opened))
          (should (memq page (append (mapcar (lambda (p) (gethash "page" p))
                                             (gethash "pages" (romacs-agent-browser--pages nil)))
                                     nil)))
          (let* ((snapshot (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page))
                 (field (romacs-agent-browser-tests--ref snapshot "input"))
                 (act (lambda (&rest pairs)
                        (apply #'romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page pairs))))
            (should (string-match-p "first page" (gethash "text" snapshot)))
            (should-not (string-match-p "secret123" (json-serialize snapshot)))
            (funcall act "action" "type" "ref" field "text" "zz")
            (funcall act "action" "type" "ref" field "text" "")
            (should (equal (romacs-agent-browser-tests--value page "document.forms[0].q.value") ""))
            (funcall act "action" "type" "ref" field "text" "hello")
            (funcall act "action" "select" "ref" (romacs-agent-browser-tests--ref snapshot "select") "text" "Banana")
            (should (equal (romacs-agent-browser-tests--value page "document.querySelector('#s').value") "b"))
            (let ((warned (funcall act "action" "click" "ref" (romacs-agent-browser-tests--ref snapshot "button" "warn"))))
              (should (string-match-p "asks" (gethash "note" warned))))
            (romacs-agent-browser-tests--dispatch 0.5)
            (let ((popped (funcall act "action" "click" "ref" (romacs-agent-browser-tests--ref snapshot "a" "pop"))))
              (should (equal (gethash "title" popped) "One")))
            (romacs-agent-browser-tests--dispatch 2)
            (let ((popup (seq-find (lambda (p) (and (/= (gethash "page" p) page) (eq (gethash "hidden" p) t)))
                                   (gethash "pages" (romacs-agent-browser--pages nil)))))
              (should popup)
              (push (gethash "page" popup) pages)
              (should (string-suffix-p "two.html" (gethash "url" popup))))
            ;; A page the session hides holds the browser's own keys: a press is no such key.
            (romacs-browser--hidden page t)
            (let ((pressed (funcall act "action" "press" "ref" field "text" "RET")))
              (should (equal (gethash "title" pressed) "Two"))
              (should (string-match-p "two.html\\?q=hello" (gethash "url" pressed)))))
          (let* ((snapshot (romacs-agent-browser-tests--call #'romacs-agent-browser--navigate "page" page "go" "back"))
                 (snapshot (progn (should (equal (gethash "title" snapshot) "One"))
                                  (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page)))
                 (sent (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "click"
                                                         "ref" (romacs-agent-browser-tests--ref snapshot "button" "Send"))))
            (should (equal (gethash "title" sent) "Two")))
          (let* ((snapshot (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page))
                 (clicked (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "click"
                                                            "ref" (romacs-agent-browser-tests--ref snapshot "a"))))
            (should (equal (gethash "title" clicked) "One")))
          (should (equal (gethash "title" (romacs-agent-browser-tests--call #'romacs-agent-browser--navigate
                                                                            "page" page "go" "back"))
                         "Two"))
          (let ((shot (gethash "path" (romacs-agent-browser-tests--call #'romacs-agent-browser--screenshot "page" page))))
            (should (file-exists-p shot))
            (delete-file shot))
          (romacs-agent-browser-tests--call #'romacs-agent-browser--close "page" page)
          (should-not (romacs-agent-browser--buffer page))
          (should-not (gethash page romacs-agent-browser--opened)))
      (dolist (page pages)
        (when-let* ((buffer (romacs-agent-browser--buffer page))) (kill-buffer buffer)))
      (romacs-browser-shutdown)
      (romacs--browser-dispatch)
      (delete-directory dir t))))

(ert-deftest romacs-agent-browser-show-keeps-the-refs-on-cef ()
  (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
  (unless (file-executable-p (expand-file-name "romacs-browser" invocation-directory)) (ert-skip "no browser helper"))
  (let ((file (make-temp-file "romacs-agent-browser" nil ".html" "<!doctype html><title>One</title><input>"))
        (romacs-browser-cef-path '("/usr/lib/cef"))
        page)
    (unwind-protect
        (let* ((opened (romacs-agent-browser-tests--call #'romacs-agent-browser--open "url" (concat "file://" file)))
               (snapshot (progn (setq page (gethash "page" opened))
                                (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page))))
          (romacs-agent-browser-tests--call #'romacs-agent-browser--show-tool "page" page)
          (should (eq (buffer-local-value 'major-mode (romacs-agent-browser--buffer page)) 'romacs-browser-mode))
          (should-not (string-prefix-p " " (buffer-name (romacs-agent-browser--buffer page))))
          (should-not (gethash page romacs-agent-browser--opened))
          (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "type"
                                            "ref" (romacs-agent-browser-tests--ref snapshot "input") "text" "kept")
          (should (equal (romacs-agent-browser-tests--value page "document.querySelector('input').value") "kept")))
      (when-let* ((buffer (and page (romacs-agent-browser--buffer page)))) (kill-buffer buffer))
      (romacs-browser-shutdown)
      (romacs--browser-dispatch)
      (delete-file file))))

(provide 'romacs-agent-browser-tests)
;;; romacs-agent-browser-tests.el ends here
