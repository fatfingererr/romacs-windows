;;; romacs-foreign-tests.el --- C functions called from Lisp  -*- lexical-binding: t; -*-
;; SPDX-License-Identifier: GPL-3.0-or-later

(require 'ert)
(require 'romacs-foreign)

(define-foreign-library romacs-foreign-tests--libm "no-such-library.so" "libm.so.6")
(define-foreign romacs-foreign-tests--cos (romacs-foreign-tests--libm "cos") :double "X's cosine." (x :double))
(define-foreign romacs-foreign-tests--strlen (nil "strlen") :size nil (text :string))
(define-foreign romacs-foreign-tests--getenv (nil "getenv") :string nil (name :string))
(define-foreign romacs-foreign-tests--div (nil "div") (:struct :int :int) nil (n :int) (by :int))
(define-foreign romacs-foreign-tests--abs (nil "abs") :int nil (n :int))

(ert-deftest romacs-foreign-calls-the-first-library-that-opens ()
  (should (= 1.0 (romacs-foreign-tests--cos 0)))
  (should (= -1.0 (romacs-foreign-tests--cos float-pi))))

(ert-deftest romacs-foreign-passes-and-returns-strings ()
  (should (= 5 (romacs-foreign-tests--strlen "hello")))
  (should (= 8 (romacs-foreign-tests--strlen "καλη")))
  (should (equal (getenv "HOME") (romacs-foreign-tests--getenv "HOME")))
  (should-not (romacs-foreign-tests--getenv "ROMACS_FOREIGN_NO_SUCH_VARIABLE")))

(ert-deftest romacs-foreign-returns-a-struct ()
  (should (equal '(3 2) (romacs-foreign-tests--div 17 5))))

(ert-deftest romacs-foreign-calls-a-variadic-function ()
  (with-foreign-memory ((buffer 64))
    (foreign-call '(nil . "snprintf") :int [:pointer :size :string &rest :int :double] buffer 64 "%d %.1f" 42 2.5)
    (should (equal "42 2.5" (foreign-read-bytes buffer 6)))))

(ert-deftest romacs-foreign-memory-round-trips ()
  (with-foreign-memory ((place (foreign-size '(:struct :int8 :double :pointer))))
    (should (= 24 (foreign-size '(:struct :int8 :double :pointer))))
    (foreign-write place '(:struct :int8 :double :pointer) '(-3 1.5 nil))
    (should (equal '(-3 1.5 nil) (foreign-read place '(:struct :int8 :double :pointer))))
    (should (= 1.5 (foreign-read place :double 8)))
    (foreign-write-bytes place "abc")
    (should (equal "abc" (foreign-read-bytes place 3)))))

(ert-deftest romacs-foreign-gives-errno ()
  (pcase-let ((`(,result . ,errno) (foreign-call '(nil . "close") :int [:int] -1)))
    (should (= -1 result))
    (should (= 9 errno))))

(ert-deftest romacs-foreign-refuses-what-c-cannot-hold ()
  (should-error (romacs-foreign-tests--abs "text"))
  (should-error (romacs-foreign-tests--abs (expt 2 40)))
  (should-error (foreign-call '(nil . "no_such_function_anywhere") :int []))
  (should-error (foreign-call '(nil . "abs") :no-such-type [:int] 1))
  (should-error (foreign-read nil :int)))

(ert-deftest romacs-foreign-memory-is-freed-when-its-body-ends-early ()
  (should (eq 'out (catch 'out (with-foreign-memory ((_place :int)) (throw 'out 'out))))))

;;; romacs-foreign-tests.el ends here
