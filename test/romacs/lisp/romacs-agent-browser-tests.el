;;; romacs-agent-browser-tests.el --- The browser tools for agents  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

;;; Commentary:

;; The tools' checks and shapes as plain data, and one journey through
;; them on the system's CEF (skipped without it): open, snapshot, type,
;; choose an option, press RET to submit on a hidden page, click a link,
;; go back, close.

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
  (should (equal (romacs-agent-browser--key-press 13) '("Enter" 13 "\r" 0)))
  (should (equal (romacs-agent-browser--key-press 'down) '("ArrowDown" 40 nil 0)))
  (should (equal (romacs-agent-browser--key-press ?A) '("A" 65 "A" 8)))
  (should (equal (romacs-agent-browser--key-press ?\C-a) '("a" 65 nil 2)))
  (should (equal (romacs-agent-browser--key-press 'C-return) '("Enter" 13 nil 2)))
  (should (equal (romacs-agent-browser--key-press ?é) '("é" 0 "é" 0)))
  (should-error (romacs-agent-browser--key-press 'mouse-1) :type 'user-error))

(ert-deftest romacs-agent-browser-element-keeps-what-it-has ()
  (let ((link (romacs-agent-browser--element '(:ref 0 :role "a" :name "Home" :href "https://x/" :rect [0 0 1 1])))
        (box (romacs-agent-browser--element '(:ref 1 :role "input" :name "" :href nil :checked nil)))
        (long (romacs-agent-browser--element (list :ref 2 :role "p" :name (make-string 300 ?x)))))
    (should (equal (gethash "href" link) "https://x/"))
    (should-not (gethash "rect" link))
    (should (eq (gethash "checked" box) :false))
    (should-not (gethash "href" box))
    (should (<= (length (gethash "name" long)) romacs-agent-browser--name-limit))
    (should (<= (length (gethash "href" (romacs-agent-browser--element (list :ref 3 :href (make-string 900 ?h)))))
                romacs-agent-browser--href-limit))))

(ert-deftest romacs-agent-browser-snapshot-pages-its-text ()
  (let ((shaped (romacs-agent-browser--snapshot-object (romacs-mcp--object) nil 0 '("abc" . 10) 4)))
    (should (equal (gethash "text" shaped) "abc"))
    (should (= (gethash "next" shaped) 7))
    (should (eq (gethash "next_from" shaped) :null)))
  (should (eq (gethash "next" (romacs-agent-browser--snapshot-object (romacs-mcp--object) nil 0 '("abc" . 7) 4)) :null))
  (let* ((elements (cl-loop for n below (+ romacs-agent-browser--element-limit 5) collect (list :ref n :role "a" :name "")))
         (first (romacs-agent-browser--snapshot-object (romacs-mcp--object) elements 0 '("" . 0) 0))
         (rest (romacs-agent-browser--snapshot-object (romacs-mcp--object) elements (gethash "next_from" first) '("" . 0) 0)))
    (should (= (length (gethash "elements" first)) romacs-agent-browser--element-limit))
    (should (= (gethash "next_from" first) romacs-agent-browser--element-limit))
    (should (= (length (gethash "elements" rest)) 5))
    (should (eq (gethash "next_from" rest) :null))))

(ert-deftest romacs-agent-browser-head-prefers-the-document ()
  (let ((head (romacs-agent-browser--head-object 3 '(:url "u" :title "" :loading nil) ["u2" "T"] nil)))
    (should (equal (gethash "title" head) "T"))
    (should (eq (gethash "loading" head) :false)))
  (let ((head (romacs-agent-browser--head-object 3 '(:url "u" :title "S" :loading t) nil "asks")))
    (should (equal (gethash "title" head) "S"))
    (should (equal (gethash "note" head) "asks")))
  (should (string-prefix-p "The page is dead" (gethash "note" (romacs-agent-browser--head-object 3 '(:url "u" :dead t) nil "x")))))

(ert-deftest romacs-agent-browser-an-act-settles-once-its-load-is-over ()
  (should-not (romacs-agent-browser--settled-p 'cross nil t))
  (should-not (romacs-agent-browser--settled-p 'gone t t))
  (should (romacs-agent-browser--settled-p 'gone nil nil))
  (should-not (romacs-agent-browser--settled-p nil nil nil))
  (should (romacs-agent-browser--settled-p nil nil t))
  (should (romacs-agent-browser--settled-p 'same nil t))
  (should-not (romacs-agent-browser--settled-p nil t t)))

(ert-deftest romacs-agent-browser-idle-pages-are-the-unused ()
  (should (equal (romacs-agent-browser--idle '((1 . 0.0) (2 . 90.0)) 100.0 50) '(1))))

;;;; A journey on the system's CEF

(defun romacs-agent-browser-tests--answer (result)
  "RESULT, a tool's value or deferred answer, once it is in."
  (if (not (eq (car-safe result) 'romacs-mcp--deferred))
      result
    (let ((until (+ (float-time) 40)) answer)
      (while (not (setq answer (funcall (nth 1 result))))
        (when (> (float-time) until) (error "No answer"))
        (romacs--browser-dispatch)
        (sleep-for 0.02))
      (car answer))))

(defun romacs-agent-browser-tests--call (function &rest pairs)
  "FUNCTION's answer to the arguments PAIRS make."
  (romacs-agent-browser-tests--answer (funcall function (apply #'romacs-mcp--object pairs))))

(defun romacs-agent-browser-tests--ref (snapshot role)
  "The ref of SNAPSHOT's first element of ROLE."
  (gethash "ref" (seq-find (lambda (element) (equal (gethash "role" element) role)) (gethash "elements" snapshot))))

(ert-deftest romacs-agent-browser-journey-on-cef ()
  (unless (file-exists-p "/usr/lib/cef/libcef.so") (ert-skip "no CEF at /usr/lib/cef"))
  (unless (file-executable-p (expand-file-name "romacs-browser" invocation-directory)) (ert-skip "no browser helper"))
  (let* ((dir (make-temp-file "romacs-agent-browser" t))
         (url (lambda (name) (concat "file://" (expand-file-name name dir))))
         (romacs-browser-cef-path '("/usr/lib/cef"))
         page)
    (write-region "<!doctype html><title>Two</title><p>second page</p><a href=\"one.html\">home</a>" nil
                  (expand-file-name "two.html" dir))
    (write-region (concat "<!doctype html><title>One</title><p>first page</p>"
                          "<form action=\"two.html\"><input name=q></form><a href=\"two.html\">go two</a>"
                          "<select id=s><option value=a>Apple</option><option value=b>Banana</option></select>")
                  nil (expand-file-name "one.html" dir))
    (unwind-protect
        (let ((opened (romacs-agent-browser-tests--call #'romacs-agent-browser--open "url" (funcall url "one.html"))))
          (setq page (gethash "page" opened))
          (should (equal (gethash "title" opened) "One"))
          (should (gethash page romacs-agent-browser--opened))
          (should (memq page (append (mapcar (lambda (p) (gethash "page" p))
                                             (gethash "pages" (romacs-agent-browser--pages nil)))
                                     nil)))
          (let ((snapshot (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page)))
            (should (string-match-p "first page" (gethash "text" snapshot)))
            (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "type"
                                              "ref" (romacs-agent-browser-tests--ref snapshot "input") "text" "hello")
            (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "select"
                                              "ref" (romacs-agent-browser-tests--ref snapshot "select") "text" "Banana")
            (should (equal (gethash "value" (romacs-agent-browser-tests--call #'romacs-agent-browser--eval "page" page
                                                                               "expression" "document.querySelector('#s').value"))
                           "b"))
            ;; A page the session hides holds the browser's own keys: a press is no such key.
            (romacs-browser--hidden page t)
            (let ((pressed (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "press"
                                                             "ref" (romacs-agent-browser-tests--ref snapshot "input")
                                                             "text" "RET")))
              (should (equal (gethash "title" pressed) "Two"))
              (should (string-suffix-p "two.html?q=hello" (gethash "url" pressed)))))
          (let* ((snapshot (romacs-agent-browser-tests--call #'romacs-agent-browser--snapshot "page" page))
                 (clicked (romacs-agent-browser-tests--call #'romacs-agent-browser--act "page" page "action" "click"
                                                            "ref" (romacs-agent-browser-tests--ref snapshot "a"))))
            (should (equal (gethash "title" clicked) "One")))
          (should (equal (gethash "title" (romacs-agent-browser-tests--call #'romacs-agent-browser--navigate
                                                                            "page" page "go" "back"))
                         "Two"))
          (should (file-exists-p (gethash "path" (romacs-agent-browser-tests--call #'romacs-agent-browser--screenshot
                                                                                   "page" page))))
          (romacs-agent-browser-tests--call #'romacs-agent-browser--close "page" page)
          (should-not (romacs-agent-browser--buffer page))
          (should-not (gethash page romacs-agent-browser--opened)))
      (when-let* ((buffer (and page (romacs-agent-browser--buffer page)))) (kill-buffer buffer))
      (romacs-browser-shutdown)
      (romacs--browser-dispatch)
      (delete-directory dir t))))

(provide 'romacs-agent-browser-tests)
;;; romacs-agent-browser-tests.el ends here
